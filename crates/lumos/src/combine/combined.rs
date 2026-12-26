//! [`Combined`]: a combine's product, and the terms each frame went into it on.

use arrayvec::ArrayVec;

use crate::combine::measured_set::trail_masks::TrailMasks;
use crate::frame::frame_norm::SlotNorm;
use crate::noise::ccd_noise::CcdNoise;
use crate::stack_product::StackProduct;
use crate::stack_product::weight_plane::WeightKind;

/// The product of one combine, and what a second pass over the same frames needs to weigh them as
/// it did.
#[derive(Debug)]
pub(crate) struct Combined {
    pub(crate) product: StackProduct,
    /// One a frame, in the set's order.
    pub(crate) terms: Vec<FrameTerms>,
    /// What the weights in `terms` are.
    pub(crate) weight_kind: WeightKind,
    /// The samples left out on a trail, where trails grow.
    pub(crate) trails: Option<TrailMasks>,
}

/// How a combine took one frame, a [`SlotTerms`] each of its slots: a channel, or a color of a
/// mosaic.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FrameTerms {
    pub(crate) slots: ArrayVec<SlotTerms, 3>,
    /// The pixels of the frame's source one pixel of the product covers.
    pub(crate) pixel_area: f64,
}

/// One slot of a frame as a combine took it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SlotTerms {
    /// Its map onto the scale of the product.
    pub(crate) norm: SlotNorm,
    pub(crate) weight: f32,
    /// The noise of its samples in the frame's own units, before `norm`.
    pub(crate) noise: CcdNoise,
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::iter;

    use crate::combine::combined::{FrameTerms, SlotTerms};
    use crate::frame::frame_norm::SlotNorm;
    use crate::image::metadata::bg_split::BgSplit;
    use crate::noise::ccd_noise::CcdNoise;

    impl FrameTerms {
        /// Each of `slots` slots at the frame's own scale, a weight of 1 and a background σ of 1.
        pub(crate) fn alike(slots: usize) -> Self {
            let terms = SlotTerms {
                norm: SlotNorm::IDENTITY,
                weight: 1.0,
                noise: CcdNoise {
                    bg: BgSplit::of_sigma(1.0),
                    quantization_variance: 0.0,
                    sky: 0.0,
                    electrons_per_unit: None,
                },
            };
            Self {
                slots: iter::repeat_n(terms, slots).collect(),
                pixel_area: 1.0,
            }
        }
    }
}
