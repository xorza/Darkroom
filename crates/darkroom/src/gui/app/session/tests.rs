use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use common::USize2;
use common::internals::alloc_audit;
use glam::{UVec2, Vec2};
use imaginarium::ColorFormat;
use lens::DisplayStretch;
use palantir::{DockOperation, Key, Locator, Menu, Modifiers, PointerButton, WheelDelta};
use scenarium::{
    Binding, GraphId, InputPort, NodeId, OutputPort, PortId, ProgramId, RunKind, WorkerActivity,
};

use crate::core::document::internals::DocumentFixture;
use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::tie::TieAngle;
use crate::core::document::view_target::ViewTarget;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::open_document::OpenDocument;
use crate::core::preferences::preference_edit::PreferenceEdit;
use crate::core::preview_func;
use crate::core::runtime_host::run_ask::RunAsk;
use crate::core::runtime_host::run_mode::RunMode;
use crate::gui::app::App;
use crate::gui::app::session::Session;
use crate::gui::app::session::internals::Shell;
use crate::gui::app::session::test_internals::SessionHarness;
use crate::gui::command::Command;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::app_command::RunCommand;
use crate::gui::main_window::{dock_panes, run_controls};
use crate::gui::pane::graph_ui::palette;
use crate::gui::pane::graph_ui::wid;
use crate::gui::pane::image_viewer::ImageViewer;
use crate::gui::pane::image_viewer::test_internals::{control_wid, pane_wid};
use crate::gui::state::preview_store;
use crate::gui::state::preview_store::StoredContent;
use crate::gui::ui_action::test_internals::{self, Harness};

/// Frames to settle the scene before the window opens, once the document's run has ended. The
/// caches that grow once — text shaping, palantir's widget tables, the record store's arenas — do
/// it inside these, so what the window sees is steady state.
const SETTLE_FRAMES: u32 = 32;
/// The most real time the document's run may take to end and its work off the frame to land, a
/// bound for a hung worker: both take milliseconds.
const RUN_WAIT: Duration = Duration::from_secs(30);
/// Long enough that a once-every-N-frames allocation lands inside the
/// window rather than after it.
const AUDITED_FRAMES: usize = 64;

/// A whole frame of the app performs no heap operation once the editor has settled: its sweeps
/// and every record pass. Settled means the run the adopted document owes has ended too, with no
/// work off the frame left and no wake waiting, as the driver's `wait_run` holds a run to; the
/// frame that folds a report is not a steady one.
///
/// Strict zero, as every allocation on this path would be the editor's own, and one frame's worth
/// is too small to show in a profile but puts a tail on the frames that trip the allocator.
///
/// The scene is the one the record path is widest over: a graph pane of nodes with const editors,
/// wires run through two ties, one selected and pinned, a preview card holding an image, and the
/// top bar's memory figure, which every frame writes again.
///
/// Each frame is audited on its own rather than summed, so a grow-on-the-Nth-frame allocation, a
/// `Vec` doubling or a map rehash, fails on the frame that performed it.
#[test]
fn a_settled_frame_records_without_allocating() {
    let mut ui = test_internals::harness(UVec2::new(1200, 800));
    let mut app = App::offscreen(ui.assets(), ui.window().waker());
    let library = app.library.cur();
    let func = library.by_name("Brightness / Contrast").unwrap();
    let mut fixture = DocumentFixture::default();
    let nodes: [NodeId; 6] = std::array::from_fn(|_| fixture.add(func));
    let wires = [(0, 1), (1, 2), (0, 3)].map(|(from, to)| {
        fixture.wire(
            OutputPort::new(nodes[from], PortId::new(1)),
            InputPort::new(nodes[to], PortId::new(1)),
        )
    });
    let tie = fixture.tie(Vec2::new(300.0, 120.0), wires);
    fixture.tie(Vec2::new(380.0, 140.0), [wires[0]]);
    let view = &mut fixture.document.main_view;
    view.ties.get_mut(&tie).unwrap().angle = TieAngle::Pinned(30.0);
    view.selected.insert(ItemId::Tie(tie));
    let preview = fixture.add(&preview_func::func());
    fixture.document.validate().unwrap();
    app.adopt_document(OpenDocument::over(fixture.document));
    app.previews.publish(
        ProgramId::from(preview),
        preview_store::test_internals::opaque_image_value(),
        DisplayStretch::Linear,
    );
    app.previews.settle(&mut ui.assets());
    // Each frame asked, as a wake asks one: a frame nothing asked for paints only and records
    // nothing, which would audit nothing.
    let full_frame = |ui: &mut Harness, app: &mut App| {
        ui.request_repaint();
        ui.frame_app(app)
    };
    let deadline = Instant::now() + RUN_WAIT;
    loop {
        full_frame(&mut ui, &mut app);
        if app.runs_are_over() && !app.is_busy() && !ui.has_pending_wake() {
            break;
        }
        assert!(
            ui.wait_for_wake(deadline.saturating_duration_since(Instant::now())),
            "the document's run did not end and settle within {RUN_WAIT:?}"
        );
    }
    assert_eq!(app.runs_asked(), 1, "the adopted document's own");
    for _ in 0..SETTLE_FRAMES {
        full_frame(&mut ui, &mut app);
    }

    for frame in 0..AUDITED_FRAMES {
        let allocations = alloc_audit::allocations(|| {
            full_frame(&mut ui, &mut app);
        });
        assert_eq!(
            allocations, 0,
            "settled frame {frame} performed {allocations} heap operations"
        );
    }
}

/// A frame reads every menu chord, also past the one that fired, so a chord that comes next still
/// wakes the window: with nothing focused, only a watched press asks for a frame.
#[test]
fn a_menu_chord_leaves_the_others_watched() {
    let mut test = SessionHarness::new(DocumentFixture::default());
    test.prime(2);
    test.ui.key(Command::NewDocument.chord_keys());
    assert!(matches!(test.frame()[..], [AppCommand::New]));
    assert!(
        test.ui
            .key_down(Command::Quit.chord_keys())
            .repaint_requested
    );
}

