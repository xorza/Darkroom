//! [`ViewTarget`]: which node a viewer tab shows.

use scenarium::ProgramId;
use serde::{Deserialize, Serialize};

/// Which node a viewer tab shows, as
/// [`InspectTarget`](crate::core::document::inspect_target::InspectTarget) follows the selection
/// or holds one node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) enum ViewTarget {
    /// The document's active preview, the node last asked for; the tab asks for one while there is
    /// none.
    Active,
    /// One node, whatever is active; the tab closes with its node.
    Node(ProgramId),
}
