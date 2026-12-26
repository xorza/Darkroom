//! Per-frame builder ports come from [`Introspect`] fields in lumos. The derived `TYPE_ID` persists
//! in documents, while `DISPLAY_NAME` only labels the wire.
//!
//! [`IntrospectEnum`] cannot express variants with data. For those configs
//! the editor exposes a flat subset of controls and converts it back to the full config.

use common::{Introspect, IntrospectEnum};
use lumos::{
    AutoStretch, BgMode, ColorBalance, ColorMode, ExtractBg, Scnr, ScnrProtection, Stretch,
    StretchMethod,
};

use crate::astro::config::preset::Preset;

/// The pick is the extraction mode; every other field keeps its default.
impl Preset for BgMode {
    type Knobs = ExtractBg;
    type Config = ExtractBg;

    fn config(self) -> ExtractBg {
        ExtractBg {
            mode: self,
            ..Default::default()
        }
    }
}

/// The pick is the protection; the strength keeps its default, full.
impl Preset for ScnrProtection {
    type Knobs = Scnr;
    type Config = Scnr;

    fn config(self) -> Scnr {
        Scnr {
            protection: self,
            ..Default::default()
        }
    }
}

/// Where a color balance's gains come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(
    type_id = "70d57363-9894-43bd-8f8c-3471f68af721",
    name = "Balance Source"
)]
pub(crate) enum BalanceSource {
    /// The balance the image's file states.
    Camera,
    /// The gains beside the pick.
    Gains,
}

/// The knobs behind a [`ColorBalance`].
#[derive(Debug, Clone, Introspect)]
#[config(
    type_id = "b2a9b055-200d-4f43-af72-19af33635589",
    name = "Color Balance"
)]
pub(crate) struct ColorBalanceKnobs {
    #[config(
        help = "Camera takes the white balance the image's file states, Gains the three below."
    )]
    source: BalanceSource,
    #[config(help = "What red is multiplied by under Gains, above 0.")]
    red: f32,
    #[config(help = "What green is multiplied by under Gains, above 0.")]
    green: f32,
    #[config(help = "What blue is multiplied by under Gains, above 0.")]
    blue: f32,
}

impl Default for ColorBalanceKnobs {
    fn default() -> Self {
        Self {
            source: BalanceSource::Camera,
            red: 1.0,
            green: 1.0,
            blue: 1.0,
        }
    }
}

impl From<&ColorBalanceKnobs> for ColorBalance {
    fn from(knobs: &ColorBalanceKnobs) -> Self {
        match knobs.source {
            BalanceSource::Camera => Self::Camera,
            BalanceSource::Gains => Self::Gains {
                red: knobs.red,
                green: knobs.green,
                blue: knobs.blue,
            },
        }
    }
}

/// The pick is the automatic curve; the explicit one is [`HyperbolicStretchKnobs`].
impl Preset for AutoStretch {
    type Knobs = StretchKnobs;
    type Config = Stretch;

    fn config(self) -> Stretch {
        StretchKnobs {
            method: self,
            ..Default::default()
        }
        .into()
    }
}

/// The editable knobs behind a [`Stretch`]; both methods take a `target_bg` and a `shadow_sigmas`
/// that sets their black point.
#[derive(Debug, Clone, Introspect)]
#[config(type_id = "b08bb9a1-db12-43d4-aa57-fe3e3732e917", name = "Stretch")]
pub(crate) struct StretchKnobs {
    #[config(
        help = "The curve that lifts the faint light: an inverse hyperbolic sine, or the midtones curve of a screen preview."
    )]
    method: AutoStretch,
    #[config(help = "The level the background is brought to, between 0 and 1.")]
    target_bg: f32,
    #[config(
        help = "How many sigmas below the background black lies, above 0. A lower one clips more of the shadows."
    )]
    shadow_sigmas: f32,
    #[config(
        help = "Color Preserving stretches the brightness and keeps each hue; Per Channel stretches each channel by itself, which neutralizes the background."
    )]
    color: ColorMode,
}

