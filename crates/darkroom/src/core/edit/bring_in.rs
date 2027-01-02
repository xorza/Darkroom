//! [`Entered`]: definitions from another file entering a document, by a paste or a place from
//! the library.
//!
//! - **Nothing but an explicit Update changes a definition the document holds.** One equal by
//!   digest to the definition held under its id, as its file held it or as it enters, is that
//!   definition, and so is one the held copy last synced with and nobody edited since; a different
//!   one comes in beside it under a fresh id, and what came with it names that one. As Cargo builds
//!   two copies of a dependency two packages need at incompatible versions. Refused: one version
//!   per document, which changes a compound nobody touched.
//! - **A definition from another file is parsed against this library**, as a load parses a
//!   document ([`GraphSet::reconcile`]), with the manifest its file held, and its view is made one
//!   of what comes out: a node its graph cannot hold here stays a ghost node, so the definition
//!   travels whole. Refused: taking it in as the other file held it, which leaves the document a
//!   graph the compile refuses.
//! - **The nodes of a clip are read the same way, as the main graph that places its definitions**:
//!   a wire, a constant or a subscription their ports no longer hold stays as a ghost under the
//!   name the clip's manifest gives its port, and so does the wire that closes a loop. Refused:
//!   leaving them to the edit gate, which takes a constant on a port that is gone for a broken
//!   caller, and drops a wire without a word.
//! - **A definition from another file loses its output paths**, its interface's defaults among
//!   them, as a write inside a compound is one the receiver did not pick and cannot see; the input
//!   takes the receiver's library default, as a new node's input does. So does each ghost that
//!   holds a path, as nothing says it was no output. A node pasted onto the canvas
//!   keeps its own, which is in view.

use std::collections::{HashMap, HashSet};
use std::mem;

use scenarium::{
    Binding, CompoundDigest, CompoundId, Graph, GraphId, GraphSet, InputPort, InputState, Library,
    NodeId, Repair, Scope, TypeNames,
};

use crate::core::document::Document;
use crate::core::document::carried::{Carried, CarriedSet};
use crate::core::document::path_use::{self, PathUse};
use crate::core::document::sync_state::{DefinitionDigest, SyncState};
use crate::core::edit::compound_intent::NewCompound;

/// What a definition came from. A library's is one a copy can sync with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CarriedFrom {
    Clip,
    Library,
}

/// Definitions of another file in the form this document takes: each one this library can run,
/// with its own output paths out and this library's defaults in, and a view of it.
#[derive(Debug)]
pub(crate) struct Entered {
    /// Each after those it places.
    definitions: Vec<Carried>,
    digests: HashMap<CompoundId, CompoundDigest>,
    /// The definitions as their file held them, which a held copy and its last share are read
    /// against.
    theirs: GraphSet,
    from: CarriedFrom,
    type_names: TypeNames,
    /// How many ghosts entering made of each definition, those with none left out.
    ghosted: HashMap<CompoundId, usize>,
    /// How many it made of the graph that places them.
    placing_ghosted: usize,
}

/// What a clip holds as this library takes it: its definitions, and the graph of its nodes.
#[derive(Debug)]
pub(crate) struct EnteredClip {
    pub(crate) definitions: Entered,
    pub(crate) placing: Graph,
}

/// A definition taken out of an [`Entered`], and how many ghosts entering made of it.
#[derive(Debug)]
pub(crate) struct Taken {
    pub(crate) definition: Carried,
    pub(crate) ghosted: usize,
}

impl Entered {
    /// What a file of the library carried, its definitions in any order, read against `library`.
    pub(crate) fn from_library(carried: CarriedSet, library: &Library) -> Self {
        Self::parse(carried, Graph::default(), CarriedFrom::Library, library).definitions
    }

    /// What a clip carried, its definitions in any order, and the graph `placing` of its nodes,
    /// read against `library`.
    pub(crate) fn from_clip(carried: CarriedSet, placing: Graph, library: &Library) -> EnteredClip {
        Self::parse(carried, placing, CarriedFrom::Clip, library)
    }

