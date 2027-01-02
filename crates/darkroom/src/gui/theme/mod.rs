//! [`Theme`]: darkroom's visual palette and layout dimensions, plus the
//! per-widget rosters hanging off it.
//!
//! Every color comes from [`Palette`](palette::Palette), read out of the scheme's generated
//! `assets/ayu-graphite-<scheme>.ron`, and every size from a scale: the type, space, radius and stroke
//! steps, which palantir's recipes read too, and darkroom's icon, elevation and tint scales.
//! Each roster owns a file and builds from the palette and the scales it reads. The
//! palantir-side half lives in [`palantir_bridge`].

pub(crate) mod app_colors;
pub(crate) mod badge_colors;
pub(crate) mod bar_theme;
pub(crate) mod canvas_theme;
pub(crate) mod card_theme;
pub(crate) mod checker;
pub(crate) mod color;
pub(crate) mod const_editor_theme;
pub(crate) mod elevation_scale;
pub(crate) mod hover;
pub(crate) mod icon_scale;
pub(crate) mod inks;
pub(crate) mod palantir_bridge;
pub(crate) mod palette;
pub(crate) mod port_theme;
pub(crate) mod status_colors;
pub(crate) mod text_tiers;
pub(crate) mod themes;
pub(crate) mod tie_theme;
pub(crate) mod tint_scale;
pub(crate) mod type_colors;
pub(crate) mod viewer_theme;

use palantir::widget::{Lerp, ThemePart, ThemeSlots};
use palantir::{
    ButtonTheme, ColorScheme, FloatMaterial, Material, RadiusSteps, RgbaF32, SpaceSteps,
    StrokeSteps, TextEditTheme, TextSteps,
};

use scenarium::DataType;

use crate::gui::theme::app_colors::AppColors;
use crate::gui::theme::badge_colors::BadgeColors;
use crate::gui::theme::bar_theme::BarTheme;
use crate::gui::theme::canvas_theme::CanvasTheme;
use crate::gui::theme::card_theme::CardTheme;
use crate::gui::theme::const_editor_theme::ConstEditorTheme;
use crate::gui::theme::elevation_scale::ElevationScale;
use crate::gui::theme::icon_scale::IconScale;
use crate::gui::theme::inks::Inks;
use crate::gui::theme::port_theme::PortTheme;
use crate::gui::theme::status_colors::StatusColors;
use crate::gui::theme::text_tiers::TextTiers;
use crate::gui::theme::themes::SchemeTheme;
use crate::gui::theme::tie_theme::TieTheme;
use crate::gui::theme::tint_scale::TintScale;
use crate::gui::theme::type_colors::TypeColors;
use crate::gui::theme::viewer_theme::ViewerTheme;

/// Visual palette and layout dimensions for darkroom's UI, a part of the theme the window shows and
/// handed to every UI subtree through [`crate::gui::frame::app_ctx::AppCtx`]. Layout lives here too,
/// so a theme swap restyles geometry as well as color.
///
/// One per scheme, built at launch from that scheme's baked-in [`Palette`](palette::Palette); there
/// is no theme file. [`Themes`](themes::Themes) holds the pair.
#[derive(Clone, Debug, PartialEq, Lerp, ThemeSlots)]
pub(crate) struct Theme {
    /// Font sizes by hierarchy tier: [`TEXT`].
    pub(crate) font: TextSteps,

    pub(crate) text: TextTiers,

    /// The spacing steps every padding, gap and margin reads: [`SPACE`].
    pub(crate) space: SpaceSteps,

    /// Corner radii by the kind of surface: [`RADIUS`].
    pub(crate) radius: RadiusSteps,

    /// Line widths by what the line is: [`STROKE`].
    pub(crate) stroke: StrokeSteps,

    pub(crate) icon: IconScale,

    pub(crate) elevation: ElevationScale,

    pub(crate) tint: TintScale,

    pub(crate) canvas: CanvasTheme,

    pub(crate) tie: TieTheme,
    pub(crate) viewer: ViewerTheme,

    pub(crate) card: CardTheme,

    pub(crate) port: PortTheme,

    pub(crate) status: StatusColors,

    pub(crate) colors: AppColors,

    pub(crate) ink: Inks,

    pub(crate) badge: BadgeColors,

    pub(crate) type_colors: TypeColors,

    pub(crate) const_editor: ConstEditorTheme,

    /// palantir's text edit stripped to its bare surface (no padding, margin, border or fill), so a
    /// field's `Hug` height equals the plain text it replaces: a node title's rename, the palette's
    /// search field.
    pub(crate) flat_text_edit: TextEditTheme,

    /// palantir's text edit with every state's border in the error color, for a field whose value
    /// is broken. Precomputed, so a broken field costs no theme clone per frame.
    pub(crate) field_error: TextEditTheme,

    /// What a floating toolbar wears.
    pub(crate) bar: BarTheme,

    /// A dialog's primary action, the one Return picks: palantir's button filled with the accent.
    /// Darkroom's own slot, as no palantir widget resolves against it.
    pub(crate) primary_button: ButtonTheme,
}

