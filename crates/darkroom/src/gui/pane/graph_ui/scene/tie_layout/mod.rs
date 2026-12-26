//! [`TieLayout`]: each tie's band and each tied wire's pieces, for one frame.

use common::Libm;
use std::mem;
use std::ops::Range;

use glam::Vec2;

use crate::core::document::graph_view::GraphView;
use crate::core::document::tie::{TieAngle, TieId};
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::graph_ui::scene::wire::{Wire, WireForm};
use crate::gui::port_ref::PortRef;

/// World units between two strands of a band, and the band's length past its outer strands.
pub(crate) const SLOT_SPACING: f32 = 9.0;

/// The least a mean of unit vectors measures, as a share of their count, for its direction to be
/// more than what their sum's rounding left.
const MEAN_MIN: f32 = 1e-4;

/// A tied piece's handles are this share of its chord, within [`MIN_HANDLE`, `MAX_HANDLE`].
const HANDLE_SHARE: f32 = 0.4;
const MIN_HANDLE: f32 = 24.0;
const MAX_HANDLE: f32 = 140.0;

/// The way strands that run along `runs` pass a band: the unit vector along their mean axis, each
/// angle doubled so that opposite runs agree instead of canceling
/// (`crates/darkroom/AGENTS.md`, "Wire ties"). It points as most of them run, and rightward where as
/// many run each way, which no order of the runs changes. Rightward too where their axes cancel, as
/// two at right angles do.
pub(crate) fn strand_dir(runs: impl Iterator<Item = Vec2>) -> Vec2 {
    let (mut doubled, mut way, mut count) = (Vec2::ZERO, Vec2::ZERO, 0.0);
    for run in runs {
        let run = run.normalize_or_zero();
        doubled += Vec2::new(run.x * run.x - run.y * run.y, 2.0 * run.x * run.y);
        way += run;
        count += 1.0;
    }
    if doubled.length() <= MEAN_MIN * count {
        return Vec2::X;
    }
    // The half angle's sine and cosine off the full one's, whichever is not near zero first.
    let Vec2 { x: cos, y: sin } = doubled.normalize();
    let axis = if cos >= 0.0 {
        let half_cos = f32::midpoint(1.0, cos).sqrt();
        Vec2::new(half_cos, sin / (2.0 * half_cos))
    } else {
        let half_sin = f32::midpoint(1.0, -cos).sqrt().copysign(sin);
        Vec2::new(sin / (2.0 * half_sin), half_sin)
    };
    if way.dot(axis) < -MEAN_MIN * count {
        -axis
    } else {
        axis
    }
}

/// Where each tie's band stands this frame and where each tied wire runs through it, rebuilt
/// each frame into buffers it keeps, so a settled frame allocates nothing.
///
/// A strand's slot is derived, never stored: the barycenter of its two neighbouring points along
/// the band axis orders the band, the crossing-reduction heuristic of layered graph drawing
/// (Sugiyama, Tagawa, Toda 1981). `crates/darkroom/AGENTS.md`, "Wire ties", "A route is stored, a
/// strand's slot is derived", holds the decision.
#[derive(Debug, Default)]
pub(crate) struct TieLayout {
    bands: Vec<Band>,
    wires: Vec<RoutedWire>,
    /// Each strand through a band, grouped by band: [`Band::strands`] indexes it.
    strands: Vec<Strand>,
    /// For step `k` of wire `w`, the index into [`Self::strands`] of its strand, at
    /// `wires[w].steps.start + k`.
    step_strand: Vec<u32>,
    slots: Vec<Vec2>,
    /// One band's strands with the value that orders them, sorted in place.
    order: Vec<Ordered>,
    pieces: Vec<Wire>,
}

#[derive(Clone, Debug)]
pub(crate) struct Band {
    pub(crate) tie: TieId,
    pub(crate) angle: TieAngle,
    pub(crate) center: Vec2,
    /// The way the strands run through the band, a unit vector.
    pub(crate) dir: Vec2,
    /// The band's own direction, square to [`Self::dir`]: `dir.perp()`.
    pub(crate) axis: Vec2,
    /// Its strands, a range of [`TieLayout::strands`]; empty when the canvas places none of its
    /// wires' ends yet.
    strands: Range<u32>,
}