impl Default for StretchKnobs {
    /// Lumos's automatic presets: [`Stretch::default`]'s auto-asinh, with the
    /// black point and target both automatic methods share.
    fn default() -> Self {
        Self {
            method: AutoStretch::Asinh,
            target_bg: StretchMethod::AUTO_TARGET_BG,
            shadow_sigmas: StretchMethod::AUTO_SHADOW_SIGMAS,
            color: Stretch::default().color,
        }
    }
}

impl From<StretchKnobs> for Stretch {
    fn from(knobs: StretchKnobs) -> Self {
        Self {
            method: StretchMethod::Auto {
                curve: knobs.method,
                shadow_sigmas: knobs.shadow_sigmas,
                target_bg: knobs.target_bg,
            },
            color: knobs.color,
        }
    }
}

/// The knobs behind [`StretchMethod::Ghs`]. Shadows and highlights are kept
/// apart by the symmetry point: lumos refuses a shadow protection above it and a highlight
/// protection below it, and a black point at white.
#[derive(Debug, Clone, Introspect)]
#[config(
    type_id = "f20b71b9-625e-4252-a7a0-2d35a1174ef3",
    name = "Hyperbolic Stretch"
)]
pub(crate) struct HyperbolicStretchKnobs {
    #[config(
        help = "How strong the stretch is: 0 leaves the image as it is. On the logarithmic scale of GHS tools and Siril.",
        min = 0.0,
        max = 10.0
    )]
    strength: f32,
    #[config(
        help = "How closely the contrast gathers about the symmetry point: a higher one spends it on a narrower range of levels, a negative one spreads it into the highlights.",
        min = -5.0,
        max = 15.0
    )]
    local_intensity: f32,
    #[config(
        help = "The level given the most contrast, at or a little under the peak of the sky.",
        min = 0.0,
        max = 1.0
    )]
    symmetry_point: f32,
    #[config(
        help = "Levels below this one keep their contrast to each other, which holds the shadows. At most the symmetry point.",
        min = 0.0,
        max = 1.0
    )]
    shadow_protection: f32,
    #[config(
        help = "Levels above this one keep their contrast to each other, which holds star cores. At least the symmetry point.",
        min = 0.0,
        max = 1.0
    )]
    highlight_protection: f32,
    #[config(
        help = "The level that becomes black before the stretch, below 1.",
        min = 0.0,
        max = 1.0
    )]
    black_point: f32,
    #[config(
        help = "Color Preserving stretches the brightness and keeps each hue; Per Channel stretches each channel by itself."
    )]
    color: ColorMode,
}

impl Default for HyperbolicStretchKnobs {
    /// The curve that changes nothing, as GHS tools open.
    fn default() -> Self {
        Self {
            strength: 0.0,
            local_intensity: 0.0,
            symmetry_point: 0.0,
            shadow_protection: 0.0,
            highlight_protection: 1.0,
            black_point: 0.0,
            color: Stretch::default().color,
        }
    }
}

impl From<&HyperbolicStretchKnobs> for Stretch {
    fn from(knobs: &HyperbolicStretchKnobs) -> Self {
        Self {
            method: StretchMethod::Ghs {
                black_point: knobs.black_point,
                strength: knobs.strength,
                local_intensity: knobs.local_intensity,
                symmetry_point: knobs.symmetry_point,
                shadow_protection: knobs.shadow_protection,
                highlight_protection: knobs.highlight_protection,
            },
            color: knobs.color,
        }
    }
}

#[cfg(test)]
mod tests {
    use common::{Introspect, IntrospectEnum};
    use lumos::{
        AutoStretch, BgMode, ColorBalance, ColorMode, Denoise, ExtractBg, Hdr, LocalContrast,
        Stretch, StretchMethod, Threshold,
    };

    use crate::astro::config::processing::{
        BalanceSource, ColorBalanceKnobs, HyperbolicStretchKnobs, StretchKnobs,
    };

