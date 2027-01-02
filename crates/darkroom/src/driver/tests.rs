use std::cell::Cell;
use std::num::{NonZeroU32, NonZeroUsize};
use std::panic::{self, AssertUnwindSafe, Location};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use std::{fmt, slice};

use common::internals::alone::alone;
use common::internals::make_socket;
use common::{LogRing, MutexExt, TempDir, fs};
use glam::{UVec2, Vec2, vec2};
use lens::DisplayStretch;
use palantir::PlayStep as PalantirAction;
use palantir::{
    ColorScheme, DockDrop, DockOperation, DockView, Image, ImageState, LocateError, PlayError,
    PointerButton, Rect, ShortcutMods, SplitSide, SplitSize, SystemScale, WheelDelta, ZoomFactor,
};
use scenarium::internals::test_graph::TestGraph;
use scenarium::{
    Binding, Compiler, Compound, CompoundId, ConstValue, CustomTypeId, CustomValue, DataType,
    DynamicValue, GraphId, InputDecl, InputPort, Interface, Node, NodeExecStatus, NodeId,
    NodeStatus, Numbered, OutputPort, PortId, Ports, ProgramId, RunSummary, async_lambda,
};
use tracing::subscriber;

use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::document_file as io_document;
use crate::core::document_file::internals::save;
use crate::core::edit::landing::Landing;
use crate::core::edit::replace_plan::ReplacePlan;
use crate::core::runtime_host::run_mode::RunMode;
use crate::core::runtime_library::RuntimeLibrary;
use crate::core::status_log::StatusLog;
use crate::core::worker_record::ExecStatus;
use crate::driver::action::{Action, Play};
use crate::driver::backend::{Backend, WorkBound};
use crate::driver::error::{ActFailure, DriverError};
use crate::driver::locator::{EditorTarget, Locator, Side};
use crate::driver::offscreen::Offscreen;
use crate::driver::shot::{EditorRegion, NODE_MARGIN, Shot};
use crate::driver::state::{
    Detail, GhostNodeSummary, GraphSummary, NodeRun, Note, OWN_TRIGGER, State,
};
use crate::driver::{ActReport, offscreen};
use crate::driver::{
    COPY_LIMIT, CopyLimit, DisplayKind, Driver, OpenMode, ProjectFiles, SessionConfig,
};
use crate::gui::app::App;
use crate::gui::app::error::DrivenOpenError;
use crate::gui::command::Command;
use crate::gui::dialogs::DialogAnswer;
use crate::gui::frame::sheet::Sheet;
use crate::gui::main_window::MainWindow;
use crate::gui::state::preview_store::{PreviewMessage, StoredContent};
use crate::gui::theme::Theme;
use crate::gui::theme::themes::SchemeTheme;
use crate::internals::fixture;

impl Driver {
    /// [`Driver::act`] for a caller that waits to the end.
    fn play_all(&mut self, actions: &[Action]) -> Result<ActReport, ActFailure> {
        self.act(actions, &|| false)
    }

    /// The offscreen editor, for a test that reads what no report says.
    fn offscreen(&mut self) -> &mut Offscreen {
        match &mut self.backend {
            Backend::Offscreen(offscreen) => offscreen,
            Backend::Window(_) => unreachable!("a test drives an offscreen editor"),
        }
    }

    fn app(&self) -> &App {
        match &self.backend {
            Backend::Offscreen(offscreen) => offscreen.app(),
            Backend::Window(_) => unreachable!("a test drives an offscreen editor"),
        }
    }
}

const BRIGHTNESS: &str = "Brightness / Contrast";
const CONVERT: &str = "Convert";

/// A node that ran, its time left out.
const EXECUTED: NodeRun = NodeRun::Executed { seconds: 0.0 };

fn driver() -> Driver {
    logged(LogRing::default())
}

/// Turn Run on Change off, so a test that presses Run sees that run alone, not the one an open
/// starts in On Change.
fn run_manually(driver: &mut Driver) {
    driver
        .play_all(&[
            click(Locator::text("Graph")),
            click(Locator::text("Run on Change")),
        ])
        .unwrap();
    assert_eq!(driver.app().run_mode(), RunMode::Manual);
}

/// [`driver`], whose logs `log` keeps.
fn logged(log: LogRing) -> Driver {
    Driver::new(
        SessionConfig {
            display: DisplayKind::Cpu,
            size: UVec2::new(1600, 1000),
            scale: SystemScale::ONE,
        },
        log,
    )
    .unwrap()
}

/// A 400 × 300 window at scale 1 on `display`.
fn small(display: DisplayKind) -> Driver {
    sized(display, UVec2::new(400, 300))
}

fn sized(display: DisplayKind, size: UVec2) -> Driver {
    Driver::new(
        SessionConfig {
            display,
            size,
            scale: SystemScale::ONE,
        },
        LogRing::default(),
    )
    .unwrap()
}

/// Wait for the run asked for, at most the 30 s one takes on the slowest machine.
fn wait_run(driver: &mut Driver) -> Result<(), DriverError> {
    driver.wait_run(Duration::from_secs(30), &|| false)
}

fn decode(png: &[u8]) -> Image {
    Image::from_png(png).unwrap()
}

fn click(at: Locator) -> Action {
    Action::Play(Play::Click {
        at,
        button: PointerButton::Left,
        mods: ShortcutMods::NONE,
    })
}

/// `driver` on a copy of a project of one node of each of `funcs`.
fn opened(mut driver: Driver, funcs: &[&str]) -> Driver {
    let dir = TempDir::new("darkroom-driver");
    let path = fixture::project(dir.path(), funcs);
    driver.open(&path, OpenMode::Copy).unwrap();
    driver
}

fn drag(from: Locator, to: Locator) -> Action {
    Action::Play(Play::Drag {
        from,
        to,
        button: PointerButton::Left,
        mods: ShortcutMods::NONE,
        steps: PalantirAction::DRAG_STEPS,
    })
}

fn key(chord: &str) -> Action {
    Action::Play(Play::Key(chord.parse().unwrap()))
}

fn node(name: &str) -> Locator {
    Locator::app(EditorTarget::Node(name.to_string()))
}

fn header(name: &str) -> Locator {
    Locator::app(EditorTarget::NodeHeader(name.to_string()))
}

fn port(node: &str, side: Side, port: &str) -> Locator {
    Locator::app(EditorTarget::Port {
        node: node.to_string(),
        side,
        port: port.to_string(),
    })
}

/// Where the node named `name` sits on the canvas.
fn placed(driver: &Driver, name: &str) -> Vec2 {
    let id = node_id(driver, name);
    driver
        .app()
        .open_document()
        .document()
        .main_view
        .node_placements[&id]
        .pos
}

fn active(state: State) -> GraphSummary {
    state
        .graphs
        .into_iter()
        .find(|graph| graph.active)
        .expect("one graph is active")
}

/// The node of the main graph whose title is `name`.
fn node_id(driver: &Driver, name: &str) -> NodeId {
    let app = driver.app();
    let graphs = &app.open_document().document().graphs;
    let scope = graphs.scope(app.library(), GraphId::Main);
    graphs
        .main()
        .iter()
        .find(|node| scope.title(node) == name)
        .unwrap()
        .node_id
}

/// A click on a node selects it; a drag of its title moves it by the pointer's travel, exactly,
/// at the default zoom of 1; a drag from one node's output to the other's input wires them, a
/// filtered state keeps the nodes it names and the wire, and Ctrl+Z takes the wire back.
#[test]
fn clicks_drags_and_keys_edit_the_document() {
    let mut driver = opened(driver(), &[BRIGHTNESS, CONVERT]);

    let report = driver.play_all(&[click(node(BRIGHTNESS))]).unwrap();
    assert_eq!(report.selection.items, [BRIGHTNESS]);

    let before = placed(&driver, BRIGHTNESS);
    let header = header(BRIGHTNESS);
    driver
        .play_all(&[drag(
            header.clone(),
            header.with_offset(Vec2::new(120.0, 300.0)),
        )])
        .unwrap();
    assert_eq!(
        placed(&driver, BRIGHTNESS),
        before + Vec2::new(120.0, 300.0)
    );

    let wire = drag(
        port(BRIGHTNESS, Side::Out, "Image"),
        port(CONVERT, Side::In, "0"),
    );
    driver.play_all(&[wire]).unwrap();
    let wired = [format!("{BRIGHTNESS}.Image -> {CONVERT}.Image")];
    let detail = active(driver.state(Detail::Detailed, None).unwrap())
        .details
        .unwrap();
    assert_eq!(detail.wires.items, wired);
    // A filter keeps the nodes it names in either form, and the wires with one at either end.
    let names = |state: &State| -> Vec<String> {
        state
            .active()
            .nodes
            .items
            .iter()
            .map(|node| node.name.clone())
            .collect()
    };
    let concise = driver.state(Detail::Concise, Some("Conv")).unwrap();
    assert_eq!(
        (names(&concise), concise.active().nodes.omitted),
        (vec![CONVERT.to_string()], None)
    );
    for (filter, nodes) in [(BRIGHTNESS, [BRIGHTNESS]), ("Conv", [CONVERT])] {
        let state = driver.state(Detail::Detailed, Some(filter)).unwrap();
        assert_eq!(names(&state), nodes, "{filter}");
        assert_eq!(
            active(state).details.unwrap().wires.items,
            wired,
            "{filter}"
        );
    }
    let none = driver.state(Detail::Detailed, Some("Blur")).unwrap();
    assert_eq!(names(&none), Vec::<String>::new());
    assert_eq!(
        active(none).details.unwrap().wires.items,
        Vec::<String>::new()
    );

    driver.play_all(&[key("ctrl+z")]).unwrap();
    let detail = active(driver.state(Detail::Detailed, None).unwrap())
        .details
        .unwrap();
    assert!(detail.wires.items.is_empty(), "undone: {:?}", detail.wires);
}

/// A notched wheel zooms the canvas about the pointer, through the real input path: two notches up
/// over a node's corner are 1.05² = 1.1025, and the corner stays under the pointer.
#[test]
fn a_wheel_zooms_the_canvas_about_the_pointer() {
    let mut driver = opened(driver(), &[BRIGHTNESS]);
    let pos = placed(&driver, BRIGHTNESS);
    let camera = |driver: &Driver| driver.app().open_document().document().main_view.viewport;
    let before = camera(&driver);
    assert_eq!(before.zoom, 1.0, "premise");
    let pointer = before.pan + pos;
    driver
        .play_all(&[Action::Play(Play::Scroll {
            at: Locator::app(EditorTarget::World(pos)),
            delta: WheelDelta::notches(Vec2::new(0.0, -2.0)),
        })])
        .unwrap();
    let after = camera(&driver);
    assert_eq!(after.zoom, ZoomFactor::from_wheel(1.05, -2.0).get());
    // The stored camera, as the canvas draws the pan landed on a whole pixel. The zoom and its
    // inverse each round.
    let under = after.to_world(pointer);
    assert!(under.distance(pos) < 1e-3, "{under} is not {pos}");
}

