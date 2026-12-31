use std::mem;

use glam::{UVec2, Vec2};
use palantir::{EditableLabel, PointerButton};
use scenarium::{
    CacheMode, DetachReason, GhostNode, Keep, NodeAddr, NodeId, PortId, SavedDecl, TriggerPort,
    Unresolved,
};
use scenarium::{GraphId, internals::test_graph::TestGraph};

use crate::core::document::graph_view::NodePlacement;
use crate::core::document::internals::DocumentFixture;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::node_property::NodeProperty;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::app_command::RunCommand;
use crate::gui::pane::graph_ui::gesture::gestures::HeldGesture;
use crate::gui::pane::graph_ui::node_ui::header::cache_button_wid;
use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::PortRef;

/// Room for the node and the cache menu opened below its header.
const SURFACE: UVec2 = UVec2::new(1200, 800);

/// The header is one row: the title, then the inspect and cache buttons pinned right, each centered
/// on one line. A button is its 16 px icon with 6 px a side, 16 + 2 · 6 = 28 square at zoom 1.
#[test]
fn the_header_is_one_row_of_title_inspect_and_cache() {
    let mut h = CanvasHarness::sized(DocumentFixture::probes(1), SURFACE);
    let node_id = h.node(0);
    h.prime(2);
    h.ui.hover(wid::rename(GraphId::Main, node_id));
    h.prime(2);
    let rect = |h: &CanvasHarness, id| h.ui.rect(id).expect("recorded");
    let row = [
        wid::rename(GraphId::Main, node_id),
        wid::inspect_button(GraphId::Main, node_id),
        cache_button_wid(GraphId::Main, node_id),
    ]
    .map(|id| rect(&h, id));
    for pair in row.windows(2) {
        assert!(pair[0].max().x <= pair[1].min.x, "{pair:?}");
        let center = |r: palantir::Rect| r.min.y + r.size.h * 0.5;
        assert!((center(pair[0]) - center(pair[1])).abs() < 1.0, "{pair:?}");
    }
    for button in &row[1..] {
        assert_eq!((button.size.w, button.size.h), (28.0, 28.0), "{button:?}");
    }
    let body = h.node_rect(node_id);
    assert_eq!(
        row[2].max().x + 12.0,
        body.max().x - 2.0,
        "the cache button ends the row"
    );
}

/// A node at rest shows no control but one that is on: a probe that keeps its result always shows
/// its cache button, a sink that is off its disable button, and neither its inspect button. Under
/// the pointer, or selected, each shows all it has, and none of it moves the node's edge or a
/// button.
#[test]
fn a_control_at_rest_shows_only_where_it_is_on() {
    use crate::core::document::item_id::ItemId;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Reach {
        Rest,
        Hover,
        Selected,
    }
    for (on, reach) in [
        (false, Reach::Rest),
        (true, Reach::Rest),
        (true, Reach::Hover),
        (false, Reach::Hover),
        (false, Reach::Selected),
    ] {
        let mut fixture = DocumentFixture::probes(1);
        let sink = fixture.node_at(Vec2::new(40.0, 300.0));
        let mut h = CanvasHarness::sized(fixture, SURFACE);
        let probe = h.node(0);
        h.prime(2);
        let widths = [probe, sink].map(|node| h.node_rect(node).size);
        let graph = h.document_mut().graphs.main_mut();
        if on {
            *graph.find_mut(probe).unwrap().cache_mut().unwrap() = CacheMode::ALWAYS;
            graph.find_mut(sink).unwrap().disabled = true;
        }
        let disable = wid::of_node("disable_button", GraphId::Main, sink);
        let cache = cache_button_wid(GraphId::Main, probe);
        for (node, mark) in [(probe, cache), (sink, disable)] {
            match reach {
                Reach::Rest => {}
                Reach::Hover => {
                    h.ui.hover(wid::rename(GraphId::Main, node));
                }
                Reach::Selected => {
                    h.document_mut().main_view.selected = [ItemId::Node(node)].into();
                }
            }
            h.prime(2);
            // A hidden control is laid out and not listed.
            let widgets = h.ui.widgets(None);
            let shows = |id| widgets.iter().any(|widget| widget.id == id);
            let reached = reach != Reach::Rest;
            assert_eq!(shows(mark), on || reached, "{node:?}: {on} {reach:?}");
            assert_eq!(
                shows(wid::inspect_button(GraphId::Main, node)),
                reached,
                "{node:?}: {on} {reach:?}"
            );
        }
        assert_eq!([probe, sink].map(|node| h.node_rect(node).size), widths);
    }
}

