//! [`PlannedDrizzle`]: a drizzle after its stack as a memory plan prices it, before its frames exist.

use imaginarium::PlanarDesc;

use crate::combine::measured_set::trail_masks::TrailMasks;
use crate::drizzle::accumulator::output_sums::OutputSums;
use crate::drizzle::drizzle_geometry::DrizzleGeometry;
use crate::drizzle::outlier_mask::MaskScratch;
use crate::image::frame_desc;
use crate::memory::memory_stage::{FrameSet, MemoryStage, Units};
use crate::registration::resample::warp_extent::WarpSizes;
use crate::stack_product::quality_planes::QualityPlanes;

#[derive(Debug, Clone, Copy)]
pub(crate) struct PlannedDrizzle {
    pub(crate) geometry: DrizzleGeometry,
    /// The planes the drizzle makes.
    pub(crate) planes: QualityPlanes,
    /// The planes the stack keeps beside its image.
    pub(crate) stacked: QualityPlanes,
    /// Whether the frames are held to how the stack's scatter.
    pub(crate) scatter: bool,
    /// The frames whose trails in the stack are left out of the drizzle, none for 0.
    pub(crate) trail_frames: usize,
}

impl PlannedDrizzle {
    /// The frames as the stack takes them: of its size, a channel each the drizzle reaches.
    pub(crate) fn linear(&self) -> PlanarDesc {
        let DrizzleGeometry {
            registered, output, ..
        } = self.geometry;
        PlanarDesc::new(registered, output.layout())
    }

    /// The bytes of a frame as its drizzle reads it.
    pub(crate) const fn source_bytes(&self) -> usize {
        frame_desc::decoded_byte_len(self.geometry.input)
    }

    /// The drizzle on `workers`, a frame at a time, `source` bytes of each the run's: beside the
    /// stack, its frames' scatter and trails where the rejection reads them, the sums, and what a
    /// mask is made in.
    pub(crate) fn stage(&self, source: usize, workers: usize) -> MemoryStage {
        let DrizzleGeometry {
            input,
            deposit,
            output,
            ..
        } = self.geometry;
        let linear = self.linear();
        let channels = linear.channel_count();
        let blot = WarpSizes {
            source: linear.size(),
            output: input.size(),
        };
        let stack = self
            .stacked
            .pixel_bytes(channels, usize::from(self.stacked.coverage), 1)
            + usize::from(self.scatter) * channels * size_of::<f32>();
        MemoryStage {
            kept_bytes: source,
            held_bytes: stack * linear.pixel_count()
                + OutputSums::pixel_bytes(deposit, self.planes)
                    .saturating_mul(output.pixel_count())
                + MaskScratch::heap_bytes(blot, channels, workers)
                + TrailMasks::marks_bytes(linear.size(), self.trail_frames),
            in_flight_bytes: 0,
            units: Units::Serial,
            set: FrameSet::Read,
        }
    }
}
