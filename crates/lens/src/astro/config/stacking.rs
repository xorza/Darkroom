//! Star detection, registration and stacking have too many nested settings for one node. Each flat
//! projection overrides selected defaults. Round-trip tests pin that subset.

use common::{Introspect, IntrospectEnum};
use lumos::{
    Combine, FwhmMode, ModelChoice, Normalization, RegistrationConfig, SipConfig, StackConfig,
    StarDetectionConfig, TransformModel, Weighting,
};

use crate::astro::config::preset::Preset;

#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "5f3563ab-f65d-4ed2-99ad-c63b9d3377ba")]
pub(crate) enum DetectionPreset {
    Default,
    /// Named by the stars it is for: a wide-field lens gives narrow ones.
    #[config(label = "Wide Stars")]
    WideField,
    HighResolution,
    CrowdedField,
    PreciseGround,
}

impl Preset for DetectionPreset {
    type Knobs = DetectionKnobs;
    type Config = StarDetectionConfig;

    fn config(self) -> StarDetectionConfig {
        match self {
            Self::Default => StarDetectionConfig::default(),
            Self::WideField => StarDetectionConfig::wide_field(),
            Self::HighResolution => StarDetectionConfig::high_resolution(),
            Self::CrowdedField => StarDetectionConfig::crowded_field(),
            Self::PreciseGround => StarDetectionConfig::precise_ground(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "7f6cfead-d076-4529-9a11-5f4da539168d")]
pub(crate) enum RegistrationPreset {
    Default,
    Fast,
    Precise,
    WideField,
    WideScale,
}

impl Preset for RegistrationPreset {
    type Knobs = RegistrationKnobs;
    type Config = RegistrationConfig;

    fn config(self) -> RegistrationConfig {
        match self {
            Self::Default => RegistrationConfig::default(),
            Self::Fast => RegistrationConfig::fast(),
            Self::Precise => RegistrationConfig::precise(),
            Self::WideField => RegistrationConfig::wide_field(),
            Self::WideScale => RegistrationConfig::wide_scale(),
        }
    }
}

/// The star-detection knobs the editor offers, drawn from
/// [`StarDetectionConfig`]'s `extraction`, `fwhm` and `filter` sub-configs.
#[derive(Debug, Clone, Introspect)]
#[config(type_id = "4512544e-537c-4c1c-96ad-e596cc88d60d", name = "Detection")]
pub(crate) struct DetectionKnobs {
    #[config(
        help = "How many sigmas of the background noise a star must stand above it, above 0."
    )]
    sigma_threshold: f32,
    #[config(
        help = "Measures the star width in each light. Off, every star is taken as Expected FWHM wide."
    )]
    measure_fwhm: bool,
    #[config(
        help = "Star width in pixels, above 0 and up to 20: the one used where it is not measured, or cannot be."
    )]
    expected_fwhm: f32,
    #[config(
        help = "The fewest pixels above the threshold that make a star.",
        min = 1
    )]
    min_area: usize,
    #[config(help = "The least signal-to-noise ratio of a star that is kept, above 0.")]
    min_snr: f32,
    #[config(
        help = "How elongated a star may be in any light: 0 is round, 0.866 half as wide as long. A trailed light allows more.",
        min = 0.0,
        max = 1.0
    )]
    eccentricity_floor: f32,
}

impl Default for DetectionKnobs {
    fn default() -> Self {
        Self::of(&StarDetectionConfig::default())
    }
}

impl DetectionKnobs {
    /// The knobs of `config`, a config that runs a matched filter; the rest are left behind.
    const fn of(config: &StarDetectionConfig) -> Self {
        let mode = config
            .fwhm
            .mode
            .expect("a config the editor offers runs a matched filter");
        Self {
            sigma_threshold: config.extraction.sigma_threshold,
            measure_fwhm: matches!(mode, FwhmMode::Auto { .. }),
            expected_fwhm: mode.seed(),
            min_area: config.extraction.min_area,
            min_snr: config.filter.min_snr,
            eccentricity_floor: config.filter.eccentricity_floor,
        }
    }
}

impl From<DetectionKnobs> for StarDetectionConfig {
    fn from(knobs: DetectionKnobs) -> Self {
        let mut config = Self::default();
        config.extraction.sigma_threshold = knobs.sigma_threshold;
        config.fwhm.mode = Some(if knobs.measure_fwhm {
            FwhmMode::Auto {
                fallback: knobs.expected_fwhm,
            }
        } else {
            FwhmMode::Fixed(knobs.expected_fwhm)
        });
        config.extraction.min_area = knobs.min_area;
        config.filter.min_snr = knobs.min_snr;
        config.filter.eccentricity_floor = knobs.eccentricity_floor;
        config
    }
}