    /// They reconcile together, as each resolves the instances it places against the others.
    fn parse(
        carried: CarriedSet,
        placing: Graph,
        from: CarriedFrom,
        library: &Library,
    ) -> EnteredClip {
        let CarriedSet {
            definitions: carried,
            manifest,
        } = carried;
        let mut set = GraphSet::default();
        for definition in &carried {
            set.insert_compound(definition.id, definition.compound.clone());
        }
        let theirs = set.clone();
        *set.main_mut() = placing;
        let mut ghosted = HashMap::new();
        let mut placing_ghosted = 0;
        let repairs = set.reconcile(library, &manifest).repairs;
        let dropped: HashMap<GraphId, Vec<InputPort>> = carried
            .iter()
            .map(|definition| {
                let graph = GraphId::Compound(definition.id);
                (graph, path_use::take_ghost_paths(set.graph_mut(graph)))
            })
            .collect();
        for (graph, repairs) in repairs {
            let stays = |repair: &Repair| match repair {
                Repair::GhostedBinding { port, .. } => dropped
                    .get(&graph)
                    .is_none_or(|taken| !taken.contains(port)),
                repair => repair.ghosts(),
            };
            let ghosts = repairs.iter().filter(|repair| stays(repair)).count();
            match graph {
                GraphId::Main => placing_ghosted = ghosts,
                GraphId::Compound(_) if ghosts == 0 => {}
                GraphId::Compound(id) => {
                    ghosted.insert(id, ghosts);
                }
            }
            for repair in repairs {
                tracing::warn!(target: "darkroom::edit", "bringing in {graph:?}: {repair}");
            }
        }
        set.retain_interface_defaults(|data_type, _| {
            PathUse::of_type(data_type) != Some(PathUse::Writes)
        });
        let mut definitions = placed_first(&set, carried);
        for Carried {
            id, compound, view, ..
        } in &mut definitions
        {
            let graph_id = GraphId::Compound(*id);
            let entering = entering_paths(set.scope(library, graph_id), set.graph(graph_id));
            let graph = set.graph_mut(graph_id);
            for (port, binding) in entering {
                graph.set_input_binding(port, binding);
            }
            view.repair(graph, &mut |repair| {
                tracing::info!(target: "darkroom::edit", "bringing in the view of {id:?}: {repair}");
            });
            *compound = set
                .compound(*id)
                .expect("each carried definition is in the set")
                .into();
        }
        let entered = Self {
            digests: definitions
                .iter()
                .map(|definition| (definition.id, set.digest(definition.id)))
                .collect(),
            definitions,
            theirs,
            from,
            type_names: manifest.types().clone(),
            ghosted,
            placing_ghosted,
        };
        EnteredClip {
            definitions: entered,
            placing: mem::take(set.main_mut()),
        }
    }

    /// The digest the definition carried under `id` had in the library file it came from; `None` for
    /// one from a clip.
    pub(crate) fn library_digest(&self, id: CompoundId) -> Option<DefinitionDigest> {
        match self.from {
            CarriedFrom::Clip => None,
            CarriedFrom::Library => Some(DefinitionDigest::of(&self.theirs, id)),
        }
    }

    /// Take out the definition carried under `id`, an update's own.
    ///
    /// # Panics
    /// If none was.
    pub(crate) fn take(&mut self, id: CompoundId) -> Taken {
        let idx = self
            .definitions
            .iter()
            .position(|definition| definition.id == id)
            .expect("an update carries its own definition");
        Taken {
            definition: self.definitions.remove(idx),
            ghosted: self.ghosted(id),
        }
    }

    fn ghosted(&self, id: CompoundId) -> usize {
        self.ghosted.get(&id).copied().unwrap_or(0)
    }

    /// What `document` takes in of these for a node that places `roots`: each definition they reach
    /// that it does not hold already, by the rules in the module doc.
    pub(crate) fn bring_into(
        mut self,
        document: &Document,
        roots: impl IntoIterator<Item = CompoundId>,
    ) -> BroughtIn {
        let mut placed: HashSet<CompoundId> = roots.into_iter().collect();
        let mut ids = HashMap::new();
        let mut incoming = Vec::new();
        // Each before those it places, so what a held definition places comes in for no one.
        for definition in mem::take(&mut self.definitions).into_iter().rev() {
            let id = definition.id;
            if !placed.contains(&id) {
                continue;
            }
            if document.graphs.compound(id).is_none() {
                ids.insert(id, id);
            } else if self.is_held(document, id) {
                continue;
            } else {
                ids.insert(id, CompoundId::unique());
            }
            placed.extend(
                definition
                    .compound
                    .graph
                    .iter()
                    .filter_map(|node| node.compound()),
            );
            incoming.push(definition);
        }
        let mut brought = BroughtIn {
            compounds: Vec::with_capacity(incoming.len()),
            type_names: mem::take(&mut self.type_names),
            ghosted: self.placing_ghosted,
            ids,
        };
        for definition in incoming.into_iter().rev() {
            let id = definition.id;
            let (mut compound, side) = definition.into_parts();
            brought.repoint(&mut compound.graph);
            brought.compounds.push(NewCompound {
                id: brought.id(id),
                compound,
                side,
                library: self.library_digest(id),
                ghosted: self.ghosted(id),
            });
        }
        brought
    }

