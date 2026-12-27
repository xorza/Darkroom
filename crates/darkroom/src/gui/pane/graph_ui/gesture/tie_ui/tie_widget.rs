//! The ties on the canvas as widgets: each band paints, and records its hover and press targets,
//! squares along the band and its head; a selected one records its knob too. A hover lights the tie's
//! wires, a press selects it and starts the group drag, and the knob's drag turns the band.

use common::Libm;

use crate::gui::ui_action::Ui;
use glam::Vec2;
use palantir::{
    Configure, Modifiers, Panel, PointerAction, PointerButton, PointerEdge, Sense, Sizing, WidgetId,
};
use scenarium::GraphId;

use crate::core::document::item_id::ItemId;
use crate::core::document::tie::{TieAngle, TieId};
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::draw::tie::band::{BandAxes, BandInk, BandLook, KNOB_HIT_RADIUS};
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::probe::tie_probe::TieProbe;
use crate::gui::pane::graph_ui::scene::tie_layout::TieLayout;
use crate::gui::pane::graph_ui::unsettled_ctx::UnsettledCtx;
use crate::gui::pane::graph_ui::wid;

const SNAP_DEGREES: f32 = 15.0;

#[derive(Default, Debug)]
pub(crate) struct TieWidgets {
    knob: Option<KnobDrag>,
}

/// A knob held: the tie it turns, the angle to put back on Esc, the undo gesture its frames fold
/// into, and where on the knob the press went down.
#[derive(Clone, Copy, Debug)]
struct KnobDrag {
    tie: TieId,
    from: TieAngle,
    gesture: GestureId,
    /// The band's drawn angle less the press's, in degrees, so the band turns from where it stood.
    grab: f32,
}

/// The canvas pass the ties record in: the draw context, the layout of their bands, and the tie
/// line they light under.
#[derive(Debug)]
pub(crate) struct TiePass<'a, 't> {
    pub(crate) draw_ctx: DrawCtx<'a>,
    pub(crate) ties: &'a TieLayout,
    pub(crate) line: &'a mut TieProbe<'t>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AngleSnap {
    Free,
    Steps,
}

impl TieWidgets {
    pub(crate) const fn reset(&mut self) {
        self.knob = None;
    }

    pub(crate) const fn in_flight(&self) -> bool {
        self.knob.is_some()
    }

    pub(crate) fn held_tie(&self) -> Option<TieId> {
        self.knob.map(|knob| knob.tie)
    }

    /// Pre-record: turns a held knob's band to the pointer. The frames of one knob drag fold into
    /// one undo entry, which Esc takes back whole.
    pub(crate) fn input(&mut self, ui: &mut Ui, stage: &mut Stage<'_, UnsettledCtx<'_>>) {
        let graph_ctx = stage.ctx.graph_ctx();
        let graph = graph_ctx.graph();
        let Some(knob) = self.knob else {
            return;
        };
        if stage.ctx.cancelled() {
            stage
                .out
                .push_cancel(knob.gesture, graph, knob.set(knob.from));
            self.knob = None;
            return;
        }
        let drag = ui.response_for(wid::tie_knob(graph, knob.tie)).left.drag;
        if drag.delta().is_none() || !graph_ctx.view().ties.contains_key(&knob.tie) {
            self.knob = None;
            return;
        }
        if let Some(turned) = knob.turn(ui, graph_ctx) {
            stage.out.extend_graph_in(knob.gesture, graph, [turned]);
        }
    }

    /// `ties` is the layout the last record drew, whose knob the press went down on.
    pub(crate) fn act_on_knob(
        &mut self,
        ui: &mut Ui,
        tie: TieId,
        action: PointerAction,
        stage: &mut Stage<'_, CanvasCtx<'_>>,
        ties: &TieLayout,
    ) {
        if action.button != PointerButton::Left {
            return;
        }
        match action.edge {
            PointerEdge::Clicked { count: 2 } => {
                stage.out.push_graph(
                    stage.ctx.graph_ctx().graph(),
                    GraphIntent::SetTieAngle {
                        tie,
                        angle: TieAngle::Auto,
                    },
                );
            }
            PointerEdge::DragStarted => {
                let graph_ctx = stage.ctx.graph_ctx();
                let placed = graph_ctx.view().ties[&tie];
                let Some((band, press)) = ties
                    .band(tie)
                    .zip(canvas::world_press(ui, graph_ctx, action.id))
                else {
                    return;
                };
                let knob = KnobDrag {
                    tie,
                    from: placed.angle,
                    gesture: stage.out.open_gesture(),
                    grab: knob_angle(band.axis, 0.0, AngleSnap::Free)
                        - knob_angle(press - placed.pos, 0.0, AngleSnap::Free),
                };
                // Turned at once, as a drag is past its threshold when it latches, and a flick
                // may let go before the next frame.
                if let Some(turned) = knob.turn(ui, graph_ctx) {
                    stage
                        .out
                        .extend_graph_in(knob.gesture, graph_ctx.graph(), [turned]);
                }
                self.knob = Some(knob);
            }
            _ => {}
        }
    }
}

impl KnobDrag {
    const fn set(self, angle: TieAngle) -> GraphIntent {
        GraphIntent::SetTieAngle {
            tie: self.tie,
            angle,
        }
    }

