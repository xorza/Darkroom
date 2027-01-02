//! [`CompoundIntent`]: an edit of the document's set of graphs, rather than of one graph.
//!
//! # Decisions
//!
//! - **A compound edit is a document edit**: one undo history, and the change is in every
//!   instance at once, with no publish step inside a document. As Houdini, where "other instances
//!   of the same asset will get the same changes" ([editing
//!   assets](https://www.sidefx.com/docs/houdini/assets/edit.html)). Refused: a draft with Apply, a
//!   mode to enter and leave.
//! - **An update takes out the inner copies it leaves unused**, in its own undo entry, where nobody
//!   edited, marked or opened them: an update brought them, and one undo brings them back. As Blender
//!   leaves data with no user out of a save
//!   ([#61209](https://projects.blender.org/blender/blender/issues/61209)). Refused: keeping them,
//!   one more for each change of the library; taking out each unused compound, as a person deletes
//!   an instance and means to place it again.
//! - **An edit of the set of graphs is a request of its own**, committed into the same history
//!   entry as the graph edits of its batch, so a collapse is one undo. Refused: a graph intent on
//!   the main graph that writes other graphs, which hides what it touches.

use std::collections::BTreeMap;

use scenarium::{Compound, CompoundId, Graph, GraphId, InputPort, Interface, Library, RefusedFate};

use crate::core::document::Document;
use crate::core::document::carried::CarriedSet;
use crate::core::document::compound_side::CompoundSide;
use crate::core::document::sync_state::{DefinitionDigest, Synced};
use crate::core::document::tab_ref::TabRef;
use crate::core::edit::bring_in::{Entered, Taken};
use crate::core::edit::error::{EditRefusal, IntentError};
use crate::core::edit::landing::Landing;
use crate::core::edit::step::change::Change;
use crate::core::edit::step::set_compound::SetCompound;
use crate::core::edit::step::set_compound_name::SetCompoundName;
use crate::core::edit::step::set_definition::SetDefinition;
use crate::core::edit::step::set_interface::SetInterface;
use crate::core::edit::step::set_side::SetSide;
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
    /// Put the library's definition in place of the copy under its id, keeping each instance's
    /// bindings that the library's interface holds, and take out the untouched copies of what the
    /// last one placed that nothing uses now. Boxed: whole definitions.
    Update(Box<Update>),
    /// Change one mark of compound `id`'s place in the library.
    SetMark {
        id: CompoundId,
        to: Mark,
    },
}

/// One of a compound's [`SideMarks`](crate::core::document::compound_side::SideMarks), as a
/// [`CompoundIntent::SetMark`] sets it.
#[derive(Clone, Debug)]
pub(crate) enum Mark {
    /// Whether the library lists it while the document is a library file.
    Shared(bool),
    Follows(bool),
    Locked(bool),
    /// As it stands it is a copy of the library's definition of this digest, as a publish and a
    /// follow make it.
    Synced(DefinitionDigest),
}

/// What [`CompoundIntent::Update`] puts in: the library's definition under the copy's id with each
/// definition it places, in any order.
#[derive(Clone, Debug)]
pub(crate) struct Update {
    pub(crate) id: CompoundId,
    pub(crate) carried: CarriedSet,
}

#[derive(Clone, Debug)]
pub(crate) struct NewCompound {
    pub(crate) id: CompoundId,
    pub(crate) compound: Compound,
    pub(crate) side: CompoundSide,
    /// The digest of the library definition it is a copy of, which its side records as synced once
    /// the document holds it.
    pub(crate) library: Option<DefinitionDigest>,
    /// How many nodes, bindings and subscriptions of it entering made ghosts; 0 for one made here.
    pub(crate) ghosted: usize,
}

