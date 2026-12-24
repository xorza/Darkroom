//! What the driver reports of the editor as text: [`State`] and [`UiList`].

use glam::Vec2;
use palantir::InspectedWidget;
use palantir::{Rect, Sense, Ui};
use scenarium::{
    Binding, GhostNode, GhostSource, Graph, GraphId, InputPort, Node, NodeDecl, NodeId,
    NodeTriggers, OutputPort, PortId, ProgramId, SavedEvent, SavedPort, Scope, Subscription,
    TriggerPort,
};
use serde::Serialize;

use crate::core::document::Document;
use crate::driver::locator;
use crate::gui::app::App;
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::{PortKind, PortRef};
use crate::gui::state::run_state::{ExecStatus, InstanceRunState, NodeRunState};

/// The characters of a widget's text a [`UiList`] keeps: a scroll area's text is all its rows.
pub const TEXT_CUT: usize = 120;
/// The nodes a [`State`] lists of each graph: a detailed report of this many is about 10,000
/// tokens, well inside what an agent's client takes in one answer.
pub const NODE_LIMIT: usize = 100;
/// What a report and a locator call a node's own trigger, the arrow on its header row, which the
/// canvas shows with no name.
pub const OWN_TRIGGER: &str = "trigger";

/// How much a [`State`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// Each graph's nodes by name and where they are, its selection, the focus, the status and
    /// the undo.
    Concise,
    /// Also each node's id, ports, bindings and run status, whether it is disabled, and each
    /// graph's wires, event wires and camera.
    Detailed,
}

/// The editor as an agent reads it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct State {
    /// The open document's file, `None` while it is unsaved.
    pub document: Option<String>,
    pub dirty: bool,
    /// Each graph of the document: the main graph first, then the compounds in id order.
    pub graphs: Vec<GraphSummary>,
    /// The text of the focused widget, or its id when it shows none.
    pub focus: Option<String>,
    pub status: Option<String>,
    /// The warnings and errors logged since the last report.
    pub log: Vec<String>,
    pub can_undo: bool,
}

/// One graph of the document.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GraphSummary {
    /// `main`, or the compound's name.
    pub name: String,
    /// Whether the window's commands act on this graph.
    pub active: bool,
    /// The nodes whose name holds the report's filter, by name, at most [`NODE_LIMIT`] of them.
    pub nodes: Vec<NodeSummary>,
    pub omitted: usize,
    /// The selected nodes, ghost nodes included.
    pub selection: Vec<String>,
    /// The count of selected wire ties, which have no name.
    pub ties_selected: usize,
    /// The nodes the graph keeps and cannot hold, with what they were.
    pub ghost_nodes: Vec<GhostNodeSummary>,
    /// The wiring the graph keeps and cannot hold, each as
    /// `<node>.<output> -> <node>.<input>`, `const <value> -> <node>.<input>` or
    /// `<node>.<event> => <node>`, a port no declaration gives by its saved name or number. An
    /// event wire into an `Outputs` node ends in `.<event>`, the interface event it passes on.
    pub ghosts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<GraphDetails>,
}

/// One node a graph keeps and cannot hold.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GhostNodeSummary {
    pub name: String,
    /// As [`NodeSummary::screen`].
    pub screen: Option<[f32; 4]>,
    /// Why the load took it out.
    pub reason: String,
    /// What its func was called, where a save kept it.
    pub was: Option<String>,
}

/// One node.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NodeSummary {
    pub name: String,
    /// Its declaration's name: the func it runs, the compound it places or the boundary it is.
    pub func: String,
    /// The body's visible rect in the window, `[x, y, w, h]` in logical pixels; `None` off screen.
    pub screen: Option<[f32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<NodeDetails>,
}

/// What a detailed report adds about a node.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NodeDetails {
    pub id: String,
    pub inputs: Vec<PortSummary>,
    pub outputs: Vec<String>,
    /// The events it fires.
    pub events: Vec<String>,
    /// Where an event wire lands: [`OWN_TRIGGER`] for its own, or an `Outputs` node's by name.
    pub triggers: Vec<String>,
    pub disabled: bool,
    pub run: NodeRun,
}

