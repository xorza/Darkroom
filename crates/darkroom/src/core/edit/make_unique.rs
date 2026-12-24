//! Make Unique: the picked instances given a definition of their own.
//!
//! - **Make Unique is shallow.** The copy has a fresh id and the same nodes under the same ids,
//!   and its inner instances name the definitions they named, as Blender's single-user copy
//!   duplicates one data-block. A deep copy is Make Unique again, one level in.
//! - **It is one [`Plan`]**: the copy coming in, then each picked instance pointed at it, so a
//!   graph that takes no edit is left with no copy.
//! - **Duplicate and paste make another instance; Make Unique gives the picked ones a definition
//!   of their own.** As Blender, Grasshopper ("the two instances of the cluster will be entangled")
//!   and ComfyUI, whose subgraphs are "linked rather than duplicated" ([release
//!   notes](https://blog.comfy.org/p/subgraph-official-release)). Refused: a copy by default, as
//!   Nuke's Group, where ten copies of one pipeline are ten graphs to fix.

use scenarium::{Compound, CompoundId, GraphId, NodeId, TypeNames};

use crate::core::document::Document;
use crate::core::document::compound_side::CompoundSide;
use crate::core::edit::compound_intent::{CompoundIntent, NewCompound};
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::node_property::NodeProperty;
use crate::core::edit::plan::Plan;

/// A Make Unique, and the id its copy takes.
#[derive(Debug)]
pub(crate) struct MakeUnique {
    pub(crate) copy: CompoundId,
    pub(crate) plan: Plan,
}

impl MakeUnique {
    /// Plan giving `instances`, instances of `graph` that all place one compound, a copy of it.
    /// `None` when they place none, or more than one.
    pub(crate) fn plan(document: &Document, graph: GraphId, instances: &[NodeId]) -> Option<Self> {
        let id = Self::placed(document, graph, instances)?;
        let original = document.graphs.compound(id)?;
        let mut compound = Compound::from(original);
        compound.decl.name = document.free_compound_name(&original.decl.name, None);
        let held = &document.sides[&id];
        // Under an id the library does not list, so it shares nothing and follows nothing; a lock is
        // for every copy.
        let side = CompoundSide {
            view: held.view.clone(),
            through: None,
            shared: false,
            synced: None,
            follows: false,
            locked: held.locked,
        };
        let copy = CompoundId::unique();
        let mut plan = Plan::default();
        plan.compound(CompoundIntent::Add(Box::new(NewCompound {
            id: copy,
            compound,
            side,
            library: None,
            type_names: TypeNames::default(),
        })));
        plan.graph(
            graph,
            instances
                .iter()
                .map(|&node_id| GraphIntent::SetNodeProperty {
                    node_id,
                    to: NodeProperty::Compound(copy),
                }),
        );
        Some(Self { copy, plan })
    }

