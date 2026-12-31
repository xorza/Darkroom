//! Phase 1 of the pipeline: walks the authoring document, its [`GraphSet`], into a
//! self-contained [`CompiledGraph`] the worker installs as-is.
//!
//! A compile has no expected failure. The host reconciles a document against the library at load
//! and admits each edit after, so the set holds only nodes that resolve and wiring
//! [`GraphSet::validate_with`] accepts, which the compile asserts up front.
//!
//! The walk expands each instance into its compound's nodes, resolves each binding to the
//! producer it names across every boundary, and interns every id-named reference into the dense
//! index space.
//!
//! # Decisions
//!
//! - **One release assert checks the contract.** [`Compiler::compile`] is public API off the hot
//!   path, so it asserts [`GraphSet::validate_with`] in every build: a host's bug stops on the
//!   host's thread naming the bad node or binding, not in a lambda on the worker. Checks inside
//!   the walk and the planner's cycle check stay `debug_assert!`. Refused: a `CompileError`, as a
//!   graph the host keeps has no expected way to fail.
//!
//! - **The compile flattens; plan and execute see no hierarchy.** An instance and a boundary
//!   node emit nothing, and each node inside an instance is a program node of its own, named by
//!   its [`ProgramId`], so each caches, reports and is seeded as any node is. A binding that
//!   reaches an instance or a boundary node is replaced by what the other side holds until it
//!   names a func's output, a constant or nothing, so a passthrough costs nothing and output
//!   demand prunes across the boundary. As Unreal expands each macro instance "into a unique set
//!   of nodes during compilation".
//!
//! - **A disabled instance disables every node inside it.**
//!
//! - **An instance's cache mode caches the values that leave it.** Its bits join the cache mode
//!   of each program node inside it that its compound's `Outputs` node reads, at that instance's
//!   path, so two instances of one compound cache apart and the nodes inside keep their own. A
//!   value that only passes through from outside is cached where it is made. As a Houdini asset
//!   caches its output with a File Cache node at its end, not each node inside. Refused: an
//!   override of every node inside, which caches intermediates nothing outside reads; a mode on
//!   the compound, which every instance would share.
//!
//! **The sort comes first.** The placement gathers the nodes of many graphs, a frame at a time, so
//! its order is not one an artifact may depend on. Sorting the program ids before emitting
//! anything settles the dense index space up front: a node's `NodeIdx` is its position in that
//! sort, so a binding can name its producer's index the moment the walk resolves it. Stable
//! identity crosses into the dense index space in one direction only:
//! [`NodeId`]/[`OutputPort`](crate::identity::OutputPort) in, `NodeIdx`/`OutputAddr` out.
//!
//! The program is immutable for the life of the install, so each step produces its part complete.

pub(crate) mod compiled_graph;
pub(crate) mod consumer_cone;
pub(crate) mod error;
pub(crate) mod output_tap;
mod validate;

use std::mem;
use std::sync::Arc;

use common::ErrorChain;
use hashbrown::{HashMap, HashSet};

use crate::containers::col::{Col, Idx};
use crate::data::const_value::ConstValue;
use crate::decl::cache_mode::CacheMode;
use crate::decl::func::{Func, FuncBehavior};
use crate::exec::compile::compiled_graph::{
    CompiledGraph, ExecBinding, ExecEvent, ExecInput, ExecNode, InputNames,
};
use crate::exec::compile::output_tap::OutputTap;
use crate::exec::idx::{NodeIdx, OutputAddr};
use crate::graph::binding::Binding;
use crate::graph::graph_set::GraphSet;
use crate::graph::interface::Interface;
use crate::graph::node::special::SpecialNode;
use crate::graph::node::{Boundary, NodeKind};
use crate::graph::node_decl::NodeDecl;
use crate::identity::instance_path::InstancePath;
use crate::identity::program_id::ProgramId;
use crate::identity::{CompoundId, EventPort, GraphId, InputPort, NodeId, PortId};
use crate::library::Library;

/// One program node awaiting placement: its id, which the sort keys on, and what it is emitted from.
#[derive(Debug, Clone, Copy)]
struct PendingNode {
    program_id: ProgramId,
    origin: Origin,
    /// The node is disabled, or lies inside a disabled instance: it fires and receives no events,
    /// which a subscription is checked against before its subscriber is emitted.
    disabled: bool,
}

/// What a program node is emitted from.
#[derive(Debug, Clone, Copy)]
enum Origin {
    /// The node of its id in this graph.
    Graph(GraphId),
    /// The tap at this index of [`Source::taps`].
    Tap(usize),
}

