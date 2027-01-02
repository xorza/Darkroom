//! The fixture that turns a graph into a placed, laid-out [`Document`] and the library it
//! resolves against.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "a test fixture tree: the harness's project fixture uses part of it"
    )
)]

use glam::Vec2;
use scenarium::internals::test_graph::TestGraph;
use scenarium::{
    Binding, Compound, CompoundId, ConstValue, DataType, DetachReason, EventDecl, EventPort, Func,
    FuncId, GhostBinding, GhostNode, GraphId, GraphSet, InputDecl, InputPort, InputState, Library,
    Node, NodeId, OutputDecl, OutputPort, PortId, Subscription, internals,
};

use palantir::DockOperation;

use crate::core::document::Document;
use crate::core::document::compound_side::CompoundSide;
use crate::core::document::graph_view::{GraphView, NodePlacement};
use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::document::route::Route;
use crate::core::document::sync_state::{DefinitionDigest, Synced};
use crate::core::document::tab_ref::TabRef;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::wire_key::{DataWire, WireKey};

/// Lay every placement out along a row so none is culled off-viewport.
fn spread(view: &mut GraphView) {
    let mut order = Vec::new();
    view.paint_order(&mut order);
    for (i, item) in order.into_iter().enumerate() {
        view.node_placements
            .get_mut(&item.node_id)
            .expect("paint order lists only placed items")
            .pos = row_pos(i);
    }
}

pub(crate) fn insert_compound(document: &mut Document, id: CompoundId, compound: Compound) {
    let mut side = CompoundSide::new(&compound.graph);
    spread(&mut side.view);
    document.insert_compound(id, compound, side);
}

/// A document that holds `compound` under `id`.
pub(crate) fn holding(id: CompoundId, compound: Compound) -> Document {
    let mut document = Document::default();
    insert_compound(&mut document, id, compound);
    document
}

/// The document of a library file, which shares `compound` under `id`.
pub(crate) fn library_file(id: CompoundId, compound: Compound) -> Document {
    let mut file = holding(id, compound);
    file.sides
        .get_mut(&id)
        .expect("it was inserted")
        .marks
        .shared = true;
    file
}

/// Add an instance of compound `id`, which `document` holds, to the main graph at the next slot.
pub(crate) fn add_instance(document: &mut Document, id: CompoundId) -> NodeId {
    assert!(
        document.graphs.compound(id).is_some(),
        "the document holds the compound"
    );
    let node_id = document.graphs.main_mut().add(Node::instance(id));
    let slot = document.main_view.node_placements.len();
    place(&mut document.main_view, node_id, row_pos(slot));
    node_id
}

impl Synced {
    /// A last share of compound `id` as `graphs` holds it, on both sides.
    pub(crate) fn level(graphs: &GraphSet, id: CompoundId) -> Self {
        let digest = DefinitionDigest::of(graphs, id);
        Self {
            library: digest.clone(),
            local: digest,
        }
    }
}

/// Place `node_id` at `pos`, frontmost, so paint order is the order [`DocumentFixture::node`]
/// indexes.
fn place(view: &mut GraphView, node_id: NodeId, pos: Vec2) {
    let z = view.front_z();
    view.node_placements
        .insert(node_id, NodePlacement { pos, z });
}

/// The `i`th node in placement order, which [`place`] adds in and the canvas paints in.
///
/// A free fn because the context fixture indexes the same order over an `OpenDocument` it owns.
pub(crate) fn nth_in_paint_order(view: &GraphView, i: usize) -> NodeId {
    let mut order = Vec::new();
    view.paint_order(&mut order);
    order
        .get(i)
        .expect("the fixture placed that many nodes")
        .node_id
}

fn plain_func() -> Func {
    internals::stub_func(
        FuncId::literal("1ed07f16-02ed-4fb2-9677-5aa67801c7ae"),
        "plain",
    )
    .sink()
    .input(1, InputDecl::optional("a", DataType::Int))
    .input(2, InputDecl::optional("b", DataType::Int))
    .input(3, InputDecl::optional("c", DataType::Int))
    .output(1, OutputDecl::new("out", DataType::Int))
    .event(1, EventDecl::new("tick"), internals::stub_event())
    .build()
}