/// How a node's last run went, in the instance its graph's pane shows; for an instance, what its
/// nodes came to.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeRun {
    NotRun,
    Cached,
    Executed {
        seconds: f64,
    },
    /// For `seconds` so far.
    Running {
        seconds: f64,
    },
    /// The inputs the run could not satisfy, by name; none for an instance, whose nodes inside
    /// miss them.
    MissingInputs {
        ports: Vec<String>,
    },
    Failed {
        message: Option<String>,
    },
    /// A node before it failed.
    Skipped,
}

/// One input port.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PortSummary {
    pub name: String,
    /// `wire from <node>.<output>`, `const <value>`, or `None` when unbound.
    pub binding: Option<String>,
}

/// What a detailed report adds about a whole graph.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GraphDetails {
    /// Every wire with a listed node's name at either end, `<node>.<output> -> <node>.<input>`.
    pub wires: Vec<String>,
    /// Every event wire with a listed node's name at either end, `<node>.<event> => <node>`, or
    /// `<node>.<event> => <node>.<event>` into an `Outputs` node.
    pub event_wires: Vec<String>,
    pub pan: Vec2,
    pub zoom: f32,
}

/// The visible interactive widgets, as [`Ui::inspect`] lists them.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UiList {
    pub widgets: Vec<UiWidget>,
    pub omitted: usize,
}

/// One interactive widget.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UiWidget {
    /// Its text, cut at [`TEXT_CUT`] characters.
    pub text: String,
    /// The length of the whole text, in characters.
    pub text_len: usize,
    /// `[x, y, w, h]` in logical pixels.
    pub rect: [f32; 4],
    pub clicks: bool,
    pub drags: bool,
    pub focusable: bool,
    pub disabled: bool,
}

impl State {
    /// `app` as its last frame shows it in `ui`, keeping the nodes whose name contains `nodes`, its
    /// log for the driver to fill.
    pub(crate) fn of(app: &App, ui: &Ui, detail: Detail, nodes: Option<&str>) -> Self {
        let open = app.open_document();
        let document = open.document();
        let mut widgets = Vec::new();
        ui.inspect(&mut widgets);
        let report = Report {
            app,
            ui,
            document,
            detailed: detail == Detail::Detailed,
            nodes,
        };
        Self {
            document: open.path().map(|path| path.display().to_string()),
            dirty: open.is_dirty(),
            graphs: document
                .graphs
                .graphs()
                .map(|(graph, _)| report.graph(graph))
                .collect(),
            focus: ui.focus().map(|id| {
                widgets
                    .iter()
                    .find(|widget| widget.id == id && !widget.text.is_empty())
                    .map_or_else(|| format!("{id:?}"), |widget| widget.text.clone())
            }),
            status: app.status().cur().map(|message| message.line.to_string()),
            log: Vec::new(),
            can_undo: open.can_undo(),
        }
    }

    pub fn active(&self) -> &GraphSummary {
        self.graphs
            .iter()
            .find(|graph| graph.active)
            .expect("one graph is active")
    }
}

impl NodeRun {
    /// `status` of a node `decl` declares.
    fn of(status: &ExecStatus, decl: NodeDecl<'_>) -> Self {
        match status {
            ExecStatus::None => Self::NotRun,
            ExecStatus::Cached => Self::Cached,
            &ExecStatus::Executed(seconds) => Self::Executed { seconds },
            ExecStatus::Running { since, .. } => Self::Running {
                seconds: since.elapsed().as_secs_f64(),
            },
            ExecStatus::MissingInputs(ports) => Self::MissingInputs {
                ports: ports
                    .iter()
                    .map(|&idx| decl.inputs()[idx].name.clone())
                    .collect(),
            },
            ExecStatus::Errored(message) => Self::Failed {
                message: message.clone(),
            },
            ExecStatus::Skipped => Self::Skipped,
        }
    }
}