/// A click on a preview card makes it the active preview and shows the viewer that follows it
/// inside the record that read the click, in a sidebar at the graph's right, the graph keeping
/// the focus. Its full-resolution image converts from that frame on, the thumbnail standing in
/// until the texture lands.
#[test]
fn a_viewer_opened_by_click_converts_its_full_image_from_that_same_frame() {
    let mut fixture = DocumentFixture::default();
    let node = ProgramId::from(fixture.add(&preview_func::func()));
    let mut test = SessionHarness::new(fixture);
    test.shell.previews.publish(
        node,
        preview_store::test_internals::opaque_image_value(),
        DisplayStretch::Linear,
    );
    test.shell.previews.settle(&mut test.ui.assets());
    test.prime(2);

    let ready = |test: &SessionHarness| {
        let Some(StoredContent::Image(image)) = test.shell.previews.get(node) else {
            panic!("the landed image is the node's stored content");
        };
        image.is_full_ready()
    };
    assert!(
        !ready(&test),
        "a card-only preview never uploads its full-resolution source"
    );

    test.ui
        .click(wid::preview_image(GraphId::Main, node.node_id()));
    let commands = test.frame();
    let document = test.shell.session.open.document();
    assert_eq!(
        document.workspace().shown_in(ViewTarget::Active),
        Some(node)
    );
    let layout = document.workspace().layout();
    let viewer = layout
        .find_tab(TabRef::Viewer(ViewTarget::Active))
        .expect("the click opened the viewer tab within that same frame");
    let main = layout.find_tab(TabRef::Graph(GraphId::Main)).unwrap();
    assert_ne!(viewer.group, main.group, "in a sidebar of its own");
    assert_eq!(layout.focused(), main.group, "the graph keeps the focus");
    assert!(
        !ready(&test),
        "the conversion runs off the frame, so the click frame draws the \
         thumbnail in its place"
    );
    assert!(commands.is_empty(), "{commands:?}");
    // As `App::update` does after the settle.
    let document = test.shell.session.open.document();
    test.shell.previews.convert_viewed(document);
    test.shell.previews.settle(&mut test.ui.assets());
    assert!(
        ready(&test),
        "the frame that opened the viewer started its conversion"
    );
    assert!(
        test.frame().is_empty(),
        "a viewer whose texture is resident asks for nothing"
    );
}

/// A widget reads every identity it emits out of the live document, so a malformed intent is our
/// own bug and fails loudly in every build.
#[test]
#[should_panic(expected = "a widget built a malformed intent")]
fn a_widget_built_malformed_intent_is_a_bug_not_a_refusal() {
    let mut test = SessionHarness::new(DocumentFixture::default());
    test.shell.apply(GraphIntent::add_node(
        Vec2::ZERO,
        NodeId::nil(),
        DocumentFixture::missing_node(),
    ));
}

/// The exit prompt's signal: content edits flip `dirty`, navigation doesn't.
#[test]
fn dirty_flag_tracks_content_edits_not_navigation() {
    let mut fixture = DocumentFixture::default();
    let node = fixture.plain_node();
    let mut test = SessionHarness::new(fixture);
    let node_id = NodeId::unique();

    test.shell
        .apply(GraphIntent::add_node(Vec2::ZERO, node_id, node));
    assert!(
        test.shell.session.open.is_dirty(),
        "adding a node is savable work"
    );

    test.shell.session.open.set_dirty(false);
    test.shell.apply(GraphIntent::SetSelection {
        to: [ItemId::Node(node_id)].into_iter().collect(),
    });
    assert!(
        !test.shell.session.open.is_dirty(),
        "selecting is navigation"
    );
}

/// Pane arrangement is navigation: it records no undo step and doesn't flip the unsaved flag, so
/// Ctrl+Z walks past it and quitting after a rearrangement doesn't prompt.
#[test]
fn dock_ops_apply_without_entering_the_undo_history_or_dirtying() {
    let mut fixture = DocumentFixture::default();
    let preview = preview_func::func();
    fixture.library.add(preview.clone());
    let mut test = SessionHarness::new(fixture);
    let node_id = NodeId::unique();
    test.shell.apply(GraphIntent::add_node(
        Vec2::ZERO,
        node_id,
        scenarium::Node::from(&preview),
    ));

    let tab = TabRef::Viewer(ViewTarget::Node(ProgramId::from(node_id)));
    test.shell.session.open.set_dirty(false);
    test.shell
        .requests
        .document
        .navigate(Navigation::Arrange(DockOperation::OpenTab { tab }));
    test.shell.drain();
    assert!(
        test.shell
            .session
            .open
            .document()
            .workspace()
            .layout()
            .all_tabs()
            .any(|t| t == tab),
        "the viewer tab opened"
    );
    assert!(
        !test.shell.session.open.is_dirty(),
        "arranging panes is navigation, not savable work"
    );

    // One undo takes back the node, and its viewer tab goes with it.
    assert!(test.shell.undo(), "the node add is the only entry");
    assert_eq!(
        test.shell.session.open.document().graphs.main().len(),
        0,
        "the node came back out"
    );
    assert!(
        !test
            .shell
            .session
            .open
            .document()
            .workspace()
            .layout()
            .all_tabs()
            .any(|t| t == tab),
        "a removed node's viewer closes"
    );
    assert!(
        !test.shell.undo(),
        "the dock op recorded nothing of its own"
    );
}

/// Two surfaces answering the same frame both reach `App`, in the order they answered: a queue
/// that kept only the first claim would drop a Ctrl+S on the frame a run chip was clicked.
#[test]
fn a_chord_and_a_click_on_one_frame_both_reach_the_app() {
    let mut test = SessionHarness::new(DocumentFixture::probes(1));
    // Two frames so the toolbar chip has a rect to aim at and Ctrl+S is subscribed for palantir's
    // keyboard wake-gate.
    test.prime(2);

    test.ui.hold_modifiers(Modifiers::CTRL);
    test.ui.key(Key::Char('S'));
    test.ui.click(run_controls::RUN_CHIP_WID);

    let commands = test.frame();
    assert!(
        matches!(
            commands[..],
            [
                AppCommand::Save,
                AppCommand::Run(RunCommand::Ask(RunAsk::Sinks))
            ]
        ),
        "the chord is raised before the record, the chip during it: {commands:?}"
    );
}

/// A command only the canvas answers acts ahead of the input that came after it: a scroll pans
/// under the zoom, and Esc closes the palette Add Node opened, in one frame as in two.
#[test]
fn a_canvas_command_acts_before_the_later_input_of_its_frame() {
    let outer = wid::outer_canvas(GraphId::Main);
    let viewport = |zooms: bool, split: bool, scrolls: bool| {
        let mut test = SessionHarness::new(DocumentFixture::probes(1));
        test.prime(3);
        if zooms {
            test.ui.key(Command::ZoomIn.chord_keys());
        }
        if split {
            test.frame();
        }
        if scrolls {
            test.ui
                .scroll(outer, WheelDelta::pixels(Vec2::new(0.0, -40.0)));
        }
        test.frame();
        test.shell
            .session
            .open
            .document()
            .view(GraphId::Main)
            .viewport
    };
    let in_two = viewport(true, true, true);
    assert_eq!(viewport(true, false, true), in_two);
    assert_ne!(viewport(true, false, false), in_two, "the scroll counts");
    assert_ne!(viewport(false, false, true), in_two, "the zoom counts");

    for (split, escapes, open) in [
        (false, false, true),
        (true, true, false),
        (false, true, false),
    ] {
        let mut test = SessionHarness::new(DocumentFixture::probes(1));
        test.prime(3);
        test.ui.hover(outer);
        test.frame();
        test.ui.key(Command::AddNode.chord_keys());
        if split {
            test.frame();
        }
        if escapes {
            test.ui.key(Key::Escape);
        }
        test.frame();
        test.frame();
        let shown = test.ui.rect(palette::RESULTS_WID).is_some();
        assert_eq!(shown, open, "split {split}, escapes {escapes}");
    }
}

