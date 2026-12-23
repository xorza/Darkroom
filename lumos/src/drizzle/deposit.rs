//! [`Deposit`]: which output channels a drizzled frame's samples reach.

use imaginarium::ChannelLayout;

use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::frame::{Frame, Samples};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Deposit {
    /// Each of the frame's channels into the output channel of the same index.
    Channels(ChannelLayout),
    /// A mosaic's one plane, each photosite into the channel of its color alone, as Siril's
    /// CFA drizzle deposits (`cdrizzlebox.c`, `chan = FC_array(...)`): no color is interpolated
    /// from another.
    Mosaic(Mosaic),
}

impl Deposit {
    pub(crate) fn of(image: &Frame<impl Samples>) -> Self {
        match image.sensor_pattern().and_then(CfaType::mosaic) {
            Some(mosaic) => Self::Mosaic(mosaic),
            None => Self::Channels(image.desc().layout()),
        }
    }

    pub(super) const fn output_layout(self) -> ChannelLayout {
        match self {
            Self::Channels(layout) => layout,
            Self::Mosaic(mosaic) => mosaic.color_layout(),
        }
    }

    /// The mosaic whose photosites reach a channel each; `None` for frames whose channels do.
    pub(crate) const fn mosaic(self) -> Option<Mosaic> {
        match self {
            Self::Channels(_) => None,
            Self::Mosaic(mosaic) => Some(mosaic),
        }
    }

    /// The coverage planes of its output: a frame's pixel reaches every channel at once, a mosaic's
    /// photosite its color's alone.
    pub(super) const fn coverage_planes(self) -> usize {
        match self {
            Self::Channels(_) => 1,
            Self::Mosaic(mosaic) => mosaic.color_count(),
        }
    }
}