impl Band {
    pub(crate) const fn strand_count(&self) -> u32 {
        self.strands.end - self.strands.start
    }
}

#[derive(Clone, Debug)]
struct RoutedWire {
    key: WireKey,
    start: Vec2,
    end: Vec2,
    steps: Range<u32>,
    pieces: Range<u32>,
}

#[derive(Clone, Copy, Debug)]
struct Strand {
    band: u32,
    wire: u32,
    step: u32,
}

#[derive(Clone, Copy, Debug)]
struct Ordered {
    along: f32,
    key: WireKey,
    strand: u32,
}

/// What of a neighbouring tie a strand reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    /// The tie's center, one point for every strand through it.
    Center,
    /// The strand's own slot in it.
    Slot,
}

/// Where a wire's two ends sit: its output's port or its event's glyph, and its input's port or
/// its trigger's glyph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WireSpan {
    pub(crate) start: Vec2,
    pub(crate) end: Vec2,
}

impl WireSpan {
    /// The ends of `wire`, of the graph in view, as `geometry` places them, or `None` while a port
    /// has not recorded yet.
    pub(crate) fn of(
        geometry: &CanvasGeometry,
        graph_ctx: GraphCtx<'_>,
        wire: WireKey,
        form: WireForm,
    ) -> Option<Self> {
        let (start, end) = match wire {
            WireKey::Data(DataWire { output, input }) => (
                geometry.port_center(graph_ctx, PortRef::from(output), form)?,
                geometry.port_center(graph_ctx, PortRef::from(input), form)?,
            ),
            WireKey::Event(subscription) => (
                geometry.event_center(graph_ctx, subscription.event, form)?,
                geometry.trigger_center(graph_ctx, subscription.trigger, form)?,
            ),
        };
        Some(Self { start, end })
    }
}

impl TieLayout {
    pub(crate) fn rebuild(&mut self, view: &GraphView, span: impl Fn(WireKey) -> Option<WireSpan>) {
        self.clear();
        self.bands
            .extend(view.ties.iter().map(|(&tie, placed)| Band {
                tie,
                angle: placed.angle,
                center: placed.pos,
                dir: Vec2::X,
                axis: Vec2::Y,
                strands: 0..0,
            }));
        for (&key, route) in &view.routes {
            let Some(WireSpan { start, end }) = span(key) else {
                continue;
            };
            let wire = u32::try_from(self.wires.len()).expect("a frame's wires fit a u32");
            let first = self.step_strand.len() as u32;
            for (step, tie) in route.iter().enumerate() {
                let band = self
                    .bands
                    .binary_search_by_key(tie, |band| band.tie)
                    .expect("a valid view's routes name its ties");
                self.strands.push(Strand {
                    band: band as u32,
                    wire,
                    step: step as u32,
                });
                self.step_strand.push(0);
            }
            self.wires.push(RoutedWire {
                key,
                start,
                end,
                steps: first..self.step_strand.len() as u32,
                pieces: 0..0,
            });
        }
        self.group_strands();
        self.turn_bands();
        self.place_slots();
        self.lay_pieces();
    }

    pub(crate) fn bands(&self) -> &[Band] {
        &self.bands
    }

    pub(crate) fn band(&self, tie: TieId) -> Option<&Band> {
        let idx = self
            .bands
            .binary_search_by_key(&tie, |band| band.tie)
            .ok()?;
        Some(&self.bands[idx])
    }

    /// The cubics `wire` runs as, from its output end to its input end, or `None` for a wire
    /// with no route or with an end the canvas does not place.
    pub(crate) fn pieces(&self, wire: WireKey) -> Option<&[Wire]> {
        let idx = self
            .wires
            .binary_search_by_key(&wire, |routed| routed.key)
            .ok()?;
        Some(&self.pieces[range(&self.wires[idx].pieces)])
    }

