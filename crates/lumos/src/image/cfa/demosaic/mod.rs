//! [`Demosaic`]: the demosaic lumos runs on a sensor's mosaic, and what it reads and holds.
//!
//! RCD on a Bayer mosaic (RGGB, BGGR, GRBG, GBRG), Markesteijn on a Fujifilm X-Trans one.

pub(crate) mod balance;
pub(crate) mod bayer;
pub(crate) mod mosaic_view;
pub(crate) mod tiled;
pub(crate) mod xtrans;

use common::{Buffer2, CancelToken};
use imaginarium::{ChannelLayout, PlanarDesc, PlanarImage};

use crate::error::Cancelled;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::demosaic::balance::Balance;
use crate::image::cfa::demosaic::bayer::rcd;
use crate::image::cfa::demosaic::mosaic_view::MosaicView;
use crate::image::cfa::demosaic::xtrans::markesteijn;
use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::cfa::xtrans_pattern::XTransPattern;
use crate::image::metadata::image_provenance::DemosaicProvenance;
use crate::image::metadata::mosaic_noise::MosaicNoise;
use crate::memory::footprint::Footprint;

/// The demosaic of a sensor's frame: none on mono, RCD on a Bayer mosaic, and Markesteijn with its
/// passes on an X-Trans one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Demosaic {
    None,
    Rcd(BayerPattern),
    Markesteijn {
        pattern: XTransPattern,
        passes: MarkesteijnPasses,
    },
}

impl Demosaic {
    pub(crate) const fn of(cfa_type: CfaType, passes: MarkesteijnPasses) -> Self {
        match cfa_type {
            CfaType::Mono => Self::None,
            CfaType::Mosaic(Mosaic::Bayer(pattern)) => Self::Rcd(pattern),
            CfaType::Mosaic(Mosaic::XTrans(pattern)) => Self::Markesteijn { pattern, passes },
        }
    }

    /// `data`, the mosaic, as the planes of its demosaic, its colors balanced by `gains` relative
    /// to green as the kernels read them and the balance taken back out as they write. RCD, which
    /// divides by low-passed samples, reads them raised clear of zero too, by `noise`, the
    /// mosaic's: at a sky of zero green came out 20 % noisier than from one of 2σ, with single pixels
    /// 14σ off.
    pub(crate) fn run(
        self,
        data: Buffer2<f32>,
        gains: [f32; 3],
        noise: Option<&MosaicNoise>,
        cancel: &CancelToken,
    ) -> Result<PlanarImage, Cancelled> {
        let desc = PlanarDesc::new(data.size(), ChannelLayout::Rgb);
        let planes = match self {
            Self::None => return Ok(PlanarImage::new_mono(data)),
            Self::Rcd(pattern) => {
                let balance = noise.map_or_else(
                    || Balance::of_gains(gains),
                    |noise| Balance::raised(gains, noise),
                );
                rcd::demosaic(
                    &MosaicView::new(&data, pattern).with_balance(balance),
                    cancel,
                )?
            }
            Self::Markesteijn { pattern, passes } => markesteijn::demosaic(
                &MosaicView::new(&data, pattern).with_balance(Balance::of_gains(gains)),
                passes,
                cancel,
            )?,
        };
        Ok(PlanarImage::from_planar_channels(desc, planes))
    }

    /// How far the demosaic reads from an output pixel: an input photosite this far away can
    /// change it. Both demosaics decide directions from neighbourhoods of interpolated values, so
    /// the reach is the chained steps', and each further Markesteijn pass interpolates again from
    /// interpolated colors. An impulse on random texture moves pixels up to 10 away by more than
    /// 2⁻¹⁶ of itself for RCD, and changes pixels up to 11 and 16 away for one and three
    /// Markesteijn passes (`the_demosaic_support_bounds_every_impulse_response`).
    pub(crate) const fn support(self) -> usize {
        match self {
            Self::None => 0,
            Self::Rcd(_) => 10,
            Self::Markesteijn {
                passes: MarkesteijnPasses::One,
                ..
            } => 11,
            Self::Markesteijn {
                passes: MarkesteijnPasses::Three,
                ..
            } => 16,
        }
    }

