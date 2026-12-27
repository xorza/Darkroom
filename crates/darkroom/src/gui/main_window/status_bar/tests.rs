use crate::gui::ui_action::test_internals::{self, Harness};
use glam::{UVec2, Vec2};
use palantir::ColorScheme;

use super::*;
use crate::core::document::internals::DocumentFixture;
use crate::core::document::viewport::Viewport;
use crate::core::status_log::StatusMessage;
use crate::gui::app::session::test_internals::SessionHarness;
use crate::gui::pane::graph_ui::wid;
use scenarium::{PortId, ProgramId};

/// The memory clause leads with the process, then what the cache holds; no footprint leaves no
/// clause, even with a populated cache.
#[test]
fn memory_label_leads_with_the_process_then_the_cache() {
    const MEM: u64 = 3 * 1024 * 1024;
    let fields = |process, cache_bytes| {
        MemoryLabel::resolve(process, cache_bytes).map(|label| (label.process, label.cached))
    };
    assert_eq!(fields(MEM, 0), Some((MEM, 0)));
    assert_eq!(fields(MEM, 1024), Some((MEM, 1024)));
    assert_eq!(fields(0, 1024), None);
}

/// The readout reserves each figure's widest value, so the line keeps its width as the memory
/// changes its digit count: 1.0 KiB against 1023.9 MiB.
#[test]
fn the_readout_holds_its_width_as_its_figures_change() {
    let theme = Theme::new(ColorScheme::Dark);
    let mut h = test_internals::harness(UVec2::new(1600, 100));
    let root = WidgetId::from_hash("readout_root");
    let width = |h: &mut Harness, process: u64, cached: u64| {
        h.frame(|ui| {
            Panel::hstack().id(root).size(SizeSpec::HUG).show(ui, |ui| {
                Readout {
                    counts: CountsClause {
                        node_count: 19,
                        selected_count: 1,
                    },
                    ram: Some(MemoryLabel { process, cached }),
                }
                .show(ui, &theme);
            });
        });
        h.rect(root).expect("the readout arranged").size.w
    };
    let cells = |h: &Harness| ["Memory", "Cache"].map(|word| h.rect(cell_wid(word)).unwrap());
    let short = width(&mut h, 1024, 1024);
    let short_cells = cells(&h);
    let long = width(&mut h, 1_073_636_966, 1_073_636_966);
    assert_eq!(short, long);
    // Each cell, and so the hairline that starts it, stands where it stood.
    assert_eq!(short_cells, cells(&h));
}

/// The bare canvas's hints name each gesture's keys, then what it does.
#[test]
fn the_gesture_line_names_each_gestures_keys_and_what_it_does() {
    let line = GestureLine(&[
        CanvasGesture::NewNode,
        CanvasGesture::Breaker(PointerButton::Right),
    ]);
    assert_eq!(
        line.to_string(),
        "double-click Add a node \u{b7} right-drag Cut the wires crossed"
    );
}

/// The graph's line keeps the bar one row tall with or without a memory reading, so a figure
/// landing does not move the dock.
#[test]
fn status_bar_is_recorded_on_an_idle_document_with_or_without_a_reading() {
    let mut h = SessionHarness::new(DocumentFixture::default());
    h.prime(2);
    let without =
        h.ui.rect(wid())
            .expect("status bar records with no reading and an empty cache");

    h.process_memory = 3 * 1024 * 1024;
    h.prime(2);
    let with = h.ui.rect(wid()).expect("status bar records");

    // A row, two body sizes: 2 × 14 = 28 px, on the 4 px grid.
    let theme = Theme::new(ColorScheme::Dark);
    assert_eq!(theme.row_height(), 28.0);
    assert_eq!(without.size.h, theme.row_height(), "no reading");
    assert_eq!(with.size.h, theme.row_height(), "a 3 MiB reading");
    for (rect, what) in [(without, "no reading"), (with, "3 MiB reading")] {
        assert_eq!(rect.size.w, 1200.0, "{what}: the bar spans the window");
    }
}

/// The graph's counts name its nodes, one noun singular, and its selection.
#[test]
fn the_counts_clause_counts_nodes_and_the_selection() {
    let line = |node_count, selected_count| {
        CountsClause {
            node_count,
            selected_count,
        }
        .to_string()
    };
    assert_eq!(line(19, 1), "19 nodes \u{b7} 1 selected");
    assert_eq!(line(1, 0), "1 node \u{b7} 0 selected");
    assert_eq!(line(0, 0), "0 nodes \u{b7} 0 selected");
}

