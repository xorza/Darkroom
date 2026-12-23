//! [`RowGather`]: one row of a combine, gathered from every frame and reduced a pixel at a time.

use common::USize2;
use glam::USizeVec2;

use crate::combine::frame_read::frame_gate::FrameGate;
use crate::combine::frame_read::slots::Slots;
use crate::combine::measured_set::CombineRequest;
use crate::combine::measured_set::output_planes::QualityRows;
use crate::combine::measured_set::sample::{CombineScratch, GatheredSamples, RowTallies};
use crate::combine::reducer::combined_sample::CombinedSample;
use crate::combine::reducer::pixel_samples::{NoiseCols, PixelSamples};
use crate::combine::rejection::scratch_buffers::ScratchBuffers;
use crate::combine::stored_set::ChunkCtx;
use crate::frame::frame_norm::FrameNorm;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::flat_gain::{GainGrid, GainRows};

/// One chunk of one channel as its row tasks read it: every slice holds one entry a frame.
#[derive(Debug)]
pub(super) struct RowGather<'a> {
    pub(super) chunk: ChunkCtx<'a>,
    pub(super) request: CombineRequest<'a>,
    pub(super) gates: &'a [FrameGate<'a>],
    pub(super) flags: &'a [Option<&'a [u8]>],
    /// The node rows of each frame's flat gain the chunk reads, on `gain_grid`, for the noise
    /// model.
    pub(super) gains: &'a [Option<GainRows<'a>>],
    pub(super) gain_grid: GainGrid,
    pub(super) norms: Option<&'a [FrameNorm]>,
    pub(super) slots: Slots,
    /// The frames' size.
    pub(super) size: USize2,
}

impl RowGather<'_> {
    /// Gather each pixel of row `row_idx` of the chunk from the frames that cover it, reduce it by
    /// `combine`, and write it into `row`.
    pub(super) fn reduce_row<Combine>(
        &self,
        row_idx: usize,
        mut row: QualityRows<'_>,
        scratch: &mut CombineScratch,
        combine: &Combine,
    ) -> RowTallies
    where
        Combine: Fn(PixelSamples<'_>, &mut ScratchBuffers) -> CombinedSample,
    {
        let &Self {
            chunk:
                ChunkCtx {
                    frames,
                    width,
                    channel,
                    pixel_offset,
                    ..
                },
            request:
                CombineRequest {
                    weights,
                    min_survivors,
                    noise,
                    ..
                },
            gates,
            flags,
            gains,
            gain_grid,
            norms,
            slots,
            size,
        } = self;
        let CombineScratch {
            values,
            eff_weights,
            sample_flags,
            well_supported,
            noise_bg,
            noise_sky,
            noise_per_unit,
            row_norms,
            buffers,
        } = scratch;
        let values = values.as_mut_slice();
        let eff_weights = eff_weights.as_mut_slice();
        let sample_flags = sample_flags.as_mut_slice();
        let well_supported = well_supported.as_mut_slice();
        let noise_bg = noise_bg.as_mut_slice();
        let noise_sky = noise_sky.as_mut_slice();
        let noise_per_unit = noise_per_unit.as_mut_slice();
        let inverse_frame_count = 1.0 / frames.len() as f32;
        let any_flags = flags.iter().any(Option::is_some);
        let mut tallies = RowTallies::default();
        let row_offset = row_idx * width;
        let y = pixel_offset / width + row_idx;
        let slot_count = slots.count();
        if let Some(norms) = norms {
            for (norm, row_norms) in norms.iter().zip(row_norms.chunks_exact_mut(slot_count)) {
                for (slot, row_norm) in norm.slots.iter().zip(row_norms) {
                    *row_norm = slot.row(y, size);
                }
            }
        }
        for x in 0..width {
            let pixel_idx = row_offset + x;
            let slot = slots.slot(channel, USizeVec2::new(x, y));
            let gain_point = gain_grid.point(x as f32, y as f32);
            let mut covered = 0usize;
            let mut all_supported = true;
            for (frame_idx, samples) in frames.iter().enumerate() {
                if let Some(gathered) = gates[frame_idx].sample(pixel_idx) {
                    values[covered] = if norms.is_some() {
                        row_norms[frame_idx * slot_count + slot].apply(samples[pixel_idx], x as f32)
                    } else {
                        samples[pixel_idx]
                    };
                    // The frame's weight, times a drizzle's drop weight: the warp's confidence
                    // enters the noise model below, never the mean (`WarpResult`).
                    eff_weights[covered] = weights
                        .map_or(1.0, |weights| weights.weight(frame_idx, slot))
                        * gathered.weight;
                    sample_flags[covered] = flags[frame_idx].map_or(0, |plane| plane[pixel_idx]);
                    well_supported[covered] = gathered.well_supported;
                    all_supported &= gathered.well_supported;
                    if let Some(noise) = noise {
                        // Confidence is the warp's inverse variance factor, the flat's gain the
                        // factor it multiplied the sample by.
                        let gain = gains[frame_idx]
                            .as_ref()
                            .map_or(1.0, |rows| rows.at(slot, gain_point));
                        let model = noise
                            .model(frame_idx, slot)
                            .at(gain)
                            .over(gathered.confidence);
                        noise_bg[covered] = model.bg;
                        noise_sky[covered] = model.sky;
                        noise_per_unit[covered] = model.per_unit;
                    }
                    covered += 1;
                }
            }
            let kept = if any_flags || !all_supported {
                GatheredSamples {
                    values: &mut *values,
                    eff_weights: &mut *eff_weights,
                    sample_flags: &mut *sample_flags,
                    well_supported: &*well_supported,
                    noise_bg: &mut *noise_bg,
                    noise_sky: &mut *noise_sky,
                    noise_per_unit: &mut *noise_per_unit,
                }
                .leave_out_doubtful(covered, min_survivors, &mut tallies)
            } else {
                covered
            };
            let sample = if kept == 0 {
                CombinedSample::uncovered()
            } else {
                debug_assert!(
                    values[..kept].iter().all(|v| v.is_finite()),
                    "non-finite pixel value entered the combine",
                );
                combine(
                    PixelSamples {
                        values: &mut values[..kept],
                        weights: &eff_weights[..kept],
                        noise: noise.map(|_| NoiseCols {
                            bg: &noise_bg[..kept],
                            sky: &noise_sky[..kept],
                            per_unit: &noise_per_unit[..kept],
                        }),
                    },
                    buffers,
                )
            };
            if let Some(row_flags) = row.flags.as_deref_mut() {
                let pixel_flags = if covered == 0 {
                    QualityFlags::NO_DATA
                } else if sample_flags[..kept]
                    .iter()
                    .any(|&byte| QualityFlags::from_byte(byte).intersects(QualityFlags::SATURATED))
                {
                    QualityFlags::SATURATED
                } else {
                    QualityFlags::default()
                };
                row_flags[x] |= pixel_flags.byte();
            }
            tallies.small_n_fallback_pixels += u64::from(sample.small_n_fallback);
            tallies.rejected = tallies.rejected.merged(sample.rejected);
            row.value[x] = sample.value;
            if let Some(coverage) = row.coverage.as_deref_mut() {
                coverage[x] = covered as f32 * inverse_frame_count;
            }
            if let Some(weight) = row.weight.as_deref_mut() {
                weight[x] = sample.weight;
            }
            if let Some(inverse_variance) = row.inverse_variance.as_deref_mut() {
                inverse_variance[x] = sample.inverse_variance;
            }
            if let Some(dispersion) = row.dispersion.as_deref_mut() {
                dispersion[x] = sample.dispersion;
            }
        }
        tallies
    }
}