/// An Esc closes the menu open on the canvas and does nothing else; a tab that hides the canvas
/// closes it for good; and a document opened over an open menu shows none, even with the same ids.
#[test]
fn a_canvas_menu_closes_on_esc_and_with_its_canvas_and_document() {
    let mut test = SessionHarness::new(DocumentFixture::probes(1));
    let node = test
        .shell
        .session
        .open
        .document()
        .graphs
        .main()
        .iter()
        .next();
    let node = node.expect("the fixture's node").node_id;
    let body = wid::body(GraphId::Main, node);
    let outer = wid::outer_canvas(GraphId::Main);
    test.prime(3);
    let open = |test: &SessionHarness| {
        [body, outer].map(|trigger| Menu::is_open(test.ui.window(), trigger))
    };
    let ask = |test: &mut SessionHarness, trigger| {
        if trigger == body {
            let at = test.ui.rect(body).expect("the node shows").center();
            test.ui.press(at, PointerButton::Right);
            test.ui.release(PointerButton::Right);
        } else {
            test.ui.hover(outer);
            test.frame();
            test.ui.key(Command::AddNode.chord_keys());
        }
        test.prime(3);
    };
    for (trigger, opened) in [(body, [true, false]), (outer, [false, true])] {
        ask(&mut test, trigger);
        assert_eq!(open(&test), opened);
        let selected = test
            .shell
            .session
            .open
            .document()
            .view(GraphId::Main)
            .selected
            .clone();
        assert_eq!(selected, BTreeSet::from([ItemId::Node(node)]), "the menu's");
        test.ui.key(Key::Escape);
        test.prime(3);
        assert_eq!(open(&test), [false; 2], "Esc closes it");
        let after = &test
            .shell
            .session
            .open
            .document()
            .view(GraphId::Main)
            .selected;
        assert_eq!(*after, selected, "and leaves the selection");

        ask(&mut test, trigger);
        assert_eq!(open(&test), opened);
        let viewer = TabRef::Viewer(ViewTarget::Node(ProgramId::from(node)));
        for tab in [viewer, TabRef::Graph(GraphId::Main)] {
            let document = test.shell.session.open.document_mut();
            document.navigate(Navigation::Arrange(DockOperation::OpenTab { tab }));
            test.ui.request_repaint();
            test.prime(3);
            assert_eq!(open(&test), [false; 2], "{tab:?} in front");
        }

        ask(&mut test, trigger);
        assert_eq!(open(&test), opened);
        let document = test.shell.session.open.document().clone();
        test.shell.session = Session::new(OpenDocument::over(document));
        test.ui.request_repaint();
        test.prime(3);
        assert_eq!(open(&test), [false; 2], "the menu was the old document's");
    }
}

/// A refresh or an event that starts under a press on the run chip leaves it Run, and a run asked
/// for makes it Cancel Run once the chip shows it: a release on a chip that still shows Run
/// cancels nothing.
#[test]
fn the_run_chip_cancels_only_a_run_asked_for() {
    let mut test = SessionHarness::new(DocumentFixture::probes(1));
    test.prime(2);
    let chip = run_controls::RUN_CHIP_WID;
    let at = test.ui.rect(chip).unwrap().center();
    for (kind, shown, expected) in [
        (RunKind::Unasked, true, Some(RunCommand::Ask(RunAsk::Sinks))),
        (RunKind::Asked, true, Some(RunCommand::Cancel)),
        (RunKind::Asked, false, None),
    ] {
        test.shell
            .worker_record
            .set_activity(WorkerActivity::default());
        test.ui.request_repaint();
        test.frame();
        test.ui.press(at, PointerButton::Left);
        test.frame();
        test.shell.worker_record.set_activity(WorkerActivity {
            run: Some(kind),
            event_loop: false,
        });
        if shown {
            test.ui.request_repaint();
            test.frame();
        }
        test.ui.release(PointerButton::Left);
        let commands = test.frame();
        let asked: Vec<_> = commands
            .iter()
            .map(|command| match command {
                AppCommand::Run(command) => *command,
                other => panic!("the chip raises a run alone: {other:?}"),
            })
            .collect();
        assert_eq!(asked, Vec::from_iter(expected), "{kind:?}, shown {shown}");
    }
}

/// The event loop's chip starts it, and once the worker says it is on, stops it.
#[test]
fn the_event_loop_chip_starts_and_stops_it() {
    let mut test = SessionHarness::new(DocumentFixture::probes(1));
    let chip = run_controls::EVENTS_CHIP_WID;
    for (event_loop, expected) in [
        (false, RunCommand::Ask(RunAsk::EventLoop)),
        (true, RunCommand::StopEvents),
    ] {
        test.shell.worker_record.set_activity(WorkerActivity {
            run: None,
            event_loop,
        });
        test.prime(2);
        test.ui.click(chip);
        let commands = test.frame();
        assert!(
            matches!(commands[..], [AppCommand::Run(command)] if command == expected),
            "on: {event_loop}: {commands:?}"
        );
    }
}

/// A right-click on the run chip opens its menu, whose Run on Change switches the start's On
/// Change to Manual, as its own chip does.
#[test]
fn the_run_chip_menu_switches_run_on_change() {
    let mut test = SessionHarness::new(DocumentFixture::probes(1));
    test.prime(2);
    test.ui.right_click(run_controls::RUN_CHIP_WID);
    assert!(test.frame().is_empty(), "the menu opens and raises nothing");
    test.ui.click(Locator::text("Run on Change"));
    assert!(
        matches!(
            test.frame()[..],
            [AppCommand::Prefer(PreferenceEdit::RunMode(RunMode::Manual))]
        ),
        "the toggle raises the other mode"
    );
    test.prime(2);
    test.ui.click(run_controls::RUN_ON_CHANGE_CHIP_WID);
    assert!(
        matches!(
            test.frame()[..],
            [AppCommand::Prefer(PreferenceEdit::RunMode(RunMode::Manual))]
        ),
        "the chip raises it too"
    );
}

/// The pin in a viewer's bar holds the tab it is in on the node, and the pin in the tab lets it follow
/// again: one viewer tab throughout, at the framing a person set. The tab that follows has no pin, and
/// one that has is no taller.
#[test]
fn a_viewer_is_pinned_and_unpinned_in_its_tab_at_its_framing() {
    let mut fixture = DocumentFixture::default();
    let node = ProgramId::from(fixture.add(&preview_func::func()));
    let mut test = SessionHarness::new(fixture);
    test.shell.previews.publish(
        node,
        preview_store::test_internals::opaque_image_value(),
        DisplayStretch::Linear,
    );
    test.shell.previews.settle(&mut test.ui.assets());
    test.shell
        .requests
        .document
        .navigate(Navigation::ViewNode(node));
    test.shell.drain();
    test.prime(3);
    let tabs = |test: &SessionHarness| -> Vec<TabRef> {
        let layout = test.shell.session.open.document().workspace().layout();
        let viewers = layout.all_tabs();
        viewers
            .filter(|tab| matches!(tab, TabRef::Viewer(_)))
            .collect()
    };
    let view = |test: &SessionHarness, target| {
        let viewers = &test.shell.session.main_window.image_viewers;
        viewers.get(&target).map(ImageViewer::view)
    };
    let pane_top = |test: &SessionHarness, target| {
        let bar = control_wid(target, "100");
        test.ui.rect(bar).expect("the bar shows").min.y
    };
    let [following, held] = [ViewTarget::Active, ViewTarget::Node(node)];
    let pin = dock_panes::unpin_wid(TabRef::Viewer(held));

    test.ui.click(control_wid(following, "100"));
    test.prime(2);
    let framed = view(&test, following).unwrap();
    assert!(framed.is_some(), "premise");
    let top = pane_top(&test, following);
    assert_eq!(test.ui.rect(pin), None);

    test.ui.click(control_wid(following, "pin"));
    test.prime(3);
    assert_eq!(tabs(&test), [TabRef::Viewer(held)]);
    assert_eq!(view(&test, held), Some(framed));
    assert_eq!(view(&test, following), None);
    assert_eq!(pane_top(&test, held), top);

    test.ui.click(pin);
    test.prime(3);
    assert_eq!(tabs(&test), [TabRef::Viewer(following)]);
    assert_eq!(view(&test, following), Some(framed));
    assert_eq!(view(&test, held), None);
    assert_eq!(test.ui.rect(pin), None);
}

