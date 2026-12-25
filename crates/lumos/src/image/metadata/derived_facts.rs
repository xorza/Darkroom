//! [`DerivedFacts`]: what the pipeline knows of an image's samples, and how each step moves it.

use serde::{Deserialize, Serialize};

use crate::image::flags::quality_flags::SATURATION_FRACTION;
use crate::image::metadata::calibration_state::CalibrationState;
use crate::image::metadata::dark_comparison::DarkComparison;
use crate::image::metadata::image_provenance::{DemosaicProvenance, ImageProvenance, RowOrder};
use crate::image::metadata::mosaic_noise::MosaicNoise;
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain};

/// What the pipeline knows of an image's samples beyond the source's header. A decoder states
/// them; a step that changes the samples moves them by one of the named transitions.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DerivedFacts {
    provenance: Option<ImageProvenance>,
    /// What one sample is worth in the source's own terms: span, pedestal and unit.
    ///
    /// `None` for a synthesized image, for a preview raster that declared no domain, and for an image
    /// an edit rescaled ([`Edit::Rescales`]). Two frames
    /// are commensurate when both answer and [`SampleDomain::conversion_to`] relates the answers;
    /// `None` means nothing to compare, not agreement. Calibration updates the pedestal when it
    /// subtracts a master.
    domain: Option<SampleDomain>,
    /// The uncertainty one quantization step adds to a sample, `step / √12`, in the samples' own
    /// units: a lower bound on any sample's noise before a flat divided it.
    ///
    /// Set by a decoder that knows the step (a RAW with a linear curve, an integer FITS) and by
    /// the combine for a master, which states the largest step of its inputs. Calibration leaves
    /// it as it is; the noise model applies the flat's per-pixel scaling where it reads the flat.
    /// A demosaic, an interpolating warp and a drizzle clear it, as each mixes samples.
    quantization_sigma: Option<f32>,
    /// The white noise of the mosaic a demosaic made this frame from, which a measurement of the
    /// frame would understate. `None` for a frame not demosaiced and for a master.
    mosaic_noise: Option<MosaicNoise>,
    /// Whether every saturated pixel is flagged. A RAW decode, a FITS that states a saturation
    /// level, and calibration (before it moves the samples) flag them; otherwise a consumer tests
    /// against [`Self::unflagged_saturation`].
    saturation_flagged: bool,
    /// Whether the source names no color pattern and was taken as mono for that alone.
    pattern_inferred: bool,
    /// The parts of the signal calibration removed, guarding against removing a part twice.
    /// Travels with the frame through demosaic.
    calibration: CalibrationState,
    /// What taking a master holding dark signal from this frame compared (a light's dark, a
    /// flat's flat-dark), or the union over a stack's frames; `None` when none was taken.
    dark_comparison: Option<DarkComparison>,
}

/// What an in-place edit did to the scale of the samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edit {
    /// Values repaired, clamped, denoised or filled in: a unit is worth what it was.
    KeepsScale,
    /// An offset was added or taken: the scale holds, the pedestal is no longer known.
    Shifts,
    /// Multiplied, or mapped by a curve: no one scale relates a sample to the source.
    Rescales,
}

/// The facts a decoder or the combine states; each unset one is unknown or absent.
#[derive(Debug, Clone, Default)]
pub(crate) struct DerivedFactsBuilder {
    facts: DerivedFacts,
}

impl DerivedFactsBuilder {
    pub(crate) fn provenance(mut self, provenance: ImageProvenance) -> Self {
        self.facts.provenance = Some(provenance);
        self
    }

    pub(crate) fn domain(mut self, domain: SampleDomain) -> Self {
        self.facts.domain = Some(domain);
        self
    }

    pub(crate) const fn quantization_sigma(mut self, sigma: Option<f32>) -> Self {
        self.facts.quantization_sigma = sigma;
        self
    }

    pub(crate) const fn mosaic_noise(mut self, noise: Option<MosaicNoise>) -> Self {
        self.facts.mosaic_noise = noise;
        self
    }

    pub(crate) const fn saturation_flagged(mut self, flagged: bool) -> Self {
        self.facts.saturation_flagged = flagged;
        self
    }

    pub(crate) const fn pattern_inferred(mut self, inferred: bool) -> Self {
        self.facts.pattern_inferred = inferred;
        self
    }

    pub(crate) const fn calibration(mut self, calibration: CalibrationState) -> Self {
        self.facts.calibration = calibration;
        self
    }

    pub(crate) const fn dark_comparison(mut self, comparison: Option<DarkComparison>) -> Self {
        self.facts.dark_comparison = comparison;
        self
    }