/// A world point resolves to the screen point where the canvas draws it: a node placed at its
/// world position has its body's corner there, under a pan off the pixel grid too: a touchpad
/// scroll of (−10.3, −20.3) pans by (10.3, 20.3), which the canvas draws landed at (10, 20) at 1×.
/// Under a pinch to 1.5 the corner still lies on the point, and one 100 to its right 150 px over.
#[test]
fn a_world_point_lands_on_the_canvas_where_nodes_are_placed() {
    let mut driver = opened(driver(), &[BRIGHTNESS]);
    driver
        .play_all(&[Action::Play(Play::Scroll {
            at: Locator::point(Vec2::new(800.0, 500.0)),
            delta: WheelDelta::pixels(Vec2::new(-10.3, -20.3)),
        })])
        .unwrap();
    let pan = driver
        .app()
        .open_document()
        .document()
        .main_view
        .viewport
        .pan;
    assert_eq!(pan, Vec2::new(10.3, 20.3), "the stored pan stays exact");
    let pos = placed(&driver, BRIGHTNESS);
    let world = driver
        .offscreen()
        .with_app(|app, ui| Locator::app(EditorTarget::World(pos)).find(app, ui))
        .unwrap()
        .point;
    let screen = active(driver.state(Detail::Concise, None).unwrap())
        .nodes
        .items[0]
        .screen
        .unwrap();
    assert_eq!(world, Vec2::new(screen[0], screen[1]));

    driver
        .play_all(&[Action::Play(Play::Pinch {
            at: Locator::app(EditorTarget::World(pos)),
            factor: ZoomFactor::new(1.5).unwrap(),
        })])
        .unwrap();
    let viewport = driver.app().open_document().document().main_view.viewport;
    assert_eq!(viewport.zoom, 1.5);
    let screen = active(driver.state(Detail::Concise, None).unwrap())
        .nodes
        .items[0]
        .screen
        .unwrap();
    let corner = Vec2::new(screen[0], screen[1]);
    for (offset, travel) in [
        (Vec2::ZERO, Vec2::ZERO),
        (vec2(100.0, 0.0), vec2(150.0, 0.0)),
    ] {
        let at = driver
            .offscreen()
            .with_app(|app, ui| Locator::app(EditorTarget::World(pos + offset)).find(app, ui))
            .unwrap()
            .point;
        // The canvas and the locator round the product on their own.
        assert!(
            at.distance(corner + travel) < 0.01,
            "{at} is not {travel} from {corner}"
        );
    }
}

/// A report lists 100 nodes over all its graphs, the active graph's first: of 60 in it and 60 in
/// the main graph, all of its own and 40 of the main graph's, 20 omitted. The main graph still
/// stands first, and a list of another kind has its own room.
#[test]
fn a_report_cuts_the_graphs_no_command_acts_on_first() {
    let mut driver = opened(driver(), &[BRIGHTNESS; 60]);
    driver
        .backend
        .with_app(|app, _, _| {
            let convert = app.library().by_name(CONVERT).unwrap().clone();
            let mut compound = Compound::new("Big", Interface::default());
            // Beside its `Inputs` and `Outputs`.
            for _ in 0..58 {
                compound.graph.add_func_node(&convert);
            }
            assert_eq!(compound.graph.iter().count(), 60);
            let id = CompoundId::unique();
            let document = app.document_mut();
            insert_compound(document, id, compound);
            let view = &mut document.main_view;
            view.selected
                .extend(view.node_placements.keys().copied().map(ItemId::Node));
            let graph = GraphId::Compound(id);
            document.navigate(Navigation::Arrange(DockOperation::OpenTab {
                tab: TabRef::Graph(graph),
            }));
            document.activate(graph);
        })
        .unwrap();
    driver.backend.settle("the compound's pane").unwrap();
    let state = driver.state(Detail::Concise, None).unwrap();
    let [main, big] = state.graphs.as_slice() else {
        panic!("{:?}", state.graphs);
    };
    assert_eq!((main.name.as_str(), main.active), ("Main", false));
    assert_eq!((big.name.as_str(), big.active), ("Big", true));
    assert_eq!((big.nodes.items.len(), big.nodes.omitted), (60, None));
    assert_eq!(
        (main.nodes.items.len(), main.nodes.omitted),
        (40, NonZeroUsize::new(20))
    );
    assert_eq!(main.selection.items.len(), 60);
}

/// Two panes whose tabs have one name are ambiguous, and an index picks one, as of a node; one past
/// them is refused, and so is one past the only window.
#[test]
fn an_index_picks_one_of_the_regions_of_a_name() {
    let mut driver = driver();
    driver
        .backend
        .with_app(|app, _, _| {
            let document = app.document_mut();
            let id = CompoundId::unique();
            insert_compound(document, id, Compound::new("Main", Interface::default()));
            let tab = TabRef::Graph(GraphId::Compound(id));
            let group = document.workspace().layout().primary().id();
            for operation in [
                DockOperation::OpenTab { tab },
                DockOperation::MoveTab {
                    tab,
                    to: DockDrop::Split {
                        group,
                        side: SplitSide::Right,
                        size: SplitSize::HALF,
                    },
                },
            ] {
                document.navigate(Navigation::Arrange(operation));
            }
        })
        .unwrap();
    driver.backend.settle("the second pane").unwrap();
    let panes: Vec<Rect> = driver.offscreen().with_app(|app, ui| {
        app.open_document()
            .document()
            .workspace()
            .layout()
            .groups()
            .filter(|group| matches!(group.active_tab(), TabRef::Graph(_)))
            .map(|group| {
                ui.response_for(DockView::pane_id(MainWindow::DOCK_WID, group.id()))
                    .rect
                    .unwrap()
            })
            .collect()
    });
    assert_eq!(panes.len(), 2);
    assert!(panes[0].min.x < panes[1].min.x, "{panes:?}");
    let mut rect =
        |region: &EditorRegion| driver.offscreen().with_app(|app, ui| region.rect(app, ui));
    let main = |nth| EditorRegion::Pane {
        name: "Main".to_owned(),
        nth,
    };
    match rect(&main(None)) {
        Err(DriverError::Locate(LocateError::Ambiguous { matches, .. })) => {
            assert_eq!(matches.len(), 2);
        }
        other => panic!("{other:?}"),
    }
    for (index, pane) in panes.iter().enumerate() {
        assert_eq!(rect(&main(Some(index))).unwrap(), Some(*pane));
    }
    match rect(&main(Some(2))) {
        Err(DriverError::Locate(LocateError::NoNth { count, .. })) => assert_eq!(count, 2),
        other => panic!("{other:?}"),
    }
}

/// A right-click on the empty canvas opens the new-node palette; typed text ranks it, and Enter
/// adds the match the focus is on. That is the best one, and Down moves to the next: "con" ranks
/// Convert (Image) before Concat (System), two names that start with it.
#[test]
fn the_new_node_palette_adds_the_match_enter_lands_on() {
    for (text, keys, added) in [
        ("Convert", &["enter"][..], CONVERT),
        ("con", &["down", "down", "up", "enter"], "Concat"),
    ] {
        let mut driver = opened(driver(), &[BRIGHTNESS]);
        let mut actions = vec![
            Action::Play(Play::Click {
                at: Locator::point(Vec2::new(1200.0, 800.0)),
                button: PointerButton::Right,
                mods: ShortcutMods::NONE,
            }),
            Action::Play(Play::Type(text.to_string())),
        ];
        actions.extend(keys.iter().copied().map(key));
        driver.play_all(&actions).unwrap();
        let names: Vec<String> = active(driver.state(Detail::Concise, None).unwrap())
            .nodes
            .items
            .into_iter()
            .map(|node| node.name)
            .collect();
        assert_eq!(names, [BRIGHTNESS, added], "by name");
    }
}

/// A name no node has is not found, with the names there are, and a port likewise, the whole
/// locator quoted; two nodes of one name are ambiguous, with both places, and `nth` picks one of
/// them; an index past them is refused with the count there is.
#[test]
fn a_node_locator_names_exactly_one_node() {
    let mut driver = opened(driver(), &[BRIGHTNESS, BRIGHTNESS]);
    match driver.play_all(&[click(node("missing"))]) {
        Err(ActFailure {
            ran: 0,
            error: DriverError::Locate(LocateError::NotFound { nearest, .. }),
        }) => {
            assert_eq!(nearest, [BRIGHTNESS, BRIGHTNESS]);
        }
        other => panic!("{other:?}"),
    }
    let port = port(BRIGHTNESS, Side::Out, "imag");
    match driver.play_all(&[click(port.with_nth(1))]) {
        Err(ActFailure {
            ran: 0,
            error: DriverError::Locate(LocateError::NotFound { locator, nearest }),
        }) => {
            assert_eq!(nearest, ["Image"]);
            assert_eq!(
                locator,
                format!(
                    "App(Port {{ node: {BRIGHTNESS:?}, side: Out, port: \"imag\" }}).with_nth(1)"
                )
            );
        }
        other => panic!("{other:?}"),
    }
    match driver.play_all(&[click(node(BRIGHTNESS))]) {
        Err(ActFailure {
            ran: 0,
            error: DriverError::Locate(LocateError::Ambiguous { matches, .. }),
        }) => assert_eq!(matches.len(), 2),
        other => panic!("{other:?}"),
    }
    let nth = |locator: Locator, n: usize| click(locator.with_nth(n));
    let second = driver.play_all(&[nth(node(BRIGHTNESS), 1)]).unwrap();
    assert_eq!(
        second.selection.items,
        [BRIGHTNESS],
        "the second of the two"
    );
    match driver.play_all(&[nth(node(BRIGHTNESS), 2)]) {
        Err(ActFailure {
            ran: 0,
            error: DriverError::Locate(LocateError::NoNth { count, .. }),
        }) => assert_eq!(count, 2),
        other => panic!("{other:?}"),
    }
    let header = header(BRIGHTNESS);
    let first = driver.play_all(&[nth(header, 0)]).unwrap();
    assert_eq!(
        first.selection.items,
        [BRIGHTNESS],
        "the first title of the two"
    );
}

/// A project of these nodes: a Brightness / Contrast, a Frame Event and a ghost node, all three named
/// `Same`, an instance of `Twins`, whose two inputs are both named `in`, and a disabled Preview.
fn project_of_doubles(dir: &Path) -> PathBuf {
    let library = RuntimeLibrary::stock();
    let mut fixture = DocumentFixture::default();
    for name in [BRIGHTNESS, "Frame Event"] {
        let id = fixture.add(library.cur().by_name(name).unwrap());
        let graph = fixture.document.graphs.main_mut();
        graph.find_mut(id).unwrap().name = Some("Same".to_owned());
    }
    let mut ghost = DocumentFixture::missing_node();
    ghost.name = Some("Same".to_owned());
    fixture.add_ghost_node(ghost);
    let input = |id| {
        let decl = InputDecl::optional("in", DataType::Float);
        Numbered::new(PortId::new(id), decl)
    };
    let interface = Interface::new(Ports {
        inputs: vec![input(1), input(2)],
        outputs: Vec::new(),
    });
    let twins = CompoundId::unique();
    insert_compound(
        &mut fixture.document,
        twins,
        Compound::new("Twins", interface),
    );
    fixture.add_instance(twins);
    let preview = fixture.add(library.cur().by_name("Preview").unwrap());
    let graph = fixture.document.graphs.main_mut();
    graph.find_mut(preview).unwrap().disabled = true;
    // Apart, as a covered port takes no press.
    let mut at = Vec2::splat(40.0);
    for id in [0, 1, 2, 3, 4].map(|idx| fixture.node(idx)) {
        fixture = fixture.placed(id, at);
        at.x += 300.0;
    }
    let path = dir.join("doubles.darkroom");
    save(&fixture.document, library.cur(), &path);
    path
}

/// Of the nodes of one name a port is looked up on each: one that has none of the name, or is a
/// ghost, whose ports take no wire, does not hide the one that has it, and only when none does is the
/// first one's miss the answer. Two ports of one name are two places, which `nth` picks among, and
/// an index names one alone.
#[test]
fn a_port_is_found_on_whichever_node_has_it() {
    let dir = TempDir::new("darkroom-driver-doubles");
    let mut driver = driver();
    driver
        .open(&project_of_doubles(dir.path()), OpenMode::InPlace)
        .unwrap();
    let mut find = |locator: Locator| {
        driver
            .offscreen()
            .with_app(|app, ui| locator.find(app, ui).map(|found| found.point))
    };
    for (side, name) in [
        (Side::In, "Contrast"),
        (Side::Out, "Image"),
        (Side::Event, "FPS"),
    ] {
        find(port("Same", side, name)).unwrap();
    }
    match find(port("Same", Side::In, "missing")) {
        Err(LocateError::NotFound { .. }) => {}
        other => panic!("the ghost comes last: {other:?}"),
    }

    let twin = |name| port("Twins", Side::In, name);
    match find(twin("in")) {
        Err(LocateError::Ambiguous { matches, .. }) => assert_eq!(matches.len(), 2),
        other => panic!("{other:?}"),
    }
    let [first, second] = ["0", "1"].map(|idx| find(twin(idx)).unwrap());
    assert!(second.y > first.y, "{first} {second}");
    assert_eq!(find(twin("in").with_nth(0)).unwrap(), first);
    assert_eq!(find(twin("in").with_nth(1)).unwrap(), second);
}

