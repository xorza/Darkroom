//! The editor frame: `bench.darkroom`, an astro pipeline saved from the editor, through the
//! editor's real widgets, a frame of it as `App` runs one, on each backend.
//!
//! The document holds its own workspace: the graph, and the viewer over the inspector docked
//! beside it, at the camera it was saved with; the viewer follows the published node, as a press
//! on its card makes it. Every preview node shows a 24 MP float image,
//! planar as a stacked frame lumos publishes. Its inputs are absent, as no case runs the graph.
//! The viewer shrinks that image with one tap, not the editor's area average, which would hide the
//! rest of a `pan` or `zoom` frame: 0.6 ms on an Apple laptop.
//!
//! - **`cpu`**: record through encode and compose on palantir's deviceless frontend, as the
//!   palantir frame's `cpu` backend does.
//! - **`gpu`**: palantir's `OffscreenHost` frame against an offscreen texture, waited for, on
//!   the desktop's present strategy.
//!
//! Scenarios, on both backends:
//!
//! - **`cached`**: nothing changes, so the frame plans no paint.
//! - **`pan`**: the camera moves, as a drag on the canvas moves it.
//! - **`zoom`**: the camera zooms between two scales, so every body re-lays out its text.
//! - **`drag`**: one node moves, and the wires on it reroute.
//! - **`preview`**: the preview node the viewer shows publishes a new 24 MP image, as a run
//!   publishes one.
//! - **`click`**, CPU alone: a press and a release in turn on bare canvas, which the update
//!   answers, so each frame records once.
//! - **`typing`**, CPU alone: a key and a Backspace in turn in a text const, which a record reads,
//!   so each frame records twice.
//!
//! `cached` and `pan` run on a second document too, on the CPU: [`Scene::Large`], a graph of 1,000
//! nodes with 10 of them on screen, which times what a frame pays for the nodes out of view.
//!
//! `integration/edit/cpu` times one edit of every node of the large graph, with no frame around it:
//! the intents a command raises and their commit, or an undo.
//!
//! A scenario changes the editor as production does: the camera and the drag are one held
//! gesture of edit intents through `Session::apply_edit`, ahead of the frame.

use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};
use std::vec;

use common::{Buffer2, USize2};
use criterion::{BatchSize, Criterion};
use glam::Vec2;
use imaginarium::PlanarImage;
use palantir::internals::bench::backends::{Backend, Backends};
use palantir::internals::bench::case_group::CaseGroup;
use palantir::internals::bench::kind::{Kind, Scale};
use palantir::internals::{BENCH_DPR, BENCH_SURFACE, Timing};
use palantir::{
    App, Assets, ColorScheme, Commands, Frame, Harness, HarnessDepth, Key, PointerButton, Window,
    WindowSettings,
};
use palantir::{FramePaint, ImageDownsample, OffscreenHost};
use scenarium::{
    Binding, DynamicValue, Graph, GraphId, GraphSet, InputPort, Library, NodeId, OutputPort,
    PortId, ProgramId,
};

use crate::core::document::Document;
use crate::core::document::graph_view::NodePlacement;
use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::document::view_target::ViewTarget;
use crate::core::document::viewport::Viewport;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
use crate::core::io::preferences::Preferences;
use crate::core::open_document::edit_report::EditReport;
use crate::core::open_document::{EditSource, LoadedDocument, OpenDocument};
use crate::core::runtime_library::RuntimeLibrary;
use crate::core::shared_library::SharedLibrary;
use crate::core::status_log::StatusLog;
use crate::core::wake;
use crate::core::worker_record::WorkerRecord;
use crate::gui::app::session::Session;
use crate::gui::frame::app_command::{AppCommand, ViewCommand};
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::window_parts::WindowParts;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::stage::Stage;
use crate::gui::state::preview_store::PreviewStore;
use crate::gui::state::preview_store::preview_converter::internals::ConvertedImage;
use crate::gui::theme::Theme;
use crate::gui::theme::checker::Checker;
use crate::gui::theme::themes::SchemeTheme;
use crate::gui::ui_action::UiAction;

