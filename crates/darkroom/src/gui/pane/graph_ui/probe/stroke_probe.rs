//! [`StrokeProbe`]: the stroke in flight as the canvas draws test what they paint against it.

use glam::Vec2;
use palantir::Rect;
use scenarium::NodeId;

use crate::core::document::tie::TieId;
use crate::core::document::wire_key::WireKey;
use crate::gui::pane::graph_ui::probe::scribble::Scribble;
use crate::gui::pane::graph_ui::probe::tie_line::{TieCrossing, TieLine, WireCrossing};
use crate::gui::pane::graph_ui::scene::wire::Wire;

/// What the scribble crosses, as one pass drew it: what a release cuts. Kept apart from the
/// scribble, which the app holds, as only a record knows the geometry.
#[derive(Debug, Default)]
pub(crate) struct CutMarks {
    /// Live wires and ghosts.
    pub(crate) wires: Vec<WireKey>,
    pub(crate) nodes: Vec<NodeId>,
}

impl CutMarks {
    pub(crate) fn clear(&mut self) {
        self.wires.clear();
        self.nodes.clear();
    }
}

/// What the tie line crosses, as one pass drew it: what a release ties. Kept apart from the line,
/// which the app holds, as only a record knows the geometry.
#[derive(Clone, Debug, Default)]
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

/// The stroke in flight, threaded through the draws of the nodes, the wires and the ties, so each
/// tests the geometry it paints and marks what the stroke crosses for the release in the same call:
/// nothing is marked without a stroke. Everything is in the stroke's own frame, the inner canvas's
/// world coords, so the probe converts nothing.
#[derive(Debug)]
pub(crate) enum StrokeProbe<'a> {
    Idle,
    Cut {
        scribble: &'a Scribble,
        marks: &'a mut CutMarks,
    },
    Tie {
        line: &'a TieLine,
        marks: &'a mut TieMarks,
    },
}

/// What the stroke does to a wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WireHit {
    None,
    Cut,
    /// A tie line crosses it, first on this piece of it.
    Tied {
        piece: usize,
    },
}

impl StrokeProbe<'_> {
    /// Tests `wire`, painted as `pieces`.
    pub(crate) fn hit_wire(&mut self, wire: WireKey, pieces: &[Wire]) -> WireHit {
        match self {
            Self::Cut { scribble, marks } => {
                if pieces.iter().any(|piece| scribble.intersects_wire(piece)) {
                    marks.wires.push(wire);
                    return WireHit::Cut;
                }
            }
            Self::Tie { line, marks } => {
                if let Some(crossing) = line.first_crossing(wire, pieces) {
                    marks.wires.push(crossing);
                    return WireHit::Tied {
                        piece: crossing.piece,
                    };
                }
            }
            Self::Idle => {}
        }
        WireHit::None
    }

    /// Whether the scribble cuts the node, whose body is `body`.
    pub(crate) fn cuts_node(&mut self, node_id: NodeId, body: Rect) -> bool {
        let Self::Cut { scribble, marks } = self else {
            return false;
        };
        let cuts = scribble.intersects_rect(body);
        if cuts {
            marks.nodes.push(node_id);
        }
        cuts
    }

    /// Whether the tie line crosses the band of `tie`, which runs from `a` to `b`.
    pub(crate) fn crosses_band(&mut self, tie: TieId, [a, b]: [Vec2; 2]) -> bool {
        let Self::Tie { line, marks } = self else {
            return false;
        };
        let Some(along) = line.crosses(a, b) else {
            return false;
        };
        marks.ties.push(TieCrossing { tie, along });
        true
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use scenarium::{InputPort, NodeId, OutputPort, PortId};

    use crate::core::document::wire_key::{DataWire, WireKey};
    use crate::gui::pane::graph_ui::probe::stroke_probe::TieMarks;
    use crate::gui::pane::graph_ui::probe::tie_line::WireCrossing;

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
