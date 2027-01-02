//! The reversible primitives an edit lands as, and the history stores.
//!
//! An [`UndoStep`](undo_step::UndoStep) is what an edit changes of the document, with what a replay
//! in either [`Direction`](change::Direction) writes there.
//!
//! # Decisions
//!
//! - **An edit of a graph is one patch, not a kind of step.** Each thing a
//!   [`GraphPatch`](graph_patch::GraphPatch) changes, a node, an input, a place, a route, is a key
//!   with its value before and after, so one write, one undo and one fold serve every edit, and an
//!   edit that reaches several things, as a removal and the wires it ends, is one step. As tldraw's
//!   history of record diffs
//!   ([`RecordsDiff`](https://github.com/tldraw/tldraw/blob/main/packages/store/src/lib/RecordsDiff.ts)).
//!   Refused: a payload and a write for each kind of edit, which spell the same replay nine times;
//!   a snapshot of the graph a step, by which a slider over a graph of 1,000 nodes leaves a history
//!   a few tens of entries deep.
//! - **What is written beside the graphs is a step of its own**: a compound, its definition, name,
//!   interface and side. In the patch they would make it a diff of the whole document.

pub(crate) mod change;
pub(crate) mod graph_draft;
pub(crate) mod graph_patch;
pub(crate) mod set_compound;
pub(crate) mod set_compound_name;
pub(crate) mod set_definition;
pub(crate) mod set_interface;
pub(crate) mod set_side;
mod swaps;
pub(crate) mod undo_step;

#[cfg(test)]
mod tests;