/// What one [`State`] reads, shared by each graph it reports.
#[derive(Debug)]
struct Report<'a> {
    app: &'a App,
    ui: &'a Ui,
    document: &'a Document,
    detailed: bool,
    nodes: Option<&'a str>,
}

impl Report<'_> {
    fn graph(&self, id: GraphId) -> GraphSummary {
        let Self {
            app,
            document,
            detailed,
            nodes,
            ..
        } = *self;
        let graph = document.graphs.graph(id);
        let scope = document.graphs.scope(app.library(), id);
        let view = document.view(id);
        let listed = |name: &str| nodes.is_none_or(|part| name.contains(part));
        // By name, then id, as a reader looks a node up by its name.
        let mut matching: Vec<_> = graph
            .iter()
            .filter(|node| listed(scope.title(node)))
            .collect();
        matching
            .sort_unstable_by(|a, b| (scope.title(a), a.node_id).cmp(&(scope.title(b), b.node_id)));
        GraphSummary {
            name: graph_name(document, id).to_owned(),
            active: document.active() == id,
            omitted: matching.len().saturating_sub(NODE_LIMIT),
            nodes: matching
                .into_iter()
                .take(NODE_LIMIT)
                .map(|node| {
                    let decl = scope.decl(&node);
                    NodeSummary {
                        name: scope.title(&node).to_owned(),
                        func: decl.name().to_string(),
                        screen: self.screen(id, node.node_id),
                        details: detailed.then(|| NodeDetails {
                            id: node.node_id.to_string(),
                            inputs: decl
                                .inputs()
                                .iter()
                                .map(|input| PortSummary {
                                    name: input.name.clone(),
                                    binding: binding(
                                        graph,
                                        scope,
                                        InputPort::new(node.node_id, input.id),
                                    ),
                                })
                                .collect(),
                            outputs: decl
                                .outputs()
                                .iter()
                                .map(|output| output.name.clone())
                                .collect(),
                            events: decl
                                .events()
                                .iter()
                                .map(|event| event.name.clone())
                                .collect(),
                            triggers: triggers(decl)
                                .into_iter()
                                .map(|(_, name)| name.to_owned())
                                .collect(),
                            disabled: node.disabled,
                            run: self.run(id, node.node_id, &node, decl),
                        }),
                    }
                })
                .collect(),
            selection: view
                .selected
                .iter()
                .filter_map(|item| item.node())
                .map(|node_id| node_title(graph, scope, node_id).to_owned())
                .collect(),
            ties_selected: view
                .selected
                .iter()
                .filter(|item| item.node().is_none())
                .count(),
            ghost_nodes: graph
                .ghost_nodes()
                .filter(|(_, ghost)| listed(ghost.title()))
                .map(|(node_id, ghost)| GhostNodeSummary {
                    name: ghost.title().to_owned(),
                    screen: self.screen(id, node_id),
                    reason: ghost.reason.to_string(),
                    was: ghost.saved.as_ref().map(|saved| saved.name.clone()),
                })
                .collect(),
            ghosts: ghosts(graph, scope),
            details: detailed.then(|| GraphDetails {
                wires: wires(graph, scope, listed),
                event_wires: event_wires(graph, scope, listed),
                pan: view.viewport.pan,
                zoom: view.viewport.zoom,
            }),
        }
    }

    /// The visible rect of a node's body.
    fn screen(&self, graph: GraphId, node_id: NodeId) -> Option<[f32; 4]> {
        locator::visible(self.ui.response_for(wid::body(graph, node_id)).rect).map(rect)
    }

    fn run(&self, graph: GraphId, node_id: NodeId, node: &Node, decl: NodeDecl<'_>) -> NodeRun {
        let run_state = self.app.run_state();
        let status = self.document.through(graph).and_then(|&path| {
            if node.compound().is_some() {
                run_state
                    .instance(path.child(node_id))
                    .map(InstanceRunState::status)
            } else {
                run_state
                    .node(ProgramId::of(path, node_id))
                    .map(NodeRunState::status)
            }
        });
        status.map_or(NodeRun::NotRun, |status| NodeRun::of(status, decl))
    }
}

