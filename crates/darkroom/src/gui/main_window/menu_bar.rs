//! The window's menus, at the left of the top bar.

use palantir::{Align, Configure, MenuBar, MenuItem, MenuSeparator, SizeSpec, WidgetId, fmt};

use crate::core::io::preferences::recent_documents::RecentDocuments;
use crate::gui::command_menu::{self, MENU_BAR, MenuRow, Unavailable};
use crate::gui::frame::app_command::AppCommand;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::support;

/// [`MENU_BAR`]'s menus, each row a [`Command`](crate::gui::command::Command) raised against
/// `active`, the active graph.
pub(super) fn show(ui: &mut Ui, active: GraphCtx<'_>, recent: &RecentDocuments) {
    let rows = |ui: &mut Ui, rows: &[MenuRow]| {
        command_menu::record(ui, rows, active, Unavailable::Greyed, |command, _| {
            UiAction::Command { command, at: None }
        });
    };
    MenuBar::new()
        .id(wid())
        .size(SizeSpec::HUG)
        .align(Align::LEFT)
        .show(ui, |bar| {
            for spec in &MENU_BAR {
                bar.menu(spec.title, |ui| {
                    // The rows around each recent-documents marker, the list between.
                    let mut parts = spec
                        .rows
                        .split(|row| matches!(row, MenuRow::RecentDocuments));
                    let first = parts.next().expect("a split yields a first part");
                    rows(ui, first);
                    for rest in parts {
                        MenuSeparator::new().show(ui);
                        if recent_rows(ui, recent) {
                            MenuSeparator::new().show(ui);
                        }
                        rows(ui, rest);
                    }
                });
            }
        });
}

/// One row a recent document, its file's name with its folder as the tooltip; a pick opens it
/// through the unsaved-changes prompt. Returns whether any was listed.
fn recent_rows(ui: &mut Ui, recent: &RecentDocuments) -> bool {
    let mut any = false;
    for (idx, path) in recent.iter().enumerate() {
        any = true;
        let name = path.file_name().unwrap_or(path.as_os_str());
        let label = fmt!(ui, "{}", name.display());
        // By its place, as two folders may hold one name.
        let row = MenuItem::new(label).id_salt(("recent", idx)).show(ui);
        // Its path rather than its place, as a save can move the list ahead of the pick. A copy a
        // row while the menu is open.
        let opened = path.to_path_buf();
        row.on_click(ui, move |_| {
            UiAction::App(AppCommand::OpenAt(opened.clone()))
        });
        let folder = path.parent().map(|folder| fmt!(ui, "{}", folder.display()));
        support::tooltip_after(ui, &row, folder);
    }
    any
}

