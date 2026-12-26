//! [`NodeRef`]: a node with its id attached.

use std::ops::Deref;

use crate::graph::node::Node;
use crate::identity::NodeId;

/// A [`Node`] with its id attached, the item [`Graph::iter`](crate::graph::Graph::iter) yields.
/// A node stores no id, and iteration is the one lookup whose caller does not already hold it.
#[derive(Clone, Copy, Debug)]
pub struct NodeRef<'a> {
    pub node_id: NodeId,
    /// Only the graph module's lookups mint one; readers go through [`Deref`].
    pub(super) node: &'a Node,
}

impl<'a> NodeRef<'a> {
    /// The node for as long as its graph is borrowed; a borrow through [`Deref`] ends with this
    /// handle.
    pub const fn get(self) -> &'a Node {
        self.node
    }
}

impl Deref for NodeRef<'_> {
    type Target = Node;

    fn deref(&self) -> &Self::Target {
        self.node
    }
}