/// What a report calls the graph `id`: `main`, or the compound's name.
pub(crate) fn graph_name(document: &Document, id: GraphId) -> &str {
    match id {
        GraphId::Main => "main",
        GraphId::Compound(compound) => {
            &document
                .graphs
                .compound(compound)
                .expect("the set holds each graph it lists")
                .decl
                .name
        }
    }
}

/// The triggers a node of `decl` shows, by id and name.
pub(crate) fn triggers(decl: NodeDecl<'_>) -> Vec<(PortId, &str)> {
    match decl.triggers() {
        NodeTriggers::None => Vec::new(),
        NodeTriggers::Own => vec![(TriggerPort::NODE, OWN_TRIGGER)],
        NodeTriggers::PerEvent(events) => events
            .iter()
            .map(|event| (event.id, event.name.as_str()))
            .collect(),
    }
}

/// Each node `graph` shows a card of, by id and title: the nodes in its order, then the ghost
/// nodes.
pub(crate) fn cards<'a>(
    graph: &'a Graph,
    scope: Scope<'a>,
) -> impl Iterator<Item = (NodeId, &'a str)> {
    let nodes = graph
        .iter()
        .map(move |node| (node.node_id, node_title(graph, scope, node.node_id)));
    nodes.chain(graph.ghost_nodes().map(|(id, ghost)| (id, ghost.title())))
}

impl UiList {
    pub(crate) fn of(matching: &[InspectedWidget], limit: usize) -> Self {
        Self {
            omitted: matching.len().saturating_sub(limit),
            widgets: matching
                .iter()
                .take(limit)
                .map(|widget| UiWidget {
                    text: widget.text.chars().take(TEXT_CUT).collect(),
                    text_len: widget.text.chars().count(),
                    rect: rect(widget.rect),
                    clicks: widget.sense.contains(Sense::CLICK),
                    drags: widget.sense.contains(Sense::DRAG),
                    focusable: widget.focusable,
                    disabled: widget.disabled,
                })
                .collect(),
        }
    }
}

const fn rect(rect: Rect) -> [f32; 4] {
    [rect.min.x, rect.min.y, rect.size.w, rect.size.h]
}

/// `<node>.<output>`, by name, of an output a wire of `graph` takes.
fn output_name(graph: &Graph, scope: Scope<'_>, output: OutputPort) -> String {
    let node = graph
        .find(output.node_id)
        .expect("a wire's producer is in the graph");
    let port = scope
        .decl(node)
        .ports()
        .output(output.port)
        .expect("a wire leaves a declared output");
    format!("{}.{}", scope.title(node), port.name)
}

fn binding(graph: &Graph, scope: Scope<'_>, input: InputPort) -> Option<String> {
    graph
        .wiring()
        .bindings_on(input.node_id)
        .find(|(port, _)| *port == input)
        .map(|(_, binding)| match binding {
            Binding::Wire(output) => format!("wire from {}", output_name(graph, scope, *output)),
            Binding::Const(value) => format!("const {value:?}"),
        })
}

/// A node of `graph` by its title, a ghost node's included.
fn node_title<'a>(graph: &'a Graph, scope: Scope<'a>, node_id: NodeId) -> &'a str {
    match graph.find(node_id) {
        Some(node) => scope.title(node),
        None => graph.ghost_node(node_id).map_or("?", GhostNode::title),
    }
}

/// A port of `graph` by `<node>.<name>`, its name as [`Graph::shown_input`] finds it, else its
/// number.
fn ghost_end(graph: &Graph, scope: Scope<'_>, port: PortRef, saved: Option<&SavedPort>) -> String {
    let shown = match port.kind {
        PortKind::Input => graph.shown_input(scope, InputPort::new(port.node_id, port.port), saved),
        PortKind::Output => {
            graph.shown_output(scope, OutputPort::new(port.node_id, port.port), saved)
        }
    };
    let title = node_title(graph, scope, port.node_id);
    match shown {
        Some(shown) => format!("{title}.{}", shown.name),
        None => format!("{title}.#{}", port.port),
    }
}

