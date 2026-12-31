use glam::Vec2;
use palantir::DockOperation;
use scenarium::{
    Binding, Boundary, Compound, CompoundId, ConstValue, GhostBinding, GraphId, InputPort,
    InputState, Interface, Node, NodeId, PortId, RunKind, WorkerActivity,
};

use crate::core::document::compound_side::ReadOnly;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::view_target::ViewTarget;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::io::document::file_jobs::{JobKind, JobStatus};
use crate::gui::app::session::test_internals::SessionHarness;
use crate::gui::command::pane_kind::PaneKind;
use crate::gui::command::{Availability, Command, CommandScope};
use crate::gui::frame::app_command::{AppCommand, FileCommand};
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::sheet::Sheet;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas;

/// A command's place in the enum, a pane's once a kind. Exhaustive, so a new command does not
/// compile until it has a place, which the test below holds [`Command::ALL`] to.
const fn ordinal(command: Command) -> usize {
    match command {
        Command::NewDocument => 0,
        Command::OpenDocument => 1,
        Command::SaveDocument => 2,
        Command::SaveDocumentAs => 3,
        Command::PackResources => 4,
        Command::CancelJob => 5,
        Command::Quit => 6,
        Command::Undo => 7,
        Command::Redo => 8,
        Command::Cut => 9,
        Command::Copy => 10,
        Command::Paste => 11,
        Command::Duplicate => 12,
        Command::DuplicateWithWires => 13,
        Command::Delete => 14,
        Command::SelectAll => 15,
        Command::Rename => 16,
        Command::ZoomIn => 17,
        Command::ZoomOut => 18,
        Command::ZoomToActual => 19,
        Command::ZoomToFit => 20,
        Command::ZoomToSelection => 21,
        Command::ShowPane(PaneKind::Viewer) => 22,
        Command::ShowPane(PaneKind::Inspector) => 23,
        Command::ShowSheet(Sheet::Preferences) => 24,
        Command::ShowSheet(Sheet::Keyboard) => 25,
        Command::CloseTab => 26,
        Command::FillWindow => 27,
        Command::CopyViewImage => 28,
        Command::SaveViewImage => 29,
        Command::Run => 30,
        Command::CancelRun => 31,
        Command::RunToSelection => 32,
        Command::ViewSelection => 33,
        Command::ToggleEvents => 34,
        Command::ToggleRunOnChange => 35,
        Command::AddNode => 36,
        Command::ReplaceNode => 37,
        Command::OpenCompound => 38,
        Command::CollapseToCompound => 39,
        Command::ExpandCompound => 40,
        Command::MakeUnique => 41,
        Command::MakeLocal => 42,
        Command::ToggleLock => 43,
        Command::ExportCompound => 44,
        Command::SelectGhosts => 45,
        Command::RemoveGhosts => 46,
        Command::RemoveUnusedCompounds => 47,
    }
}

/// `ALL` holds every command once, in the enum's order: the last ordinal is its last index.
#[test]
fn all_lists_every_command_in_order() {
    for (idx, command) in Command::ALL.into_iter().enumerate() {
        assert_eq!(ordinal(command), idx, "{command:?}");
    }
    assert_eq!(
        Command::ALL.len(),
        ordinal(Command::RemoveUnusedCompounds) + 1
    );
}

/// No two commands share a chord, Backspace, Delete's second key, included.
#[test]
fn no_two_commands_share_a_chord() {
    let mut seen: Vec<String> = vec!["Backspace".to_owned()];
    for command in Command::ALL {
        let Some(keys) = command.keys() else {
            continue;
        };
        let label = format!("{keys:?}");
        assert!(!seen.contains(&label), "{command:?} repeats {label}");
        seen.push(label);
    }
    // File 5, the history 2, the selection's 7, the camera 5, Preferences, Close Tab, Run, Show in
    // Viewer and Add Node 5, Fill the
    // Window and Backspace.
    assert_eq!(seen.len(), 5 + 2 + 7 + 5 + 5 + 2);
}

fn nodes(h: &SessionHarness) -> Vec<NodeId> {
    h.session
        .open
        .document()
        .graphs
        .main()
        .iter()
        .map(|node| node.node_id)
        .collect()
}

