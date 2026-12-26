use common::Libm;
use std::io::{Read, Seek};
use std::mem;

use arrayvec::ArrayVec;
use common::{CancelToken, par};
use fits_well::ImageReader;
use fits_well::header::{Header, keywords};
use fits_well::image::{Scaling, View as FitsView};
use fits_well::io::StreamSource;
use imaginarium::PlanarImage;
use rayon::prelude::*;

use crate::error::Cancelled;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::{QualityFlags, SATURATION_FRACTION};
use crate::image::metadata::fits_checksum_provenance::FitsChecksumProvenance;
use crate::image::metadata::fits_transfer_provenance::{FitsHduProvenance, FitsTransferProvenance};
use crate::image::metadata::image_provenance::{
    ColorProvenance, ImageProvenance, SourceProvenance,
};
use crate::image::metadata::sample_domain::SampleDomain;
use crate::io::allocation::{self, Unallocatable};
use crate::io::fits::decode::DecodedFitsImage;
use crate::io::fits::decode::plan::{self, FitsDecodePlan};
use crate::io::fits::error::{FitsLoadError, FitsRefusal};
use crate::io::fits::fits_load_config::FitsChecksumPolicy;
use crate::io::fits::metadata;
use crate::io::fits::metadata::demosaic_keywords::{self, DemosaicRecord};
use crate::io::fits::metadata::domain_keywords::DomainRecord;
use crate::io::fits::tile_parallel;
use crate::io::load_ctx::LoadCtx;
use crate::io::null_policy::{CountedPlane, PlaneNulls};
use crate::io::sample_scale::SampleScale;
use crate::noise::QUANTIZATION_SIGMA_PER_STEP;

/// The decode of one image HDU: the HDU, its header and the plan its preflight made, and the file
/// it is read from under the load's context.
#[derive(Debug)]
pub(super) struct HduDecode<'a> {
    pub(super) hdu: FitsHduProvenance,
    pub(super) header: &'a Header,
    pub(super) plan: &'a FitsDecodePlan,
    /// What lumos recorded of the samples, for an image it wrote and no program rewrote since.
    pub(super) record: Option<&'a DomainRecord>,
    /// Whether the image is a sensor's mosaic, which the selection resolved.
    pub(super) mosaic: bool,
    pub(super) ctx: &'a LoadCtx,
}