/// Where a subscription lands, by name: a node's own trigger by the node's title, an `Outputs`
/// node's as `<node>.<event>`, and one its node does not show as `<node>.#<id>`.
fn trigger_name(graph: &Graph, scope: Scope<'_>, trigger: TriggerPort) -> String {
    let title = node_title(graph, scope, trigger.node_id);
    let shown = graph
        .find(trigger.node_id)
        .map_or(NodeTriggers::None, |node| scope.decl(node).triggers());
    if let NodeTriggers::PerEvent(events) = shown {
        match events.iter().find(|event| event.id == trigger.trigger) {
            Some(event) => format!("{title}.{}", event.name),
            None => format!("{title}.#{}", trigger.trigger),
        }
    } else if trigger.trigger == TriggerPort::NODE {
        title.to_owned()
    } else {
        format!("{title}.#{}", trigger.trigger)
    }
}

/// `<node>.<event> => <trigger>`, the event's name as [`Graph::shown_event`] finds it, else its
/// number.
fn event_wire(
    graph: &Graph,
    scope: Scope<'_>,
    subscription: Subscription,
    saved: Option<&SavedEvent>,
) -> String {
    let Subscription { event, trigger } = subscription;
    let emitter = node_title(graph, scope, event.node_id);
    let to = trigger_name(graph, scope, trigger);
    match graph.shown_event(scope, event, saved) {
        Some(name) => format!("{emitter}.{name} => {to}"),
        None => format!("{emitter}.#{} => {to}", event.event),
    }
}

/// The event wires with a node whose name `listed` keeps at either end, sorted by their text.
fn event_wires(graph: &Graph, scope: Scope<'_>, listed: impl Fn(&str) -> bool) -> Vec<String> {
    let mut wires: Vec<String> = graph
        .wiring()
        .subscriptions()
        .filter(|Subscription { event, trigger }| {
            [event.node_id, trigger.node_id]
                .iter()
                .any(|&end| listed(node_title(graph, scope, end)))
        })
        .map(|subscription| event_wire(graph, scope, subscription, None))
        .collect();
    wires.sort_unstable();
    wires
}

/// Every ghost of `graph`, sorted: the ghost wires and constants, then the ghost subscriptions.
fn ghosts(graph: &Graph, scope: Scope<'_>) -> Vec<String> {
    let wiring = graph.ghost_wiring();
    let mut ghosts: Vec<String> = wiring
        .bindings()
        .map(|(input, ghost)| {
            let to = ghost_end(graph, scope, PortRef::from(input), ghost.input.as_ref());
            match &ghost.source {
                GhostSource::Wire { output, saved } => format!(
                    "{} -> {to}",
                    ghost_end(graph, scope, PortRef::from(*output), saved.as_ref())
                ),
                GhostSource::Const(value) => format!("const {value:?} -> {to}"),
            }
        })
        .collect();
    ghosts.extend(
        wiring.subscriptions().map(|(subscription, ghost)| {
            event_wire(graph, scope, subscription, ghost.event.as_ref())
        }),
    );
    ghosts.sort_unstable();
    ghosts
}

/// The wires with a node whose name `listed` keeps at either end, sorted by their text, as a reader
/// reads them by name.
fn wires(graph: &Graph, scope: Scope<'_>, listed: impl Fn(&str) -> bool) -> Vec<String> {
    let mut wires = Vec::new();
    for node in graph.iter() {
        let ports = scope.decl(&node).ports();
        for (port, binding) in graph.wiring().bindings_on(node.node_id) {
            if let Binding::Wire(output) = binding
                && (listed(scope.title(&node))
                    || graph
                        .find(output.node_id)
                        .is_some_and(|producer| listed(scope.title(producer))))
            {
                let input = ports
                    .input(port.port)
                    .expect("a wire enters a declared input");
                wires.push(format!(
                    "{} -> {}.{}",
                    output_name(graph, scope, *output),
                    scope.title(&node),
                    input.name
                ));
            }
        }
    }
    wires.sort_unstable();
    wires
}