/// A pinned viewer's tab dedupes per node, and its navigation state is dropped once the tab
/// closes.
#[test]
fn a_pinned_viewer_dedupes_per_node_and_prunes_state_on_close() {
    // A viewer tab names the preview node whose value it shows.
    let mut fixture = DocumentFixture::default();
    let node_id = fixture.add(&preview_func::func());
    let mut test = SessionHarness::new(fixture);
    let tab = TabRef::Viewer(ViewTarget::Node(ProgramId::from(node_id)));

    test.shell.requests.document.navigate(Navigation::Show(tab));
    test.shell.requests.document.navigate(Navigation::Show(tab));
    test.shell.drain();
    assert_eq!(
        test.shell
            .session
            .open
            .document()
            .workspace()
            .layout()
            .all_tabs()
            .filter(|t| *t == tab)
            .count(),
        1,
        "one tab per node"
    );

    test.shell.session.main_window.image_viewers.insert(
        ViewTarget::Node(ProgramId::from(node_id)),
        ImageViewer::new(
            ViewTarget::Node(ProgramId::from(node_id)),
            ProgramId::from(node_id),
        ),
    );
    test.shell
        .session
        .open
        .document_mut()
        .navigate(Navigation::Arrange(DockOperation::CloseTab { tab }));
    test.frame();
    assert!(
        test.shell.session.main_window.image_viewers.is_empty(),
        "closing the tab drops its navigation state"
    );
}

/// A wire's ends sit on their ports in the frame an edit resizes its node, which measures the card in
/// a second pass and owes no frame more: the double click that clears a wired input, and an edit made
/// between frames.
#[test]
fn an_edit_that_resizes_a_node_leaves_its_wires_on_their_ports() {
    use scenarium::{DataType, FuncId, InputDecl, OutputDecl, internals};

    use crate::core::document::port_ref::PortRef;
    use crate::gui::pane::graph_ui::wid;

    let port = PortId::new(1);
    let func = internals::stub_func(FuncId::unique(), "node")
        .pure()
        .input(1, InputDecl::optional("in", DataType::Float))
        .output(1, OutputDecl::new("out", DataType::Float))
        .build();
    let mut settled = Vec::new();
    for clicked in [true, false] {
        let mut fixture = DocumentFixture::default();
        let [from, node, to] = [0; 3].map(|_| fixture.add(&func));
        fixture.wire(OutputPort::new(from, port), InputPort::new(node, port));
        fixture.wire(OutputPort::new(node, port), InputPort::new(to, port));
        let input = InputPort::new(node, port);
        let output = PortRef::output(node, port);
        let mut h = SessionHarness::new(fixture);
        // Where the output's anchor is, less where its circle shows, at zoom 1.
        let off = |h: &SessionHarness| {
            let view = &h.shell.session.open.document().main_view;
            assert_eq!(view.viewport.zoom, 1.0);
            let center = h.geometry().center(view, output).unwrap();
            let canvas = h.ui.rect(wid::outer_canvas(GraphId::Main)).unwrap().min;
            let circle = h.ui.rect(wid::port_circle(GraphId::Main, output)).unwrap();
            (circle.center() - canvas - view.viewport.pan - center).length()
        };
        h.prime(3);
        assert!(!h.repaint_requested);
        assert!(off(&h) < 1e-3);

        if clicked {
            h.ui.double_click(wid::port_circle(GraphId::Main, PortRef::from(input)));
        } else {
            h.shell.apply(GraphIntent::set_input(input, None));
        }
        h.frame();
        let wiring = h.shell.session.open.document().graphs.main().wiring();
        assert_eq!(wiring.binding(input), None);
        assert!(off(&h) < 1e-3, "clicked {clicked}: {}", off(&h));
        assert!(!h.repaint_requested, "clicked {clicked}");
        settled.push(h.ui.rect(wid::port_circle(GraphId::Main, output)));
    }
    assert_eq!(settled[0], settled[1]);
}

/// A canvas a tab covers drops the drag held on it: shown again, it moves nothing under the button
/// still down.
#[test]
fn a_covered_canvas_drops_what_was_held_on_it() {
    use palantir::{DockOperation, PointerButton};

    let mut test = SessionHarness::new(DocumentFixture::probes(1));
    let node = test
        .shell
        .session
        .open
        .document()
        .graphs
        .main()
        .iter()
        .next();
    let node = node.unwrap().node_id;
    let place = |test: &SessionHarness| {
        let view = &test.shell.session.open.document().main_view;
        view.node_placements[&node].pos
    };
    let apply = |test: &mut SessionHarness, op| {
        test.shell
            .session
            .open
            .document_mut()
            .navigate(Navigation::Arrange(op));
        test.prime(2);
    };
    test.prime(2);
    let footer = wid::footer(GraphId::Main, node);
    let from = test.ui.rect(footer).unwrap().center();
    test.ui.press(from, PointerButton::Left);
    test.frame();
    test.ui.drag_to(from + Vec2::new(40.0, 0.0));
    test.frame();
    let dragged = place(&test);
    let held = |test: &SessionHarness| {
        let gestures = test.shell.gestures();
        gestures.held(GraphId::Main).is_some()
    };
    assert!(held(&test), "premise");

    let tab = TabRef::Viewer(ViewTarget::Active);
    apply(&mut test, DockOperation::OpenTab { tab });
    assert_eq!(test.ui.rect(footer), None, "premise: the tab covers it");
    assert!(!held(&test));
    apply(&mut test, DockOperation::CloseTab { tab });
    assert!(test.ui.rect(footer).is_some());
    test.ui.drag_to(from + Vec2::new(90.0, 0.0));
    test.frame();
    assert_eq!(place(&test), dragged);
}

/// The editor with a viewer on an image beside the main graph, framed at 100 %.
fn viewer_beside_the_graph() -> SessionHarness {
    let mut fixture = DocumentFixture::default();
    let node = ProgramId::from(fixture.add(&preview_func::func()));
    let mut test = SessionHarness::new(fixture);
    let image = preview_store::test_internals::image_value(USize2::new(3, 2), ColorFormat::RGB_U8);
    test.shell
        .previews
        .publish(node, image, DisplayStretch::Linear);
    test.shell.previews.settle(&mut test.ui.assets());
    let show = Navigation::ViewNode(node);
    test.shell.commit(DocumentRequest::Navigate(show));
    test.prime(3);
    test.ui.click(control_wid(ViewTarget::Active, "100"));
    test.prime(2);
    test
}

