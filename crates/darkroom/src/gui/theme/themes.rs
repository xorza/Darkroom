//! [`Themes`]: the theme in each scheme, as the window is given it and as an update reads it.

use palantir::{
    AnimationSpec, Assets, Border, ButtonTheme, ColorScheme, LoadedTheme, Metrics, RgbaF32,
    ShadowGeometry, TextEditTheme, ThemeSet, Window,
};

use crate::gui::theme::app_colors::AppColors;
use crate::gui::theme::badge_colors::BadgeColors;
use crate::gui::theme::bar_theme::BarTheme;
use crate::gui::theme::canvas_theme::CanvasTheme;
use crate::gui::theme::card_theme::CardTheme;
use crate::gui::theme::const_editor_theme::ConstEditorTheme;
use crate::gui::theme::elevation_scale::ElevationScale;
use crate::gui::theme::icon_scale::IconScale;
use crate::gui::theme::inks::Inks;
use crate::gui::theme::palette::Palette;
use crate::gui::theme::port_theme::PortTheme;
use crate::gui::theme::status_colors::StatusColors;
use crate::gui::theme::text_tiers::TextTiers;
use crate::gui::theme::tie_theme::TieTheme;
use crate::gui::theme::tint_scale::TintScale;
use crate::gui::theme::viewer_theme::ViewerTheme;
use crate::gui::theme::{RADIUS, SPACE, STROKE, TEXT, Theme, palantir_bridge};

/// Ayu Graphite in both schemes, built once at launch, so a turn of the scheme rebuilds nothing.
/// The window holds the pair too: a record reads the theme it shows, which fades from one scheme to
/// the other ([`Recorder::theme_part`](palantir::widget::Recorder::theme_part)), and an update the
/// one it settles in ([`Self::settled`]).
#[derive(Debug)]
pub(crate) struct Themes {
    light: SchemeTheme,
    dark: SchemeTheme,
}

/// One scheme's theme: darkroom's own part, and palantir's, which paints its widgets alike.
#[derive(Debug)]
pub(crate) struct SchemeTheme {
    pub(crate) own: Theme,
    pub(crate) palantir: palantir::Theme,
}

impl SchemeTheme {
    /// The two halves from one palette, as some of darkroom's slots are made of palantir's recipes:
    /// the darkroom peer of `palantir::Theme::from_parts`. Dimensions are the same in every scheme;
    /// every color and sub-recipe cascades from the palette, so an edit of it reaches the whole
    /// app.
    pub(crate) fn new(scheme: ColorScheme) -> Self {
        let p = &Palette::load(scheme);
        let colors = AppColors::from_palette(p);
        let (font, space, radius, stroke) = (TEXT, SPACE, RADIUS, STROKE);
        let icon = IconScale::new(&font);
        let elevation = ElevationScale::new(p);
        let tint = TintScale::DEFAULT;
        let ink = Inks::from_palette(p);
        // The palantir half is derived here, not stored on `Palette`: it projects the same roles,
        // and a second copy could drift from the one the rosters read.
        let pal = palantir_bridge::palette(p);
        let card = CardTheme::from_palette(p);
        let status = StatusColors::from_palette(p);
        let metrics = metrics(&elevation);
        let palantir = palantir_bridge::theme(&pal, &metrics, &icon);
        let primary_button = ButtonTheme::accent(&pal, &metrics);
        let bar = BarTheme::over(&palantir.widgets.menu);
        let field_error = error_bordered(&palantir.widgets.text_edit, status.error);
        let const_editor = ConstEditorTheme::new(&pal, &metrics, &palantir.widgets, &tint);
        let text = TextTiers::over(palantir.base.text, &font, &ink);
        let own = Theme {
            canvas: CanvasTheme::from_palette(p, &space),
            tie: TieTheme::from_palette(p, &tint),
            viewer: ViewerTheme::new(p, &space, &ink),
            card,
            port: PortTheme::from_palette(p, &space),
            font,
            text,
            space,
            radius,
            stroke,
            icon,
            elevation,
            tint,
            status,
            colors,
            ink,
            badge: BadgeColors::from_palette(p),
            type_colors: p.type_colors.clone(),
            const_editor,
            flat_text_edit: palantir.widgets.text_edit.flat(),
            field_error,
            bar,
            primary_button,
        };
        Self { own, palantir }
    }

    /// The two as one theme for a window to show.
    pub(crate) fn load(&self, assets: &mut Assets) -> LoadedTheme {
        assets
            .load_theme(ThemeSet::from(self.palantir.clone()).with(self.own.clone()))
            .expect("darkroom's theme names no effect but palantir's own")
    }
}

impl Themes {
    pub(crate) fn new() -> Self {
        Self {
            light: SchemeTheme::new(ColorScheme::Light),
            dark: SchemeTheme::new(ColorScheme::Dark),
        }
    }

    pub(crate) const fn get(&self, scheme: ColorScheme) -> &SchemeTheme {
        match scheme {
            ColorScheme::Light => &self.light,
            ColorScheme::Dark => &self.dark,
        }
    }

    /// Darkroom's theme in the scheme `window` settles in.
    pub(crate) const fn settled(&self, window: &Window) -> &Theme {
        &self.get(window.color_scheme()).own
    }
}

/// The steps palantir's recipes read, so a palantir control lines up with a darkroom one: a
/// field and a button beside it share one height, a menu rounds and casts as every floating
/// surface does. No transition: darkroom's controls snap, so a view saved right after a menu
/// pick pictures the settled window. Refused: overriding palantir's literals field by field after
/// it built its derived recipes, which left the drag value on the old button padding.
const fn metrics(elevation: &ElevationScale) -> Metrics {
    Metrics {
        text: TEXT,
        space: SPACE,
        radius: RADIUS,
        stroke: STROKE,
        float_shadow: ShadowGeometry {
            offset: elevation.floating.offset,
            blur: elevation.floating.blur,
        },
        // Darkroom frosts its own floats, held for the muted ink, and keeps the modal opaque
        // under its scrim (`palantir_bridge::theme`).
        float_material: None,
        transition: AnimationSpec::SNAP,
    }
}

/// `base` with every state's border in `color`, its width kept.
fn error_bordered(base: &TextEditTheme, color: RgbaF32) -> TextEditTheme {
    let mut style = base.clone();
    for look in style.looks.each_mut() {
        look.chrome.paint.border = Border::new(color, look.chrome.paint.border.width);
    }
    style
}
