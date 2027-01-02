//! The palantir-side half of the theme: darkroom's palette projected onto
//! [`palantir::Palette`], and the [`palantir::Theme`] that builds.

use palantir::{Border, FontFamily, HandleShown, Material, TabsTheme, TextStyleOverrides};

use crate::gui::theme;
use crate::gui::theme::icon_scale::{self, IconScale};
use crate::gui::theme::palette::Palette;

/// darkroom's roles as the [`palantir::Palette`] that [`palantir::Theme::from_parts`] wants, so
/// every widget palantir paints reads the same palette as darkroom's own. Two notes on the mapping:
/// - `window_bg` is the window clear and the selected tab chip, the graph canvas, so a chip
///   dissolves into the pane below it; `surround` is the band the top bar and every
///   tab strip sit on.
/// - `element` and `node_bg` are one color by design: nodes and palantir's own surfaces sit on the
///   same tier.
pub(super) const fn palette(p: &Palette) -> palantir::Palette {
    palantir::Palette {
        text: p.text,
        text_muted: p.text_muted,
        text_disabled: p.text_disabled,
        window_bg: p.canvas_bg,
        surround: p.surround_bg,
        element: p.node_bg,
        element_mid: p.element_mid,
        element_strong: p.element_strong,
        // The accent, on the dark scheme 10.06:1 on a node and 8.23:1 on a field's fill, and on
        // the light one past 4.5:1 on each surface, as ayu-graphite solves it: over the 3:1 WCAG
        // 1.4.11 asks of a focus indicator.
        border_focused: p.accent,
        accent: p.accent,
        // The canvas's ink on the accent, as palantir's palettes set it: 15.80:1 on the dark
        // scheme, where the body text read 1.02:1 as an on switch's knob, and past 4.5:1 on the
        // light one, whose accent ayu-graphite solves to clear it on the canvas.
        on_accent: p.canvas_bg,
        shadow: p.shadow,
    }
}

/// Palantir sub-theme for darkroom: every widget recipe built from the palette and `m` via
/// [`palantir::Theme::from_parts`], then the darkroom-only tweaks (a tooltip at the body tier,
/// surround-colored dock seam, the icon set's tab close button, a wider menu with its chords in the
/// monospace face).
///
/// The ambient size is `m`'s body tier, which `from_parts` sets, and no widget look pins a size
/// of its own once the tooltip's caption tier is dropped: a palantir widget then reads the tier
/// every darkroom label at that prominence reads.
pub(super) fn theme(
    p: &palantir::Palette,
    m: &palantir::Metrics,
    icon: &IconScale,
) -> palantir::Theme {
    let mut theme = palantir::Theme::from_parts(p, m);

    // The resting seam paints the surround band, so the gap reads as part of it rather than a
    // dark line; a wider seam does the separating. Hovered/active fill still marks the grab target.
    theme.widgets.splitter.rule = p.surround;
    theme.widgets.splitter.rule_thickness = m.space.xs;

    // The open tab already dissolves into its pane; the cap only tells which strip has the focus.
    theme.widgets.tabs.cap_focused = p.text_muted;
    tab_close(&mut theme.widgets.tabs, icon);

    // A running node's line under its name: thin, and in the busy ink, as the accent is the
    // selection's.
    theme.widgets.progress_bar.fill = p.text;
    theme.widgets.progress_bar.thickness = PROGRESS_LINE_THICKNESS;

    // The one list is the interface table, where moving a port is secondary to setting it, and whose
    // columns stand as far apart as in its rows that do not move.
    theme.widgets.reorderable_list.handle_shown = HandleShown::HoveredOrFocused;
    theme.widgets.reorderable_list.handle_gap = m.space.xs;

    theme.widgets.tooltip.text = TextStyleOverrides::NONE;
    let menu = &mut theme.widgets.menu;
    menu.min_width = MENU_MIN_WIDTH;
    // A chord's hint in the monospace face, as the Keyboard and Mouse page sets every chord.
    menu.item.shortcut = menu.item.shortcut.with_family(FontFamily::MONO);
    // The panel sits inside a rule in the separators' ink, not on palantir's lit border.
    menu.panel.paint.border.color = p.border_soft();
    // Every light-dismiss popup is frosted: the menu panel, which the menus, the node palette and
    // the combo lists wear, a bare popup's panel, the tooltip and the color picker. A modal keeps
    // its opaque panel: its scrim dims and slightly blurs what is behind it, so there is nothing
    // to see through.
    for (panel, material) in [
        (
            &mut theme.widgets.menu.panel,
            &mut theme.widgets.menu.material,
        ),
        (
            &mut theme.widgets.popup.panel,
            &mut theme.widgets.popup.material,
        ),
        (
            &mut theme.widgets.tooltip.panel,
            &mut theme.widgets.tooltip.material,
        ),
        (
            &mut theme.widgets.color_picker.popup.panel,
            &mut theme.widgets.color_picker.popup.material,
        ),
    ] {
        theme::GLASS.dress(panel, material, p.text_muted);
    }
    // A plain box of its own dim while transparency is reduced, as iOS keeps a scrim's dim.
    let dim = theme.widgets.modal.scrim.paint.fill.clone();
    theme.widgets.modal.scrim_material = Some(Material::blur(SCRIM_BLUR).with_fallback(dim));
    theme
}

/// The thickness of a progress bar, which on a node reads as a rule under its name.
pub(crate) const PROGRESS_LINE_THICKNESS: f32 = 2.0;

/// The blur under a modal's scrim, σ in logical px: a slight one, CSS's `blur(4px)` that
/// Tailwind names `backdrop-blur-sm`, so the window behind the dialog softens while its nodes
/// still read through the dim. Refused: the popups' σ 20 frost, which hides what the dialog asks
/// about.
const SCRIM_BLUR: f32 = 4.0;

/// A menu's width floor: room for "Save As…" and its Ctrl+Shift+S hint a gutter apart, so the
/// File, Edit and Graph menus open one width and a short menu does not read as a pill.
const MENU_MIN_WIDTH: f32 = 240.0;

/// The tab close button as the icon set's `Cross`, so it strokes as every icon does, on a
/// control-rounded lift: the top rung, the one fill that shows on a hovered chip as on the
/// canvas-filled selected one, pressed or not. The icon box is the inline tier's, as a node
/// footer's status icon is.
const fn tab_close(tabs: &mut TabsTheme, icon: &IconScale) {
    let close = icon.inline;
    tabs.close_size = close.side();
    tabs.close_glyph_span = icon_scale::cross_span(close.icon);
    tabs.close_glyph_width = icon_scale::stroke_width(close.icon);
    tabs.close.active.chrome.paint.border = Border::NONE;
}
