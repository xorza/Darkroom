//! [`GhostNode`]: a node its graph cannot hold, kept with why.
//!
//! # Decisions
//!
//! - **A ghost is what a graph keeps and cannot hold: a ghost node, a ghost wire, a ghost port.**
//!   One word for the three; "stub" is left to the test doubles
//!   ([`stub_func`](crate::internals::stub_func)).
//! - **Why a node was detached is kept with its ghost**: a node detached for a rule across
//!   graphs, a loop or a bound, still resolves, so the reason cannot be read off it again. Every
//!   ghost node that resolves is attached at the next load, which decides again.
//! - **A ghost node holds no wiring.** Each binding and subscription that touched it is among
//!   its graph's [`GhostWiring`](crate::GhostWiring), once, whichever of its ends is the ghost.
//!   Refused: the wiring in each ghost node's own record, which held a wire between two of them
//!   at the one detached first and lost it when the other returned alone.
//! - **A ghost node holds what it declared**, taken when it is detached: from the file's
//!   [`Manifest`](crate::Manifest) for a func the library lacks, from its declaration for a node
//!   that resolves and is refused. So a definition with its ghosts is one value in a clip, an
//!   undo step and a library file. Refused: the declarations of missing funcs in a table of the
//!   set, which a compound travels without.

use ::serde::{Deserialize, Serialize};

use crate::decl::saved_decl::SavedDecl;
use crate::graph::error::DetachReason;
use crate::graph::node::Node;

/// A node its graph cannot hold, and why the load took it out. Kept in the graph beside its nodes
/// so settings and wiring outlive a library that lost a func. No edit wires to one: it and its
/// wiring are a frozen record until a load attaches it again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GhostNode {
    pub node: Node,
    pub reason: DetachReason,
    /// What the node declared when the load took it out: from the file's manifest for a func the
    /// library lacks, from its declaration for a node that resolves and is refused. `None` when
    /// nothing knew it: a missing compound, a func no manifest listed.
    pub saved: Option<SavedDecl>,
}

/// What a graph holds under a node's id, so no edit leaves a node and a ghost node under one;
/// [`InputState`](crate::InputState) for nodes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeState {
    Absent,
    Live(Node),
    Ghost(GhostNode),
}

impl GhostNode {
    /// Its own name, else its saved declaration's name, else empty.
    pub fn title(&self) -> &str {
        self.node
            .name
            .as_deref()
            .or_else(|| self.saved.as_ref().map(|saved| saved.name.as_str()))
            .unwrap_or_default()
    }
}
