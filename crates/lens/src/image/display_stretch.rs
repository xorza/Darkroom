//! [`DisplayStretch`]: how a picture of an image maps its samples to the screen.

use common::IntrospectEnum;
use lumos::{AutoStretch, ColorMode, FrameDescError, OpError, Stretch, StretchMethod};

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
    /// The stretch `Auto` applies: lumos's STF, each channel by its own statistics, the mode its
    /// [`ColorMode::PerChannel`] gives a quick screen preview, which also neutralizes a cast
    /// background as PixInsight's unlinked AutoSTF does.
    pub const AUTO: Stretch = Stretch {
        method: StretchMethod::auto(AutoStretch::Stf),
        color: ColorMode::PerChannel,
    };
}

impl Choice for DisplayStretch {}

/// Why an image has no stretched picture.
#[derive(Debug, thiserror::Error)]
pub enum DisplayStretchError {
    /// A side past what a `lumos` frame holds, which the stretch reads.
    #[error("the image is no frame the stretch reads")]
    Frame(#[source] FrameDescError),
    /// The stretch found no background to place: every pixel a fill, or one flat value.
    #[error("the auto stretch failed")]
    Stretch(#[source] OpError),
}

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