const DOCUMENT: &str = "src/gui/app/session/bench.darkroom";
/// The blend the `drag` scenario moves: on screen at the document's camera, with four wires on it.
const DRAGGED: NodeId = NodeId::literal("fabb092d-f756-441d-b6f5-1d1e629beda1");
/// The preview node the viewer follows, which the `preview` scenario publishes to.
const PUBLISHED: NodeId = NodeId::literal("e156726f-3c5b-4d41-bbeb-380773608e40");
/// How far the `pan` scenario moves the camera each frame, and the frames before it starts over.
const PAN_STEP: Vec2 = Vec2::new(1.5, 0.7);
const PAN_FRAMES: u32 = 256;
/// The zoom the `zoom` scenario alternates with, as a share of the document's.
const ZOOM_IN: f32 = 1.1;
/// The most a case waits for the viewer's full image, which the converter's thread makes.
const FULL_IMAGE_WAIT: Duration = Duration::from_secs(60);
/// Where the `click` scenario presses, in the canvas: bare, past the toolbar and above the nodes.
const BARE_CANVAS: Vec2 = Vec2::new(300.0, 20.0);
const TEXT_CONST: &str = "frameNo_";
/// The node [`TEXT_CONST`] is of.
const TYPED: NodeId = NodeId::from_u128(0x2038_0988_300d_4857_af58_7497_acd6_848a);
/// Where the `typing` scenario puts that node in the canvas, and the zoom: one at which a node
/// shows its fields, as the document's own shows titles alone.
const TYPED_AT: Vec2 = Vec2::new(200.0, 100.0);
const TYPING_ZOOM: f32 = 0.5;
const SETTLE_FRAMES: u32 = 4;
/// The large graph's grid and the distance between two of its nodes: past a node's own size, so five columns and two rows of it fill the canvas.
const LARGE_COLS: usize = 40;
const LARGE_ROWS: usize = 25;
const LARGE_PITCH: Vec2 = Vec2::new(300.0, 340.0);
/// The id the copies of the `duplicate_all` case count from.
const FIRST_COPY: u128 = 1;
/// How far inside the canvas's corner the camera puts the middle node.
const LARGE_MARGIN: f32 = 20.0;

/// The document a case opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene {
    /// `bench.darkroom`, every node of it near the camera.
    Pipeline,
    /// [`LARGE_COLS`] by [`LARGE_ROWS`] blends, each of the node before it and the one above it,
    /// the first row of the first node, with the camera on the middle of the grid.
    Large,
}

impl Scene {
    const fn scenarios(self) -> &'static [Scenario] {
        match self {
            Self::Pipeline => &Scenario::ALL,
            Self::Large => &[Scenario::Cached, Scenario::Pan],
        }
    }

    const fn group(self) -> &'static str {
        match self {
            Self::Pipeline => "editor_frame",
            Self::Large => "editor_frame/large_graph",
        }
    }
}

/// What changes between two frames of a scenario.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    Cached,
    Drag,
    Pan,
    Preview,
    Zoom,
    Click,
    Typing,
}

impl Scenario {
    const ALL: [Self; 7] = [
        Self::Cached,
        Self::Drag,
        Self::Pan,
        Self::Preview,
        Self::Zoom,
        Self::Click,
        Self::Typing,
    ];

    /// Plays input, which a [`Harness`] frame takes, so the CPU backend alone.
    const fn plays_input(self) -> bool {
        matches!(self, Self::Click | Self::Typing)
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Cached => "cached",
            Self::Drag => "drag",
            Self::Pan => "pan",
            Self::Preview => "preview",
            Self::Zoom => "zoom",
            Self::Click => "click",
            Self::Typing => "typing",
        }
    }
}

/// An edit of every node of [`Scene::Large`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WholeEdit {
    Delete,
    Duplicate,
    UndoDelete,
}

impl WholeEdit {
    const ALL: [Self; 3] = [Self::Delete, Self::Duplicate, Self::UndoDelete];

