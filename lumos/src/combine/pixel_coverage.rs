//! [`PixelCoverage`]: whether one frame contributes at one pixel, and how surely.

/// How much of one output pixel had real source data behind it, for one frame: a fraction in
/// `[0, 1]`.
///
/// The one place the "does this frame contribute here?" rule lives, which
/// [`FrameGate`](crate::combine::frame_read::frame_gate::FrameGate) reads for the combine, its
/// coverage plane and normalization's common domain alike.
///
/// Confidence is not part of the rule. A warp emits support and confidence agreeing on where the
/// frame has data (the invariant [`FrameQuality`](crate::frame::frame_quality::FrameQuality)
/// documents and [`FrameCheck::quality_pair`](crate::ingest::frame_check::FrameCheck::quality_pair)
/// enforces), so a pixel over the floor below has a positive confidence to divide its noise by, and
/// gating on it too would only restate that. Confidence scales a sample's noise; coverage decides
/// whether there is a sample.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PixelCoverage(f32);

impl PixelCoverage {
    /// Coverage at or below this is dominated by warp border fill rather than source data, so it is
    /// kept out of the statistics.
    pub(super) const MIN_CONTRIBUTING: f32 = 1e-3;

    /// Coverage below this is a guess more than a measurement: of what an interpolated sample holds
    /// under a star, the part filled from around a flagged pixel is off by over 1% of the peak, and
    /// above it by 0.1% on average (Lanczos3, FWHM 3 px).
    pub(super) const WELL_SUPPORTED: f32 = 0.9;

    #[inline]
    pub(crate) const fn new(fraction: f32) -> Self {
        Self(fraction)
    }

    /// Whether this frame's sample at this pixel is data rather than border fill.
    #[inline]
    pub(crate) fn contributes(self) -> bool {
        self.0 > Self::MIN_CONTRIBUTING
    }

    /// Whether this frame's sample at this pixel stands on its own data, so that the combine keeps
    /// it before one that does not.
    #[inline]
    pub(crate) fn well_supported(self) -> bool {
        self.0 >= Self::WELL_SUPPORTED
    }
}

#[cfg(test)]
mod tests {
    use crate::combine::pixel_coverage::PixelCoverage;

    #[test]
    fn the_border_fill_floor_is_exclusive_and_the_support_one_inclusive() {
        for (fraction, contributes, well_supported) in [
            (0.0, false, false),
            (f32::MIN_POSITIVE, false, false),
            (PixelCoverage::MIN_CONTRIBUTING, false, false),
            (PixelCoverage::MIN_CONTRIBUTING * 1.001, true, false),
            (PixelCoverage::WELL_SUPPORTED.next_down(), true, false),
            (PixelCoverage::WELL_SUPPORTED, true, true),
            (1.0, true, true),
        ] {
            let coverage = PixelCoverage::new(fraction);
            assert_eq!(coverage.contributes(), contributes, "coverage {fraction}");
            assert_eq!(
                coverage.well_supported(),
                well_supported,
                "coverage {fraction}"
            );
        }
    }
}
