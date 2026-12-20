//! Built-in "special" nodes: node kinds with a hardcoded declaration that the engine recognizes
//! by identity, rather than user-registered [`Func`]s.
//!
//! A new special case is a new [`SpecialNode`] variant plus a hardcoded spec in a child module
//! (e.g. [`run_sinks`]); [`SpecialNode::func`] maps it to its interface.

pub(crate) mod run_sinks;

use serde::{Deserialize, Serialize};

use crate::decl::func::Func;
use crate::graph::node::special::run_sinks::run_sinks_func;

/// A built-in node identified by *kind*, not by a `FuncId`; its ports and lambda come from
/// [`func`](SpecialNode::func).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum SpecialNode {
    /// An event sink with no data ports. When an event it subscribes to fires, the engine seeds
    /// the run with *every* sink node. Interface in `run_sinks`.
    RunSinks,
}

/// Every special node (default config), for the editor's node-add menu.
pub const SPECIAL_NODES: &[SpecialNode] = &[SpecialNode::RunSinks];

impl SpecialNode {
    /// This node's hardcoded interface and lambda.
    pub fn func(self) -> &'static Func {
        match self {
            Self::RunSinks => run_sinks_func(),
        }
    }
}