/// A node that gives an image has an eye, one that gives a number has none. A press shows the node in
/// the viewer and runs it alone, and while the viewer shows it the eye stands at rest.
#[test]
fn the_eye_shows_a_node_that_gives_an_image() {
    use scenarium::{DataType, FuncId, OutputDecl, ProgramId, internals};

    let source = internals::stub_func(FuncId::unique(), "source")
        .pure()
        .output(
            1,
            OutputDecl::new("image", DataType::Custom(lens::IMAGE_TYPE_ID)),
        )
        .build();
    let mut fixture = DocumentFixture::probes(1);
    let number = fixture.node(0);
    let image = fixture.add(&source);
    let mut h = CanvasHarness::sized(fixture, SURFACE);
    let eye = |node_id| wid::view_button(GraphId::Main, node_id);
    let shows = |h: &CanvasHarness, id| h.ui.widgets(None).iter().any(|widget| widget.id == id);
    h.prime(2);
    assert_eq!(h.ui.rect(eye(number)), None);
    assert!(!shows(&h, eye(image)));

    h.ui.hover(wid::rename(GraphId::Main, image));
    h.prime(2);
    mem::take(&mut h.commands);
    let at = h.ui.rect(eye(image)).expect("recorded").center();
    h.ui.click(at);
    h.frame();
    let program_id = ProgramId::from(image);
    assert_eq!(h.viewed, [program_id]);
    assert!(
        matches!(h.commands[..], [AppCommand::Run(RunCommand::View(id))] if id == program_id),
        "{:?}",
        h.commands
    );
    h.document_mut().view_node(program_id);
    h.ui.hover(Vec2::new(1100.0, 700.0));
    h.prime(2);
    assert!(shows(&h, eye(image)), "a mark at rest");
}

/// A running node draws its progress under its name, as wide as the row between its insets and
/// 2 px thick, and the node is as tall as at rest. The line fills by the steps done.
#[test]
fn a_running_nodes_progress_is_a_line_under_its_name() {
    use std::time::Instant;

    use scenarium::{NodeStep, ProgramId, RunPhase};

    use crate::gui::pane::graph_ui::node_ui::header::fraction;

    let mut h = CanvasHarness::sized(DocumentFixture::probes(1), SURFACE);
    let node_id = h.node(0);
    let line = wid::of_node("progress", GraphId::Main, node_id);
    h.prime(2);
    assert_eq!(h.ui.rect(line), None, "no line at rest");
    let height = h.node_rect(node_id).size.h;
    let at = Instant::now();
    h.ctx
        .progress(ProgramId::from(node_id), RunPhase::Started { at });
    // The spinner's own wakes only paint, so each frame is asked for.
    for _ in 0..2 {
        h.ui.command(|_| {});
        h.prime(1);
    }
    let (track, body) = (h.ui.rect(line).expect("a line"), h.node_rect(node_id));
    assert_eq!(track.size.h, 2.0);
    // The body's 2 px stroke and the row's 12 px inset a side.
    assert_eq!(track.min.x, body.min.x + 14.0);
    assert_eq!(track.max().x, body.max().x - 14.0);
    let title = h.ui.rect(wid::rename(GraphId::Main, node_id)).unwrap();
    assert!(title.max().y <= track.min.y, "{title:?} over {track:?}");
    assert_eq!(body.size.h, height);

    let step = |done, total| NodeStep {
        label: "Registering",
        done,
        total,
    };
    let filled = [step(0, 80), step(20, 80), step(80, 80), step(0, 0)].map(fraction);
    assert_eq!(filled, [0.0, 0.25, 1.0, 0.0]);
}

