//! The name a new node takes among a graph's titles.

use scenarium::{Graph as CoreGraph, Scope};

use crate::core::document::free_name::free_name;

/// [`free_name`] among the titles `graph`'s nodes read in `scope`. A node with no name of its own
/// reads its declaration's and takes no number.
pub(super) fn free<'a>(graph: &'a CoreGraph, scope: Scope<'a>, wanted: &str) -> String {
    free_name(wanted, graph.iter().map(|node| scope.title(node.get())))
}

#[cfg(test)]
mod tests;
