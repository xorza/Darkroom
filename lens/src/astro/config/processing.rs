//! Per-frame builder ports come from [`Introspect`] fields in lumos. The derived `TYPE_ID` persists
//! in documents, while `DISPLAY_NAME` only labels the wire.
//!
//! [`IntrospectEnum`](common::IntrospectEnum) cannot express variants with data. For those configs
//! the editor exposes a flat subset of controls and converts it back to the full config.

use common::Introspect;
use lumos::{
    AutoStretch, BgMode, ColorMode, ExtractBg, Scnr, ScnrProtection, Stretch, StretchMethod,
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

/// The pick is the automatic curve; the explicit ones, `Asinh` and `Ghs`, are not offered, as each
/// carries its own parameter set.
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
    method: AutoStretch,
    target_bg: f32,
    shadow_sigmas: f32,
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

#[cfg(test)]
mod tests {
    use common::{Introspect, IntrospectEnum};
    use lumos::{
        AutoStretch, BgMode, ColorMode, Denoise, ExtractBg, Hdr, LocalContrast, Stretch,
        StretchMethod, Threshold,
    };

    use crate::astro::config::processing::StretchKnobs;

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
