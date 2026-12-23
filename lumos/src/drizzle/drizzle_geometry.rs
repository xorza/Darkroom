//! [`DrizzleGeometry`]: the frames a drizzle takes, and the output they make.

use common::USize2;
use imaginarium::PlanarDesc;

use crate::drizzle::deposit::Deposit;
use crate::drizzle::drizzle_sampling::DrizzleSampling;
use crate::drizzle::output_grid::OutputGrid;
use crate::image::error::FrameDescError;
use crate::image::frame_desc;

#[derive(Debug, Clone, Copy)]
pub(crate) struct DrizzleGeometry {
    pub(crate) input: PlanarDesc,
    /// The size of the registered stack, whose pixels the grid divides.
    pub(crate) registered: USize2,
    pub(crate) deposit: Deposit,
    pub(crate) grid: OutputGrid,
    /// Of the grid's size, with a channel for each the frames reach.
    pub(crate) output: PlanarDesc,
}

impl DrizzleGeometry {
    /// Frames of `input` registered onto a stack of `registered`, reaching the output as `deposit`
    /// says, sampled by `sampling`.
    ///
    /// # Errors
    ///
    /// The output is larger than any image.
    pub(crate) fn checked(
        input: PlanarDesc,
        registered: USize2,
        deposit: Deposit,
        sampling: DrizzleSampling,
    ) -> Result<Self, FrameDescError> {
        let grid = OutputGrid::new(sampling.scale(), registered);
        Ok(Self {
            input,
            registered,
            deposit,
            grid,
            output: frame_desc::checked(grid.size(), deposit.output_layout())?,
        })
    }
}