    pub(crate) fn build(self) -> DerivedFacts {
        self.facts
    }
}

impl DerivedFacts {
    pub(crate) fn builder() -> DerivedFactsBuilder {
        DerivedFactsBuilder::default()
    }

    /// These facts, to restate some of; the combine's master starts from its reference's.
    pub(crate) const fn rebuild(self) -> DerivedFactsBuilder {
        DerivedFactsBuilder { facts: self }
    }

    pub const fn provenance(&self) -> Option<&ImageProvenance> {
        self.provenance.as_ref()
    }

    /// The provenance, to restate what a step made of the samples.
    pub(crate) const fn provenance_mut(&mut self) -> Option<&mut ImageProvenance> {
        self.provenance.as_mut()
    }

    pub const fn domain(&self) -> Option<&SampleDomain> {
        self.domain.as_ref()
    }

    /// Calibration's domain once it subtracted its masters, planned before it moves the samples.
    pub(crate) fn set_domain(&mut self, domain: Option<SampleDomain>) {
        self.domain = domain;
    }

    pub const fn quantization_sigma(&self) -> Option<f32> {
        self.quantization_sigma
    }

    pub const fn mosaic_noise(&self) -> Option<MosaicNoise> {
        self.mosaic_noise
    }

    pub const fn saturation_flagged(&self) -> bool {
        self.saturation_flagged
    }

    /// The level a consumer flags saturation at in samples whose decoder flagged none:
    /// [`SATURATION_FRACTION`] of the normalized full scale. `None` once every saturated pixel is
    /// flagged. It describes the samples as decoded; calibration flags against it first. Of an edited
    /// image it is a guess, which at worst leaves a bright star out of a fit.
    pub(crate) const fn unflagged_saturation(&self) -> Option<f32> {
        if self.saturation_flagged {
            None
        } else {
            Some(SATURATION_FRACTION)
        }
    }

    /// Calibration flagged every saturated pixel, before it moved the samples.
    pub(crate) const fn mark_saturation_flagged(&mut self) {
        self.saturation_flagged = true;
    }

    pub const fn pattern_inferred(&self) -> bool {
        self.pattern_inferred
    }

    /// The source of the samples named no pattern, and the frame was taken as mono.
    pub(crate) const fn mark_pattern_inferred(&mut self) {
        self.pattern_inferred = true;
    }

    pub const fn calibration(&self) -> CalibrationState {
        self.calibration
    }

    /// Calibration removed the parts `removes` names, beside those removed before.
    pub(crate) const fn record_removal(&mut self, removes: CalibrationState) {
        self.calibration = self.calibration.union(removes);
    }

    pub const fn dark_comparison(&self) -> Option<DarkComparison> {
        self.dark_comparison
    }

    /// A master holding dark signal was taken from the frame, compared as `comparison`.
    pub(crate) fn record_dark_comparison(&mut self, comparison: DarkComparison) {
        self.dark_comparison = Some(
            self.dark_comparison
                .map_or(comparison, |recorded| recorded.union(comparison)),
        );
    }

    /// After an `edit` of the samples in place: no noise fact describes the edited samples, and the
    /// domain holds as far as the edit left it.
    pub(crate) fn after_edit(&mut self, edit: Edit) {
        self.quantization_sigma = None;
        self.mosaic_noise = None;
        match edit {
            Edit::KeepsScale => {}
            Edit::Shifts => {
                if let Some(domain) = &mut self.domain {
                    domain.pedestal = Pedestal::Unknown;
                }
            }
            Edit::Rescales => self.domain = None,
        }
    }

    /// After a resample that mixes source samples into each one, as an interpolating warp and a
    /// drizzle do: the quantization step no longer bounds a sample's noise. The mosaic's noise
    /// still describes the source mosaic.
    pub(crate) const fn after_resample(&mut self) {
        self.quantization_sigma = None;
    }

    /// After an interpolation across a mosaic's photosites, from a mosaic measured to hold
    /// `mosaic_noise`: each sample mixes neighbours, so the step's σ no longer bounds it, and the
    /// correlation hides part of the noise from a later measurement.
    pub(crate) const fn after_interpolation(&mut self, mosaic_noise: Option<MosaicNoise>) {
        self.quantization_sigma = None;
        self.mosaic_noise = mosaic_noise;
    }

    /// Which end of the image the first stored row belongs to; `None` for a synthesized image.
    ///
    /// Two frames are the same view only when both answer and the answers match; `None` is
    /// "cannot tell", not agreement.
    pub fn row_order(&self) -> Option<RowOrder> {
        self.provenance
            .as_ref()
            .map(|provenance| provenance.row_order)
    }

