//! [`NullPolicy`]: what a sample with no measurement does to a linear decode, and the stand-in a
//! decoder writes under one.

use serde::Serialize;

use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::io::allocation::{self, Unallocatable};
use crate::math::statistics;
use crate::math::statistics::subsample::Subsample;
use common::{Buffer2, USize2};

/// What a linear image's null samples do to the load: a FITS null (IEEE NaN for a floating-point
/// `BITPIX`, the `BLANK` value for an integer one) or a floating-point raster's NaN or infinity.
///
/// A null is not corruption: FITS 4.0 §6.3 and the NOST floating-point agreement define them as
/// the undefined-value flag, and cfitsio, astropy and Siril all read them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum NullPolicy {
    /// Replace the nulls with a finite fill and flag them [`QualityFlags::NO_DATA`], so the file
    /// opens and the missing pixels stay identifiable.
    ///
    /// The default: the other load defaults refuse *ambiguity*, as a cube whose color semantics
    /// nothing establishes. A null is unambiguous, and refusing it refuses data the standard
    /// defines.
    #[default]
    Mask,
    /// Fail the load, naming how many there are and where the first one is.
    Reject,
}

impl NullPolicy {
    /// This policy applied to the decoded `planes` of one image, each `size` pixels: the flags
    /// that mark [`QualityFlags::NO_DATA`] where a plane is null and [`QualityFlags::SATURATED`]
    /// where a channel reaches `saturation`, a level in the decoded domain, with every null filled
    /// ([`fill`]); `None` when they hold neither. A frame with neither returns before any scan.
    pub(crate) fn resolve(
        self,
        planes: &mut [CountedPlane<'_>],
        size: USize2,
        saturation: Option<f32>,
    ) -> Result<Option<PixelFlags>, ResolveError> {
        let pixel_count = size.pixel_count();
        debug_assert!(
            planes
                .iter()
                .all(|plane| plane.samples.len() == pixel_count),
            "every plane holds {pixel_count} samples"
        );
        let count: usize = planes
            .iter()
            .filter_map(|plane| plane.nulls)
            .map(|nulls| nulls.count)
            .sum();
        if count == 0 && saturation.is_none() {
            return Ok(None);
        }
        if count > 0 && self == Self::Reject {
            // Samples, not pixels: each channel's nulls count apart, in the channel-major space.
            let first_idx = planes
                .iter()
                .enumerate()
                .find_map(|(channel, plane)| {
                    plane
                        .nulls
                        .map(|nulls| channel * pixel_count + nulls.first_idx)
                })
                .expect("a nonzero count means at least one plane holds a null");
            return Err(NullSamples { count, first_idx }.into());
        }
        let bits = Buffer2::new(size, allocation::zeroed(pixel_count)?);
        // Before the fill, which erases the evidence. A non-finite sample fails every comparison,
        // so a null is never also saturated.
        let flags = PixelFlags::written(bits, |idx| {
            if planes.iter().any(|plane| !plane.samples[idx].is_finite()) {
                QualityFlags::NO_DATA
            } else if saturation
                .is_some_and(|level| planes.iter().any(|plane| plane.samples[idx] >= level))
            {
                QualityFlags::SATURATED
            } else {
                QualityFlags::default()
            }
        });
        for plane in planes.iter_mut() {
            if let Some(nulls) = plane.nulls {
                fill(plane.samples, nulls.count);
            }
        }
        Ok(flags)
    }
}

#[derive(Debug)]
pub(crate) struct CountedPlane<'a> {
    pub(crate) samples: &'a mut [f32],
    pub(crate) nulls: Option<PlaneNulls>,
}

impl<'a> CountedPlane<'a> {
    /// `samples`, their nulls counted here, for a decoder that did not count them as it decoded.
    pub(crate) fn count(samples: &'a mut [f32]) -> Self {
        let nulls = PlaneNulls::of(samples, 0);
        Self { samples, nulls }
    }
}

/// How many nulls a span of samples holds and where the first one is, in the span's own index
/// space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlaneNulls {
    pub(crate) count: usize,
    pub(crate) first_idx: usize,
}

