//! [`GraphSet`]: every graph of a document, and the rules that lie across them.
//!
//! # Decisions
//!
//! - **One type owns every graph of a document.** Each rule that lies across graphs is a method
//!   here: the scope of a graph, the recursion and the bounds, an interface edit, the load's
//!   repair. Refused: the main graph and the compounds as two parameters, which no call can pass
//!   apart.
//! - **The hierarchy lives here, not in a host.** The compounds sit beside the main graph and the
//!   compile flattens them, as MaterialX keeps node graphs in its core and flattens there
//!   ([`NodeGraph::flattenSubgraphs`](https://www.sidefx.com/docs/hdk/class_node_graph.html)).
//! - **Compounds do not recurse.** No compound places itself, directly or through others, as
//!   Blender ("Recursive node groups are prohibited") and Substance Designer forbid
//!   ([graph instances](https://helpx.adobe.com/substance-3d-designer/substance-model-graphs/graph-instances-in-substance-model-graphs.html)).
//!   A load breaks a loop at the instance that closes it in a walk in id order, so every load
//!   makes the same choice; [`GraphSet::admit_nodes`] is the edit gate's question.
//! - **Every graph's expansion has a bound: [`ProgramShape::MAX_LEVELS`] levels and
//!   [`ProgramShape::MAX_NODES`] program nodes and instances, as a compile visits both.** Two
//!   instances a level over thirty levels are 2³⁰ of them, and a compile has no expected failure, so the edit that would pass a
//!   bound is refused and a load detaches the instance that passes it. Held for every graph, so a
//!   compound within its bounds fits where it is placed at the top; an add inside a compound
//!   grows each graph that places it, so the gate asks them all. Cost: a ninth level is refused.

pub(crate) mod digest;
pub(crate) mod program_shape;
mod set_edit;
pub(crate) mod unknown_type;

use std::collections::BTreeMap;
use std::mem;

use hashbrown::HashMap;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};

use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::data::data_type::type_ref::TypeRef;
use crate::decl::func::Func;
use crate::decl::ports::error::PortList;
use crate::decl::saved_decl::SavedDecl;
use crate::graph::Graph;
use crate::graph::binding::Binding;
use crate::graph::compound::{Compound, CompoundDecl, CompoundRef};
use crate::graph::dfs;
use crate::graph::dfs::BackEdges;
use crate::graph::error::{
    DetachReason, GraphSetValidationError, GraphValidationError, PlacementRejection,
};
use crate::graph::ghost_node::GhostNode;
use crate::graph::ghost_wiring::GhostSource;
use crate::graph::graph_set::program_shape::ProgramShape;
use crate::graph::graph_set::set_edit::{NodeEdit, SetEdit};
use crate::graph::graph_set::unknown_type::{InterfacePort, UnknownType};
use crate::graph::interface::Interface;
use crate::graph::load::{Before, GraphLoad, Refusal, Restore};
use crate::graph::manifest::Manifest;
use crate::graph::node::{Boundary, Node, NodeKind};
use crate::graph::node_decl::NodeDecl;
use crate::graph::reconciled::{GraphSetReconciled, Repair};
use crate::graph::scope::Scope;
use crate::graph::type_names::TypeNames;
use crate::identity::instance_path::InstancePath;
use crate::identity::program_id::ProgramId;
use crate::identity::{CompoundId, FuncId, GraphId, InputPort, NodeAddr, NodeId};
use crate::library::{Library, UNKNOWN_TYPE};

