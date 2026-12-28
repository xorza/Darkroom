//! [`TieProbe`]: the tie line as the canvas draw tests against it.

use glam::Vec2;

use crate::core::document::tie::TieId;
use crate::core::document::wire_key::WireKey;
use crate::gui::pane::graph_ui::probe::tie_line::{TieCrossing, TieLine, WireCrossing};
use crate::gui::pane::graph_ui::scene::wire::Wire;

/// What the tie line crosses, as one pass drew it: what a release ties. Kept apart from the line,
/// which the app holds, as only a record knows the geometry.
#[derive(Debug, Default)]
pub(crate) struct TieMarks {
    pub(crate) wires: Vec<WireCrossing>,
    pub(crate) ties: Vec<TieCrossing>,
}

impl TieMarks {
    pub(crate) fn clear(&mut self) {
        self.wires.clear();
        self.ties.clear();
    }

    /// The mean of the wire crossings, where a new tie goes; `None` across no wire. The first
    /// crossing plus the mean offset from it: a plain sum of the points rounds (three of one x is
    /// not exactly 3x), setting the tie a hair off the line.
    pub(crate) fn center(&self) -> Option<Vec2> {
        let first = self.wires.first()?.point;
        let offset: Vec2 = self
            .wires
            .iter()
            .map(|crossing| crossing.point - first)
            .sum();
        Some(first + offset / self.wires.len() as f32)
    }
}

/// The tie line in flight, threaded through the wire and band draws so each records what the line
/// crosses with the geometry it paints, as the breaker probe does.
#[derive(Debug)]
pub(crate) struct TieProbe<'a> {
    live: Option<&'a TieLine>,
    marks: &'a mut TieMarks,
}

impl<'a> TieProbe<'a> {
    pub(crate) const fn new(live: Option<&'a TieLine>, marks: &'a mut TieMarks) -> Self {
        Self { live, marks }
    }

    /// Where the line first crosses `wire`, painted as `pieces`, recorded for the release.
    pub(crate) fn cross_wire(&mut self, wire: WireKey, pieces: &[Wire]) -> Option<WireCrossing> {
        let crossing = self.live?.first_crossing(wire, pieces)?;
        self.marks.wires.push(crossing);
        Some(crossing)
    }

    /// Whether the line crosses the band of `tie`, which runs from `a` to `b`, recorded for the
    /// release.
    pub(crate) fn cross_band(&mut self, tie: TieId, [a, b]: [Vec2; 2]) -> bool {
        let Some(along) = self.live.and_then(|line| line.crosses(a, b)) else {
            return false;
        };
        self.marks.ties.push(TieCrossing { tie, along });
        true
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use scenarium::{InputPort, NodeId, OutputPort, PortId};

    use crate::core::document::wire_key::{DataWire, WireKey};
    use crate::gui::pane::graph_ui::probe::tie_line::WireCrossing;
    use crate::gui::pane::graph_ui::probe::tie_probe::TieMarks;

    /// The center is the mean of the crossings, and none across no wire: (2, 0) and (6, 0) give
    /// (4, 0). A plain mean of three of one x is off it: 3 · 509.8 / 3 is not 509.8 in `f32`.
    #[test]
    fn a_ties_center_is_the_mean_of_its_crossings() {
        let mut marks = TieMarks::default();
        assert_eq!(marks.center(), None);
        let crossing = |x: f32| WireCrossing {
            wire: WireKey::Data(DataWire {
                output: OutputPort::new(NodeId::unique(), PortId::new(1)),
                input: InputPort::new(NodeId::unique(), PortId::new(1)),
            }),
            piece: 0,
            along: x / 600.0,
            point: Vec2::new(x, 0.0),
            dir: Vec2::Y,
        };
        marks.wires = [2.0, 6.0].map(crossing).to_vec();
        assert_eq!(marks.center(), Some(Vec2::new(4.0, 0.0)));
        marks.wires = [509.8; 3].map(crossing).to_vec();
        assert_eq!(marks.center(), Some(Vec2::new(509.8, 0.0)));
    }
}
