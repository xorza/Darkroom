//! [`StackRejection`]: a [`BlotRejection`] against one stack, with what that stack knows of its
//! frames' scatter.

use common::par;
use rayon::prelude::*;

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
}

impl StackRejection {
    /// `bands` against `stack`, whose frames scatter by `dispersion`.
    pub(crate) fn against(
        bands: BlotRejection,
        stack: &StackProduct,
        dispersion: Option<QualityMap>,
    ) -> Self {
        let planes = dispersion.zip(stack.inverse_variance.as_ref());
        let scatter = planes.map(|(mut ratios, inverse_variance)| {
            for channel in 0..stack.image.channel_count() {
                par::iter_mut(ratios.channel_mut(channel).pixels_mut())
                    .zip(par::iter(inverse_variance.channel(channel).pixels()))
                    // Too few frames to scatter leave a NaN, which `max` reads as 1.
                    .for_each(|(value, &inverse)| *value = (*value * inverse).max(1.0));
            }
            ratios
        });
        Self { bands, scatter }
    }

    /// The scatter at `idx` of the stack in `channel`.
    #[inline]
    pub(crate) fn scatter_at(&self, channel: usize, idx: usize) -> f32 {
        self.scatter
            .as_ref()
            .map_or(1.0, |scatter| scatter.channel(channel)[idx])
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
            }
        }
    }
}
