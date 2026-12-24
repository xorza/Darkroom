//! [`CompoundIntent`]: an edit of the document's set of graphs, rather than of one graph.
//!
//! # Decisions
//!
//! - **A compound edit is a document edit**: one undo history, and the change is in every
//!   instance at once, with no publish step inside a document. As Houdini, where "other instances
//!   of the same asset will get the same changes" ([editing
//!   assets](https://www.sidefx.com/docs/houdini/assets/edit.html)). Refused: a draft with Apply, a
//!   mode to enter and leave.
//! - **An edit of the set of graphs is a request of its own**, committed into the same history
//!   entry as the graph edits of its batch, so a collapse is one undo. Refused: a graph intent on
//!   the main graph that writes other graphs, which hides what it touches.

use std::collections::BTreeMap;

use scenarium::{
    Compound, CompoundId, Graph, GraphId, InputPort, InputState, Interface, Library, Manifest,
    RefusedFate, TypeNames,
};

use crate::core::document::Document;
use crate::core::document::compound_side::{CompoundSide, SideMarks};
use crate::core::document::sync_state::{DefinitionDigest, Synced};
use crate::core::edit::bring_in::{Carried, Entered};
use crate::core::edit::error::{EditRefusal, IntentError};
use crate::core::edit::step::change::Change;
use crate::core::edit::step::graph_step::GraphStep;
use crate::core::edit::step::set_compound::SetCompound;
use crate::core::edit::step::set_compound_name::SetCompoundName;
use crate::core::edit::step::set_definition::SetDefinition;
use crate::core::edit::step::set_input::SetInput;
use crate::core::edit::step::set_interface::SetInterface;
use crate::core::edit::step::set_side::SetSide;
use crate::core::edit::step::set_ties::SetTies;
use crate::core::edit::step::undo_step::UndoStep;
use crate::core::edit::unwired;

/// An edit of a compound's definition: one coming in or going out, its interface or its name.
/// Travels as a
/// [`DocumentRequest::Compound`](crate::core::edit::document_request::DocumentRequest::Compound),
/// or in a [`Plan`](crate::core::edit::plan::Plan) where it lands several steps, as an update does.
#[derive(Clone, Debug)]
pub(crate) enum CompoundIntent {
    /// Put a new definition in, with its side. Boxed: it dwarfs the rest.
    Add(Box<NewCompound>),
    Remove {
        id: CompoundId,
    },
    /// Set a compound's interface, dropping each binding the new one does not hold, in every
    /// graph; an input that loses its wire so takes its default. Boxed: it dwarfs the rest.
    SetInterface {
        id: CompoundId,
        to: Box<Interface>,
    },
    /// Rename a compound to `to`, trimmed: a blank name keeps the current one, and one another
    /// compound holds takes the next free number, as Make Unique does.
    Rename {
        id: CompoundId,
        to: String,
    },
    /// Mark a compound shared, so the library lists it while the document is a library file, or
    /// take the mark off.
    SetShared {
        id: CompoundId,
        shared: bool,
    },
    /// Put the library's definition in place of the copy under its id, keeping each instance's
    /// bindings that the library's interface holds. Boxed: whole definitions.
    Update(Box<Update>),
    /// Record that compound `id` as it stands is a copy of the library's definition of digest
    /// `library`, as a publish and a follow do.
    Synced {
        id: CompoundId,
        library: DefinitionDigest,
    },
    SetFollows {
        id: CompoundId,
        follows: bool,
    },
    SetLocked {
        id: CompoundId,
        locked: bool,
    },
}

/// What [`CompoundIntent::Update`] puts in: the library's definition under the copy's id, last,
/// after each definition it places, and the manifest of their file.
#[derive(Clone, Debug)]
pub(crate) struct Update {
    pub(crate) id: CompoundId,
    pub(crate) carried: Vec<Carried>,
    pub(crate) manifest: Manifest,
}

