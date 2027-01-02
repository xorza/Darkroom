//! What the driver reports of the editor as text: [`State`] and [`UiWidget`].

use glam::Vec2;
use palantir::InspectedWidget;
use palantir::ShownFrame;
use palantir::{Rect, Sense};
use scenarium::{
    Binding, ConstValue, GhostSource, GhostSubscription, Graph, GraphId, InputPort, Library,
    NodeDecl, NodeId, NodeRef, NodeTriggers, OutputPort, PortId, ProgramId, SavedEvent, SavedPort,
    Scope, ShownTrigger, Subscription, TriggerPort,
};
use serde::Serialize;

use crate::core::document::Document;
use crate::core::status_log::{Severity, StatusMessage};
use crate::core::worker_record::ExecStatus;
use crate::driver::listed::Listed;
use crate::driver::locator;
use crate::gui::app::App;
use crate::gui::graph_ctx::ghost_port::PortLabel;
use crate::gui::pane::graph_ui::wid;

/// The characters of a widget's text a report keeps: a scroll area's text is all its rows.
pub const TEXT_CUT: usize = 120;
/// The nodes a [`State`] lists, over all its graphs: a detailed report of this many is about 10,000
/// tokens, well inside what an agent's client takes in one answer.
pub const NODE_LIMIT: usize = 100;
/// The wires a [`State`] lists, over all its graphs: three for each listed node.
pub const WIRE_LIMIT: usize = 300;
/// The characters of a constant's value a [`State`] keeps: a text constant can be a whole file.
pub const CONST_CUT: usize = 500;
/// What a report and a locator call a node's own trigger, the arrow on its header row, which the
/// canvas shows with no name.
pub const OWN_TRIGGER: &str = "trigger";

/// How much a [`State`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// Each graph's nodes by name and where they are, its selection, the focus, the notes and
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
    /// What the window says at its lower left, the latest last.
    pub notes: Vec<Note>,
    /// The warnings and errors logged since the last report.
    pub log: Vec<String>,
    pub can_undo: bool,
}

/// A message the window shows, by its severity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Note {
    /// It stands until a success of its kind, or a person, takes it down.
    Error(String),
    /// It leaves by itself.
    Warning(String),
}

/// One graph of the document.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GraphSummary {
    /// `Main`, or the compound's name.
    pub name: String,
    /// Whether the window's commands act on this graph.
    pub active: bool,
    /// The nodes whose name holds the report's filter, by name.
    pub nodes: Listed<NodeSummary>,
    /// The selected nodes, ghost nodes included.
    pub selection: Listed<String>,
    /// The count of selected wire ties, which have no name.
    pub ties_selected: usize,
    /// The nodes the graph keeps and cannot hold, with what they were.
    pub ghost_nodes: Listed<GhostNodeSummary>,
    /// The wiring the graph keeps and cannot hold with a listed node's name at either end, each as
    /// `<node>.<output> -> <node>.<input>`, `const <value> -> <node>.<input>` or
    /// `<node>.<event> => <node>`, a port no declaration gives by its saved name or number. An
    /// event wire into an `Outputs` node ends in `.<event>`, the interface event it passes on.
    pub ghosts: Listed<String>,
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
    /// A node before it failed, or one identical to it.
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
    pub wires: Listed<String>,
    /// Every event wire with a listed node's name at either end, `<node>.<event> => <node>`, or
    /// `<node>.<event> => <node>.<event>` into an `Outputs` node.
    pub event_wires: Listed<String>,
    pub pan: Vec2,
    pub zoom: f32,
}