    const fn label(self) -> &'static str {
        match self {
            Self::Delete => "delete_all",
            Self::Duplicate => "duplicate_all",
            Self::UndoDelete => "undo_delete_all",
        }
    }

    /// The large graph with every node selected, as the edit finds it.
    fn before(self, library: &Library) -> OpenDocument {
        let mut document = large_graph(library);
        let view = &mut document.main_view;
        view.selected = view
            .node_placements
            .keys()
            .copied()
            .map(ItemId::Node)
            .collect();
        let mut open = OpenDocument::over(document);
        if self == Self::UndoDelete {
            let _ = Self::Delete.apply(&mut open, library);
        }
        open
    }

    fn apply(self, open: &mut OpenDocument, library: &Library) -> EditReport {
        let document = open.document();
        let intents: Vec<GraphIntent> = match self {
            Self::Delete => GraphIntent::remove(&document.main_view.selected).collect(),
            Self::Duplicate => {
                let mut next = FIRST_COPY;
                let fresh = || {
                    next += 1;
                    next
                };
                let drop = IncomingWires::Drop;
                GraphIntent::duplicate(document, GraphId::Main, library, drop, fresh)
            }
            Self::UndoDelete => return open.undo(),
        };
        let edits = intents
            .into_iter()
            .map(|intent| DocumentRequest::edit(GraphId::Main, intent));
        open.commit(edits, library, EditSource::Pane)
    }
}

/// The editor's state as `App` holds it, over the document.
#[derive(Debug)]
struct Editor {
    assets: Assets,
    window: WindowSettings,
    session: Session,
    library: RuntimeLibrary,
    theme: Theme,
    checker: Checker,
    worker_record: WorkerRecord,
    previews: PreviewStore,
    shared: SharedLibrary,
    preferences: Preferences,
    /// Empty: no scenario leaves a note.
    status: StatusLog,
    requests: Requests,
    /// The camera the document was saved with, which the `pan` and `zoom` scenarios move from.
    camera: Viewport,
    /// What [`Scene::Pipeline`] alone has.
    pipeline: Option<Pipeline>,
}

/// What the scenarios of [`Scene::Pipeline`] change in it.
#[derive(Debug)]
struct Pipeline {
    previews: Vec<ProgramId>,
    /// Whether a viewer's ask for a full image reaches the converter, as it does in production.
    /// Off once the viewer holds one: the `preview` scenario publishes faster than a conversion
    /// runs, so it times what the viewer shows until its next one lands.
    converts_full: bool,
    /// The two images the `preview` scenario lands in turn, converted up front as the converter's
    /// thread does in production, so a frame times the landing alone.
    converted: [ConvertedImage; 2],
    /// What the `drag` scenario moves, from where it starts.
    dragged: Rc<[DragStart]>,
}

impl Editor {
    fn new(scene: Scene, assets: Assets) -> Self {
        let library = RuntimeLibrary::stock();
        match scene {
            Scene::Pipeline => Self::pipeline(library, assets),
            Scene::Large => {
                let open = OpenDocument::over(large_graph(library.cur()));
                Self::over(open, library, assets)
            }
        }
    }

    fn pipeline(library: RuntimeLibrary, assets: Assets) -> Self {
        let open = open_document(&library);
        let document = open.document();
        let pipeline = Pipeline {
            previews: preview_nodes(document),
            converts_full: true,
            converted: [0.2, 0.4].map(|level| ConvertedImage::of(stacked_frame(level))),
            dragged: Rc::new([DragStart {
                item: ItemId::Node(DRAGGED),
                pos: document.main_view.node_placements[&DRAGGED].pos,
            }]),
        };
        let mut editor = Self::over(open, library, assets);
        editor.pipeline = Some(pipeline);
        // The viewer follows the published node, as a press on its card makes it.
        editor.session.apply_edits(
            [DocumentRequest::Navigate(Navigation::ViewNode(
                ProgramId::from(PUBLISHED),
            ))],
            editor.library.cur(),
            &mut editor.requests,
        );
        editor.publish_previews();
        editor
    }

    fn over(open: OpenDocument, library: RuntimeLibrary, mut assets: Assets) -> Self {
        let camera = open.document().main_view.viewport;
        let theme = SchemeTheme::new(ColorScheme::Dark);
        Self {
            window: WindowSettings {
                dark: theme.load(&mut assets),
                ..WindowSettings::default()
            },
            checker: Checker::load(&mut assets, &theme.own),
            assets,
            session: Session::new(open),
            library,
            theme: theme.own,
            worker_record: WorkerRecord::default(),
            previews: PreviewStore::new(wake::internals::noop()),
            shared: SharedLibrary::default(),
            preferences: Preferences::default(),
            status: StatusLog::default(),
            requests: Requests::default(),
            camera,
            pipeline: None,
        }
    }