impl CompoundIntent {
    /// Build and apply this edit against `document`, into `landing`: no step for a stale one or a
    /// no-op. A removal of a compound nodes still place is refused.
    ///
    /// # Panics
    /// On an `Add` under an id the document holds: ids are minted fresh.
    pub(crate) fn commit(
        self,
        document: &mut Document,
        library: &Library,
        landing: &mut Landing,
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
                    ghosted,
                } = *new;
                assert!(
                    document.graphs.compound(id).is_none(),
                    "a new compound takes a fresh id"
                );
                let insertion = SetCompound::insertion(id, compound, side);
                landing.land(document, UndoStep::Compound(Box::new(insertion)));
                landing.losses.entered_ghosts += ghosted;
                let Some(copied) = copied else {
                    return Ok(());
                };
                mark(document, id, Mark::Synced(copied))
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
                land_interface(document, interface, landing);
                unwired::take_defaults(document, library, &unwired, landing);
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
            Self::SetMark { id, to } => {
                if document.graphs.compound(id).is_none() {
                    return Ok(());
                }
                mark(document, id, to)
            }
            Self::Update(update) => {
                let Update { id, carried } = *update;
                if document.graphs.compound(id).is_none() {
                    return Ok(());
                }
                // Parsed against this library with the definitions it places: a node of a func
                // this build lacks becomes a ghost node.
                let mut entered = Entered::from_library(carried, library);
                let copied = entered.library_digest(id);
                let Taken {
                    definition,
                    ghosted,
                } = entered.take(id);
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
                let last = document.sides[&id].marks.synced.clone();
                let mut last_placed = document.graphs.placed_first([id]);
                last_placed.pop();
                document
                    .graphs
                    .admit_definitions(definitions)
                    .map_err(EditRefusal::Update)?;
                // A cache of what files said, outside the undo (`TypeNames`).
                document
                    .graphs
                    .learn_type_names(&brought.type_names, library);
                for new in brought.compounds {
                    Self::Add(Box::new(new)).commit(document, library, landing)?;
                }
                let interface = compound.decl.interface.clone();
                let interface =
                    SetInterface::plan(document, id, interface, library, RefusedFate::Ghost);
                land_interface(document, interface, landing);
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
                let definition_step = SetDefinition {
                    id,
                    definition: Change {
                        from: document.graphs.compound(id).expect("checked above").into(),
                        to: compound,
                    },
                    view: Change {
                        from: side.view.clone(),
                        to: view,
                    },
                };
                if landing.land(document, UndoStep::Definition(Box::new(definition_step))) {
                    landing.losses.entered_ghosts += ghosted;
                }
                if let Some(copied) = copied {
                    let synced = mark(document, id, Mark::Synced(copied));
                    landing.land(document, synced);
                }
                if let Some(last) = last {
                    remove_left(document, &last_placed, &last.local, landing);
                }
                return Ok(());
            }
        };
        landing.land(document, step);
        Ok(())
    }
}

/// Land an interface edit with the bindings it refuses.
fn land_interface(document: &mut Document, interface: SetInterface, landing: &mut Landing) {
    let losses = interface.losses();
    if landing.land(document, UndoStep::Interface(Box::new(interface))) {
        landing.losses += losses;
    }
}

/// Take out what an update left behind: each of `placed`, the compounds the definition before it
/// placed, those they place before them, that nothing uses and nobody touched. One edited since the
/// `last` share, shared, following, locked or shown in a tab stays, as does one a node places.
fn remove_left(
    document: &mut Document,
    placed: &[CompoundId],
    last: &DefinitionDigest,
    landing: &mut Landing,
) {
    for &id in placed.iter().rev() {
        let side = &document.sides[&id];
        let left = !side.marks.shared
            && side.read_only().is_none()
            && document.graphs.uses(id).next().is_none()
            && last.own.get(&id) == Some(&document.graphs.own_digest(id))
            && document
                .workspace()
                .layout()
                .find_tab(TabRef::Graph(GraphId::Compound(id)))
                .is_none();
        if left {
            let removal = SetCompound::removal(document, id);
            landing.land(document, UndoStep::Compound(Box::new(removal)));
        }
    }
}

/// The step that sets one mark of compound `id`, which `document` holds.
fn mark(document: &Document, id: CompoundId, to: Mark) -> UndoStep {
    let from = document.sides[&id].marks.clone();
    let mut marks = from.clone();
    match to {
        Mark::Shared(shared) => marks.shared = shared,
        Mark::Follows(follows) => marks.follows = follows,
        Mark::Locked(locked) => marks.locked = locked,
        // The local half is read off the document, as an instance inside may place a compound the
        // document holds in a form of its own.
        Mark::Synced(library) => {
            let local = DefinitionDigest::of(&document.graphs, id);
            marks.synced = Some(Synced { library, local });
        }
    }
    UndoStep::Side(SetSide {
        id,
        marks: Change { from, to: marks },
    })
}

#[cfg(test)]
mod tests;