/// One graph the placement has yet to expand: the main graph, or a compound's under the instance
/// that places it.
#[derive(Debug, Clone, Copy)]
struct Frame {
    level: Level,
    /// The instance is disabled, or lies inside a disabled one.
    disabled: bool,
}

/// Where in the hierarchy a walk stands: the graph, and the instances down to it.
#[derive(Debug, Clone, Copy)]
struct Level {
    graph: GraphId,
    path: InstancePath,
}

impl Level {
    const MAIN: Self = Self {
        graph: GraphId::Main,
        path: InstancePath::MAIN,
    };

    fn program_id(self, node_id: NodeId) -> ProgramId {
        ProgramId::of(self.path, node_id)
    }

    /// The level inside instance `node_id`, which places compound `graph`.
    fn enter(self, node_id: NodeId, graph: GraphId) -> Self {
        Self {
            graph,
            path: self.path.child(node_id),
        }
    }
}

/// An instance with a cache mode: the level inside it, and the compound whose `Outputs` node names
/// the values that leave it.
#[derive(Debug, Clone, Copy)]
struct CachedInstance {
    inside: Level,
    compound: CompoundId,
    cache: CacheMode,
}

/// How many ports the program will hold, totalled by the placement so each variable-length pool is
/// allocated once.
#[derive(Debug, Default, Clone, Copy)]
struct PortTotals {
    inputs: usize,
    outputs: usize,
    events: usize,
    /// The authored subscriptions: a capacity hint only, as a trigger that crosses a boundary fans
    /// out and a disabled subscriber drops.
    subscribers: usize,
}

/// The compile entry point, owning the placement buffers the walk would otherwise allocate per
/// compile.
///
/// The buffers are kept between compiles for their capacity alone; each is refilled before it is
/// read. Hosts keep one per compile site. The [`CompiledGraph`] is always fresh, since the engine,
/// its runtime cache and the GUI hold handles to the previous one while the next compile runs, so
/// it can be shared with the worker in an [`Arc`].
#[derive(Debug, Default)]
pub struct Compiler {
    /// Every program node, sorted into the dense index space: *the* placement, read by the walk in
    /// both directions. A node's `NodeIdx` is its position here, and being sorted by id it answers
    /// the reverse too ([`idx`](Self::idx)).
    placed: Vec<PendingNode>,
    /// The graphs the placement has yet to expand.
    frames: Vec<Frame>,
    /// The `Outputs` node of each compound the placement expanded, which a wire from an instance
    /// crosses into.
    outputs_nodes: HashMap<CompoundId, NodeId>,
    /// Each instance with a cache mode the placement expanded.
    cached_instances: Vec<CachedInstance>,
    /// What each placed node's cache mode gains from the instances whose values it produces, by
    /// position in [`Self::placed`].
    joined_cache: Vec<CacheMode>,
    /// The program nodes one event triggers, as [`Self::collect_triggered`] last found them.
    triggered: Vec<NodeIdx>,
    /// The same nodes by program id, as the walk meets them.
    triggered_ids: Vec<ProgramId>,
    /// The events [`Self::collect_triggered`] has yet to follow, each at its level.
    event_stack: Vec<(Level, EventPort)>,
    /// The events it followed, by node program id, so a loop through boundaries ends.
    event_seen: HashSet<(ProgramId, PortId)>,
}

/// What a binding lowers to, its constant borrowed from the document until the program takes it.
#[derive(Debug, Clone, Copy)]
enum Lowered<'a> {
    None,
    Const(&'a ConstValue),
    Wire(OutputAddr),
}

impl Lowered<'_> {
    /// The program's binding, its constant copied in.
    fn into_binding(self) -> ExecBinding {
        match self {
            Self::None => ExecBinding::None,
            Self::Const(value) => ExecBinding::Const(value.clone()),
            Self::Wire(address) => ExecBinding::Wire(address),
        }
    }
}

/// What a compile reads: the set, the library its nodes resolve against, and the taps on it.
#[derive(Debug, Clone, Copy)]
struct Source<'a> {
    graphs: &'a GraphSet,
    library: &'a Library,
    taps: &'a [OutputTap<'a>],
}

/// What one program node is emitted from: its func, and where its bindings are read.
#[derive(Debug)]
struct Emitted<'a> {
    func: &'a Func,
    level: Level,
    cache: CacheMode,
    special: Option<SpecialNode>,
    /// What a tap's one input reads, which no graph holds; `None` for a node of a graph.
    wire: Option<Binding>,
}