#[derive(Clone, Debug)]
pub(crate) struct NewCompound {
    pub(crate) id: CompoundId,
    pub(crate) compound: Compound,
    pub(crate) side: CompoundSide,
    /// The digest of the library definition it is a copy of, which its side records as synced once
    /// the document holds it.
    pub(crate) library: Option<DefinitionDigest>,
    /// The names its file gave its types, which the set learns
    /// ([`GraphSet::learn_type_names`](scenarium::GraphSet::learn_type_names)); none for one made
    /// here.
    pub(crate) type_names: TypeNames,
}

impl CompoundIntent {
    /// Build and apply this edit against `document`, pushing its step onto `steps`: none for a
    /// stale one or a no-op. A removal of a compound nodes still place is refused.
    ///
    /// # Panics
    /// On an `Add` under an id the document holds: ids are minted fresh.
    pub(crate) fn commit(
        self,
        document: &mut Document,
        library: &Library,
        steps: &mut Vec<UndoStep>,
    ) -> Result<(), IntentError> {
        if let Self::SetInterface { id, .. } | Self::Rename { id, .. } = &self
            && let Some(why) = document.read_only(GraphId::Compound(*id))
        {
            return Err(EditRefusal::ReadOnly { why }.into());
        }
        let step = match self {
            Self::Add(new) => {
                let NewCompound {
                    id,
                    compound,
                    side,
                    library: copied,
                    type_names,
                } = *new;
                assert!(
                    document.graphs.compound(id).is_none(),
                    "a new compound takes a fresh id"
                );
                // A cache of what files said, outside the undo (`TypeNames`).
                document.graphs.learn_type_names(&type_names, library);
                land(
                    UndoStep::Compound(Box::new(SetCompound::insertion(id, compound, side))),
                    document,
                    steps,
                );
                let Some(copied) = copied else {
                    return Ok(());
                };
                synced(document, id, copied)
            }
            Self::Remove { id } => {
                if document.graphs.compound(id).is_none() {
                    return Ok(());
                }
                let uses = document.graphs.uses(id).count();
                if uses > 0 {
                    return Err(EditRefusal::CompoundInUse { uses }.into());
                }
                UndoStep::Compound(Box::new(SetCompound::removal(document, id)))
            }
            Self::SetInterface { id, to } => {
                if document.graphs.compound(id).is_none() {
                    return Ok(());
                }
                let interface = SetInterface::plan(document, id, *to, library, RefusedFate::Drop);
                let unwired: Vec<(GraphId, InputPort)> = interface.refused_inputs().collect();
                land(UndoStep::Interface(Box::new(interface)), document, steps);
                // A step each and not an intent: the gate refuses an edit of a read-only holder,
                // which the interface edit has written already.
                for (graph, input) in unwired {
                    let held = document.graphs.graph(graph);
                    let scope = document.graphs.scope(library, graph);
                    if let Some(default) = unwired::binding(held, scope, input) {
                        let state = Change {
                            from: InputState::Unbound,
                            to: InputState::Live(default),
                        };
                        let ties = SetTies::default();
                        let step = GraphStep::Input(Box::new(SetInput { input, state, ties }));
                        land(UndoStep::Graph { graph, step }, document, steps);
                    }
                }
                return Ok(());
            }
            Self::Rename { id, to } => {
                let Some(compound) = document.graphs.compound(id) else {
                    return Ok(());
                };
                let wanted = to.trim();
                if wanted.is_empty() || wanted == compound.decl.name {
                    return Ok(());
                }
                UndoStep::CompoundName(SetCompoundName {
                    id,
                    name: Change {
                        from: compound.decl.name.clone(),
                        to: document.free_compound_name(wanted, Some(id)),
                    },
                })
            }
            Self::SetShared { id, shared } => {
                let Some(step) = mark(document, id, |marks| marks.shared = shared) else {
                    return Ok(());
                };
                step
            }
            Self::Synced { id, library } => {
                if document.graphs.compound(id).is_none() {
                    return Ok(());
                }
                synced(document, id, library)
            }
            Self::SetFollows { id, follows } => {
                let Some(step) = mark(document, id, |marks| marks.follows = follows) else {
                    return Ok(());
                };
                step
            }
            Self::SetLocked { id, locked } => {
                let Some(step) = mark(document, id, |marks| marks.locked = locked) else {
                    return Ok(());
                };
                step
            }
            Self::Update(update) => {
                let Update {
                    id,
                    carried,
                    manifest,
                } = *update;
                if document.graphs.compound(id).is_none() {
                    return Ok(());
                }
                // Parsed against this library with the definitions it places: a node of a func
                // this build lacks becomes a ghost node.
                let mut entered = Entered::parse(carried, library, &manifest);
                let definition = entered.take_last();
                assert_eq!(
                    definition.id, id,
                    "an update puts in the definition under its id"
                );
                let mut compound = definition.compound;
                let placed = compound.graph.iter().filter_map(|node| node.compound());
                let brought = entered.bring_into(document, placed);
                brought.repoint(&mut compound.graph);
                // Asked before any step, so a refusal leaves nothing to take back.
                let mut definitions: BTreeMap<CompoundId, &Graph> = brought
                    .compounds
                    .iter()
                    .map(|new| (new.id, &new.compound.graph))
                    .collect();
                definitions.insert(id, &compound.graph);
                document
                    .graphs
                    .admit_definitions(definitions)
                    .map_err(EditRefusal::Update)?;
                document.graphs.learn_type_names(manifest.types(), library);
                for new in brought.compounds {
                    Self::Add(Box::new(new)).commit(document, library, steps)?;
                }
                let interface = compound.decl.interface.clone();
                land(
                    UndoStep::Interface(Box::new(SetInterface::plan(
                        document,
                        id,
                        interface,
                        library,
                        RefusedFate::Ghost,
                    ))),
                    document,
                    steps,
                );
                let side = &document.sides[&id];
                // Where the person looks and what they picked is theirs, not the library's.
                let mut view = definition.view;
                view.viewport = side.view.viewport;
                view.selected = side
                    .view
                    .selected
                    .iter()
                    .copied()
                    .filter(|&item| view.holds(item))
                    .collect();
                land(
                    UndoStep::Definition(Box::new(SetDefinition {
                        id,
                        definition: Change {
                            from: document.graphs.compound(id).expect("checked above").into(),
                            to: compound,
                        },
                        view: Change {
                            from: side.view.clone(),
                            to: view,
                        },
                    })),
                    document,
                    steps,
                );
                let Some(copied) = definition.library else {
                    return Ok(());
                };
                synced(document, id, copied)
            }
        };
        land(step, document, steps);
        Ok(())
    }
}

/// Apply `step` to `document` and push it onto `steps`, unless it changes nothing.
fn land(step: UndoStep, document: &mut Document, steps: &mut Vec<UndoStep>) {
    if !step.is_noop() {
        step.apply(document);
        steps.push(step);
    }
}

/// The step that records compound `id` as it stands in `document`, which holds it, as a copy of the
/// library's definition of digest `library`. The local half is read off the document, as an instance
/// inside may place a compound the document holds in a form of its own.
fn synced(document: &Document, id: CompoundId, library: DefinitionDigest) -> UndoStep {
    let local = DefinitionDigest::of(&document.graphs, id);
    mark(document, id, |marks| {
        marks.synced = Some(Synced { library, local });
    })
    .expect("a held compound has a side")
}

/// The step that changes compound `id`'s marks as `edit` does, or `None` if the document lacks it.
fn mark(
    document: &Document,
    id: CompoundId,
    edit: impl FnOnce(&mut SideMarks),
) -> Option<UndoStep> {
    let from = document.sides.get(&id)?.marks();
    let mut to = from;
    edit(&mut to);
    Some(UndoStep::Side(SetSide {
        id,
        marks: Change { from, to },
    }))
}

#[cfg(test)]
mod tests;
