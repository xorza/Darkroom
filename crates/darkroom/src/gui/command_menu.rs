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

use palantir::{Click, Configure, MenuItem, MenuSeparator};

use crate::gui::command::pane_kind::PaneKind;
use crate::gui::command::sheet::Sheet;
use crate::gui::command::{Availability, Command};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::ui_action::{Ui, UiAction};

#[derive(Clone, Copy, Debug)]
pub(crate) enum MenuRow {
    Command(Command),
    Separator,
    /// Where the bar lists the recent documents, between two separators of its own, one row each.
    /// The bar records them, as only it holds the list.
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
            MenuRow::RecentDocuments,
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

/// Record `rows`, which hold no [`MenuRow::RecentDocuments`], into the open menu, a pick giving
/// what `action` makes of its command. Each row shows its command's label and chord, greyed or left
/// out where it is unavailable in `ctx`, the graph the menu acts on, and checked while in effect.
pub(crate) fn record(
    ui: &mut Ui,
    rows: &[MenuRow],
    ctx: GraphCtx<'_>,
    unavailable: Unavailable,
    action: impl Fn(Command, Click) -> UiAction + Copy + 'static,
) {
    // A separator waits for the row after it, so one never stands first, last or doubled where
    // rows are left out.
    let mut separator_owed = false;
    let mut shown_any = false;
    for row in rows {
        let command = match *row {
            Separator => {
                separator_owed = shown_any;
                continue;
            }
            Row(command) => command,
            MenuRow::RecentDocuments => {
                unreachable!("the bar records the recent documents itself")
            }
        };
        let availability = command.availability(ctx);
        if availability == Availability::Unavailable && unavailable == Unavailable::Hidden {
            continue;
        }
        if separator_owed {
            MenuSeparator::new().show(ui);
            separator_owed = false;
        }
        shown_any = true;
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
