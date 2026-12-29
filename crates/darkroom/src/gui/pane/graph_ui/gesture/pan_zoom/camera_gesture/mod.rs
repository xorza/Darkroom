//! The canvas camera's input.

use common::FloatExt;
use glam::Vec2;
use palantir::{Drag, DragPhase, PointerButton, ScrollInput};

use crate::core::document::viewport::Viewport;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::frame::grip::Grip;
use crate::gui::frame::requests::Requests;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::gesture::pan_zoom;
use crate::gui::widgets::zoom_range::ScrollFrame;

/// The camera's held input: a middle-button pan or a drag of the zoom control, from its press to
/// its release, the last one pressed. Wheel, touchpad and pinch input has no press to hold. The
/// camera is outside the undo history, so neither is an undo gesture: `crates/darkroom/AGENTS.md`,
/// "Undo", "The camera is outside the undo history".
#[derive(Debug, Default)]
pub(crate) struct CameraGesture {
    held: Option<HeldDrag>,
}

/// A drag, and the stored camera its last step left.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HeldDrag {
    drag: Held,
    left: Viewport,
}

/// What a drag measures from: the camera where it latched, moved by what was scrolled and zoomed
/// since.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    /// A pan, which gives back the pan alone.
    Pan(Vec2),
    /// A drag of the pane header's zoom.
    Zoom(Viewport),
}

impl Held {
    const fn is_by(self, grip: Grip) -> bool {
        matches!(
            (self, grip),
            (Self::Pan(_), Grip::Canvas(PointerButton::Middle)) | (Self::Zoom(_), Grip::Zoom)
        )
    }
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
        match self.drag {
            Held::Pan(anchor) => Some(Self {
                drag: Held::Pan(anchor + now.pan - self.left.pan),
                left: now,
            }),
            Held::Zoom(_) => None,
        }
    }
}

impl CameraGesture {
    /// Whether a drag of `grip` moves the camera.
    pub(crate) const fn takes(grip: Grip) -> bool {
        matches!(grip, Grip::Canvas(PointerButton::Middle) | Grip::Zoom)
    }

    pub(crate) const fn reset(&mut self) {
        self.held = None;
    }

    /// Whether a drag is latched; scroll input never counts.
    pub(crate) const fn in_flight(&self) -> bool {
        self.held.is_some()
    }

    /// Takes a step of the drag of `grip`: a pan by the way the pointer went since it latched, or a
    /// zoom about the pane's center ([`pan_zoom::scrub_target`]). A step after another drag took
    /// over, or after Esc, does nothing.
    pub(crate) fn drag(&mut self, grip: Grip, drag: &Drag, ctx: CanvasCtx<'_>, out: &mut Requests) {
        // The stored camera, not the landed one the canvas draws: the input folds onto the exact
        // pan, so a zoom keeps its pivot under the pointer.
        let now = ctx.graph_ctx().view().viewport;
        if drag.phase == DragPhase::Started {
            let anchor = match grip {
                Grip::Zoom => Held::Zoom(now),
                _ => Held::Pan(now.pan),
            };
            self.held = Some(HeldDrag {
                drag: anchor,
                left: now,
            });
        }
        if !self.held.is_some_and(|held| held.drag.is_by(grip)) {
            return;
        }
        self.held = self
            .held
            .filter(|_| !drag.is_ended())
            .and_then(|held| held.follow(now));
        let Some(held) = &mut self.held else {
            return;
        };
        let to = match held.drag {
            Held::Pan(anchor) => Viewport {
                pan: anchor + drag.travel,
                zoom: now.zoom,
            },
            Held::Zoom(anchor) => pan_zoom::scrub_target(anchor, drag.travel, ctx.pane_size()),
        };
        held.left = move_camera(ctx.graph_ctx(), to, out);
    }

    /// Takes a scroll or a pinch: a wheel or a touchpad swipe pans, and either zooms about the
    /// cursor under the command key (`crates/darkroom/AGENTS.md`, "One scroll rule"), as a pinch
    /// does. Palantir gives the scroll delta already negated, so `+y` means "scroll content down" →
    /// zoom out, and `-y` (wheel up) → zoom in. A held drag goes on from where it leaves the camera.
    pub(crate) fn scroll(&mut self, scroll: ScrollInput, ctx: CanvasCtx<'_>, out: &mut Requests) {
        let now = ctx.graph_ctx().view().viewport;
        let mut to = now;
        let frame = ScrollFrame::new(ctx.window(), scroll, ctx.pane().size);
        pan_zoom::CANVAS_ZOOM.fold_scroll(&mut to, frame);
        let left = move_camera(ctx.graph_ctx(), to, out);
        // A pan follows any mover; a zoom drag's anchor is the camera with the drag's zoom taken
        // back out.
        if let Some(HeldDrag {
            drag: Held::Zoom(anchor),
            left: was,
        }) = &mut self.held
            && *was == now
        {
            let back = anchor.zoom / now.zoom;
            *anchor = left;
            pan_zoom::CANVAS_ZOOM.zoom_about(anchor, ctx.pane_size() * 0.5, back);
            *was = left;
        }
    }

    /// Drops the drag in flight and takes back its travel, as Esc does, keeping what was scrolled
    /// and zoomed meanwhile.
    pub(crate) fn cancel(&mut self, graph_ctx: GraphCtx<'_>, out: &mut Requests) {
        if let Some(to) = self.taken_back(graph_ctx.view().viewport) {
            out.push_graph(graph_ctx.graph(), GraphIntent::SetViewport { to });
        }
    }

    /// The camera `now` without the drag in flight, which ends; `None` with none.
    fn taken_back(&mut self, now: Viewport) -> Option<Viewport> {
        Some(match self.held.take()?.follow(now)?.drag {
            Held::Pan(pan) => Viewport { pan, ..now },
            Held::Zoom(back) => back,
        })
    }
}

/// Moves the document's camera to `to` and returns the camera it leaves: `to` within a rounding of
/// the one it has moves nothing. Exact float `!=` would emit on the last-bit noise the
/// zoom-about-cursor algebra leaves; `approximately_eq` reads at the pan's own magnitude rather than
/// a fixed epsilon a four-digit pan would swamp.
fn move_camera(graph_ctx: GraphCtx<'_>, to: Viewport, out: &mut Requests) -> Viewport {
    let now = graph_ctx.view().viewport;
    if to.pan.approximately_eq(now.pan) && to.zoom.approximately_eq(now.zoom) {
        return now;
    }
    out.push_graph(graph_ctx.graph(), GraphIntent::SetViewport { to });
    to
}

#[cfg(test)]
mod tests;