    fn field_names<T: Introspect>() -> Vec<&'static str> {
        T::fields().into_iter().map(|field| field.name).collect()
    }

    /// Declaration order controls the editor's port order. Saved bindings use IDs derived from
    /// field names.
    #[test]
    fn builder_ports_follow_the_lumos_field_order() {
        assert_eq!(
            field_names::<ExtractBg>(),
            [
                "tile_size",
                "degree",
                "mode",
                "reject_above",
                "reject_below",
                "iterations",
                "divide_floor"
            ]
        );
        assert_eq!(
            field_names::<Denoise>(),
            ["scales", "k", "threshold", "strength"]
        );
        assert_eq!(field_names::<Hdr>(), ["scales", "amount"]);
        assert_eq!(
            field_names::<LocalContrast>(),
            ["tiles", "clip_limit", "strength"]
        );
        assert_eq!(
            field_names::<StretchKnobs>(),
            ["method", "target_bg", "shadow_sigmas", "color"]
        );
    }

    /// The variant strings are what a saved graph stores for an enum port, rendered from the
    /// variant names, so a rename in lumos changes what is on disk.
    #[test]
    fn enum_ports_keep_their_stored_variant_names() {
        assert_eq!(BgMode::VARIANTS, ["subtract", "divide"]);
        assert_eq!(Threshold::VARIANTS, ["hard", "soft", "bivariate"]);
        assert_eq!(ColorMode::VARIANTS, ["color_preserving", "per_channel"]);
        assert_eq!(AutoStretch::VARIANTS, ["asinh", "stf"]);
    }

    /// The gains count only where they are picked.
    #[test]
    fn a_color_balance_takes_the_source_it_names() {
        let mut knobs = ColorBalanceKnobs {
            red: 2.0,
            blue: 1.5,
            ..Default::default()
        };
        assert_eq!(ColorBalance::from(&knobs), ColorBalance::Camera);
        knobs.source = BalanceSource::Gains;
        assert_eq!(
            ColorBalance::from(&knobs),
            ColorBalance::Gains {
                red: 2.0,
                green: 1.0,
                blue: 1.5,
            }
        );
    }

    /// Seven distinct values in, the same seven out, each in its own parameter.
    #[test]
    fn each_hyperbolic_knob_reaches_its_parameter() {
        let stretch = Stretch::from(&HyperbolicStretchKnobs {
            strength: 3.0,
            local_intensity: -1.5,
            symmetry_point: 0.25,
            shadow_protection: 0.125,
            highlight_protection: 0.75,
            black_point: 0.0625,
            color: ColorMode::PerChannel,
        });
        assert_eq!(
            stretch.method,
            StretchMethod::Ghs {
                black_point: 0.0625,
                strength: 3.0,
                local_intensity: -1.5,
                symmetry_point: 0.25,
                shadow_protection: 0.125,
                highlight_protection: 0.75,
            }
        );
        assert_eq!(stretch.color, ColorMode::PerChannel);
    }

    #[test]
    fn stretch_default_and_supported_methods_convert_exactly() {
        let default = StretchKnobs::default();
        assert_eq!(default.method, AutoStretch::Asinh);
        assert_eq!(default.color, ColorMode::ColorPreserving);

        let stretch: Stretch = StretchKnobs {
            method: AutoStretch::Stf,
            target_bg: 0.25,
            shadow_sigmas: 2.0,
            color: ColorMode::PerChannel,
        }
        .into();
        assert_eq!(
            stretch.method,
            StretchMethod::Auto {
                curve: AutoStretch::Stf,
                shadow_sigmas: 2.0,
                target_bg: 0.25,
            }
        );
        assert_eq!(stretch.color, ColorMode::PerChannel);

        let stretch: Stretch = StretchKnobs {
            method: AutoStretch::Asinh,
            target_bg: 0.3,
            shadow_sigmas: 1.5,
            color: ColorMode::ColorPreserving,
        }
        .into();
        assert_eq!(
            stretch.method,
            StretchMethod::Auto {
                curve: AutoStretch::Asinh,
                shadow_sigmas: 1.5,
                target_bg: 0.3,
            }
        );
    }
}