    /// How far the demosaic carries a photosite's bound, one that reads near the light and not
    /// nothing of it: past this a clipped photosite moves a pixel by under a tenth of its own noise,
    /// where [`Self::support`] bounds the reach of any value. Flagged further out, a frame whose
    /// star clips would leave the stack where it is sound
    /// (`a_clipped_star_moves_nothing_past_the_bounds_reach`).
    pub(crate) const fn bound_reach(self) -> usize {
        match self {
            Self::None => 0,
            Self::Rcd(_) => 5,
            Self::Markesteijn {
                passes: MarkesteijnPasses::One,
                ..
            } => 6,
            Self::Markesteijn {
                passes: MarkesteijnPasses::Three,
                ..
            } => 8,
        }
    }

    pub(crate) const fn footprint(self, desc: PlanarDesc, workers: usize) -> Footprint {
        match self {
            Self::None => Footprint::kept(desc.pixel_count().saturating_mul(size_of::<f32>())),
            Self::Rcd(_) => rcd::footprint(desc.size(), workers),
            Self::Markesteijn { passes, .. } => {
                markesteijn::footprint(desc.size(), passes, workers)
            }
        }
    }

    pub(crate) const fn provenance(self) -> DemosaicProvenance {
        match self {
            Self::None => DemosaicProvenance::None,
            Self::Rcd(_) => DemosaicProvenance::LumosRcd,
            Self::Markesteijn { passes, .. } => DemosaicProvenance::LumosMarkesteijn { passes },
        }
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod memory_tests {
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::image::cfa::bayer_pattern::BayerPattern;
    use crate::image::cfa::cfa_type::CfaType;
    use crate::image::cfa::demosaic::Demosaic;
    use crate::image::cfa::demosaic::bayer::rcd;
    use crate::image::cfa::demosaic::xtrans::markesteijn;
    use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
    use crate::image::cfa::mosaic::Mosaic;
    use crate::internals::cfa::XTRANS_PATTERN;
    use crate::memory::footprint::Footprint;

    /// Mono holds its one plane. Both demosaics hold the input, the three output planes and the
    /// tile buffers of each worker, whatever the frame's size: four workers' here.
    #[test]
    fn demosaic_footprint_counts_each_plane_the_kernel_holds() {
        let even = PlanarDesc::new((10, 8), ChannelLayout::Mono);
        let odd = PlanarDesc::new((5, 3), ChannelLayout::Mono);

        let mono = Demosaic::of(CfaType::Mono, MarkesteijnPasses::One).footprint(even, 4);
        assert_eq!(mono, Footprint::kept(80 * 4));

        for (cfa_type, workspace) in [
            (
                CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
                rcd::internals::workspace_bytes(4),
            ),
            (
                CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
                markesteijn::internals::workspace_bytes(MarkesteijnPasses::One, 4),
            ),
        ] {
            for desc in [even, odd] {
                let plane = desc.pixel_count() * 4;
                assert_eq!(
                    Demosaic::of(cfa_type, MarkesteijnPasses::One).footprint(desc, 4),
                    Footprint {
                        kept: 3 * plane,
                        peak: 4 * plane + workspace,
                    },
                    "{cfa_type:?}"
                );
            }
        }
        // Three passes hold eight directions to one pass's four.
        let xtrans = CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN));
        let [one, three] = [MarkesteijnPasses::One, MarkesteijnPasses::Three]
            .map(|passes| Demosaic::of(xtrans, passes).footprint(even, 4).peak);
        assert_eq!(
            three - one,
            markesteijn::internals::workspace_bytes(MarkesteijnPasses::Three, 4)
                - markesteijn::internals::workspace_bytes(MarkesteijnPasses::One, 4)
        );
        assert!(three > one, "the directions are charged");
    }
}