/// The registration knobs the editor offers. `sip_enabled` on means
/// [`TransformModel::WithSip`] with the default SIP fit, off [`TransformModel::Plain`].
#[derive(Debug, Clone, Introspect)]
#[config(
    type_id = "63cd4de9-b82f-4829-bea5-391da64e296f",
    name = "Registration"
)]
pub(crate) struct RegistrationKnobs {
    #[config(
        help = "How many of the brightest stars are matched.",
        min = 8,
        max = 2000
    )]
    max_stars: usize,
    #[config(help = "The fewest matched stars that register a light.", min = 4)]
    min_matches: usize,
    #[config(
        help = "How far the side ratios of two star triangles may differ and still match, between 0 and 1."
    )]
    ratio_tolerance: f64,
    #[config(
        help = "The most tries at finding the matches that agree on one transform.",
        min = 1
    )]
    ransac_iterations: usize,
    #[config(
        help = "The largest error of the fit, in pixels, at which a light is still used, above 0."
    )]
    max_rms_error_px: f64,
    #[config(
        help = "Also fits the distortion of the lens, beside the shift, rotation and perspective."
    )]
    sip_enabled: bool,
}

impl Default for RegistrationKnobs {
    fn default() -> Self {
        Self::of(&RegistrationConfig::default())
    }
}

impl RegistrationKnobs {
    const fn of(config: &RegistrationConfig) -> Self {
        Self {
            max_stars: config.matching.max_stars,
            min_matches: config.matching.min_matches,
            ratio_tolerance: config.matching.triangle.ratio_tolerance,
            ransac_iterations: config.ransac.max_iterations,
            max_rms_error_px: config.max_rms_error_px,
            sip_enabled: config.model.sip().is_some(),
        }
    }
}

impl From<RegistrationKnobs> for RegistrationConfig {
    fn from(knobs: RegistrationKnobs) -> Self {
        let mut config = Self::default();
        config.matching.max_stars = knobs.max_stars;
        config.matching.min_matches = knobs.min_matches;
        config.matching.triangle.ratio_tolerance = knobs.ratio_tolerance;
        config.ransac.max_iterations = knobs.ransac_iterations;
        config.max_rms_error_px = knobs.max_rms_error_px;
        config.model = if knobs.sip_enabled {
            TransformModel::WithSip(ModelChoice::Auto, SipConfig::default())
        } else {
            TransformModel::Plain(ModelChoice::Auto)
        };
        config
    }
}

/// Which combination [`CombineKnobs`] builds; the shared `sigma` is its own field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(
    type_id = "0ac16ec1-4a1e-48e9-aff5-17df1ff645bc",
    name = "Combine Method"
)]
pub(crate) enum CombineMethodChoice {
    SigmaClipped,
    Winsorized,
    Median,
    Mean,
}

impl Preset for CombineMethodChoice {
    type Knobs = CombineKnobs;
    type Config = StackConfig;

    fn config(self) -> StackConfig {
        CombineKnobs {
            method: self,
            ..Default::default()
        }
        .into()
    }
}

/// Lumos's [`Weighting`], less the manual weights a graph has no frame list to give.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "a1f9be81-a6f8-44a6-b9c4-7a558e98d1df", name = "Weighting")]
pub(crate) enum WeightingChoice {
    Noise,
    /// Noise weights over each light's star width, for the sharpest stars.
    PointSource,
    Equal,
}

impl From<WeightingChoice> for Weighting {
    fn from(choice: WeightingChoice) -> Self {
        match choice {
            WeightingChoice::Noise => Self::Noise,
            WeightingChoice::PointSource => Self::PointSource,
            WeightingChoice::Equal => Self::Equal,
        }
    }
}

/// The frame-combination knobs the editor offers. `sigma` is read only by the two rejecting
/// methods.
#[derive(Debug, Clone, Introspect)]
#[config(type_id = "843bff16-61ec-47db-9a86-64bb53c9c1cc", name = "Combine")]
pub(crate) struct CombineKnobs {
    #[config(
        help = "How the lights become one pixel: a mean, with or without outliers left out, or the median."
    )]
    method: CombineMethodChoice,
    #[config(
        help = "How many sigmas from the rest a value is left out, above 0. Read by Sigma Clipped and Winsorized."
    )]
    sigma: f32,
    #[config(
        help = "Matches each light to the reference before they combine: Global its sky and scale, Multiplicative its scale alone."
    )]
    normalization: Normalization,
    #[config(
        help = "What a light counts for: Noise by how clean it is, Point Source also by how sharp its stars are, Equal the same for each."
    )]
    weighting: WeightingChoice,
}

impl Default for CombineKnobs {
    /// [`StackConfig::light`] itself: sigma-clipped at [`StackConfig::LIGHT_SIGMA`], global
    /// normalization, noise weights.
    fn default() -> Self {
        Self {
            method: CombineMethodChoice::SigmaClipped,
            sigma: StackConfig::LIGHT_SIGMA,
            normalization: StackConfig::light().normalization,
            weighting: WeightingChoice::Noise,
        }
    }
}

