//! The tie line: Shift+RMB-drag, or Ctrl+Shift+LMB-drag, across wires ties them into a new tie, or
//! into the first tie it crosses. `crates/darkroom/AGENTS.md`, "Wire ties", "The tie line is
//! Shift+RMB-drag", holds the decision. The ties themselves, their targets and knobs, are
//! [`tie_widget`].

pub(crate) mod tie_menu_ui;
pub(crate) mod tie_widget;

use crate::gui::ui_action::Ui;
use palantir::{LineCap, Shape, Stroke};

use crate::core::document::item_id::ItemId;
use crate::core::document::tie::TieId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::route_insert::RouteInsert;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::canvas_input::CanvasGesture;
use crate::gui::pane::graph_ui::draw::tie::band::{BandAxes, BandInk, BandLook};
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::gesture::button_stroke::{ButtonStroke, StrokeStep};
use crate::gui::pane::graph_ui::probe::tie_line::{TieLine, WireCrossing};
use crate::gui::pane::graph_ui::probe::tie_probe::TieProbe;
use crate::gui::pane::graph_ui::scene::tie_layout;

/// The tie line in flight, as [`BreakerUi`](crate::gui::pane::graph_ui::gesture::breaker_ui::BreakerUi)
/// holds the breaker: the stroke holds the latched button, and the crossing buffers outlive the
/// gesture for the next one.
#[derive(Default, Debug)]
pub(crate) struct TieUi {
    /// The stroke in flight; [`Self::line`] is meaningless while it is idle.
    stroke: ButtonStroke,
    line: TieLine,
}

impl TieUi {
    pub(crate) const fn reset(&mut self) {
        self.stroke.reset();
    }

    pub(crate) const fn in_flight(&self) -> bool {
        self.stroke.in_flight()
    }

    /// Drives the line from the outer canvas response: latches it on a tie chord, moves its end
    /// with the pointer, and on release ties what the last record pass found it crossing. The
    /// context's Esc drops it.
    pub(crate) fn input(
        &mut self,
        ui: &Ui,
        stage: &mut Stage<'_, CanvasCtx<'_>>,
        latching: Option<CanvasGesture>,
    ) {
        let ctx = stage.ctx;
        let latch = match latching {
            Some(CanvasGesture::Tie(button)) => Some(button),
            _ => None,
        };
        let zoom = ctx.graph_ctx().camera().zoom;
        match self.stroke.step(ui, ctx, latch) {
            StrokeStep::Started { from, at } => {
                self.line.restart(from, zoom);
                self.line.reach(at, zoom);
            }
            StrokeStep::Moved(at) => self.line.reach(at, zoom),
            StrokeStep::Released => release(&self.line, ctx.graph_ctx(), stage.out),
            StrokeStep::Idle => {}
        }
    }

    /// Hands the line to the wire and band draws, which find what it crosses, or an inert probe
    /// when none is in flight. Called once per record pass, which clears last pass's crossings.
    pub(crate) fn probe(&mut self) -> TieProbe<'_> {
        if !self.stroke.in_flight() {
            return TieProbe::new(None);
        }
        self.line.begin_pass();
        TieProbe::new(Some(&mut self.line))
    }

    /// Paints the line in the selection colour over the band it will put where it crosses wires
    /// and no tie: centered on the mean of its crossings, square to the mean of the crossed
    /// strands, as feedforward shows a gesture's result before it ends.
    pub(crate) fn record(&self, ui: &mut Ui, ctx: DrawCtx<'_>) {
        let (theme, zoom) = (ctx.theme(), ctx.zoom());
        if !self.stroke.in_flight() {
            return;
        }
        if let Some(preview) = preview(&self.line) {
            preview.paint(
                ui,
                theme,
                BandLook {
                    ink: BandInk::Preview,
                    selected: false,
                    pinned: false,
                },
            );
        }
        ui.add_shape(
            Shape::line(self.line.start, self.line.end),
            Stroke::new(theme.tie.ring, theme.canvas.wire_at(zoom)).with_cap(LineCap::Round),
        );
    }
}

/// The band a release would put, when the line crosses wires and no tie: at the mean of the
/// crossings, turned to the crossed strands as [`TieLayout`](tie_layout::TieLayout) will turn it.
fn preview(line: &TieLine) -> Option<BandAxes> {
    if !line.ties.is_empty() {
        return None;
    }
    let center = line.center()?;
    let dir = tie_layout::strand_dir(line.wires.iter().map(|crossing| crossing.dir));
    Some(BandAxes::new(
        center,
        dir,
        u32::try_from(line.wires.len()).expect("a line crosses fewer than 2^32 wires"),
    ))
}

/// What a released `line` ties, selecting the tie: the wires it crossed join the first tie it
/// crossed, less those it holds already, or tie into a new one at the mean of their crossings. A
/// line across nothing ties nothing.
fn release(line: &TieLine, graph_ctx: GraphCtx<'_>, out: &mut Requests) {
    let (graph, view) = (graph_ctx.graph(), graph_ctx.view());
    let insert = |crossing: &WireCrossing| RouteInsert {
        wire: crossing.wire,
        at: crossing.piece,
    };
    let target = line
        .ties
        .iter()
        .min_by(|a, b| a.along.total_cmp(&b.along))
        .map(|crossing| crossing.tie);
    let tie = if let Some(tie) = target {
        let wires: Vec<RouteInsert> = line
            .wires
            .iter()
            .filter(|crossing| {
                !view
                    .routes
                    .get(&crossing.wire)
                    .is_some_and(|route| route.contains(tie))
            })
            .map(insert)
            .collect();
        if wires.is_empty() {
            return;
        }
        out.push_graph(graph, GraphIntent::JoinTie { tie, wires });
        tie
    } else if let Some(pos) = line.center() {
        let tie = TieId::unique();
        out.push_graph(
            graph,
            GraphIntent::TieWires {
                tie,
                pos,
                wires: line.wires.iter().map(insert).collect(),
            },
        );
        tie
    } else {
        return;
    };
    out.push_graph(
        graph,
        GraphIntent::SetSelection {
            to: [ItemId::Tie(tie)].into_iter().collect(),
        },
    );
}

#[cfg(test)]
mod tests;
