//! One node of the graph, with its declaration resolved.

use glam::Vec2;
use scenarium::{
    CacheMode, CompoundId, DetachReason, EventDecl, EventPort, Func, GhostNode, GhostSource,
    GhostWiring, GraphId, InputPort, Node, NodeAddr, NodeDecl, NodeId, NodeTriggers, Numbered,
    PortId, ProgramId, SavedDecl, TriggerPort, Unresolved,
};

use crate::core::preview_func;
use crate::core::view_tap;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::ghost_port::{GhostEvent, GhostPort, GhostTrigger, PortLabel};
use crate::gui::graph_ctx::input_ctx::InputCtx;
use crate::gui::graph_ctx::output_ctx::OutputCtx;
use crate::gui::port_ref::{PortKind, PortRef};
use crate::gui::state::run_state::{ExecStatus, InstanceRunState, NodeLog, NodeRunState};
use crate::gui::theme::Theme;
use crate::gui::theme::hover::Hover;

/// One placed item of the graph pane, a graph node or a ghost node: its authoring record, its
/// position in the paint stack, and what it declares. The leaf of the context chain.
///
/// A [`GraphCtx`] is all it takes to resolve one, so the hit sweep, the update and the record all
/// read nodes through this type. Facts only a record has settled, the effective selection and
/// the cull region, stay on [`DrawCtx`](crate::gui::pane::graph_ui::draw_ctx::DrawCtx).
///
/// `Copy`, and the borrows are taken once at [`Self::resolve`]: one library lookup per node.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NodeCtx<'a> {
    pub(crate) graph_ctx: GraphCtx<'a>,
    pub(crate) node_id: NodeId,
    pub(crate) pos: Vec2,
    node: &'a Node,
    /// For what the ghost node declared when the load took it out.
    ghost_node: Option<&'a GhostNode>,
    /// What a graph node declares (a library func, a special node's hardcoded spec, or a
    /// compound's face), or why the load kept a ghost node. A ghost node declares no ports; the
    /// user can still select, move and delete it.
    decl: Result<NodeDecl<'a>, DetachReason>,
    run: RunView<'a>,
    /// Whether the pointer is over this node's body: [`Hover::Rest`] until the record pass sets
    /// it through [`Self::with_hover`], as [`Self::resolve`] takes no `Ui`.
    hover: Hover,
}

/// The program node of `node` in the instance the pane shows: `None` when it shows none, or for a
/// node with no body, an instance or a boundary node.
fn program_id(graph_ctx: GraphCtx<'_>, node_id: NodeId, node: &Node) -> Option<ProgramId> {
    graph_ctx.program_id(node_id).filter(|_| node.has_body())
}

