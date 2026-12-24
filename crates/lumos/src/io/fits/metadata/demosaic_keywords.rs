//! The keywords that carry through a lumos-written FITS file which demosaic made the image, and the
//! noise of the mosaic it was made from, which no measurement of the interpolated samples gives.

use fits_well::header::{Header, Keyword};

use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::metadata::bg_split::BgSplit;
use crate::image::metadata::derived_facts::DerivedFacts;
use crate::image::metadata::image_provenance::DemosaicProvenance;
use crate::image::metadata::mosaic_noise::MosaicNoise;
use crate::io::fits::error::{FitsLoadError, FitsRefusal};

/// Absent for an image no demosaic made.
const DEMOSAIC: Keyword = Keyword::new("LUMDEMOS");
/// The roots of the noise's keywords, each indexed 1 to 3 by color: all twelve are written, or none.
/// The values are in the samples' own units.
const VARIANCE: Keyword = Keyword::new("LUMMNV");
const READ_SHARE: Keyword = Keyword::new("LUMMNR");
const SKY: Keyword = Keyword::new("LUMMNS");
const PHOTOSITE_SHARE: Keyword = Keyword::new("LUMMNP");
const QUANTIZATION_SIGMA: Keyword = Keyword::new("LUMMNQ");

const NAMES: [(DemosaicProvenance, &str); 5] = [
    (DemosaicProvenance::LumosRcd, "RCD"),
    (
        DemosaicProvenance::LumosMarkesteijn {
            passes: MarkesteijnPasses::One,
        },
        "MARKES1",
    ),
    (
        DemosaicProvenance::LumosMarkesteijn {
            passes: MarkesteijnPasses::Three,
        },
        "MARKES3",
    ),
    (DemosaicProvenance::LibRaw, "LIBRAW"),
    (DemosaicProvenance::CfaDrizzle, "CFADRIZ"),
];

/// How the image came from a mosaic, and the noise that mosaic was measured to hold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DemosaicRecord {
    pub(crate) demosaic: DemosaicProvenance,
    pub(crate) mosaic_noise: Option<MosaicNoise>,
}

impl DemosaicRecord {
    pub(crate) const NONE: Self = Self {
        demosaic: DemosaicProvenance::None,
        mosaic_noise: None,
    };
}

pub(crate) fn write(header: &mut Header, derived: &DerivedFacts) -> fits_well::Result<()> {
    if let Some(provenance) = derived.provenance()
        && let Some((_, name)) = NAMES
            .into_iter()
            .find(|&(demosaic, _)| demosaic == provenance.demosaic)
    {
        header.set(DEMOSAIC, name)?;
    }
    if let Some(noise) = derived.mosaic_noise() {
        for color in 0..3 {
            for (root, value) in [
                (VARIANCE, noise.bg[color].variance),
                (READ_SHARE, noise.bg[color].read_share),
                (SKY, noise.sky[color]),
                (PHOTOSITE_SHARE, noise.photosite_shares[color]),
            ] {
                header.set(root.indexed(color + 1)?, f64::from(value))?;
            }
        }
        header.set_optional(QUANTIZATION_SIGMA, noise.quantization_sigma.map(f64::from))?;
    }
    Ok(())
}

/// The record of a header lumos wrote and no program rewrote since. A name no demosaic has, a noise
/// stated in part, and a value it cannot have are refused.
pub(crate) fn read(header: &Header) -> Result<DemosaicRecord, FitsLoadError> {
    let demosaic = match header.get_text(DEMOSAIC)? {
        None => DemosaicProvenance::None,
        Some(name) => NAMES
            .into_iter()
            .find_map(|(demosaic, named)| (named == name).then_some(demosaic))
            .ok_or_else(|| out_of_range(&DEMOSAIC))?,
    };
    Ok(DemosaicRecord {
        demosaic,
        mosaic_noise: read_noise(header)?,
    })
}

fn read_noise(header: &Header) -> Result<Option<MosaicNoise>, FitsLoadError> {
    let colors =
        |root: Keyword, valid: fn(f32) -> bool| -> Result<[Option<f32>; 3], FitsLoadError> {
            let mut values = [None; 3];
            for (color, value) in values.iter_mut().enumerate() {
                *value = read_value(header, &root.indexed(color + 1)?, valid)?;
            }
            Ok(values)
        };
    let share = |value: f32| (0.0..=1.0).contains(&value);
    let roots = [VARIANCE, READ_SHARE, SKY, PHOTOSITE_SHARE];
    let stated = [
        colors(VARIANCE, |value| value >= 0.0)?,
        colors(READ_SHARE, share)?,
        colors(SKY, |_| true)?,
        colors(PHOTOSITE_SHARE, share)?,
    ];
    if stated.iter().flatten().all(Option::is_none) {
        return Ok(None);
    }
    let mut values = [[0.0; 3]; 4];
    for ((root, stated), values) in roots.into_iter().zip(stated).zip(&mut values) {
        for (color, (stated, value)) in stated.into_iter().zip(values).enumerate() {
            *value = match stated {
                Some(stated) => stated,
                None => {
                    return Err(FitsRefusal::MissingKeyword {
                        keyword: root.indexed(color + 1)?.to_string(),
                    }
                    .into());
                }
            };
        }
    }
    let [variance, read_share, sky, photosite_shares] = values;
    Ok(Some(MosaicNoise {
        bg: [0, 1, 2].map(|color| BgSplit {
            variance: variance[color],
            read_share: read_share[color],
        }),
        sky,
        quantization_sigma: read_value(header, &QUANTIZATION_SIGMA, |sigma| sigma >= 0.0)?,
        photosite_shares,
    }))
}

fn read_value(
    header: &Header,
    keyword: &Keyword,
    valid: fn(f32) -> bool,
) -> Result<Option<f32>, FitsLoadError> {
    header
        .get_real(*keyword)?
        .map(|value| {
            let value = value as f32;
            if value.is_finite() && valid(value) {
                Ok(value)
            } else {
                Err(out_of_range(keyword))
            }
        })
        .transpose()
}

fn out_of_range(keyword: &Keyword) -> FitsLoadError {
    FitsRefusal::KeywordOutOfRange {
        keyword: keyword.to_string(),
    }
    .into()
}
