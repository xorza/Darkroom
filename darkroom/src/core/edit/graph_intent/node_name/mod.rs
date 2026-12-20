//! The name a new node takes: its own, or the next free number on it.

use scenarium::{Graph as CoreGraph, Scope};

/// `wanted` when no node of `graph` reads that title in `scope`, else its base (a trailing
/// ` <number>` taken off) with the smallest number from 2 that no node reads: a second "Blend" is
/// "Blend 2", and a copy of "Blend 2" is "Blend 3". Blender names copies the same way (`Cube`,
/// `Cube.001`). A node with no name of its own reads its declaration's and takes no number.
pub(super) fn free(graph: &CoreGraph, scope: Scope<'_>, wanted: &str) -> String {
    let taken = |name: &str| graph.iter().any(|node| scope.title(&node) == name);
    if !taken(wanted) {
        return wanted.to_owned();
    }
    let base = match wanted.rsplit_once(' ') {
        Some((base, number))
            if !base.is_empty() && number.parse::<usize>().is_ok_and(|n| n >= 2) =>
        {
            base
        }
        _ => wanted,
    };
    // Each node takes at most one number, so one of node count plus one numbers from 2 is free.
    let node_count = graph.len();
    (2..=node_count + 2)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken(name))
        .expect("n nodes leave one of n + 1 numbers free")
}

#[cfg(test)]
mod tests;