/// One visible interactive widget, as [`ShownFrame::inspect`] lists it.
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
    /// `app` as its last frame shows it in `frame`, keeping the nodes whose name contains `nodes`,
    /// its log for the driver to fill.
    pub(crate) fn of(
        app: &App,
        frame: ShownFrame<'_>,
        detail: Detail,
        nodes: Option<&str>,
    ) -> Self {
        let open = app.open_document();
        let document = open.document();
        let mut widgets = Vec::new();
        frame.inspect(&mut widgets);
        let report = Report {
            app,
            frame,
            document,
            detailed: detail == Detail::Detailed,
            nodes,
        };
        let mut room = Room::default();
        // Ahead of the others, so it is the last to be cut.
        let mut active = Some(report.graph(document.workspace().active(), &mut room));
        Self {
            document: open.path().map(|path| path.display().to_string()),
            dirty: open.is_dirty(),
            graphs: document
                .graphs
                .graphs()
                .map(|(graph, _)| {
                    if graph == document.workspace().active() {
                        active.take().expect("the set holds each graph once")
                    } else {
                        report.graph(graph, &mut room)
                    }
                })
                .collect(),
            focus: frame.focused().map(|id| {
                widgets
                    .iter()
                    .find(|widget| widget.id == id && !widget.text.is_empty())
                    .map_or_else(
                        || format!("{id:?}"),
                        |widget| cut(widget.text.clone(), TEXT_CUT),
                    )
            }),
            notes: app.status().standing().map(Note::from).collect(),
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

impl From<StatusMessage<'_>> for Note {
    fn from(message: StatusMessage<'_>) -> Self {
        let line = message.line.to_owned();
        match message.severity {
            Severity::Error => Self::Error(line),
            Severity::Warning => Self::Warning(line),
        }
    }
}

impl NodeRun {
    /// `status` of a node `decl` declares, its func the one that ran.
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
                    .map(|&port| {
                        let input = decl.ports().input(port);
                        input
                            .expect("a run misses inputs its func declares")
                            .name
                            .clone()
                    })
                    .collect(),
            },
            ExecStatus::Errored(message) => Self::Failed {
                message: message.clone(),
            },
            ExecStatus::Skipped(_) => Self::Skipped,
        }
    }
}

/// The places a report has left, by kind, so a long list of one starves no other.
#[derive(Debug)]
struct Room {
    nodes: usize,
    ghost_nodes: usize,
    selection: usize,
    wires: usize,
    event_wires: usize,
    ghosts: usize,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            nodes: NODE_LIMIT,
            ghost_nodes: NODE_LIMIT,
            selection: NODE_LIMIT,
            wires: WIRE_LIMIT,
            event_wires: WIRE_LIMIT,
            ghosts: WIRE_LIMIT,
        }
    }
}

/// What one [`State`] reads, shared by each graph it reports.
#[derive(Debug)]
struct Report<'a> {
    app: &'a App,
    frame: ShownFrame<'a>,
    document: &'a Document,
    detailed: bool,
    nodes: Option<&'a str>,
}