/// Every graph of a document: its main graph, and the compounds it holds by id.
///
/// A compound's declaration and graph sit in two maps of one key set, so a scope borrows the
/// declarations while a graph changes: [`Self::insert_compound`] and [`Self::remove_compound`]
/// write both, each a whole [`Compound`]. A file writes one map of whole compounds.
#[derive(Clone, Default, Debug, Deserialize, PartialEq, Eq)]
#[serde(from = "GraphSetRepr")]
pub struct GraphSet {
    main: Graph,
    /// A `BTreeMap`, so a walk in id order is the map's own.
    decls: BTreeMap<CompoundId, CompoundDecl>,
    /// Under the ids of `decls`.
    bodies: BTreeMap<CompoundId, Graph>,
    /// The names files gave the types the library lacks: learned at a load and as a definition
    /// enters, written by the next save's manifest.
    type_names: TypeNames,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GraphSetRepr {
    main: Graph,
    /// Decoded entry by entry, so a document repeating an id is refused.
    #[serde(deserialize_with = "crate::graph::serde::deserialize_compounds")]
    compounds: BTreeMap<CompoundId, Compound>,
}

impl From<GraphSetRepr> for GraphSet {
    fn from(repr: GraphSetRepr) -> Self {
        let mut set = Self::from(repr.main);
        for (id, Compound { decl, graph }) in repr.compounds {
            set.decls.insert(id, decl);
            set.bodies.insert(id, graph);
        }
        set
    }
}

impl Serialize for GraphSet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Compounds<'a>(&'a GraphSet);
        impl Serialize for Compounds<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_map(self.0.compounds())
            }
        }
        let mut set = serializer.serialize_struct("GraphSet", 2)?;
        set.serialize_field("main", &self.main)?;
        set.serialize_field("compounds", &Compounds(self))?;
        set.end()
    }
}

impl From<Graph> for GraphSet {
    fn from(main: Graph) -> Self {
        Self {
            main,
            decls: BTreeMap::new(),
            bodies: BTreeMap::new(),
            type_names: TypeNames::default(),
        }
    }
}

/// An input that holds a constant, or may: one of the graph `path` ends in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConstHome {
    pub path: InstancePath,
    pub input: InputPort,
}

impl GraphSet {
    /// # Panics
    /// If `graph` names a compound this set does not hold.
    pub fn graph(&self, graph: GraphId) -> &Graph {
        match graph {
            GraphId::Main => &self.main,
            GraphId::Compound(id) => self
                .bodies
                .get(&id)
                .expect("a named compound is in the set"),
        }
    }

    /// # Panics
    /// If `graph` names a compound this set does not hold.
    pub fn graph_mut(&mut self, graph: GraphId) -> &mut Graph {
        match graph {
            GraphId::Main => &mut self.main,
            GraphId::Compound(id) => self
                .bodies
                .get_mut(&id)
                .expect("a named compound is in the set"),
        }
    }

    pub const fn main(&self) -> &Graph {
        &self.main
    }

    pub const fn main_mut(&mut self) -> &mut Graph {
        &mut self.main
    }