    /// Land an image on every preview node, as a finished run does.
    fn publish_previews(&mut self) {
        let pipeline = self.pipeline.as_ref().expect("the pipeline's scenario");
        for (idx, node) in pipeline.previews.iter().enumerate() {
            let card = pipeline.converted[idx % 2].card();
            self.previews.land_converted(&mut self.assets, *node, card);
        }
    }

    fn converts_full(&self) -> bool {
        self.pipeline
            .as_ref()
            .is_some_and(|pipeline| pipeline.converts_full)
    }

    /// Run `step` until the viewer holds its full image, then stop converting.
    fn land_viewer(&mut self, mut step: impl FnMut(&mut Self)) {
        let asked = Instant::now();
        while !self.previews.full_landed(ProgramId::from(PUBLISHED)) {
            assert!(
                asked.elapsed() < FULL_IMAGE_WAIT,
                "the viewer's image lands"
            );
            step(self);
        }
        self.pipeline
            .as_mut()
            .expect("the pipeline alone has a viewer")
            .converts_full = false;
        self.session
            .main_window
            .image_viewers
            .get_mut(&ViewTarget::Active)
            .expect("the viewer follows the published node")
            .set_downsample(ImageDownsample::Single);
    }

    fn advance(&mut self, scenario: Scenario, n: u32) {
        // One held drag for the whole run, so its frames fold into one undo entry.
        let gesture = GestureId::default().next();
        self.previews.land(&mut self.assets);
        let camera = |to| {
            DocumentRequest::Navigate(Navigation::SetViewport {
                graph: GraphId::Main,
                to,
            })
        };
        let request = match scenario {
            Scenario::Cached | Scenario::Click => return,
            Scenario::Typing => {
                let view = &self.session.open.document().main_view;
                let to = Viewport {
                    pan: TYPED_AT - view.node_placements[&TYPED].pos * TYPING_ZOOM,
                    zoom: TYPING_ZOOM,
                };
                if view.viewport == to {
                    return;
                }
                camera(to)
            }
            // Its publishes would replace the image the viewer is waiting for.
            Scenario::Preview if self.converts_full() => return,
            Scenario::Preview => {
                let pipeline = self.pipeline.as_ref().expect("the pipeline's scenario");
                let card = pipeline.converted[(n % 2) as usize].card();
                self.previews
                    .land_converted(&mut self.assets, ProgramId::from(PUBLISHED), card);
                return;
            }
            Scenario::Pan => {
                let mut to = self.camera;
                to.pan += PAN_STEP * (n % PAN_FRAMES) as f32;
                camera(to)
            }
            Scenario::Zoom => {
                let mut to = self.camera;
                if n.is_multiple_of(2) {
                    to.zoom *= ZOOM_IN;
                }
                camera(to)
            }
            Scenario::Drag => {
                let pipeline = self.pipeline.as_ref().expect("the pipeline's scenario");
                DocumentRequest::Graph {
                    graph: GraphId::Main,
                    intent: GraphIntent::MoveSelection {
                        members: Rc::clone(&pipeline.dragged),
                        offset: Vec2::new(if n.is_multiple_of(2) { 1.0 } else { 0.0 }, 0.0),
                    },
                    gesture: Some(gesture),
                }
            }
        };
        self.session
            .apply_edits([request], self.library.cur(), &mut self.requests);
    }

    fn run_commands(&mut self) {
        while let Some(command) = self.requests.pop_app() {
            let AppCommand::View(ViewCommand::ConvertFull { program_id }) = command else {
                panic!("a frame of a scenario raises only a viewer's ask: {command:?}");
            };
            if self.converts_full() {
                self.previews.convert_full(program_id);
            }
        }
    }
}

/// The update and the record as `App` runs them.
impl App for Editor {
    type Action = UiAction;