/// An event wire goes from a port of side event to one of side trigger by the names the report gives
/// them, a node's own trigger being `trigger`, and the report then lists it; a filter keeps it for
/// a node at either end. A node says that it is disabled.
#[test]
fn an_event_wire_is_drawn_and_reported_by_name() {
    let dir = TempDir::new("darkroom-driver-event-wire");
    let mut driver = driver();
    driver
        .open(&project_of_doubles(dir.path()), OpenMode::InPlace)
        .unwrap();
    let details = |driver: &mut Driver, name: &str| {
        let nodes = active(driver.state(Detail::Detailed, None).unwrap())
            .nodes
            .items;
        let node = nodes.into_iter().find(|node| node.func == name).unwrap();
        node.details.unwrap()
    };
    let event = details(&mut driver, "Frame Event");
    let preview = details(&mut driver, "Preview");
    assert_eq!(
        (event.events, event.triggers),
        (vec!["Always".to_owned(), "FPS".to_owned()], vec![])
    );
    assert_eq!(
        (preview.events, preview.triggers),
        (vec![], vec![OWN_TRIGGER.to_owned()])
    );
    assert_eq!((event.disabled, preview.disabled), (false, true));

    driver
        .play_all(&[drag(
            port("Same", Side::Event, "FPS"),
            port("Preview", Side::Trigger, OWN_TRIGGER),
        )])
        .unwrap();
    for (filter, wires) in [
        (None, &["Same.FPS => Preview"][..]),
        (Some("Same"), &["Same.FPS => Preview"]),
        (Some("Preview"), &["Same.FPS => Preview"]),
        (Some("Twins"), &[]),
    ] {
        let state = driver.state(Detail::Detailed, filter).unwrap();
        assert_eq!(
            active(state).details.unwrap().event_wires.items,
            wires,
            "{filter:?}"
        );
    }
}

/// A shot lists the nodes of each graph with a pane on screen, each under its graph's name: here two
/// instances of `Outer` in the main graph, and the one node inside it, an instance of `Inner`, beside.
#[test]
fn a_legend_lists_each_graph_on_screen() {
    let mut driver = sized(DisplayKind::TestGpu, UVec2::new(1600, 600));
    let dir = TempDir::new("darkroom-driver-legend");
    driver
        .open(&fixture::nested_preview(dir.path()), OpenMode::InPlace)
        .unwrap();
    driver
        .backend
        .with_app(|app, _, _| {
            let document = app.document_mut();
            let outer = document
                .graphs
                .graphs()
                .find_map(|(id, graph)| match id {
                    GraphId::Compound(_) if graph.iter().any(|node| node.compound().is_some()) => {
                        Some(id)
                    }
                    _ => None,
                })
                .unwrap();
            let tab = TabRef::Graph(outer);
            let group = document.workspace().layout().primary().id();
            for operation in [
                DockOperation::OpenTab { tab },
                DockOperation::MoveTab {
                    tab,
                    to: DockDrop::Split {
                        group,
                        side: SplitSide::Right,
                        size: SplitSize::HALF,
                    },
                },
            ] {
                document.navigate(Navigation::Arrange(operation));
            }
        })
        .unwrap();
    driver.backend.settle("the second pane").unwrap();
    let shot = driver
        .shot(&EditorRegion::Window, NonZeroU32::new(1600).unwrap())
        .unwrap();
    let mut listed: Vec<(&str, &str)> = shot
        .legend
        .iter()
        .map(|node| (node.graph.as_str(), node.name.as_str()))
        .collect();
    listed.sort_unstable();
    assert_eq!(
        listed,
        [
            ("Main", "Outer"),
            ("Main", "Outer"),
            ("Outer", "Inner"),
            ("Outer", "Inputs"),
            ("Outer", "Outputs"),
        ]
    );
}

/// An act stops before the action its caller no longer waits for: the ones before it played, and an
/// answer it queued is gone.
#[test]
fn an_act_stops_where_its_caller_gave_up() {
    let mut driver = opened(driver(), &[BRIGHTNESS, CONVERT]);
    let asked = Cell::new(0);
    let given_up = || {
        asked.set(asked.get() + 1);
        asked.get() == 3
    };
    let answer = Action::Answer(DialogAnswer::Cancel);
    let actions = [answer, click(node(BRIGHTNESS)), click(node(CONVERT))];
    assert!(matches!(
        driver.act(&actions, &given_up),
        Err(ActFailure {
            ran: 2,
            error: DriverError::GivenUp
        })
    ));
    let report = driver.play_all(&[]).unwrap();
    assert_eq!(report.selection.items, [BRIGHTNESS]);
    let left = driver
        .backend
        .with_app(|app, _, _| app.dialogs_mut().drop_unanswered());
    assert_eq!(left.unwrap(), 0);
}

/// What changes the app between two frames shows once the editor settles: the next frame records,
/// though nothing asked for one.
#[test]
fn a_change_of_the_app_shows_after_a_settle() {
    let mut driver = opened(driver(), &[BRIGHTNESS]);
    let screen = |driver: &mut Driver| {
        active(driver.state(Detail::Concise, None).unwrap())
            .nodes
            .items[0]
            .screen
            .unwrap()
    };
    let [x, y, w, h] = screen(&mut driver);
    driver
        .backend
        .with_app(|app, _, _| app.document_mut().main_view.viewport.pan += Vec2::new(30.0, 40.0))
        .unwrap();
    driver.backend.settle("the pan").unwrap();
    assert_eq!(screen(&mut driver), [x + 30.0, y + 40.0, w, h]);
}

/// A press aims where its target takes it: a node under another is refused, its title and its port
/// too, and the click plays nothing; the one on top is not, and once moved off the other is
/// reached again. A point of the canvas panned out of view is off screen.
#[test]
fn a_press_is_refused_where_its_target_is_covered() {
    let mut driver = opened(driver(), &[BRIGHTNESS, CONVERT]);
    let apart = placed(&driver, CONVERT) - placed(&driver, BRIGHTNESS);
    let onto = |by: Vec2| drag(header(BRIGHTNESS), header(BRIGHTNESS).with_offset(by));
    let report = driver.play_all(&[onto(apart)]).unwrap();
    assert_eq!(placed(&driver, BRIGHTNESS), placed(&driver, CONVERT));
    assert_eq!(report.selection.items, [BRIGHTNESS]);
    let port = port(CONVERT, Side::In, "0");
    for covered in [node(CONVERT), header(CONVERT), port] {
        match driver.play_all(&[click(covered)]) {
            Err(ActFailure {
                ran: 0,
                error: DriverError::Locate(LocateError::Refused { reason, .. }),
            }) => assert!(reason.starts_with("another widget covers it"), "{reason}"),
            other => panic!("{other:?}"),
        }
    }
    let state = active(driver.state(Detail::Concise, None).unwrap());
    assert_eq!(state.selection.items, [BRIGHTNESS]);
    driver.play_all(&[click(node(BRIGHTNESS))]).unwrap();
    let report = driver
        .play_all(&[onto(-apart), click(node(CONVERT))])
        .unwrap();
    assert_eq!(report.selection.items, [CONVERT]);

    for away in [1e4, f32::MAX, f32::MIN] {
        let away = Locator::app(EditorTarget::World(Vec2::splat(away)));
        assert!(matches!(
            driver.play_all(&[click(away)]),
            Err(ActFailure {
                error: DriverError::Locate(LocateError::OffScreen { .. }),
                ..
            })
        ));
    }
}

/// Two clicks on a node's title with a key between them stay two clicks: the second waits out
/// the double-click interval whatever came between. A double click there opens its rename field;
/// the caret blinks there, and the session still settles with the field focused.
#[test]
fn a_focused_text_field_still_settles() {
    let mut driver = opened(driver(), &[BRIGHTNESS]);
    let header = || header(BRIGHTNESS);
    driver
        .play_all(&[click(header()), key("escape"), click(header())])
        .unwrap();
    // The click focuses the title, which reads as the node's name too; text typed into it would
    // reach a rename field and replace the selected name, and reaches nothing on the title.
    let typed = driver
        .play_all(&[Action::Play(Play::InsertText("Q".to_string()))])
        .unwrap();
    assert_eq!(
        typed.focus.as_deref(),
        Some(BRIGHTNESS),
        "no rename field opened"
    );

    // A move to undo, then the rename field: it takes its own Ctrl+Z, so the move stays until the
    // field closes and the chord reaches the document again.
    let before = placed(&driver, BRIGHTNESS);
    driver
        .play_all(&[drag(header(), header().with_offset(Vec2::new(120.0, 60.0)))])
        .unwrap();
    let moved = placed(&driver, BRIGHTNESS);
    assert_eq!(moved, before + Vec2::new(120.0, 60.0));

    let report = driver
        .play_all(&[Action::Play(Play::DoubleClick(header()))])
        .unwrap();
    assert_eq!(
        report.focus.as_deref(),
        Some(BRIGHTNESS),
        "the rename field holds the focus"
    );
    driver.play_all(&[key("ctrl+z")]).unwrap();
    assert_eq!(
        placed(&driver, BRIGHTNESS),
        moved,
        "the field took the Ctrl+Z"
    );
    // The field opens with its text selected: the first Escape drops the selection, the second
    // the edit.
    driver
        .play_all(&[key("escape"), key("escape"), key("ctrl+z")])
        .unwrap();
    assert_eq!(
        placed(&driver, BRIGHTNESS),
        before,
        "the closed field leaves it to the document"
    );
}

/// A copied session saves into its copy: the source stays byte for byte as it was. A folder over
/// the copy limit is refused, a single sparse file being enough to make one. The open copy stays
/// through an open that fails, and one folder of copies is left after each open that does not: the
/// open project's, which may be a copy of the copy before or be opened in place, and none once a
/// new document is open.
#[test]
fn a_copied_session_leaves_the_source_alone() {
    let mut driver = driver();
    let dir = TempDir::new("darkroom-driver-copy");
    let path = fixture::project(dir.path(), &[BRIGHTNESS]);
    let original = fs::read(&path).unwrap();
    driver.open(&path, OpenMode::Copy).unwrap();
    driver
        .play_all(&[
            drag(header(BRIGHTNESS), Locator::point(Vec2::new(900.0, 700.0))),
            key("ctrl+s"),
        ])
        .unwrap();
    let state = driver.state(Detail::Concise, None).unwrap();
    assert!(!state.dirty, "saved: {state:?}");
    let copy = PathBuf::from(state.document.unwrap());
    assert!(copy.starts_with(driver.session_dir()), "{}", copy.display());
    assert_ne!(fs::read(&copy).unwrap(), original, "the copy took the move");
    assert_eq!(
        fs::read(&path).unwrap(),
        original,
        "the source is as it was"
    );

    let filler = dir.join("filler.bin");
    fs::create(&filler)
        .unwrap()
        .set_len(COPY_LIMIT.bytes + 1)
        .unwrap();
    match driver.open(&path, OpenMode::Copy) {
        Err(DriverError::FolderTooLarge { folder, limit }) => {
            assert_eq!((folder.as_path(), limit), (dir.path(), COPY_LIMIT));
        }
        other => panic!("{other:?}"),
    }

    let copies = |driver: &Driver| -> Vec<PathBuf> {
        fs::read_dir(driver.session_dir())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                let name = path.file_name().unwrap().to_str().unwrap();
                name.starts_with("project-")
            })
            .collect()
    };
    let document = |driver: &mut Driver| {
        PathBuf::from(
            driver
                .state(Detail::Concise, None)
                .unwrap()
                .document
                .unwrap(),
        )
    };
    let saved = fs::read(&copy).unwrap();
    let bad = TempDir::new("darkroom-driver-copy-bad");
    let bad = bad.join("bad.darkroom");
    fs::create_dir_all(bad.parent().unwrap()).unwrap();
    fs::write(&bad, "(").unwrap();
    assert!(matches!(
        driver.open(&bad, OpenMode::Copy),
        Err(DriverError::Open(DrivenOpenError::NotOpened { .. }))
    ));
    assert_eq!(document(&mut driver), copy);
    assert_eq!(fs::read(&copy).unwrap(), saved);
    assert_eq!(copies(&driver), [copy.parent().unwrap()]);

    driver.open(&copy, OpenMode::Copy).unwrap();
    let second = document(&mut driver);
    assert_ne!(second, copy);
    assert_eq!(copies(&driver), [second.parent().unwrap()]);
    driver.open(&second, OpenMode::InPlace).unwrap();
    assert_eq!(fs::read(&second).unwrap(), saved);
    assert_eq!(copies(&driver), [second.parent().unwrap()]);
    driver.new_document().unwrap();
    assert_eq!(copies(&driver), Vec::<PathBuf>::new());
}