/// [`Theme::row_height`] in body sizes.
const ROW_HEIGHT_EM: f32 = 2.0;

/// A window shows darkroom's theme as it shows palantir's own, so a turn of the scheme fades the
/// canvas with the controls around it.
impl ThemePart for Theme {
    fn stock(scheme: ColorScheme) -> Self {
        Self::new(scheme)
    }
}

impl Theme {
    pub(crate) fn new(scheme: ColorScheme) -> Self {
        SchemeTheme::new(scheme).own
    }

    /// The color a port of `data_type` paints at rest, and the wires touching it; see
    /// [`PortTheme::paint`]. The built-in scalars and the lens image type take a fixed hue each
    /// from [`TypeColors`]; another custom or enum type lands on a ramp slot by its type id, so
    /// distinct types read distinct and stay stable. `Any`, which only an input declares, takes the
    /// untyped input color.
    ///
    /// The hue of a type as if registered: a port's color goes through
    /// [`GraphCtx::port_color`](crate::gui::graph_ctx::GraphCtx::port_color), which gives a type
    /// the library does not register the neutral untyped color instead.
    pub(crate) fn port_color(&self, data_type: DataType) -> RgbaF32 {
        let hues = &self.type_colors;
        let id = match data_type {
            DataType::Any => return self.port.input,
            DataType::Bool => return hues.boolean,
            DataType::Int => return hues.int,
            DataType::Float => return hues.float,
            DataType::String => return hues.string,
            DataType::Dir | DataType::File { .. } => return hues.path,
            DataType::Custom(id) if id == lens::IMAGE_TYPE_ID => return hues.image,
            DataType::Custom(id) => id.as_u128(),
            DataType::Enum(id) => id.as_u128(),
        };
        let slot = id % hues.ramp.len() as u128;
        hues.ramp[usize::try_from(slot).expect("a slot is below the ramp's length")]
    }

    /// The fill of a control that is on, an icon button's or a toolbar chip's: a wash of its
    /// `ink` over the card's fill, a step stronger under the pointer.
    pub(crate) fn on_fill(&self, ink: RgbaF32, hovered: bool) -> RgbaF32 {
        let strength = if hovered {
            self.tint.strong
        } else {
            self.tint.soft
        };
        color::wash(ink, strength, self.card.fill)
    }

    /// The height of a row that holds a field: a node's port row, an inspector's port row. Two
    /// body lines, which clears the tallest field, the inline text edit, at a line and its
    /// padding, about 1.9 body sizes.
    #[inline]
    pub(crate) fn row_height(&self) -> f32 {
        self.font.body * ROW_HEIGHT_EM
    }
}

/// Font sizes by prominence, the Windows Fluent 2 ramp (Caption 12, Body 14, Subtitle 16): two
/// points between tiers, a step the eye resolves. A literal at a call site is a missing tier.
/// palantir reads it too, so its ambient text is the body and no palantir widget shows a size of
/// its own. Refused: 15/13/11, the macOS and KDE body size, which read small on a large screen at
/// scale 1.5; a label a point under the body, which reads as the same size.
const TEXT: TextSteps = TextSteps {
    caption: 12.0,
    body: 14.0,
    title: 16.0,
};

/// A 4 px grid, in steps of 4 to 16 and of 8 past it, with a 2 px step under it for the insets of
/// the densest rows. A literal at a call site is a missing step.
const SPACE: SpaceSteps = SpaceSteps {
    xxs: 2.0,
    xs: 4.0,
    sm: 8.0,
    md: 12.0,
    lg: 16.0,
    xl: 24.0,
};

/// How round a surface is, by what it is. A toolbar pill is concentric with the card-rounded chips
/// inside it at the `xs` padding.
const RADIUS: RadiusSteps = RadiusSteps {
    mark: 2.0,
    control: 4.0,
    card: 10.0,
    float: 14.0,
};

/// The widths every stroke reads, by what the stroke is; a wire's is the canvas's
/// ([`CanvasTheme::wire`]).
const STROKE: StrokeSteps = StrokeSteps {
    hairline: 1.0,
    fine: 1.5,
    line: 2.0,
};

/// The frosted glass the popups and the floating bars wear: its own solid fill at 0.72 alpha over a backdrop
/// blurred by σ 20 logical px, wide enough that a node's title under it reads as color, not as text, and bound so the
/// dimmest ink the surface paints keeps its contrast at 4.5:1, as Fluent puts acrylic under
/// flyouts and in-app surfaces
/// ([in-app acrylic](https://learn.microsoft.com/windows/apps/develop/ui/in-app-acrylic)).
/// Refused: a tint alone, 1.18:1 over a white image; a frosted modal, whose scrim leaves nothing
/// to see through.
pub(super) const GLASS: FloatMaterial = FloatMaterial {
    material: Material::frosted(20.0),
    fill_alpha: 0.72,
};

#[cfg(test)]
mod tests;
