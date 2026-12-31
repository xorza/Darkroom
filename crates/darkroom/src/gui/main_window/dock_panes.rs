//! What darkroom answers about each dock tab: its label and the view it draws.
//!
//! The dock itself is palantir's ([`palantir::DockView`]). Adding a pane kind is a new arm in
//! [`tab_label`] and one in [`DockPanes::body`].

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fmt::Display;
use std::fmt::Formatter;

use glam::Vec2;
use palantir::Recording;
use palantir::widget::Recorder;
use palantir::{
    Configure, DockDrop, DockOperation, DockTabMenu, DockTabs, EditableLabel, InternedStr,
    MenuItem, Panel, Size, SizeSpec, SplitSide, SplitSize, TabChip, WidgetId, fmt,
};
use scenarium::{CompoundId, GraphId, Library};

use crate::core::document::Document;
use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::io::preferences::recent_documents::RecentDocuments;
use crate::gui::command::pane_kind::PaneKind;
use crate::gui::format;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::main_window::start;
use crate::gui::pane::graph_ui::GraphUi;
use crate::gui::pane::graph_ui::canvas_scene::CanvasScenes;
use crate::gui::pane::graph_ui::pane_header;
use crate::gui::pane::image_viewer::{self, ImageViewer, ViewerLook};
use crate::gui::pane::inspector;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::icon_button::IconButton;

/// Everything a pane's body needs, borrowed for one record pass.
#[derive(Debug)]
pub(crate) struct DockPanes<'a> {
    pub(crate) ctx: DocCtx<'a>,
    pub(crate) graph_panes: &'a BTreeMap<GraphId, GraphUi>,
    pub(crate) image_viewers: &'a HashMap<ViewTarget, ImageViewer>,
    pub(crate) recent: &'a RecentDocuments,
    pub(crate) viewer_look: ViewerLook<'a>,
}

/// The name a tab's chip shows, written on demand: a compound's pane names the compound, and an
/// inspector held on a node names it, resolved against `library`.
pub(crate) fn tab_label<'a>(
    document: &'a Document,
    library: &'a Library,
    tab: TabRef,
) -> TabLabel<'a> {
    match tab {
        TabRef::Graph(GraphId::Main) => TabLabel::Plain(pane_header::MAIN),
        TabRef::Graph(GraphId::Compound(id)) => TabLabel::Plain(
            &document
                .graphs
                .compound(id)
                .expect("a compound's pane closes with it")
                .decl
                .name,
        ),
        TabRef::Viewer(ViewTarget::Active) => TabLabel::Plain(PaneKind::Viewer.label()),
        TabRef::Viewer(ViewTarget::Node(program_id)) => TabLabel::Held {
            pane: PaneKind::Viewer,
            name: image_viewer::node_label(document, library, program_id),
        },
        TabRef::Inspector(InspectTarget::Selection) => TabLabel::Plain(PaneKind::Inspector.label()),
        TabRef::Inspector(InspectTarget::Node { addr, .. }) => {
            let name = document
                .node_name(library, addr.graph, addr.node_id)
                .expect("a held inspector closes with its node");
            TabLabel::Held {
                pane: PaneKind::Inspector,
                name,
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum TabLabel<'a> {
    Plain(&'a str),
    Held { pane: PaneKind, name: &'a str },
}

impl Display for TabLabel<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Plain(label) => f.write_str(label),
            Self::Held { pane, name } => write!(f, "{} \u{b7} {name}", pane.label()),
        }
    }
}

impl DockPanes<'_> {
    fn read_only(&self, compound: CompoundId) -> bool {
        let document = self.ctx.document();
        document.read_only(GraphId::Compound(compound)).is_some()
    }
}