    fn clear(&mut self) {
        let Self {
            bands,
            wires,
            strands,
            step_strand,
            slots,
            order,
            pieces,
        } = self;
        bands.clear();
        wires.clear();
        strands.clear();
        step_strand.clear();
        slots.clear();
        order.clear();
        pieces.clear();
    }

    /// Sort the strands by band, give each band its range, and point each step at its strand.
    fn group_strands(&mut self) {
        self.strands
            .sort_unstable_by_key(|strand| (strand.band, strand.wire, strand.step));
        let mut idx = 0;
        for (band_idx, band) in self.bands.iter_mut().enumerate() {
            let start = idx;
            while self
                .strands
                .get(idx)
                .is_some_and(|strand| strand.band as usize == band_idx)
            {
                idx += 1;
            }
            band.strands = start as u32..idx as u32;
        }
        for (strand_idx, strand) in self.strands.iter().enumerate() {
            let at = self.wires[strand.wire as usize].steps.start + strand.step;
            self.step_strand[at as usize] = strand_idx as u32;
        }
    }

    /// Point each band's strands: a pinned angle, or the mean of its strands' chords between their
    /// neighbouring tie centers or ends.
    fn turn_bands(&mut self) {
        for band_idx in 0..self.bands.len() {
            let band = &self.bands[band_idx];
            let dir = match band.angle {
                TieAngle::Pinned(degrees) => {
                    let (sin, cos) = degrees.to_radians().libm_sin_cos();
                    Vec2::new(sin, -cos)
                }
                TieAngle::Auto => {
                    strand_dir(self.strands[range(&band.strands)].iter().map(|&strand| {
                        self.after(strand, At::Center) - self.before(strand, At::Center)
                    }))
                }
            };
            let band = &mut self.bands[band_idx];
            band.dir = dir;
            band.axis = dir.perp();
        }
    }

    /// Give each strand its slot: ordered in its band first by the middle of its wire's two ends, an
    /// order every band of a chain shares, then twice by its two neighbouring points, forward over
    /// the bands and back, each read as it now stands. Refused: a first order by the neighbours'
    /// tie centers, which are the same for two wires through three ties, and a sweep that reads the
    /// slots of the sweep before, where the neighbours swap at once and never settle.
    fn place_slots(&mut self) {
        self.slots.resize(self.strands.len(), Vec2::ZERO);
        let count = self.bands.len();
        for band_idx in 0..count {
            self.order_band(band_idx, |layout, strand| {
                let wire = &layout.wires[strand.wire as usize];
                wire.start.midpoint(wire.end)
            });
        }
        for band_idx in (0..count).chain((0..count).rev()) {
            self.order_band(band_idx, |layout, strand| {
                let before = layout.before(strand, At::Slot);
                before.midpoint(layout.after(strand, At::Slot))
            });
        }
    }

    /// Order one band's strands by where `mid` puts each along the axis, equal ones by wire key, and
    /// give them slots [`SLOT_SPACING`] apart about the center.
    fn order_band(&mut self, band_idx: usize, mid: impl Fn(&Self, Strand) -> Vec2) {
        let mut order = mem::take(&mut self.order);
        order.clear();
        let band = &self.bands[band_idx];
        order.extend(range(&band.strands).map(|strand_idx| {
            let strand = self.strands[strand_idx];
            Ordered {
                along: (mid(self, strand) - band.center).dot(band.axis),
                key: self.wires[strand.wire as usize].key,
                strand: strand_idx as u32,
            }
        }));
        order.sort_unstable_by(|a, b| a.along.total_cmp(&b.along).then_with(|| a.key.cmp(&b.key)));
        let middle = (order.len() as f32 - 1.0) * 0.5;
        for (rank, ordered) in order.iter().enumerate() {
            self.slots[ordered.strand as usize] =
                band.center + band.axis * ((rank as f32 - middle) * SLOT_SPACING);
        }
        self.order = order;
    }