/// The walk of a project's folder stops past either limit, three empty files and a folder being
/// four entries, and steps over a link to nothing and a socket, which the copy then lacks.
#[test]
fn a_copy_stops_at_the_limit_and_steps_over_what_no_document_reads() {
    let dir = TempDir::new("darkroom-driver-walk");
    fs::create_dir(dir.join("sub")).unwrap();
    for name in ["a", "b", "sub/c"] {
        fs::write(dir.join(name), "").unwrap();
    }
    fs::symlink(dir.join("nothing"), dir.join("dead")).unwrap();
    make_socket(&dir.join("sock"));
    let of = |bytes, entries| ProjectFiles::of(dir.path(), CopyLimit { bytes, entries });
    assert!(matches!(
        of(0, 3),
        Err(DriverError::FolderTooLarge { limit, .. }) if limit.entries == 3
    ));
    let mut files = of(0, 4).unwrap();
    files.files.sort_unstable();
    assert_eq!(files.folders, [Path::new("sub")]);
    assert_eq!(
        files.files,
        [
            Path::new("a"),
            Path::new("b"),
            Path::new("sub").join("c").as_path()
        ]
    );
    fs::write(dir.join("b"), "xy").unwrap();
    assert_eq!(of(2, 4).unwrap().bytes, 2);
    assert!(matches!(
        of(1, 4),
        Err(DriverError::FolderTooLarge { limit, .. }) if limit.bytes == 1
    ));

    let copy = TempDir::new("darkroom-driver-walked");
    of(2, 4).unwrap().copy(dir.path(), copy.path()).unwrap();
    assert_eq!(fs::read(copy.join("b")).unwrap(), b"xy");
    assert!(fs::exists(copy.join("sub/c")));
    assert!(!fs::exists(copy.join("dead")));
    assert!(!fs::exists(copy.join("sock")));
}

/// A drag whose target is not found fails before any input goes in, so the next click finds no
/// button held; a pinch by no positive factor is refused, not dropped; and the error an
/// unanswered dialog logs during `act` reaches the next `state`. An answer lives for the act that
/// queued it, one that fails included: the next act's dialog finds none left.
///
/// Alone in its process: tracing caches for every thread whether a callsite's lines are wanted,
/// which a test without this one's subscriber would answer with no.
#[test]
fn a_failed_action_leaves_nothing_held_and_the_log_reaches_state() {
    alone(|| {
        let log = LogRing::default();
        let _tracing = subscriber::set_default(log.logger());
        let mut driver = logged(log);
        let dir = TempDir::new("darkroom-driver-failed");
        let path = fixture::project(dir.path(), &[BRIGHTNESS]);
        driver.open(&path, OpenMode::Copy).unwrap();
        assert!(matches!(
            driver.play_all(&[drag(node(BRIGHTNESS), node("missing"))]),
            Err(ActFailure {
                ran: 0,
                error: DriverError::Locate(LocateError::NotFound { .. })
            })
        ));
        let report = driver.play_all(&[click(node(BRIGHTNESS))]).unwrap();
        assert_eq!(report.selection.items, [BRIGHTNESS]);

        let answer = || Action::Answer(DialogAnswer::Path(dir.join("other.darkroom")));
        assert!(matches!(
            driver.play_all(&[answer(), click(Locator::text("missing"))]),
            Err(ActFailure { ran: 1, .. })
        ));
        driver.play_all(&[key("ctrl+o")]).unwrap();
        let log = driver.state(Detail::Concise, None).unwrap().log;
        assert_eq!(
            log,
            [
                "ERROR darkroom::gui::dialogs: a dialog asked to open a project, and no queued answer was left"
            ]
        );
        assert_eq!(
            driver
                .play_all(&[answer(), answer()])
                .unwrap()
                .unused_answers,
            2
        );
    });
}

/// A copy that would break the project is refused: a document whose relative path climbs out of
/// its folder, which would name another file beside the copy, and a link to a folder inside the
/// project, which could copy the folder into itself. In place, the first opens, and a document
/// that does not load is refused with the line the editor shows. A refused open leaves the editor
/// on the project it had; a new document has no file and no nodes.
#[test]
fn a_folder_a_copy_would_break_is_refused() {
    let mut driver = driver();
    let dir = TempDir::new("darkroom-driver-break");
    let path = fixture::project(dir.path(), &["Load Image"]);
    let mut document = io_document::load(&path).unwrap().document.document;
    let node_id = document.graphs.main().iter().next().unwrap().node_id;
    document.graphs.main_mut().set_input_binding(
        InputPort::new(node_id, PortId::new(1)),
        Binding::Const(ConstValue::FsPath("../x.tiff".to_string())),
    );
    io_document::test_internals::write_unchecked(&document, &path);
    match driver.open(&path, OpenMode::Copy) {
        Err(DriverError::PathsLeaveFolder { paths, .. }) => assert_eq!(paths, ["../x.tiff"]),
        other => panic!("{other:?}"),
    }
    driver.open(&path, OpenMode::InPlace).unwrap();
    let first = path;

    let path = fixture::project(dir.path(), &[BRIGHTNESS]);
    fs::symlink_dir(dir.path(), dir.join("loop")).unwrap();
    match driver.open(&path, OpenMode::Copy) {
        Err(DriverError::LinkedFolder { path }) => assert_eq!(path, dir.join("loop")),
        other => panic!("{other:?}"),
    }

    let missing = dir.join("missing.darkroom");
    let said = match driver.open(&missing, OpenMode::InPlace) {
        Err(DriverError::Open(DrivenOpenError::NotOpened { path, line })) => {
            assert_eq!(path, missing);
            assert!(line.starts_with("load failed: "), "{line}");
            line
        }
        other => panic!("{other:?}"),
    };
    let state = driver.state(Detail::Concise, None).unwrap();
    assert_eq!(state.notes, [Note::Error(said)]);
    assert_eq!(
        state.document.as_deref(),
        first.to_str(),
        "the refused opens leave the editor on the one that opened"
    );

    driver.new_document().unwrap();
    let state = driver.state(Detail::Concise, None).unwrap();
    assert_eq!(
        (&state.document, state.active().nodes.items.len()),
        (&None, 0)
    );
}

/// A shot of the whole 400 × 380 window, tall enough to hold the node whole on the canvas, is the
/// frame: the canvas's ground and the node's body show the theme's colours exactly, and the
/// legend's node rect is the rect `state` reports, as the scale is 1. A `max_side` of 100 scales
/// it to 100 × 95 and the legend by 1/4, exactly. A node's shot is its body as the canvas shows
/// it, (40, 119) to (317, 352), with 24 px around it, clamped to the window and rounded out:
/// (16, 95) to (341, 376), 325 × 281, the body at (24, 24) in it. A rect of the canvas at the
/// node's place, 100 × 50 at zoom 1, starts at the body's corner, and one past the window, of
/// negative size or whose far edge overflows an `f32` is empty. A pane's shot is its rect, rounded out; a name no visible tab shows
/// lists those that are. The CPU display lays the node out where the GPU one does, and has no
/// shots and no device to lose.
#[test]
fn a_shot_is_the_frame_with_a_legend_of_what_it_shows() {
    let window = UVec2::new(400, 380);
    let mut driver = sized(DisplayKind::TestGpu, window);
    let dir = TempDir::new("darkroom-driver-shot");
    let path = fixture::project(dir.path(), &[BRIGHTNESS]);
    driver.open(&path, OpenMode::Copy).unwrap();
    let screen = active(driver.state(Detail::Concise, None).unwrap())
        .nodes
        .items[0]
        .screen
        .unwrap();
    assert_eq!(screen, [40.0, 119.0, 277.0, 233.0]);

    let theme = Theme::new(ColorScheme::Dark);
    let whole = driver
        .shot(&EditorRegion::Window, NonZeroU32::new(400).unwrap())
        .unwrap();
    assert_eq!(whole.size, window);
    assert_eq!(whole.legend[0].name, BRIGHTNESS);
    assert_eq!(whole.legend[0].rect, screen);
    let pixels = decode(&whole.png);
    assert_eq!(
        pixels.texel(UVec2::new(380, 130)),
        theme.canvas.bg.to_srgba8(),
        "the canvas"
    );
    assert_eq!(
        pixels.texel(UVec2::new(250, 240)),
        theme.card.fill.to_srgba8(),
        "the body"
    );
    assert_eq!(fs::read(&whole.path).unwrap(), whole.png);
    assert!(
        whole.path.ends_with("shots/001-window.png"),
        "{}",
        whole.path.display()
    );

    let quarter = driver
        .shot(&EditorRegion::Window, NonZeroU32::new(100).unwrap())
        .unwrap();
    assert_eq!(quarter.size, UVec2::new(100, 95));
    assert_eq!(decode(&quarter.png).size(), UVec2::new(100, 95));
    assert_eq!(quarter.legend[0].rect, screen.map(|v| v / 4.0));
    let ports = |shot: &Shot| {
        shot.legend[0]
            .inputs
            .iter()
            .chain(&shot.legend[0].outputs)
            .map(|port| (port.name.clone(), port.rect))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ports(&quarter),
        ports(&whole)
            .into_iter()
            .map(|(name, rect)| (name, rect.map(|v| v / 4.0)))
            .collect::<Vec<_>>()
    );

    let node = driver
        .shot(
            &EditorRegion::Node {
                node: BRIGHTNESS.to_string(),
                nth: None,
            },
            NonZeroU32::new(1000).unwrap(),
        )
        .unwrap();
    assert_eq!(NODE_MARGIN, 24.0);
    assert_eq!(node.size, UVec2::new(325, 281));
    assert_eq!(node.legend[0].rect[..2], [24.0, 24.0]);
    assert!(
        node.path
            .ends_with("shots/003-node-brightness---contrast.png")
    );

    let corner = placed(&driver, BRIGHTNESS);
    let world = driver
        .shot(
            &EditorRegion::World(Rect::new(corner.x, corner.y, 100.0, 50.0)),
            NonZeroU32::new(1000).unwrap(),
        )
        .unwrap();
    assert_eq!(world.size, UVec2::new(100, 50));
    assert_eq!(world.legend[0].rect, [0.0, 0.0, 100.0, 50.0]);
    for none in [
        Rect::new(1e4, 1e4, 10.0, 10.0),
        Rect::new(corner.x, corner.y, -10.0, 10.0),
        Rect::new(3e38, 0.0, 3e38, 10.0),
    ] {
        assert!(matches!(
            driver.shot(&EditorRegion::World(none), NonZeroU32::new(1000).unwrap()),
            Err(DriverError::EmptyRegion { .. })
        ));
    }
    // The title: a short window cuts the footer a node's locator presses.
    let settled = driver.play_all(&[click(header(BRIGHTNESS))]);
    assert!(settled.is_ok(), "settled after the failure: {settled:?}");

    let rect = driver
        .offscreen()
        .with_app(|app, ui| {
            let layout = app.open_document().document().workspace().layout();
            ui.response_for(DockView::pane_id(
                MainWindow::DOCK_WID,
                layout.primary().id(),
            ))
            .rect
        })
        .unwrap();
    let pane = driver
        .shot(
            &EditorRegion::Pane {
                name: "Main".to_string(),
                nth: None,
            },
            NonZeroU32::new(1000).unwrap(),
        )
        .unwrap();
    let rounded = rect.max().ceil() - rect.min.floor();
    assert_eq!(pane.size.as_vec2(), rounded, "{rect:?}");
    match driver.shot(
        &EditorRegion::Pane {
            name: "missing".to_string(),
            nth: None,
        },
        NonZeroU32::new(1000).unwrap(),
    ) {
        Err(DriverError::Locate(LocateError::NotFound { nearest, .. })) => {
            assert_eq!(nearest, ["Main"]);
        }
        other => panic!("{other:?}"),
    }

    // At 1.5 a rect of 100 × 50 is 150 × 75 px, its edges on whole pixels from an even corner.
    driver
        .play_all(&[Action::Play(Play::Pinch {
            at: Locator::app(EditorTarget::World(corner)),
            factor: ZoomFactor::new(1.5).unwrap(),
        })])
        .unwrap();
    let even = (corner / 2.0).round() * 2.0;
    let world = driver
        .shot(
            &EditorRegion::World(Rect::new(even.x, even.y, 100.0, 50.0)),
            NonZeroU32::new(1000).unwrap(),
        )
        .unwrap();
    assert_eq!(world.size, UVec2::new(150, 75));

    let mut cpu = sized(DisplayKind::Cpu, window);
    cpu.open(&path, OpenMode::Copy).unwrap();
    assert_eq!(
        active(cpu.state(Detail::Concise, None).unwrap())
            .nodes
            .items[0]
            .screen,
        Some(screen)
    );
    assert!(matches!(
        cpu.shot(&EditorRegion::Window, NonZeroU32::new(100).unwrap()),
        Err(DriverError::NoGpu)
    ));
    assert!(matches!(
        cpu.play_all(&[Action::LoseDevice]),
        Err(ActFailure {
            ran: 0,
            error: DriverError::NoGpu
        })
    ));
}

