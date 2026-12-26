//! [`WarpExtent`]: the sizes of a warp, and the part of its output its source can reach.

use std::ops::Range;

use common::USize2;

use crate::registration::warp_transform::WarpTransform;
use crate::registration::warp_transform::warp_footprint::WarpFootprint;

/// The sizes of the frame a warp reads and of the one it makes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WarpSizes {
    pub(crate) source: USize2,
    pub(crate) output: USize2,
}

/// The sizes of a warp, and the columns and rows of its output its source can reach.
///
/// A SIP polynomial turns back far from the stars it was fitted to, so an output pixel there would
/// sample the source a second time: past the source's own footprint nothing is sampled.
#[derive(Debug, Clone)]
pub(crate) struct WarpExtent {
    pub(super) sizes: WarpSizes,
    pub(super) cols: Range<usize>,
    pub(super) rows: Range<usize>,
}

impl WarpExtent {
    /// All of the output, for a map without a turn.
    pub(crate) const fn whole(sizes: WarpSizes) -> Self {
        Self {
            sizes,
            cols: 0..sizes.output.width,
            rows: 0..sizes.output.height,
        }
    }

    pub(crate) fn of(warp: &WarpTransform, sizes: WarpSizes) -> Self {
        let whole = Self::whole(sizes);
        if warp.sip().is_none() {
            return whole;
        }
        let Some([low, high]) = WarpFootprint::of(warp, sizes.source).bounds() else {
            return whole;
        };
        // A pixel beyond the box, for what an edge bends between two points of the footprint.
        #[expect(
            clippy::cast_sign_loss,
            reason = "each end is clamped to the output, from 0 up"
        )]
        let span = |low: f64, high: f64, len: usize| {
            let end = len as f64;
            let first = (low.ceil() - 1.0).clamp(0.0, end) as usize;
            first..((high.floor() + 2.0).clamp(0.0, end) as usize).max(first)
        };
        Self {
            cols: span(low.x, high.x, sizes.output.width),
            rows: span(low.y, high.y, sizes.output.height),
            sizes,
        }
    }
}
