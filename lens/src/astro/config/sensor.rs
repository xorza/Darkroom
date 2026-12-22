//! [`SensorChoice`]: the sensor a node's files are of where they name no color pattern.

use common::IntrospectEnum;
use lumos::{BayerPattern, IngestConfig, Mosaic, UndeclaredCfa};
use scenarium::ValueVariant;
use scenarium::{ConstValue, DataType, DynamicValue, EnumId, EnumType, InputDecl, LibraryBuilder};

/// Lumos's [`UndeclaredCfa`], with the four Bayer patterns named; an X-Trans file states its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "5795b61b-ff6b-4317-80f5-45714d78e9a2", name = "Sensor")]
pub(crate) enum SensorChoice {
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

impl SensorChoice {
    const ID: EnumId = EnumId::literal(<Self as IntrospectEnum>::TYPE_ID);

    pub(crate) fn register(library: &mut LibraryBuilder) {
        library.add_enum(
            Self::ID,
            EnumType::new(Self::DISPLAY_NAME, Self::VARIANTS.iter().copied()),
        );
    }

    pub(crate) fn input() -> InputDecl {
        let variants = Self::VARIANTS
            .iter()
            .zip(Self::LABELS)
            .map(|(&variant, &label)| {
                ValueVariant::new(label, ConstValue::Enum(variant.to_owned()))
            })
            .collect();
        InputDecl::required("Sensor", DataType::Enum(Self::ID))
            .description(
                "The sensor of FITS files that name no color pattern. Auto takes them as mono and \
                 refuses a frame that shows a pattern. A file that names its pattern keeps it.",
            )
            .variants(variants)
            .default(ConstValue::Enum(Self::Auto.to_variant().to_owned()))
    }

    pub(crate) fn of(value: &DynamicValue) -> Self {
        Self::from_variant(value.required_enum())
            .expect("the load and the edit gate admitted the pick among the enum's variants")
    }

    /// How a run reads its frames under this choice.
    pub(crate) fn ingest(self) -> IngestConfig {
        let mut ingest = IngestConfig::default();
        ingest.decode.fits.undeclared_cfa = self.into();
        ingest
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
            let ingest = SensorChoice::from_variant(variant).unwrap().ingest();
            assert_eq!(ingest.decode.fits.undeclared_cfa, sensor, "{variant}");
        }
    }
}