    /// Each routed wire's cubics: port to tie, tie to tie, tie to port. At a tie the tangent runs
    /// along the band's strand direction, signed by the wire's travel, so the curve is G1 there;
    /// a ribbon piece between two ties takes its handles from the chord between their centers, so
    /// its strands share their handles.
    fn lay_pieces(&mut self) {
        for wire_idx in 0..self.wires.len() {
            let first = self.pieces.len() as u32;
            let steps = self.wires[wire_idx].steps.end - self.wires[wire_idx].steps.start;
            for piece in 0..=steps {
                let from = self.point(wire_idx, piece);
                let to = self.point(wire_idx, piece + 1);
                let chord = if piece > 0 && piece < steps {
                    self.center_of_step(wire_idx, piece)
                        .distance(self.center_of_step(wire_idx, piece - 1))
                } else {
                    from.distance(to)
                };
                let handle = (chord * HANDLE_SHARE).clamp(MIN_HANDLE, MAX_HANDLE);
                self.pieces.push(Wire {
                    p0: from,
                    p1: from + self.tangent(wire_idx, piece) * handle,
                    p2: to - self.tangent(wire_idx, piece + 1) * handle,
                    p3: to,
                });
            }
            self.wires[wire_idx].pieces = first..self.pieces.len() as u32;
        }
    }

    /// Point `idx` of a wire: its start at `0`, the slot of step `idx - 1` between, its end last.
    fn point(&self, wire_idx: usize, idx: u32) -> Vec2 {
        let wire = &self.wires[wire_idx];
        let steps = wire.steps.end - wire.steps.start;
        match idx {
            0 => wire.start,
            idx if idx > steps => wire.end,
            idx => self.slots[self.step_strand[(wire.steps.start + idx - 1) as usize] as usize],
        }
    }

    /// The way a wire runs at its point `idx`: rightward at its two ends, as [`Wire::new`] leaves
    /// and arrives, and along the band at a slot, toward the wire's next point.
    fn tangent(&self, wire_idx: usize, idx: u32) -> Vec2 {
        let wire = &self.wires[wire_idx];
        let steps = wire.steps.end - wire.steps.start;
        match idx {
            idx if idx == 0 || idx > steps => Vec2::X,
            idx => {
                let band = &self.bands[self.strand_at(wire_idx, idx - 1).band as usize];
                let travel = self.point(wire_idx, idx + 1) - self.point(wire_idx, idx - 1);
                if travel.dot(band.dir) < 0.0 {
                    -band.dir
                } else {
                    band.dir
                }
            }
        }
    }

    fn center_of_step(&self, wire_idx: usize, step: u32) -> Vec2 {
        self.bands[self.strand_at(wire_idx, step).band as usize].center
    }

    fn strand_at(&self, wire_idx: usize, step: u32) -> Strand {
        let at = self.wires[wire_idx].steps.start + step;
        self.strands[self.step_strand[at as usize] as usize]
    }

    /// The point before `strand` on its wire: the wire's start, or the previous tie's `at`.
    fn before(&self, strand: Strand, at: At) -> Vec2 {
        let wire = &self.wires[strand.wire as usize];
        if strand.step == 0 {
            return wire.start;
        }
        self.neighbour(strand.wire, strand.step - 1, at)
    }

    /// The point after `strand` on its wire: the wire's end, or the next tie's `at`.
    fn after(&self, strand: Strand, at: At) -> Vec2 {
        let wire = &self.wires[strand.wire as usize];
        if strand.step + 1 == wire.steps.end - wire.steps.start {
            return wire.end;
        }
        self.neighbour(strand.wire, strand.step + 1, at)
    }

    fn neighbour(&self, wire: u32, step: u32, at: At) -> Vec2 {
        match at {
            At::Slot => self.point(wire as usize, step + 1),
            At::Center => self.center_of_step(wire as usize, step),
        }
    }
}

const fn range(range: &Range<u32>) -> Range<usize> {
    range.start as usize..range.end as usize
}

#[cfg(test)]
mod tests;
