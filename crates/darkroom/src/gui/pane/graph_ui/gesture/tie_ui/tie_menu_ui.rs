//! [`TieMenuUi`]: the menu a right-click on a tie opens. `crates/darkroom/AGENTS.md`, "Wire ties",
//! "One wire leaves through the tie's menu", holds the decision.

use crate::gui::ui_action::{Ui, UiAction};
use palantir::{Configure, InternedStr, MenuItem, MenuSeparator, fmt};

use crate::core::document::tie::{TieAngle, TieId};
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::frame::canvas_action::CanvasMenu;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::gesture::item_menu::ItemMenu;
use crate::gui::pane::graph_ui::gesture::tie_ui::tie_widget::{AngleSnap, knob_angle};
use crate::gui::pane::graph_ui::scene::tie_layout::TieLayout;

/// Right-click on a tie: release one of its wires, pin or free its angle, or remove it. A
/// Release entry under the pointer lights its strand, so the pick names the wire it shows.
#[derive(Default, Debug)]
pub(crate) struct TieMenuUi {
    menu: ItemMenu<TieId>,
    lit: Option<WireKey>,
}

impl TieMenuUi {
    pub(crate) const fn reset(&mut self) {
        self.menu.reset();
        self.lit = None;
    }

    pub(crate) const fn in_flight(&self) -> bool {
        self.menu.is_open()
    }

    pub(crate) const fn lit(&self) -> Option<WireKey> {
        self.lit
    }

    /// Opens the menu on `tie`, which the input stage just saw right-clicked; see
    /// [`ItemMenu::open_on`]. Returns the selection edit, when it needs one.
    pub(crate) fn open_on(
        &mut self,
        ui: &mut Ui,
        graph_ctx: GraphCtx<'_>,
        tie: TieId,
    ) -> Option<GraphIntent> {
        self.menu.open_on(ui, graph_ctx, tie)
    }

    /// Records the menu. `ties` is the last pass's layout, whose band angle a Pin keeps.
    pub(crate) fn record(&mut self, ui: &mut Ui, graph_ctx: GraphCtx<'_>, ties: &TieLayout) {
        let (view, graph) = (graph_ctx.view(), graph_ctx.graph());
        let mut lit = None;
        self.menu.retain(|tie| view.ties.contains_key(&tie));
        self.menu.show(ui, graph, CanvasMenu::Tie, |ui, tie| {
            for (&wire, route) in &view.routes {
                if !route.contains(tie) {
                    continue;
                }
                let label = release_label(ui, graph_ctx, wire);
                let entry = MenuItem::new(label).show(ui);
                if entry.hovered() {
                    lit = Some(wire);
                }
                entry.on_click(ui, move |_| {
                    UiAction::edit(graph, GraphIntent::ReleaseWire { tie, wire })
                });
            }
            MenuSeparator::new().show(ui);
            let pinned = view
                .ties
                .get(&tie)
                .is_some_and(|placed| matches!(placed.angle, TieAngle::Pinned(_)));
            let set = move |angle| UiAction::edit(graph, GraphIntent::SetTieAngle { tie, angle });
            if pinned {
                MenuItem::new("Free angle")
                    .show(ui)
                    .on_click(ui, move |_| set(TieAngle::Auto));
            } else {
                let band = ties.band(tie);
                let row = MenuItem::new("Pin angle").disabled(band.is_none()).show(ui);
                if let Some(band) = band {
                    let angle = TieAngle::Pinned(knob_angle(band.axis, 0.0, AngleSnap::Free));
                    row.on_click(ui, move |_| set(angle));
                }
            }
            MenuSeparator::new().show(ui);
            MenuItem::new("Remove tie").show(ui).on_click(ui, move |_| {
                UiAction::edit(graph, GraphIntent::RemoveTie { tie })
            });
        });
        self.lit = lit;
    }
}

/// A Release entry's label: `<producer>.<output> → <consumer>.<input>` for a data wire,
/// `<emitter>.<event> → <subscriber>` for an event wire. The load holds a routed wire to its end
/// nodes, live or ghosts; a port it names may be a ghost.
fn release_label(ui: &mut Ui, graph_ctx: GraphCtx<'_>, wire: WireKey) -> InternedStr {
    let node = |node_id| {
        graph_ctx
            .node(node_id)
            .expect("a routed wire's end node exists")
    };
    match wire {
        WireKey::Data(DataWire { output, input }) => {
            let (from, to) = (node(output.node_id), node(input.node_id));
            fmt!(
                ui,
                "Release {}.{} → {}.{}",
                from.name(),
                from.shown_output(output.port),
                to.name(),
                to.shown_input(input.port),
            )
        }
        WireKey::Event(subscription) => {
            let (from, to) = (
                node(subscription.event.node_id),
                node(subscription.trigger.node_id),
            );
            fmt!(
                ui,
                "Release {}.{} → {}",
                from.name(),
                from.shown_event(subscription.event.event),
                to.name(),
            )
        }
    }
}