impl HduDecode<'_> {
    /// Decodes the HDU from `image`, its checksum judged under `policy` from the bytes the decode
    /// reads; a refused checksum fails the load at the cost of the decode.
    pub(super) fn read_stream<R: Read + Seek>(
        self,
        image: ImageReader<'_, StreamSource<R>>,
        policy: FitsChecksumPolicy,
    ) -> Result<DecodedFitsImage, FitsLoadError> {
        let idx = self.hdu.idx;
        let ctx = self.ctx;
        if policy == FitsChecksumPolicy::Ignore {
            return self.read(image, |_| Ok(FitsChecksumProvenance::NOT_CHECKED));
        }
        self.read(image.with_checksums(), |image| {
            Cancelled::check(&ctx.cancel)?;
            let report = image.finish()?;
            policy.judge(report, idx)
        })
    }

    /// Decode the HDU through `image`, and take its checksum provenance from `checksum` once the
    /// planes are read.
    pub(super) fn read<'r, R: Read + Seek>(
        self,
        mut image: ImageReader<'r, StreamSource<R>>,
        checksum: impl FnOnce(
            ImageReader<'r, StreamSource<R>>,
        ) -> Result<FitsChecksumProvenance, FitsLoadError>,
    ) -> Result<DecodedFitsImage, FitsLoadError> {
        let Self {
            header,
            plan,
            record,
            mosaic,
            ctx,
            ..
        } = self;
        tracing::debug!(
            source_bytes = plan.source_bytes,
            decoded_bytes = plan.decoded_bytes,
            peak_bytes = plan.peak_bytes,
            "FITS image passed header-first memory preflight"
        );
        // The keywords that can fail a load are read before a plane is: a frame they refuse costs
        // no decode.
        let row_order = metadata::read_row_order(header)?;
        // The unit is half the sample domain, which decides whether frames combine, compared by
        // plain equality (see `SampleDomain::conversion_to`).
        let unit = metadata::read_text(header, keywords::BUNIT)?;
        let DemosaicRecord {
            demosaic,
            mosaic_noise,
        } = match record {
            Some(_) => demosaic_keywords::read(header)?,
            None => DemosaicRecord::NONE,
        };
        let mut planes = self.read_planes(&mut image, plan.sample_scale)?;
        let mut scan = SampleScan::of(&planes);
        let settled = plan
            .sample_scale
            .settle(plan.sample_scale.physical(scan.maximum));
        if let Ok(settled) = settled
            && settled != plan.sample_scale
        {
            // From the file, not by the ratio of the scales, so a sample rounds once.
            drop(planes);
            planes = self.read_planes(&mut image, settled)?;
            scan = SampleScan::of(&planes);
        }
        // Before the scale is refused: samples of a broken file say nothing of theirs.
        let checksum = checksum(image)?;
        let sample_scale = settled?;
        let quantization_sigma = match record {
            Some(record) => record.quantization_sigma,
            None => plan.sample_type.is_integer().then(|| {
                let step = scan.integer_step(plan.scaling.bscale) / sample_scale.divisor;
                step as f32 * QUANTIZATION_SIGMA_PER_STEP
            }),
        };
        let pedestal = record
            .and_then(|record| record.pedestal)
            .unwrap_or(ctx.decode.fits.pedestal);
        let mut metadata = metadata::read(header, plan.sample_type);
        let saturation = plan
            .saturation
            .or_else(|| self.clipped_level(&planes, scan))
            .map(|level| sample_scale.decoded(level));
        let saturation_flagged =
            saturation.is_some() || record.is_some_and(|record| record.saturation_flagged);
        let flags = self.resolve_flags(&mut planes, saturation)?;
        let pixels = PlanarImage::from_planar_channels(
            plan.desc,
            planes.into_iter().map(|plane| plane.samples),
        );
        let provenance = ImageProvenance {
            source: SourceProvenance::Fits(FitsTransferProvenance {
                bscale: plan.scaling.bscale,
                bzero: plan.scaling.bzero,
                pedestal: sample_scale.pedestal,
                hdu: self.hdu,
                checksum,
            }),
            color: if mosaic {
                ColorProvenance::SensorCfa
            } else if plan.desc.is_mono() {
                ColorProvenance::Monochrome
            } else {
                ColorProvenance::Unspecified
            },
            clipped: false,
            demosaic,
            // Recorded, not acted on: the rows were copied in file order and only the Bayer phase
            // was corrected, but it lets a set mixing both orders (mutually mirrored) be named.
            row_order,
        };
        metadata.derived = mem::take(&mut metadata.derived)
            .rebuild()
            .saturation_flagged(saturation_flagged)
            .domain(SampleDomain {
                scale: sample_scale.scale,
                origin: sample_scale.origin,
                pedestal,
                unit,
            })
            .quantization_sigma(quantization_sigma)
            .mosaic_noise(mosaic_noise)
            .provenance(provenance)
            .build();

        Ok(DecodedFitsImage {
            metadata,
            pixels,
            flags,
            flat_gain: None,
        })
    }

    /// The level, in the file's sample units, at which an integer image that states none shows its
    /// converter clipped: [`SATURATION_FRACTION`] of its `maximum`, where that lies within 1 % of the
    /// top of 10 to 16 bits and at least [`CLIPPED_SAMPLES`] share it. A 14-bit camera stored
    /// unscaled in 16 bits tops out at a quarter of the span, below the level its container gives.
    ///
    /// `None` where half the samples reach the level: a bias or a dark whose offset lies at a power
    /// of two reads there too, and its noise ends in a value many samples share.
    fn clipped_level(&self, planes: &[DecodedPlane], scan: SampleScan) -> Option<f64> {
        let FitsDecodePlan {
            sample_type,
            scaling,
            sample_scale,
            desc,
            ..
        } = self.plan;
        if !sample_type.is_integer()
            || scan.at_maximum < CLIPPED_SAMPLES
            || scan.maximum >= SATURATION_FRACTION
        {
            return None;
        }
        let maximum = sample_scale.physical(scan.maximum);
        let steps = maximum / scan.integer_step(scaling.bscale);
        let full = (10..=16).any(|bits| {
            let top = f64::from((1u32 << bits) - 1);
            (steps - top).abs() <= 0.01 * top
        });
        if !full {
            return None;
        }
        let level = f64::from(SATURATION_FRACTION) * maximum;
        let decoded = sample_scale.decoded(level);
        let reached: usize = planes
            .iter()
            .map(|plane| {
                par::iter(&plane.samples)
                    .filter(|&&sample| sample >= decoded)
                    .count()
            })
            .sum();
        (reached < desc.sample_count() / 2).then_some(level)
    }

    /// Applies the load's null policy to a decoded image's planes, with the counted nulls and the
    /// saturation level; see [`NullPolicy::resolve`](crate::NullPolicy::resolve).
    fn resolve_flags(
        &self,
        planes: &mut [DecodedPlane],
        saturation: Option<f32>,
    ) -> Result<Option<PixelFlags>, FitsLoadError> {
        let desc = self.plan.desc;
        let has_nulls = planes.iter().any(|plane| plane.nulls.is_some());
        let mut counted: ArrayVec<CountedPlane<'_>, 3> = planes
            .iter_mut()
            .map(|plane| CountedPlane {
                samples: &mut plane.samples,
                nulls: plane.nulls,
            })
            .collect();
        let flags = self
            .ctx
            .decode
            .nulls
            .resolve(&mut counted, desc.size(), saturation)?;
        if has_nulls {
            // Only for a frame that has them: the samples the caller reads are partly fill, with
            // nothing in the frame itself to say so.
            tracing::info!(
                pixels = flags
                    .as_ref()
                    .map_or(0, |flags| flags.count(QualityFlags::NO_DATA)),
                of = desc.pixel_count(),
                "FITS image declares pixels with no measurement"
            );
        }
        Ok(flags)
    }

    /// Decodes every plane from `image` into the domain of `sample_scale`, a chunk of rows at a
    /// time in the order they are stored, each swapped into one buffer of words.
    fn read_planes<R: Read + Seek>(
        &self,
        image: &mut ImageReader<'_, StreamSource<R>>,
        sample_scale: SampleScale,
    ) -> Result<ArrayVec<DecodedPlane, 3>, FitsLoadError> {
        let plan = self.plan;
        let ctx = self.ctx;
        let width = plan.desc.width();
        let channels = plan.desc.channel_count();
        let mut planes = (0..channels)
            .map(|_| {
                Ok(DecodedPlane {
                    samples: zeroed_plane(plan.desc.pixel_count())?,
                    nulls: None,
                    scan: SampleScan::EMPTY,
                })
            })
            .collect::<Result<ArrayVec<DecodedPlane, 3>, Unallocatable>>()?;
        let mut words = Vec::new();
        for ranges in plan::chunk_regions(&plan.shape, plan.planes_per_chunk, plan.rows_per_chunk) {
            Cancelled::check(&ctx.cancel)?;
            let rows = ranges[1].clone();
            let read = plan::region_planes(&ranges);
            let plane_chunk = rows.len() * width;
            let section = tile_parallel::view(image, ranges.as_slice(), &mut words)?;
            Cancelled::check(&ctx.cancel)?;
            let samples = section.samples();
            if samples.len() != plane_chunk * read.len() {
                return Err(FitsLoadError::from(FitsRefusal::SectionLen {
                    rows,
                    samples: samples.len(),
                    expected: plane_chunk * read.len(),
                }));
            }
            let start = rows.start * width;
            let stored = section.scaling();
            let conversion = Conversion {
                scaling: Scaling {
                    bzero: stored.bzero - sample_scale.pedestal,
                    ..stored
                },
                divisor: sample_scale.divisor,
                cancel: &ctx.cancel,
            };
            for (idx, plane) in planes[read].iter_mut().enumerate() {
                let run = idx * plane_chunk..(idx + 1) * plane_chunk;
                let ChunkScan {
                    nulls: chunk_nulls,
                    scan: chunk_scan,
                } = conversion.scan(
                    samples.slice(run),
                    &mut plane.samples[start..start + plane_chunk],
                )?;
                plane.scan = plane.scan.merge(chunk_scan);
                // Each chunk locates its nulls in its own index space; the offset makes them the
                // plane's here, not threaded into the pass.
                if let Some(chunk_nulls) = chunk_nulls {
                    let chunk_nulls = chunk_nulls.offset_by(start);
                    plane.nulls = Some(match plane.nulls {
                        None => chunk_nulls,
                        Some(nulls) => nulls.merge(chunk_nulls),
                    });
                }
            }
        }
        Ok(planes)
    }
}