fn viewed_at(test: &SessionHarness) -> Vec2 {
    let viewers = &test.shell.session.main_window.image_viewers;
    viewers[&ViewTarget::Active].view().expect("framed").pan
}

/// A viewer that leaves the screen lets go of the pan held on it: shown again, the button still
/// down moves nothing, and the next pan goes on from where the picture stands.
#[test]
fn a_covered_viewer_drops_the_pan_held_on_it() {
    use palantir::PointerButton;

    let mut test = viewer_beside_the_graph();
    let fill = |test: &mut SessionHarness, tab| {
        test.shell
            .commit(DocumentRequest::Navigate(Navigation::Fill(tab)));
        test.prime(2);
    };
    let pane = pane_wid(ViewTarget::Active);
    let from = test.ui.rect(pane).unwrap().center();
    let start = viewed_at(&test);
    test.ui.press(from, PointerButton::Left);
    test.frame();
    test.ui.drag_to(from + Vec2::new(40.0, 0.0));
    test.frame();
    let panned = start + Vec2::new(40.0, 0.0);
    assert_eq!(viewed_at(&test), panned);

    fill(&mut test, Some(TabRef::Graph(GraphId::Main)));
    assert_eq!(test.ui.rect(pane), None, "premise: the graph covers it");
    fill(&mut test, None);
    test.ui.drag_to(from + Vec2::new(90.0, 0.0));
    test.frame();
    assert_eq!(viewed_at(&test), panned);
    test.ui.release(PointerButton::Left);
    test.frame();
    test.ui.press(from, PointerButton::Left);
    test.frame();
    test.ui.drag_to(from + Vec2::new(0.0, 30.0));
    test.frame();
    assert_eq!(viewed_at(&test), panned + Vec2::new(0.0, 30.0));
}

/// Esc takes a viewer's pan back to where it began and does nothing else: the viewer that fills the
/// window goes on filling it, and the selection stands. The next Esc gives the window back.
#[test]
fn an_esc_takes_back_a_viewers_pan() {
    use palantir::{Key, PointerButton};

    let mut test = viewer_beside_the_graph();
    let tab = TabRef::Viewer(ViewTarget::Active);
    test.shell
        .commit(DocumentRequest::Navigate(Navigation::Fill(Some(tab))));
    test.prime(2);
    let filled = |test: &SessionHarness| test.shell.session.open.document().workspace().filled();
    let pane = test.ui.rect(pane_wid(ViewTarget::Active)).unwrap();
    let start = viewed_at(&test);
    test.ui.press(pane.center(), PointerButton::Middle);
    test.frame();
    test.ui.drag_to(pane.center() + Vec2::new(40.0, 0.0));
    test.frame();
    assert_ne!(viewed_at(&test), start, "premise: it pans");
    test.ui.key(Key::Escape);
    test.frame();
    assert_eq!(viewed_at(&test), start);
    assert_eq!(filled(&test), Some(tab));
    test.ui.drag_to(pane.center() + Vec2::new(90.0, 0.0));
    test.frame();
    assert_eq!(
        viewed_at(&test),
        start,
        "the button still down moves nothing"
    );
    test.ui.release(PointerButton::Middle);
    test.frame();

    // What was scrolled during a pan stays: 40 px of the drag go back and the 30 px do not.
    test.ui.press(pane.center(), PointerButton::Middle);
    test.frame();
    let on = pane.center() + Vec2::new(40.0, 0.0);
    test.ui.drag_to(on);
    test.frame();
    test.ui
        .scroll(on, WheelDelta::pixels(Vec2::new(0.0, -30.0)));
    test.frame();
    assert_eq!(viewed_at(&test), start + Vec2::new(40.0, 30.0));
    test.ui.key(Key::Escape);
    test.frame();
    assert_eq!(viewed_at(&test), start + Vec2::new(0.0, 30.0));
    assert_eq!(filled(&test), Some(tab));
    test.ui.key(Key::Escape);
    test.frame();
    assert_eq!(filled(&test), None);
}

/// A window resized in one step draws its panes for the new size in that frame: a node only the
/// wider canvas shows is recorded, by a second pass, which a frame at an unchanged size does not
/// take.
#[test]
fn a_resized_window_draws_for_its_new_size_at_once() {
    let mut fixture = DocumentFixture::default();
    fixture.node_at(Vec2::new(40.0, 40.0));
    let far = fixture.node_at(Vec2::new(1000.0, 40.0));
    let mut test = SessionHarness::new(fixture);
    test.ui.resize(UVec2::new(600, 800));
    test.prime(3);
    let body = wid::body(GraphId::Main, far);
    assert_eq!(test.ui.rect(body), None);
    assert_eq!(test.records, 1);

    test.ui.resize(UVec2::new(1400, 800));
    test.frame();
    assert!(test.ui.rect(body).is_some());
    assert_eq!(test.records, 2);
    test.frame();
    assert_eq!(test.records, 1);
}

/// Two panes side by side on a compound and its copy, which holds the node `shared` under the same
/// id.
struct TwoPanes {
    test: SessionHarness,
    left: GraphId,
    right: GraphId,
    shared: NodeId,
}

fn two_panes() -> TwoPanes {
    use scenarium::{Compound, CompoundId, Interface};

    use crate::core::document::internals::insert_compound;

    let mut fixture = DocumentFixture::default();
    let [left, right] = [1, 2].map(CompoundId::from_u128);
    let shared = NodeId::from_u128(40);
    for id in [left, right] {
        let mut compound = Compound::new("copy", Interface::default());
        compound.graph.insert(shared, fixture.plain_node());
        insert_compound(&mut fixture.document, id, compound);
    }
    let [left_graph, right_graph] = [left, right].map(GraphId::Compound);
    let mut test = SessionHarness::new(
        fixture
            .with_tab(TabRef::Graph(left_graph))
            .with_tab_beside(TabRef::Graph(right_graph)),
    );
    test.prime(2);
    for graph in [left_graph, right_graph] {
        assert!(
            test.ui.rect(wid::body(graph, shared)).is_some(),
            "premise: {graph:?}'s pane shows the node"
        );
    }
    TwoPanes {
        test,
        left: left_graph,
        right: right_graph,
        shared,
    }
}

/// A click on the node in one pane selects it in that graph alone, and makes it active.
#[test]
fn a_click_in_one_pane_selects_nothing_in_a_copy_beside_it() {
    let TwoPanes {
        mut test,
        left,
        right,
        shared,
    } = two_panes();
    test.ui.click(wid::body(left, shared));
    test.frame();
    test.shell.drain();
    let document = test.shell.session.open.document();
    assert_eq!(
        document.view(left).selected,
        [ItemId::Node(shared)].into_iter().collect()
    );
    assert!(document.view(right).selected.is_empty());
    assert_eq!(document.workspace().active(), left);
}