fn select(h: &mut SessionHarness, node_id: NodeId) {
    h.apply(GraphIntent::SetSelection {
        to: [ItemId::Node(node_id)].into(),
    });
}

fn availability(h: &SessionHarness, command: Command) -> Availability {
    availability_during(h, command, None)
}

/// [`availability`] while the shell's file job stands at `job`.
fn availability_during(
    h: &SessionHarness,
    command: Command,
    job: Option<JobStatus>,
) -> Availability {
    let app = AppCtx::new(
        &h.theme,
        &h.library,
        &h.worker_record,
        &h.previews,
        &h.shared,
        h.preferences.run_mode,
        job,
    );
    let doc = DocCtx::new(app, &h.session.open);
    command.availability(GraphCtx::of(doc, doc.active()))
}

/// A chord of the graph's scope waits for a pane that shows the active graph: with a viewer
/// in front of it, Delete removes nothing, and a chord of the window's scope still fires.
#[test]
fn a_graph_chord_waits_for_a_pane_that_shows_the_graph() {
    assert_eq!(Command::Delete.spec().scope, CommandScope::GraphEdit);
    assert_eq!(Command::SaveDocument.spec().scope, CommandScope::Window);
    let mut h = SessionHarness::new(DocumentFixture::probes(2));
    let before = nodes(&h);
    select(&mut h, before[0]);
    h.requests
        .document
        .navigate(Navigation::Arrange(DockOperation::OpenTab {
            tab: TabRef::Viewer(ViewTarget::Active),
        }));
    h.drain();
    h.prime(2);

    h.ui.key(Command::Delete.chord_keys());
    assert!(h.frame().is_empty());
    assert_eq!(nodes(&h), before, "nobody is looking at the graph");

    h.ui.key(Command::SaveDocument.chord_keys());
    let commands = h.frame();
    assert!(
        matches!(commands[..], [AppCommand::File(FileCommand::Save)]),
        "{commands:?}"
    );

    h.requests
        .document
        .navigate(Navigation::Arrange(DockOperation::ActivateTab {
            tab: TabRef::Graph(GraphId::Main),
        }));
    h.drain();
    h.prime(2);
    h.ui.key(Command::Delete.chord_keys());
    h.frame();
    assert_eq!(nodes(&h), before[1..], "the selected node went");
}

/// Select All takes every node; Cut removes the selection and leaves it on the clipboard, which
/// Paste then puts back as a new node.
#[test]
fn select_all_cut_and_paste() {
    let mut h = SessionHarness::new(DocumentFixture::probes(3));
    let before = nodes(&h);
    h.prime(2);

    h.ui.key(Command::SelectAll.chord_keys());
    h.frame();
    let selected = &h.session.open.document().main_view.selected;
    let all = before.iter().copied().map(ItemId::Node).collect();
    assert_eq!(*selected, all);

    select(&mut h, before[1]);
    h.prime(1);
    h.ui.key(Command::Cut.chord_keys());
    h.frame();
    assert_eq!(nodes(&h), [before[0], before[2]], "the cut node went");

    h.ui.key(Command::Paste.chord_keys());
    h.frame();
    let after = nodes(&h);
    assert_eq!(after.len(), 3, "the clip came back");
    assert!(!after.contains(&before[1]), "under an id of its own");

    // Twice over the canvas, the second 60 px right and 40 up: the camera is at zoom 1.
    let canvas = h.ui.rect(canvas::outer_wid(GraphId::Main)).unwrap();
    let mut paste_at = |at: Vec2| {
        let held = nodes(&h);
        h.ui.hover(at);
        h.ui.key(Command::Paste.chord_keys());
        h.frame();
        let new = nodes(&h).into_iter().find(|id| !held.contains(id)).unwrap();
        h.session
            .open
            .document()
            .main_view
            .pos(ItemId::Node(new))
            .unwrap()
    };
    let first = paste_at(canvas.min + Vec2::new(200.0, 300.0));
    let second = paste_at(canvas.min + Vec2::new(260.0, 260.0));
    assert_eq!(second - first, Vec2::new(60.0, -40.0), "at the pointer");
}