    fn update(
        &mut self,
        window: &Window,
        actions: vec::Drain<'_, UiAction>,
        commands: &mut Commands<UiAction>,
    ) {
        self.run_commands();
        self.previews.reconcile(self.session.open.document());
        let mut stage = Stage {
            ctx: AppCtx::new(
                &self.theme,
                self.library.cur(),
                &self.worker_record,
                &self.previews,
                &self.shared,
                self.preferences.run_mode,
                None,
            ),
            window,
            out: &mut self.requests,
            commands,
        };
        self.session.open_update(&mut stage);
        for action in actions {
            self.session.answer(action, &mut stage);
        }
        self.session.settle(&mut stage);
        self.run_commands();
    }

    fn record(&self, frame: Frame<'_, UiAction>) {
        let ui = frame.begin(self.window.clone());
        let theme = ui.theme_part::<Theme>();
        let ctx = AppCtx::new(
            &theme,
            self.library.cur(),
            &self.worker_record,
            &self.previews,
            &self.shared,
            self.preferences.run_mode,
            None,
        );
        self.session.record(
            ui,
            ctx,
            WindowParts {
                preferences: &self.preferences,
                status: &self.status,
                process_memory: 0,
                over_picture: &theme,
                checker: self.checker.tile(),
            },
        );
    }
}

/// The document as the editor opens it. A repair would detach a node and measure another document,
/// so it stops the case.
fn open_document(library: &RuntimeLibrary) -> OpenDocument {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(DOCUMENT);
    let LoadedDocument { open, report } =
        OpenDocument::load(path, library.cur()).expect("the bench document loads");
    assert!(report.is_empty(), "the bench document is stale: {report:?}");
    open
}

/// [`Scene::Large`]'s document, laid out row by row.
fn large_graph(library: &Library) -> Document {
    let blend = library.by_name("Blend").expect("the library blends");
    let mut graph = Graph::default();
    let nodes: Vec<NodeId> = (0..LARGE_COLS * LARGE_ROWS)
        .map(|_| graph.add_func_node(blend))
        .collect();
    for (idx, &node) in nodes.iter().enumerate().skip(1) {
        for (port, from) in [(1, idx - 1), (2, idx.saturating_sub(LARGE_COLS))] {
            graph.set_input_binding(
                InputPort::new(node, PortId::new(port)),
                Binding::Wire(OutputPort::new(nodes[from], PortId::new(1))),
            );
        }
    }
    let mut document = Document::from(GraphSet::from(graph));
    let place =
        |idx: usize| LARGE_PITCH * Vec2::new((idx % LARGE_COLS) as f32, (idx / LARGE_COLS) as f32);
    document.main_view.node_placements = nodes
        .iter()
        .enumerate()
        .map(|(idx, &node)| {
            let pos = place(idx);
            (node, NodePlacement { pos, z: 0 })
        })
        .collect();
    let middle = LARGE_ROWS / 2 * LARGE_COLS + LARGE_COLS / 2;
    document.main_view.viewport.pan = Vec2::splat(LARGE_MARGIN) - place(middle);
    document
}

fn preview_nodes(document: &Document) -> Vec<ProgramId> {
    document
        .graphs
        .main()
        .iter()
        .map(|node| ProgramId::from(node.node_id))
        .filter(|&program_id| document.holds_preview_node(program_id))
        .collect()
}

/// A 6000 × 4000 frame of float RGB at `level`, one plane per channel: a stacked frame as lumos
/// publishes one.
fn stacked_frame(level: f32) -> DynamicValue {
    let size = USize2::new(6000, 4000);
    let planes = std::array::from_fn(|_| Buffer2::new_filled(size, level));
    DynamicValue::from_custom(lens::Image::from(PlanarImage::new_rgb(planes)))
}

