//! [`Tie`]: a cable tie that gathers wires into a ribbon on the canvas.

use common::Id;
use glam::Vec2;
use serde::{Deserialize, Serialize};

pub(crate) type TieId = Id<Tie>;

/// Where a tie sits and how its band turns. Layout only: compile, plan and run never read it.
/// Its wires are the routes that name it, in
/// [`GraphView::routes`](crate::core::document::graph_view::GraphView::routes).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tie {
    pub(crate) pos: Vec2,
    pub(crate) angle: TieAngle,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum TieAngle {
    /// Square to the mean direction of its strands.
    Auto,
    /// The band's angle, in degrees from `+x` toward `+y`, in `[0, 360)`.
    Pinned(f32),
}

impl TieAngle {
    /// Whether a pinned angle is in `[0, 360)`; a non-finite one is not.
    pub(crate) fn is_valid(self) -> bool {
        match self {
            Self::Auto => true,
            Self::Pinned(degrees) => (0.0..360.0).contains(&degrees),
        }
    }
}