/// One Esc acts once across the panes in view: with nothing in flight it clears the active graph's
/// selection alone, and with a drag held it ends the drag and clears none.
#[test]
fn an_esc_acts_in_one_pane() {
    use palantir::{Key, PointerButton};

    let esc = |drags: bool| {
        let TwoPanes {
            mut test,
            left,
            right,
            shared,
        } = two_panes();
        for graph in [right, left] {
            test.ui.click(wid::body(graph, shared));
            test.frame();
            test.shell.drain();
            test.ui.advance_past_double_click();
        }
        let place = |test: &SessionHarness| {
            test.shell
                .session
                .open
                .document()
                .view(left)
                .node_placements[&shared]
                .pos
        };
        let start = place(&test);
        if drags {
            let footer = test.ui.rect(wid::footer(left, shared)).unwrap().center();
            test.ui.press(footer, PointerButton::Left);
            test.frame();
            test.ui.drag_to(footer + Vec2::new(40.0, 0.0));
            test.frame();
            test.shell.drain();
            assert_eq!(place(&test), start + Vec2::new(40.0, 0.0));
        }
        test.ui.key(Key::Escape);
        test.frame();
        test.shell.drain();
        assert_eq!(place(&test), start);
        let document = test.shell.session.open.document();
        assert_eq!(document.workspace().active(), left);
        [left, right].map(|graph| document.view(graph).selected.len())
    };
    assert_eq!(esc(false), [0, 1]);
    assert_eq!(esc(true), [1, 1]);
}

/// One gesture holds the pointer across the panes in view: with a node held in the left one, the
/// right button cuts nothing in the other and opens no port menu there, and one undo puts the node
/// back.
#[test]
fn a_held_gesture_holds_the_pointer_in_every_pane() {
    use palantir::PointerButton;

    use crate::core::document::port_ref::PortRef;

    let TwoPanes {
        mut test,
        left,
        right,
        shared,
    } = two_panes();
    let place = |test: &SessionHarness| {
        test.shell
            .session
            .open
            .document()
            .view(left)
            .node_placements[&shared]
            .pos
    };
    let start = place(&test);
    let footer = test.ui.rect(wid::footer(left, shared)).unwrap().center();
    let port = wid::port_circle(right, PortRef::input(shared, PortId::new(1)));
    let port = test.ui.rect(port).unwrap().center();
    let pane = test.ui.rect(wid::outer_canvas(right)).unwrap();
    let bare = pane.max() - Vec2::splat(100.0);

    test.ui.press(footer, PointerButton::Left);
    test.frame();
    test.ui.drag_to(footer + Vec2::new(40.0, 0.0));
    test.frame();
    assert_ne!(place(&test), start, "premise: the node is held");
    test.ui.press(bare, PointerButton::Right);
    test.frame();
    test.ui.drag_to(bare + Vec2::new(40.0, 0.0));
    test.frame();
    let gestures = test.shell.gestures();
    assert!(gestures.held(left).is_some() && gestures.held(right).is_none());
    test.ui.release(PointerButton::Right);
    test.frame();
    test.ui.right_click(port);
    test.prime(2);
    assert!(test.ui.widgets(Some("Clear binding")).is_empty());
    test.ui.release(PointerButton::Left);
    test.prime(2);
    assert_ne!(place(&test), start);
    assert!(test.shell.undo());
    assert_eq!(place(&test), start);
}

/// A pan held in one pane is of that pane's camera alone: a scroll over the other moves the
/// other's, and Esc takes back the pan and leaves the scroll.
#[test]
fn a_held_pan_is_of_its_own_pane() {
    let TwoPanes {
        mut test,
        left,
        right,
        ..
    } = two_panes();
    let pans = |test: &SessionHarness| {
        let document = test.shell.session.open.document();
        [left, right].map(|graph| document.view(graph).viewport.pan)
    };
    let corner = |test: &SessionHarness, graph| {
        let pane = test.ui.rect(wid::outer_canvas(graph)).unwrap();
        pane.max() - Vec2::splat(100.0)
    };
    let [from, over] = [left, right].map(|graph| corner(&test, graph));
    let [was_left, was_right] = pans(&test);
    test.ui.press(from, PointerButton::Middle);
    test.frame();
    test.ui.drag_to(from + Vec2::new(20.0, 0.0));
    test.frame();
    let scrolled = was_right + Vec2::new(0.0, 30.0);
    test.ui
        .scroll(over, WheelDelta::pixels(Vec2::new(0.0, -30.0)));
    test.frame();
    assert_eq!(pans(&test)[1], scrolled);
    test.ui.drag_to(from + Vec2::new(35.0, 0.0));
    test.frame();
    assert_eq!(pans(&test), [was_left + Vec2::new(35.0, 0.0), scrolled]);
    test.ui.key(Key::Escape);
    test.frame();
    assert_eq!(pans(&test), [was_left, scrolled]);
}

/// A wire from a node's output dropped on the `Outputs` node of its compound's pane gives the
/// interface an output of that port's name and type, wired from it, as one history entry.
#[test]
fn a_wire_dropped_on_the_outputs_node_adds_an_interface_output() {
    use palantir::PointerButton;
    use scenarium::{Compound, CompoundId, InputPort, Interface};

    use crate::core::document::internals::insert_compound;
    use crate::core::document::port_ref::PortRef;

    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    let mut compound = Compound::new("inner", Interface::default());
    let inside = compound.graph.add(fixture.plain_node());
    let outputs = compound.graph.outputs_node();
    insert_compound(&mut fixture.document, id, compound);
    let graph = GraphId::Compound(id);
    let fixture = fixture.with_tab(TabRef::Graph(graph));
    let mut test = SessionHarness::new(fixture);
    test.prime(2);
    let from = test
        .ui
        .rect(wid::port_circle(
            graph,
            PortRef::output(inside, PortId::new(1)),
        ))
        .expect("the output shows")
        .center();
    let onto = test
        .ui
        .rect(wid::body(graph, outputs))
        .expect("the Outputs node shows")
        .center();

    test.ui.press(from, PointerButton::Left);
    test.frame();
    test.ui.drag_to(onto);
    test.frame();
    test.ui.release(PointerButton::Left);
    test.frame();
    test.shell.drain();
    let document = test.shell.session.open.document();
    let interface = &document.graphs.compound(id).unwrap().decl.interface;
    assert_eq!(interface.outputs().len(), 1);
    let port = interface.outputs()[0].id;
    assert_eq!(
        document
            .graphs
            .graph(graph)
            .wiring()
            .binding(InputPort::new(outputs, port)),
        Some(&Binding::Wire(OutputPort::new(inside, PortId::new(1))))
    );
    assert!(test.shell.undo());
    assert!(
        test.shell
            .session
            .open
            .document()
            .graphs
            .compound(id)
            .unwrap()
            .decl
            .interface
            .outputs()
            .is_empty()
    );
}