/// The input of frame `n` of `scenario`. Each press leaves the double-click span behind, so each is
/// its own click. The focus goes to the text const on the first frame it shows.
fn play_input(scenario: Scenario, frontend: &mut Harness<UiAction>, n: u32) {
    match scenario {
        // The first frames lay the canvas out, so a press has a rect to land in.
        Scenario::Click if n < 2 => {}
        Scenario::Click => {
            if n.is_multiple_of(2) {
                frontend.advance_past_double_click();
                let bare = frontend.point_in(canvas::outer_wid(GraphId::Main), BARE_CANVAS);
                frontend.press(bare, PointerButton::Left);
            } else {
                frontend.release(PointerButton::Left);
            }
        }
        Scenario::Typing => {
            if frontend.window().focused().is_none() {
                let field = frontend.widgets(Some(TEXT_CONST)).first().map(|w| w.id);
                if let Some(field) = field {
                    frontend.command(|commands| commands.focus(field));
                }
            } else if n.is_multiple_of(2) {
                frontend.key(Key::Char('x'));
            } else {
                frontend.key(Key::Backspace);
            }
        }
        _ => {}
    }
}

/// One editor-frame case: the document in `scenario`, painted on `backend`.
#[derive(Debug, Clone, Copy)]
struct FrameCase {
    scene: Scene,
    scenario: Scenario,
    backend: Backend,
}