/// One decoded channel plane and where its nulls are, counted by the pass that scaled the samples
/// so no second scan is needed.
#[derive(Debug)]
struct DecodedPlane {
    samples: Vec<f32>,
    nulls: Option<PlaneNulls>,
    scan: SampleScan,
}

/// How many samples share the maximum of a clipped image: a hot pixel or the one brightest star
/// reaches a value alone.
const CLIPPED_SAMPLES: usize = 8;

/// Samples per parallel work item in the per-chunk passes below.
const CHUNK_SAMPLES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
struct SampleScan {
    /// The OR of every stored integer but `BLANK`, for an integer `BITPIX`: its trailing zeros are
    /// the ones every sample shares.
    raw_bits: u64,
    /// The largest finite sample after the division.
    maximum: f32,
    /// How many samples equal [`Self::maximum`].
    at_maximum: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ChunkScan {
    nulls: Option<PlaneNulls>,
    scan: SampleScan,
}

impl SampleScan {
    const EMPTY: Self = Self {
        raw_bits: 0,
        maximum: f32::NEG_INFINITY,
        at_maximum: 0,
    };

    /// The scan of a whole frame's planes.
    fn of(planes: &[DecodedPlane]) -> Self {
        planes
            .iter()
            .map(|plane| plane.scan)
            .fold(Self::EMPTY, Self::merge)
    }

