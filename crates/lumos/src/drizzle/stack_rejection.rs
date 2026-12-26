//! [`StackRejection`]: a [`BlotRejection`] against one stack, with what that stack knows of its
//! frames' scatter.

use common::par;
use glam::USizeVec2;
use rayon::prelude::*;

use crate::combine::measured_set::trail_masks::TrailMasks;
use crate::drizzle::blot_rejection::BlotRejection;
use crate::image::quality_map::QualityMap;
use crate::stack_product::StackProduct;

#[derive(Debug)]
pub(crate) struct StackRejection {
    pub(crate) bands: BlotRejection,
    /// The variance the frames the stack kept show at each pixel over the one their noise accounts
    /// for, at least 1: near 1 on the sky, and above it on a star whose width the seeing changes
    /// from frame to frame, or whose photons no gain counts. `None` for a median, which measures
    /// neither.
    scatter: Option<QualityMap>,
    /// The samples the stack left out on a grown trail.
    pub(crate) trails: Option<TrailMasks>,
}

impl StackRejection {
    /// `bands` against `stack`, whose frames scatter by `dispersion` and left out `trails`.
    pub(crate) fn against(
        bands: BlotRejection,
        stack: &StackProduct,
        dispersion: Option<QualityMap>,
        trails: Option<TrailMasks>,
    ) -> Self {
        let planes = dispersion.zip(stack.inverse_variance.as_ref());
        let scatter = planes.map(|(mut ratios, inverse_variance)| {
            for channel in 0..stack.image.channel_count() {
                par::iter_mut(&mut ratios.channel_mut(channel))
                    .zip(par::iter(inverse_variance.channel(channel).pixels()))
                    // Too few frames to scatter leave a NaN, which `max` reads as 1.
                    .for_each(|(value, &inverse)| *value = (*value * inverse).max(1.0));
            }
            ratios
        });
        Self {
            bands,
            scatter,
            trails,
        }
    }

    /// The scatter at `idx` of the stack in `channel`.
    #[inline]
    pub(crate) fn scatter_at(&self, channel: usize, idx: usize) -> f32 {
        self.scatter
            .as_ref()
            .map_or(1.0, |scatter| scatter.channel(channel)[idx])
    }

    /// Whether the stack left out what `frame` holds at its pixel `at` as part of a trail.
    #[inline]
    pub(crate) fn on_trail(&self, frame: usize, at: USizeVec2) -> bool {
        self.trails
            .as_ref()
            .is_some_and(|trails| trails.marked(frame, at.y, &[at.x]) == [true])
    }
}

#[cfg(test)]
mod test_internals {
    use crate::drizzle::blot_rejection::BlotRejection;
    use crate::drizzle::stack_rejection::StackRejection;

    impl StackRejection {
        /// `bands` against a stack whose frames scatter as their noise says.
        pub(crate) const fn alike(bands: BlotRejection) -> Self {
            Self {
                bands,
                scatter: None,
                trails: None,
            }
        }
    }
}
