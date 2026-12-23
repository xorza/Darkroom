//! Everything the canvas's two wire families share.
//!
//! A data wire ([`crate::gui::pane::graph_ui::gesture::wire_ui`]) and an event wire
//! ([`crate::gui::pane::graph_ui::gesture::subscription_ui`]) are both one [`Wire`], or, tied, one
//! `Wire` for each piece between its ties ([`TieLayout`]). [`WirePass::draw_wire`] culls, probes
//! and paints it for both renderers, so they stay visually identical apart from paint and handle
//! shape.
//!
//! The drag gesture is
//! [`GlyphDrag`](crate::gui::pane::graph_ui::gesture::glyph_drag::GlyphDrag), shared by both
//! families; each owns which glyphs are candidates and what a release commits.

use std::ops::Range;

use glam::Vec2;

use palantir::{ColorRamp, CubicBezier, Dash, LineCap, RgbaF32, Shape, Stroke, Ui};
use scenarium::GhostSource;

use crate::core::document::wire_key::DataWire;
use crate::core::document::wire_key::WireKey;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::gesture::breaker_ui::breaker_probe::BreakerProbe;
use crate::gui::pane::graph_ui::gesture::tie_ui::tie_probe::TieProbe;
use crate::gui::pane::graph_ui::scene::tie_layout::TieLayout;
use crate::gui::pane::graph_ui::scene::wire::{BEZIER_SAMPLES, Wire};
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::PortRef;
use crate::gui::theme::color;
use crate::gui::theme::hover::Hover;

/// What one wire paints with: its stroke color, and the ramp that color multiplies along the
/// curve when the two ends differ.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct WirePaint {
    color: RgbaF32,
    ramp: Option<ColorRamp>,
}

impl WirePaint {
    /// Strokes `wire` `width` wide with this paint, round-capped, broken into `dash` where it has
    /// one. The single place the wire `Shape` is built, so data and event curves, live and ghost,
    /// cannot drift.
    pub(crate) fn stroke(self, ui: &mut Ui, wire: &Wire, width: f32, dash: Option<Dash>) {
        let stroke = Stroke::new(self.color, width).with_cap(LineCap::Round);
        let stroke = match self.ramp {
            Some(ramp) => stroke.with_ramp(ramp),
            None => stroke,
        };
        let stroke = match dash {
            Some(dash) => stroke.with_dash(dash),
            None => stroke,
        };
        ui.add_shape(
            Shape::cubic_bezier(CubicBezier {
                p0: wire.p0,
                p1: wire.p1,
                p2: wire.p2,
                p3: wire.p3,
            }),
            stroke,
        );
    }

    /// The part of this paint from `from` to `to`, both fractions of the wire, so a wire split into
    /// pieces paints as the whole one does.
    fn between(self, from: f32, to: f32) -> Self {
        Self {
            color: self.color,
            ramp: self
                .ramp
                .map(|ramp| ColorRamp::from([ramp.color_at(from), ramp.color_at(to)])),
        }
    }
}

impl From<RgbaF32> for WirePaint {
    fn from(color: RgbaF32) -> Self {
        Self { color, ramp: None }
    }
}

/// The per-frame inputs both wire renderers need, built once in
/// [`crate::gui::pane::graph_ui::GraphUi::record_canvas`] and passed by `&mut`, so the breaker
/// probe reborrows into each renderer in turn. The canvas-wide half is [`DrawCtx`], as the wires
/// record in the same pass as the node bodies.
#[derive(Debug)]
pub(crate) struct WirePass<'a, 'p, 't> {
    pub(crate) draw_ctx: DrawCtx<'a>,
    pub(crate) probe: &'a mut BreakerProbe<'p>,
    pub(crate) tie_line: &'a mut TieProbe<'t>,
    /// The wire a hovered entry of a tie's menu names, which paints lit.
    pub(crate) lit: Option<WireKey>,
    pub(crate) emphasis: &'a WireEmphasis,
    pub(crate) ties: &'a TieLayout,
}

