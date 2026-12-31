use std::collections::BTreeSet;
use std::io;

use glam::Vec2;
use scenarium::{
    Compound, CompoundId, GraphId, InstancePath, Interface, InvokeError, NodeExecStatus,
    NodeStatus, PortId, ProgramId, RunError, RunKind, RunSummary,
};

use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::viewport::Viewport;
use crate::core::status_log::StatusFamily;
use crate::gui::app::session::test_internals::SessionHarness;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::main_window::notes::{are_held, cause_link_wid, close_wid, note_wid};
use crate::gui::pane::graph_ui::{canvas, wid};

/// A run asked for that missed an input links to its node, and one cancelled does not. With a compound's tab in front, a click brings the main
/// graph's to the front, makes that graph active, selects the cause in it and frames its pane.
#[test]
fn the_runs_link_brings_the_main_graph_forward() {
    let mut fixture = DocumentFixture::probes(1);
    let id = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        id,
        Compound::new("inner", Interface::default()),
    );
    let instance = fixture.add_instance(id);
    let cause = fixture.node(0);
    fixture.document.navigate(Navigation::Enter {
        compound: id,
        through: Some(InstancePath::new(&[instance])),
    });
    let mut h = SessionHarness::new(fixture);
    let missing = |cancelled| RunSummary {
        kind: RunKind::Asked,
        cancelled,
        nodes: vec![NodeStatus {
            program_id: ProgramId::from(cause),
            status: Some(NodeExecStatus::MissingInputs {
                ports: vec![PortId::new(1)],
            }),
            ram_bytes: 0,
        }],
        ..RunSummary::default()
    };
    h.complete(missing(true));
    h.prime(2);
    assert!(h.ui.rect(cause_link_wid()).is_none(), "cancelled");
    h.complete(missing(false));
    h.prime(2);
    let document = h.session.open.document();
    assert_eq!(document.workspace().active(), GraphId::Compound(id));
    let shown = |h: &SessionHarness, graph| {
        let layout = h.session.open.document().workspace().layout();
        layout.active_tabs().any(|tab| tab == TabRef::Graph(graph))
    };
    assert!(
        !shown(&h, GraphId::Main),
        "one group, the compound in front"
    );

    h.ui.click(
        h.ui.rect(cause_link_wid())
            .expect("the link shows")
            .center(),
    );
    let commands = h.frame();
    assert!(commands.is_empty(), "{commands:?}");
    assert!(shown(&h, GraphId::Main));
    let document = h.session.open.document();
    assert_eq!(document.workspace().active(), GraphId::Main);
    assert_eq!(
        document.main_view.selected,
        BTreeSet::from([ItemId::Node(cause)])
    );
}

/// The run's link selects the node that failed and moves the camera onto it.
#[test]
fn the_runs_link_selects_and_frames_the_cause() {
    let mut h = SessionHarness::new(DocumentFixture::probes(2));
    let ids: Vec<_> = h
        .session
        .open
        .document()
        .graphs
        .main()
        .iter()
        .map(|node| node.node_id)
        .collect();
    let cause = ids[1];
    h.complete(RunSummary {
        nodes: vec![
            NodeStatus {
                program_id: ProgramId::from(ids[0]),
                status: Some(NodeExecStatus::Executed { elapsed_secs: 0.5 }),
                ram_bytes: 0,
            },
            NodeStatus {
                program_id: ProgramId::from(cause),
                status: Some(NodeExecStatus::Errored {
                    error: RunError::Invoke(InvokeError::external(io::Error::other("boom"))),
                }),
                ram_bytes: 0,
            },
        ],
        ..RunSummary::default()
    });
    h.prime(2);
    h.ui.click(
        h.ui.rect(cause_link_wid())
            .expect("the link shows")
            .center(),
    );
    let before = h.session.open.document().main_view.viewport;
    let commands = h.frame();
    assert!(commands.is_empty(), "{commands:?}");
    h.drain();
    assert_eq!(
        h.session.open.document().main_view.selected,
        BTreeSet::from([ItemId::Node(cause)])
    );

    assert_ne!(
        h.session.open.document().main_view.viewport,
        before,
        "the click framed the selection"
    );
}

