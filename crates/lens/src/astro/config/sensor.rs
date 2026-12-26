//! [`SensorChoice`]: the sensor a node's files are of where they name no color pattern.

use common::IntrospectEnum;
use lumos::{BayerPattern, DecodeConfig, IngestConfig, Mosaic, UndeclaredCfa};

use crate::astro::config::fits_full_scale::FitsFullScale;
use crate::choice::Choice;

/// Lumos's [`UndeclaredCfa`], with the four Bayer patterns named; an X-Trans file states its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, IntrospectEnum)]
#[config(type_id = "5795b61b-ff6b-4317-80f5-45714d78e9a2", name = "Sensor")]
pub(crate) enum SensorChoice {
    #[default]
    Auto,
    Mono,
    #[config(label = "RGGB")]
    Rggb,
    #[config(label = "BGGR")]
    Bggr,
    #[config(label = "GRBG")]
    Grbg,
    #[config(label = "GBRG")]
    Gbrg,
}

impl Choice for SensorChoice {}

impl SensorChoice {
    pub(crate) const DESCRIPTION: &str = "The sensor of FITS files that name no color pattern. Auto takes them as mono and refuses \
         a frame that shows a pattern. A file that names its pattern keeps it.";

    /// How a file is read under this choice and `full_scale`.
    pub(crate) fn decode(self, full_scale: FitsFullScale) -> DecodeConfig {
        let mut decode = DecodeConfig {
            float_scale: full_scale.into(),
            ..DecodeConfig::default()
        };
        decode.fits.undeclared_cfa = self.into();
        decode
    }

    /// How a run reads its frames under this choice and `full_scale`.
    pub(crate) fn ingest(self, full_scale: FitsFullScale) -> IngestConfig {
        IngestConfig {
            decode: self.decode(full_scale),
            ..IngestConfig::default()
        }
    }
}

impl From<SensorChoice> for UndeclaredCfa {
    fn from(choice: SensorChoice) -> Self {
        let bayer = |pattern| Self::Pattern(Mosaic::Bayer(pattern));
        match choice {
            SensorChoice::Auto => Self::Infer,
            SensorChoice::Mono => Self::Mono,
            SensorChoice::Rggb => bayer(BayerPattern::Rggb),
            SensorChoice::Bggr => bayer(BayerPattern::Bggr),
            SensorChoice::Grbg => bayer(BayerPattern::Grbg),
            SensorChoice::Gbrg => bayer(BayerPattern::Gbrg),
        }
    }
}

#[cfg(test)]
mod tests {
    use common::IntrospectEnum;
    use lumos::{BayerPattern, Mosaic, UndeclaredCfa};

    use crate::astro::config::fits_full_scale::FitsFullScale;
    use crate::astro::config::sensor::SensorChoice;

    /// Each pick a graph stores reaches the FITS reader as its own sensor.
    #[test]
    fn each_pick_is_its_sensor() {
        let bayer = |pattern| UndeclaredCfa::Pattern(Mosaic::Bayer(pattern));
        let expected = [
            ("auto", "Auto", UndeclaredCfa::Infer),
            ("mono", "Mono", UndeclaredCfa::Mono),
            ("rggb", "RGGB", bayer(BayerPattern::Rggb)),
            ("bggr", "BGGR", bayer(BayerPattern::Bggr)),
            ("grbg", "GRBG", bayer(BayerPattern::Grbg)),
            ("gbrg", "GBRG", bayer(BayerPattern::Gbrg)),
        ];
        assert_eq!(
            SensorChoice::VARIANTS,
            expected.map(|(variant, ..)| variant)
        );
        assert_eq!(SensorChoice::LABELS, expected.map(|(_, label, _)| label));
        for (variant, _, sensor) in expected {
            let ingest = SensorChoice::from_variant(variant)
                .unwrap()
                .ingest(FitsFullScale::UNSET);
            assert_eq!(ingest.decode.fits.undeclared_cfa, sensor, "{variant}");
        }
    }
}
