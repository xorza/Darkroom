//! The canvas camera's input.

use common::FloatExt;
use glam::Vec2;
use palantir::{Drag, ScrollInput};
use scenarium::GraphId;

use crate::core::document::navigation::Navigation;
use crate::core::document::viewport::Viewport;
use crate::core::edit::document_queue::DocumentQueue;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::grip::Grip;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::canvas_input::CanvasDrag;
use crate::gui::pane::graph_ui::gesture::pan_zoom;
use crate::gui::pane::zoom_range::ScrollFrame;

/// The camera's held input: a middle-button pan or a drag of the zoom control, from its press to
/// its release, the last one pressed. Wheel, touchpad and pinch input has no press to hold. The
/// camera is outside the undo history, so neither is an undo gesture: `crates/darkroom/AGENTS.md`,
/// "Undo", "The camera is outside the undo history".
#[derive(Debug, Default)]
pub(crate) struct CameraGesture {
    held: Option<HeldDrag>,
}

/// A drag on the canvas of `graph`, and the stored camera its last step left.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HeldDrag {
    graph: GraphId,
    grip: Grip,
    from: Anchor,
    left: Viewport,
}

/// What a drag measures from: the camera where it latched, moved by what was scrolled and zoomed
/// since.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Anchor {
    /// A pan, which gives back the pan alone.
    Pan(Vec2),
    /// A drag of the zoom bar's zoom.
    Zoom(Viewport),
}

impl HeldDrag {
    /// The drag once something but it moved the camera to `now`, as a scroll, a zoom command, a
    /// framing or a rename does: a pan goes on from there, and a zoom drag ends, as scaling its
    /// anchor jumps where the drag had run past the range's end. Compared with what the drag left,
    /// so any mover counts; exact, as the document stores the camera it is given.
    fn follow(self, now: Viewport) -> Option<Self> {
        if now == self.left {
            return Some(self);
        }
        match self.from {
            Anchor::Pan(from) => Some(Self {
                from: Anchor::Pan(from + now.pan - self.left.pan),
                left: now,
                ..self
            }),
            Anchor::Zoom(_) => None,
        }
    }
}

impl CameraGesture {
    /// The graph whose camera a drag holds; scroll input never counts.
    pub(crate) fn graph(&self) -> Option<GraphId> {
        self.held.map(|held| held.graph)
    }

    /// Takes hold of the camera where the drag of `grip` that just latched is one of it: a middle
    /// one of the bare canvas, or one of the zoom control.
    pub(crate) fn start(&mut self, grip: Grip, drag: &Drag, graph_ctx: GraphCtx<'_>) {
        let now = graph_ctx.view().viewport;
        let from = match grip {
            Grip::Zoom => Anchor::Zoom(now),
            Grip::Canvas(button) if CanvasDrag::of(button, drag.mods) == CanvasDrag::Pan => {
                Anchor::Pan(now.pan)
            }
            _ => return,
        };
        self.held = Some(HeldDrag {
            graph: graph_ctx.graph(),
            grip,
            from,
            left: now,
        });
    }

    /// Takes a step of the drag of `grip`: a pan by the way the pointer went since it latched, or a
    /// zoom about the pane's center ([`pan_zoom::scrub_target`]). One of another drag than the
    /// held, as after another took over or after Esc, does nothing.
    pub(crate) fn step(
        &mut self,
        grip: Grip,
        drag: &Drag,
        ctx: CanvasCtx<'_>,
        out: &mut DocumentQueue,
    ) {
        let graph_ctx = ctx.graph_ctx();
        // The stored camera, not the landed one the canvas draws: the input folds onto the exact
        // pan, so a zoom keeps its pivot under the pointer.
        let now = graph_ctx.view().viewport;
        let Some(held) = self
            .held
            .filter(|held| held.graph == graph_ctx.graph() && held.grip == grip)
        else {
            return;
        };
        self.held = held.follow(now).filter(|_| !drag.is_ended());
        let Some(held) = &mut self.held else {
            return;
        };
        let to = match held.from {
            Anchor::Pan(from) => Viewport {
                pan: from + drag.travel,
                zoom: now.zoom,
            },
            Anchor::Zoom(from) => pan_zoom::scrub_target(from, drag.travel, ctx.pane_size()),
        };
        held.left = move_camera(graph_ctx, to, out);
    }

    /// Takes a scroll or a pinch, as [`ScrollFrame`] reads it. A held drag goes on from where it
    /// leaves the camera.
    pub(crate) fn scroll(
        &mut self,
        scroll: ScrollInput,
        ctx: CanvasCtx<'_>,
        out: &mut DocumentQueue,
    ) {
        let now = ctx.graph_ctx().view().viewport;
        let mut to = now;
        let frame = ScrollFrame::new(ctx.window(), scroll, ctx.pane().size);
        pan_zoom::CANVAS_ZOOM.fold_scroll(&mut to, frame);
        let left = move_camera(ctx.graph_ctx(), to, out);
        // A pan follows any mover; a zoom drag's anchor is the camera with the drag's zoom taken
        // back out.
        if let Some(HeldDrag {
            graph,
            from: Anchor::Zoom(anchor),
            left: was,
            ..
        }) = &mut self.held
            && *graph == ctx.graph_ctx().graph()
            && *was == now
        {
            let back = anchor.zoom / now.zoom;
            *anchor = left;
            pan_zoom::CANVAS_ZOOM.zoom_about(anchor, ctx.pane_size() * 0.5, back);
            *was = left;
        }
    }

    /// Drops the drag in flight and takes back its travel, as Esc does, keeping what was scrolled
    /// and zoomed meanwhile. Returns whether there was one.
    pub(crate) fn cancel(&mut self, ctx: DocCtx<'_>, out: &mut DocumentQueue) -> bool {
        let Some(graph) = self.graph() else {
            return false;
        };
        let now = ctx.document().view(graph).viewport;
        if let Some(to) = self.taken_back(now) {
            out.navigate(Navigation::SetViewport { graph, to });
        }
        true
    }

    /// The camera `now` without the drag in flight, which ends; `None` with none.
    fn taken_back(&mut self, now: Viewport) -> Option<Viewport> {
        Some(match self.held.take()?.follow(now)?.from {
            Anchor::Pan(pan) => Viewport { pan, ..now },
            Anchor::Zoom(back) => back,
        })
    }
}

/// Moves the document's camera to `to` and returns the camera it leaves: `to` within a rounding of
/// the one it has moves nothing. Exact float `!=` would emit on the last-bit noise the
/// zoom-about-cursor algebra leaves; `approximately_eq` reads at the pan's own magnitude rather than
/// a fixed epsilon a four-digit pan would swamp.
fn move_camera(graph_ctx: GraphCtx<'_>, to: Viewport, out: &mut DocumentQueue) -> Viewport {
    let now = graph_ctx.view().viewport;
    if to.pan.approximately_eq(now.pan) && to.zoom.approximately_eq(now.zoom) {
        return now;
    }
    out.navigate(Navigation::SetViewport {
        graph: graph_ctx.graph(),
        to,
    });
    to
}

#[cfg(test)]
mod tests;