    pub fn compound(&self, id: CompoundId) -> Option<CompoundRef<'_>> {
        Some(CompoundRef {
            decl: self.decls.get(&id)?,
            graph: &self.bodies[&id],
        })
    }

    pub(super) const fn decls(&self) -> &BTreeMap<CompoundId, CompoundDecl> {
        &self.decls
    }

    /// Iterates in id order.
    pub fn compounds(&self) -> impl ExactSizeIterator<Item = (CompoundId, CompoundRef<'_>)> {
        self.decls
            .iter()
            .zip(&self.bodies)
            .map(|((id, decl), (body_id, graph))| {
                debug_assert_eq!(id, body_id, "a compound's two halves share its id");
                (*id, CompoundRef { decl, graph })
            })
    }

    /// The main graph first, then the compounds' in id order.
    pub fn graphs(&self) -> impl Iterator<Item = (GraphId, &Graph)> {
        [(GraphId::Main, &self.main)].into_iter().chain(
            self.bodies
                .iter()
                .map(|(id, graph)| (GraphId::Compound(*id), graph)),
        )
    }

    /// # Panics
    /// If `id` is nil or already held: an add takes a fresh id.
    pub fn insert_compound(&mut self, id: CompoundId, compound: Compound) {
        assert!(!id.is_nil(), "cannot add a compound with a nil id");
        assert!(
            !self.decls.contains_key(&id),
            "compound {id:?} already exists; adds must use a fresh id"
        );
        self.put_compound(id, compound);
    }

    /// Takes out the compound under `id`, or `None` if this set holds none.
    ///
    /// # Panics
    /// If a node or a ghost node in any graph places it: a host removes a compound no one uses.
    pub fn remove_compound(&mut self, id: CompoundId) -> Option<Compound> {
        assert!(
            self.uses(id).next().is_none(),
            "compound {id:?} is removed while placed"
        );
        let decl = self.decls.remove(&id)?;
        let graph = self
            .bodies
            .remove(&id)
            .expect("a declared compound has a graph");
        Some(Compound { decl, graph })
    }

    /// Puts `interface` on compound `id` and changes no binding, which an interface write does
    /// once it has taken out what the new interface does not hold.
    pub(super) fn set_interface(&mut self, id: CompoundId, interface: Interface) {
        self.decls
            .get_mut(&id)
            .expect("an interface edit's compound is in the set")
            .interface = interface;
    }

    /// [`Interface::retain_defaults`] over each compound's interface.
    pub fn retain_interface_defaults(
        &mut self,
        mut keep: impl FnMut(DataType, &mut ConstValue) -> bool,
    ) {
        for decl in self.decls.values_mut() {
            decl.interface.retain_defaults(&mut keep);
        }
    }

    /// Names compound `id` `name` and hands back the old name. Nothing else changes, as a name
    /// holds no rule across graphs.
    ///
    /// # Panics
    /// If the set holds no compound `id`.
    pub fn rename_compound(&mut self, id: CompoundId, name: String) -> String {
        let held = self
            .decls
            .get_mut(&id)
            .expect("a renamed compound is in the set");
        mem::replace(&mut held.name, name)
    }

    /// Holds `compound` under `id` and hands back the definition it replaces. No check runs: what
    /// places it may no longer fit its ports, so the caller reconciles the set after.
    pub fn put_compound(&mut self, id: CompoundId, compound: Compound) -> Option<Compound> {
        let Compound { decl, graph } = compound;
        let decl = self.decls.insert(id, decl);
        let graph = self.bodies.insert(id, graph);
        assert_eq!(
            decl.is_some(),
            graph.is_some(),
            "a compound's two halves are held together"
        );
        Some(Compound {
            decl: decl?,
            graph: graph?,
        })
    }

    /// Puts `compound` in place of the definition under `id`, its interface the same, and hands
    /// back the old one. An update from the library writes it once the interface edit made the two
    /// interfaces one; each instance keeps its ports and bindings.
    ///
    /// # Panics
    /// If the set holds no compound `id`, or `compound`'s interface is not the held one's.
    pub fn replace_compound(&mut self, id: CompoundId, compound: Compound) -> Compound {
        let held = self
            .decls
            .get(&id)
            .expect("a replaced compound is in the set");
        assert!(
            held.interface == compound.decl.interface,
            "a replacement keeps the interface an interface edit set"
        );
        self.put_compound(id, compound)
            .expect("a replaced compound is in the set")
    }

    /// # Panics
    /// If `graph` names a compound this set does not hold.
    pub fn scope<'a>(&'a self, library: &'a Library, graph: GraphId) -> Scope<'a> {
        Scope::of_graph(library, &self.decls, graph)
    }

    /// The graph `path` ends in, each id an instance in the graph the path before it ends in.
    /// `None` for a path an edit has since broken.
    pub fn graph_at(&self, path: InstancePath) -> Option<GraphId> {
        let mut graph = GraphId::Main;
        for &instance in path.ids() {
            let placed = self.graph(graph).find(instance)?.compound()?;
            self.compound(placed)?;
            graph = GraphId::Compound(placed);
        }
        Some(graph)
    }

    /// Whether the set holds `graph`; the main graph always.
    pub fn holds(&self, graph: GraphId) -> bool {
        match graph {
            GraphId::Main => true,
            GraphId::Compound(id) => self.compound(id).is_some(),
        }
    }

    /// Whether `path` is the main graph's own path or ends in an instance whose expansion is
    /// `graph`.
    pub fn expands_to(&self, path: InstancePath, graph: GraphId) -> bool {
        self.graph_at(path) == Some(graph)
    }

    /// The node `id` names, in the graph its path ends in. `None` for a path an edit has since
    /// broken, and for a ghost node, which no program holds.
    pub fn node_at(&self, id: ProgramId) -> Option<&Node> {
        self.graph(self.graph_at(id.path())?).find(id.node_id())
    }

    /// The constant `input` reads in the graph `path` ends in: the one [`Self::constant_home`]
    /// holds. `None` too where that holds none.
    pub fn constant_at(&self, path: InstancePath, input: InputPort) -> Option<&ConstValue> {
        let home = self.constant_home(path, input)?;
        let graph = self.graph(self.graph_at(home.path)?);
        match graph.wiring().binding(home.input)? {
            Binding::Const(value) => Some(value),
            Binding::Wire(_) => unreachable!("a constant's home is not wired"),
        }
    }

    /// Where the constant `input` reads in the graph `path` ends in is held, or would be where none
    /// is: itself, or through `Inputs` nodes its instance's input. `None` where a node computes the
    /// value, or an edit has since broken `path`.
    pub fn constant_home(&self, path: InstancePath, input: InputPort) -> Option<ConstHome> {
        let (mut path, mut input) = (path, input);
        // Each turn goes one instance out, so at most `InstancePath::MAX_LEN` of them.
        loop {
            let graph = self.graph(self.graph_at(path)?);
            graph.find(input.node_id)?;
            let Some(Binding::Wire(output)) = graph.wiring().binding(input) else {
                return Some(ConstHome { path, input });
            };
            if graph.find(output.node_id)?.kind != NodeKind::Boundary(Boundary::Inputs) {
                return None;
            }
            input = InputPort::new(path.instance()?, output.port);
            path = path.parent()?;
        }
    }

    /// Every instance whose expansion is `graph`, as the compile expands them, in path order: the
    /// main graph's own path for the main graph, none for a compound no node places. A ghost node
    /// expands nothing, so no path runs through one.
    ///
    /// Walks the expansion from the main graph down, at most [`ProgramShape::MAX_LEVELS`] deep.
    /// For a user's action, not a frame: a fan-out of instances grows the walk with the product of
    /// their counts.
    pub fn instances(&self, graph: GraphId) -> Vec<InstancePath> {
        let mut found = Vec::new();
        let mut open = vec![(InstancePath::MAIN, GraphId::Main)];
        while let Some((path, at)) = open.pop() {
            if at == graph {
                found.push(path);
            }
            for (node_id, placed) in self.graph(at).placed() {
                if self.compound(placed).is_some() {
                    open.push((path.child(node_id), GraphId::Compound(placed)));
                }
            }
        }
        found.sort_unstable();
        found
    }

    /// Each compound of `roots` and each one it places, however deep, each once and after those it
    /// places, so a copy into another set holds each instance's compound before it. A compound the
    /// set lacks is left out.
    pub fn placed_first(&self, roots: impl IntoIterator<Item = CompoundId>) -> Vec<CompoundId> {
        let held = roots
            .into_iter()
            .filter(|&root| self.compound(root).is_some());
        dfs::back_edges(held, |owner, next| {
            next.extend(self.placed_compounds(owner).map(|placed| ((), placed)));
        })
        .post_order
    }

    /// Every node that places compound `id`, ghost nodes included: the main graph's first, then
    /// the compounds' in id order.
    pub fn uses(&self, id: CompoundId) -> impl Iterator<Item = NodeAddr> {
        self.graphs().flat_map(move |(graph, held)| {
            let nodes = held
                .iter()
                .filter(move |node| node.compound() == Some(id))
                .map(|node| node.node_id);
            let ghosts = held
                .ghost_nodes()
                .filter(move |(_, ghost)| ghost.node.compound() == Some(id))
                .map(|(node_id, _)| node_id);
            nodes
                .chain(ghosts)
                .map(move |node_id| NodeAddr::new(graph, node_id))
        })
    }

    /// Whether `nodes` may be added to `graph`: no instance among them places a compound inside
    /// itself, and with them in place `graph` and each graph that places it, however deep, stay
    /// within both bounds. The edit gate's question for an add and a paste.
    ///
    /// # Panics
    /// If an instance among `nodes` places a compound this set does not hold, which the gate
    /// refuses before as a node that does not resolve.
    pub fn admit_nodes<'a>(
        &self,
        graph: GraphId,
        nodes: impl IntoIterator<Item = &'a Node>,
    ) -> Result<(), PlacementRejection> {
        let edit = SetEdit {
            nodes: Some(NodeEdit {
                graph,
                removed: None,
                added: nodes.into_iter().collect(),
            }),
            ..SetEdit::default()
        };
        self.admit(&edit, graph)
    }

    /// Whether `with` may take the place of node `node_id` of `graph`: [`Self::admit_nodes`] with
    /// that node gone.
    ///
    /// # Panics
    /// As [`Self::admit_nodes`].
    pub fn admit_replacement(
        &self,
        graph: GraphId,
        node_id: NodeId,
        with: &Node,
    ) -> Result<(), PlacementRejection> {
        let edit = SetEdit {
            nodes: Some(NodeEdit {
                graph,
                removed: Some(node_id),
                added: vec![with],
            }),
            ..SetEdit::default()
        };
        self.admit(&edit, graph)
    }

    /// Whether each of `definitions` may be put in as the graph of the compound under its id, held
    /// or not: with all of them in place no compound places itself, and every graph of the set
    /// stays within both bounds. The edit gate's question for an update.
    ///
    /// # Panics
    /// If an instance among them places a compound neither this set nor `definitions` holds.
    pub fn admit_definitions(
        &self,
        definitions: BTreeMap<CompoundId, &Graph>,
    ) -> Result<(), PlacementRejection> {
        let edit = SetEdit {
            definitions,
            nodes: None,
        };
        self.admit(&edit, GraphId::Main)
    }

    /// Whether `edit` leaves a set within its rules, asked before it runs: a refusal names `first`
    /// if that graph is past a bound, else the first such in graph order.
    fn admit(&self, edit: &SetEdit<'_>, first: GraphId) -> Result<(), PlacementRejection> {
        let walk = dfs::back_edges(edit.compounds(self), |owner, next| {
            next.extend(
                edit.nodes(self, GraphId::Compound(owner))
                    .filter_map(Node::compound)
                    .filter(|&placed| edit.holds(self, placed))
                    .map(|placed| ((), placed)),
            );
        });
        if !walk.closing.is_empty() {
            return Err(PlacementRejection::Recursive);
        }
        let mut shapes = HashMap::with_capacity(walk.post_order.len());
        for &id in &walk.post_order {
            let shape = ProgramShape::of_nodes(edit.nodes(self, GraphId::Compound(id)), &shapes);
            shapes.insert(id, shape);
        }
        let main = ProgramShape::of_nodes(edit.nodes(self, GraphId::Main), &shapes);
        let mut rejections: Vec<(GraphId, PlacementRejection)> = shapes
            .into_iter()
            .map(|(id, shape)| (GraphId::Compound(id), shape))
            .chain([(GraphId::Main, main)])
            .filter_map(|(graph, shape)| Some((graph, rejection(shape, graph)?)))
            .collect();
        rejections.sort_unstable_by_key(|&(graph, _)| (graph != first, graph));
        match rejections.first() {
            Some(&(_, rejection)) => Err(rejection),
            None => Ok(()),
        }
    }

    /// Validates this set as one a host may compile against `library`: each graph holds the load
    /// contract in its own [`Scope`] ([`Graph::validate_with`]), no compound places itself, and
    /// every expansion fits its bounds.
    ///
    /// [`Self::reconcile`] establishes this at load and the edit gate keeps it, so a failure is
    /// the host's bug: a compile asserts it.
    pub fn validate_with(&self, library: &Library) -> Result<(), GraphSetValidationError> {
        for (graph, held) in self.graphs() {
            held.validate_with(self.scope(library, graph))
                .map_err(|error| GraphSetValidationError { graph, error })?;
        }
        let walk = self.walk();
        if let Some(closing) = walk.closing.first() {
            return Err(GraphSetValidationError {
                graph: closing.graph,
                error: GraphValidationError::Recursive {
                    node_id: closing.node_id,
                },
            });
        }
        let shapes = self.shapes(&walk.post_order);
        for (graph, held) in self.graphs() {
            if let Some(rejection) = rejection(ProgramShape::of_graph(held, &shapes), graph) {
                return Err(GraphSetValidationError {
                    graph,
                    error: GraphValidationError::Placement(rejection),
                });
            }
        }
        Ok(())
    }

    /// The saved declaration of each func a node of this set names, a built-in's included, as
    /// `library` gives it. A save writes it beside the set and the next load reads it to tell what
    /// changed. A ghost node holds its own.
    ///
    /// # Panics
    ///
    /// If `library` does not resolve a node of the set, as [`Scope::decl`].
    pub fn manifest(&self, library: &Library) -> Manifest {
        // Each func once, however many nodes run it.
        let named: BTreeMap<FuncId, &Func> = self
            .graphs()
            .flat_map(|(graph, held)| {
                let scope = self.scope(library, graph);
                held.iter().filter_map(move |node| {
                    let func = scope.decl(&node).func()?;
                    Some((func.id(), func))
                })
            })
            .collect();
        let funcs: Manifest = named
            .into_values()
            .map(|func| (func.id(), NodeDecl::Func(func).saved()))
            .collect();
        let saved = funcs.iter().flat_map(|(_, decl)| decl_types(decl));
        let types = saved
            .chain(self.named_types())
            .filter_map(TypeRef::of)
            .filter_map(|type_ref| {
                let name = library
                    .registered_name(type_ref)
                    .or_else(|| self.type_names.get(type_ref))?;
                Some((type_ref, name))
            })
            .collect();
        funcs.with_types(types)
    }

    /// Every type the set itself names apart from its funcs' declarations: interface ports and
    /// ghosts' saved declarations and ports.
    fn named_types(&self) -> impl Iterator<Item = DataType> {
        let interfaces = self.decls.values().flat_map(|compound| {
            let interface = &compound.interface;
            let inputs = interface.inputs().iter().map(|input| input.data_type);
            inputs.chain(interface.outputs().iter().map(|output| output.data_type))
        });
        let ghosts = self.graphs().flat_map(|(_, graph)| {
            let nodes = graph
                .ghost_nodes()
                .filter_map(|(_, ghost)| ghost.saved.as_ref())
                .flat_map(decl_types);
            let ports = graph.ghost_wiring().bindings().flat_map(|(_, ghost)| {
                let source = match &ghost.source {
                    GhostSource::Wire { saved, .. } => saved.as_ref(),
                    GhostSource::Const(_) => None,
                };
                ghost
                    .input
                    .iter()
                    .chain(source)
                    .map(|saved| saved.data_type)
            });
            nodes.chain(ports)
        });
        interfaces.chain(ghosts)
    }

    /// The library's name for `data_type`, else the one a file gave it ([`TypeNames`]), else
    /// "Unknown Type".
    pub fn type_name<'a>(&'a self, library: &'a Library, data_type: DataType) -> &'a str {
        match TypeRef::of(data_type) {
            None => library.type_name(data_type),
            Some(type_ref) => library
                .registered_name(type_ref)
                .or_else(|| self.type_names.get(type_ref))
                .unwrap_or(UNKNOWN_TYPE),
        }
    }

    /// Learns each name `names` gives a type `library` lacks, as a definition from a file enters.
    pub fn learn_type_names(&mut self, names: &TypeNames, library: &Library) {
        self.type_names.learn(names, library);
    }

    /// Makes a decoded set one `library` can run, reporting each change graph by graph. Clears each
    /// interface default the library refuses, which a new instance would hold as a constant. In
    /// each graph: removes a node under the nil id, a ghost node under a node's id and wiring that
    /// names a missing node; moves nodes of redirected funcs to where the redirects end; attaches
    /// each ghost node that resolves again; keeps one `Outputs` node and at least one `Inputs` node
    /// in a compound's; makes a ghost node of each node its scope does not resolve. Across graphs,
    /// makes a ghost node of each instance, in id order, that closes a loop, nests past
    /// [`ProgramShape::MAX_LEVELS`] or expands past [`ProgramShape::MAX_NODES`]. Then in each graph
    /// makes a ghost of each refused binding and subscription and each wire that closes a data
    /// cycle, and makes live each ghost it can hold again. Afterwards [`Self::validate_with`]
    /// holds.
    ///
    /// `manifest` is what the file says each func declared at the save: a ghost node takes its
    /// saved declaration from it and a ghost the saved port its node lost; a ghost constant that
    /// was its port's default goes; and an input a func gained since takes its default. With an
    /// empty one none of that is done.
    ///
    /// A ghost node attached and detached again as it was is no change and its repairs are left
    /// out, so a set the load leaves as it found reports nothing.
    pub fn reconcile(&mut self, library: &Library, manifest: &Manifest) -> GraphSetReconciled {
        self.learn_type_names(manifest.types(), library);
        let ids: Vec<GraphId> = self.graphs().map(|(graph, _)| graph).collect();
        let mut reports: BTreeMap<GraphId, Vec<Repair>> = BTreeMap::new();
        let mut reattached: BTreeMap<GraphId, BTreeMap<NodeId, GhostNode>> = BTreeMap::new();
        let mut redirected: BTreeMap<GraphId, HashMap<NodeId, SavedDecl>> = BTreeMap::new();

        for (id, decl) in &mut self.decls {
            let cleared = decl.interface.clear_refused_defaults(library);
            reports.entry(GraphId::Compound(*id)).or_default().extend(
                cleared
                    .into_iter()
                    .map(|(port, value)| Repair::InterfaceDefaultDropped { port, value }),
            );
        }

        for &graph in &ids {
            let mut load = self.load(library, graph, reports.entry(graph).or_default());
            load.repair_structure();
            redirected.insert(graph, load.redirect(manifest));
            reattached.insert(graph, load.reattach());
            load.add_missing_boundaries();
            load.detach_unresolved(manifest);
        }

        let walk = self.walk();
        let mut recursive: BTreeMap<GraphId, Vec<NodeId>> = BTreeMap::new();
        for closing in walk.closing {
            recursive
                .entry(closing.graph)
                .or_default()
                .push(closing.node_id);
        }
        for (graph, mut closing) in recursive {
            closing.sort_unstable();
            let refused = closing
                .into_iter()
                .map(|node_id| Refusal {
                    node_id,
                    reason: DetachReason::Recursive,
                })
                .collect();
            self.load(library, graph, reports.entry(graph).or_default())
                .detach(manifest, refused);
        }

        let mut shapes = HashMap::with_capacity(walk.post_order.len());
        for &id in &walk.post_order {
            let graph = GraphId::Compound(id);
            let refused = over_bounds(self.graph(graph), &shapes);
            self.load(library, graph, reports.entry(graph).or_default())
                .detach(manifest, refused);
            shapes.insert(id, ProgramShape::of_graph(self.graph(graph), &shapes));
        }
        let refused = over_bounds(&self.main, &shapes);
        self.load(
            library,
            GraphId::Main,
            reports.entry(GraphId::Main).or_default(),
        )
        .detach(manifest, refused);

        for &graph in &ids {
            let mut returned = redirected
                .remove(&graph)
                .expect("each graph's nodes were redirected above");
            returned.extend(
                reattached[&graph]
                    .iter()
                    .filter_map(|(node_id, ghost)| Some((*node_id, ghost.saved.clone()?))),
            );
            let mut load = self.load(library, graph, reports.entry(graph).or_default());
            load.ghost_refused();
            load.drop_impossible_ghosts();
            load.restore(Restore::All);
            let before = Before {
                manifest,
                returned: &returned,
            };
            let dropped = load.note_ghosts(before);
            load.seed_defaults(before, &dropped);
        }

        for (graph, ghosts) in reattached {
            for (node_id, before) in ghosts {
                if self.graph(graph).ghost_node(node_id) == Some(&before) {
                    reports
                        .get_mut(&graph)
                        .expect("a graph with a reattached ghost node has a report")
                        .retain(|repair| !reattaches(repair, node_id));
                }
            }
        }

        reports.retain(|_, repairs| !repairs.is_empty());
        let report = GraphSetReconciled { repairs: reports };
        debug_assert!(
            self.validate_with(library).is_ok(),
            "a reconciled set holds the load contract: {:?}",
            self.validate_with(library)
        );
        report
    }

    /// `graph` under repair beside its scope: the one graph the load changes and the
    /// declarations it reads, borrowed apart.
    ///
    /// # Panics
    /// If `graph` names a compound this set does not hold.
    fn load<'a>(
        &'a mut self,
        library: &'a Library,
        graph: GraphId,
        repairs: &'a mut Vec<Repair>,
    ) -> GraphLoad<'a> {
        let scope = Scope::of_graph(library, &self.decls, graph);
        let graph = match graph {
            GraphId::Main => &mut self.main,
            GraphId::Compound(id) => self
                .bodies
                .get_mut(&id)
                .expect("a named compound is in the set"),
        };
        GraphLoad {
            graph,
            scope,
            repairs,
        }
    }

    /// Each type an interface names that `library` does not register, in the order first named,
    /// with its ports: compounds in id order, inputs before outputs.
    pub fn unknown_types(&self, library: &Library) -> Vec<UnknownType> {
        let mut unknown: Vec<UnknownType> = Vec::new();
        for (compound, held) in &self.decls {
            let compound = *compound;
            let ports = held
                .interface
                .inputs()
                .iter()
                .map(|input| (PortList::Inputs, input.id, input.data_type));
            let ports = ports.chain(
                held.interface
                    .outputs()
                    .iter()
                    .map(|output| (PortList::Outputs, output.id, output.data_type)),
            );
            for (list, port, data_type) in ports {
                if library.knows(data_type) {
                    continue;
                }
                let port = InterfacePort {
                    compound,
                    list,
                    port,
                };
                match unknown
                    .iter_mut()
                    .find(|entry| entry.data_type == data_type)
                {
                    Some(entry) => entry.ports.push(port),
                    None => unknown.push(UnknownType {
                        data_type,
                        ports: vec![port],
                    }),
                }
            }
        }
        unknown
    }

    /// The compounds `id`'s instances place that this set holds, in node-id order.
    fn placed_compounds(&self, id: CompoundId) -> impl Iterator<Item = CompoundId> + '_ {
        self.compound(id)
            .into_iter()
            .flat_map(|compound| compound.graph.placed())
            .map(|(_, placed)| placed)
            .filter(|placed| self.decls.contains_key(placed))
    }

    /// A depth-first walk of what each compound places, from every compound in id order through
    /// its instances in node-id order. An instance returning to a compound on the current path
    /// closes a loop; removing those leaves none, and the id order makes the choice the same on
    /// every load.
    fn walk(&self) -> BackEdges<CompoundId, NodeAddr> {
        dfs::back_edges(self.decls.keys().copied(), |owner, next| {
            next.extend(
                self.bodies[&owner]
                    .placed()
                    .filter(|(_, placed)| self.decls.contains_key(placed))
                    .map(|(node_id, placed)| {
                        (NodeAddr::new(GraphId::Compound(owner), node_id), placed)
                    }),
            );
        })
    }

    /// The shape of each compound, taken in `post_order` so each is known before an instance of it
    /// is counted.
    fn shapes(&self, post_order: &[CompoundId]) -> HashMap<CompoundId, ProgramShape> {
        let mut shapes = HashMap::with_capacity(post_order.len());
        for id in post_order {
            shapes.insert(*id, ProgramShape::of_graph(&self.bodies[id], &shapes));
        }
        shapes
    }
}

