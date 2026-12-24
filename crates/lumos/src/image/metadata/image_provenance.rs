//! What a decoder decided, recorded alongside the samples it produced.
//!
//! [`ImageProvenance`] is the record; the enums below are its fields, one per axis of the
//! decision.

use std::fmt;
use std::fmt::{Display, Formatter};

use imaginarium::RasterFormat;
use serde::{Deserialize, Serialize};

use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::metadata::fits_transfer_provenance::FitsTransferProvenance;

/// The source the samples came from, and how its decoder made samples of what it stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SourceProvenance {
    /// A FITS file read by fits-well, its samples divided into the pipeline's `[0, 1]` domain,
    /// recoverable through the image's [`SampleDomain`](crate::SampleDomain).
    Fits(FitsTransferProvenance),
    /// A camera RAW read by LibRaw, its samples above black divided by `maximum − black`.
    CameraRaw,
    /// A raster read by imaginarium.
    Raster {
        format: RasterFormat,
        transfer: RasterTransfer,
    },
}

impl SourceProvenance {
    pub const fn decoder(&self) -> DecoderProvenance {
        match self {
            Self::Fits(_) => DecoderProvenance::FitsWell,
            Self::CameraRaw => DecoderProvenance::LibRaw,
            Self::Raster { .. } => DecoderProvenance::Imaginarium,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DecoderProvenance {
    FitsWell,
    LibRaw,
    Imaginarium,
}

/// How a raster's samples relate to light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RasterTransfer {
    /// Floating-point samples, taken as linear: no TIFF tag lumos reads states a transfer
    /// function, and float samples are how linear data is stored.
    Float,
    /// Samples decoded for display only, whose transfer function is not read.
    Unspecified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorProvenance {
    SensorCfa,
    SensorRgb,
    Monochrome,
    Unspecified,
    UnmanagedRaster { alpha_dropped: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DemosaicProvenance {
    None,
    LumosRcd,
    LumosMarkesteijn {
        passes: MarkesteijnPasses,
    },
    LibRaw,
    /// No demosaic: a CFA drizzle put each photosite into the channel of its color alone.
    CfaDrizzle,
    /// No demosaic: the green photosites as they are, the others filled from their green
    /// neighbours; a plane to register on, not a color image.
    GreenProxy,
}

impl DemosaicProvenance {
    /// How far lumos's demosaic carries a photosite's bound, on each axis, one that reads near the
    /// light and not nothing of it: past this a clipped photosite moves a pixel by under a tenth of
    /// its own noise, where [`Demosaic::support`] bounds the reach of any value. Flagged further
    /// out, a frame whose star clips would leave the stack where it is sound
    /// (`a_clipped_star_moves_nothing_past_the_bounds_reach`). 0 for a frame whose flags no
    /// demosaic of lumos spread.
    ///
    /// [`Demosaic::support`]: crate::image::cfa::demosaic::Demosaic::support
    pub(crate) const fn bound_reach(self) -> usize {
        match self {
            Self::None | Self::LibRaw | Self::CfaDrizzle | Self::GreenProxy => 0,
            Self::LumosRcd => 5,
            Self::LumosMarkesteijn {
                passes: MarkesteijnPasses::One,
            } => 6,
            Self::LumosMarkesteijn {
                passes: MarkesteijnPasses::Three,
            } => 8,
        }
    }
}

/// Which end of the image the first stored row belongs to.
///
/// FITS declares this with `ROWORDER`, and the rows are decoded in file order whatever it says,
/// following Siril's rule that "`ROWORDER` shall not be used to unflip the image data for
/// stacking". Only the color pattern's phase is corrected for it, in the FITS metadata reader's
/// `Placement`, and a written frame states its source's order.
///
/// Two frames of one target declaring different orders load as vertically mirrored images, which
/// registration cannot reconcile (triangle matching rejects a mirrored field by default, and a
/// similarity transform cannot express a reflection), so frames are held to agreeing on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowOrder {
    TopDown,
    /// The first stored row is the bottom: the image is stored upside-down relative to display.
    BottomUp,
}

impl RowOrder {
    /// The FITS `ROWORDER` value for this order: the one spelling the writer emits, the reader
    /// compares and errors print.
    pub(crate) const fn keyword(self) -> &'static str {
        match self {
            Self::TopDown => "TOP-DOWN",
            Self::BottomUp => "BOTTOM-UP",
        }
    }
}

impl Display for RowOrder {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.keyword())
    }
}

/// Decoder decisions that affect the meaning of the returned samples.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageProvenance {
    pub source: SourceProvenance,
    pub color: ColorProvenance,
    /// Whether this load path itself clipped samples.
    pub clipped: bool,
    pub demosaic: DemosaicProvenance,
    /// The source's declared row order; the rows were not reordered to match. See [`RowOrder`].
    pub row_order: RowOrder,
}

#[cfg(test)]
mod tests {
    use common::SerdeFormat;
    use imaginarium::RasterFormat;

    use crate::image::metadata::image_provenance::{RasterTransfer, SourceProvenance};

    /// imaginarium's format writes by its variant name and reads back as itself.
    #[test]
    fn a_raster_source_round_trips_through_ron() {
        let source = SourceProvenance::Raster {
            format: RasterFormat::Jpeg,
            transfer: RasterTransfer::Unspecified,
        };
        let text = SerdeFormat::Ron.serialize(&source).unwrap();
        assert_eq!(
            String::from_utf8(text.clone()).unwrap(),
            "Raster(\n    format: Jpeg,\n    transfer: Unspecified,\n)"
        );
        assert_eq!(
            SerdeFormat::Ron
                .deserialize::<SourceProvenance>(&text)
                .unwrap(),
            source
        );
    }
}