/// A ghost node with no name of its own is titled by its func's saved name, and one nothing saved
/// a name for reads "Unnamed".
#[test]
fn a_ghost_nodes_title_is_the_name_it_saved() {
    let mut fixture = DocumentFixture::default();
    let ghosts = [(Some("Denoise"), "Denoise"), (None, "Unnamed")].map(|(saved, title)| {
        let node_id = NodeId::unique();
        fixture.document.graphs.main_mut().insert_ghost_node(
            node_id,
            GhostNode {
                node: DocumentFixture::missing_node(),
                reason: DetachReason::Unresolved(Unresolved::MissingFunc),
                saved: saved.map(|name| SavedDecl {
                    name: name.to_owned(),
                    ..SavedDecl::default()
                }),
            },
        );
        let placements = &mut fixture.document.main_view.node_placements;
        let slot = placements.len();
        let pos = Vec2::new(40.0 + slot as f32 * 220.0, 40.0);
        placements.insert(
            node_id,
            NodePlacement {
                pos,
                z: slot as u32,
            },
        );
        (node_id, title)
    });
    let mut h = CanvasHarness::shaping_text(fixture, SURFACE);
    h.prime(2);
    let widgets = h.ui.widgets(None);
    for (node_id, title) in ghosts {
        let id = wid::rename(GraphId::Main, node_id);
        let shown = widgets.iter().find(|widget| widget.id == id);
        assert_eq!(shown.expect("the title records").text, title);
    }
}

/// A node's own trigger hangs on its left edge at the header's middle, as an input port's circle
/// hangs on its row: its center on the body's left edge, level with the title, which keeps the
/// place it has on a node with no trigger.
#[test]
fn a_nodes_own_trigger_hangs_on_its_left_edge_level_with_the_title() {
    // A glyph hung on the edge lands 1/320 px past it, so the edge, the title's middle and its
    // start are held to 0.01 px, far under what a screen shows.
    const SUBPIXEL: f32 = 0.01;
    let mut fixture = DocumentFixture::probes(1);
    let sink = fixture.node_at(Vec2::new(40.0, 300.0));
    let mut h = CanvasHarness::sized(fixture, SURFACE);
    let probe = h.node(0);
    h.prime(2);
    let rect = |h: &CanvasHarness, id| h.ui.rect(id).expect("recorded");
    let middle = |r: palantir::Rect| r.min.y + r.size.h * 0.5;
    let trigger = rect(
        &h,
        wid::trigger_glyph(GraphId::Main, TriggerPort::from(sink)),
    );
    let title = rect(&h, wid::rename(GraphId::Main, sink));
    let body = h.node_rect(sink);
    let input = rect(
        &h,
        wid::port_circle(GraphId::Main, PortRef::input(sink, PortId::new(1))),
    );
    assert_eq!(
        trigger.center().x,
        input.center().x,
        "as the input's circle hangs"
    );
    assert!(
        (trigger.center().x - body.min.x).abs() < SUBPIXEL,
        "{trigger:?} on {body:?}"
    );
    assert!(
        (middle(trigger) - middle(title)).abs() < SUBPIXEL,
        "{trigger:?} level with {title:?}"
    );
    let title_offset = |h: &CanvasHarness, node_id| {
        rect(h, wid::rename(GraphId::Main, node_id)).min.x - h.node_rect(node_id).min.x
    };
    assert!(
        (title_offset(&h, sink) - title_offset(&h, probe)).abs() < SUBPIXEL,
        "the trigger takes no room in the row"
    );
}