impl WirePass<'_, '_, '_> {
    fn wire_width(&self) -> f32 {
        self.draw_ctx.theme().canvas.wire_at(self.draw_ctx.zoom())
    }

    /// Culls, probes, tiers and paints one committed wire, its `pieces` in order from its output
    /// end, reporting whether the breaker crossed it. Shared by both renderers so they can't drift
    /// in culling, emphasis, or alarm color.
    ///
    /// A wire the cull drops is still probed, as a stroke can pan or zoom its crossings out of
    /// view; only its paint is skipped. The ends' `tint` is called only for a wire painted
    /// unbroken. Recording the hit stays with the caller, which knows the domain key to hand
    /// `probe.mark_broken_*`.
    pub(crate) fn draw_wire(
        &mut self,
        ui: &mut Ui,
        pieces: &[Wire],
        ends: WireEnds<impl FnOnce() -> WireTint>,
    ) -> bool {
        let WireEnds {
            wire: key,
            hover: endpoint,
            tint,
            form,
        } = ends;
        let dash = match form {
            WireForm::Live => None,
            WireForm::Ghost => Some(
                self.draw_ctx
                    .theme()
                    .canvas
                    .ghost_dash_at(self.draw_ctx.zoom()),
            ),
        };
        let cull = self.draw_ctx.cull();
        // Probed whole, off-screen pieces too: a stroke that pans or zooms mid-gesture still cuts
        // what it crossed out of view.
        let broken = pieces.iter().any(|piece| self.probe.crosses_wire(piece));
        let crossed = self.tie_line.cross_wire(key, pieces);
        if !pieces.iter().any(|piece| cull.keeps_rect(piece.hull())) {
            return broken;
        }
        let mark = match (broken, endpoint) {
            (true, _) => WireMark::Broken,
            (false, Hover::Over) => WireMark::EndpointHovered,
            (false, Hover::Rest) => WireMark::Plain,
        };
        let stroke = self.emphasis.stroke(self.wire_width(), mark);
        let theme = self.draw_ctx.theme();
        // A broken wire paints flat so the alarm isn't diluted by the gradient, and outranks the
        // hover tint.
        let paint = if broken {
            WirePaint::from(theme.canvas.wire_broken)
        } else {
            self.emphasis.paint(tint(), stroke.tier)
        };
        for (idx, (piece, share)) in pieces.iter().zip(shares(pieces)).enumerate() {
            // The piece a tie line crosses keeps its own paint at the emphasized width.
            let crossed = crossed.is_some_and(|crossing| crossing.piece == idx);
            if !crossed && !cull.keeps_rect(piece.hull()) {
                continue;
            }
            let paint = if pieces.len() == 1 {
                paint
            } else {
                paint.between(share.start, share.end)
            };
            let width = if crossed {
                width(self.wire_width(), Tier::Emphasized)
            } else {
                stroke.width
            };
            paint.stroke(ui, piece, width, dash);
        }
        // A cut wire also takes a bar across its middle, so the alarm does not rest on hue alone.
        if broken && let Some(middle) = Middle::of(pieces) {
            let half = middle.dir.perp() * (theme.canvas.cut_bar_length * 0.5);
            ui.add_shape(
                Shape::line(middle.at - half, middle.at + half),
                Stroke::new(theme.canvas.wire_broken, theme.canvas.cut_bar_width)
                    .with_cap(LineCap::Round),
            );
        }
        broken
    }
}

