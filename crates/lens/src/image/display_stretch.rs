//! [`DisplayStretch`]: how a picture of an image maps its samples to the screen.

use common::IntrospectEnum;
use lumos::{AutoStretch, OpError, StretchMethod};

use crate::choice::Choice;

/// How a picture of an image maps its samples to the screen; it never changes them. A linear
/// 32-bit frame shows nearly black as it is, so a look at one takes a screen stretch, as
/// PixInsight's screen transfer function transforms the screen rendition of an image and leaves
/// its pixel data as it is
/// ([STF](https://pixinsight.com/doc/tools/ScreenTransferFunction/ScreenTransferFunction.html)).
/// A preview node's own input, as a Nuke viewer keeps its gain, so its card and its viewers
/// agree, it is saved and undone with the graph, and an 8-bit picture beside a linear frame stays
/// as it is. Refused: one switch for every viewer, which stretches a JPEG with the FITS beside
/// it; an Auto Stretch node before each preview, which puts a display choice into the pipeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "a2400ac8-e657-4a83-8382-ea9b36c15b0c")]
pub enum DisplayStretch {
    #[default]
    Linear,
    /// Through [`DisplayStretch::AUTO`], lumos's screen-transfer stretch.
    Auto,
}

impl DisplayStretch {
    /// The stretch `Auto` applies: lumos's STF, each channel by its own statistics, what
    /// [`ColorMode::PerChannel`](lumos::ColorMode::PerChannel) gives a quick screen preview, which
    /// also neutralizes a cast background as PixInsight's unlinked AutoSTF does.
    pub const AUTO: StretchMethod = StretchMethod::auto(AutoStretch::Stf);
}

impl Choice for DisplayStretch {}

/// Why an image has no stretched picture: the stretch found no background to place, every pixel a
/// fill or of one value, or a median it cannot bring to its target.
#[derive(Debug, thiserror::Error)]
#[error("the auto stretch failed")]
pub struct DisplayStretchError(#[from] OpError);

#[cfg(test)]
mod tests {
    use common::IntrospectEnum;

    use crate::image::display_stretch::DisplayStretch;

    /// The names are what a saved graph holds, so a renamed variant is a format change.
    #[test]
    fn each_stretch_keeps_its_stored_name_and_label() {
        assert_eq!(DisplayStretch::VARIANTS, ["linear", "auto"]);
        assert_eq!(DisplayStretch::LABELS, ["Linear", "Auto"]);
        assert_eq!(DisplayStretch::DISPLAY_NAME, "Display Stretch");
        assert_eq!(DisplayStretch::default(), DisplayStretch::Linear);
    }
}
