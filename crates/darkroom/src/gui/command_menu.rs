//! The rows of each menu, and the one recorder that draws them.
//!
//! - **Five menus: File, Edit, View, Graph, Help.** View takes the camera and the panes, each
//!   pane checked while it is open, as the Windows guidelines place there the commands that
//!   change the view and not the data
//!   ([menus](https://learn.microsoft.com/en-us/windows/win32/uxguide/cmd-menus)).
//! - **A node's menu is the selection's commands**, each with its chord, as the same guidelines
//!   ask a shortcut menu to repeat the Edit and View rows of the object it opens on.
//! - **Recent documents list in File**, between Open and Save. Refused: a submenu, which palantir
//!   has none of, for a list of ten.

use std::path::Path;

use palantir::{Click, Configure, MenuItem, MenuSeparator, WidgetId, fmt};

use crate::core::document::tab_ref::PaneKind;
use crate::gui::command::{Availability, Command};
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::sheet::Sheet;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::chip::Chip;
use crate::gui::widgets::support;

#[derive(Clone, Copy, Debug)]
pub(crate) enum MenuRow {
    Command(Command),
    Separator,
    /// The recent documents, one row each; nothing where there is none.
    RecentDocuments,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MenuSpec {
    pub(crate) title: &'static str,
    pub(crate) rows: &'static [MenuRow],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unavailable {
    /// Draw it greyed, as a menu of the bar, whose rows hold their places.
    Greyed,
    /// Leave it out, with any separator that would then stand first, last or doubled, as a menu
    /// that opens on an item and lists what that item takes.
    Hidden,
}

use Command as C;
use MenuRow::{Command as Row, Separator};

pub(crate) const MENU_BAR: [MenuSpec; 5] = [
    MenuSpec {
        title: "File",
        rows: &[
            Row(C::NewDocument),
            Row(C::OpenDocument),
            Separator,
            MenuRow::RecentDocuments,
            Separator,
            Row(C::SaveDocument),
            Row(C::SaveDocumentAs),
            Separator,
            Row(C::PackResources),
            Row(C::CancelJob),
            Separator,
            Row(C::ShowSheet(Sheet::Preferences)),
            Separator,
            Row(C::Quit),
        ],
    },
    MenuSpec {
        title: "Edit",
        rows: &[
            Row(C::Undo),
            Row(C::Redo),
            Separator,
            Row(C::Cut),
            Row(C::Copy),
            Row(C::Paste),
            Row(C::Duplicate),
            Row(C::DuplicateWithWires),
            Row(C::Delete),
            Separator,
            Row(C::SelectAll),
            Row(C::Rename),
        ],
    },
    MenuSpec {
        title: "View",
        rows: &[
            Row(C::ZoomIn),
            Row(C::ZoomOut),
            Row(C::ZoomToActual),
            Row(C::ZoomToFit),
            Row(C::ZoomToSelection),
            Separator,
            Row(C::ShowPane(PaneKind::Viewer)),
            Row(C::ShowPane(PaneKind::Inspector)),
            Separator,
            Row(C::FillWindow),
            Row(C::CloseTab),
            Separator,
            Row(C::CopyViewImage),
            Row(C::SaveViewImage),
        ],
    },
    MenuSpec {
        title: "Graph",
        rows: &[
            Row(C::Run),
            Row(C::CancelRun),
            Row(C::RunToSelection),
            Row(C::ViewSelection),
            Row(C::ToggleEvents),
            Row(C::ToggleRunOnChange),
            Separator,
            Row(C::AddNode),
            Row(C::ReplaceNode),
            Separator,
            Row(C::CollapseToCompound),
            Row(C::ExpandCompound),
            Row(C::MakeUnique),
            Row(C::ExportCompound),
            Separator,
            Row(C::SelectGhosts),
            Row(C::RemoveGhosts),
            Row(C::RemoveUnusedCompounds),
        ],
    },
    MenuSpec {
        title: "Help",
        rows: &[Row(C::ShowSheet(Sheet::Keyboard))],
    },
];

/// The menu a right-click on a node opens: the selection's commands.
pub(crate) const NODE_MENU: &[MenuRow] = &[
    Row(C::ViewSelection),
    Row(C::RunToSelection),
    Separator,
    Row(C::Cut),
    Row(C::Copy),
    Row(C::Duplicate),
    Row(C::DuplicateWithWires),
    Row(C::Delete),
    Row(C::Rename),
    Separator,
    Row(C::ReplaceNode),
    Row(C::CollapseToCompound),
    Separator,
    Row(C::OpenCompound),
    Row(C::ExpandCompound),
    Row(C::MakeUnique),
    Row(C::MakeLocal),
    Row(C::ToggleLock),
    Separator,
    Row(C::ShowPane(PaneKind::Inspector)),
];

/// The run chip's context menu: the runs, and when one starts unasked.
pub(crate) const RUN_MENU: &[MenuRow] = &[
    Row(C::Run),
    Row(C::RunToSelection),
    Separator,
    Row(C::ToggleRunOnChange),
];

/// The camera's commands, as a pane's zoom control lists them.
pub(crate) const ZOOM_MENU: &[MenuRow] = &[
    Row(C::ZoomIn),
    Row(C::ZoomOut),
    Separator,
    Row(C::ZoomToActual),
    Row(C::ZoomToFit),
    Row(C::ZoomToSelection),
];

/// Record `rows` into the open menu, a pick of a command giving what `action` makes of it. Each row
/// shows its command's label and chord, greyed or left out where it is unavailable in `ctx`, the
/// graph the menu acts on, and checked while in effect.
pub(crate) fn record(
    ui: &mut Ui,
    rows: &[MenuRow],
    ctx: GraphCtx<'_>,
    unavailable: Unavailable,
    action: impl Fn(Command, Click) -> UiAction + Copy + 'static,
) {
    let mut separators = Separators::default();
    for row in rows {
        let command = match *row {
            Separator => {
                separators.owe();
                continue;
            }
            MenuRow::RecentDocuments => {
                for (place, path) in ctx.app.preferences.recent.iter().enumerate() {
                    separators.settle(ui);
                    recent_row(ui, place, path);
                }
                continue;
            }
            Row(command) => command,
        };
        let availability = command.availability(ctx);
        if availability == Availability::Unavailable && unavailable == Unavailable::Hidden {
            continue;
        }
        separators.settle(ui);
        let mut item = MenuItem::new(command.spec().label)
            .disabled(availability == Availability::Unavailable)
            .selected(availability == Availability::On);
        if let Some(keys) = command.keys() {
            item = item.shortcut_hint(keys);
        }
        item.show(ui)
            .on_click(ui, move |click| action(command, click));
    }
}

/// The chip that raises `command` against `ctx`: its label and its chord as the tooltip, on and
/// disabled as its row in a menu is.
pub(crate) fn chip(ctx: GraphCtx<'_>, wid: WidgetId, command: Command) -> Chip {
    let availability = command.availability(ctx);
    Chip::new(wid, command.spec().label)
        .shortcut(command.keys())
        .selected(availability == Availability::On)
        .disabled(availability == Availability::Unavailable)
}

/// The separators of a menu: each waits for the row after it, so none stands first, last or
/// doubled where rows are left out.
#[derive(Debug, Default)]
struct Separators {
    shown_any: bool,
    owed: bool,
}

impl Separators {
    const fn owe(&mut self) {
        self.owed = self.shown_any;
    }

    /// Draw the one owed, as a row comes after it.
    fn settle(&mut self, ui: &mut Ui) {
        if self.owed {
            MenuSeparator::new().show(ui);
            self.owed = false;
        }
        self.shown_any = true;
    }
}

/// A recent document, its file's name with its folder as the tooltip; a pick opens it through the
/// unsaved-changes prompt.
fn recent_row(ui: &mut Ui, place: usize, path: &Path) {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let label = fmt!(ui, "{}", name.display());
    // By its place, as two folders may hold one name.
    let row = MenuItem::new(label).id_salt(("recent", place)).show(ui);
    // Its path rather than its place, as a save can move the list ahead of the pick. A copy a
    // row while the menu is open.
    let opened = path.to_path_buf();
    row.on_click(ui, move |_| {
        UiAction::App(AppCommand::OpenAt(opened.clone()))
    });
    let folder = path.parent().map(|folder| fmt!(ui, "{}", folder.display()));
    support::tooltip_after(ui, &row, folder);
}