impl WirePass<'_, '_, '_> {
    /// Paints every committed data wire the cull keeps, marking those the active breaker crosses
    /// as broken via `probe.mark_broken_input`.
    pub(crate) fn draw_data_wires(&mut self, ui: &mut Ui) {
        let (graph_ctx, geometry) = (self.draw_ctx.graph_ctx(), self.draw_ctx.geometry());
        for (consumer, producer) in graph_ctx.wires() {
            let (src, tgt) = (PortRef::from(producer), PortRef::from(consumer));
            let (Some(p0), Some(p3)) = (geometry.ports.center(src), geometry.ports.center(tgt))
            else {
                continue;
            };
            let key = WireKey::Data(DataWire {
                output: producer,
                input: consumer,
            });
            let hover = Hover::from(
                geometry.ports.is_hovered(src)
                    || geometry.ports.is_hovered(tgt)
                    || self.lit == Some(key)
                    || wid::lit_by_tie(ui, graph_ctx.graph(), graph_ctx.view(), key),
            );
            let untied = [Wire::new(p0, p3)];
            let pieces = self.ties.pieces(key).unwrap_or(&untied);
            let ends = WireEnds {
                wire: key,
                hover,
                tint: || data_tint(graph_ctx, src, tgt),
                form: WireForm::Live,
            };
            if self.draw_wire(ui, pieces, ends) {
                self.probe.mark_broken_input(consumer);
            }
        }
    }

    /// Paints every committed event wire the cull keeps, marking those the active breaker crosses
    /// as broken via `probe.mark_broken_subscription`.
    pub(crate) fn draw_event_wires(&mut self, ui: &mut Ui) {
        let (theme, graph_ctx, geometry) = (
            self.draw_ctx.theme(),
            self.draw_ctx.graph_ctx(),
            self.draw_ctx.geometry(),
        );
        for s in graph_ctx.subscriptions() {
            let (Some(p0), Some(p3)) = (
                geometry.events.center(s.event),
                geometry.trigger_center(s.trigger),
            ) else {
                continue;
            };
            let key = WireKey::Event(s);
            let hover = Hover::from(
                geometry.events.is_hovered(s.event)
                    || geometry.trigger_hovered(s.trigger)
                    || self.lit == Some(key)
                    || wid::lit_by_tie(ui, graph_ctx.graph(), graph_ctx.view(), key),
            );
            let untied = [Wire::new(p0, p3)];
            let pieces = self.ties.pieces(key).unwrap_or(&untied);
            // Events carry no data type, so one neutral swatch runs the whole curve.
            let ends = WireEnds {
                wire: key,
                hover,
                tint: || WireTint::flat(theme.port.event),
                form: WireForm::Live,
            };
            if self.draw_wire(ui, pieces, ends) {
                self.probe.mark_broken_subscription(s);
            }
        }
    }
}

impl WirePass<'_, '_, '_> {
    /// Paints every ghost wire and ghost subscription broken into the ghost dash, between the
    /// ports and ghost ports it names, through the ties it was in. The breaker cuts one as it cuts
    /// a wire.
    pub(crate) fn draw_ghost_wires(&mut self, ui: &mut Ui) {
        let (theme, graph_ctx, geometry) = (
            self.draw_ctx.theme(),
            self.draw_ctx.graph_ctx(),
            self.draw_ctx.geometry(),
        );
        let ghosts = graph_ctx.body().ghost_wiring();
        for (consumer, ghost) in ghosts.bindings() {
            let GhostSource::Wire { output, saved } = &ghost.source else {
                continue;
            };
            let (src, tgt) = (PortRef::from(*output), PortRef::from(consumer));
            let (Some(p0), Some(p3)) = (geometry.port_center(src), geometry.port_center(tgt))
            else {
                continue;
            };
            let key = WireKey::Data(DataWire {
                output: *output,
                input: consumer,
            });
            let hover = Hover::from(
                geometry.ghost_ports.is_hovered(src)
                    || geometry.ghost_ports.is_hovered(tgt)
                    || geometry.ports.is_hovered(src)
                    || geometry.ports.is_hovered(tgt)
                    || self.lit == Some(key)
                    || wid::lit_by_tie(ui, graph_ctx.graph(), graph_ctx.view(), key),
            );
            let untied = [Wire::new(p0, p3)];
            let pieces = self.ties.pieces(key).unwrap_or(&untied);
            let ends = WireEnds {
                wire: key,
                hover,
                tint: || {
                    WireTint::new(
                        graph_ctx.ghost_color(graph_ctx.ghost_end_type(src, saved.as_ref())),
                        graph_ctx.ghost_color(graph_ctx.ghost_end_type(tgt, ghost.input.as_ref())),
                    )
                },
                form: WireForm::Ghost,
            };
            if self.draw_wire(ui, pieces, ends) {
                self.probe.mark_broken_input(consumer);
            }
        }
        for (s, _) in ghosts.subscriptions() {
            let (Some(p0), Some(p3)) = (
                geometry.event_center(s.event),
                geometry.trigger_center(s.trigger),
            ) else {
                continue;
            };
            let key = WireKey::Event(s);
            let hover = Hover::from(
                geometry.ghost_events.is_hovered(s.event)
                    || geometry.events.is_hovered(s.event)
                    || geometry.trigger_hovered(s.trigger)
                    || self.lit == Some(key)
                    || wid::lit_by_tie(ui, graph_ctx.graph(), graph_ctx.view(), key),
            );
            let untied = [Wire::new(p0, p3)];
            let pieces = self.ties.pieces(key).unwrap_or(&untied);
            let ends = WireEnds {
                wire: key,
                hover,
                tint: || WireTint::flat(theme.port.event),
                form: WireForm::Ghost,
            };
            if self.draw_wire(ui, pieces, ends) {
                self.probe.mark_broken_subscription(s);
            }
        }
    }
}