/// A left drag on a node's title moves the node, and with its rename field open it selects text and
/// moves nothing.
#[test]
fn a_drag_on_a_title_moves_the_node_unless_its_field_is_open() {
    let drag_latches = |open: bool| {
        let mut h = CanvasHarness::sized(DocumentFixture::probes(1), SURFACE);
        let title = wid::rename(GraphId::Main, h.node(0));
        h.prime(2);
        let at = h.ui.rect(title).expect("recorded").center();
        if open {
            for _ in 0..2 {
                h.ui.click(at);
                h.frame();
            }
            h.ui.advance_past_double_click();
        }
        assert_eq!(EditableLabel::is_editing(h.ui.window(), title), open);
        h.ui.press(at, PointerButton::Left);
        h.frame();
        h.ui.drag_to(at + Vec2::new(40.0, 0.0));
        let intents = h.frame();
        let moved = intents
            .iter()
            .any(|intent| matches!(intent, GraphIntent::MoveSelection { .. }));
        assert_eq!(
            moved,
            matches!(h.graph_ui.gestures.held(), Some(HeldGesture::Group(_)))
        );
        moved
    };
    assert!(drag_latches(false));
    assert!(!drag_latches(true));
}

/// What one pick in the cache menu raised, in the two tiers it can reach.
#[derive(Debug)]
struct Pick {
    node_id: NodeId,
    intents: Vec<GraphIntent>,
    commands: Vec<AppCommand>,
}

/// The cache menu's rows, top to bottom: how long RAM keeps the output, then the disk bit, then
/// Clear cache.
const AUTO: usize = 0;
const ALWAYS: usize = 1;
const NEVER: usize = 2;
const DISK: usize = 3;
const CLEAR: usize = 4;

/// Open the cache menu of the fixture's only node, sitting at `from`, and pick its `row`.
fn pick(from: CacheMode, row: usize) -> Pick {
    let mut h = CanvasHarness::shaping_text(DocumentFixture::probes(1), SURFACE);
    let node_id = h.node(0);
    *h.document_mut()
        .graphs
        .main_mut()
        .find_mut(node_id)
        .unwrap()
        .cache_mut()
        .unwrap() = from;
    h.prime(2);
    h.ui.hover(wid::rename(GraphId::Main, node_id));
    h.prime(2);
    let button =
        h.ui.rect(cache_button_wid(GraphId::Main, node_id))
            .expect("a cacheable node's button");
    h.ui.click(
        h.ui.rect(cache_button_wid(GraphId::Main, node_id))
            .expect("the widget shows")
            .center(),
    );
    h.frame();
    h.prime(2);
    let rows = h.menu_rows(Vec2::new(button.min.x, button.max().y));
    assert_eq!(rows.len(), 5, "three RAM rows, disk and clear: {rows:?}");
    mem::take(&mut h.commands);
    h.ui.click(rows[row]);
    let intents = h.frame();
    Pick {
        node_id,
        intents,
        commands: mem::take(&mut h.commands),
    }
}

fn cache_edits(pick: &Pick) -> Vec<CacheMode> {
    pick.intents
        .iter()
        .filter_map(|intent| match intent {
            GraphIntent::SetNodeProperty {
                node_id,
                to: NodeProperty::RuntimeCache(mode),
            } if *node_id == pick.node_id => Some(*mode),
            _ => None,
        })
        .collect()
}

fn flushed(pick: &Pick) -> bool {
    pick.commands.iter().any(|command| {
        matches!(command, AppCommand::Run(RunCommand::FlushCache(addr)) if *addr == NodeAddr::new(GraphId::Main, pick.node_id))
    })
}