    /// The band turned to the pointer, by whole [`SNAP_DEGREES`] steps under Shift; `None` with no
    /// pointer or no such tie.
    fn turn(self, ui: &mut Ui, graph_ctx: GraphCtx<'_>) -> Option<GraphIntent> {
        let center = graph_ctx.view().ties.get(&self.tie)?.pos;
        let snap = if ui.modifiers().contains(Modifiers::SHIFT) {
            AngleSnap::Steps
        } else {
            AngleSnap::Free
        };
        let pointer = canvas::world_pointer(ui, graph_ctx.graph(), graph_ctx.camera())?;
        Some(self.set(TieAngle::Pinned(knob_angle(
            pointer - center,
            self.grab,
            snap,
        ))))
    }
}

impl TiePass<'_, '_> {
    /// Paints each band with a strand on screen and records its targets: the tiles, and on a
    /// selected tie its knob. Runs after the wires and before the node bodies, so
    /// a body covers a band as it covers wires, and wins a press over it.
    pub(crate) fn record(&mut self, ui: &mut Ui) {
        let draw_ctx = self.draw_ctx;
        let (theme, graph) = (draw_ctx.theme(), draw_ctx.graph_ctx().graph());
        for band in self
            .ties
            .bands()
            .iter()
            .filter(|band| band.strand_count() > 0)
        {
            let axes = BandAxes::of(band);
            let item = ItemId::Tie(band.tie);
            let held = draw_ctx.is_held(item);
            // Probed ahead of the cull, as a wire is: a line that pans the canvas under it still
            // joins the tie it crossed out of view.
            let crossed = self.line.cross_band(band.tie, axes.reach());
            if !held && !draw_ctx.cull().keeps_rect(axes.bounds(theme.stroke.fine)) {
                continue;
            }
            let selected = draw_ctx.is_selected(item);
            let ink = if crossed {
                BandInk::Crossed
            } else if selected || ui.is_hover_within(wid::tie_body(graph, band.tie)) {
                BandInk::Lit
            } else {
                BandInk::Rest
            };
            axes.paint(
                ui,
                theme,
                BandLook {
                    ink,
                    selected,
                    pinned: matches!(band.angle, TieAngle::Pinned(_)),
                },
            );
            record_tiles(ui, graph, band.tie, axes);
            if selected || held {
                record_knob(ui, graph, band.tie, axes.knob_center());
            }
        }
    }
}

/// The tie whose tile the last record drew as `wid`, of `ties`, the layout it drew.
pub(crate) fn pressed_tie(ties: &TieLayout, graph: GraphId, wid: WidgetId) -> Option<TieId> {
    let band = ties.bands().iter().find(|band| {
        band.strand_count() > 0
            && (0..BandAxes::of(band).hit_tiles().len())
                .any(|idx| wid::tie_tile(graph, band.tie, idx) == wid)
    })?;
    Some(band.tie)
}

fn record_tiles(ui: &mut Ui, graph: GraphId, tie: TieId, axes: BandAxes) {
    // The tiles run in a line, so the outer two span them all.
    let mut tiles = axes.hit_tiles();
    let first = tiles.next().expect("a reach has two ends");
    let bounds = first.union(tiles.last().expect("a reach has two ends"));
    Panel::canvas()
        .id(wid::tie_body(graph, tie))
        .at(bounds.min)
        .size((Sizing::fixed(bounds.size.w), Sizing::fixed(bounds.size.h)))
        .show(ui, |ui| {
            for (idx, tile) in axes.hit_tiles().enumerate() {
                Panel::zstack()
                    .id(wid::tie_tile(graph, tie, idx))
                    .at(tile.min - bounds.min)
                    .size((Sizing::fixed(tile.size.w), Sizing::fixed(tile.size.h)))
                    .sense(Sense::CLICK | Sense::DRAG)
                    .show(ui, |_| {});
            }
        });
}

fn record_knob(ui: &mut Ui, graph: GraphId, tie: TieId, center: Vec2) {
    Panel::zstack()
        .id(wid::tie_knob(graph, tie))
        .at(center - Vec2::splat(KNOB_HIT_RADIUS))
        .size(KNOB_HIT_RADIUS * 2.0)
        .sense(Sense::CLICK | Sense::DRAG)
        .show(ui, |_| {});
}

/// The band angle a knob held `offset` from the tie's center sets, in degrees from `+x` toward
/// `+y`, in `[0, 360)`: the pointer's own angle plus `grab`, or with [`AngleSnap::Steps`] the
/// nearest [`SNAP_DEGREES`] step.
pub(crate) fn knob_angle(offset: Vec2, grab: f32, snap: AngleSnap) -> f32 {
    let degrees = offset.y.libm_atan2(offset.x).to_degrees() + grab;
    let degrees = match snap {
        AngleSnap::Free => degrees,
        AngleSnap::Steps => (degrees / SNAP_DEGREES).round() * SNAP_DEGREES,
    };
    let wrapped = degrees.rem_euclid(360.0);
    // `rem_euclid` of a tiny negative angle rounds up to 360 itself, which a pinned angle is not.
    if wrapped >= 360.0 { 0.0 } else { wrapped }
}