/// The endpoint colors of a committed data wire: the two ports' type colors, equal unless the
/// input is the untyped `Any`.
fn data_tint(graph_ctx: GraphCtx<'_>, src: PortRef, tgt: PortRef) -> WireTint {
    WireTint::new(
        graph_ctx.port_color(graph_ctx.data_type(src)),
        graph_ctx.port_color(graph_ctx.data_type(tgt)),
    )
}

/// A wire's midpoint by arc length, and the unit direction it runs there.
#[derive(Clone, Copy, Debug)]
struct Middle {
    at: Vec2,
    dir: Vec2,
}

impl Middle {
    /// The middle of the curve `pieces` draw, by arc length: measured over each piece's
    /// [`BEZIER_SAMPLES`] chords, as the probes sample it, and placed back on the cubic at the
    /// chord's parameter. `None` for a wire of no length.
    fn of(pieces: &[Wire]) -> Option<Self> {
        let total: f32 = pieces
            .iter()
            .flat_map(Wire::chords)
            .map(|[a, b]| a.distance(b))
            .sum();
        let mut left = total * 0.5;
        for piece in pieces {
            for (idx, [a, b]) in piece.chords().enumerate() {
                let length = a.distance(b);
                if length > 0.0 && left <= length {
                    let t = (idx as f32 + left / length) / BEZIER_SAMPLES as f32;
                    return Some(Self {
                        at: piece.at(t),
                        dir: piece.velocity(t).normalize_or((b - a) / length),
                    });
                }
                left -= length;
            }
        }
        None
    }
}

/// The part of a wire's ramp each of `pieces` paints, in order from its output end: the whole
/// wire split at the piece ends by chord length. A wire with no length gives each piece the whole
/// ramp's end.
fn shares(pieces: &[Wire]) -> impl ExactSizeIterator<Item = Range<f32>> + '_ {
    let total: f32 = pieces.iter().map(Wire::chord).sum();
    let mut from = 0.0;
    pieces.iter().map(move |piece| {
        let to = if total > 0.0 {
            (from + piece.chord() / total).min(1.0)
        } else {
            1.0
        };
        let share = from..to;
        from = to;
        share
    })
}

/// What a committed wire's ends bring to its paint: the wire they bound, whether an endpoint glyph
/// or a tie on it is hovered, `tint`, and whether it is live or a ghost.
#[derive(Debug)]
pub(crate) struct WireEnds<F> {
    pub(crate) wire: WireKey,
    pub(crate) hover: Hover,
    pub(crate) tint: F,
    pub(crate) form: WireForm,
}

/// Whether a wire is one the graph holds or a ghost, which paints broken into the ghost dash in
/// its type's hue: a status and a type share a hue, never a form (`crates/darkroom/AGENTS.md`, "The
/// look").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WireForm {
    Live,
    Ghost,
}

/// The endpoint colors a family paints a wire with before the emphasis tier: `start` at the
/// curve's `p0`, `end` at its `p3`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct WireTint {
    start: RgbaF32,
    end: RgbaF32,
}

impl WireTint {
    pub(crate) const fn new(start: RgbaF32, end: RgbaF32) -> Self {
        Self { start, end }
    }

    /// One color for the whole curve: an event wire, or a data wire whose type mismatch paints it
    /// all in the warning color.
    pub(crate) const fn flat(color: RgbaF32) -> Self {
        Self {
            start: color,
            end: color,
        }
    }
}

/// How far rest-state wire endpoint colors pull toward the canvas, so the port dots stay the
/// brightest points on the data path.
const WIRE_REST_DIM: f32 = 0.15;

/// Alpha of the standing wires while a wire gesture is active, so the preview, candidate ports and
/// broken-alarm wires pop.
const WIRE_DRAG_FADE: f32 = 0.35;