/// The run line leads with the worst of the run and counts the rest, one noun singular.
#[test]
fn the_run_line_leads_with_the_worst_of_the_run() {
    let line = |outcome| RunLine(outcome).to_string();
    let ran = RunOutcome {
        ran_count: 8,
        ..RunOutcome::default()
    };
    assert_eq!(line(ran), "Ran 8 nodes.");
    assert_eq!(line(RunOutcome::default()), "Nothing ran.");
    assert_eq!(
        line(RunOutcome {
            ran_count: 1,
            cached_count: 3,
            ..RunOutcome::default()
        }),
        "Ran 1 node, 3 cached."
    );
    assert_eq!(
        line(RunOutcome {
            failed_count: 1,
            skipped_count: 11,
            ..ran
        }),
        "Run failed: 1 error, 11 skipped."
    );
    assert_eq!(
        line(RunOutcome {
            failed_count: 2,
            ..RunOutcome::default()
        }),
        "Run failed: 2 errors."
    );
    assert_eq!(
        line(RunOutcome {
            missing_count: 1,
            ..ran
        }),
        "Run incomplete: 1 node missing an input."
    );
    // A cancelled run says what its ink says: a failure marks it, a missing input does not.
    for (failed_count, missing_count, text, tone) in [
        (0, 0, "Run cancelled.", RunTone::Plain),
        (1, 0, "Run cancelled: 1 error.", RunTone::Failed),
        (2, 1, "Run cancelled: 2 errors.", RunTone::Failed),
        (0, 1, "Run cancelled.", RunTone::Plain),
    ] {
        let outcome = RunOutcome {
            failed_count,
            missing_count,
            cancelled: true,
            ..ran
        };
        assert_eq!((line(outcome).as_str(), RunTone::of(outcome)), (text, tone));
    }
    for (failed_count, missing_count, tone) in [
        (0, 0, RunTone::Plain),
        (1, 1, RunTone::Failed),
        (0, 1, RunTone::Incomplete),
    ] {
        let outcome = RunOutcome {
            failed_count,
            missing_count,
            ..ran
        };
        assert_eq!(RunTone::of(outcome), tone);
    }
}

/// The Show link stands where the ink marks the run: a missing input links to its node, and no
/// longer once the run was cancelled. With a compound's tab in front, a click brings the main
/// graph's to the front, makes that graph active, selects the cause in it and frames its pane.
#[test]
fn the_run_lines_link_brings_the_main_graph_forward() {
    use scenarium::{
        Compound, CompoundId, InstancePath, Interface, NodeExecStatus, NodeStatus, RunSummary,
    };

    use crate::core::document::internals::insert_compound;
    use crate::core::document::item_id::ItemId;
    use crate::core::document::tab_ref::TabRef;

    let mut fixture = DocumentFixture::probes(1);
    let id = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        id,
        Compound::new("inner", Interface::default()),
    );
    let instance = fixture.add_instance(id);
    let cause = fixture.node(0);
    fixture
        .document
        .enter(id, Some(InstancePath::new(&[instance])));
    let mut h = SessionHarness::new(fixture);
    let missing = |cancelled| RunSummary {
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
    assert_eq!(document.active(), GraphId::Compound(id));
    let shown = |h: &SessionHarness, graph| {
        let layout = &h.session.open.document().layout;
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
    assert!(
        matches!(
            commands[..],
            [AppCommand::Pane {
                graph: GraphId::Main,
                ask: PaneAsk::Frame(ViewFraming::Selection)
            }]
        ),
        "{commands:?}"
    );
    assert!(shown(&h, GraphId::Main));
    let document = h.session.open.document();
    assert_eq!(document.active(), GraphId::Main);
    assert_eq!(
        document.main_view.selected,
        BTreeSet::from([ItemId::Node(cause)])
    );
}

/// The run line's link selects the node that failed and asks the canvas to frame it, and the
/// canvas's next input stage moves the camera onto it.
#[test]
fn the_run_lines_link_selects_and_frames_the_cause() {
    use scenarium::{InvokeError, NodeExecStatus, NodeStatus, RunError, RunSummary};
    use std::io;

    use crate::core::document::item_id::ItemId;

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
    let link = cause_link_wid();
    h.status_message = Some(StatusMessage {
        severity: Severity::Warning,
        line: "the save failed",
    });
    h.prime(2);
    assert!(
        h.ui.rect(link).is_none(),
        "a failed action outranks the run"
    );
    h.status_message = None;
    h.prime(2);
    h.ui.click(h.ui.rect(link).expect("the widget shows").center());
    let commands = h.frame();
    assert!(
        matches!(
            commands[..],
            [AppCommand::Pane {
                graph: GraphId::Main,
                ask: PaneAsk::Frame(ViewFraming::Selection)
            }]
        ),
        "{commands:?}"
    );
    h.drain();
    assert_eq!(
        h.session.open.document().main_view.selected,
        BTreeSet::from([ItemId::Node(cause)])
    );

    let before = h.session.open.document().main_view.viewport;
    h.session
        .ask_pane(GraphId::Main, PaneAsk::Frame(ViewFraming::Selection));
    h.frame();
    h.drain();
    assert_ne!(
        h.session.open.document().main_view.viewport,
        before,
        "the next input stage framed the selection"
    );
}

/// A cause inside a compound is shown in that compound's pane: the link enters it through the
/// instance the cause ran in, selects the cause there and frames that pane on it.
#[test]
fn the_run_lines_link_enters_the_compound_of_its_cause() {
    use scenarium::{
        Compound, CompoundId, InstancePath, Interface, InvokeError, NodeExecStatus, NodeStatus,
        RunError, RunSummary,
    };
    use std::io;

    use crate::core::document::internals::insert_compound;
    use crate::core::document::item_id::ItemId;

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
    assert!(
        matches!(
            commands[..],
            [AppCommand::Pane {
                graph: framed,
                ask: PaneAsk::Frame(ViewFraming::Selection)
            }] if framed == graph
        ),
        "{commands:?}"
    );
    h.drain();
    let document = h.session.open.document();
    assert_eq!(document.active(), graph);
    assert_eq!(document.sides[&id].through, Some(path));
    assert_eq!(
        document.view(graph).selected,
        BTreeSet::from([ItemId::Node(inside)])
    );

    // The pane was not on screen, so the ask waits for its size and its nodes'.
    h.session
        .ask_pane(graph, PaneAsk::Frame(ViewFraming::Selection));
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
