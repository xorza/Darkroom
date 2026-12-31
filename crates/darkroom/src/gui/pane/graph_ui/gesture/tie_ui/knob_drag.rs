//! [`KnobDrag`]: the drag of a tie's knob, which turns its band.

use common::Libm;
use glam::Vec2;
use palantir::Modifiers;
use scenarium::GraphId;

use crate::core::document::tie::{TieAngle, TieId};
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;

const SNAP_DEGREES: f32 = 15.0;

/// A knob held: the tie it turns, the angle to put back on Esc, the undo gesture its steps fold
/// into, and where on the knob the press went down.
#[derive(Clone, Copy, Debug)]
pub(crate) struct KnobDrag {
    tie: TieId,
    from: TieAngle,
    gesture: GestureId,
    /// The band's drawn angle less the press's, in degrees, so the band turns from where it stood.
    grab: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AngleSnap {
    Free,
    Steps,
}

impl KnobDrag {
    /// The knob of `tie`, pressed at the world point `pressed_at`; `None` for a tie with no band.
    pub(crate) fn start(
        tie: TieId,
        pressed_at: Vec2,
        ctx: CanvasCtx<'_>,
        out: &mut DocumentQueue,
    ) -> Option<Self> {
        let placed = ctx.graph_ctx().view().ties.get(&tie)?;
        let band = ctx.scene().ties().band(tie)?;
        Some(Self {
            tie,
            from: placed.angle,
            gesture: out.open_gesture(),
            grab: knob_angle(band.axis, 0.0, AngleSnap::Free)
                - knob_angle(pressed_at - placed.pos, 0.0, AngleSnap::Free),
        })
    }

    pub(crate) const fn tie(self) -> TieId {
        self.tie
    }

    /// Turns the band to the pointer at the world point `at`, by whole [`SNAP_DEGREES`] steps under
    /// Shift.
    pub(crate) fn step(
        self,
        at: Vec2,
        mods: Modifiers,
        graph_ctx: GraphCtx<'_>,
        out: &mut DocumentQueue,
    ) {
        let Some(placed) = graph_ctx.view().ties.get(&self.tie) else {
            return;
        };
        let snap = if mods.contains(Modifiers::SHIFT) {
            AngleSnap::Steps
        } else {
            AngleSnap::Free
        };
        let turned = self.set(TieAngle::Pinned(knob_angle(
            at - placed.pos,
            self.grab,
            snap,
        )));
        out.extend_graph_in(self.gesture, graph_ctx.graph(), [turned]);
    }

    /// Takes the turn back whole, as Esc does.
    pub(crate) fn cancel(self, graph: GraphId, out: &mut DocumentQueue) {
        out.push_cancel(self.gesture, graph, self.set(self.from));
    }

    const fn set(self, angle: TieAngle) -> GraphIntent {
        GraphIntent::SetTieAngle {
            tie: self.tie,
            angle,
        }
    }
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