impl<'a> Emitted<'a> {
    fn of(source: Source<'a>, pending: PendingNode) -> Self {
        match pending.origin {
            Origin::Graph(graph) => {
                let node = source
                    .graphs
                    .graph(graph)
                    .find(pending.program_id.node_id())
                    .expect("the placement names this graph's nodes");
                // The placement keeps nodes with a body alone, a func and a special node, which both
                // resolve to a `&Func` spec.
                let (NodeKind::Body { cache, .. }, NodeDecl::Func(func)) = (
                    node.kind,
                    source.graphs.scope(source.library, graph).decl(node),
                ) else {
                    unreachable!("the placement keeps only the nodes with a body");
                };
                Self {
                    func,
                    level: Level {
                        graph,
                        path: pending.program_id.path(),
                    },
                    cache,
                    special: node.special(),
                    wire: None,
                }
            }
            Origin::Tap(idx) => {
                let tap = &source.taps[idx];
                let path = tap.on.path();
                let level = Level {
                    graph: source
                        .graphs
                        .graph_at(path)
                        .expect("a tap is on a node of the graphs"),
                    path,
                };
                let scope = source.graphs.scope(source.library, level.graph);
                let on = source
                    .graphs
                    .graph(level.graph)
                    .find(tap.on.node_id())
                    .expect("a tap is on a node of the graphs");
                assert!(
                    scope.decl(on).ports().output_idx(tap.output).is_some(),
                    "a tap reads an output its node declares"
                );
                Self {
                    func: tap.func,
                    level,
                    cache: tap.func.default_cache_mode(),
                    special: None,
                    wire: Some(Binding::wire(tap.on.node_id(), tap.output)),
                }
            }
        }
    }
}