    /// Whether the compound `document` holds under `id` is the definition carried under it: equal to
    /// it as its file held it or as it enters, or a copy in sync with the library definition it is.
    fn is_held(&self, document: &Document, id: CompoundId) -> bool {
        let held = document.graphs.digest(id);
        held == self.digests[&id]
            || held == self.theirs.digest(id)
            || (self.from == CarriedFrom::Library
                && SyncState::of(document, id, &self.theirs) == SyncState::InSync)
    }
}

/// `carried`, whose definitions `set` holds, each after those it places. The set is reconciled, so
/// no definition of it places itself.
fn placed_first(set: &GraphSet, carried: Vec<Carried>) -> Vec<Carried> {
    let ids: Vec<CompoundId> = carried.iter().map(|definition| definition.id).collect();
    let mut left: HashMap<CompoundId, Carried> = carried
        .into_iter()
        .map(|definition| (definition.id, definition))
        .collect();
    assert_eq!(left.len(), ids.len(), "each definition is carried once");
    set.placed_first(ids)
        .into_iter()
        .filter_map(|id| left.remove(&id))
        .collect()
}

/// What an [`Entered::bring_into`] adds, in an order whose insertions each hold, the names their
/// file gave its types, and the id each goes by in the document.
#[derive(Debug, Default)]
pub(crate) struct BroughtIn {
    pub(crate) compounds: Vec<NewCompound>,
    pub(crate) type_names: TypeNames,
    /// How many ghosts entering made of the nodes that place them, a clip's.
    pub(crate) ghosted: usize,
    ids: HashMap<CompoundId, CompoundId>,
}

impl BroughtIn {
    /// The id the definition carried under `id` goes by in the document; `id` for one not brought
    /// in.
    pub(crate) fn id(&self, id: CompoundId) -> CompoundId {
        self.ids.get(&id).copied().unwrap_or(id)
    }

    /// Point each instance of `graph` at the id the compound it places goes by in the document.
    pub(crate) fn repoint(&self, graph: &mut Graph) {
        let nodes: Vec<NodeId> = graph.iter().map(|node| node.node_id).collect();
        for node_id in nodes {
            let node = graph.find_mut(node_id).expect("listed above");
            if let Some(placed) = node.compound() {
                node.set_compound(self.id(placed));
            }
        }
    }
}

/// The path inputs of `graph`, whose nodes `scope` declares, that enter with another binding than
/// the one they hold, and that binding: one that names a file to write takes the default its node
/// declares, and so does an empty one of a func's, as a new node's input takes it, so an input an
/// export stripped follows the receiver's preferences.
fn entering_paths(scope: Scope<'_>, graph: &Graph) -> Vec<(InputPort, Option<Binding>)> {
    let mut entering = Vec::new();
    for node in graph.iter() {
        for input in &scope.decl(&node).ports().inputs {
            let Some(path_use) = PathUse::of_type(input.data_type) else {
                continue;
            };
            let port = InputPort::new(node.node_id, input.id);
            let default = || input.default_value.clone().map(Binding::Const);
            match graph.input_state(port) {
                InputState::Live(Binding::Const(_)) if path_use == PathUse::Writes => {
                    entering.push((port, default()));
                }
                InputState::Unbound
                    if node.func_id().is_some() && input.default_value.is_some() =>
                {
                    entering.push((port, default()));
                }
                InputState::Live(_) | InputState::Unbound | InputState::Ghost(_) => {}
            }
        }
    }
    entering
}

#[cfg(test)]
mod tests {
    use scenarium::{
        Binding, Compound, CompoundId, ConstValue, DataType, FileKindId, FileMode, FuncId,
        GhostBinding, Graph, InputDecl, InputPort, InputState, Interface, Library, Manifest, Node,
        Numbered, OutputPort, PortId, Ports, internals,
    };

    use glam::Vec2;