    /// The one compound `instances` of `graph` all place, or `None` when they place none or more
    /// than one. Whether a Make Unique is offered, without making the copy.
    pub(crate) fn placed(
        document: &Document,
        graph: GraphId,
        instances: &[NodeId],
    ) -> Option<CompoundId> {
        let held = document.graphs.graph(graph);
        let mut placed = instances
            .iter()
            .map(|&node_id| held.find(node_id)?.compound());
        let id = placed.next()??;
        placed.all(|other| other == Some(id)).then_some(id)
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use scenarium::{Compound, CompoundId, GraphId, Interface, NodeId};

    use crate::core::document::compound_side::{ReadOnly, SideMarks};
    use crate::core::document::internals::{DocumentFixture, insert_compound};
    use crate::core::document::sync_state::{LibraryDigest, Synced};
    use crate::core::edit::document_queue::DocumentQueue;
    use crate::core::edit::error::{EditRefusal, IntentError};
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::edit::make_unique::MakeUnique;
    use crate::core::open_document::OpenDocument;

    /// Making one of two instances unique gives it a copy under a fresh id with the same nodes,
    /// named apart, while the other keeps the original; one undo takes both back. Instances of
    /// two compounds make nothing.
    #[test]
    fn make_unique_gives_the_picked_instance_a_copy_of_its_own() {
        let mut fixture = DocumentFixture::default();
        let [id, other] = [1, 2].map(CompoundId::from_u128);
        let mut compound = Compound::new("Denoise", Interface::default());
        let inside = compound.graph.add(fixture.plain_node());
        insert_compound(&mut fixture.document, id, compound);
        insert_compound(
            &mut fixture.document,
            other,
            Compound::new("Other", Interface::default()),
        );
        let [picked, kept] = [(); 2].map(|()| fixture.add_instance(id));
        let stranger = fixture.add_instance(other);
        let DocumentFixture { document, library } = fixture;
        assert!(MakeUnique::plan(&document, GraphId::Main, &[picked, stranger]).is_none());
        let mut open = OpenDocument::over(document);
        let MakeUnique { copy, plan } =
            MakeUnique::plan(open.document(), GraphId::Main, &[picked]).unwrap();
        let mut queue = DocumentQueue::default();
        queue.push_plan(GraphId::Main, plan);
        let _ = open.drain_requests(&mut queue, &library);

        let document = open.document();
        let main = document.graphs.main();
        assert_eq!(main.find(picked).unwrap().compound(), Some(copy));
        assert_eq!(main.find(kept).unwrap().compound(), Some(id));
        let made = document.graphs.compound(copy).unwrap();
        assert_eq!(made.decl.name, "Denoise 2");
        assert!(
            made.graph.find(inside).is_some(),
            "the same nodes under the same ids"
        );
        assert_ne!(
            document.graphs.digest(copy),
            document.graphs.digest(id),
            "named apart"
        );
        let _ = open.undo();
        let document = open.document();
        assert!(document.graphs.compound(copy).is_none());
        assert_eq!(
            document.graphs.main().find(picked).unwrap().compound(),
            Some(id)
        );
    }

    /// The copy of a shared compound that follows the library is this document's own: it shares and
    /// follows nothing, and takes an edit. A lock stays on it.
    #[test]
    fn a_copy_of_a_followed_compound_can_be_edited() {
        for locked in [false, true] {
            let mut fixture = DocumentFixture::default();
            let id = CompoundId::from_u128(1);
            let compound = Compound::new("Denoise", Interface::default());
            insert_compound(&mut fixture.document, id, compound);
            let picked = fixture.add_instance(id);
            let digest = fixture.document.graphs.digest(id);
            let marks = SideMarks {
                shared: true,
                synced: Some(Synced {
                    library: LibraryDigest::of(&fixture.document.graphs, id),
                    local: digest,
                }),
                follows: true,
                locked,
            };
            let side = fixture.document.sides.get_mut(&id).unwrap();
            side.set_marks(marks);
            let node = fixture.plain_node();
            let DocumentFixture {
                mut document,
                library,
            } = fixture;
            let MakeUnique { copy, plan } =
                MakeUnique::plan(&document, GraphId::Main, &[picked]).unwrap();
            plan.commit(&mut document, &library, &mut Vec::new())
                .unwrap();
            assert_eq!(document.sides[&id].marks(), marks);
            assert_eq!(
                document.sides[&copy].marks(),
                SideMarks {
                    shared: false,
                    synced: None,
                    follows: false,
                    locked,
                }
            );
            let added = GraphIntent::add_node(Vec2::ZERO, NodeId::unique(), node).commit(
                &mut document,
                GraphId::Compound(copy),
                &library,
                &mut Vec::new(),
            );
            let why = ReadOnly::Locked;
            let expected = if locked {
                Err(IntentError::Refused(EditRefusal::ReadOnly { why }))
            } else {
                Ok(())
            };
            assert_eq!(added, expected);
        }
    }
}