/// A wire from a node's input dropped on the `Inputs` node gives the interface that input's
/// declaration, the constant it held its default as the input's kind of scalar, and each instance
/// placed before holds it, so it runs as it did. A held path is no default, and one undo takes it
/// all back.
#[test]
fn a_wire_dropped_on_the_inputs_node_exposes_what_the_input_held() {
    use palantir::PointerButton;
    use scenarium::{
        Compound, CompoundId, ConstValue, DataType, FloatSpan, FuncId, InputDecl, InputState,
        Interface, Node, internals,
    };

    use crate::core::document::internals::insert_compound;
    use crate::core::document::port_ref::PortRef;

    let first = PortId::new(1);
    let gain = InputDecl::optional("gain", DataType::Float)
        .float_span(FloatSpan::between(0.5, 4.0))
        .default(1.0);
    let folder = InputDecl::optional("folder", DataType::Dir);
    let path = ConstValue::FsPath("/data".to_owned());
    for (input, held, exposed) in [
        (&gain, None, gain.clone()),
        (&gain, Some(2.0.into()), gain.clone().default(2.0)),
        (&gain, Some(3.into()), gain.clone().default(3.0)),
        (&folder, Some(path), folder.clone()),
    ] {
        let func = internals::stub_func(FuncId::unique(), "amplify")
            .input(1, input.clone())
            .build();
        let mut fixture = DocumentFixture::default();
        fixture.library.add(func.clone());
        let id = CompoundId::from_u128(1);
        let mut compound = Compound::new("inner", Interface::default());
        let inside = compound.graph.add(Node::from(&func));
        let inner = InputPort::new(inside, first);
        compound.graph.set_input_state(
            inner,
            held.map_or(InputState::Unbound, |value| {
                InputState::Live(Binding::Const(value))
            }),
        );
        let inputs = compound.graph.inputs_node();
        insert_compound(&mut fixture.document, id, compound);
        let instance = fixture.add_instance(id);
        let graph = GraphId::Compound(id);
        let before = fixture.document.graphs.clone();
        let mut test = SessionHarness::new(fixture.with_tab(TabRef::Graph(graph)));
        test.prime(2);
        let center = |test: &SessionHarness, wid| test.ui.rect(wid).expect("it shows").center();
        let from = center(
            &test,
            wid::port_circle(graph, PortRef::input(inside, first)),
        );
        let onto = center(&test, wid::body(graph, inputs));
        test.ui.press(from, PointerButton::Left);
        test.frame();
        test.ui.drag_to(onto);
        test.frame();
        test.ui.release(PointerButton::Left);
        test.frame();
        test.shell.drain();

        let graphs = &test.shell.session.open.document().graphs;
        let interface = &graphs.compound(id).unwrap().decl.interface;
        let [port] = interface.inputs() else {
            panic!("one input: {interface:?}");
        };
        assert_eq!(port.port, exposed);
        assert_eq!(
            graphs.graph(graph).wiring().binding(inner),
            Some(&Binding::wire(inputs, port.id))
        );
        assert_eq!(
            graphs
                .main()
                .wiring()
                .binding(InputPort::new(instance, port.id)),
            exposed.default_value.map(Binding::Const).as_ref()
        );
        assert!(test.shell.undo());
        assert_eq!(test.shell.session.open.document().graphs, before);
    }
}

/// The ghost subscriptions on an `Outputs` node's trigger, whose interface event is gone, show as
/// one ghost row under the name the interface change saved, inside the node's body, and as no
/// ghost on its header: trigger 1 there is a row's, not the node's own.
#[test]
fn an_outputs_nodes_lost_trigger_is_a_ghost_row() {
    use scenarium::{
        Compound, CompoundId, EventPort, GhostSubscription, Interface, SavedEvent, Subscription,
        SubscriptionState, TriggerPort,
    };

    use crate::core::document::internals::insert_compound;

    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    let mut compound = Compound::new("inner", Interface::default());
    let outputs = compound.graph.outputs_node();
    let lost = TriggerPort::new(outputs, TriggerPort::NODE);
    // Two ghosts on the one lost trigger, which shows once.
    for _ in 0..2 {
        let inside = compound.graph.add(fixture.plain_node());
        compound.graph.set_subscription_state(
            Subscription::new(EventPort::new(inside, PortId::new(1)), lost),
            SubscriptionState::Ghost(GhostSubscription {
                event: None,
                trigger: Some(SavedEvent {
                    name: "done".to_owned(),
                }),
            }),
        );
    }
    insert_compound(&mut fixture.document, id, compound);
    let graph = GraphId::Compound(id);
    let mut test = SessionHarness::new(fixture.with_tab(TabRef::Graph(graph)));
    test.prime(2);
    let body = test
        .ui
        .rect(wid::body(graph, outputs))
        .expect("the Outputs node shows");
    let glyph = test
        .ui
        .rect(wid::ghost_trigger_glyph(graph, lost))
        .expect("the lost trigger shows as a ghost");
    assert!(
        body.contains(glyph.center()),
        "a row inside the body, not the corner glyph on its edge: {glyph:?} in {body:?}"
    );
    assert_ne!(glyph.center(), body.min, "not centered on the corner");
    assert_eq!(
        test.ui.widgets(Some("done")).len(),
        1,
        "named as it was, once"
    );
}

/// A constant inside a compound that takes edits shows its editor, enabled; inside a locked one
/// the same editor, its face and font kept, disabled, where the gate would refuse an edit of it.
#[test]
fn a_locked_compounds_constants_show_disabled() {
    use scenarium::{Compound, CompoundId, ConstValue, Interface};

    use crate::core::document::internals::insert_compound;

    // The editor's box and size, and whether it is disabled.
    let editor = |locked: bool| {
        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        let mut compound = Compound::new("inner", Interface::default());
        let inside = compound.graph.add(fixture.plain_node());
        let port = InputPort::new(inside, PortId::new(1));
        compound
            .graph
            .set_input_binding(port, Binding::Const(ConstValue::Int(3)));
        insert_compound(&mut fixture.document, id, compound);
        fixture.document.sides.get_mut(&id).unwrap().marks.locked = locked;
        let graph = GraphId::Compound(id);
        let mut test = SessionHarness::new(fixture.with_tab(TabRef::Graph(graph)));
        test.prime(2);
        let editor = wid::const_editor(graph, port);
        let widget = test
            .ui
            .widgets(None)
            .into_iter()
            .find(|widget| widget.id == editor)
            .expect("the editor shows");
        (widget.rect.size, widget.disabled)
    };
    let (open, locked) = (editor(false), editor(true));
    assert!(!open.1, "enabled while it takes edits");
    assert!(locked.1, "disabled, locked");
    // The screen rect passes the camera's float transform, which lands the two widths 1e-5 apart.
    assert_eq!(open.0.h, locked.0.h, "the same editor, of one height");
    assert!(
        (open.0.w - locked.0.w).abs() < 0.01,
        "and one width: {open:?} against {locked:?}"
    );
}