impl Compiler {
    /// Compile `graphs` against `library` into a func-only program, with a sink for each of `taps`.
    /// Pure CPU on the caller's thread.
    ///
    /// # Panics
    ///
    /// If the set breaks the load contract against `library` ([`GraphSet::validate_with`]), or a tap
    /// its own ([`OutputTap`]). Checked in every build, so a host's bug stops here naming the bad node
    /// or binding.
    pub fn compile(
        &mut self,
        graphs: &GraphSet,
        library: &Library,
        taps: &[OutputTap<'_>],
    ) -> CompiledGraph {
        if let Err(breach) = graphs.validate_with(library) {
            panic!(
                "a host compiled a document that breaks the load contract: {}",
                ErrorChain::new(&breach)
            );
        }
        let compiled = self.walk(Source {
            graphs,
            library,
            taps,
        });
        validate::validate_debug(&compiled, library, taps);
        compiled
    }

    /// The walk itself, over a document [`Self::compile`] has already validated.
    ///
    /// The artifact is stood up empty at its final size and written in place, so nothing outside
    /// this call can observe it part-built. Everything a node needs from `library` is copied out
    /// (the lambdas are `Arc`s), which makes the artifact self-contained.
    fn walk(&mut self, source: Source<'_>) -> CompiledGraph {
        let totals = self.place_nodes(source);
        self.join_instance_caches(source);

        // Sized from the placement, so each `append` below copies into space already owned.
        let mut compiled = CompiledGraph {
            program_ids: Col::with_capacity(self.placed.len()),
            e_nodes: Col::with_capacity(self.placed.len()),
            inputs: Col::with_capacity(totals.inputs),
            input_names: InputNames::default(),
            output_types: Col::with_capacity(totals.outputs),
            events: Col::with_capacity(totals.events),
            subscribers: Col::with_capacity(totals.subscribers),
            codecs: Arc::clone(source.library.codecs()),
        };
        // The id column is a projection of the placement; the walk resolves ids against `placed`.
        compiled
            .program_ids
            .append(self.placed.iter().map(|placed| placed.program_id));

        for pos in 0..self.placed.len() {
            let pending = self.placed[pos];
            let node_id = pending.program_id.node_id();
            let Emitted {
                func,
                level,
                cache,
                special,
                wire,
            } = Emitted::of(source, pending);
            let wiring = source.graphs.graph(level.graph).wiring();

            // Every port is read fresh from the func each build, in its order: the program
            // addresses a port by position, and each binding is found by the id the declaration
            // gives the port. Each input is resolved as it is appended.
            let node_inputs = compiled
                .inputs
                .append(func.inputs().iter().map(|func_input| {
                    ExecInput {
                        port: func_input.id,
                        required: func_input.required,
                        data_type: func_input.data_type,
                        binding: self
                            .lower(
                                source,
                                level,
                                wire.as_ref().or_else(|| {
                                    wiring.binding(InputPort::new(node_id, func_input.id))
                                }),
                            )
                            .into_binding(),
                    }
                }));

            for func_input in func.inputs() {
                compiled.input_names.push(&func_input.name);
            }

            let node_outputs = compiled
                .output_types
                .append(func.outputs().iter().map(|output| output.data_type));

            // Each event lands with the nodes it triggers, across any boundary between, resolved
            // through the placement.
            let mut node_events = Vec::with_capacity(func.events().len());
            for (event, lambda) in func.events().iter().zip(func.event_lambdas()) {
                self.collect_triggered(source, level, EventPort::new(node_id, event.id));
                let subscribers =
                    compiled
                        .subscribers
                        .append(self.triggered.iter().copied().filter(|triggered| {
                            !pending.disabled && !self.placed[triggered.idx()].disabled
                        }));
                node_events.push(ExecEvent {
                    subscribers,
                    lambda: lambda.clone(),
                });
            }
            let node_events = compiled.events.append(node_events);
            debug_assert!(
                wiring
                    .subscriptions_from(node_id)
                    .all(|sub| func.event(sub.event.event).is_some()),
                "every subscription names an event its emitter declares"
            );

            compiled.e_nodes.push(ExecNode {
                sink: func.sink(),
                disabled: pending.disabled,
                behavior: func.behavior(),
                cache: if func.behavior() == FuncBehavior::Pure && func.outputs().is_empty() {
                    // A pure sink holds no values, only the digest it last ran under, so keeping
                    // it costs nothing, and a run with the same digest reuses it rather than
                    // repeating its effect.
                    CacheMode::ALWAYS
                } else {
                    cache.join(self.joined_cache[pos])
                },
                special,
                inputs: node_inputs,
                outputs: node_outputs,
                events: node_events,
                func_ref: func.func_ref(),
                lambda: func.lambda().clone(),
            });
        }

        // The placement counted these from the same declarations, so a mismatch is the two
        // disagreeing about the library.
        debug_assert_eq!(compiled.inputs.len(), totals.inputs);
        debug_assert_eq!(compiled.output_types.len(), totals.outputs);
        debug_assert_eq!(compiled.events.len(), totals.events);

        compiled
    }

    /// Settle the dense index space: expand every instance into the nodes of its compound, keep
    /// each node with a body, and lay them out by program id: sorted, as the walk leaves a graph
    /// before it enters its instances. The returned pool totals ride along because this pass
    /// already holds every declaration the walk will read.
    fn place_nodes(&mut self, source: Source<'_>) -> PortTotals {
        let Self {
            placed,
            frames,
            outputs_nodes,
            cached_instances,
            joined_cache: _,
            triggered: _,
            triggered_ids: _,
            event_stack: _,
            event_seen: _,
        } = self;
        placed.clear();
        frames.clear();
        outputs_nodes.clear();
        cached_instances.clear();
        frames.push(Frame {
            level: Level::MAIN,
            disabled: false,
        });
        let mut totals = PortTotals::default();
        while let Some(frame) = frames.pop() {
            let graph = source.graphs.graph(frame.level.graph);
            let scope = source.graphs.scope(source.library, frame.level.graph);
            for node in graph.iter() {
                let disabled = frame.disabled || node.disabled;
                match node.kind {
                    NodeKind::Body { .. } => {
                        let decl = scope.decl(&node);
                        totals.inputs += decl.inputs().len();
                        totals.outputs += decl.outputs().len();
                        totals.events += decl.events().len();
                        totals.subscribers +=
                            graph.wiring().subscriptions_from(node.node_id).count();
                        placed.push(PendingNode {
                            program_id: frame.level.program_id(node.node_id),
                            origin: Origin::Graph(frame.level.graph),
                            disabled,
                        });
                    }
                    NodeKind::Instance { compound, cache } => {
                        let inside = frame.level.enter(node.node_id, GraphId::Compound(compound));
                        // Joined only where it keeps more than the default the nodes inside keep.
                        if cache != CacheMode::default() {
                            cached_instances.push(CachedInstance {
                                inside,
                                compound,
                                cache,
                            });
                        }
                        frames.push(Frame {
                            level: inside,
                            disabled,
                        });
                    }
                    NodeKind::Boundary(Boundary::Outputs) => {
                        if let GraphId::Compound(id) = frame.level.graph {
                            outputs_nodes.insert(id, node.node_id);
                        }
                    }
                    NodeKind::Boundary(Boundary::Inputs) => {}
                }
            }
        }
        for (idx, tap) in source.taps.iter().enumerate() {
            assert!(tap.func.sink(), "a tap is a sink");
            assert_eq!(tap.func.inputs().len(), 1, "a tap reads one output");
            totals.inputs += 1;
            totals.outputs += tap.func.outputs().len();
            totals.events += tap.func.events().len();
            placed.push(PendingNode {
                program_id: tap.id,
                origin: Origin::Tap(idx),
                disabled: false,
            });
        }
        assert!(
            u32::try_from(placed.len()).is_ok(),
            "program node count must fit in u32"
        );
        assert!(
            u32::try_from(totals.outputs).is_ok(),
            "program output count must fit in u32"
        );
        #[expect(
            clippy::unnecessary_sort_by,
            reason = "a key is 129 bytes, which a by-key sort copies twice a comparison"
        )]
        placed.sort_unstable_by(|left, right| left.program_id.cmp(&right.program_id));
        assert!(
            source.taps.is_empty()
                || placed
                    .windows(2)
                    .all(|pair| pair[0].program_id != pair[1].program_id),
            "a tap has an id of its own"
        );
        totals
    }

    /// Fill [`Self::joined_cache`]: each cached instance's mode joins the program node inside it
    /// that each binding on its `Outputs` node lowers to. A constant, nothing, or a wire passing
    /// through from outside caches nothing.
    fn join_instance_caches(&mut self, source: Source<'_>) {
        let mut joined = mem::take(&mut self.joined_cache);
        joined.clear();
        // Keeping nothing is what a join leaves as it found.
        joined.resize(self.placed.len(), CacheMode::NEVER);
        for instance in &self.cached_instances {
            let outputs = self.outputs_nodes[&instance.compound];
            let graph = source.graphs.graph(instance.inside.graph);
            for (_, binding) in graph.wiring().bindings_on(outputs) {
                if let Lowered::Wire(addr) = self.lower(source, instance.inside, Some(binding))
                    && self.placed[addr.node_idx.idx()]
                        .program_id
                        .ids()
                        .starts_with(instance.inside.path.ids())
                {
                    let slot = &mut joined[addr.node_idx.idx()];
                    *slot = slot.join(instance.cache);
                }
            }
        }
        self.joined_cache = joined;
    }

    /// Fill [`Self::triggered`] with the program nodes `event` at `level` triggers, sorted and each
    /// once. A subscription to a func's trigger triggers that node; one to an instance's is
    /// followed inside, to what each of the compound's `Inputs` nodes fires; one to the `Outputs`
    /// node's is followed out, to what the instance fires under its id, as a binding is followed
    /// across boundaries ([`Self::lower`]). A disabled instance passes none on. An event met twice
    /// is followed once.
    fn collect_triggered(&mut self, source: Source<'_>, level: Level, event: EventPort) {
        let Self {
            triggered_ids: triggered,
            event_stack: stack,
            event_seen: seen,
            ..
        } = self;
        triggered.clear();
        stack.clear();
        seen.clear();
        stack.push((level, event));
        while let Some((level, event)) = stack.pop() {
            if !seen.insert((level.program_id(event.node_id), event.event)) {
                continue;
            }
            let graph = source.graphs.graph(level.graph);
            for subscription in graph
                .wiring()
                .subscriptions_from(event.node_id)
                .filter(|subscription| subscription.event.event == event.event)
            {
                let trigger = subscription.trigger;
                let node = graph
                    .find(trigger.node_id)
                    .expect("an admitted subscriber is in the graph");
                match node.kind {
                    NodeKind::Body { .. } => {
                        triggered.push(level.program_id(trigger.node_id));
                    }
                    NodeKind::Instance { .. } if node.disabled => {}
                    NodeKind::Instance { compound, .. } => {
                        let inside = level.enter(trigger.node_id, GraphId::Compound(compound));
                        let definition = source
                            .graphs
                            .compound(compound)
                            .expect("an instance's compound is in the set");
                        stack.extend(definition.graph.boundary_nodes(Boundary::Inputs).map(
                            |inputs| (inside, EventPort::new(inputs, Interface::TRIGGER_EVENT)),
                        ));
                    }
                    NodeKind::Boundary(Boundary::Outputs) => {
                        let instance = level
                            .path
                            .instance()
                            .expect("an `Outputs` node lies inside an instance");
                        let path = level.path.parent().expect("an instance lies in a graph");
                        let graph = source
                            .graphs
                            .graph_at(path)
                            .expect("an instance path names instances");
                        stack.push((
                            Level { graph, path },
                            EventPort::new(instance, trigger.trigger),
                        ));
                    }
                    NodeKind::Boundary(Boundary::Inputs) => {
                        unreachable!("the `Inputs` node has no trigger")
                    }
                }
            }
        }
        let mut triggered = mem::take(&mut self.triggered);
        triggered.clear();
        triggered.extend(
            self.triggered_ids
                .iter()
                .map(|&program_id| self.idx(program_id)),
        );
        triggered.sort_unstable();
        triggered.dedup();
        self.triggered = triggered;
    }

    /// Where `program_id` landed in the dense index space.
    ///
    /// A binary search, as the sort left `placed` ordered by id. A miss is a compile bug.
    fn idx(&self, program_id: ProgramId) -> NodeIdx {
        let pos = self
            .placed
            .binary_search_by(|placed| placed.program_id.cmp(&program_id))
            .expect("the placement covers every program node");
        NodeIdx::from_idx(pos)
    }

    /// What an input of a node at `level` lowers to: its constant, the program node output it is
    /// wired to, or nothing.
    ///
    /// A wire from an instance or an `Inputs` node names no program node, so it is followed across
    /// the boundary to what the other side holds under the same port id: into the compound, to the
    /// binding on its `Outputs` node, or out of it, to the binding on the instance. A wire to a
    /// func's output lands on that output's position. The document holds no cycle, so the walk
    /// ends at a func's output, a constant or nothing.
    ///
    /// What a disabled instance hands on is nothing, a constant or a value passing through from
    /// outside alike. A node inside it stays wired: the plan reads that it is disabled, which a
    /// run of that node overrides.
    fn lower<'s>(
        &self,
        source: Source<'s>,
        mut level: Level,
        binding: Option<&'s Binding>,
    ) -> Lowered<'s> {
        let mut binding = binding;
        let mut disabled_in: Option<InstancePath> = None;
        loop {
            let source_port = match binding {
                None => return Lowered::None,
                Some(Binding::Const(_)) if disabled_in.is_some() => return Lowered::None,
                Some(Binding::Const(value)) => return Lowered::Const(value),
                Some(Binding::Wire(source_port)) => *source_port,
            };
            let producer = source
                .graphs
                .graph(level.graph)
                .find(source_port.node_id)
                .expect("an admitted wire's producer is in the graph");
            binding = match producer.kind {
                NodeKind::Body { .. } => {
                    let program_id = level.program_id(source_port.node_id);
                    if disabled_in.is_some_and(|inside| !program_id.ids().starts_with(inside.ids()))
                    {
                        return Lowered::None;
                    }
                    let port_idx = source
                        .graphs
                        .scope(source.library, level.graph)
                        .decl(producer)
                        .ports()
                        .output_idx(source_port.port)
                        .expect("an admitted wire reads an output its producer declares");
                    return Lowered::Wire(OutputAddr {
                        node_idx: self.idx(program_id),
                        port_idx: u32::try_from(port_idx).expect("a func's outputs fit in u32"),
                    });
                }
                NodeKind::Instance { compound, .. } => {
                    level = level.enter(source_port.node_id, GraphId::Compound(compound));
                    if producer.disabled && disabled_in.is_none() {
                        disabled_in = Some(level.path);
                    }
                    let outputs = self.outputs_nodes[&compound];
                    source
                        .graphs
                        .graph(level.graph)
                        .wiring()
                        .binding(InputPort::new(outputs, source_port.port))
                }
                NodeKind::Boundary(Boundary::Inputs) => {
                    let instance = level
                        .path
                        .instance()
                        .expect("an `Inputs` node lies inside an instance");
                    let path = level.path.parent().expect("an instance lies in a graph");
                    let graph = source
                        .graphs
                        .graph_at(path)
                        .expect("an instance path names instances");
                    level = Level { graph, path };
                    source
                        .graphs
                        .graph(graph)
                        .wiring()
                        .binding(InputPort::new(instance, source_port.port))
                }
                NodeKind::Boundary(Boundary::Outputs) => {
                    unreachable!("the `Outputs` node declares no outputs")
                }
            };
        }
    }
}

#[cfg(test)]
mod tests;