    const fn merge(self, other: Self) -> Self {
        let maximum = self.maximum.max(other.maximum);
        Self {
            raw_bits: self.raw_bits | other.raw_bits,
            maximum,
            at_maximum: self.count_at(maximum) + other.count_at(maximum),
        }
    }

    const fn count_at(self, maximum: f32) -> usize {
        if self.maximum == maximum {
            self.at_maximum
        } else {
            0
        }
    }

    /// One quantization step in physical units: `|BSCALE|·2^z`, where `z` is the trailing zeros
    /// every stored integer shares. 12- or 14-bit data written left-justified into a 16-bit
    /// container steps by 16 or 4 stored units, not by one. The container's own step stands when
    /// every stored integer is zero, and nothing can be read off them.
    fn integer_step(&self, bscale: f64) -> f64 {
        let shared_zeros = if self.raw_bits == 0 {
            0
        } else {
            self.raw_bits.trailing_zeros()
        };
        bscale.abs() * 2.0f64.libm_powi(shared_zeros as i32)
    }
}

/// The scaling and the divisor one section converts by, and the token that stops it between work
/// items.
#[derive(Debug, Clone, Copy)]
struct Conversion<'a> {
    scaling: Scaling,
    divisor: f64,
    cancel: &'a CancelToken,
}