impl PlaneNulls {
    pub(crate) fn of(samples: &[f32], start: usize) -> Option<Self> {
        let mut count = 0;
        let mut first_idx = None;
        for (idx, sample) in samples.iter().enumerate() {
            if !sample.is_finite() {
                count += 1;
                first_idx.get_or_insert(start + idx);
            }
        }
        first_idx.map(|first_idx| Self { count, first_idx })
    }

    /// These nulls restated in an index space `by` samples earlier, such as a chunk's in its plane.
    pub(crate) const fn offset_by(self, by: usize) -> Self {
        Self {
            count: self.count,
            first_idx: self.first_idx + by,
        }
    }

    /// Fold in another span's nulls. Both must already be in the same index space.
    pub(crate) fn merge(self, other: Self) -> Self {
        Self {
            count: self.count + other.count,
            first_idx: self.first_idx.min(other.first_idx),
        }
    }
}

/// Null or non-finite samples under [`NullPolicy::Reject`]: `count` of them, each channel's
/// counted apart, the first at `first_idx` of the channel-major sample space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{count} null/non-finite samples, first at linear index {first_idx}")]
pub struct NullSamples {
    pub count: usize,
    pub first_idx: usize,
}

/// Why [`NullPolicy::resolve`] fails a load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ResolveError {
    #[error(transparent)]
    NullSamples(#[from] NullSamples),
    /// The flag plane, a byte a pixel.
    #[error(transparent)]
    Unallocatable(#[from] Unallocatable),
}

/// Samples the fill's median is taken over, at most.
///
/// A median of samples drawn evenly across a plane agrees with the full median far more closely
/// than a stand-in needs, and the bound keeps the scratch a fixed 400 000 bytes, not a second copy
/// of the plane the memory preflight did not budget for. `defect_map::sampling` bounds its own
/// medians the same way.
const FILL_MEDIAN_SAMPLES: usize = 100_000;

/// Replace a plane's `null_count` non-finite samples with the median of its finite ones.
///
/// Stages that measure a whole plane mostly do not consult [`QualityFlags::NO_DATA`], so they see
/// this value. The median is the frame's own background level, so a masked region is a flat patch,
/// not the hard-edged hole a zero fill would cut, which manufactures star detections and drags a
/// background estimate. A deliberate stand-in, not a correction.
pub(crate) fn fill(samples: &mut [f32], null_count: usize) {
    fill_where(samples, |_, value| !value.is_finite(), null_count);
}

/// Replace the samples of a plane that `flags` mark [`QualityFlags::NO_DATA`] with the median of
/// the rest, as [`fill`] does for a null.
pub(super) fn fill_flagged(samples: &mut [f32], flags: &PixelFlags) {
    let count = flags.count(QualityFlags::NO_DATA);
    if count > 0 {
        let missing = |idx: usize, _| flags.at(idx).intersects(QualityFlags::NO_DATA);
        fill_where(
            samples,
            missing,
            usize::try_from(count).expect("a plane's pixel count"),
        );
    }
}

/// Replace the `missing_count` samples `missing` names, by index and value, with the median of
/// the others.
fn fill_where(samples: &mut [f32], missing: impl Fn(usize, f32) -> bool, missing_count: usize) {
    debug_assert!(missing_count > 0);
    debug_assert!(missing_count <= samples.len());
    let mut measured = Subsample::data_values(
        samples.len(),
        missing_count,
        FILL_MEDIAN_SAMPLES,
        |idx| missing(idx, samples[idx]),
        |idx| samples[idx],
    );
    // A wholly-missing plane has no level to borrow; the flags record that all of it is missing.
    let fill = if measured.is_empty() {
        0.0
    } else {
        statistics::median_mut(&mut measured)
    };
    for (idx, value) in samples.iter_mut().enumerate() {
        if missing(idx, *value) {
            *value = fill;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::image::flags::pixel_flags::PixelFlags;
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::io::null_policy::{
        self, CountedPlane, FILL_MEDIAN_SAMPLES, NullPolicy, NullSamples, ResolveError,
    };
    use common::USize2;

    /// Two 2×1 planes with one null each, at different pixels. `Mask` flags both pixels and fills
    /// each plane with its own finite sample (the median of one value); `Reject` counts 2 samples,
    /// the first at index 1 of the channel-major space; planes with none give no flags, unless a
    /// saturation level of 0.6 flags the 0.75 at pixel 1 and not the 0.5 at pixel 0.
    #[test]
    fn a_policy_masks_or_rejects_the_nulls_of_every_plane() {
        let size = USize2::new(2, 1);
        let (mut red, mut green) = ([0.5, f32::NAN], [f32::INFINITY, 0.25]);
        let flags = NullPolicy::Mask
            .resolve(
                &mut [
                    CountedPlane::count(&mut red),
                    CountedPlane::count(&mut green),
                ],
                size,
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(flags.at(0), QualityFlags::NO_DATA);
        assert_eq!(flags.at(1), QualityFlags::NO_DATA);
        assert_eq!((red, green), ([0.5, 0.5], [0.25, 0.25]));

        let (mut red, mut green) = ([0.5, f32::NAN], [f32::INFINITY, 0.25]);
        let refused = NullPolicy::Reject
            .resolve(
                &mut [
                    CountedPlane::count(&mut red),
                    CountedPlane::count(&mut green),
                ],
                size,
                None,
            )
            .unwrap_err();
        assert_eq!(
            refused,
            ResolveError::NullSamples(NullSamples {
                count: 2,
                first_idx: 1
            })
        );

        let mut finite = [0.5, 0.75];
        let flags = NullPolicy::Reject.resolve(&mut [CountedPlane::count(&mut finite)], size, None);
        assert!(flags.unwrap().is_none());
        let saturated = NullPolicy::Reject
            .resolve(&mut [CountedPlane::count(&mut finite)], size, Some(0.6))
            .unwrap()
            .unwrap();
        assert_eq!(
            [saturated.at(0), saturated.at(1)],
            [QualityFlags::default(), QualityFlags::SATURATED]
        );
    }

    #[test]
    fn nulls_are_filled_with_the_median_of_the_finite_samples() {
        // Finite samples 1, 2, 3, 4, 10: the median is the middle one, 3, which both nulls take.
        let mut samples = [1.0, f32::NAN, 2.0, 3.0, f32::INFINITY, 4.0, 10.0];
        null_policy::fill(&mut samples, 2);
        assert_eq!(samples, [1.0, 3.0, 2.0, 3.0, 3.0, 4.0, 10.0]);

        // Zero fills a plane with no finite sample, and the mask records that none of it is data.
        let mut empty = [f32::NAN; 3];
        null_policy::fill(&mut empty, 3);
        assert_eq!(empty, [0.0; 3]);

        // Flagged samples take the median of the unflagged ones whatever they hold: the unflagged
        // 1, 2, 4 and 10 have the median (2 + 4) / 2 = 3.
        let mut samples = [1.0, 0.5, 2.0, 4.0, 7.0, 10.0];
        let missing = [1, 4];
        let flags = PixelFlags::from_fn(USize2::new(6, 1), |idx| {
            if missing.contains(&idx) {
                QualityFlags::NO_DATA
            } else {
                QualityFlags::default()
            }
        })
        .unwrap();
        null_policy::fill_flagged(&mut samples, &flags);
        assert_eq!(samples, [1.0, 3.0, 2.0, 4.0, 3.0, 10.0]);
    }

    #[test]
    fn the_fills_median_is_sampled_rather_than_taken_over_a_whole_plane() {
        // Twice the sample bound of valid data, so the stride is exactly 2. Valid samples are the
        // ramp 0..200_000; every second one, 0, 2, … 199_998, has the median (99_998 + 100_000) / 2
        // = 99_999. The whole ramp's median is 99_999.5, so the bound costs half a unit.
        const VALID: usize = 2 * FILL_MEDIAN_SAMPLES;
        let mut samples: Vec<f32> = (0..VALID).map(|idx| idx as f32).collect();
        samples.push(f32::NAN);
        null_policy::fill(&mut samples, 1);
        assert_eq!(samples[VALID], 99_999.0);

        // The stride runs over the finite samples, not plane positions, or the masked first half
        // would spend half the quota on dropped pixels.
        let mut lopsided: Vec<f32> = (0..VALID)
            .map(|idx| {
                if idx < VALID / 2 {
                    f32::NAN
                } else {
                    idx as f32
                }
            })
            .collect();
        null_policy::fill(&mut lopsided, VALID / 2);
        // The surviving ramp 100_000..200_000 has the median 149_999.5; stride 1 reproduces it.
        assert_eq!(lopsided[0], 149_999.5);
    }
}