    /// Whether these samples came out of a demosaic and so carry its interpolation artifacts. A
    /// monochrome frame and a CFA drizzle do not.
    pub(crate) fn is_demosaiced(&self) -> bool {
        self.provenance
            .as_ref()
            .is_some_and(|provenance| match provenance.demosaic {
                DemosaicProvenance::LumosRcd
                | DemosaicProvenance::LumosMarkesteijn { .. }
                | DemosaicProvenance::LibRaw => true,
                DemosaicProvenance::None | DemosaicProvenance::CfaDrizzle => false,
            })
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::image::metadata::calibration_state::CalibrationState;
    use crate::image::metadata::dark_comparison::DarkComparison;
    use crate::image::metadata::derived_facts::DerivedFacts;
    use crate::image::metadata::image_provenance::ImageProvenance;
    use crate::image::metadata::mosaic_noise::MosaicNoise;

    /// Each fact set directly, for a test's starting state.
    impl DerivedFacts {
        pub(crate) fn set_provenance(&mut self, provenance: Option<ImageProvenance>) {
            self.provenance = provenance;
        }

        pub(crate) const fn set_quantization_sigma(&mut self, sigma: Option<f32>) {
            self.quantization_sigma = sigma;
        }

        pub(crate) const fn set_mosaic_noise(&mut self, noise: Option<MosaicNoise>) {
            self.mosaic_noise = noise;
        }

        pub(crate) const fn set_saturation_flagged(&mut self, flagged: bool) {
            self.saturation_flagged = flagged;
        }

        pub(crate) const fn set_calibration(&mut self, calibration: CalibrationState) {
            self.calibration = calibration;
        }

        pub(crate) const fn set_dark_comparison(&mut self, comparison: Option<DarkComparison>) {
            self.dark_comparison = comparison;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::image::metadata::bg_split::BgSplit;
    use crate::image::metadata::calibration_state::CalibrationState;
    use crate::image::metadata::derived_facts::{DerivedFacts, Edit};
    use crate::image::metadata::mosaic_noise::MosaicNoise;
    use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};

    /// An edit drops both noise facts, a resample the step alone, and an interpolation the step
    /// with the mosaic's noise taken from its argument. Of the domain a repair keeps all, a shift
    /// loses the pedestal and a rescale the whole. Each leaves the facts no rule names.
    #[test]
    fn each_transition_moves_only_the_facts_its_rule_names() {
        let noise = |sigma: f32| MosaicNoise {
            bg: [BgSplit {
                variance: sigma * sigma,
                read_share: 0.5,
            }; 3],
            sky: [0.1; 3],
            quantization_sigma: Some(1e-5),
            photosite_shares: [0.25, 0.5, 0.25],
        };
        let domain = |pedestal| SampleDomain {
            scale: 65_535.0,
            origin: ScaleOrigin::Declared,
            pedestal,
            unit: Some("ADU".to_owned()),
        };
        let decoded = DerivedFacts {
            domain: Some(domain(Pedestal::Removed)),
            quantization_sigma: Some(2e-5),
            mosaic_noise: Some(noise(0.01)),
            saturation_flagged: true,
            calibration: CalibrationState {
                bias: true,
                thermal: false,
                flat: true,
            },
            ..DerivedFacts::default()
        };
        let moved = |transition: &dyn Fn(&mut DerivedFacts)| {
            let mut facts = decoded.clone();
            transition(&mut facts);
            facts
        };

        let edits = [
            (Edit::KeepsScale, Some(domain(Pedestal::Removed))),
            (Edit::Shifts, Some(domain(Pedestal::Unknown))),
            (Edit::Rescales, None),
        ]
        .map(|(edit, expected)| {
            let edited = moved(&|facts| facts.after_edit(edit));
            assert_eq!(edited.quantization_sigma, None, "{edit:?}");
            assert_eq!(edited.mosaic_noise, None, "{edit:?}");
            assert_eq!(edited.domain, expected, "{edit:?}");
            edited
        });

        let resampled = moved(&DerivedFacts::after_resample);
        assert_eq!(resampled.quantization_sigma, None);
        assert_eq!(resampled.mosaic_noise, Some(noise(0.01)));
        assert_eq!(resampled.domain, decoded.domain);

        for measured in [Some(noise(0.02)), None] {
            let interpolated = moved(&|facts| facts.after_interpolation(measured));
            assert_eq!(interpolated.quantization_sigma, None);
            assert_eq!(interpolated.mosaic_noise, measured);
        }

        for facts in edits.into_iter().chain([resampled]) {
            assert!(facts.saturation_flagged);
            assert_eq!(facts.calibration, decoded.calibration);
        }
    }
}
