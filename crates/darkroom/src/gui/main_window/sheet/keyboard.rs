//! The keyboard page: a section a menu, each command with its chord, then every gesture of the
//! canvas with its keys, read from the tables the menus and the canvas act by, so the page cannot
//! name a key the editor does not read.

use palantir::{
    Align, Configure, Grid, GridScope, InternedStr, Panel, SizeSpec, Text, TextStyle, Track,
    WidgetId, fmt,
};

use crate::gui::command::Command;
use crate::gui::command_menu::{MENU_BAR, MenuRow, MenuSpec};
use crate::gui::pane::graph_ui::canvas_input::CanvasGesture;
use crate::gui::theme::Theme;
use crate::gui::ui_action::Ui;
use crate::gui::widgets::support;

/// The title of the gestures' section, after the menus'.
const CANVAS: &str = "Canvas";

/// The most rows a section holds: its title, then a row for each command or gesture.
const ROWS: [Track; 1 + Command::ALL.len() + CanvasGesture::ALL.len()] =
    [Track::HUG; 1 + Command::ALL.len() + CanvasGesture::ALL.len()];

/// Record the page: the sections side by side, onto a further line where the window is narrower. In
/// one section every row's keys start at one edge, in the monospace face, as a keyboard reference
/// sets its keys. Refused: the keys pushed to the right edge, whose ragged left edge set no two
/// chords' parts under each other.
pub(crate) fn show(ui: &mut Ui, theme: &Theme) {
    Panel::wrap_hstack()
        .id_salt("keyboard")
        .size(SizeSpec::HUG)
        .gap(2.0 * theme.space.xl)
        .line_gap(theme.space.xl)
        .show(ui, |ui| {
            for menu in &MENU_BAR {
                let count = chords(menu).count();
                if count == 0 {
                    continue;
                }
                section(ui, theme, menu.title, count, |grid| {
                    for (row, command) in (1..).zip(chords(menu)) {
                        let keys = command.keys().expect("a listed command has a chord");
                        let keys = fmt!(grid.ui(), "{keys}");
                        line(grid, theme, (menu.title, row), command.spec().label, keys);
                    }
                });
            }
            section(ui, theme, CANVAS, CanvasGesture::ALL.len(), |grid| {
                for (row, gesture) in (1..).zip(CanvasGesture::ALL) {
                    let hint = gesture.hint();
                    let keys = fmt!(grid.ui(), "{}", hint.keys);
                    line(grid, theme, (CANVAS, row), hint.does, keys);
                }
            });
        });
}

/// The commands of `menu` a chord raises, in its order.
fn chords(menu: &MenuSpec) -> impl Iterator<Item = Command> {
    menu.rows.iter().filter_map(|row| match *row {
        MenuRow::Command(command) => command.keys().map(|_| command),
        MenuRow::Separator | MenuRow::RecentDocuments => None,
    })
}

/// One section of `count` lines under its title.
fn section(
    ui: &mut Ui,
    theme: &Theme,
    title: &'static str,
    count: usize,
    lines: impl FnOnce(&mut GridScope<'_, Ui>),
) {
    Grid::new()
        .id_salt(title)
        .size(SizeSpec::HUG)
        .cols(&[Track::HUG, Track::HUG])
        .rows(&ROWS[..=count])
        .gap(theme.space.lg)
        .line_gap(theme.space.sm)
        .show(ui, |grid| {
            grid.cell((0, 0), |ui| {
                Text::new(title)
                    .id_salt("title")
                    .style(&support::heading_text(ui, theme))
                    .show(ui)
            });
            lines(grid);
        });
}

/// One line at `at`, a section's row: what it does, then its keys.
fn line(
    grid: &mut GridScope<'_, Ui>,
    theme: &Theme,
    at: (&'static str, u16),
    does: &'static str,
    keys: InternedStr,
) {
    let (_, row) = at;
    grid.cell((row, 0), |ui| {
        Text::new(does)
            .id(does_wid(at))
            .style(&support::muted_text(ui, theme, theme.font.body))
            .show(ui)
    });
    let style = TextStyle {
        color: theme.ink.text,
        ..support::mono_text(grid.ui(), theme.font.body)
    };
    grid.cell((row, 1), |ui| {
        Text::new(keys)
            .id(keys_wid(at))
            .style(&style)
            .align(Align::LEFT)
            .show(ui)
    });
}

fn does_wid(at: (&'static str, u16)) -> WidgetId {
    WidgetId::from_hash(("darkroom.keyboard.does", at))
}

fn keys_wid(at: (&'static str, u16)) -> WidgetId {
    WidgetId::from_hash(("darkroom.keyboard.keys", at))
}

#[cfg(test)]
mod tests {
    use glam::UVec2;
    use palantir::ColorScheme;

    use crate::gui::command::Command;
    use crate::gui::command_menu::MENU_BAR;
    use crate::gui::main_window::sheet::keyboard::{CANVAS, chords, does_wid, keys_wid, show};
    use crate::gui::pane::graph_ui::canvas_input::CanvasGesture;
    use crate::gui::theme::Theme;
    use crate::gui::ui_action::test_internals;

    /// Each command with a chord stands on the page once, under its menu, and the canvas's gestures
    /// after them. In a section every row's keys start at one left edge, right of every name, and
    /// the sections stand side by side where the window holds them.
    #[test]
    fn a_sections_keys_start_at_one_edge() {
        let mut listed: Vec<Command> = MENU_BAR.iter().flat_map(chords).collect();
        for command in Command::ALL {
            let place = listed.iter().position(|&held| held == command);
            assert_eq!(place.is_some(), command.keys().is_some(), "{command:?}");
            if let Some(place) = place {
                listed.remove(place);
            }
        }
        assert_eq!(listed, [], "none twice");

        let theme = Theme::new(ColorScheme::Dark);
        let mut h = test_internals::mono_harness(UVec2::new(2400, 800));
        h.prime(2, |ui| show(ui, &theme));
        let menus = MENU_BAR
            .iter()
            .map(|menu| (menu.title, chords(menu).count()));
        let mut right = 0.0;
        for (title, count) in menus.chain([(CANVAS, CanvasGesture::ALL.len())]) {
            let mut edges = Vec::new();
            for row in (1..).take(count) {
                let does = h.rect(does_wid((title, row))).expect("a name");
                let keys = h.rect(keys_wid((title, row))).expect("its keys");
                assert!(does.min.x >= right, "{title} {row}: past the last section");
                assert!(does.max().x < keys.min.x, "{title} {row}");
                edges.push(keys);
            }
            assert!(
                edges.iter().all(|keys| keys.min.x == edges[0].min.x),
                "{title}: {edges:?}"
            );
            right = edges
                .iter()
                .fold(right, |right, keys| right.max(keys.max().x));
        }
        assert_eq!(h.rect(keys_wid(("Help", 1))), None, "no chord, no section");
    }
}
