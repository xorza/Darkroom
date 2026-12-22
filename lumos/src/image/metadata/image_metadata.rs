//! [`ImageMetadata`]: what every image product carries besides its pixels.

use serde::{Deserialize, Serialize};

use crate::image::metadata::derived_facts::DerivedFacts;
use crate::image::metadata::observation_header::ObservationHeader;
use crate::image::metadata::sample_domain::ScaleOrigin;

/// What every image product carries besides its pixels: the source's header, and the facts the
/// pipeline derived of the samples.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImageMetadata {
    pub header: ObservationHeader,
    pub derived: DerivedFacts,
}

impl ImageMetadata {
    /// Electrons per unit of these samples, by the gain the source states.
    pub(crate) fn electrons_per_unit(&self) -> Option<f32> {
        let stated = self.header.egain;
        self.electrons_per_unit_at(stated.filter(|egain| egain.is_finite() && *egain > 0.0))
    }

    /// Electrons per unit of these samples: what a unit is worth in the source's own unit, times
    /// `electrons_per_adu` where that unit is the ADU, which a source that states none is taken to
    /// be in. `None` in any other unit, as a rate or a flux holds no count of electrons.
    pub(crate) fn electrons_per_unit_at(&self, electrons_per_adu: Option<f64>) -> Option<f32> {
        let domain = self
            .derived
            .domain()
            .filter(|domain| domain.origin == ScaleOrigin::Declared)?;
        let unit = domain.unit.as_deref().unwrap_or("adu").to_ascii_lowercase();
        let electrons = match unit.as_str() {
            "electron" | "electrons" | "e-" | "e" => 1.0,
            "adu" | "dn" | "count" | "counts" | "ct" => electrons_per_adu?,
            _ => return None,
        };
        Some((electrons * domain.scale) as f32)
    }
}

#[cfg(test)]
mod tests {
    use crate::image::metadata::derived_facts::DerivedFacts;
    use crate::image::metadata::image_metadata::ImageMetadata;
    use crate::image::metadata::observation_header::ObservationHeader;
    use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};

    /// 1.5 e⁻/ADU over a declared scale of 65535 ADU per unit is 98302.5 electrons per unit. An
    /// assumed scale, a missing domain or a non-positive gain give none. Samples in electrons need
    /// no gain, 65535 whatever it says, and samples in a rate give none.
    #[test]
    fn electrons_per_unit_needs_a_declared_scale_in_a_unit_of_known_electrons() {
        let domain = |origin| SampleDomain {
            scale: 65_535.0,
            origin,
            pedestal: Pedestal::Removed,
            unit: None,
        };
        let in_unit = |unit: &str| SampleDomain {
            unit: Some(unit.to_owned()),
            ..domain(ScaleOrigin::Declared)
        };
        let metadata = |egain, domain| ImageMetadata {
            header: ObservationHeader {
                egain,
                ..Default::default()
            },
            derived: {
                let mut facts = DerivedFacts::default();
                facts.set_domain(domain);
                facts
            },
        };
        assert_eq!(
            metadata(Some(1.5), Some(domain(ScaleOrigin::Declared))).electrons_per_unit(),
            Some(98_302.5)
        );
        for (egain, domain) in [
            (Some(1.5), Some(domain(ScaleOrigin::Assumed))),
            (Some(1.5), None),
            (Some(0.0), Some(domain(ScaleOrigin::Declared))),
            (None, Some(domain(ScaleOrigin::Declared))),
        ] {
            assert_eq!(metadata(egain, domain).electrons_per_unit(), None);
        }
        for (egain, unit, expected) in [
            (Some(2.0), "adu", Some(131_070.0)),
            (Some(2.0), "ADU", Some(131_070.0)),
            (Some(2.0), "count", Some(131_070.0)),
            (None, "adu", None),
            (Some(2.0), "electron", Some(65_535.0)),
            (None, "electron", Some(65_535.0)),
            (Some(2.0), "electron/s", None),
        ] {
            assert_eq!(
                metadata(egain, Some(in_unit(unit))).electrons_per_unit(),
                expected,
                "{egain:?} in {unit}"
            );
        }
    }

    /// A default record states nothing.
    #[test]
    fn a_default_record_states_nothing() {
        let meta = ImageMetadata::default();
        assert!(meta.header.object.is_none());
        assert!(meta.header.camera_white_balance.is_none());
        assert!(meta.derived.provenance().is_none());
    }
}