/// Width multiplier for an emphasized wire, so one stays traceable through a crossing.
const WIRE_HOVER_WIDTH: f32 = 1.25;

/// Whether any wire gesture is in flight this pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WireSet {
    Standing,
    Faded,
}

/// What marks one wire this frame. A broken wire never also reads as hovered: the alarm hue wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WireMark {
    Plain,
    EndpointHovered,
    Broken,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tier {
    /// The rest-dim tint (or the fade, while a gesture is in flight) at base width.
    Rest,
    Emphasized,
}

/// Per-pass emphasis state shared by every wire renderer, resolved once in the canvas frame. While
/// any wire gesture is in flight ([`WireSet::Faded`]) the standing set drops to
/// [`WIRE_DRAG_FADE`] alpha and hover is off; at rest, endpoint colors pull toward the canvas; a
/// hovered or broken-alarm wire gets full strength and a width lift.
///
/// Emphasis is driven by endpoint hover targets only (port circles, event and trigger glyphs),
/// never by pointer proximity to the curve: hover-target state repaints exactly when it changes,
/// whereas pointer-derived paint needs a `MOVE` subscription (a record per mouse move).
#[derive(Debug)]
pub(crate) struct WireEmphasis {
    set: WireSet,
    canvas_bg: RgbaF32,
}

impl WireEmphasis {
    /// Resolves this frame's emphasis inputs. `set` is faded while any wire gesture is active.
    pub(crate) const fn resolve(canvas_bg: RgbaF32, set: WireSet) -> Self {
        Self { set, canvas_bg }
    }

    /// This frame's paint tier and width for one wire marked `mark`. A broken wire paints at its
    /// rest tier (the caller takes the flat alarm color) and takes the width lift.
    fn stroke(&self, base_width: f32, mark: WireMark) -> WireStroke {
        let tier = match mark {
            WireMark::EndpointHovered if self.set == WireSet::Standing => Tier::Emphasized,
            WireMark::Plain | WireMark::EndpointHovered | WireMark::Broken => Tier::Rest,
        };
        let lifted = match mark {
            WireMark::Broken => Tier::Emphasized,
            WireMark::Plain | WireMark::EndpointHovered => tier,
        };
        WireStroke {
            tier,
            width: width(base_width, lifted),
        }
    }

    /// The paint for a non-broken wire: `tint`'s endpoint colors through this frame's tier.
    /// Distinct ends ramp `p0` → `p3` over a white stroke; equal ends paint flat.
    fn paint(&self, tint: WireTint, tier: Tier) -> WirePaint {
        let start = self.tint(tint.start, tier);
        let end = self.tint(tint.end, tier);
        if start == end {
            return WirePaint::from(start);
        }
        WirePaint {
            color: RgbaF32::WHITE,
            ramp: Some(ColorRamp::from([start, end])),
        }
    }

    /// The tiered color for a non-broken wire endpoint. A fading set wins over the tier, so the
    /// snap target's forced endpoint hover does not re-emphasize a faded wire.
    const fn tint(&self, c: RgbaF32, tier: Tier) -> RgbaF32 {
        match (self.set, tier) {
            (WireSet::Faded, _) => c.with_alpha(WIRE_DRAG_FADE),
            (WireSet::Standing, Tier::Emphasized) => c,
            (WireSet::Standing, Tier::Rest) => color::toward(c, self.canvas_bg, WIRE_REST_DIM),
        }
    }
}

/// The tiered stroke width. Broken-alarm wires take the emphasized width too: full width against
/// the faded rest of the set is the alarm.
fn width(base: f32, tier: Tier) -> f32 {
    match tier {
        Tier::Emphasized => base * WIRE_HOVER_WIDTH,
        Tier::Rest => base,
    }
}

/// How one wire paints this frame, as resolved by [`WireEmphasis::stroke`]. The breaker's verdict
/// isn't a field: [`WirePass::draw_wire`] hands it back to the caller.
#[derive(Clone, Copy, Debug)]
struct WireStroke {
    /// [`Tier::Emphasized`] paints at full strength rather than the rest-dim tint. Never for a
    /// broken wire.
    tier: Tier,
    width: f32,
}

#[cfg(test)]
mod tests;