/// An edit the document's rules refuse reaches the shell as the status line naming why: here a
/// boundary node's removal, which writes nothing.
#[test]
fn a_refused_edit_writes_its_status_line() {
    use scenarium::{Compound, CompoundId, Interface};

    use crate::core::document::internals::insert_compound;

    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    let compound = Compound::new("inner", Interface::default());
    let inputs = compound.graph.inputs_node();
    insert_compound(&mut fixture.document, id, compound);
    let mut test = SessionHarness::new(fixture);
    test.shell.requests.document.push_graph(
        GraphId::Compound(id),
        GraphIntent::RemoveNode { node_id: inputs },
    );
    test.shell.drain();
    assert_eq!(
        test.shell.status.cur().map(|message| message.line),
        Some("a compound keeps one Outputs node and at least one Inputs node")
    );
    assert!(!test.shell.session.open.can_undo(), "nothing was written");
}

/// Ctrl+C over a selected instance puts a clip on the clipboard, and Ctrl+V pastes another
/// instance of the same definition, which the paste reuses, as one history entry.
#[test]
fn copy_and_paste_go_through_the_clipboard() {
    use scenarium::{Compound, CompoundId, Interface};

    use crate::core::clip::HEADER;
    use crate::core::document::internals::insert_compound;
    use crate::core::document::item_id::ItemId;

    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        id,
        Compound::new("inner", Interface::default()),
    );
    let instance = fixture.add_instance(id);
    let mut test = SessionHarness::new(fixture);
    test.shell.apply(GraphIntent::SetSelection {
        to: [ItemId::Node(instance)].into(),
    });
    test.prime(2);
    test.ui.key(Command::Copy.chord_keys());
    test.frame();
    assert!(
        test.ui
            .clipboard_text()
            .is_some_and(|text| text.starts_with(HEADER)),
        "the clipboard holds a clip"
    );
    test.ui.key(Command::Paste.chord_keys());
    test.frame();
    test.shell.drain();
    let document = test.shell.session.open.document();
    let instances = document
        .graphs
        .main()
        .iter()
        .filter(|node| node.compound() == Some(id))
        .count();
    assert_eq!((instances, document.graphs.compounds().len()), (2, 1));
    assert!(test.shell.undo());
    assert_eq!(test.shell.session.open.document().graphs.main().len(), 1);
}

/// A double click on a compound's tab opens an editor of its name in the chip, and Enter renames
/// the compound, one undo entry; the tab's menu opens the same editor, and Escape keeps the name.
#[test]
fn a_compounds_tab_renames_it_in_place() {
    use scenarium::{Compound, CompoundId, Interface};

    use crate::core::document::internals::insert_compound;
    use crate::gui::main_window::dock_panes::rename_wid;

    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        id,
        Compound::new("Denoise", Interface::default()),
    );
    fixture
        .document
        .navigate(Navigation::Arrange(DockOperation::OpenTab {
            tab: TabRef::Graph(GraphId::Compound(id)),
        }));
    let mut test = SessionHarness::new(fixture);
    let name = |test: &SessionHarness| {
        test.shell
            .session
            .open
            .document()
            .graphs
            .compound(id)
            .unwrap()
            .decl
            .name
            .clone()
    };
    test.prime(2);

    test.ui.double_click("Denoise");
    test.prime(2);
    assert!(
        palantir::EditableLabel::is_editing(test.ui.window(), rename_wid(id)),
        "the double click opens the editor"
    );
    test.ui.type_text("Stars");
    test.ui.key(Key::Enter);
    test.prime(2);
    assert_eq!(name(&test), "Stars");
    assert!(test.shell.undo());
    assert_eq!(name(&test), "Denoise");

    test.prime(2);
    test.ui.right_click("Denoise");
    test.prime(2);
    test.ui.click("Rename");
    test.prime(2);
    let editing = |test: &SessionHarness| {
        palantir::EditableLabel::is_editing(test.ui.window(), rename_wid(id))
    };
    assert!(editing(&test), "the menu's Rename opens the editor");
    test.ui.type_text("Gone");
    test.ui.key(Key::Escape);
    test.prime(2);
    assert!(!editing(&test));
    assert_eq!(name(&test), "Denoise", "Escape keeps the name");

    // Locked, the open editor closes and neither route opens one.
    let lock = |test: &mut SessionHarness, locked| {
        let document = test.shell.session.open.document_mut();
        document.sides.get_mut(&id).unwrap().marks.locked = locked;
        test.prime(2);
    };
    test.ui.double_click("Denoise");
    test.prime(2);
    assert!(editing(&test));
    lock(&mut test, true);
    assert!(!editing(&test));
    test.ui.double_click("Denoise");
    test.prime(2);
    assert!(!editing(&test), "a locked compound's double click");
    test.ui.right_click("Denoise");
    test.prime(2);
    test.ui.click("Rename");
    test.prime(2);
    assert!(!editing(&test), "a locked compound's menu item");
    assert_eq!(name(&test), "Denoise");
}

/// A tab's menu moves it into a pane of its own, on the side the row names.
#[test]
fn a_tabs_menu_splits_the_dock() {
    use palantir::DockOperation;
    use scenarium::{Compound, CompoundId, Interface};

    use crate::core::document::internals::insert_compound;
    use crate::gui::pane::graph_ui::wid;

    let id = CompoundId::from_u128(1);
    for (row, below) in [("Split right", false), ("Split down", true)] {
        let mut fixture = DocumentFixture::default();
        let compound = Compound::new("Denoise", Interface::default());
        insert_compound(&mut fixture.document, id, compound);
        fixture
            .document
            .navigate(Navigation::Arrange(DockOperation::OpenTab {
                tab: TabRef::Graph(GraphId::Compound(id)),
            }));
        let mut test = SessionHarness::new(fixture);
        test.prime(2);
        test.ui.right_click("Denoise");
        test.prime(2);
        test.ui.click(row);
        test.prime(2);
        let pane = |graph| test.ui.rect(wid::outer_canvas(graph)).expect("both show");
        let (main, moved) = (pane(GraphId::Main), pane(GraphId::Compound(id)));
        assert_eq!(moved.min.y > main.max().y, below, "{row}");
        assert_eq!(moved.min.x > main.max().x, !below, "{row}");
    }
}

/// Remove Unused takes a compound out, undo puts it back and redo takes it out again: no tab shows
/// a compound that is gone, so neither step names one, and an undone Add leaves none either.
#[test]
fn a_redone_removal_names_no_compound() {
    use scenarium::{Compound, CompoundId, Interface};

    use crate::core::document::internals::insert_compound;

    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        id,
        Compound::new("inner", Interface::default()),
    );
    let mut test = SessionHarness::new(fixture);
    let held = |test: &SessionHarness| {
        test.shell
            .session
            .open
            .document()
            .graphs
            .compound(id)
            .is_some()
    };
    test.shell
        .requests
        .document
        .push_compound(CompoundIntent::Remove { id });
    test.shell.drain();
    assert!(!held(&test));
    assert!(test.shell.undo());
    assert!(held(&test));
    let noted = |test: &SessionHarness| test.shell.status.cur().map(|noted| noted.line.to_owned());
    assert_eq!(
        noted(&test).as_deref(),
        Some("undid an edit in compound \"inner\", which no tab shows")
    );
    let Shell {
        session,
        requests,
        status,
        ..
    } = &mut test.shell;
    session.redo(requests, status);
    assert!(!held(&test));
    assert_eq!(noted(&test), None);
}