/// A pane's row is checked while its tab is open, and Close Tab closes the focused group's
/// visible tab, the pinned main graph's excepted.
#[test]
fn a_pane_shows_checked_and_close_tab_closes_it() {
    let mut h = SessionHarness::new(DocumentFixture::probes(1));
    let inspector = Command::ShowPane(PaneKind::Inspector);
    h.prime(2);
    assert_eq!(availability(&h, inspector), Availability::Available);
    assert_eq!(
        availability(&h, Command::CloseTab),
        Availability::Unavailable,
        "the main graph's tab is pinned"
    );

    h.requests
        .document
        .navigate(Navigation::Arrange(DockOperation::OpenTab {
            tab: TabRef::Viewer(ViewTarget::Active),
        }));
    h.drain();
    h.frame();
    let tabs = |h: &SessionHarness| -> Vec<TabRef> {
        h.session
            .open
            .document()
            .workspace()
            .layout()
            .all_tabs()
            .collect()
    };
    assert!(tabs(&h).contains(&TabRef::Viewer(ViewTarget::Active)));
    assert_eq!(
        availability(&h, Command::ShowPane(PaneKind::Viewer)),
        Availability::On
    );

    h.ui.key(Command::CloseTab.chord_keys());
    h.frame();
    assert_eq!(tabs(&h), [TabRef::Graph(GraphId::Main)]);
}

/// A locked or followed compound offers no command that writes its graph; Copy, and a Delete with
/// a tie selected, which is view data, stay.
#[test]
fn a_read_only_compound_offers_no_command_that_writes_it() {
    let [held, leaf] = [1, 2].map(CompoundId::from_u128);
    let tie = TieId::from_u128(3);
    let mut fixture = DocumentFixture::default();
    insert_compound(
        &mut fixture.document,
        leaf,
        Compound::new("Leaf", Interface::default()),
    );
    let mut compound = Compound::new("Held", Interface::default());
    let picked = compound.graph.add(Node::instance(leaf));
    compound.graph.add(Node::instance(leaf));
    let plain = compound.graph.add(fixture.plain_node());
    let ghost = GhostBinding::from(Binding::Const(ConstValue::Int(5)));
    compound.graph.set_input_state(
        InputPort::new(plain, PortId::new(2)),
        InputState::Ghost(ghost),
    );
    insert_compound(&mut fixture.document, held, compound);
    let graph = GraphId::Compound(held);
    let mut h = SessionHarness::new(fixture.with_tab(TabRef::Graph(graph)));
    h.session.open.document_mut().activate(graph);
    // Not in a document a save takes, as no wire runs through it: what a command offers reads the
    // selection alone.
    let lone_tie = Tie {
        pos: Vec2::ZERO,
        angle: TieAngle::Auto,
    };
    let writes: Vec<Command> = Command::ALL
        .into_iter()
        .filter(|command| command.spec().scope == CommandScope::GraphEdit)
        .collect();
    assert_eq!(
        writes,
        [
            Command::Cut,
            Command::Paste,
            Command::Duplicate,
            Command::DuplicateWithWires,
            Command::Delete,
            Command::Rename,
            Command::AddNode,
            Command::ReplaceNode,
            Command::CollapseToCompound,
            Command::ExpandCompound,
            Command::MakeUnique,
            Command::RemoveGhosts,
        ]
    );
    for why in [None, Some(ReadOnly::Locked), Some(ReadOnly::Follows)] {
        let side = h.session.open.document_mut().sides.get_mut(&held).unwrap();
        side.marks.locked = why == Some(ReadOnly::Locked);
        side.marks.follows = why == Some(ReadOnly::Follows);
        side.view.selected = [ItemId::Node(picked)].into();
        let offered = if why.is_none() {
            Availability::Available
        } else {
            Availability::Unavailable
        };
        for &command in &writes {
            assert_eq!(availability(&h, command), offered, "{command:?} {why:?}");
        }
        assert_eq!(availability(&h, Command::Copy), Availability::Available);
        let side = h.session.open.document_mut().sides.get_mut(&held).unwrap();
        side.view.ties.insert(tie, lone_tie);
        side.view.selected = [ItemId::Node(picked), ItemId::Tie(tie)].into();
        assert_eq!(
            availability(&h, Command::Delete),
            Availability::Available,
            "a tie goes: {why:?}"
        );
        assert_eq!(availability(&h, Command::Cut), offered);
    }
}