/// What the last run said about one node of a pane.
#[derive(Clone, Copy, Debug)]
enum RunView<'a> {
    /// The run reported nothing of it, or the pane shows no instance.
    None,
    /// A node with a body, as its program node.
    Node(&'a NodeRunState),
    /// An instance, as the nodes inside it.
    Instance(&'a InstanceRunState),
}

impl<'a> NodeCtx<'a> {
    /// Resolve the placed `node_id` against the document.
    ///
    /// # Panics
    ///
    /// If the document holds no `node_id`: the document holds a placement exactly for every graph
    /// node and ghost node.
    pub(crate) fn resolve(graph_ctx: GraphCtx<'a>, node_id: NodeId, pos: Vec2) -> Self {
        let (node, decl, ghost_node) = if let Some(node) = graph_ctx.body().find(node_id) {
            (node, Ok(graph_ctx.scope().decl(node)), None)
        } else {
            let ghost = graph_ctx
                .body()
                .ghost_node(node_id)
                .expect("every placement names a graph node or a ghost node");
            (&ghost.node, Err(ghost.reason), Some(ghost))
        };
        let run_state = graph_ctx.run_state();
        // A ghost node ran nothing: its declaration, whose func gave the result, is gone.
        let run = match (decl, graph_ctx.through()) {
            (Ok(NodeDecl::Func(func)), Some(path)) => run_state
                .node(ProgramId::of(path, node_id), func.id())
                .map_or(RunView::None, RunView::Node),
            (Ok(NodeDecl::Instance(_)), Some(path)) => run_state
                .instance(
                    graph_ctx.document(),
                    graph_ctx.library(),
                    path.child(node_id),
                )
                .map_or(RunView::None, RunView::Instance),
            _ => RunView::None,
        };
        Self {
            graph_ctx,
            node_id,
            pos,
            node,
            ghost_node,
            decl,
            run,
            hover: Hover::Rest,
        }
    }

    /// This node with the pointer-over question answered once by the record pass. Takes the
    /// answer rather than a `Ui`: the widget id it comes off is
    /// `gui::pane::graph_ui::wid::hover`'s, and this type sits below that module.
    pub(crate) const fn with_hover(self, hover: Hover) -> Self {
        Self { hover, ..self }
    }

    /// Whether the pointer is over the node. The port tooltips, composed per port per frame, are
    /// built under it alone.
    pub(crate) const fn hovered(self) -> bool {
        matches!(self.hover, Hover::Over)
    }

    pub(crate) const fn theme(self) -> &'a Theme {
        self.graph_ctx.theme()
    }

    /// What the node is called
    /// ([`Document::node_name`](crate::core::document::Document::node_name)).
    pub(crate) fn name(self) -> &'a str {
        let NodeAddr { graph, node_id } = self.addr();
        self.graph_ctx
            .document()
            .node_name(self.graph_ctx.library(), graph, node_id)
            .expect("a context stands on a node its graph holds")
    }

    /// The declaration's name, or for a ghost node why the load took it out. Shown by the
    /// inspector pane.
    pub(crate) fn kind_label(self) -> &'a str {
        match self.decl {
            Ok(decl) => decl.name(),
            Err(DetachReason::Unresolved(Unresolved::MissingFunc)) => "missing func",
            Err(DetachReason::Unresolved(Unresolved::MissingCompound)) => "missing compound",
            Err(DetachReason::Unresolved(Unresolved::NoInterface)) => "boundary outside a compound",
            Err(DetachReason::ExtraOutputs) => "extra Outputs node",
            Err(DetachReason::Recursive) => "compound inside itself",
            Err(DetachReason::TooDeep) => "nested too deep",
            Err(DetachReason::TooLarge) => "program too large",
        }
    }

    /// The declaration's description; empty for a ghost node or when it has none.
    pub(crate) fn description(self) -> &'a str {
        self.decl
            .ok()
            .and_then(NodeDecl::description)
            .unwrap_or_default()
    }

    /// A ghost node, rendered as a portless error card.
    pub(crate) const fn ghost(self) -> bool {
        self.decl.is_err()
    }

    /// What a ghost node declared when the load took it out, where a save kept it.
    pub(crate) const fn saved(self) -> Option<&'a SavedDecl> {
        match self.ghost_node {
            Some(ghost) => ghost.saved.as_ref(),
            None => None,
        }
    }

    const fn ghost_wiring(self) -> &'a GhostWiring {
        self.graph_ctx.body().ghost_wiring()
    }

    /// The inputs this node shows that its declaration does not, in display order: a ghost
    /// node's saved inputs, then each input a ghost sits on that neither gives.
    pub(crate) fn ghost_inputs(self) -> impl Iterator<Item = GhostPort<'a>> {
        let (node_id, wiring, saved) = (self.node_id, self.ghost_wiring(), self.saved());
        let decl = self.decl;
        let known = move |port: PortId| {
            decl.is_ok_and(|decl| decl.ports().input(port).is_some())
                || saved.is_some_and(|saved| saved.input(port).is_some())
        };
        let from_saved = saved
            .map_or(&[][..], |saved| &saved.inputs)
            .iter()
            .map(move |input| GhostPort {
                port: PortRef::input(node_id, input.id),
                label: PortLabel::Named(&input.name),
                data_type: Some(input.data_type),
                held: wiring.binding(InputPort::new(node_id, input.id)),
            });
        let unknown = wiring
            .bindings_on(node_id)
            .filter(move |(port, _)| !known(port.port))
            .map(|(port, ghost)| GhostPort {
                port: PortRef::from(port),
                label: PortLabel::saved(ghost.input.as_ref().map(|saved| &saved.name), port.port),
                data_type: ghost.input.as_ref().map(|saved| saved.data_type),
                held: Some(ghost),
            });
        from_saved.chain(unknown)
    }

    /// The outputs this node shows that its declaration does not; [`Self::ghost_inputs`] for an
    /// output, each once however many ghost wires read it.
    pub(crate) fn ghost_outputs(self) -> impl Iterator<Item = GhostPort<'a>> {
        let (node_id, wiring, saved) = (self.node_id, self.ghost_wiring(), self.saved());
        let decl = self.decl;
        let known = move |port: PortId| {
            decl.is_ok_and(|decl| decl.ports().output(port).is_some())
                || saved.is_some_and(|saved| saved.output(port).is_some())
        };
        let from_saved = saved
            .map_or(&[][..], |saved| &saved.outputs)
            .iter()
            .map(move |output| GhostPort {
                port: PortRef::output(node_id, output.id),
                label: PortLabel::Named(&output.name),
                data_type: Some(output.data_type),
                held: None,
            });
        let unknown = wiring
            .wires_from(node_id)
            .filter_map(move |(input, ghost)| {
                let GhostSource::Wire {
                    output,
                    saved: saved_port,
                } = &ghost.source
                else {
                    unreachable!("a ghost wire reads an output");
                };
                if known(output.port) {
                    return None;
                }
                // The first ghost wire that reads the output shows it.
                let shown = wiring
                    .wires_from(node_id)
                    .take_while(|(earlier, _)| *earlier < input)
                    .any(|(_, earlier)| earlier.output() == Some(*output));
                (!shown).then(|| GhostPort {
                    port: PortRef::from(*output),
                    label: PortLabel::saved(
                        saved_port.as_ref().map(|saved| &saved.name),
                        output.port,
                    ),
                    data_type: saved_port.as_ref().map(|saved| saved.data_type),
                    held: None,
                })
            });
        from_saved.chain(unknown)
    }

    /// The events this node shows that its declaration does not fire; [`Self::ghost_inputs`] for
    /// an event, each once however many ghost subscriptions leave it.
    pub(crate) fn ghost_events(self) -> impl Iterator<Item = GhostEvent<'a>> {
        let (node_id, wiring, saved) = (self.node_id, self.ghost_wiring(), self.saved());
        let decl = self.decl;
        let known = move |event: PortId| {
            decl.is_ok_and(|decl| decl.event(event).is_some())
                || saved.is_some_and(|saved| saved.event(event).is_some())
        };
        let from_saved = saved
            .map_or(&[][..], |saved| &saved.events)
            .iter()
            .map(move |event| GhostEvent {
                event: EventPort::new(node_id, event.id),
                label: PortLabel::Named(&event.name),
            });
        let unknown = wiring
            .subscriptions_from(node_id)
            .filter(move |(subscription, _)| !known(subscription.event.event))
            .filter(move |(subscription, _)| {
                // The first ghost subscription to the event shows it.
                !wiring
                    .subscriptions_from(node_id)
                    .take_while(|(earlier, _)| earlier < subscription)
                    .any(|(earlier, _)| earlier.event == subscription.event)
            })
            .map(|(subscription, ghost)| GhostEvent {
                event: subscription.event,
                label: PortLabel::saved(
                    ghost.event.as_ref().map(|saved| &saved.name),
                    subscription.event.event,
                ),
            });
        from_saved.chain(unknown)
    }

    /// The triggers this node lists that its declaration does not show: each `Outputs` trigger a
    /// ghost subscription names whose interface event is gone, once, under the name the interface
    /// change saved. A node's own lost trigger shows on its header ([`Self::ghost_triggered`]).
    pub(crate) fn ghost_triggers(self) -> impl Iterator<Item = GhostTrigger<'a>> {
        let (node_id, wiring, triggers) = (self.node_id, self.ghost_wiring(), self.triggers());
        // Only the `Outputs` node lists triggers, so every other node walks no ghost wiring.
        let rows = matches!(triggers, NodeTriggers::PerEvent(_));
        let to_node = move || {
            rows.then(|| wiring.subscriptions_to(node_id))
                .into_iter()
                .flatten()
        };
        to_node()
            .enumerate()
            .filter(move |(_, (subscription, _))| !triggers.contains(subscription.trigger.trigger))
            .filter(move |&(idx, (subscription, _))| {
                // The first ghost subscription to the trigger shows it.
                !to_node()
                    .take(idx)
                    .any(|(earlier, _)| earlier.trigger == subscription.trigger)
            })
            .map(|(_, (subscription, ghost))| GhostTrigger {
                trigger: subscription.trigger,
                label: PortLabel::saved(
                    ghost.trigger.as_ref().map(|saved| &saved.name),
                    subscription.trigger.trigger,
                ),
            })
    }

    /// Every ghost trigger the node draws, its own and its ghost rows': [`Self::trigger_ports`]
    /// for a ghost subscription's end.
    pub(crate) fn ghost_trigger_ports(self) -> impl Iterator<Item = TriggerPort> {
        let own = self
            .ghost_triggered()
            .then(|| TriggerPort::from(self.node_id));
        own.into_iter()
            .chain(self.ghost_triggers().map(|ghost| ghost.trigger))
    }

    /// Whether a ghost subscription ends on the node's own trigger and it shows none: a ghost
    /// node, a node whose func no longer runs as a sink, or an instance whose interface lost its
    /// trigger. Never on the `Outputs` node, whose trigger ids are its rows'. Read off the wiring,
    /// as no saved declaration says sink.
    pub(crate) fn ghost_triggered(self) -> bool {
        let own = TriggerPort::from(self.node_id);
        matches!(self.triggers(), NodeTriggers::None)
            && self
                .ghost_wiring()
                .subscriptions_to(self.node_id)
                .any(|(subscription, _)| subscription.trigger == own)
    }

    /// How many ghosts touch this node from either end.
    pub(crate) fn ghost_count(self) -> usize {
        let wiring = self.ghost_wiring();
        if wiring.is_empty() {
            return 0;
        }
        wiring.count_touching(self.node_id)
    }

    /// Whether the node takes no edit: its graph is a compound that is locked or follows the
    /// library, whose every edit the gate refuses.
    pub(crate) fn read_only(self) -> bool {
        let graph_ctx = self.graph_ctx;
        graph_ctx.document().read_only(graph_ctx.graph()).is_some()
    }

    /// Excluded from execution (`Node::disabled`).
    pub(crate) const fn disabled(self) -> bool {
        self.node.disabled
    }

    /// Where this node's output, or an instance's outputs, is cached; `None` for a boundary node.
    pub(crate) const fn cache(self) -> Option<CacheMode> {
        self.node.cache()
    }

    /// A sink: no outputs feed downstream, so a run has to reach it explicitly. Read off the
    /// declaration, so the disable toggle it gates renders before the first compile.
    pub(crate) fn sink(self) -> bool {
        self.func().is_some_and(Func::sink)
    }

    /// Declared, like [`Self::sink`].
    fn triggers(self) -> NodeTriggers<'a> {
        self.decl.map_or(NodeTriggers::None, NodeDecl::triggers)
    }

    /// Whether the node has its own trigger, on its header: a sink, or an instance whose
    /// interface declares one.
    pub(crate) fn has_own_trigger(self) -> bool {
        matches!(self.triggers(), NodeTriggers::Own)
    }

    /// The node recomputes every run. An impure node has no content digest, so no cache mode is
    /// honored. Declared, like [`Self::sink`].
    pub(crate) fn impure(self) -> bool {
        self.func().is_some_and(Func::impure)
    }

    /// A preview node: its body shows the value wired into it instead of output ports. A ghost
    /// node is never one.
    pub(crate) fn preview(self) -> bool {
        !self.ghost() && self.node.func_id().is_some_and(preview_func::is_func)
    }

    /// Whether the node has an output a cache can key. An impure func has no content digest and a
    /// node with no outputs has nothing to store; a ghost node and a boundary node have no cache
    /// mode. An instance caches the values that leave it.
    pub(crate) fn cacheable(self) -> bool {
        let Ok(decl) = self.decl else {
            return false;
        };
        self.cache().is_some()
            && !decl.outputs().is_empty()
            && !self.func().is_some_and(Func::impure)
    }

    /// Limited to sinks, which keeps disabled nodes directly runnable with their upstream cone
    /// intact.
    pub(crate) fn can_disable(self) -> bool {
        self.sink()
    }

    /// The compound an instance places; `None` for any other node and for a ghost node.
    pub(crate) const fn compound(self) -> Option<CompoundId> {
        if self.ghost() {
            return None;
        }
        self.node.compound()
    }

    /// The compound whose interface this node shows: an instance's, or the compound a boundary
    /// node is in; `None` for any other node, and for a ghost node.
    pub(crate) const fn shows_interface(self) -> Option<CompoundId> {
        if self.ghost() {
            return None;
        }
        match (
            self.node.compound(),
            self.node.boundary(),
            self.graph_ctx.graph(),
        ) {
            (Some(id), _, _) | (None, Some(_), GraphId::Compound(id)) => Some(id),
            _ => None,
        }
    }

    pub(crate) const fn addr(self) -> NodeAddr {
        NodeAddr::new(self.graph_ctx.graph(), self.node_id)
    }

    /// The program node of this node in the instance the pane shows, or `None` when it shows none
    /// or the node emits none. Derived on each ask, as a program id is 129 bytes and the
    /// context is copied into every port's.
    pub(crate) fn program_id(self) -> Option<ProgramId> {
        program_id(self.graph_ctx, self.node_id, self.node)
    }

    /// The program node this node can seed a "run to this node" as, or `None`. A disabled node
    /// still runs, as a targeted run overrides that flag. An authoring-side fact, so it holds
    /// before the first compile.
    pub(crate) fn runnable(self) -> Option<ProgramId> {
        self.program_id().filter(|_| !self.ghost())
    }

    /// The program node a viewer shows this node as, or `None` where it has no picture to show or the
    /// pane shows no instance of it: a preview node, or one that gives an image.
    pub(crate) fn viewable(self) -> Option<ProgramId> {
        let gives_image = self
            .decl
            .is_ok_and(|decl| view_tap::image_output(decl).is_some());
        if gives_image || self.preview() {
            self.graph_ctx.program_id(self.node_id)
        } else {
            None
        }
    }

    /// Outcome of the last run. An instance's is what the nodes inside it came to: see
    /// [`InstanceRunState`].
    pub(crate) const fn exec_status(self) -> &'a ExecStatus {
        match self.run {
            RunView::None => &ExecStatus::None,
            RunView::Node(node) => node.status(),
            RunView::Instance(instance) => instance.status(),
        }
    }

    /// The name of the node inside this instance whose failure is its status.
    pub(crate) fn failed_inside(self) -> Option<&'a str> {
        let RunView::Instance(instance) = self.run else {
            return None;
        };
        let failed = instance.failed()?;
        let document = self.graph_ctx.document();
        let graph = document.graphs.graph_at(failed.path())?;
        document.node_name(self.graph_ctx.library(), graph, failed.node_id())
    }

    /// RAM this node's cached output holds, system and GPU; zero for a node that retains none.
    pub(crate) const fn ram_bytes(self) -> usize {
        match self.run {
            RunView::Node(node) => node.ram_bytes(),
            RunView::None | RunView::Instance(_) => 0,
        }
    }

    /// What this node logged in the last run; none for an instance.
    pub(crate) const fn logs(self) -> &'a [NodeLog] {
        match self.run {
            RunView::Node(node) => node.logs(),
            RunView::None | RunView::Instance(_) => &[],
        }
    }

    /// Input ports in declaration order; none for a ghost node.
    pub(crate) fn inputs(self) -> impl ExactSizeIterator<Item = InputCtx<'a>> {
        let declared = self.decl.map_or(&[][..], NodeDecl::inputs);
        declared
            .iter()
            .enumerate()
            .map(move |(idx, input)| InputCtx::new(self, idx, input))
    }

    /// `None` for a ghost node and a node with no body.
    pub(super) fn func(self) -> Option<&'a Func> {
        self.decl.ok().and_then(NodeDecl::func)
    }

    pub(crate) fn input(self, port: PortId) -> Option<InputCtx<'a>> {
        let ports = self.decl.ok()?.ports();
        let idx = ports.input_idx(port)?;
        Some(InputCtx::new(self, idx, &ports.inputs[idx]))
    }

    pub(crate) fn output(self, port: PortId) -> Option<OutputCtx<'a>> {
        let ports = self.decl.ok()?.ports();
        let idx = ports.output_idx(port)?;
        Some(OutputCtx::new(self, idx, &ports.outputs[idx]))
    }

    pub(crate) fn outputs(self) -> impl ExactSizeIterator<Item = OutputCtx<'a>> {
        let declared = self.decl.map_or(&[][..], NodeDecl::outputs);
        declared
            .iter()
            .enumerate()
            .map(move |(idx, output)| OutputCtx::new(self, idx, output))
    }

    /// This node's event (emitter) ports. Events carry no data type, so the declaration is all
    /// the UI needs.
    pub(crate) fn events(self) -> &'a [Numbered<EventDecl>] {
        self.decl.map_or(&[], NodeDecl::events)
    }

    pub(crate) fn event(self, event: PortId) -> Option<&'a Numbered<EventDecl>> {
        self.decl.ok()?.event(event)
    }

    /// What input `port` reads by, declared or a ghost port, as its row shows it.
    pub(crate) fn shown_input(self, port: PortId) -> PortLabel<'a> {
        let ghost = || self.ghost_inputs().find(|ghost| ghost.port.port == port);
        self.input(port)
            .map(|input| PortLabel::Named(input.name()))
            .or_else(|| ghost().map(|ghost| ghost.label))
            .unwrap_or(PortLabel::Numbered(port))
    }

    /// [`Self::shown_input`] for an output.
    pub(crate) fn shown_output(self, port: PortId) -> PortLabel<'a> {
        let ghost = || self.ghost_outputs().find(|ghost| ghost.port.port == port);
        self.output(port)
            .map(|output| PortLabel::Named(output.name()))
            .or_else(|| ghost().map(|ghost| ghost.label))
            .unwrap_or(PortLabel::Numbered(port))
    }

    /// [`Self::shown_input`] for an event.
    pub(crate) fn shown_event(self, event: PortId) -> PortLabel<'a> {
        let ghost = || self.ghost_events().find(|ghost| ghost.event.event == event);
        self.event(event)
            .map(|event| PortLabel::Named(&event.name))
            .or_else(|| ghost().map(|ghost| ghost.label))
            .unwrap_or(PortLabel::Numbered(event))
    }

    /// The triggers the node lists as rows: the `Outputs` node's, one per interface event.
    pub(crate) fn trigger_rows(self) -> &'a [Numbered<EventDecl>] {
        match self.triggers() {
            NodeTriggers::PerEvent(events) => events,
            NodeTriggers::None | NodeTriggers::Own => &[],
        }
    }

    /// Whether the node shows the trigger `trigger`, its own or a row's.
    pub(crate) fn has_trigger(self, trigger: PortId) -> bool {
        self.triggers().contains(trigger)
    }

    /// Every `TriggerPort` the node shows, its own or its rows': [`Self::event_ports`] for a
    /// subscription's other end.
    pub(crate) fn trigger_ports(self) -> impl Iterator<Item = TriggerPort> {
        let node_id = self.node_id;
        let own = self.has_own_trigger().then(|| TriggerPort::from(node_id));
        own.into_iter().chain(
            self.trigger_rows()
                .iter()
                .map(move |trigger| TriggerPort::new(node_id, trigger.id)),
        )
    }

    pub(crate) fn port_count(self, kind: PortKind) -> usize {
        match kind {
            PortKind::Input => self.decl.map_or(0, |decl| decl.inputs().len()),
            PortKind::Output => self.decl.map_or(0, |decl| decl.outputs().len()),
        }
    }

    /// Every `PortRef` on the given side, in declaration order. Shared by `CanvasGeometry::rebuild`
    /// and the wire scans, so scan order and paint order can't drift apart.
    pub(crate) fn ports(self, kind: PortKind) -> impl Iterator<Item = PortRef> {
        let node_id = self.node_id;
        let (inputs, outputs) = match (self.decl, kind) {
            (Err(_), _) => (&[][..], &[][..]),
            (Ok(decl), PortKind::Input) => (decl.inputs(), &[][..]),
            (Ok(decl), PortKind::Output) => (&[][..], decl.outputs()),
        };
        inputs
            .iter()
            .map(|input| input.id)
            .chain(outputs.iter().map(|output| output.id))
            .map(move |port| PortRef {
                node_id,
                kind,
                port,
            })
    }

    /// Every `EventPort`, in declaration order: [`Self::ports`] for emitter glyphs.
    pub(crate) fn event_ports(self) -> impl Iterator<Item = EventPort> {
        let node_id = self.node_id;
        self.events()
            .iter()
            .map(move |event| EventPort::new(node_id, event.id))
    }

    /// The ports the last run could not feed, so a port wired to a disabled or
    /// itself-unfed producer counts too.
    pub(super) fn missing_inputs(self) -> &'a [PortId] {
        match self.exec_status() {
            ExecStatus::MissingInputs(ports) => ports,
            _ => &[],
        }
    }
}
