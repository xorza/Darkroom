use std::fmt;

use lumos::{
    AutoStretch, BgMode, ColorMode, Combine, ExtractBg, RegistrationConfig, Scnr, ScnrProtection,
    StackConfig, StarDetectionConfig, Stretch, StretchMethod,
};
use scenarium::{ConstValue, DynamicValue};

use crate::astro::config::preset::Preset;
use crate::astro::config::processing::StretchKnobs;
use crate::astro::config::stacking::{CombineMethodChoice, DetectionPreset, RegistrationPreset};
use crate::config_node::{ConfigValue, config_data_type};

/// The stored strings and labels the input offers, pinned per family: a stored string is what a
/// saved graph holds, so a rename is a format change. The input is required and wireable, of the
/// detailed config's wire type, and starts on the first pick.
#[test]
fn each_input_offers_its_variants_under_their_labels() {
    fn offered<P: Preset>() -> Vec<(String, &'static str)> {
        let input = P::input("Pick");
        assert!(input.required && !input.const_only);
        assert_eq!(input.data_type, config_data_type::<P::Knobs>());
        assert_eq!(
            input.default_value,
            Some(ConstValue::Enum(P::VARIANTS[0].to_owned()))
        );
        input
            .domain
            .variants()
            .iter()
            .map(|variant| {
                let ConstValue::Enum(name) = &variant.value else {
                    panic!("a preset picks a variant of its enum");
                };
                let label = P::LABELS[P::VARIANTS.iter().position(|v| v == name).unwrap()];
                assert_eq!(variant.label, label);
                (name.clone(), label)
            })
            .collect()
    }
    let names = |offered: Vec<(String, &'static str)>| -> Vec<String> {
        offered.into_iter().map(|(name, _)| name).collect()
    };

    assert_eq!(
        offered::<AutoStretch>(),
        [
            ("asinh".to_owned(), "Auto Asinh"),
            ("stf".to_owned(), "Auto STF")
        ]
    );
    assert_eq!(names(offered::<BgMode>()), ["subtract", "divide"]);
    assert_eq!(
        names(offered::<ScnrProtection>()),
        [
            "average_neutral",
            "additive_mask",
            "maximum_neutral",
            "maximum_mask"
        ]
    );
    assert_eq!(
        names(offered::<DetectionPreset>()),
        [
            "default",
            "wide_field",
            "high_resolution",
            "crowded_field",
            "precise_ground"
        ]
    );
    assert_eq!(
        names(offered::<RegistrationPreset>()),
        ["default", "fast", "precise", "wide_field", "wide_scale"]
    );
    assert_eq!(
        names(offered::<CombineMethodChoice>()),
        ["sigma_clipped", "winsorized", "median", "mean"]
    );
}

/// Each pick builds exactly the lumos preset it names.
#[test]
fn each_pick_builds_the_preset_it_names() {
    let same = |a: &dyn fmt::Debug, b: &dyn fmt::Debug| {
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
    };
    same(&AutoStretch::Asinh.config(), &Stretch::auto_asinh());
    same(&AutoStretch::Stf.config(), &Stretch::auto_stf());
    same(
        &ScnrProtection::AverageNeutral.config(),
        &Scnr::average_neutral(1.0),
    );
    same(
        &ScnrProtection::MaximumNeutral.config(),
        &Scnr::maximum_neutral(1.0),
    );
    same(
        &ScnrProtection::MaximumMask.config(),
        &Scnr::maximum_mask(1.0),
    );
    same(
        &ScnrProtection::AdditiveMask.config(),
        &Scnr::additive_mask(1.0),
    );
    assert_eq!(BgMode::Divide.config().mode, BgMode::Divide);
    same(
        &BgMode::Subtract.config(),
        &ExtractBg {
            mode: BgMode::Subtract,
            ..ExtractBg::default()
        },
    );
    for (pick, preset) in [
        (DetectionPreset::Default, StarDetectionConfig::default()),
        (
            DetectionPreset::WideField,
            StarDetectionConfig::wide_field(),
        ),
        (
            DetectionPreset::HighResolution,
            StarDetectionConfig::high_resolution(),
        ),
        (
            DetectionPreset::CrowdedField,
            StarDetectionConfig::crowded_field(),
        ),
        (
            DetectionPreset::PreciseGround,
            StarDetectionConfig::precise_ground(),
        ),
    ] {
        same(&pick.config(), &preset);
    }
    for (pick, preset) in [
        (RegistrationPreset::Default, RegistrationConfig::default()),
        (RegistrationPreset::Fast, RegistrationConfig::fast()),
        (RegistrationPreset::Precise, RegistrationConfig::precise()),
        (
            RegistrationPreset::WideField,
            RegistrationConfig::wide_field(),
        ),
        (
            RegistrationPreset::WideScale,
            RegistrationConfig::wide_scale(),
        ),
    ] {
        same(&pick.config(), &preset);
    }
    // A pick sets the method at the light preset's σ; the lights keep their policy, and the
    // sigma-clipped pick is the light preset itself.
    assert_eq!(
        CombineMethodChoice::SigmaClipped.config(),
        StackConfig::light()
    );
    for (pick, combine) in [
        (
            CombineMethodChoice::SigmaClipped,
            Combine::sigma_clip(StackConfig::LIGHT_SIGMA),
        ),
        (
            CombineMethodChoice::Winsorized,
            Combine::winsorized(StackConfig::LIGHT_SIGMA),
        ),
        (CombineMethodChoice::Median, Combine::Median),
        (CombineMethodChoice::Mean, Combine::Mean),
    ] {
        assert_eq!(
            pick.config(),
            StackConfig {
                combine,
                ..StackConfig::light()
            },
            "{pick:?}"
        );
    }
}

/// A node left on its first pick runs what its Build node gives with its knobs untouched, so wiring
/// one in changes nothing by itself.
#[test]
fn each_default_pick_is_its_builders_default() {
    fn assert_same<P: Preset<Config: fmt::Debug>>() {
        let pick = P::ALL[0].config();
        let built: P::Config = P::Knobs::default().into();
        assert_eq!(
            format!("{pick:?}"),
            format!("{built:?}"),
            "{}",
            P::DISPLAY_NAME
        );
    }
    assert_same::<AutoStretch>();
    assert_same::<BgMode>();
    assert_same::<ScnrProtection>();
    assert_same::<DetectionPreset>();
    assert_same::<RegistrationPreset>();
    assert_same::<CombineMethodChoice>();
}

#[test]
fn the_input_runs_its_pick_or_its_wired_config() {
    let pick = DynamicValue::from(ConstValue::Enum("stf".to_owned()));
    let picked = AutoStretch::resolve(&pick);
    assert_eq!(picked.method, StretchMethod::auto(AutoStretch::Stf));

    let wired = DynamicValue::from_custom(ConfigValue(StretchKnobs::default()));
    let configured = AutoStretch::resolve(&wired);
    assert_eq!(configured.method, StretchMethod::auto(AutoStretch::Asinh));
    assert_eq!(configured.color, ColorMode::ColorPreserving);
}