/// View ▸ Copy View as Image puts an image on the clipboard, which then holds no text; View ▸
/// Save View as PNG… writes the scripted answer with the extension added, and the file holds the
/// window as a shot of it shows it.
#[test]
fn the_view_menu_copies_and_saves_the_window() {
    let dir = TempDir::new("darkroom-driver-view");
    let mut driver = opened(small(DisplayKind::TestGpu), &[BRIGHTNESS]);
    let view = || click(Locator::text("View".to_string()));

    driver.offscreen().harness_mut().set_clipboard_text("text");
    driver
        .play_all(&[
            view(),
            click(Locator::text("Copy View as Image".to_string())),
        ])
        .unwrap();
    assert_eq!(driver.offscreen().harness_mut().clipboard_text(), None);

    driver
        .play_all(&[
            Action::Answer(DialogAnswer::Path(dir.join("view"))),
            view(),
            click(Locator::text("Save View as PNG…".to_string())),
        ])
        .unwrap();
    let state = driver.state(Detail::Concise, None).unwrap();
    assert_eq!((state.notes, state.log), (vec![], Vec::<String>::new()));
    let saved = decode(&fs::read(dir.join("view.png")).unwrap());
    let shot = driver
        .shot(&EditorRegion::Window, NonZeroU32::new(400).unwrap())
        .unwrap();
    assert_eq!(saved, decode(&shot.png));
}

/// A node put in place of one that ran reads as not run, in the report as on the canvas. The one
/// that ran missed its input 1, `Image`.
#[test]
fn a_replaced_node_reports_no_run() {
    let mut driver = opened(driver(), &[BRIGHTNESS]);
    let replaced = node_id(&driver, BRIGHTNESS);
    let runs = |driver: &mut Driver| {
        let state = driver.state(Detail::Detailed, None).unwrap();
        let nodes = state.active().nodes.items.iter();
        nodes
            .map(|node| node.details.as_ref().unwrap().run.clone())
            .collect::<Vec<_>>()
    };
    driver
        .backend
        .with_app(move |app, _, _| {
            let library = RuntimeLibrary::stock();
            let document = app.document_mut().clone();
            app.worker_record_mut().complete(
                &document,
                library.cur(),
                RunSummary {
                    nodes: vec![NodeStatus {
                        program_id: ProgramId::from(replaced),
                        status: Some(NodeExecStatus::MissingInputs {
                            ports: vec![PortId::new(1)],
                        }),
                        ram_bytes: 0,
                    }],
                    ..RunSummary::default()
                },
                &mut StatusLog::default(),
            );
        })
        .unwrap();
    let missing = NodeRun::MissingInputs {
        ports: vec!["Image".to_owned()],
    };
    assert_eq!(runs(&mut driver), [missing]);

    driver
        .backend
        .with_app(move |app, _, _| {
            let library = RuntimeLibrary::stock();
            let convert = Node::from(library.cur().by_name(CONVERT).unwrap());
            let document = app.document_mut();
            let plan =
                ReplacePlan::propose(document, GraphId::Main, library.cur(), replaced, convert);
            plan.unwrap()
                .intent()
                .commit(
                    document,
                    GraphId::Main,
                    library.cur(),
                    &mut Landing::default(),
                )
                .unwrap();
        })
        .unwrap();
    assert_eq!(runs(&mut driver), [NodeRun::NotRun]);
}

/// A lost device is replaced before the next frame paints, and the window's own textures are made
/// again on the new one: a shot after the loss is the window as the shot before it showed it. The
/// fixture has run nothing, so it shows no preview. The action loses the device and settles on the
/// new one.
#[test]
fn a_lost_device_is_replaced_and_the_editor_paints_as_before() {
    let mut driver = opened(small(DisplayKind::IsolatedTestGpu), &[BRIGHTNESS]);
    let before = decode(
        &driver
            .shot(&EditorRegion::Window, NonZeroU32::new(400).unwrap())
            .unwrap()
            .png,
    );

    driver.offscreen().lose_device().unwrap();
    assert!(driver.offscreen().is_device_lost());
    let after = decode(
        &driver
            .shot(&EditorRegion::Window, NonZeroU32::new(400).unwrap())
            .unwrap()
            .png,
    );
    assert!(!driver.offscreen().is_device_lost());
    assert_eq!(after, before);

    driver.play_all(&[Action::LoseDevice]).unwrap();
    assert!(!driver.offscreen().is_device_lost());
    let again = decode(
        &driver
            .shot(&EditorRegion::Window, NonZeroU32::new(400).unwrap())
            .unwrap()
            .png,
    );
    assert_eq!(again, before);
}

/// A lost device takes every preview's textures, and the store makes them again from the sources
/// it keeps: after the loss settles, each preview's thumbnail is resident on the new device at its
/// source's size, and the viewer on screen asks for its full texture again, which lands there too.
/// Each image publishes its source once, not once a frame until its card lands.
#[test]
fn a_lost_device_takes_the_previews_and_they_convert_again() {
    let mut driver = small(DisplayKind::IsolatedTestGpu);
    run_manually(&mut driver);
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("sample/sample.darkroom");
    driver.open(&sample, OpenMode::Copy).unwrap();
    driver.play_all(&[key("ctrl+r")]).unwrap();
    wait_run(&mut driver).unwrap();
    let nodes = ["Preview Adjusted", "Preview Astro", "Preview Blend"]
        .map(|name| ProgramId::from(node_id(&driver, name)));
    let adjusted = nodes[0];
    // Each preview: its thumbnail ready, its full texture landed, its source's size.
    let shown = |driver: &Driver| {
        nodes.map(|node| {
            let image = driver
                .app()
                .previews()
                .get(node)
                .and_then(StoredContent::image)
                .expect("each preview shows an image");
            (
                image.preview.handle.state() == ImageState::Ready,
                image.is_full_ready(),
                image.preview.native_size,
            )
        })
    };
    let lena = UVec2::new(895, 551);
    let astro = UVec2::new(100, 100);

    let expected = [
        (true, true, lena),
        (true, false, astro),
        (true, false, lena),
    ];

    driver
        .backend
        .with_app(move |app, _, _| app.document_mut().navigate(Navigation::ViewNode(adjusted)))
        .unwrap();
    driver.backend.settle("the viewer").unwrap();
    assert_eq!(shown(&driver), expected);

    let publishes = |driver: &Driver| driver.app().previews().publishes();
    let before = publishes(&driver);
    // Every preview of the sample, those inside its compounds' instances included.
    let images = u64::try_from(driver.app().previews().image_count()).unwrap();
    driver.play_all(&[Action::LoseDevice]).unwrap();
    assert!(!driver.offscreen().is_device_lost());
    assert_eq!(
        publishes(&driver) - before,
        images,
        "each image publishes once, however many frames its conversion takes"
    );
    assert_eq!(shown(&driver), expected, "every texture comes back");
}

/// A run names an input its node refuses as the canvas does: a new Load Image has no file yet, and
/// a Tile Size wired from a Random of −1 to −1 is below 0.
#[test]
fn a_failed_node_names_the_input_at_fault() {
    let library = RuntimeLibrary::stock();
    let func = |name| library.cur().by_name(name).unwrap().clone();
    let mut fixture = DocumentFixture::default();
    let [load, random, config] =
        ["Load Image", "Random", "Build Background Config"].map(|name| fixture.add(&func(name)));
    // The empty path is what the editor places a Load Image with.
    for (node, port, value) in [
        (load, 1, ConstValue::FsPath(String::new())),
        (random, 1, ConstValue::Float(-1.0)),
        (random, 2, ConstValue::Float(-1.0)),
    ] {
        fixture.document.graphs.main_mut().set_input_binding(
            InputPort::new(node, PortId::new(port)),
            Binding::Const(value),
        );
    }
    let tile_size = func("Build Background Config").inputs()[0].id;
    fixture.wire(
        OutputPort::new(random, PortId::new(1)),
        InputPort::new(config, tile_size),
    );
    for node in [load, config] {
        let preview = fixture.add(&func("Preview"));
        fixture.wire(
            OutputPort::new(node, PortId::new(1)),
            InputPort::new(preview, PortId::new(1)),
        );
    }
    let dir = TempDir::new("darkroom-driver-refused");
    let path = dir.join("refused.darkroom");
    save(&fixture.document, library.cur(), &path);

    let mut driver = driver();
    driver.open(&path, OpenMode::InPlace).unwrap();
    wait_run(&mut driver).unwrap();
    let state = driver.state(Detail::Detailed, None).unwrap();
    let failed: Vec<(String, String)> = active(state)
        .nodes
        .items
        .into_iter()
        .filter_map(|node| match node.details.unwrap().run {
            NodeRun::Failed { message } => Some((node.name, message.unwrap())),
            _ => None,
        })
        .collect();
    assert_eq!(
        failed,
        [
            (
                "Build Background Config",
                "\"Tile Size\" must be a whole number of at least 0, got -1"
            ),
            ("Load Image", "\"Path\" names no file yet"),
        ]
        .map(|(node, message)| (node.to_owned(), message.to_owned()))
    );
}

/// The extension names the format: a `.darkroomz` project saves zipped, and Save As to a bare
/// name keeps the open project's format, so a copy of it is zipped too. A `.darkroom` name, the
/// dialog's plain file type, writes plain RON, and a bare name from the menu's Save As… then
/// keeps that.
#[test]
fn a_save_writes_the_format_its_extension_names() {
    let mut driver = driver();
    let dir = TempDir::new("darkroom-driver-format");
    let fixture = fixture::project(dir.path(), &[BRIGHTNESS]);
    let path = dir.join("scene.darkroomz");
    save(
        &io_document::load(&fixture).unwrap().document.document,
        RuntimeLibrary::stock().cur(),
        &path,
    );
    driver.open(&path, OpenMode::InPlace).unwrap();
    let zipped = |path: &Path| fs::read(path).unwrap().starts_with(b"PK");
    assert!(zipped(&path), "premise: the project is zipped");

    driver
        .play_all(&[
            drag(header(BRIGHTNESS), Locator::point(Vec2::new(900.0, 700.0))),
            key("ctrl+s"),
        ])
        .unwrap();
    assert!(zipped(&path), "the save kept the zipped format");

    let save_as = |driver: &mut Driver, name: &str| {
        let report = driver
            .play_all(&[
                Action::Answer(DialogAnswer::Path(dir.join(name))),
                key("ctrl+shift+s"),
            ])
            .unwrap();
        assert_eq!(report.unused_answers, 0, "the save took it");
    };
    save_as(&mut driver, "copy");
    assert!(
        zipped(&dir.join("copy.darkroomz")),
        "a bare name keeps the open project's format"
    );
    save_as(&mut driver, "plain.darkroom");
    let plain = dir.join("plain.darkroom");
    assert!(!zipped(&plain), "the plain file type writes plain RON");

    driver
        .play_all(&[
            Action::Answer(DialogAnswer::Path(dir.join("again"))),
            click(Locator::text("File".to_string())),
            // The row shows the platform's own chord: Ctrl+Shift+S here, ⌘⇧S on macOS.
            click(Locator::text(format!(
                "Save As… {}",
                Command::SaveDocumentAs.chord_keys()
            ))),
        ])
        .unwrap();
    let again = dir.join("again.darkroom");
    assert!(
        !zipped(&again),
        "and a bare name then keeps the plain format"
    );
    assert_eq!(
        io_document::load(&again).unwrap().document.document,
        io_document::load(&dir.join("copy.darkroomz"))
            .unwrap()
            .document
            .document
    );
}