fn row_pos(i: usize) -> Vec2 {
    Vec2::new(40.0 + i as f32 * 220.0, 40.0)
}

/// A document and the library it resolves against, built together.
///
/// Every constructor spreads: [`Document::from`] seeds each placement at the origin, so without
/// it a recording test culls all but the topmost node.
#[derive(Debug, Default)]
pub(crate) struct DocumentFixture {
    pub(crate) document: Document,
    pub(crate) library: Library,
}

impl Document {
    /// Take a node out as its removal does, its wiring dropped.
    pub(crate) fn remove_node(&mut self, graph: GraphId, node_id: NodeId) {
        let slot = self.slot_mut(graph);
        slot.graph.detach_node(node_id);
        slot.view.node_placements.remove(&node_id);
        slot.view.selected.remove(&ItemId::Node(node_id));
        self.prune_views();
    }
}

impl DocumentFixture {
    /// A document over hand-built `graphs` and `library`, for cases [`TestGraph`] can't express,
    /// like a node naming a func the library was never given.
    pub(crate) fn with_library(graphs: impl Into<GraphSet>, library: Library) -> Self {
        let mut document = Document::from(graphs.into());
        spread(&mut document.main_view);
        for side in document.sides.values_mut() {
            spread(&mut side.view);
        }
        Self { document, library }
    }

    pub(crate) fn sample() -> Self {
        TestGraph::sample().into()
    }

    /// `n` nodes along the row, all from one `probe` func with an input and an output, so a port
    /// index means the same on every one.
    pub(crate) fn probes(n: usize) -> Self {
        let probe = internals::stub_func(FuncId::unique(), "probe")
            .pure()
            .input(1, InputDecl::optional("a", DataType::Int))
            .output(1, OutputDecl::new("out", DataType::Int))
            .build();
        let mut fixture = Self::default();
        for _ in 0..n {
            fixture.add(&probe);
        }
        fixture
    }

    /// Add one node from `func` at the next slot in the row, declaring `func` in the library
    /// unless it is there, so the node resolves.
    pub(crate) fn add(&mut self, func: &Func) -> NodeId {
        if self.library.by_id(func.id()).is_none() {
            self.library.add(func.clone());
        }
        let node_id = self.document.graphs.main_mut().add_func_node(func);
        let slot = self.document.main_view.node_placements.len();
        place(&mut self.document.main_view, node_id, row_pos(slot));
        node_id
    }

    /// See [`add_instance`].
    pub(crate) fn add_instance(&mut self, id: CompoundId) -> NodeId {
        add_instance(&mut self.document, id)
    }

    /// A node of the fixture's plain func, which the library then holds: a sink with three
    /// optional `Int` inputs, one `Int` output and one event.
    pub(crate) fn plain_node(&mut self) -> Node {
        let func = plain_func();
        if self.library.by_id(func.id()).is_none() {
            self.library.add(func.clone());
        }
        Node::from(&func)
    }

    pub(crate) fn node_at(&mut self, pos: Vec2) -> NodeId {
        let node = self.plain_node();
        let node_id = self.document.graphs.main_mut().add(node);
        place(&mut self.document.main_view, node_id, pos);
        node_id
    }

    /// Add a ghost node at `pos`: a node naming a func no library holds, with no wiring.
    pub(crate) fn ghost_node_at(&mut self, pos: Vec2) -> NodeId {
        self.insert_ghost_node(Self::missing_node(), pos)
    }

    /// Keep `node`, which the library must not resolve, as a ghost node at the next slot.
    pub(crate) fn add_ghost_node(&mut self, node: Node) -> NodeId {
        let slot = self.document.main_view.node_placements.len();
        self.insert_ghost_node(node, row_pos(slot))
    }