#[cfg(test)]
mod tests {
    use scenarium::{GraphId, NodeDecl};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::runtime_library::RuntimeLibrary;
    use crate::driver::state::{NodeRun, trigger_name, wires};
    use crate::gui::state::run_state::ExecStatus;

    /// The wires come sorted, whatever the graph's order; a filter keeps those with a listed
    /// node at either end.
    #[test]
    fn the_wires_are_sorted_and_filtered_by_either_end() {
        let fixture = DocumentFixture::sample();
        let graphs = &fixture.document.graphs;
        let (graph, scope) = (graphs.main(), graphs.scope(&fixture.library, GraphId::Main));
        // The sample wires get_a and get_b into sum, sum and get_b into mult, and mult into Print.
        assert_eq!(
            wires(graph, scope, |_| true),
            [
                "get_a.out0 -> sum.in0",
                "get_b.out0 -> mult.in1",
                "get_b.out0 -> sum.in1",
                "mult.out0 -> Print.in0",
                "sum.out0 -> mult.in0",
            ]
        );
        assert_eq!(
            wires(graph, scope, |name| name == "sum"),
            [
                "get_a.out0 -> sum.in0",
                "get_b.out0 -> sum.in1",
                "sum.out0 -> mult.in0",
            ]
        );
    }

    /// Each status in the report's words, a missing input by the name the declaration gives it.
    #[test]
    fn a_run_reads_in_the_reports_own_words() {
        let library = RuntimeLibrary::stock();
        let func = library.cur().by_name("Brightness / Contrast").unwrap();
        for (status, reported) in [
            (ExecStatus::None, NodeRun::NotRun),
            (ExecStatus::Cached, NodeRun::Cached),
            (
                ExecStatus::Executed(0.25),
                NodeRun::Executed { seconds: 0.25 },
            ),
            (
                ExecStatus::MissingInputs(vec![0]),
                NodeRun::MissingInputs {
                    ports: vec!["Image".to_owned()],
                },
            ),
            (
                ExecStatus::Errored(Some("no file".to_owned())),
                NodeRun::Failed {
                    message: Some("no file".to_owned()),
                },
            ),
            (ExecStatus::Skipped, NodeRun::Skipped),
        ] {
            assert_eq!(NodeRun::of(&status, NodeDecl::Func(func)), reported);
        }
    }

    /// A subscription's end reads as its node's title on the node's own trigger, with the event's
    /// name on an `Outputs` node's, whose id 1 is an interface event's, and with the number on an
    /// id the node lacks.
    #[test]
    fn a_trigger_reads_as_its_node_or_with_its_id() {
        use scenarium::internals::stub_func;
        use scenarium::{
            Compound, CompoundId, EventDecl, EventPorts, FuncId, GraphSet, Interface, Library,
            Node, NodeId, Numbered, PortId, TriggerPort,
        };

        let probe = stub_func(FuncId::unique(), "probe").sink().build();
        let mut library = Library::default();
        library.add(probe.clone());
        let interface = Interface::default()
            .with_event_ports(EventPorts {
                events: vec![Numbered::new(PortId::new(1), EventDecl::new("done"))],
                trigger: None,
            })
            .unwrap();
        let mut compound = Compound::new("relay", interface);
        let outputs = compound.graph.outputs_node();
        let sink = NodeId::unique();
        compound.graph.insert(sink, Node::from(&probe));
        let id = CompoundId::from_u128(1);
        let mut set = GraphSet::default();
        set.insert_compound(id, compound);
        let (graph, scope) = (
            set.graph(GraphId::Compound(id)),
            set.scope(&library, GraphId::Compound(id)),
        );
        let name = |trigger| trigger_name(graph, scope, trigger);
        assert_eq!(name(TriggerPort::from(sink)), "probe");
        assert_eq!(name(TriggerPort::new(sink, PortId::new(7))), "probe.#7");
        let outer = |id| name(TriggerPort::new(outputs, PortId::new(id)));
        assert_eq!(outer(1), "Outputs.done");
        assert_eq!(outer(2), "Outputs.#2");
    }
}