/// A preview two compounds down runs once per instance of the outer one and publishes under its
/// path of three ids, the outer instance, the inner and the preview; each instance of the outer
/// one shows what its inside came to. The driver's state lists each graph, the main one first.
#[test]
fn a_preview_inside_nested_compounds_publishes_under_its_path() {
    let mut driver = driver();
    run_manually(&mut driver);
    let dir = TempDir::new("darkroom-driver-nested");
    let path = fixture::nested_preview(dir.path());
    driver.open(&path, OpenMode::InPlace).unwrap();
    driver.play_all(&[key("ctrl+r")]).unwrap();
    wait_run(&mut driver).unwrap();

    let app = driver.app();
    let graphs = &app.open_document().document().graphs;
    // The one instance in `graph`, and the compound it places.
    let instance_in = |graph: GraphId| {
        let node = graphs
            .graph(graph)
            .iter()
            .find(|node| node.compound().is_some())
            .expect("the graph places a compound");
        (node.node_id, GraphId::Compound(node.compound().unwrap()))
    };
    let mut outers: Vec<NodeId> = graphs
        .main()
        .iter()
        .filter(|node| {
            node.compound()
                .is_some_and(|id| graphs.compound(id).unwrap().decl.name == "Outer")
        })
        .map(|node| node.node_id)
        .collect();
    outers.sort_unstable();
    assert_eq!(outers.len(), 2);
    let outer_graph = GraphId::Compound(graphs.main().find(outers[0]).unwrap().compound().unwrap());
    let (inner, inner_graph) = instance_in(outer_graph);
    let scope = graphs.scope(app.library(), inner_graph);
    let preview = graphs
        .graph(inner_graph)
        .iter()
        .find(|node| scope.title(node) == "Preview")
        .unwrap()
        .node_id;
    for outer in outers {
        let id = ProgramId::new(&[outer, inner, preview]);
        let shown = app.previews().get(id).and_then(StoredContent::message);
        assert!(
            matches!(shown, Some(PreviewMessage::Text(text)) if text == fixture::NESTED_PREVIEW_VALUE.to_string()),
            "{id:?} shows {shown:?}"
        );
        assert!(
            matches!(
                run_status(app, ProgramId::from(outer)),
                ExecStatus::Executed(_)
            ),
            "{outer:?} shows its inside ran"
        );
    }

    let state = driver.state(Detail::Concise, None).unwrap();
    let names: Vec<(&str, bool)> = state
        .graphs
        .iter()
        .map(|graph| (graph.name.as_str(), graph.active))
        .collect();
    assert_eq!(names[0], ("Main", true), "the main graph first, and active");
    let mut compounds = names[1..].to_vec();
    compounds.sort_unstable();
    assert_eq!(compounds, [("Inner", false), ("Outer", false)]);
    assert_eq!(
        state.graphs[0].nodes.items.len(),
        2,
        "the two instances of `Outer`"
    );
}

/// A device takes a window up to its limit per side, on either side; one pixel past it is the
/// error, not palantir's panic on the target.
#[test]
fn a_window_past_the_device_limit_is_refused() {
    let check = |x, y| offscreen::check_window(UVec2::new(x, y), 4096);
    assert!(check(4096, 4096).is_ok());
    for (x, y) in [(4097, 1), (1, 4097)] {
        let error = check(x, y).unwrap_err();
        assert!(
            matches!(error, DriverError::WindowTooLarge { size, limit: 4096 } if size == UVec2::new(x, y)),
            "{error:?}"
        );
    }
    assert_eq!(
        check(4097, 1).unwrap_err().to_string(),
        "a window of 4097x1 is past this GPU's 4096 pixels a side; ask for a smaller one"
    );
}

/// The sample project runs to completion, and each preview shows an image of its input's size:
/// the TIFF's 895 × 551 after Brightness / Contrast and after Blend, and the FITS frame's
/// 100 × 100 after Auto Stretch. Preview Denoised, whose input is a ghost wire from the ghost
/// node Denoise, runs with the input unbound and shows nothing. The two instances of Adjust show
/// the TIFF after the Brightness / Contrast inside them, and the instance of the library's
/// Stretch the FITS frame stretched. The Auto Stretch inside Stretch and the one in the main
/// graph read one frame with one method, and the Brightness / Contrast inside Adjust and the one
/// in the main graph one image with one setting, so in each pair one takes the other's values and
/// reports cached.
#[test]
fn the_sample_project_runs_to_its_previews() {
    let mut driver = driver();
    run_manually(&mut driver);
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("sample/sample.darkroom");
    driver.open(&sample, OpenMode::Copy).unwrap();
    // A run that ends while a later action of the batch plays is still the batch's run.
    driver
        .play_all(&[
            key("ctrl+r"),
            Action::Play(Play::Hover(Locator::point(Vec2::ZERO))),
        ])
        .unwrap();
    wait_run(&mut driver).unwrap();

    let state = driver.state(Detail::Detailed, None).unwrap();
    // Each reads what a node inside an instance reads, under one digest, so whichever the run
    // reaches second takes the other's values: the node, or the instance as a whole.
    let twinned = [
        "Adjust A",
        "Adjust B",
        "Auto Stretch",
        "Brightness / Contrast",
        "Stretch",
    ];
    for node in &state.active().nodes.items {
        let name = node.name.as_str();
        match node.details.as_ref().unwrap().run {
            // It feeds no sink, so it runs once the events start.
            NodeRun::NotRun if name == "Frame Event" => {}
            NodeRun::Executed { .. } => {}
            NodeRun::Cached if twinned.contains(&name) => {}
            ref run => panic!("{name}: {run:?}"),
        }
    }
    let mut sizes: Vec<(String, Option<UVec2>)> = state
        .active()
        .nodes
        .items
        .iter()
        .filter(|node| node.name.starts_with("Preview"))
        .map(|node| {
            let shown = driver
                .app()
                .previews()
                .get(ProgramId::from(node_id(&driver, &node.name)))
                .and_then(StoredContent::image)
                .map(|image| image.preview.native_size);
            (node.name.clone(), shown)
        })
        .collect();
    sizes.sort_by(|a, b| a.0.cmp(&b.0));
    let lena = UVec2::new(895, 551);
    assert_eq!(
        sizes,
        [
            ("Preview Adjust A".to_string(), Some(lena)),
            ("Preview Adjust B".to_string(), Some(lena)),
            ("Preview Adjusted".to_string(), Some(lena)),
            ("Preview Astro".to_string(), Some(UVec2::new(100, 100))),
            ("Preview Blend".to_string(), Some(lena)),
            ("Preview Denoised".to_string(), None),
            ("Preview Stretch".to_string(), Some(UVec2::new(100, 100))),
        ]
    );
    // Every preview shows its value as it is: a saved Display reads Linear, the default.
    let document = driver.app().open_document().document();
    for node in state
        .active()
        .nodes
        .items
        .iter()
        .filter(|n| n.name.starts_with("Preview"))
    {
        let program_id = ProgramId::from(node_id(&driver, &node.name));
        assert_eq!(
            document.preview_stretch(program_id),
            DisplayStretch::Linear,
            "{}",
            node.name
        );
    }
    let main = state.active();
    let [
        GhostNodeSummary {
            name,
            screen,
            reason,
            was,
        },
    ] = main.ghost_nodes.items.as_slice()
    else {
        panic!("{:?}", main.ghost_nodes);
    };
    assert_eq!(
        (name.as_str(), reason.as_str(), was.as_deref()),
        (
            "Denoise",
            "the library holds no func under its id",
            Some("Denoise")
        )
    );
    assert!(screen.is_some(), "in view");
    assert_eq!(
        main.ghosts.items,
        [
            "Denoise.Image -> Preview Denoised.Value",
            "Load Astro Image.Image -> Denoise.Image",
            "const Float(0.8) -> Denoise.Strength",
        ]
    );

    // A filter keeps the ghosts with a node it names at either end.
    let ghosts = main.ghosts.items.clone();
    for (filter, kept) in [
        ("Preview Denoised", &ghosts[..1]),
        ("Load Astro Image", &ghosts[1..2]),
        ("Denoise", &*ghosts),
        ("no such node", &[]),
    ] {
        let state = driver.state(Detail::Concise, Some(filter)).unwrap();
        assert_eq!(state.active().ghosts.items, kept, "{filter}");
    }

    let report = driver.play_all(&[click(node("Denoise"))]).unwrap();
    assert_eq!(
        report.selection.items,
        ["Denoise"],
        "a ghost node is selected"
    );
    let port = port("Denoise", Side::In, "Image");
    assert!(matches!(
        driver.play_all(&[click(port)]),
        Err(ActFailure {
            error: DriverError::Locate(LocateError::Refused { .. }),
            ..
        })
    ));
}

/// Each node's name and how its last run went, an execution's time left out.
fn runs(driver: &mut Driver) -> Vec<(String, NodeRun)> {
    let state = driver.state(Detail::Detailed, None).unwrap();
    let nodes = active(state).nodes.items.into_iter();
    nodes
        .map(|node| {
            let run = match node.details.unwrap().run {
                NodeRun::Executed { .. } => EXECUTED,
                run => run,
            };
            (node.name, run)
        })
        .collect()
}

/// What [`runs`] gives of a graph whose nodes ran as `runs` says.
fn expected(runs: &[(&str, NodeRun)]) -> Vec<(String, NodeRun)> {
    runs.iter()
        .map(|(name, run)| ((*name).to_owned(), run.clone()))
        .collect()
}

/// In On Change, the start, an open runs the previews that are not disabled and nothing else: the
/// Save Image fed nothing, which a run of every sink would fail on, stays unrun. An edit of what a
/// run reads then runs them again, and Shown, whose inputs the delete of Spare leaves as they were,
/// is served as it stands. Run on Change in the Graph menu sets Manual, where an undo of that edit
/// runs nothing, and set back it runs what changed meanwhile.
#[test]
fn an_edit_runs_the_previews_on_change_and_nothing_in_manual() {
    let mut driver = driver();
    let dir = TempDir::new("darkroom-driver-on-change");
    let path = fixture::previews_beside_a_save(dir.path());
    driver.open(&path, OpenMode::InPlace).unwrap();
    assert_eq!(driver.app().run_mode(), RunMode::OnChange);
    wait_run(&mut driver).unwrap();
    assert_eq!(
        runs(&mut driver),
        expected(&[
            ("Off", NodeRun::NotRun),
            ("Save Image", NodeRun::NotRun),
            ("Shown", EXECUTED),
            ("Spare", EXECUTED),
        ]),
        "the open ran the previews"
    );

    driver
        .play_all(&[click(node("Spare")), key("delete")])
        .unwrap();
    wait_run(&mut driver).unwrap();
    assert_eq!(
        runs(&mut driver),
        expected(&[
            ("Off", NodeRun::NotRun),
            ("Save Image", NodeRun::NotRun),
            ("Shown", NodeRun::Cached)
        ])
    );
    let shown = driver
        .app()
        .previews()
        .get(ProgramId::from(node_id(&driver, "Shown")))
        .and_then(StoredContent::message);
    assert!(
        matches!(shown, Some(PreviewMessage::Text(text)) if *text == fixture::SHOWN_PREVIEW_VALUE.to_string()),
        "{shown:?}"
    );

    run_manually(&mut driver);
    driver.play_all(&[key("ctrl+z")]).unwrap();
    assert_eq!(
        driver
            .state(Detail::Concise, None)
            .unwrap()
            .active()
            .nodes
            .items
            .len(),
        4,
        "the undo put Spare back"
    );
    assert!(matches!(wait_run(&mut driver), Err(DriverError::NoRun)));
    driver
        .play_all(&[
            click(Locator::text("Graph")),
            click(Locator::text("Run on Change")),
        ])
        .unwrap();
    wait_run(&mut driver).unwrap();
    assert_eq!(
        runs(&mut driver),
        expected(&[
            ("Off", NodeRun::NotRun),
            ("Save Image", NodeRun::NotRun),
            ("Shown", NodeRun::Cached),
            ("Spare", EXECUTED),
        ])
    );
}