impl DockTabs for DockPanes<'_> {
    type Tab = TabRef;

    type Action = UiAction;

    fn label(&mut self, ui: &mut Recorder, tab: TabRef) -> InternedStr {
        let ctx = self.ctx;
        fmt!(ui, "{}", tab_label(ctx.document(), ctx.library(), tab))
    }

    fn body(&mut self, ui: &mut Ui, tab: TabRef, size: Option<Size>) {
        let ctx = self.ctx;
        match tab {
            TabRef::Graph(graph) => {
                let graph_ctx = GraphCtx::of(ctx, graph);
                let pane = self.graph_panes.get(&graph);
                let pane = pane.expect("the update makes the pane of each graph on screen");
                Panel::zstack()
                    .id_salt("graph")
                    .size(SizeSpec::FILL)
                    .show(ui, |ui| {
                        ui.with_singleton(|ui, scenes: &mut CanvasScenes| {
                            pane.record(ui, graph_ctx, scenes.enter(graph_ctx));
                        });
                        let body = graph_ctx.body();
                        // The main graph alone: a compound's holds its boundary nodes.
                        if body.is_empty() && body.ghost_nodes().next().is_none() {
                            start::show(ui, ctx.theme(), self.recent);
                        }
                    });
            }
            TabRef::Inspector(target) => {
                // A held inspector reads its node's graph through the instance it was pinned to;
                // the selection's is the active graph's, through the instance its pane shows.
                let graph_ctx = match &target {
                    InspectTarget::Node { addr, through } => {
                        GraphCtx::of(ctx, addr.graph).through_instance(through.as_ref())
                    }
                    InspectTarget::Selection => GraphCtx::of(ctx, ctx.active()),
                };
                inspector::show(ui, graph_ctx, target);
            }
            TabRef::Viewer(target) => {
                if ctx.document().workspace().shown_in(target).is_none() {
                    image_viewer::nothing_to_show(ui, ctx.theme());
                    return;
                }
                let viewer = self.image_viewers.get(&target);
                let viewer = viewer.expect("the update makes each viewer on screen");
                viewer.show(ui, ctx, self.viewer_look, size.map(Vec2::from));
            }
        }
    }

    /// A pinned tab carries its pin, which a press takes out, as VS Code's does.
    ///
    /// A compound's tab renames it in place: a double click on the chip, or Rename in its menu,
    /// opens an editor of the name, as Excel's sheet tab does
    /// ([rename a worksheet](https://support.microsoft.com/en-us/office/rename-a-worksheet-3f1f7148-ee83-404d-8ef0-9ff99fbad1f9)).
    /// Enter or a blur commits, Escape keeps the name. A read-only compound's opens none, and closes
    /// the one that is open as it turns read-only.
    fn chip(&mut self, ui: &mut Ui, tab: TabRef, chip: &TabChip) {
        let TabRef::Graph(GraphId::Compound(compound)) = tab else {
            if tab.follower().is_some() {
                IconButton::press(
                    Icon::Pin,
                    unpin_wid(tab),
                    chip.text.color,
                    "Pinned to this node — unpin",
                )
                .inline()
                .show(ui, self.ctx.theme())
                .on_click(ui, move |_| UiAction::Unpin(tab));
            }
            chip.show_label(ui);
            return;
        };
        let editor = rename_wid(compound);
        // A label no record shows is swept, its edit with it.
        if self.read_only(compound) || !EditableLabel::is_editing(ui, editor) {
            chip.show_label(ui);
            if !self.read_only(compound) {
                ui.response_for(chip.id)
                    .on_double_click(ui, move |_| UiAction::RenameTab(compound));
            }
            return;
        }
        let name = &self
            .ctx
            .document()
            .graphs
            .compound(compound)
            .expect("a compound's pane closes with it")
            .decl
            .name;
        EditableLabel::new(name.as_str())
            .id(editor)
            .style(&self.ctx.theme().flat_text_edit)
            .max_chars(format::NAME_MAX_CHARS)
            .show(ui)
            .on_commit(ui, move |name| {
                UiAction::Document(DocumentRequest::Compound(CompoundIntent::Rename {
                    id: compound,
                    to: name,
                }))
            });
    }

    fn has_tab_menu(&mut self, _tab: TabRef) -> bool {
        true
    }

    /// The keyboard-free route to the split a chip drag performs.
    fn tab_menu(&mut self, ui: &mut Ui, menu: DockTabMenu<TabRef>) {
        let DockTabMenu { tab, group } = menu;
        if let TabRef::Graph(GraphId::Compound(compound)) = tab {
            MenuItem::new("Rename")
                .disabled(self.read_only(compound))
                .show(ui)
                .on_click(ui, move |_| UiAction::RenameTab(compound));
        }
        for (label, side) in [
            ("Split right", SplitSide::Right),
            ("Split down", SplitSide::Bottom),
        ] {
            MenuItem::new(label).show(ui).on_click(ui, move |_| {
                let to = DockDrop::Split {
                    group,
                    side,
                    size: SplitSize::HALF,
                };
                UiAction::navigate(Navigation::Arrange(DockOperation::MoveTab { tab, to }))
            });
        }
    }
}

/// The pin in the chip of a pinned `tab`.
pub(crate) fn unpin_wid(tab: TabRef) -> WidgetId {
    WidgetId::from_hash(("darkroom.dock.unpin", tab))
}

/// The editor of `compound`'s name in its tab's chip: keyed by the compound, as it has one tab.
pub(crate) fn rename_wid(compound: CompoundId) -> WidgetId {
    WidgetId::from_hash(("darkroom.dock.rename", compound))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use scenarium::{
        Compound, CompoundId, GraphId, InstancePath, Interface, Node, NodeAddr, ProgramId,
    };

    use crate::core::document::inspect_target::InspectTarget;
    use crate::core::document::internals::{DocumentFixture, insert_compound};
    use crate::core::document::tab_ref::TabRef;
    use crate::core::document::view_target::ViewTarget;
    use crate::core::preview_func;
    use crate::gui::main_window::dock_panes::tab_label;

    /// Each tab names what it shows: the main graph's pane "Main", a compound's pane the
    /// compound, and a viewer and a pinned inspector the node inside the compound they show.
    #[test]
    fn a_tab_names_what_it_shows_in_any_graph() {
        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        let mut compound = Compound::new("Denoise", Interface::default());
        let mut preview = Node::from(&preview_func::func(Arc::default()));
        preview.name = Some("Shown".to_owned());
        let shown = compound.graph.add(preview);
        insert_compound(&mut fixture.document, id, compound);
        let instance = fixture.add_instance(id);
        let DocumentFixture { document, library } = fixture;
        let label = |tab| tab_label(&document, &library, tab).to_string();

        assert_eq!(label(TabRef::Graph(GraphId::Main)), "Main");
        assert_eq!(label(TabRef::Graph(GraphId::Compound(id))), "Denoise");
        let path = InstancePath::new(&[instance]);
        assert_eq!(
            label(TabRef::Viewer(ViewTarget::Node(ProgramId::of(path, shown)))),
            "Viewer \u{b7} Shown"
        );
        assert_eq!(label(TabRef::Viewer(ViewTarget::Active)), "Viewer");
        assert_eq!(
            label(TabRef::Inspector(InspectTarget::Node {
                addr: NodeAddr::new(GraphId::Compound(id), shown),
                through: Some(path),
            })),
            "Inspector \u{b7} Shown"
        );
    }
}