/// A cause inside a compound is shown in that compound's pane: the link enters it through the
/// instance the cause ran in, selects the cause there and frames that pane on it.
#[test]
fn the_runs_link_enters_the_compound_of_its_cause() {
    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    let mut compound = Compound::new("inner", Interface::default());
    let inside = compound.graph.add(fixture.plain_node());
    insert_compound(&mut fixture.document, id, compound);
    let instance = fixture.add_instance(id);
    let mut h = SessionHarness::new(fixture);
    let path = InstancePath::new(&[instance]);
    h.complete(RunSummary {
        nodes: vec![NodeStatus {
            program_id: ProgramId::of(path, inside),
            status: Some(NodeExecStatus::Errored {
                error: RunError::Invoke(InvokeError::external(io::Error::other("boom"))),
            }),
            ram_bytes: 0,
        }],
        ..RunSummary::default()
    });
    h.prime(2);
    h.ui.click(
        h.ui.rect(cause_link_wid())
            .expect("the link shows")
            .center(),
    );
    let graph = GraphId::Compound(id);
    let commands = h.frame();
    assert!(commands.is_empty(), "{commands:?}");
    h.drain();
    let document = h.session.open.document();
    assert_eq!(document.workspace().active(), graph);
    assert_eq!(document.sides[&id].through, Some(path));
    assert_eq!(
        document.view(graph).selected,
        BTreeSet::from([ItemId::Node(inside)])
    );

    // The pane was not on screen, so the framing waits for its size and its nodes'.
    for _ in 0..3 {
        h.frame();
        h.drain();
    }
    let pane = h.ui.rect(canvas::outer_wid(graph)).unwrap().size;
    let node = h.ui.rect(wid::body(graph, inside)).unwrap().size;
    let view = h.session.open.document().view(graph);
    let at = view.node_placements[&inside].pos;
    assert_eq!(
        view.viewport,
        Viewport {
            pan: Vec2::new(pane.w, pane.h) * 0.5 - (at + Vec2::new(node.w, node.h) * 0.5),
            zoom: 1.0,
        }
    );
}

/// The latest three stack over the dock from the window's lower left, the last lowest, and an older
/// one waits behind them. The pointer over one holds them; its cross asks for that family's close.
#[test]
fn the_latest_three_stack_at_the_lower_left_and_close_by_their_cross() {
    let mut h = SessionHarness::new(DocumentFixture::default());
    let families = [
        StatusFamily::Document,
        StatusFamily::Preferences,
        StatusFamily::Job,
        StatusFamily::View,
    ];
    for family in families {
        h.status.error(family, format!("{family:?} failed"));
    }
    h.prime(2);
    let [oldest, first, second, last] = families.map(|family| h.ui.rect(note_wid(family)));
    assert_eq!(oldest, None);
    let [first, second, last] = [first, second, last].map(|rect| rect.expect("the note shows"));
    let space = h.theme.space;
    let window = h.ui.window().display().logical_size();
    assert_eq!(last.min.x, space.md);
    assert_eq!(last.max().y, window.h - space.md);
    assert_eq!(second.max().y + space.sm, last.min.y);
    assert_eq!(first.max().y + space.sm, second.min.y);

    assert!(!are_held(h.ui.window(), &h.status));
    h.ui.hover(last.min + Vec2::splat(4.0));
    h.prime(2);
    assert!(are_held(h.ui.window(), &h.status));

    h.ui.click(close_wid(StatusFamily::View));
    let commands = h.frame();
    assert!(
        matches!(commands[..], [AppCommand::CloseNote(StatusFamily::View)]),
        "{commands:?}"
    );
    h.status.clear(StatusFamily::View);
    h.prime(2);
    assert!(h.ui.rect(note_wid(StatusFamily::Document)).is_some());
}