/// V shows the image of any node in the viewer with no edit: the node runs in Manual too, with what
/// it takes and no more, the viewer holds its picture, and the document keeps its nodes, stays clean
/// and shows no node a person did not add. An instance shows what its compound gives, a node inside
/// one what that instance's run gave, and the value of a node no viewer shows any more is released.
/// A run of the graph leaves out no viewed node.
#[test]
fn v_shows_any_node_that_gives_an_image() {
    let mut driver = driver();
    let dir = TempDir::new("darkroom-driver-view");
    let path = fixture::pictures(dir.path());
    driver.open(&path, OpenMode::InPlace).unwrap();
    run_manually(&mut driver);
    let nodes = |driver: &Driver| driver.app().open_document().document().graphs.main().len();
    let count = nodes(&driver);
    let shows = |driver: &Driver, name: &str| {
        let previews = driver.app().previews();
        let node = ProgramId::from(node_id(driver, name));
        previews
            .get(node)
            .and_then(StoredContent::image)
            .map(|image| image.preview.native_size)
    };
    let size = Some(UVec2::new(3, 2));

    driver.play_all(&[click(node("Photo")), key("v")]).unwrap();
    wait_run(&mut driver).unwrap();
    assert_eq!(shows(&driver, "Photo"), size);
    assert_eq!(
        runs(&mut driver),
        expected(&[
            ("Left", NodeRun::NotRun),
            ("Photo", EXECUTED),
            ("Right", NodeRun::NotRun),
            ("Save Image", NodeRun::NotRun),
        ])
    );

    driver.play_all(&[click(node("Left")), key("v")]).unwrap();
    wait_run(&mut driver).unwrap();
    assert_eq!(shows(&driver, "Left"), size);
    let left = ProgramId::from(node_id(&driver, "Left"));
    let app = driver.app();
    let status = run_status(app, left);
    assert!(matches!(status, ExecStatus::Executed(_)), "{status:?}");
    assert_eq!(shows(&driver, "Right"), None);
    assert_eq!(shows(&driver, "Photo"), None, "released");
    let open = driver.app().open_document();
    assert!(!open.is_dirty());
    assert_eq!(nodes(&driver), count);

    driver.play_all(&[key("ctrl+r")]).unwrap();
    wait_run(&mut driver).unwrap();
    assert_eq!(shows(&driver, "Left"), size);

    // A closed viewer keeps no picture, and one shown again gets it back.
    let tab = TabRef::Viewer(ViewTarget::Active);
    driver
        .backend
        .with_app(move |app, _, _| {
            app.document_mut()
                .navigate(Navigation::Arrange(DockOperation::CloseTab { tab }));
        })
        .unwrap();
    driver.play_all(&[click(Locator::text("View"))]).unwrap();
    assert_eq!(shows(&driver, "Left"), None);
    driver.play_all(&[click(Locator::text("Viewer"))]).unwrap();
    wait_run(&mut driver).unwrap();
    assert_eq!(shows(&driver, "Left"), size);
}

/// Shift+Space gives the pane under the pointer the whole window, a graph or a viewer, and gives it
/// back, as Esc does before it clears the selection, and as whatever brings another tab into view
/// does. The arrangement keeps its shape and the document stays clean. Over a pane that gains
/// nothing by it, the focused one takes the window.
#[test]
fn shift_space_fills_the_window_with_the_pane_under_the_pointer() {
    let mut driver = driver();
    let dir = TempDir::new("darkroom-driver-fill");
    let path = fixture::pictures(dir.path());
    driver.open(&path, OpenMode::InPlace).unwrap();
    let main = TabRef::Graph(GraphId::Main);
    let viewer = TabRef::Viewer(ViewTarget::Active);
    driver.play_all(&[click(node("Photo")), key("v")]).unwrap();
    wait_run(&mut driver).unwrap();
    let arrangement = driver
        .app()
        .open_document()
        .document()
        .workspace()
        .layout()
        .clone();
    let filled = |driver: &Driver| driver.app().open_document().document().workspace().filled();
    let over = |x, y| Action::Play(Play::Hover(Locator::point(Vec2::new(x, y))));
    // The sidebar is the right 520 px of 1600: a viewer there, and the graph left of it.
    for (x, tab) in [(1300.0, viewer), (300.0, main)] {
        for back in ["shift+space", "escape"] {
            driver
                .play_all(&[over(x, 500.0), key("shift+space")])
                .unwrap();
            assert_eq!(filled(&driver), Some(tab), "{back}");
            let rect = driver
                .backend
                .with_app(|_, window, _| window.rect(MainWindow::FILLED_WID))
                .unwrap();
            assert_eq!(rect, Some(Rect::new(0.0, 0.0, 1600.0, 1000.0)));
            driver.play_all(&[key(back)]).unwrap();
            assert_eq!(filled(&driver), None, "{back}");
        }
    }
    let open = driver.app().open_document();
    let document = open.document();
    assert_eq!(document.main_view.selected.len(), 1, "Esc left it");
    assert_eq!(*document.workspace().layout(), arrangement);
    assert!(!open.is_dirty());

    // V looks at another node from a graph that fills the window, so the viewer comes into view.
    driver
        .play_all(&[
            over(300.0, 500.0),
            key("shift+space"),
            click(node("Left")),
            key("v"),
        ])
        .unwrap();
    assert_eq!(filled(&driver), None);

    driver
        .backend
        .with_app(|app, _, _| {
            app.document_mut()
                .navigate(Navigation::Show(TabRef::Inspector(
                    InspectTarget::Selection,
                )));
        })
        .unwrap();
    driver
        .play_all(&[over(1300.0, 900.0), key("shift+space")])
        .unwrap();
    assert_eq!(filled(&driver), Some(main), "the inspector takes none");
}

/// Ctrl+R runs the value typed in a field and not entered: 9 over Shown's 5, which its preview then
/// shows. In On Change it is one run with what the edit owes, which would else read the node back from
/// the cache.
#[test]
fn a_run_takes_the_value_being_typed() {
    for mode in [RunMode::Manual, RunMode::OnChange] {
        let mut driver = driver();
        let dir = TempDir::new("darkroom-driver-typed-run");
        let path = fixture::previews_beside_a_save(dir.path());
        driver.open(&path, OpenMode::InPlace).unwrap();
        wait_run(&mut driver).unwrap();
        if mode == RunMode::Manual {
            run_manually(&mut driver);
        }
        let five = fixture::SHOWN_PREVIEW_VALUE.to_string();
        driver
            .play_all(&[
                click(Locator::text("Shown")),
                click(Locator::text("View")),
                click(Locator::text("Inspector")),
                click(Locator::text(five)),
                key("ctrl+a"),
                Action::Play(Play::Type("9".to_string())),
            ])
            .unwrap();
        let asked = driver.app().runs_asked();
        driver.play_all(&[key("ctrl+r")]).unwrap();
        assert_eq!(driver.app().runs_asked(), asked + 1, "{mode:?}");
        wait_run(&mut driver).unwrap();
        let shown = driver
            .app()
            .previews()
            .get(ProgramId::from(node_id(&driver, "Shown")))
            .and_then(StoredContent::message)
            .map(|message| message.to_string());
        assert_eq!(shown.as_deref(), Some("9"), "{mode:?}");
        let run = runs(&mut driver)
            .into_iter()
            .find(|(name, _)| name == "Shown");
        assert_eq!(run.unwrap().1, EXECUTED, "{mode:?}");
    }
}

/// A wait returns for the last run asked for, though it ended while a later act played, and only
/// once: with no run asked for since, there is none to wait for. A caller that gave up ends the
/// wait and leaves the run to the next one.
#[test]
fn a_wait_is_for_the_last_run_asked_for() {
    let mut driver = driver();
    assert!(matches!(wait_run(&mut driver), Err(DriverError::NoRun)));
    // A run of a document with nothing to run is over as soon as it is asked for.
    driver.play_all(&[key("ctrl+r")]).unwrap();
    wait_run(&mut driver).unwrap();
    assert!(matches!(wait_run(&mut driver), Err(DriverError::NoRun)));
    let dir = TempDir::new("darkroom-driver-wait");
    let path = fixture::previews_beside_a_save(dir.path());
    driver.open(&path, OpenMode::InPlace).unwrap();
    let hover = Action::Play(Play::Hover(Locator::point(Vec2::ZERO)));
    for asks in [None, Some(key("ctrl+r"))] {
        driver.play_all(asks.as_slice()).unwrap();
        assert!(matches!(
            driver.wait_run(Duration::from_secs(30), &|| true),
            Err(DriverError::GivenUp)
        ));
        driver.play_all(slice::from_ref(&hover)).unwrap();
        wait_run(&mut driver).unwrap();
        assert!(matches!(wait_run(&mut driver), Err(DriverError::NoRun)));
    }
}

/// A node that panics ends the worker and with it the run, so a wait for it panics with the node's
/// own message at once, where no run would ever end.
#[test]
fn a_wait_fails_with_the_panic_of_a_node() {
    let mut driver = driver();
    let mut graph = TestGraph::new();
    graph.add("boom", |node| {
        node.sink()
            .lambda(async_lambda!(|_| { panic!("node lambda failed") }))
    });
    let compiled = Compiler::default().compile(&graph.graphs, &graph.library, &[]);
    driver
        .backend
        .with_app(move |app, _, _| app.run_program(Arc::new(compiled)))
        .unwrap();
    let payload = panic::catch_unwind(AssertUnwindSafe(|| wait_run(&mut driver)))
        .expect_err("the wait ends with the panic");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"node lambda failed"));
}

/// While the editor works on past the run, here a preview whose value takes for ever to turn to
/// text, a wait keeps its timeout and sees that its caller left, and a step fails once the work
/// stalled or went on for too long; once the work ends, a step and a wait each return with the
/// preview landed.
#[test]
fn a_step_and_a_wait_wait_long_work_out_within_their_bounds() {
    /// A value whose text waits for the test.
    #[derive(Debug)]
    struct SlowText(Mutex<mpsc::Receiver<()>>);

    impl fmt::Display for SlowText {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            self.0.lock_unpoisoned().recv().ok();
            f.write_str("slow")
        }
    }

    impl CustomValue for SlowText {
        fn custom_type_id(&self) -> CustomTypeId {
            CustomTypeId::literal("24bb3e8a-54db-4789-8027-34f1b675f95f")
        }
    }

    let mut driver = driver();
    let dir = TempDir::new("darkroom-driver-long-work");
    let path = fixture::previews_beside_a_save(dir.path());
    driver.open(&path, OpenMode::InPlace).unwrap();
    // The run the open asks for clears every preview and publishes this one again, the slow one
    // with them. No `wait_run`, which would leave the last one below no run to wait for.
    while !driver.app().runs_are_over() {
        let woken = driver.backend.wait_wake(Duration::from_secs(30)).unwrap();
        assert!(woken, "the open's run ends");
        driver.backend.settle("the open's run").unwrap();
    }
    let shown = ProgramId::from(node_id(&driver, "Shown"));
    let publish_slow = |driver: &mut Driver| {
        let (release, released) = mpsc::channel();
        let slow = DynamicValue::from_custom(SlowText(Mutex::new(released)));
        driver
            .backend
            .with_app(move |app, _, _| {
                let previews = app.previews_mut();
                previews.publish(shown, slow, DisplayStretch::Linear);
            })
            .unwrap();
        release
    };
    let release = publish_slow(&mut driver);

    let timeout = Duration::from_millis(20);
    let timed_out = driver.wait_run(timeout, &|| false);
    assert!(
        matches!(
            timed_out,
            Err(DriverError::RunTimeout { seconds }) if seconds == timeout.as_secs_f32()
        ),
        "{timed_out:?}"
    );
    let given_up = driver.wait_run(Duration::from_secs(30), &|| true);
    assert!(
        matches!(given_up, Err(DriverError::GivenUp)),
        "{given_up:?}"
    );
    for (stalled, total) in [(timeout, Duration::MAX), (Duration::MAX, timeout)] {
        let bound = WorkBound { stalled, total };
        let settled = driver.backend.settle_in("the text", bound);
        assert!(
            matches!(
                &settled,
                Err(DriverError::UnsettledInTime { step, waited })
                    if step == "the text" && *waited >= timeout
            ),
            "{settled:?}"
        );
    }
    release.send(()).unwrap();
    driver.play_all(&[key("escape")]).unwrap();
    assert!(!driver.app().is_busy(), "the step waited the text out");

    let release = publish_slow(&mut driver);
    assert!(driver.app().is_busy());
    release.send(()).unwrap();
    wait_run(&mut driver).unwrap();
    assert!(!driver.app().is_busy(), "the wait waited the text out");
}

