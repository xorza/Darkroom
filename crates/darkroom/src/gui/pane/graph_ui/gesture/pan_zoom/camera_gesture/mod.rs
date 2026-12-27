//! The canvas camera's held input.

use common::FloatExt;
use glam::Vec2;

use crate::gui::ui_action::Ui;

use crate::core::document::viewport::Viewport;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::frame::stage::Stage;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::canvas_input::CanvasGesture;
use crate::gui::pane::graph_ui::gesture::pan_zoom;
use crate::gui::pane::graph_ui::unsettled_ctx::UnsettledCtx;
use crate::gui::pane::graph_ui::wid;
use crate::gui::widgets::pan_drag;
use crate::gui::widgets::zoom_range::ScrollFrame;

/// The camera's held input: a middle-button pan or a drag of the zoom control, from its press to
/// its release, the last one pressed. Wheel, touchpad and pinch input has no press to hold. The
/// camera is outside the undo history, so neither is an undo gesture: `crates/darkroom/AGENTS.md`,
/// "Undo", "The camera is outside the undo history".
#[derive(Debug, Default)]
pub(crate) struct CameraGesture {
    held: Option<HeldDrag>,
}

/// A drag, and the stored camera its last frame left.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HeldDrag {
    drag: Held,
    left: Viewport,
}

impl HeldDrag {
    /// The drag once something but it moved the camera to `now`, as a zoom command, a framing or a
    /// rename does: a pan goes on from there, and a zoom drag ends, as scaling its anchor jumps
    /// where the drag had run past the range's end. Compared with what the drag left, so any mover
    /// counts; exact, as the document stores the camera it is given.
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

/// What is dragged, with the camera it leaves on Esc: where it latched, moved by what was scrolled
/// and zoomed since.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    /// A pan, which gives back the pan alone.
    Pan(Vec2),
    /// A drag of the pane header's zoom.
    Zoom(Viewport),
}

impl CameraGesture {
    pub(crate) const fn reset(&mut self) {
        self.held = None;
    }

    /// Whether a drag is latched; scroll input never counts.
    pub(crate) const fn in_flight(&self) -> bool {
        self.held.is_some()
    }

    /// Reads the outer canvas's response, computes the target viewport, emits a
    /// `GraphIntent::SetViewport` when it changed, the only thing that moves the document's
    /// camera, and returns the stored camera the frame leaves. Four sources, which add up in one
    /// frame:
    ///
    /// - **Middle-button drag**: pan, `anchor + delta` from
    ///   the latch until release. Left-drag stays with rubber-band selection.
    /// - **A drag of the zoom control**, zooming about the pane's center ([`pan_zoom::scrub_target`]).
    /// - **Scroll** (`Sense::SCROLL`): a wheel or a touchpad swipe pans, and either zooms about
    ///   the cursor under the command key (`crates/darkroom/AGENTS.md`, "One scroll rule").
    ///   Palantir ingests the scroll delta already negated, so `+y` means "scroll content down" →
    ///   zoom out, and `-y` (wheel up) → zoom in.
    /// - **Pinch** (`Sense::PINCH`): zoom about the cursor, with the `Response::pointer_local`
    ///   pivot.
    pub(crate) fn input(&mut self, ui: &Ui, stage: &mut Stage<'_, UnsettledCtx<'_>>) -> Viewport {
        let ctx = stage.ctx;
        // The stored camera, not the landed one the canvas draws: the input folds onto the exact
        // pan, so a zoom keeps its pivot under the pointer.
        let viewport = ctx.graph_ctx().view().viewport;
        self.held = self.held.and_then(|held| held.follow(viewport));
        if ctx.cancelled()
            && let Some(back) = self.cancel(viewport)
        {
            stage.out.push_graph(
                ctx.graph_ctx().graph(),
                GraphIntent::SetViewport { to: back },
            );
            return back;
        }
        let graph = ctx.graph_ctx().graph();
        let resp = ui.response_for(canvas::outer_wid(graph));
        let zoom_drag = ui.response_for(wid::zoom_control(graph)).left.drag;
        let mut v = viewport;
        // The pan latch comes from the central classification; continuation, scroll and pinch read
        // the response directly. Each latches on its start alone, so one Esc ended stays ended.
        let mut held = self.held.map(|held| held.drag);
        if ctx.input().gesture == Some(CanvasGesture::Pan) {
            held = Some(Held::Pan(viewport.pan));
        } else if zoom_drag.started() {
            held = Some(Held::Zoom(viewport));
        }
        let scroll = |v: &mut Viewport| {
            pan_zoom::CANVAS_ZOOM.fold_scroll(v, ScrollFrame::of(ui, &resp));
        };
        let pan = resp.middle.drag.delta();
        let zoom = zoom_drag.delta().zip(canvas::size(ui, graph));
        match (&mut held, pan, zoom) {
            (Some(Held::Pan(anchor)), Some(delta), _) => {
                pan_drag::fold(anchor, delta, &mut v, scroll);
            }
            (Some(Held::Zoom(anchor)), _, Some((travel, pane))) => {
                v = fold_zoom(anchor, travel, pane, scroll);
            }
            _ => {
                held = None;
                scroll(&mut v);
            }
        }
        // Exact float `!=` would emit on the last-bit noise the zoom-about-cursor algebra leaves;
        // `approximately_eq` reads at the pan's own magnitude rather than a fixed epsilon a
        // four-digit pan would swamp.
        let unchanged =
            v.pan.approximately_eq(viewport.pan) && v.zoom.approximately_eq(viewport.zoom);
        let left = if unchanged { viewport } else { v };
        self.held = held.map(|drag| HeldDrag { drag, left });
        if !unchanged {
            stage
                .out
                .push_graph(graph, GraphIntent::SetViewport { to: v });
        }
        left
    }

    /// Drops the drag in flight and takes back its travel from `viewport`, as Esc does, keeping
    /// what was scrolled and zoomed meanwhile; `None` with none in flight.
    fn cancel(&mut self, viewport: Viewport) -> Option<Viewport> {
        Some(match self.held.take()?.drag {
            Held::Pan(pan) => Viewport { pan, ..viewport },
            Held::Zoom(back) => back,
        })
    }
}

/// The camera a drag of the zoom control by `travel` gives from `anchor`, with this frame's
/// `scroll` folded onto it. As [`pan_drag::fold`], it measures from the latch, and what the scroll
/// changed moves the anchor, by the camera with the drag's zoom taken back out.
fn fold_zoom(
    anchor: &mut Viewport,
    travel: Vec2,
    pane: Vec2,
    scroll: impl FnOnce(&mut Viewport),
) -> Viewport {
    let dragged = pan_zoom::scrub_target(*anchor, travel, pane);
    let mut scrolled = dragged;
    scroll(&mut scrolled);
    if scrolled == dragged {
        return dragged;
    }
    let back = anchor.zoom / dragged.zoom;
    pan_zoom::CANVAS_ZOOM.zoom_about(&mut scrolled, pane * 0.5, back);
    *anchor = scrolled;
    pan_zoom::scrub_target(*anchor, travel, pane)
}

#[cfg(test)]
mod tests;