impl Conversion<'_> {
    /// Converts a section of stored samples into the pipeline's domain in `out`, locates the FITS
    /// nulls and scans for its [`SampleScan`], in one parallel pass.
    ///
    /// Each sample is `(BZERO + BSCALE·raw) / divisor` in `f64`, narrowed to `f32` once: an
    /// intermediate `f32` would round the physical value and then the quotient. It divides rather
    /// than multiplying by a reciprocal, which `f64` does not hold exactly for a span like 65535.
    /// NaN and ±inf survive the division, and a finite sample pushed past `f32::MAX` narrows to an
    /// infinity, so the finite test after it catches nulls and overflows both.
    ///
    /// Each work item runs three plain loops, which vectorize where one branching loop would not:
    /// the stored integers' OR, the conversion, and the finite scan of what it wrote.
    fn scan(self, samples: FitsView<'_>, out: &mut [f32]) -> Result<ChunkScan, Cancelled> {
        match samples {
            FitsView::U8(stored) => self.integers(stored, out),
            FitsView::I16(stored) => self.integers(stored, out),
            FitsView::I32(stored) => self.integers(stored, out),
            FitsView::I64(stored) => self.integers(stored, out),
            FitsView::F32(stored) => self.floats(stored, out),
            FitsView::F64(stored) => self.floats(stored, out),
        }
    }

    /// Integer samples, the `BLANK` sentinel a NaN and no part of the stored integers' OR. Every
    /// stored value is a sample when the HDU declares no `BLANK`, `i64::MIN` included.
    fn integers<T: Copy + Sync + Into<i64>>(
        self,
        stored: &[T],
        out: &mut [f32],
    ) -> Result<ChunkScan, Cancelled> {
        let Scaling {
            bscale,
            bzero,
            blank,
        } = self.scaling;
        let divisor = self.divisor;
        let physical = move |raw: i64| ((bzero + bscale * raw as f64) / divisor) as f32;
        match blank {
            Some(blank) => self.each_chunk(stored, out, |stored, out| {
                let mut raw_bits = 0u64;
                for &raw in stored {
                    let raw: i64 = raw.into();
                    // Two's complement keeps a negative value's trailing zeros.
                    raw_bits |= if raw == blank { 0 } else { raw.cast_unsigned() };
                }
                for (pixel, &raw) in out.iter_mut().zip(stored) {
                    let raw: i64 = raw.into();
                    *pixel = if raw == blank {
                        f32::NAN
                    } else {
                        physical(raw)
                    };
                }
                raw_bits
            }),
            None => self.each_chunk(stored, out, |stored, out| {
                let mut raw_bits = 0u64;
                for &raw in stored {
                    raw_bits |= raw.into().cast_unsigned();
                }
                for (pixel, &raw) in out.iter_mut().zip(stored) {
                    *pixel = physical(raw.into());
                }
                raw_bits
            }),
        }
    }

    fn floats<T: Copy + Sync + Into<f64>>(
        self,
        stored: &[T],
        out: &mut [f32],
    ) -> Result<ChunkScan, Cancelled> {
        let Scaling { bscale, bzero, .. } = self.scaling;
        let divisor = self.divisor;
        self.each_chunk(stored, out, |stored, out| {
            for (pixel, &raw) in out.iter_mut().zip(stored) {
                *pixel = ((bzero + bscale * raw.into()) / divisor) as f32;
            }
            0
        })
    }

    /// `convert` over each work item, returning its stored integers' OR, then the finite scan of
    /// what it wrote, reduced over the section.
    fn each_chunk<T: Copy + Sync>(
        self,
        stored: &[T],
        out: &mut [f32],
        convert: impl Fn(&[T], &mut [f32]) -> u64 + Sync,
    ) -> Result<ChunkScan, Cancelled> {
        let cancel = self.cancel;
        Cancelled::check(cancel)?;
        debug_assert_eq!(stored.len(), out.len());
        par::chunks_mut(out, CHUNK_SAMPLES)
            .zip(par::chunks(stored, CHUNK_SAMPLES))
            .enumerate()
            .map(|(chunk_idx, (out, stored))| {
                Cancelled::check(cancel)?;
                let raw_bits = convert(stored, out);
                let mut nonfinite = false;
                let mut maximum = f32::NEG_INFINITY;
                for &pixel in out.iter() {
                    let finite = pixel.is_finite();
                    nonfinite |= !finite;
                    maximum = maximum.max(if finite { pixel } else { f32::NEG_INFINITY });
                }
                let at_maximum = out.iter().filter(|&&pixel| pixel == maximum).count();
                Ok(ChunkScan {
                    nulls: nonfinite
                        .then(|| PlaneNulls::of(out, chunk_idx * CHUNK_SAMPLES))
                        .flatten(),
                    scan: SampleScan {
                        raw_bits,
                        maximum,
                        at_maximum,
                    },
                })
            })
            .try_reduce(
                || ChunkScan {
                    nulls: None,
                    scan: SampleScan::EMPTY,
                },
                |left, right| {
                    Ok(ChunkScan {
                        nulls: match (left.nulls, right.nulls) {
                            (None, value) | (value, None) => value,
                            (Some(left), Some(right)) => Some(left.merge(right)),
                        },
                        scan: left.scan.merge(right.scan),
                    })
                },
            )
    }
}

/// The `f32` samples of a 2 MiB transparent huge page.
const HUGE_PAGE_SAMPLES: usize = 2 * 1024 * 1024 / size_of::<f32>();

/// `len` zeros, each 2 MiB page first written by one worker, for a plane the conversion then fills
/// in chunks smaller than a page. A fresh plane's pages are zeroed by the kernel at the first write
/// to each; when the chunks make those first writes, several workers fault on one huge page and
/// wait on each other, which made a 24 MP decode 50 % slower.
fn zeroed_plane(len: usize) -> Result<Vec<f32>, Unallocatable> {
    let mut plane = allocation::zeroed(len)?;
    par::chunks_mut(&mut plane, HUGE_PAGE_SAMPLES).for_each(|block| block.fill(0.0));
    Ok(plane)
}

#[cfg(test)]
mod tests;