/// A RAM row sets how long RAM keeps the output and keeps the disk bit; the row already picked
/// edits nothing. The disk row flips its bit and keeps the RAM choice; turning it on also flushes
/// RAM's value to disk, turning it off or picking RAM flushes nothing.
#[test]
fn each_cache_row_sets_its_choice_and_the_disk_row_flushes_when_it_turns_on() {
    let mode = |ram, disk| CacheMode { ram, disk };
    let cases = [
        (CacheMode::AUTO, ALWAYS, Some(CacheMode::ALWAYS), false),
        (CacheMode::NEVER, AUTO, Some(CacheMode::AUTO), false),
        (
            mode(Keep::Always, true),
            NEVER,
            Some(mode(Keep::Never, true)),
            false,
        ),
        (CacheMode::ALWAYS, ALWAYS, None, false),
        (CacheMode::AUTO, DISK, Some(mode(Keep::Auto, true)), true),
        (
            mode(Keep::Always, true),
            DISK,
            Some(CacheMode::ALWAYS),
            false,
        ),
    ];
    for (from, row, to, flushes) in cases {
        let pick = pick(from, row);
        assert_eq!(
            cache_edits(&pick),
            Vec::from_iter(to),
            "{from:?}, row {row}"
        );
        assert_eq!(
            flushed(&pick),
            flushes,
            "{from:?}, row {row}: {:?}",
            pick.commands
        );
    }
}

#[test]
fn clear_cache_evicts_and_edits_nothing() {
    let pick = pick(CacheMode::ALWAYS, CLEAR);
    assert!(cache_edits(&pick).is_empty(), "{:?}", pick.intents);
    assert!(
        matches!(pick.commands[..], [AppCommand::Run(RunCommand::EvictCache(addr))] if addr == NodeAddr::new(GraphId::Main, pick.node_id)),
        "{:?}",
        pick.commands
    );
}

/// The inspect button selects its node alone and shows the inspector: one tab, whichever node's
/// button opened it.
#[test]
fn the_inspect_button_selects_its_node_and_opens_one_inspector() {
    use std::collections::BTreeSet;

    use crate::core::document::inspect_target::InspectTarget;
    use crate::core::document::item_id::ItemId;
    use crate::core::document::tab_ref::TabRef;
    use crate::gui::app::session::test_internals::SessionHarness;

    let mut h = SessionHarness::new(DocumentFixture::probes(2));
    let ids: Vec<NodeId> = h
        .session
        .open
        .document()
        .graphs
        .main()
        .iter()
        .map(|node| node.node_id)
        .collect();
    let inspectors = |h: &SessionHarness| {
        h.session
            .open
            .document()
            .layout
            .all_tabs()
            .filter(|tab| *tab == TabRef::Inspector(InspectTarget::Selection))
            .count()
    };
    for node_id in [ids[0], ids[1]] {
        h.prime(2);
        h.ui.hover(wid::rename(GraphId::Main, node_id));
        h.prime(2);
        h.ui.click(
            h.ui.rect(wid::inspect_button(GraphId::Main, node_id))
                .expect("the widget shows")
                .center(),
        );
        h.frame();
        h.drain();
        assert_eq!(
            h.session.open.document().main_view.selected,
            BTreeSet::from([ItemId::Node(node_id)])
        );
        assert_eq!(inspectors(&h), 1, "one inspector tab");
    }
}

/// A node with no measured size is laid out unseen, its trigger too, so neither takes a pointer,
/// and the frame's second pass shows both. An undo that restores a sink leaves it without a
/// size, as a first-recorded node has.
#[test]
fn a_node_and_its_pin_show_once_measured() {
    use crate::core::edit::document_request::DocumentRequest;
    use crate::core::open_document::EditSource;

    let mut h = CanvasHarness::new(TestGraph::source_sink_loose());
    h.prime(2);
    let sink = h
        .ctx
        .graph_ctx()
        .nodes()
        .find(|node| node.sink())
        .expect("the fixture holds a sink")
        .node_id;
    let parts = [
        wid::body(GraphId::Main, sink),
        wid::trigger_glyph(GraphId::Main, TriggerPort::from(sink)),
    ];
    let listed = |h: &CanvasHarness| {
        parts.map(|part| h.ui.widgets(None).iter().any(|widget| widget.id == part))
    };
    assert_eq!(listed(&h), [true, true], "a measured node shows");

    let _removed = h.ctx.open.commit(
        [DocumentRequest::edit(
            GraphId::Main,
            GraphIntent::RemoveNode { node_id: sink },
        )],
        &h.ctx.library,
        EditSource::App,
    );
    h.frame();
    let _restored = h.ctx.open.undo();
    h.frame();
    assert_eq!(
        listed(&h),
        [true, true],
        "the first pass laid it out unseen, and the second shows it, measured",
    );
}