    fn insert_ghost_node(&mut self, node: Node, pos: Vec2) -> NodeId {
        let reason = self
            .document
            .graphs
            .scope(&self.library, GraphId::Main)
            .resolve(&node)
            .expect_err("a ghost node's func does not resolve");
        let node_id = NodeId::unique();
        self.document.graphs.main_mut().insert_ghost_node(
            node_id,
            GhostNode {
                node,
                reason: DetachReason::from(reason),
                saved: None,
            },
        );
        place(&mut self.document.main_view, node_id, pos);
        node_id
    }

    /// A `Func`-kind node naming a func no library holds; what [`Self::ghost_node_at`] places.
    pub(crate) fn missing_node() -> Node {
        internals::unresolved_node(FuncId::unique())
    }

    /// Keep `value` as a ghost on input 1 of the ghost node `ghost`.
    pub(crate) fn bind_ghost_node(&mut self, ghost: NodeId, value: ConstValue) {
        self.document.graphs.main_mut().set_input_state(
            InputPort::new(ghost, PortId::new(1)),
            InputState::Ghost(GhostBinding::from(Binding::Const(value))),
        );
    }

    /// The `i`th node in placement order, the order the constructors add in.
    pub(crate) fn node(&self, i: usize) -> NodeId {
        nth_in_paint_order(&self.document.main_view, i)
    }

    pub(crate) fn placed(mut self, id: NodeId, at: Vec2) -> Self {
        match self.document.main_view.node_placements.get_mut(&id) {
            // Must not restack: `node(i)` indexes paint order.
            Some(placement) => placement.pos = at,
            None => place(&mut self.document.main_view, id, at),
        }
        self
    }

    /// Wire `input` to `output`, with no check that the ports exist or the types fit.
    pub(crate) fn wire(&mut self, output: OutputPort, input: InputPort) -> WireKey {
        self.document
            .graphs
            .main_mut()
            .set_input_binding(input, Binding::Wire(output));
        WireKey::Data(DataWire { output, input })
    }

    pub(crate) fn subscribe(&mut self, event: EventPort, subscriber: NodeId) -> WireKey {
        self.document.graphs.main_mut().subscribe(event, subscriber);
        WireKey::Event(Subscription::new(event, subscriber))
    }

    /// Run each of `wires` through a new tie at `pos` that turns itself, last on its route.
    pub(crate) fn tie(&mut self, pos: Vec2, wires: impl IntoIterator<Item = WireKey>) -> TieId {
        let tie = TieId::unique();
        let view = &mut self.document.main_view;
        view.ties.insert(
            tie,
            Tie {
                pos,
                angle: TieAngle::Auto,
            },
        );
        for wire in wires {
            let route = match view.routes.get(&wire) {
                Some(route) => Route::new(route.iter().copied().chain([tie])),
                None => Route::new([tie]),
            };
            view.routes.insert(wire, route);
        }
        tie
    }

    /// Open `tab` in the primary group, focused and active, as only a visible tab draws.
    pub(crate) fn with_tab(mut self, tab: TabRef) -> Self {
        let group = self.document.workspace().layout().primary().id();
        for op in [
            DockOperation::FocusGroup { group },
            DockOperation::OpenTab { tab },
        ] {
            self.document.navigate(Navigation::Arrange(op));
        }
        self
    }

    /// Open `tab` in a pane of its own that takes the right half of the primary group.
    pub(crate) fn with_tab_beside(self, tab: TabRef) -> Self {
        use palantir::{DockDrop, SplitSide, SplitSize};

        let mut fixture = self.with_tab(tab);
        let group = fixture.document.workspace().layout().primary().id();
        fixture
            .document
            .navigate(Navigation::Arrange(DockOperation::MoveTab {
                tab,
                to: DockDrop::Split {
                    group,
                    side: SplitSide::Right,
                    size: SplitSize::HALF,
                },
            }));
        fixture
    }
}

impl From<TestGraph> for DocumentFixture {
    /// A document over `g`'s graph, resolving against the library `g` declared its funcs in, so
    /// a test hands its [`TestGraph`] straight to a context or a canvas.
    fn from(g: TestGraph) -> Self {
        let TestGraph {
            graphs, library, ..
        } = g;
        Self::with_library(graphs, library)
    }
}