pub(super) fn wid() -> WidgetId {
    WidgetId::from_hash("darkroom.menu_bar")
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use palantir::{InspectedWidget, Key};
    use scenarium::{Compound, CompoundId, GraphId, Interface};

    use crate::core::document::internals::{DocumentFixture, insert_compound};
    use crate::core::document::item_id::ItemId;
    use crate::core::document::tab_ref::TabRef;
    use crate::core::document::viewport::Viewport;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::gui::app::session::test_internals::SessionHarness;
    use crate::gui::command::{Availability, Command};
    use crate::gui::command_menu::{MENU_BAR, MenuRow};
    use crate::gui::frame::app_command::AppCommand;
    use crate::gui::frame::app_ctx::AppCtx;
    use crate::gui::frame::doc_ctx::DocCtx;
    use crate::gui::graph_ctx::GraphCtx;
    use crate::gui::main_window::menu_bar::wid;

    /// The visible widget whose text starts with `label`: a menu row's text is its label, then
    /// its chord.
    fn widget(h: &SessionHarness, label: &str) -> InspectedWidget {
        h.ui.widgets(Some(label))
            .into_iter()
            .find(|widget| widget.text == label || widget.text.starts_with(&format!("{label} ")))
            .unwrap_or_else(|| panic!("no widget reads {label:?}"))
    }

    /// [`widget`] under the bar, where a chip reads as a command's row does.
    fn menu_row(h: &SessionHarness, label: &str) -> InspectedWidget {
        let bar = h.ui.rect(wid()).expect("the bar").max().y;
        h.ui.widgets(Some(label))
            .into_iter()
            .filter(|widget| widget.rect.min.y >= bar)
            .find(|widget| widget.text == label || widget.text.starts_with(&format!("{label} ")))
            .unwrap_or_else(|| panic!("no row reads {label:?}"))
    }

    fn pick(h: &mut SessionHarness, menu: &str, label: &str) -> Vec<AppCommand> {
        h.prime(2);
        let trigger = widget(h, menu).id;
        h.ui.click(trigger);
        h.frame();
        h.prime(2);
        let row = menu_row(h, label).id;
        h.ui.click(row);
        h.frame()
    }

    /// `debug` with each `Id(..)` emptied: two fixtures mint ids of their own.
    fn without_ids(debug: &str) -> String {
        let mut out = String::new();
        let mut rest = debug;
        while let Some(start) = rest.find("Id(") {
            let end = start + rest[start..].find(')').expect("an id closes");
            out.push_str(&rest[..start]);
            out.push_str("Id()");
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        out
    }

    /// What two fixtures with ids of their own can be compared by after an edit: node and
    /// selected-item counts of the main graph, its camera, and the open tabs.
    fn shape(h: &SessionHarness) -> (usize, usize, Viewport, Vec<TabRef>) {
        let document = h.session.open.document();
        (
            document.graphs.main().len(),
            document.main_view.selected.len(),
            document.main_view.viewport,
            document.layout.all_tabs().collect(),
        )
    }

    /// Each row shows its command's label and chord, greyed exactly where the command is
    /// unavailable, and a pick raises what the chord raises.
    #[test]
    fn each_row_is_its_command() {
        // One node, selected and copied, so the selection's commands and Paste are live.
        let fixture = || {
            let mut h = SessionHarness::new(DocumentFixture::probes(1));
            let node_id = h
                .session
                .open
                .document()
                .graphs
                .main()
                .iter()
                .next()
                .unwrap()
                .node_id;
            h.apply(GraphIntent::SetSelection {
                to: [ItemId::Node(node_id)].into(),
            });
            h.prime(2);
            h
        };
        let available = |h: &mut SessionHarness, command: Command| {
            let display = h.ui.window().display();
            let app = AppCtx::new(
                &h.theme,
                &h.library,
                &h.run_state,
                &h.shared,
                h.preferences.run_mode,
                None,
            );
            let doc = DocCtx::new(app, &h.session.open);
            let ctx = GraphCtx::of(doc, GraphId::Main, display);
            command.availability(ctx) != Availability::Unavailable
        };
        let mut swept = 0;
        for spec in &MENU_BAR {
            for row in spec.rows {
                let MenuRow::Command(command) = *row else {
                    continue;
                };
                swept += 1;
                let label = command.spec().label;
                let mut picked = fixture();
                let live = available(&mut picked, command);
                let trigger = widget(&picked, spec.title).id;
                picked.ui.click(trigger);
                picked.frame();
                picked.prime(2);
                let shown = menu_row(&picked, label);
                let text = match command.keys() {
                    Some(keys) => format!("{label} {keys}"),
                    None => label.to_owned(),
                };
                assert_eq!(shown.text, text, "{label} shows its chord");
                assert_eq!(shown.disabled, !live, "{label} greys with its command");
                let Some(keys) = command.keys().filter(|_| live) else {
                    continue;
                };
                picked.ui.click(shown.id);
                let by_pick = picked.frame();
                let mut pressed = fixture();
                pressed.ui.key(keys);
                let by_chord = pressed.frame();
                // An undo by its chord applies in the frame's first phase, and by its row after
                // the pass, where the harness runs no command: its document is the chord's work.
                if !matches!(command, Command::Undo) {
                    assert_eq!(
                        without_ids(&format!("{by_pick:?}")),
                        without_ids(&format!("{by_chord:?}")),
                        "{label}: the row and the chord raise one thing"
                    );
                    assert_eq!(
                        shape(&picked),
                        shape(&pressed),
                        "{label}: the row and the chord edit alike"
                    );
                }
            }
        }
        // File 8, Edit 11, View 10, Graph 13, Help 1.
        assert_eq!(swept, 43, "every command row of the bar");
    }

    /// File lists each recent document by its file's name, newest first, and a pick asks the
    /// shell to open that path.
    #[test]
    fn a_recent_document_opens_by_its_row() {
        let mut h = SessionHarness::new(DocumentFixture::probes(1));
        h.preferences
            .recent
            .note(Path::new("/work/a/first.darkroom"));
        h.preferences
            .recent
            .note(Path::new("/work/b/second.darkroom"));
        h.prime(2);
        let file = widget(&h, "File").id;
        h.ui.click(file);
        h.frame();
        h.prime(2);
        let (first, second) = (widget(&h, "first.darkroom"), widget(&h, "second.darkroom"));
        assert!(second.rect.min.y < first.rect.min.y, "newest first");
        h.ui.click(first.id);
        let commands = h.frame();
        assert_eq!(
            format!("{commands:?}"),
            format!(
                "{:?}",
                [AppCommand::OpenAt(PathBuf::from("/work/a/first.darkroom"))]
            )
        );
    }

    /// Export offers the compound a selected instance places, and waits for one on the main
    /// graph with nothing picked.
    #[test]
    fn export_names_the_selected_instance() {
        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        insert_compound(
            &mut fixture.document,
            id,
            Compound::new("inner", Interface::default()),
        );
        let instance = fixture.add_instance(id);
        let mut h = SessionHarness::new(fixture);
        h.prime(2);
        let graph = widget(&h, "Graph").id;
        h.ui.click(graph);
        h.frame();
        h.prime(2);
        assert!(widget(&h, "Export Compound…").disabled, "nothing picked");
        h.ui.key(Key::Escape);
        h.frame();

        h.apply(GraphIntent::SetSelection {
            to: [ItemId::Node(instance)].into(),
        });
        let commands = pick(&mut h, "Graph", "Export Compound…");
        assert_eq!(
            format!("{commands:?}"),
            format!("{:?}", [AppCommand::Export { compound: id }])
        );
    }

    #[test]
    fn undo_waits_for_an_edit() {
        let mut h = SessionHarness::new(DocumentFixture::probes(1));
        h.prime(2);
        let edit = widget(&h, "Edit").id;
        h.ui.click(edit);
        h.frame();
        h.prime(2);
        assert!(widget(&h, "Undo").disabled, "nothing to undo yet");
        assert!(widget(&h, "Delete").disabled, "nothing selected");

        let node_id = h
            .session
            .open
            .document()
            .graphs
            .main()
            .iter()
            .next()
            .unwrap()
            .node_id;
        h.apply(GraphIntent::SetSelection {
            to: [ItemId::Node(node_id)].into(),
        });
        h.prime(2);
        assert!(!widget(&h, "Undo").disabled, "the selection is an entry");
        assert!(!widget(&h, "Delete").disabled, "one node selected");
    }
}