impl From<CombineKnobs> for StackConfig {
    fn from(knobs: CombineKnobs) -> Self {
        let combine = match knobs.method {
            CombineMethodChoice::SigmaClipped => Combine::sigma_clip(knobs.sigma),
            CombineMethodChoice::Winsorized => Combine::winsorized(knobs.sigma),
            CombineMethodChoice::Median => Combine::Median,
            CombineMethodChoice::Mean => Combine::Mean,
        };
        Self {
            combine,
            normalization: knobs.normalization,
            weighting: knobs.weighting.into(),
            ..Self::light()
        }
    }
}

#[cfg(test)]
mod tests {
    use lumos::{
        Combine, ModelChoice, Normalization, RegistrationConfig, SipConfig, StackConfig,
        TransformModel, Weighting,
    };
    use lumos::{FwhmMode, StarDetectionConfig};

    use crate::astro::config::stacking::{
        CombineKnobs, CombineMethodChoice, DetectionKnobs, RegistrationKnobs, WeightingChoice,
    };

    /// Distinct values expose swapped fields on the round trip.
    #[test]
    fn detection_knobs_write_back_the_fields_they_read() {
        let mut config = StarDetectionConfig::default();
        config.extraction.sigma_threshold = 4.5;
        config.extraction.min_area = 7;
        config.filter.min_snr = 12.5;
        config.filter.eccentricity_floor = 0.75;
        for mode in [FwhmMode::Fixed(3.25), FwhmMode::Auto { fallback: 3.25 }] {
            config.fwhm.mode = Some(mode);

            let restored: StarDetectionConfig = DetectionKnobs::of(&config).into();
            assert_eq!(restored.extraction.sigma_threshold, 4.5);
            assert_eq!(restored.extraction.min_area, 7);
            assert_eq!(restored.fwhm.mode, Some(mode));
            assert_eq!(restored.filter.min_snr, 12.5);
            assert_eq!(restored.filter.eccentricity_floor, 0.75);
        }
    }

    #[test]
    fn registration_knobs_write_back_the_fields_they_read() {
        let mut config = RegistrationConfig::default();
        config.matching.max_stars = 250;
        config.matching.min_matches = 9;
        config.matching.triangle.ratio_tolerance = 0.125;
        config.ransac.max_iterations = 1500;
        config.max_rms_error_px = 0.75;

        let restored: RegistrationConfig = RegistrationKnobs::of(&config).into();
        assert_eq!(restored.matching.max_stars, 250);
        assert_eq!(restored.matching.min_matches, 9);
        assert_eq!(restored.matching.triangle.ratio_tolerance, 0.125);
        assert_eq!(restored.ransac.max_iterations, 1500);
        assert_eq!(restored.max_rms_error_px, 0.75);
    }

    /// The one knob that stands for a whole sub-config: on restores the default SIP fit.
    #[test]
    fn registration_sip_flag_stands_for_the_whole_sub_config() {
        let without = RegistrationConfig {
            model: TransformModel::Plain(ModelChoice::Auto),
            ..RegistrationConfig::default()
        };
        let off: RegistrationConfig = RegistrationKnobs::of(&without).into();
        assert!(off.model.sip().is_none());

        let with = RegistrationConfig {
            model: TransformModel::WithSip(ModelChoice::Auto, SipConfig::default()),
            ..RegistrationConfig::default()
        };
        let on: RegistrationConfig = RegistrationKnobs::of(&with).into();
        assert!(on.model.sip().is_some());
    }

    /// Each choice builds its combination, `sigma` reaches the two rejecting methods, and the
    /// policy knobs reach the lights' normalization and weighting.
    #[test]
    fn each_combine_knob_reaches_its_field() {
        let knobs = |method| CombineKnobs {
            method,
            sigma: 2.5,
            ..CombineKnobs::default()
        };
        for (method, combine) in [
            (CombineMethodChoice::SigmaClipped, Combine::sigma_clip(2.5)),
            (CombineMethodChoice::Winsorized, Combine::winsorized(2.5)),
            (CombineMethodChoice::Median, Combine::Median),
            (CombineMethodChoice::Mean, Combine::Mean),
        ] {
            assert_eq!(
                StackConfig::from(knobs(method)),
                StackConfig {
                    combine,
                    ..StackConfig::light()
                },
                "{method:?}"
            );
        }
        assert_ne!(
            StackConfig::from(knobs(CombineMethodChoice::SigmaClipped)).combine,
            Combine::sigma_clip(3.5),
            "sigma has to reach the rejecting methods"
        );

        let unscaled = StackConfig::from(CombineKnobs {
            normalization: Normalization::None,
            weighting: WeightingChoice::Equal,
            ..CombineKnobs::default()
        });
        assert_eq!(
            (unscaled.normalization, unscaled.weighting),
            (Normalization::None, Weighting::Equal)
        );
        let sharpest = StackConfig::from(CombineKnobs {
            weighting: WeightingChoice::PointSource,
            ..CombineKnobs::default()
        });
        assert_eq!(sharpest.weighting, Weighting::PointSource);
        let flat_scaled = StackConfig::from(CombineKnobs {
            normalization: Normalization::Multiplicative,
            ..CombineKnobs::default()
        });
        assert_eq!(flat_scaled.normalization, Normalization::Multiplicative);
    }
}
