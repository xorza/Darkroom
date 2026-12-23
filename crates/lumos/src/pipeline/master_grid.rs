//! [`MasterGrid`]: the pixels a run's lights are warped onto.

use glam::{DVec2, IVec2};
use imaginarium::PlanarDesc;

use crate::image::linear_image::LinearImage;
use crate::pipeline::framing::OutputFrame;
use crate::registration::resample::source_image::SourceImage;
use crate::registration::resample::warp_config::WarpConfig;
use crate::registration::resample::{Warp, WarpResult, WarpScratch};
use crate::registration::warp_transform::WarpTransform;

/// The pixels a run's lights are warped onto: the master's frame on the grid of the reference, or
/// of the anchor.
#[derive(Debug)]
pub(super) struct MasterGrid {
    output: OutputFrame,
    /// The master's frame with the lights' channels.
    desc: PlanarDesc,
    /// The middle of the frame whose grid it is, where a warp's scale is read.
    centre: DVec2,
    params: WarpConfig,
    scratch: WarpScratch,
}

impl MasterGrid {
    /// The master `output` of lights of `desc`, on the grid of a frame whose middle is `centre`.
    pub(super) fn new(
        output: OutputFrame,
        centre: DVec2,
        lights: PlanarDesc,
        params: WarpConfig,
    ) -> Self {
        Self {
            output,
            desc: PlanarDesc::new(output.size, lights.layout()),
            centre,
            params,
            scratch: WarpScratch::default(),
        }
    }

    pub(super) const fn desc(&self) -> PlanarDesc {
        self.desc
    }

    pub(super) const fn origin(&self) -> IVec2 {
        self.output.origin
    }

    /// Whether the master is the reference's own frame, of `reference`: the light is then stacked
    /// as it is.
    pub(super) fn is_frame_of(&self, reference: PlanarDesc) -> bool {
        self.output == OutputFrame::reference(reference.size())
    }

    /// `image` through `warp`, from the master's pixels to its own, into `result`.
    pub(super) fn warp_into(
        &self,
        result: &mut WarpResult,
        image: &LinearImage,
        warp: &WarpTransform,
    ) {
        debug_assert_eq!(warp.origin(), self.output.origin);
        let job = Warp {
            transform: warp,
            params: self.params,
        };
        result.warp_into(&SourceImage::of(image), job, &self.scratch);
    }

    /// The FWHM on the master of stars of `fwhm` on a light that `registered` takes from the grid
    /// to its own pixels: a pixel of the grid is `|J|` of the light's.
    pub(super) fn fwhm(&self, registered: &WarpTransform, fwhm: f32) -> f32 {
        let area = registered.jacobian(self.centre).determinant();
        fwhm / area.abs().sqrt() as f32
    }
}