    use crate::core::document::Document;
    use crate::core::document::carried::{Carried, CarriedSet};
    use crate::core::document::graph_view::GraphView;
    use crate::core::document::internals::{DocumentFixture, insert_compound};
    use crate::core::document::route::Route;
    use crate::core::document::tie::{Tie, TieAngle, TieId};
    use crate::core::document::wire_key::{DataWire, WireKey};
    use crate::core::edit::bring_in::Entered;
    use crate::core::edit::compound_intent::CompoundIntent;
    use crate::core::edit::landing::Landing;

    /// An entering definition loses the constant on a file-to-write input, an instance's too, and
    /// its interface's default for one, and each ghost that holds a path; it keeps those of a file
    /// to read, and an empty path input of a func takes the library's default.
    #[test]
    fn a_definition_that_enters_loses_its_output_paths() {
        let file = |mode| DataType::File {
            kind: FileKindId::from_u128(1),
            mode,
        };
        let writer = internals::stub_func(FuncId::unique(), "writer")
            .input(1, InputDecl::optional("read", file(FileMode::Open)))
            .input(2, InputDecl::optional("write", file(FileMode::Save)))
            .input(
                3,
                InputDecl::optional("model", file(FileMode::Open))
                    .default(ConstValue::FsPath("/models/here.onnx".to_string())),
            )
            .build();
        let mut library = Library::default();
        library.add(writer.clone());
        let to = |mode, path: &str| {
            let value = ConstValue::FsPath(path.to_string());
            InputDecl::optional("file", file(mode)).default(value)
        };
        let interface = Interface::new(Ports {
            inputs: vec![
                Numbered::new(PortId::new(1), to(FileMode::Open, "/data/dark.tif")),
                Numbered::new(PortId::new(2), to(FileMode::Save, "/data/out.tif")),
            ],
            outputs: Vec::new(),
        });
        let inner = CompoundId::from_u128(2);
        let mut compound = Compound::new("export", Interface::default());
        let instance = compound.graph.add(Node::instance(inner));
        let node = compound.graph.add(Node::from(&writer));
        let path = |name: &str| Binding::Const(ConstValue::FsPath(format!("/data/{name}")));
        let (read, write) = (
            InputPort::new(node, PortId::new(1)),
            InputPort::new(node, PortId::new(2)),
        );
        compound.graph.set_input_binding(read, path("in.tif"));
        compound.graph.set_input_binding(write, path("out.tif"));
        let [instance_read, instance_write] =
            [1, 2].map(|port| InputPort::new(instance, PortId::new(port)));
        compound
            .graph
            .set_input_binding(instance_write, path("out.tif"));
        // Each on a port the node lacks: a path and a number, kept as ghosts where they come from,
        // then the same two live.
        let gone = [7, 8, 9, 10].map(|port| InputPort::new(node, PortId::new(port)));
        let number = Binding::Const(ConstValue::Int(7));
        for (port, binding, live) in [
            (gone[0], path("old.tif"), false),
            (gone[1], number.clone(), false),
            (gone[2], path("old.tif"), true),
            (gone[3], number.clone(), true),
        ] {
            let state = if live {
                InputState::Live(binding)
            } else {
                InputState::Ghost(GhostBinding::from(binding))
            };
            compound.graph.set_input_state(port, state);
        }
        let id = CompoundId::from_u128(1);
        let carried = |id, compound: Compound| Carried {
            id,
            view: GraphView::new(&compound.graph),
            compound,
            locked: false,
        };
        let both = vec![
            carried(id, compound),
            carried(inner, Compound::new("inner", interface)),
        ];
        let entered = || {
            Entered::from_clip(
                CarriedSet {
                    definitions: both.clone(),
                    manifest: Manifest::default(),
                },
                Graph::default(),
                &library,
            )
            .definitions
        };
        let brought = entered().bring_into(&Document::default(), [id]);
        let [placed, entering_outer] = brought.compounds.as_slice() else {
            panic!("both definitions come in");
        };
        let defaults: Vec<_> = placed
            .compound
            .decl
            .interface
            .inputs()
            .iter()
            .map(|input| input.default_value.clone())
            .collect();
        let dark = ConstValue::FsPath("/data/dark.tif".to_string());
        assert_eq!(defaults, [Some(dark), None]);
        assert_eq!(entering_outer.id, id, "an id the document lacks is kept");
        let bindings = entering_outer.compound.graph.wiring();
        assert_eq!(bindings.binding(read), Some(&path("in.tif")));
        assert_eq!(bindings.binding(write), None);
        assert_eq!(bindings.binding(instance_write), None);
        assert_eq!(
            bindings.binding(instance_read),
            None,
            "an instance's empty input is the author's to leave"
        );
        assert_eq!(
            bindings.binding(InputPort::new(node, PortId::new(3))),
            Some(&Binding::Const(ConstValue::FsPath(
                "/models/here.onnx".to_string()
            ))),
            "a path input left empty takes the receiver's default"
        );
        let entered_graph = &entering_outer.compound.graph;
        let kept = InputState::Ghost(GhostBinding::from(number));
        assert_eq!(
            gone.map(|port| entered_graph.input_state(port)),
            [InputState::Unbound, kept.clone(), InputState::Unbound, kept],
            "a ghost that holds a path may hold an output"
        );
        assert_eq!(entering_outer.ghosted, 1, "the number that came in live");

        let mut document = Document::default();
        for new in brought.compounds {
            CompoundIntent::Add(Box::new(new))
                .commit(&mut document, &library, &mut Landing::default())
                .unwrap();
        }
        let again = entered().bring_into(&document, [id]);
        assert!(
            again.compounds.is_empty(),
            "the document holds what entered"
        );
    }