/// An instance draws its own trigger while its interface declares one, as a sink does; one whose
/// interface declares none draws none, and a ghost trigger where a ghost subscription ends on it.
#[test]
fn an_instance_has_a_trigger_while_its_interface_declares_one() {
    use scenarium::{
        Compound, CompoundId, EventDecl, EventPort, EventPorts, GhostSubscription, Interface,
        PortId, Subscription, SubscriptionState,
    };

    use crate::core::document::internals::insert_compound;

    let mut fixture = DocumentFixture::probes(0);
    let emitter = fixture.node_at(Vec2::new(40.0, 40.0));
    let [triggered, plain] = [1, 2].map(CompoundId::from_u128);
    let interface = Interface::default()
        .with_event_ports(EventPorts {
            events: vec![],
            trigger: Some(EventDecl::new("go")),
        })
        .unwrap();
    insert_compound(
        &mut fixture.document,
        triggered,
        Compound::new("triggered", interface),
    );
    insert_compound(
        &mut fixture.document,
        plain,
        Compound::new("plain", Interface::default()),
    );
    let with_trigger = fixture.add_instance(triggered);
    let without_trigger = fixture.add_instance(plain);
    fixture.document.graphs.main_mut().set_subscription_state(
        Subscription::new(EventPort::new(emitter, PortId::new(1)), without_trigger),
        SubscriptionState::Ghost(GhostSubscription::default()),
    );
    let mut h = CanvasHarness::new(fixture);
    h.prime(2);
    let shows = |id| h.ui.rect(id).is_some();
    assert!(shows(wid::trigger_glyph(
        GraphId::Main,
        TriggerPort::from(with_trigger)
    )));
    assert!(!shows(wid::ghost_trigger_glyph(
        GraphId::Main,
        TriggerPort::from(with_trigger)
    )));
    assert!(!shows(wid::trigger_glyph(
        GraphId::Main,
        TriggerPort::from(without_trigger)
    )));
    assert!(shows(wid::ghost_trigger_glyph(
        GraphId::Main,
        TriggerPort::from(without_trigger)
    )));
}

/// An instance wears a compound mark after its title, at rest too, and a func's node none; a press opens the
/// compound through the instance. The glyph says whether the compound takes edits (small graph), is
/// locked (padlock) or follows the library (chain).
#[test]
fn an_instances_compound_mark_opens_it_and_says_whether_it_takes_edits() {
    use scenarium::{Compound, CompoundId, InstancePath, Interface};

    use crate::core::document::compound_side::ReadOnly;
    use crate::core::document::internals::insert_compound;
    use crate::gui::pane::graph_ui::node_ui::header::compound_look;
    use crate::gui::widgets::icon::Icon;

    let mut fixture = DocumentFixture::probes(1);
    let id = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        id,
        Compound::new("inner", Interface::default()),
    );
    let instance = fixture.add_instance(id);
    let mut h = CanvasHarness::sized(fixture, SURFACE);
    let probe = h.node(0);
    h.prime(2);
    let mark = |node| wid::of_node("compound_mark", GraphId::Main, node);
    assert!(h.ui.rect(mark(probe)).is_none(), "a func's node has none");
    h.ui.click(mark(instance));
    h.frame();
    assert_eq!(h.entries, [(id, Some(InstancePath::new(&[instance])))]);

    let glyph = |read_only| compound_look(read_only).0;
    assert_eq!(glyph(None), Icon::Compound);
    assert_eq!(glyph(Some(ReadOnly::Locked)), Icon::Lock);
    assert_eq!(glyph(Some(ReadOnly::Follows)), Icon::Link);
}