impl FrameCase {
    /// Build the frame and what the editor loads through with `build`, run it through
    /// [`SETTLE_FRAMES`], check its paint, then time frames.
    fn measure<F>(self, group: &mut CaseGroup<'_>, build: impl Fn() -> (F, Assets))
    where
        F: FnMut(&mut Editor, u32) -> FramePaint,
    {
        let Self {
            scene,
            scenario,
            backend,
        } = self;
        group.bench_function(backend.case(scenario.label()), |b| {
            let (mut frame, assets) = build();
            let mut editor = Editor::new(scene, assets);
            let mut n = 0u32;
            let mut step = |editor: &mut Editor| {
                let paint = frame(editor, n);
                n = n.wrapping_add(1);
                paint
            };
            if editor.pipeline.is_some() {
                editor.land_viewer(|editor| {
                    step(editor);
                });
            }
            for _ in 0..SETTLE_FRAMES {
                step(&mut editor);
            }
            let paint = step(&mut editor);
            if scenario == Scenario::Cached {
                assert_eq!(paint, FramePaint::Skip, "a still editor paints nothing");
            } else if scenario != Scenario::Click {
                assert_ne!(
                    paint,
                    FramePaint::Skip,
                    "{} reaches paint",
                    scenario.label()
                );
            }
            b.iter(|| step(&mut editor));
        });
    }
}

/// `integration/editor_frame/<backend>/<scenario>`: one whole editor frame of the document, and
/// under `editor_frame/large_graph` one of the large graph.
pub(crate) fn integration(c: &mut Criterion, backends: &Backends) {
    frames(c, backends, Scene::Pipeline);
    frames(c, backends, Scene::Large);
    whole_edits(c);
}

/// `integration/edit/cpu/<edit>`: one edit of every node of the large graph.
fn whole_edits(c: &mut Criterion) {
    let runtime = RuntimeLibrary::stock();
    let library = runtime.cur();
    let mut group = Kind::Integration.group(c, "edit", Scale::Frame);
    for edit in WholeEdit::ALL {
        group.bench_function(Backend::Cpu.case(edit.label()), |b| {
            b.iter_batched_ref(
                || edit.before(library),
                |open| edit.apply(open, library),
                BatchSize::PerIteration,
            );
        });
    }
    group.finish();
}

fn frames(c: &mut Criterion, backends: &Backends, scene: Scene) {
    let mut group = Kind::Integration.group(c, scene.group(), Scale::Frame);
    for backend in backends.all() {
        for &scenario in scene.scenarios() {
            if backend != Backend::Cpu && (scene == Scene::Large || scenario.plays_input()) {
                continue;
            }
            let case = FrameCase {
                scene,
                scenario,
                backend,
            };
            match backend {
                Backend::Cpu => case.measure(&mut group, || {
                    let mut frontend = Harness::builder(BENCH_SURFACE)
                        .actions()
                        .system_scale(BENCH_DPR)
                        .depth(HarnessDepth::Compose)
                        .build();
                    let assets = frontend.assets();
                    let frame = move |editor: &mut Editor, n: u32| {
                        editor.advance(scenario, n);
                        play_input(scenario, &mut frontend, n);
                        frontend.frame_app(editor).paint
                    };
                    (frame, assets)
                }),
                Backend::Gpu => case.measure(&mut group, || {
                    let gpu = backends.device(Timing::PassOnly);
                    let target = gpu.target("darkroom.editor_frame", BENCH_SURFACE);
                    let mut host = OffscreenHost::builder(gpu.handles())
                        .actions()
                        .collect_gpu_stats(false)
                        .swapchain_present()
                        .build();
                    let assets = host.assets();
                    let frame = move |editor: &mut Editor, n: u32| {
                        editor.advance(scenario, n);
                        let paint = host
                            .set_system_scale(BENCH_DPR)
                            .frame(target.as_target(), editor)
                            .paint;
                        gpu.wait();
                        paint
                    };
                    (frame, assets)
                }),
            }
        }
    }
    group.finish();
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use palantir::Harness;
    use palantir::internals::{BENCH_DPR, BENCH_SURFACE};
    use scenarium::{Binding, GraphId, ProgramId};

    use crate::core::runtime_library::RuntimeLibrary;
    use crate::gui::app::session::bench::{
        DOCUMENT, DRAGGED, Editor, PUBLISHED, SETTLE_FRAMES, Scene, WholeEdit, open_document,
        preview_nodes,
    };
    use crate::gui::pane::graph_ui::wid;

    /// The document opens with nothing to repair, and still holds what the cases move: 4 preview
    /// nodes, and the dragged node on the canvas. Its 65 paths, 60 frames, 2 models and 3 outputs,
    /// stay inside its folder, so it names nothing of the machine it was saved on.
    #[test]
    fn the_document_opens_clean_and_holds_what_the_cases_move() {
        let open = open_document(&RuntimeLibrary::stock());
        let document = open.document();

        let previews = preview_nodes(document);
        assert_eq!(previews.len(), 4);
        assert!(previews.contains(&ProgramId::from(PUBLISHED)));
        assert!(document.main_view.node_placements.contains_key(&DRAGGED));

        let mut paths = Vec::new();
        document.for_each_path(|_, path| paths.push(PathBuf::from(path)));
        assert_eq!(paths.len(), 65);
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(DOCUMENT);
        let folder = file.parent().unwrap();
        for path in &paths {
            assert!(path.starts_with(folder), "{}", path.display());
        }
    }

    /// Deleting every node leaves none, duplicating them twice as many, the copies selected, and
    /// undoing the delete all 1,000 again, selected as they were.
    #[test]
    fn a_whole_edit_reaches_every_node() {
        let runtime = RuntimeLibrary::stock();
        for (edit, nodes, selected) in [
            (WholeEdit::Delete, 0, 0),
            (WholeEdit::Duplicate, 2000, 1000),
            (WholeEdit::UndoDelete, 1000, 1000),
        ] {
            let mut open = edit.before(runtime.cur());
            assert!(
                edit.apply(&mut open, runtime.cur()).facts.node_set,
                "{edit:?}"
            );
            let document = open.document();
            assert_eq!(document.graphs.main().iter().count(), nodes, "{edit:?}");
            assert_eq!(document.main_view.selected.len(), selected, "{edit:?}");
        }
    }

    /// The large graph is 1,000 nodes and 2 · 999 wires, and the camera shows five columns and two
    /// rows of them. The column left of them is recorded too, inside the cull's margin, with nothing
    /// of it in view.
    #[test]
    fn the_large_graph_shows_ten_of_its_thousand_nodes() {
        let mut frontend = Harness::builder(BENCH_SURFACE)
            .actions()
            .system_scale(BENCH_DPR)
            .build();
        let mut editor = Editor::new(Scene::Large, frontend.assets());
        for _ in 0..SETTLE_FRAMES {
            frontend.frame_app(&mut editor);
        }

        let graph = editor.session.open.document().graphs.main();
        assert_eq!(graph.iter().count(), 1000);
        let wires = graph
            .wiring()
            .bindings()
            .filter(|(_, binding)| matches!(binding, Binding::Wire(_)))
            .count();
        assert_eq!(wires, 1998);
        let shown = graph
            .iter()
            .filter_map(|node| frontend.rect(wid::body(GraphId::Main, node.node_id)))
            .filter(|rect| rect.size.w > 0.0)
            .count();
        assert_eq!(shown, 10);
    }
}