/// Export Compound writes a file, so it waits while another file job runs, as a save does; with no
/// compound to export it is not offered at all.
#[test]
fn an_export_waits_for_the_file_job() {
    let held = CompoundId::from_u128(1);
    let mut fixture = DocumentFixture::default();
    insert_compound(
        &mut fixture.document,
        held,
        Compound::new("Held", Interface::default()),
    );
    let graph = GraphId::Compound(held);
    let mut h = SessionHarness::new(fixture.with_tab(TabRef::Graph(graph)));
    h.session.open.document_mut().activate(graph);
    let packing = JobStatus {
        kind: JobKind::Pack,
        done: 1,
        count: 3,
    };
    let export = Command::ExportCompound;
    for (job, expected) in [
        (None, Availability::Available),
        (Some(packing), Availability::Unavailable),
    ] {
        assert_eq!(availability_during(&h, export, job), expected);
    }
    h.session.open.document_mut().activate(GraphId::Main);
    assert_eq!(availability(&h, export), Availability::Unavailable);
}

/// Cut removes what its clip took and no more: a selected ghost node, which a copy skips, stays.
#[test]
fn a_cut_leaves_the_ghost_node_it_did_not_copy() {
    let mut fixture = DocumentFixture::default();
    let live = fixture.node_at(Vec2::ZERO);
    let ghost = fixture.ghost_node_at(Vec2::new(300.0, 0.0));
    let mut h = SessionHarness::new(fixture);
    h.apply(GraphIntent::SetSelection {
        to: [live, ghost].map(ItemId::Node).into(),
    });
    h.prime(2);
    h.ui.key(Command::Cut.chord_keys());
    h.frame();
    let main = h.session.open.document().graphs.main();
    assert!(main.find(live).is_none());
    assert!(main.ghost_node(ghost).is_some());
}

/// A copy skips the boundary nodes, so a selection of one offers no command that copies; Delete
/// takes one of two `Inputs` nodes and not the last.
#[test]
fn a_boundary_node_alone_is_not_offered_to_copy() {
    let held = CompoundId::from_u128(1);
    for inputs_count in [1, 2] {
        let mut fixture = DocumentFixture::default();
        let mut compound = Compound::new("Held", Interface::default());
        if inputs_count == 2 {
            compound.graph.add(Node::from(Boundary::Inputs));
        }
        let inputs = compound.graph.inputs_node();
        insert_compound(&mut fixture.document, held, compound);
        let graph = GraphId::Compound(held);
        let mut h = SessionHarness::new(fixture.with_tab(TabRef::Graph(graph)));
        let document = h.session.open.document_mut();
        document.activate(graph);
        document.sides.get_mut(&held).unwrap().view.selected = [ItemId::Node(inputs)].into();
        for command in [
            Command::Cut,
            Command::Copy,
            Command::Duplicate,
            Command::DuplicateWithWires,
            Command::CollapseToCompound,
        ] {
            let offered = availability(&h, command);
            assert_eq!(offered, Availability::Unavailable, "{command:?}");
        }
        let expected = Availability::when(inputs_count == 2);
        assert_eq!(availability(&h, Command::Delete), expected);
    }
}

/// Run is there beside a run nobody asked for, which it takes the place of; Cancel Run for any run,
/// and the event loop reads as on by the worker's word.
#[test]
fn run_and_its_cancel_follow_who_asked() {
    use Availability::{Available, On, Unavailable};

    let mut h = SessionHarness::new(DocumentFixture::probes(1));
    let commands = [Command::Run, Command::CancelRun, Command::ToggleEvents];
    for (run, event_loop, expected) in [
        (None, false, [Available, Unavailable, Available]),
        (None, true, [Available, Unavailable, On]),
        (Some(RunKind::Unasked), true, [Available, Available, On]),
        (
            Some(RunKind::Asked),
            false,
            [Unavailable, Available, Available],
        ),
    ] {
        let activity = WorkerActivity { run, event_loop };
        h.worker_record.set_activity(activity);
        let shown = commands.map(|command| availability(&h, command));
        assert_eq!(shown, expected, "{activity:?}");
    }
}
