//! [`Scnr`]: the residual green cast removed from a color-balanced image.

use common::{Introspect, IntrospectEnum};

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::Edit;
use crate::image::rgb::Rgb;
use crate::image_ops::error::OpError;

/// Remove the residual green cast (Subtractive Chromatic Noise Reduction), as PixInsight's SCNR
/// does. Intended for the stretched, already-color-balanced image. No-op on mono.
///
/// Each protection method gives a full-strength green, and `strength` blends toward it from the
/// original: `G′ = (1 − strength)·G + strength·G_full`, exactly `G` at 0 and `G_full` at 1. For the
/// mask methods that is PixInsight's own `G·(1 − s)·(1 − m) + m·G`, with `G_full = m·G`.
///
/// A cut green darkens its pixel, green holding 72 % of the lightness, so the three channels are then
/// scaled back to the lightness the pixel had, as PixInsight and Siril do unless told not to. A
/// pixel whose green stays is left as it was.
///
/// `type_id` is this config's identity to an introspecting consumer, which stores it, so it is
/// fixed for the life of the type.
#[derive(Debug, Clone, Copy, Introspect)]
#[config(type_id = "cb80e688-a5ed-42fd-9087-6a9639a8b056", name = "SCNR")]
pub struct Scnr {
    #[config(
        help = "How much green a pixel may keep: Neutral caps it by red and blue, Mask dims it where red and blue are faint."
    )]
    pub protection: ScnrProtection,
    /// The blend toward the protection's full-strength green, in `[0, 1]`.
    #[config(
        help = "Share of the green cast removed: 0 leaves the image as it is, 1 removes all of it.",
        min = 0.0,
        max = 1.0
    )]
    pub strength: f32,
    /// Scale a corrected pixel to the Rec. 709 luma it had, holding its hue at white.
    #[config(help = "Brightens each corrected pixel back to the lightness it had.")]
    pub preserve_lightness: bool,
}

/// Which green-removal protection [`Scnr`] applies; each one's full-strength green is on its
/// constructor.
///
/// `type_id` is this enum's identity to an introspecting consumer, which stores it, so it is
/// fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(
    type_id = "662e2432-b685-4b5b-bf05-0041814dc908",
    name = "SCNR Protection"
)]
pub enum ScnrProtection {
    /// See [`Scnr::average_neutral`].
    AverageNeutral,
    /// See [`Scnr::additive_mask`].
    AdditiveMask,
    /// See [`Scnr::maximum_neutral`].
    MaximumNeutral,
    /// See [`Scnr::maximum_mask`].
    MaximumMask,
}

impl Default for Scnr {
    /// Average Neutral at full strength.
    fn default() -> Self {
        Self::average_neutral(1.0)
    }
}

impl Scnr {
    /// Average Neutral: green clamped to the red/blue mean, `G_full = min(G, (R + B)/2)`.
    pub const fn average_neutral(strength: f32) -> Self {
        Self {
            protection: ScnrProtection::AverageNeutral,
            strength,
            preserve_lightness: true,
        }
    }

    /// Maximum Neutral: green clamped to the larger of red and blue, `G_full = min(G, max(R, B))`
    /// — gentler than Average Neutral where one of the two is faint.
    pub const fn maximum_neutral(strength: f32) -> Self {
        Self {
            protection: ScnrProtection::MaximumNeutral,
            strength,
            preserve_lightness: true,
        }
    }

    /// Additive Mask: green attenuated where red and blue are faint, `G_full = m·G` with
    /// `m = min(1, R + B)`: attenuates rather than clamps, so genuine teal (OIII planetary nebulae)
    /// survives.
    pub const fn additive_mask(strength: f32) -> Self {
        Self {
            protection: ScnrProtection::AdditiveMask,
            strength,
            preserve_lightness: true,
        }
    }

    /// Maximum Mask: as Additive Mask with `m = max(R, B)`, which protects less where both are
    /// moderate.
    pub const fn maximum_mask(strength: f32) -> Self {
        Self {
            protection: ScnrProtection::MaximumMask,
            strength,
            preserve_lightness: true,
        }
    }

    /// Remove the residual green cast from `image` in place; a no-op on mono, which has no green
    /// channel.
    ///
    /// # Errors
    /// [`OpError::Config`] if the strength is outside `[0, 1]`.
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "every frame op's `apply` takes `&self`, as the node library's `FrameOp` calls it"
    )]
    pub fn apply(&self, image: &mut LinearImage) -> Result<(), OpError> {
        self.validate()?;
        // A mask is a share of green to keep, so it lies in [0, 1] whatever the channels hold.
        let mask = |m: f32, px: Rgb| m.clamp(0.0, 1.0) * px.g;
        match self.protection {
            ScnrProtection::AverageNeutral => {
                self.correct(image, |px| px.g.min(f32::midpoint(px.r, px.b)));
            }
            ScnrProtection::MaximumNeutral => self.correct(image, |px| px.g.min(px.r.max(px.b))),
            ScnrProtection::AdditiveMask => self.correct(image, |px| mask(px.r + px.b, px)),
            ScnrProtection::MaximumMask => self.correct(image, |px| mask(px.r.max(px.b), px)),
        }
        Ok(())
    }

    /// Take every pixel of `image` toward the green `full_strength` gives it.
    fn correct(self, image: &mut LinearImage, full_strength: impl Fn(Rgb) -> f32 + Sync) {
        let strength = self.strength;
        let cut = |px: Rgb| Rgb {
            g: (1.0 - strength) * px.g + strength * full_strength(px),
            ..px
        };
        if !self.preserve_lightness {
            image.map_rgb(Edit::Rescales, cut);
            return;
        }
        image.map_rgb(Edit::Rescales, |px| {
            let cut = cut(px);
            let luma = cut.luma();
            let lit = cut.scale_in_display(px.luma() / luma);
            // A pixel cut to black or below has no hue to carry the lightness. Each channel selects
            // rather than the pixel branching, as noise sets which way a pixel goes, and a branch on
            // it is mispredicted.
            let keep = cut.g == px.g || luma <= 0.0;
            Rgb {
                r: if keep { cut.r } else { lit.r },
                g: if keep { cut.g } else { lit.g },
                b: if keep { cut.b } else { lit.b },
            }
        });
    }

    fn validate(self) -> Result<(), InvalidConfigField> {
        ConfigField::new("SCNR strength", self.strength)
            .finite_and("finite and in [0, 1]", |value| (0.0..=1.0).contains(&value))
    }
}
