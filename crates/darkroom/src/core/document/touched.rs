//! [`Touched`]: which graphs a batch of edits wrote.
//!
//! # Decisions
//!
//! - **An edit says which graph it touched**: none, one, or several. A pane drops what it kept of
//!   removed nodes for its own graph alone, and an interface edit, which changes ports in every
//!   graph that places an instance, says several. A relayout is the window's, whichever graph owed
//!   it.

use std::ops::BitOr;

use scenarium::GraphId;

/// Which graphs a batch of edits wrote, folded with no allocation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Touched {
    #[default]
    Nothing,
    Graph(GraphId),
    Several,
}

impl Touched {
    /// Whether an edit of this reach wrote `graph`; `Several` may have.
    pub(crate) fn reaches(self, graph: GraphId) -> bool {
        match self {
            Self::Nothing => false,
            Self::Graph(touched) => touched == graph,
            Self::Several => true,
        }
    }
}

impl BitOr for Touched {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::Nothing, other) | (other, Self::Nothing) => other,
            (Self::Graph(a), Self::Graph(b)) if a == b => self,
            _ => Self::Several,
        }
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{CompoundId, GraphId};

    use crate::core::document::touched::Touched;

    /// The fold of the graphs a batch wrote: nothing yields the other side, one graph twice is
    /// that graph, two graphs or several with anything are several.
    #[test]
    fn touched_folds_to_the_one_graph_or_several() {
        let (main, sub) = (
            Touched::Graph(GraphId::Main),
            Touched::Graph(GraphId::Compound(CompoundId::from_u128(1))),
        );
        let cases = [
            (Touched::Nothing, Touched::Nothing, Touched::Nothing),
            (Touched::Nothing, main, main),
            (main, Touched::Nothing, main),
            (main, main, main),
            (main, sub, Touched::Several),
            (sub, main, Touched::Several),
            (Touched::Several, Touched::Nothing, Touched::Several),
            (Touched::Nothing, Touched::Several, Touched::Several),
            (Touched::Several, main, Touched::Several),
        ];
        for (a, b, folded) in cases {
            assert_eq!(a | b, folded, "{a:?} | {b:?}");
        }
        assert!(main.reaches(GraphId::Main));
        assert!(!sub.reaches(GraphId::Main));
        assert!(Touched::Several.reaches(GraphId::Main));
        assert!(!Touched::Nothing.reaches(GraphId::Main));
    }
}