    /// A carried view is made one of its graph: the node it does not place lands at the origin, and
    /// its route to a wire the graph lacks goes with the tie only it held.
    #[test]
    fn a_definition_enters_with_a_view_of_its_graph() {
        let mut fixture = DocumentFixture::default();
        let mut compound = Compound::new("odd", Interface::default());
        let inside = compound.graph.add(fixture.plain_node());
        let mut view = GraphView::new(&compound.graph);
        view.node_placements.remove(&inside);
        let first = PortId::new(1);
        let tie = TieId::from_u128(5);
        let absent = WireKey::Data(DataWire {
            output: OutputPort::new(inside, first),
            input: InputPort::new(compound.graph.outputs_node(), first),
        });
        view.ties.insert(
            tie,
            Tie {
                pos: Vec2::ZERO,
                angle: TieAngle::Auto,
            },
        );
        view.routes.insert(absent, Route::new([tie]));
        let whole = GraphView::new(&compound.graph);
        let id = CompoundId::from_u128(1);
        let carried = Carried {
            id,
            compound,
            view,
            locked: false,
        };
        let mut brought = Entered::from_clip(
            CarriedSet {
                definitions: vec![carried],
                manifest: Manifest::default(),
            },
            Graph::default(),
            &fixture.library,
        )
        .definitions
        .bring_into(&fixture.document, [id]);
        let new = brought.compounds.pop().unwrap();
        assert_eq!(new.side.view, whole);
        CompoundIntent::Add(Box::new(new))
            .commit(
                &mut fixture.document,
                &fixture.library,
                &mut Landing::default(),
            )
            .unwrap();
        fixture.document.validate().unwrap();
    }

    /// A definition comes in for the nodes that will place it: one that only a held definition
    /// places stays out, though the document's own under its id is another.
    #[test]
    fn what_only_a_held_definition_places_stays_out() {
        let [outer, inner, fresh] = [1, 2, 3].map(CompoundId::from_u128);
        let mut enclosing = Compound::new("outer", Interface::default());
        let instance = enclosing.graph.add(Node::instance(inner));
        let theirs = Compound::new("inner, theirs", Interface::default());
        let carried = |id, compound: &Compound| Carried {
            id,
            compound: compound.clone(),
            view: GraphView::new(&compound.graph),
            locked: false,
        };
        let entered = || {
            let both = vec![carried(outer, &enclosing), carried(inner, &theirs)];
            Entered::from_clip(
                CarriedSet {
                    definitions: both,
                    manifest: Manifest::default(),
                },
                Graph::default(),
                &Library::default(),
            )
            .definitions
        };
        let mut document = Document::default();
        let own = Compound::new("inner, ours", Interface::default());
        insert_compound(&mut document, inner, own);
        insert_compound(&mut document, fresh, theirs.clone());
        let mut held = enclosing.clone();
        held.graph.find_mut(instance).unwrap().set_compound(fresh);
        insert_compound(&mut document, outer, held);

        let brought = entered().bring_into(&document, [outer]);
        assert!(brought.compounds.is_empty(), "{:?}", brought.compounds);
        assert_eq!(brought.id(outer), outer);

        let brought = entered().bring_into(&document, [outer, inner]);
        let [new] = brought.compounds.as_slice() else {
            panic!("the inner one, placed on its own, comes in: {brought:?}");
        };
        assert_eq!(new.compound, theirs);
        assert_eq!(brought.id(inner), new.id);
        assert_ne!(new.id, inner);
    }
}