/// A preview deleted and brought back by an undo lost its picture, and the next run fills it, the
/// worker's kept value or not: in Manual a Run to Selected Node executes it, and a second one,
/// which finds the picture there, serves it from the cache; in On Change, the document's only
/// running preview, the undo alone brings it back.
#[test]
fn a_preview_brought_back_by_an_undo_shows_its_value_again() {
    let mut driver = driver();
    let dir = TempDir::new("darkroom-driver-undone-preview");
    let path = fixture::previews_beside_a_save(dir.path());
    let card = |driver: &Driver| {
        driver
            .app()
            .previews()
            .get(ProgramId::from(node_id(driver, "Shown")))
            .and_then(StoredContent::message)
            .map(|message| message.to_string())
    };
    let row = |driver: &mut Driver| {
        let state = driver.state(Detail::Detailed, None).unwrap();
        let mut nodes = active(state).nodes.items.into_iter();
        let shown = nodes.find(|node| node.name == "Shown").unwrap();
        match shown.details.unwrap().run {
            NodeRun::Executed { .. } => EXECUTED,
            run => run,
        }
    };
    let five = Some(fixture::SHOWN_PREVIEW_VALUE.to_string());

    driver.open(&path, OpenMode::InPlace).unwrap();
    wait_run(&mut driver).unwrap();
    assert_eq!(card(&driver), five);
    run_manually(&mut driver);
    driver
        .play_all(&[click(node("Shown")), key("delete"), key("ctrl+z")])
        .unwrap();
    assert_eq!(card(&driver), None, "the delete let it go");
    for expected in [EXECUTED, NodeRun::Cached] {
        driver
            .play_all(&[
                click(node("Shown")),
                click(Locator::text("Graph")),
                click(Locator::text("Run to Selected Node")),
            ])
            .unwrap();
        wait_run(&mut driver).unwrap();
        assert_eq!(row(&mut driver), expected);
        assert_eq!(card(&driver), five, "{expected:?}");
    }

    driver
        .play_all(&[
            click(Locator::text("Graph")),
            click(Locator::text("Run on Change")),
            click(node("Spare")),
            key("delete"),
        ])
        .unwrap();
    wait_run(&mut driver).unwrap();
    driver
        .play_all(&[click(node("Shown")), key("delete")])
        .unwrap();
    driver.play_all(&[key("ctrl+z")]).unwrap();
    wait_run(&mut driver).unwrap();
    assert_eq!(card(&driver), five, "On Change");
}

/// A quit ends the session as it closes a window. With unsaved edits Ctrl+Q only asks, and
/// Cancel keeps the session; Don't Save then quits, and every later call is refused, a read and
/// an open too, the action after it unplayed. With no person to own them, an open
/// discards unsaved edits.
#[test]
fn a_quit_ends_the_session() {
    let mut driver = driver();
    let dir = TempDir::new("darkroom-driver-quit");
    let path = fixture::project(dir.path(), &[BRIGHTNESS]);
    driver.open(&path, OpenMode::Copy).unwrap();
    let quit = || key("ctrl+q");
    driver
        .play_all(&[
            drag(header(BRIGHTNESS), Locator::point(Vec2::new(900.0, 700.0))),
            quit(),
            click(Locator::text("Cancel".to_string())),
        ])
        .unwrap();
    assert!(
        driver.state(Detail::Concise, None).unwrap().dirty,
        "still open, still dirty"
    );

    match driver.play_all(&[
        quit(),
        click(Locator::text("Don't Save".to_string())),
        click(node(BRIGHTNESS)),
    ]) {
        Err(ActFailure {
            ran: 1,
            error: DriverError::Quit,
        }) => {}
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        driver.play_all(&[]),
        Err(ActFailure {
            ran: 0,
            error: DriverError::Quit
        })
    ));
    assert!(matches!(wait_run(&mut driver), Err(DriverError::Quit)));
    assert!(matches!(
        driver.state(Detail::Concise, None),
        Err(DriverError::Quit)
    ));
    assert!(matches!(driver.ui(None, 1), Err(DriverError::Quit)));
    assert!(matches!(
        driver.shot(&EditorRegion::Window, NonZeroU32::MIN),
        Err(DriverError::Quit)
    ));
    assert!(matches!(
        driver.open(&path, OpenMode::Copy),
        Err(DriverError::Quit)
    ));

    let mut driver = self::driver();
    driver.open(&path, OpenMode::Copy).unwrap();
    let report = driver.play_all(&[click(node(BRIGHTNESS))]).unwrap();
    assert_eq!(report.selection.items, [BRIGHTNESS]);

    let report = driver
        .play_all(&[drag(
            header(BRIGHTNESS),
            Locator::point(Vec2::new(900.0, 700.0)),
        )])
        .unwrap();
    assert!(report.dirty);
    driver.new_document().unwrap();
    let state = driver.state(Detail::Concise, None).unwrap();
    assert_eq!(
        (state.document, state.dirty),
        (None, false),
        "offscreen, an open discards unsaved edits"
    );
}

/// The list of widgets is cut at its limit and says how many it left out, and a filter keeps those
/// whose text holds it: the View menu and the viewer's tab.
#[test]
fn the_widgets_list_up_to_a_limit_by_their_text() {
    let mut driver = small(DisplayKind::Cpu);
    let all = driver.ui(None, usize::MAX).unwrap();
    assert_eq!(all.omitted, None);
    let cut = driver.ui(None, 2).unwrap();
    assert_eq!(cut.items[..], all.items[..2]);
    assert_eq!(cut.omitted, NonZeroUsize::new(all.items.len() - 2));
    let view = driver.ui(Some("View"), usize::MAX).unwrap();
    assert_eq!(
        view.items.iter().map(|it| &*it.text).collect::<Vec<_>>(),
        ["View", "Viewer"]
    );
    assert!(view.items[0].clicks);
    assert!(!view.items[0].disabled);
}

/// A wire dropped on bare canvas opens the palette on the ports that take it, and a pick adds the
/// node and lands the wire on the port its row names, one undo step for both.
#[test]
fn a_dropped_wire_lands_on_the_port_its_palette_row_names() {
    let mut driver = opened(driver(), &[BRIGHTNESS]);
    let output = port(BRIGHTNESS, Side::Out, "Image");
    driver
        .play_all(&[drag(output, Locator::point(Vec2::new(1100.0, 700.0)))])
        .unwrap();
    // Picked by the keys: the library may scroll Convert out of view.
    driver
        .play_all(&[Action::Play(Play::Type(CONVERT.to_string())), key("enter")])
        .unwrap();
    let state = |driver: &mut Driver| active(driver.state(Detail::Detailed, None).unwrap());
    let picked = state(&mut driver);
    let names: Vec<&str> = picked
        .nodes
        .items
        .iter()
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(names, [BRIGHTNESS, CONVERT], "the pick added the node");
    assert_eq!(
        picked.details.unwrap().wires.items,
        [format!("{BRIGHTNESS}.Image -> {CONVERT}.Image")],
        "and wired the port its row named"
    );

    driver.play_all(&[key("ctrl+z")]).unwrap();
    let undone = state(&mut driver);
    assert_eq!(undone.nodes.items.len(), 1, "one undo takes the node");
    assert_eq!(
        undone.details.unwrap().wires.items,
        Vec::<String>::new(),
        "and its wire"
    );
}

/// The Preferences sheet's interface size reaches the window: a pick of 125 % sets palantir's
/// user scale to 1.25 from the next frame.
#[test]
fn an_interface_size_pick_scales_the_ui() {
    let mut driver = driver();
    let scale = |driver: &mut Driver| {
        driver
            .offscreen()
            .with_app(|_, ui| ui.display().user_scale().get())
    };
    assert_eq!(scale(&mut driver), 1.0, "premise: the default size");
    driver
        .play_all(&[
            click(Locator::text("File".to_string())),
            click(Locator::text(format!(
                "Preferences {}",
                Command::ShowSheet(Sheet::Preferences).chord_keys()
            ))),
            click(Locator::text("100%".to_string())),
            click(Locator::text("125%".to_string())),
        ])
        .unwrap();
    assert_eq!(scale(&mut driver), 1.25);
}

/// The Preferences sheet's theme reaches the window: a fresh launch shows dark, and a click on the
/// Light segment turns palantir's scheme, whose theme is darkroom's light one, from the next frame.
#[test]
fn a_theme_pick_turns_the_scheme() {
    let mut driver = driver();
    let shown = |driver: &mut Driver| {
        driver
            .offscreen()
            .with_app(|_, ui| (ui.color_scheme(), ui.theme().window_bg))
    };
    let light = SchemeTheme::new(ColorScheme::Light);
    assert_eq!(
        shown(&mut driver).0,
        ColorScheme::Dark,
        "premise: a fresh launch is dark"
    );
    driver
        .play_all(&[
            click(Locator::text("File".to_string())),
            click(Locator::text(format!(
                "Preferences {}",
                Command::ShowSheet(Sheet::Preferences).chord_keys()
            ))),
            click(Locator::text("Light".to_string())),
        ])
        .unwrap();
    assert_eq!(
        shown(&mut driver),
        (ColorScheme::Light, light.palantir.base.window_bg)
    );
}

/// A window that never settles names the line that asks, where one does; one that runs no frame says
/// why, from the case palantir's player gave: a native dialog, a hidden window, or a plain timeout
/// that keeps its time and asks no one to show anything.
#[test]
fn a_window_that_does_not_settle_or_runs_no_frame_says_why() {
    let played = |error| DriverError::played("the step", error).to_string();
    assert_eq!(
        played(PlayError::Blocked),
        "the editor waits on a native file dialog, which only the person at the window answers",
    );
    assert_eq!(
        played(PlayError::Hidden),
        "the window is minimized or hidden, and runs no frame until it is shown; ask the person \
         to show it",
    );
    assert_eq!(
        played(PlayError::NoFrame {
            waited: Duration::from_millis(1500),
        }),
        "the window ran no frame in 1.5 s; its thread is busy, or hangs",
    );

    let from = Location::caller();
    let unsettled = |asked_from| {
        played(PlayError::Unsettled {
            frames_recorded: 5,
            asked_from,
        })
    };
    assert_eq!(
        unsettled(None),
        "the editor still asked for frames 5 frames after the step",
    );
    assert_eq!(
        unsettled(Some(from)),
        format!("the editor still asked for frames 5 frames after the step, last at {from}"),
    );
}

/// How `id` went in the last run, as every surface shows it.
fn run_status(app: &App, id: ProgramId) -> &ExecStatus {
    let document = app.open_document().document();
    let decl = document.program_decl(app.library(), id).unwrap();
    app.worker_record()
        .view(document, app.library(), id, decl)
        .status()
}
