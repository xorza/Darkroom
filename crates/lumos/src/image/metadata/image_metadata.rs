//! [`ImageMetadata`]: what every image product carries besides its pixels.

use glam::{DMat2, DVec2};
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
    /// be in. `None` in any other unit, as a rate or a flux holds no count of electrons. A stack in
    /// electrons holds those of all its frames, so its gain is stated as one in ADU is.
    pub(crate) fn electrons_per_unit_at(&self, electrons_per_adu: Option<f64>) -> Option<f32> {
        let domain = self
            .derived
            .domain()
            .filter(|domain| domain.origin == ScaleOrigin::Declared)?;
        let unit = domain.unit.as_deref().unwrap_or("adu").to_ascii_lowercase();
        let electrons = match unit.as_str() {
            "electron" | "electrons" | "e-" | "e" if self.header.stack.is_none() => 1.0,
            "electron" | "electrons" | "e-" | "e" | "adu" | "dn" | "count" | "counts" | "ct" => {
                electrons_per_adu?
            }
            _ => return None,
        };
        Some((electrons * domain.scale) as f32)
    }

    /// This metadata on another grid, `step` how far one pixel there goes along each axis in the
    /// pixels here: the pixel size is that grid's, a side stated for x alone or for y alone taken
    /// for both.
    pub(crate) fn on_grid(&self, step: DMat2) -> Self {
        let mut metadata = self.clone();
        let header = &mut metadata.header;
        let sides = (header.pixel_size_x, header.pixel_size_y);
        if let Some(size) = sides
            .0
            .or(sides.1)
            .zip(sides.1.or(sides.0))
            .map(|(x, y)| DVec2::new(x, y))
        {
            header.pixel_size_x = sides.0.map(|_| (step.x_axis * size).length());
            header.pixel_size_y = sides.1.map(|_| (step.y_axis * size).length());
        }
        metadata
    }

    /// State the gain of a stack that holds `electrons` a unit of these samples, for
    /// [`Self::electrons_per_unit`] to read.
    pub(crate) fn state_stack_gain(&mut self, electrons: Option<f64>) {
        debug_assert!(self.header.stack.is_some());
        let domain = self.derived.domain();
        self.header.egain = domain
            .zip(electrons)
            .map(|(domain, electrons)| electrons / domain.scale);
    }
}

#[cfg(test)]
mod tests {
    use glam::{DMat2, DVec2};

    use crate::image::metadata::derived_facts::DerivedFacts;
    use crate::image::metadata::image_metadata::ImageMetadata;
    use crate::image::metadata::observation_header::ObservationHeader;
    use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
    use crate::image::metadata::stack_record::StackRecord;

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

    /// A stack in electrons holds more of them than its unit says, and reads the gain it states as
    /// one in ADU does: 12.8 of a scale of 65535 is 838848 electrons a unit either way.
    #[test]
    fn a_stack_reads_the_gain_it_states() {
        for unit in ["adu", "electron"] {
            let mut metadata = ImageMetadata::default();
            metadata.derived.set_domain(Some(SampleDomain {
                scale: 65_535.0,
                origin: ScaleOrigin::Declared,
                pedestal: Pedestal::Removed,
                unit: Some(unit.to_owned()),
            }));
            metadata.header.stack = Some(StackRecord::of([&ObservationHeader::default()]));
            metadata.state_stack_gain(Some(838_848.0));
            assert_eq!(metadata.header.egain, Some(12.8), "{unit}");
            assert_eq!(metadata.electrons_per_unit(), Some(838_848.0), "{unit}");
            metadata.state_stack_gain(None);
            assert_eq!(metadata.electrons_per_unit(), None, "{unit}");
        }
    }

    /// A pixel of the new grid is as long as its step over the old one's. The same grid keeps 3.76;
    /// a quarter turn swaps sides of 2 and 4; pixels half as far apart measure half, and a side the
    /// source did not state stays unstated.
    #[test]
    fn a_new_grid_restates_the_pixel_size() {
        let quarter = DMat2::from_cols(DVec2::new(0.0, 1.0), DVec2::new(-1.0, 0.0));
        let half = DMat2::from_diagonal(DVec2::splat(0.5));
        for (sides, step, expected) in [
            (
                (Some(3.76), Some(3.76)),
                DMat2::IDENTITY,
                (Some(3.76), Some(3.76)),
            ),
            ((Some(2.0), Some(4.0)), quarter, (Some(4.0), Some(2.0))),
            ((Some(3.76), None), half, (Some(1.88), None)),
            ((None, None), half, (None, None)),
        ] {
            let mut metadata = ImageMetadata::default();
            (metadata.header.pixel_size_x, metadata.header.pixel_size_y) = sides;
            let header = metadata.on_grid(step).header;
            assert_eq!(
                (header.pixel_size_x, header.pixel_size_y),
                expected,
                "{sides:?}"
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
