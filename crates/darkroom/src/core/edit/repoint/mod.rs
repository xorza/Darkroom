//! The files a document reads, and the edits that point it at copies of them.
//!
//! - **Only a file an input reads counts**, by its constant or an interface input's default: not a
//!   folder, not a path an input writes, and not what a ghost holds, as no declaration says it
//!   names a file to read. Nor does one a followed or locked compound reads, which takes no edit.

use std::collections::{BTreeMap, BTreeSet};

use scenarium::{Binding, CompoundId, ConstValue, GraphId, InputPort, Interface, Library};

use crate::core::document::Document;
use crate::core::document::path_use::PathUse;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;

/// The path of each file `document` reads. An empty one is unset and names none.
pub(crate) fn files_read(document: &Document, library: &Library) -> BTreeSet<String> {
    reading_inputs(document, library)
        .into_iter()
        .map(|(_, _, value)| value)
        .chain(editable_interfaces(document).flat_map(|(_, interface)| reading_defaults(interface)))
        .flat_map(|value| value.as_fs_paths().into_iter().flatten())
        .filter(|path| !path.is_empty())
        .cloned()
        .collect()
}

/// The edits that put, where `document` as it stands now reads a file `copies` names, the path of
/// its copy; `None` where it reads none.
pub(crate) fn plan(
    document: &Document,
    library: &Library,
    copies: &BTreeMap<String, String>,
) -> Option<Plan> {
    let mut plan = Plan::default();
    for (graph, port, value) in reading_inputs(document, library) {
        let mut value = value.clone();
        if repoint(&mut value, copies) {
            plan.graph(graph, [GraphIntent::set_input(port, Binding::Const(value))]);
        }
    }
    for (id, interface) in editable_interfaces(document) {
        if reading_defaults(interface).next().is_none() {
            continue;
        }
        let mut to = interface.clone();
        let mut changed = false;
        to.retain_defaults(|data_type, value| {
            if PathUse::of_type(data_type) == Some(PathUse::Reads) {
                changed |= repoint(value, copies);
            }
            true
        });
        if changed {
            let to = Box::new(to);
            plan.compound(CompoundIntent::SetInterface { id, to });
        }
    }
    (!plan.is_empty()).then_some(plan)
}

/// Point each path of `value` that `copies` names at its copy; whether there was one.
fn repoint(value: &mut ConstValue, copies: &BTreeMap<String, String>) -> bool {
    let mut changed = false;
    for path in value.as_fs_paths_mut().into_iter().flatten() {
        if let Some(copy) = copies.get(path.as_str()) {
            path.clone_from(copy);
            changed = true;
        }
    }
    changed
}

/// Each interface of `document` that takes edits.
fn editable_interfaces(document: &Document) -> impl Iterator<Item = (CompoundId, &Interface)> {
    document
        .graphs
        .compounds()
        .filter(|&(id, _)| document.read_only(GraphId::Compound(id)).is_none())
        .map(|(id, compound)| (id, &compound.decl.interface))
}

/// The defaults of `interface` on inputs that read files.
fn reading_defaults(interface: &Interface) -> impl Iterator<Item = &ConstValue> {
    interface
        .inputs()
        .iter()
        .filter(|input| PathUse::of_type(input.data_type) == Some(PathUse::Reads))
        .filter_map(|input| input.default_value.as_ref())
}

/// Each live constant of `document` on an input that reads files, in graph order, outside a
/// compound that takes no edit.
fn reading_inputs<'a>(
    document: &'a Document,
    library: &Library,
) -> Vec<(GraphId, InputPort, &'a ConstValue)> {
    let mut reading = Vec::new();
    for (graph, held) in document.graphs.graphs() {
        if document.read_only(graph).is_some() {
            continue;
        }
        let scope = document.graphs.scope(library, graph);
        for (port, binding) in held.wiring().bindings() {
            let Binding::Const(value) = binding else {
                continue;
            };
            if PathUse::of_input(scope, held, port) == Some(PathUse::Reads) {
                reading.push((graph, port, value));
            }
        }
    }
    reading
}

#[cfg(test)]
mod tests;