/// Whether `repair` is one of the two an attach and detach of ghost node `node_id` report.
fn reattaches(repair: &Repair, node_id: NodeId) -> bool {
    match repair {
        Repair::Reattached { node_id: ghost } | Repair::GhostedNode { node_id: ghost, .. } => {
            *ghost == node_id
        }
        _ => false,
    }
}

/// Why a graph of `shape` is one a set may not hold, `None` if it fits.
const fn rejection(shape: ProgramShape, graph: GraphId) -> Option<PlacementRejection> {
    if shape.levels > ProgramShape::MAX_LEVELS {
        Some(PlacementRejection::TooDeep {
            graph,
            levels: shape.levels,
        })
    } else if shape.node_count > ProgramShape::MAX_NODES {
        Some(PlacementRejection::TooLarge {
            graph,
            node_count: shape.node_count,
        })
    } else {
        None
    }
}

/// The nodes of `graph` that pass its bounds, in node-id order: each whose own levels pass
/// [`ProgramShape::MAX_LEVELS`], and each that would carry the count of those before it past
/// [`ProgramShape::MAX_NODES`].
fn over_bounds(graph: &Graph, shapes: &HashMap<CompoundId, ProgramShape>) -> Vec<Refusal> {
    let nodes = graph
        .iter()
        .map(|node| (node.node_id, ProgramShape::of_node(&node.kind, shapes)));
    let mut kept = ProgramShape::default();
    let mut refused = Vec::new();
    for (node_id, shape) in nodes {
        if shape.levels > ProgramShape::MAX_LEVELS {
            refused.push(Refusal {
                node_id,
                reason: DetachReason::TooDeep,
            });
        } else if kept.beside(shape).node_count > ProgramShape::MAX_NODES {
            refused.push(Refusal {
                node_id,
                reason: DetachReason::TooLarge,
            });
        } else {
            kept = kept.beside(shape);
        }
    }
    refused
}

fn decl_types(decl: &SavedDecl) -> impl Iterator<Item = DataType> {
    let inputs = decl.inputs.iter().map(|input| input.data_type);
    inputs.chain(decl.outputs.iter().map(|output| output.data_type))
}

#[cfg(test)]
mod tests;