impl Report<'_> {
    fn graph(&self, id: GraphId, room: &mut Room) -> GraphSummary {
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
        let names = GraphNames::of(document, app.library(), id);
        let listed = |node_id| nodes.is_none_or(|part| names.node(node_id).contains(part));
        // By name, then id, as a reader looks a node up by its name.
        let mut matching: Vec<_> = graph.iter().filter(|node| listed(node.node_id)).collect();
        let by_name = |node: &NodeRef<'_>| (names.node(node.node_id), node.node_id);
        matching.sort_unstable_by(|a, b| by_name(a).cmp(&by_name(b)));
        let selection: Vec<String> = view
            .selected
            .iter()
            .filter_map(|item| item.node())
            .map(|node_id| names.node(node_id).to_owned())
            .collect();
        let ghost_nodes: Vec<GhostNodeSummary> = graph
            .ghost_nodes()
            .filter(|&(node_id, _)| listed(node_id))
            .map(|(node_id, ghost)| GhostNodeSummary {
                name: names.node(node_id).to_owned(),
                screen: self.screen(id, node_id),
                reason: ghost.reason.to_string(),
                was: ghost.saved.as_ref().map(|saved| saved.name.clone()),
            })
            .collect();
        GraphSummary {
            name: document.graph_name(id).to_owned(),
            active: document.workspace().active() == id,
            nodes: Listed::first(
                matching.into_iter().map(|node| {
                    let decl = scope.decl(&node);
                    NodeSummary {
                        name: names.node(node.node_id).to_owned(),
                        func: decl.name().to_string(),
                        screen: self.screen(id, node.node_id),
                        details: detailed.then(|| NodeDetails {
                            id: node.node_id.to_string(),
                            inputs: decl
                                .inputs()
                                .iter()
                                .map(|input| PortSummary {
                                    name: input.name.clone(),
                                    binding: names.binding(InputPort::new(node.node_id, input.id)),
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
                            run: self.run(id, node.node_id, decl),
                        }),
                    }
                }),
                &mut room.nodes,
            ),
            selection: Listed::first(selection, &mut room.selection),
            ties_selected: view
                .selected
                .iter()
                .filter(|item| item.node().is_none())
                .count(),
            ghost_nodes: Listed::first(ghost_nodes, &mut room.ghost_nodes),
            ghosts: Listed::first(names.ghosts(listed), &mut room.ghosts),
            details: detailed.then(|| GraphDetails {
                wires: Listed::first(names.wires(listed), &mut room.wires),
                event_wires: Listed::first(names.event_wires(listed), &mut room.event_wires),
                pan: view.viewport.pan,
                zoom: view.viewport.zoom,
            }),
        }
    }

    /// The visible rect of a node's body.
    fn screen(&self, graph: GraphId, node_id: NodeId) -> Option<[f32; 4]> {
        locator::visible(self.frame.response_for(wid::body(graph, node_id)).rect).map(rect)
    }

    fn run(&self, graph: GraphId, node_id: NodeId, decl: NodeDecl<'_>) -> NodeRun {
        let Some(&path) = self.document.through(graph) else {
            return NodeRun::NotRun;
        };
        let id = ProgramId::of(path, node_id);
        let record = self.app.worker_record();
        let run = record.view(self.document, self.app.library(), id, decl);
        NodeRun::of(run.status(), decl)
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

impl From<&InspectedWidget> for UiWidget {
    fn from(widget: &InspectedWidget) -> Self {
        Self {
            text: widget.text.chars().take(TEXT_CUT).collect(),
            text_len: widget.text.chars().count(),
            rect: rect(widget.rect),
            clicks: widget.sense.contains(Sense::CLICK),
            drags: widget.sense.contains(Sense::DRAG),
            focusable: widget.focusable,
            disabled: widget.disabled,
        }
    }
}

/// `text` whole up to `limit` characters, else its first `limit` and `… (<count> characters)`.
fn cut(text: String, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        None => text,
        Some((end, _)) => format!("{}… ({} characters)", &text[..end], text.chars().count()),
    }
}

/// `const <value>`, the value cut at [`CONST_CUT`] characters.
fn const_text(value: &ConstValue) -> String {
    format!("const {}", cut(format!("{value:?}"), CONST_CUT))
}

const fn rect(rect: Rect) -> [f32; 4] {
    [rect.min.x, rect.min.y, rect.size.w, rect.size.h]
}

/// What a graph holds as a report and a locator name it: each by what the editor shows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GraphNames<'a> {
    document: &'a Document,
    library: &'a Library,
    id: GraphId,
    graph: &'a Graph,
    scope: Scope<'a>,
}

impl<'a> GraphNames<'a> {
    pub(crate) fn of(document: &'a Document, library: &'a Library, id: GraphId) -> Self {
        Self {
            document,
            library,
            id,
            graph: document.graphs.graph(id),
            scope: document.graphs.scope(library, id),
        }
    }

    /// A node or a ghost node the graph holds.
    fn node(self, node_id: NodeId) -> &'a str {
        let name = self.document.node_name(self.library, self.id, node_id);
        name.expect("what a graph names it holds as a node or a ghost node")
    }

    /// Each node the graph shows a card of: the nodes in its order, then the ghost nodes.
    pub(crate) fn cards(self) -> impl Iterator<Item = (NodeId, &'a str)> {
        let nodes = self.graph.iter().map(|node| node.node_id);
        let ghosts = self.graph.ghost_nodes().map(|(node_id, _)| node_id);
        nodes
            .chain(ghosts)
            .map(move |node_id| (node_id, self.node(node_id)))
    }

    /// `<node>.<input>`, `saved` being the port a ghost on it holds.
    fn input(self, port: InputPort, saved: Option<&SavedPort>) -> String {
        let shown = self.graph.shown_input(self.scope, port, saved);
        let label = PortLabel::of(shown.map(|shown| shown.name), port.port);
        format!("{}.{label}", self.node(port.node_id))
    }

    /// [`Self::input`] for an output.
    fn output(self, port: OutputPort, saved: Option<&SavedPort>) -> String {
        let shown = self.graph.shown_output(self.scope, port, saved);
        let label = PortLabel::of(shown.map(|shown| shown.name), port.port);
        format!("{}.{label}", self.node(port.node_id))
    }

    /// Where a subscription lands: a node's own trigger by the node alone, an `Outputs` node's as
    /// `<node>.<event>`.
    fn trigger(self, port: TriggerPort, saved: Option<&SavedEvent>) -> String {
        let node = self.node(port.node_id);
        let label = match self.graph.shown_trigger(self.scope, port, saved) {
            Some(ShownTrigger::Own) => return node.to_owned(),
            Some(ShownTrigger::Event(name)) => PortLabel::Named(name),
            None => PortLabel::Numbered(port.trigger),
        };
        format!("{node}.{label}")
    }

    /// `<node>.<event> => <trigger>`, `ghost` being what the graph keeps of it as a ghost.
    fn event_wire(self, subscription: Subscription, ghost: Option<&GhostSubscription>) -> String {
        let Subscription { event, trigger } = subscription;
        let saved = ghost.and_then(|ghost| ghost.event.as_ref());
        let shown = self.graph.shown_event(self.scope, event, saved);
        format!(
            "{}.{} => {}",
            self.node(event.node_id),
            PortLabel::of(shown, event.event),
            self.trigger(trigger, ghost.and_then(|ghost| ghost.trigger.as_ref()))
        )
    }

    fn binding(self, input: InputPort) -> Option<String> {
        let binding = self.graph.wiring().binding(input)?;
        Some(match binding {
            Binding::Wire(output) => format!("wire from {}", self.output(*output, None)),
            Binding::Const(value) => const_text(value),
        })
    }

    /// The wires with a node `listed` keeps at either end, sorted by their text, as a reader reads
    /// them by name.
    fn wires(self, listed: impl Fn(NodeId) -> bool) -> Vec<String> {
        let bindings = self.graph.wiring().bindings();
        let mut wires: Vec<String> = bindings
            .filter_map(|(input, binding)| match binding {
                Binding::Wire(output) => Some((*output, input)),
                Binding::Const(_) => None,
            })
            .filter(|(output, input)| listed(output.node_id) || listed(input.node_id))
            .map(|(output, input)| {
                let (from, to) = (self.output(output, None), self.input(input, None));
                format!("{from} -> {to}")
            })
            .collect();
        wires.sort_unstable();
        wires
    }

    /// [`Self::wires`] for the event wires.
    fn event_wires(self, listed: impl Fn(NodeId) -> bool) -> Vec<String> {
        let subscriptions = self.graph.wiring().subscriptions();
        let mut wires: Vec<String> = subscriptions
            .filter(|subscription| subscription.touches(&listed))
            .map(|subscription| self.event_wire(subscription, None))
            .collect();
        wires.sort_unstable();
        wires
    }

    /// [`Self::wires`] for the ghosts: the ghost wires, constants and subscriptions.
    fn ghosts(self, listed: impl Fn(NodeId) -> bool) -> Vec<String> {
        let wiring = self.graph.ghost_wiring();
        let bindings = wiring
            .bindings()
            .filter(|&(input, ghost)| ghost.touches(input, &listed));
        let mut ghosts: Vec<String> = bindings
            .map(|(input, ghost)| {
                let from = match &ghost.source {
                    GhostSource::Wire { output, saved } => self.output(*output, saved.as_ref()),
                    GhostSource::Const(value) => const_text(value),
                };
                format!("{from} -> {}", self.input(input, ghost.input.as_ref()))
            })
            .collect();
        let subscriptions = wiring
            .subscriptions()
            .filter(|(subscription, _)| subscription.touches(&listed));
        ghosts.extend(
            subscriptions.map(|(subscription, ghost)| self.event_wire(subscription, Some(ghost))),
        );
        ghosts.sort_unstable();
        ghosts
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{GraphId, NodeDecl, PortId};

    use crate::core::document::Document;
    use crate::core::document::internals::{DocumentFixture, insert_compound};
    use crate::core::runtime_library::RuntimeLibrary;
    use crate::core::status_log::{StatusFamily, StatusLog};
    use crate::core::worker_record::{ExecStatus, SkipCause};
    use crate::driver::state::{GraphNames, NodeRun, Note, cut};

    /// A text up to the limit stays whole, and a longer one says how long it is; a character of
    /// several bytes counts as one.
    #[test]
    fn a_long_text_is_cut_and_says_its_length() {
        for character in ["a", "é"] {
            assert_eq!(cut(character.repeat(120), 120), character.repeat(120));
            assert_eq!(
                cut(character.repeat(200), 120),
                format!("{}… (200 characters)", character.repeat(120))
            );
        }
    }

    /// The wires come sorted, whatever the graph's order; a filter keeps those with a listed
    /// node at either end.
    #[test]
    fn the_wires_are_sorted_and_filtered_by_either_end() {
        let fixture = DocumentFixture::sample();
        let names = GraphNames::of(&fixture.document, &fixture.library, GraphId::Main);
        // The sample wires get_a and get_b into sum, sum and get_b into mult, and mult into Print.
        assert_eq!(
            names.wires(|_| true),
            [
                "get_a.out0 -> sum.in0",
                "get_b.out0 -> mult.in1",
                "get_b.out0 -> sum.in1",
                "mult.out0 -> Print.in0",
                "sum.out0 -> mult.in0",
            ]
        );
        assert_eq!(
            names.wires(|node_id| names.node(node_id) == "sum"),
            [
                "get_a.out0 -> sum.in0",
                "get_b.out0 -> sum.in1",
                "sum.out0 -> mult.in0",
            ]
        );
    }

    /// A warning after a failed save hides nothing: both stand, each by its severity, the latest last.
    #[test]
    fn every_note_that_stands_is_reported() {
        let mut log = StatusLog::default();
        log.error(StatusFamily::Document, "save failed".to_owned());
        log.warn(StatusFamily::Edit, "refused".to_owned());
        let notes: Vec<_> = log.standing().map(Note::from).collect();
        assert_eq!(
            notes,
            [
                Note::Error("save failed".to_owned()),
                Note::Warning("refused".to_owned()),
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
                ExecStatus::MissingInputs(vec![PortId::new(1)]),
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
            (ExecStatus::Skipped(SkipCause::Upstream), NodeRun::Skipped),
            (ExecStatus::Skipped(SkipCause::Twin), NodeRun::Skipped),
        ] {
            assert_eq!(NodeRun::of(&status, NodeDecl::Func(func)), reported);
        }
    }

    /// A subscription's end reads as its node's title on the node's own trigger, with the event's
    /// name on an `Outputs` node's, whose id 1 is an interface event's, by the name its ghost saved
    /// on one the interface lost, and with the number where nothing names it.
    #[test]
    fn a_trigger_reads_as_its_node_or_with_its_id() {
        use scenarium::internals::stub_func;
        use scenarium::{
            Compound, CompoundId, EventDecl, EventPorts, FuncId, Interface, Library, Node, NodeId,
            Numbered, SavedEvent, TriggerPort,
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
        let mut document = Document::default();
        insert_compound(&mut document, id, compound);
        let names = GraphNames::of(&document, &library, GraphId::Compound(id));
        let name = |trigger| names.trigger(trigger, None);
        assert_eq!(name(TriggerPort::from(sink)), "probe");
        assert_eq!(name(TriggerPort::new(sink, PortId::new(7))), "probe.#7");
        let outer = |id| name(TriggerPort::new(outputs, PortId::new(id)));
        assert_eq!(outer(1), "Outputs.done");
        assert_eq!(outer(2), "Outputs.#2");
        let saved = SavedEvent {
            name: "lost".to_owned(),
        };
        let lost = TriggerPort::new(outputs, PortId::new(2));
        assert_eq!(names.trigger(lost, Some(&saved)), "Outputs.lost");
    }
}
