mod round_trip;

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use common::{TempDir, fs};
use glam::Vec2;
use lens::MlModelPaths;
use palantir::{DockError, SplitSize};

use crate::core::document::Document;
use crate::core::document::graph_revision::GraphRevision;
use crate::core::document::graph_view::NodePlacement;
use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::document::path_holder::PathHolder;
use crate::core::document::reconciled::{DocumentRepair, ForeignPath};
use crate::core::document::tab_ref::TabRef;
use crate::core::document::touched::Touched;
use crate::core::document::view_target::ViewTarget;
use crate::core::document::viewport::Viewport;
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::edit_facts::EditFacts;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::core::io::document;
use crate::core::io::document::Replace;
use crate::core::io::document::error::{DocumentLoadError, DocumentSaveError};
use crate::core::io::document::saved_paths::SavedPaths;
use crate::core::open_document::{EditSource, Launched, Loaded, OpenDocument, Overwrite};
use crate::core::runtime_library::RuntimeLibrary;
use crate::core::status_log::StatusLog;
use scenarium::{
    Binding, BindingRejection, Compiler, Compound, CompoundId, ConstValue, CustomTypeId, DataType,
    DetachReason, EnumId, EventDecl, EventPort, Func, FuncId, GhostBinding, GhostSource, Graph,
    GraphId, GraphSet, InputDecl, InputPort, Interface, InterfacePort, Library, Node, NodeAddr,
    NodeDecl, NodeId, Numbered, OutputDecl, OutputPort, PortId, PortList, Ports, ProgramId, Repair,
    SavedPort, Subscription, SubscriptionRejection, UnknownType, Unresolved, internals,
};

#[test]
fn load_returns_the_document_error() {
    let path = PathBuf::from("not-a-document.json");

    let error = OpenDocument::load(path.clone(), &Library::default()).unwrap_err();

    assert!(matches!(
        error,
        DocumentLoadError::InvalidExtension { path: error_path } if error_path == path
    ));
}

/// An empty document holds the main graph's tab alone; the one File ▸ New and an empty launch
/// open holds the workspace, the viewer over the inspector beside the focused graph.
#[test]
fn a_new_document_opens_on_the_workspace() {
    let open = OpenDocument::default();
    assert!(open.path().is_none());
    assert_eq!(open.document.layout.all_tabs().count(), 1);

    let open = OpenDocument::new_document();
    let layout = &open.document.layout;
    let main = TabRef::Graph(GraphId::Main);
    assert_eq!(
        layout.all_tabs().collect::<Vec<_>>(),
        [
            main,
            TabRef::Viewer(ViewTarget::Active),
            TabRef::Inspector(InspectTarget::Selection)
        ]
    );
    assert_eq!(layout.groups().count(), 3);
    assert_eq!(layout.focused(), layout.find_tab(main).unwrap().group);
    assert!(!open.is_dirty(), "a layout is no edit");
}

/// A remembered document comes back as the open one; none remembered is an empty document; an
/// unloadable one degrades to an empty document, is reported, and is forgotten.
#[test]
fn preferred_document_reopens_and_a_failed_load_forgets_the_path() {
    let dir = TempDir::new("darkroom-open-document");
    let path = dir.join("preferred.darkroom");
    document::save(
        &Document::default(),
        &Library::default(),
        &path,
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();
    let mut status = StatusLog::default();
    let launch = |remembered: Option<&Path>, status: &mut StatusLog| {
        let Launched {
            open,
            forgot_remembered,
        } = OpenDocument::open_at_launch(None, remembered, status, &Library::default());
        (open.path().map(Path::to_path_buf), forgot_remembered)
    };

    assert_eq!(
        launch(Some(&path), &mut status),
        (Some(path.clone()), false)
    );
    assert_eq!(launch(None, &mut status), (None, false));
    assert_eq!(status.lines().count(), 0, "neither reports a failure");

    assert_eq!(
        launch(Some(Path::new("invalid.json")), &mut status),
        (None, true)
    );
    assert_eq!(
        status.lines().collect::<Vec<_>>(),
        ["load failed: invalid.json must use the .darkroom or .darkroomz extension"]
    );
}

/// A command-line document outranks the remembered one, which stands; an unloadable argument
/// degrades to an empty document, not to the remembered one, which still stands.
#[test]
fn a_command_line_document_outranks_the_remembered_one_and_leaves_it_alone() {
    let dir = TempDir::new("darkroom-open-document-argument");
    let named = dir.join("named.darkroom");
    document::save(
        &Document::default(),
        &Library::default(),
        &named,
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();
    // An unloadable remembered file: a named document wins over it untried.
    let remembered = Path::new("remembered.darkroom");
    let mut status = StatusLog::default();

    // The `.` component proves the path went through `std::path::absolute`, the one thing that
    // strips it. Compared as `OsStr`, since `Path`'s own `==` skips `.` components.
    let argument = dir.join(".").join("named.darkroom");
    assert_ne!(
        argument.as_os_str(),
        named.as_os_str(),
        "the fixture has to differ before the load"
    );
    let Launched {
        open,
        forgot_remembered,
    } = OpenDocument::open_at_launch(
        Some(argument),
        Some(remembered),
        &mut status,
        &Library::default(),
    );
    assert_eq!(open.path().map(Path::as_os_str), Some(named.as_os_str()));
    assert!(!forgot_remembered);
    assert_eq!(status.lines().count(), 0);

    let missing = dir.join("missing.darkroom");
    let Launched {
        open,
        forgot_remembered,
    } = OpenDocument::open_at_launch(
        Some(missing.clone()),
        Some(remembered),
        &mut status,
        &Library::default(),
    );
    assert!(open.path().is_none());
    assert!(!forgot_remembered, "the remembered one is not what failed");
    // The tail is the OS's own wording for a missing file, so only the part we compose is pinned.
    let lines = status.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 1, "one failure, not two: {lines:?}");
    let prefix = format!("load failed: {}: ", missing.display());
    assert!(lines[0].starts_with(&prefix), "got {:?}", lines[0]);

    // An empty argument has no absolute form, so it does not load, and says so.
    let mut status = StatusLog::default();
    let Launched {
        open,
        forgot_remembered,
    } = OpenDocument::open_at_launch(
        Some(PathBuf::new()),
        Some(remembered),
        &mut status,
        &Library::default(),
    );
    assert!(open.path().is_none() && !forgot_remembered);
    let lines = status.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("load failed: : "),
        "got {:?}",
        lines[0]
    );
}

/// A node names its func by id and its wiring names ports by id, so a func whose ports changed
/// still resolves: the load holds each binding to the ports as they are and keeps as a ghost
/// only what they refuse, here a wire into an input retyped to `String` and a wire from an output
/// renumbered from 1 to 2.
#[test]
fn a_node_whose_ports_changed_keeps_the_wiring_they_admit() {
    let dir = TempDir::new("darkroom-open-document-changed-ports");
    let path = dir.join("first.darkroom");
    let chain = Chain::new();
    let mut changed = Library::default();
    let moved = internals::stub_func(chain.mid.id(), "mid")
        .pure()
        .input(1, InputDecl::required("in", DataType::String))
        .output(2, OutputDecl::new("out", DataType::Int));
    changed.add(chain.src.clone());
    changed.add(moved.build());
    changed.add(chain.dst.clone());
    document::save(
        &Document::from(GraphSet::from(chain.graph.clone())),
        &chain.library(),
        &path,
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();

    let same = OpenDocument::load(path.clone(), &chain.library()).unwrap();
    assert!(same.report.is_empty());
    assert!(!same.open.dirty);

    let loaded = OpenDocument::load(path, &changed).unwrap();
    assert_eq!(
        loaded.report.reconciled.repairs,
        [
            DocumentRepair::Graph {
                graph: GraphId::Main,
                repair: Repair::GhostedBinding {
                    port: chain.into_mid,
                    binding: Binding::wire(chain.src_id, PortId::new(1)),
                    rejection: BindingRejection::WireMismatch.into(),
                },
            },
            DocumentRepair::Graph {
                graph: GraphId::Main,
                repair: Repair::GhostedBinding {
                    port: chain.into_dst,
                    binding: Binding::wire(chain.mid_id, PortId::new(1)),
                    rejection: BindingRejection::UndeclaredOutput.into(),
                },
            },
        ]
    );
    assert!(loaded.open.dirty, "a save accepts the change");
    let document = &loaded.open.document;
    assert!(document.graphs.main().find(chain.mid_id).is_some());
    assert!(document.graphs.main().ghost_node(chain.mid_id).is_none());
    assert_eq!(document.graphs.main().wiring().bindings().len(), 0);
    assert_eq!(
        document
            .graphs
            .main()
            .ghost_wiring()
            .bindings()
            .map(|(port, _)| port)
            .collect::<Vec<_>>(),
        BTreeSet::from([chain.into_mid, chain.into_dst])
            .into_iter()
            .collect::<Vec<_>>(),
        "each refused wire is kept as a ghost"
    );
    assert_eq!(
        document
            .graphs
            .main()
            .ghost_wiring()
            .binding(chain.into_dst),
        Some(&GhostBinding {
            input: None,
            source: GhostSource::Wire {
                output: OutputPort::new(chain.mid_id, PortId::new(1)),
                saved: Some(SavedPort {
                    name: "out".to_owned(),
                    data_type: DataType::Int,
                }),
            },
        }),
        "the manifest of the save names the output that left"
    );
}

/// A node whose func the library lacks leaves the graph as a ghost node with ghost wiring, the
/// document is dirty, and the graph compiles without it. Loaded against a library that holds the
/// func, it attaches again with its wiring, except a wire whose input was bound while it was a
/// ghost, which took the ghost's place.
#[test]
fn a_node_whose_func_is_missing_loads_as_a_ghost_node_and_attaches_again() {
    let dir = TempDir::new("darkroom-open-document-ghost");
    let (first, ghosted) = (dir.join("first.darkroom"), dir.join("ghosted.darkroom"));
    let chain = Chain::new();
    let Chain {
        src_id,
        mid_id,
        dst_id,
        into_mid,
        into_dst,
        ..
    } = chain;
    let mut lacking = Library::default();
    lacking.add(chain.src.clone());
    lacking.add(chain.dst.clone());
    document::save(
        &Document::from(GraphSet::from(chain.graph.clone())),
        &chain.library(),
        &first,
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();

    let mut loaded = OpenDocument::load(first, &lacking).unwrap();
    assert_eq!(
        loaded.report.reconciled.repairs,
        [DocumentRepair::Graph {
            graph: GraphId::Main,
            repair: Repair::GhostedNode {
                node_id: mid_id,
                reason: DetachReason::Unresolved(Unresolved::MissingFunc),
            },
        }]
    );
    assert!(loaded.open.dirty, "a save accepts the change");
    let document = &loaded.open.document;
    assert!(document.graphs.main().find(mid_id).is_none());
    assert_eq!(
        document
            .graphs
            .main()
            .ghost_node(mid_id)
            .and_then(|ghost| ghost.saved.clone()),
        Some(NodeDecl::Func(&chain.mid).saved()),
        "the ghost node holds what the save's manifest says `mid` declared"
    );
    let mut kept: Vec<(InputPort, Binding)> = vec![
        (into_mid, Binding::wire(src_id, PortId::new(1))),
        (into_dst, Binding::wire(mid_id, PortId::new(1))),
    ];
    kept.sort_unstable_by_key(|(port, _)| *port);
    assert_eq!(
        document
            .graphs
            .main()
            .ghost_wiring()
            .bindings()
            .map(|(port, ghost)| (port, ghost.binding()))
            .collect::<Vec<_>>(),
        kept,
        "every edge that touched it is kept as a ghost"
    );
    let compiled = Compiler::default().compile(&document.graphs, &lacking);
    assert!(
        compiled.contains(ProgramId::from(src_id)) && compiled.contains(ProgramId::from(dst_id))
    );

    // While `mid` is a ghost node, `dst` is wired to `src` instead, in place of the ghost wire.
    loaded
        .open
        .document
        .graphs
        .main_mut()
        .set_input_binding(into_dst, Binding::wire(src_id, PortId::new(1)));
    loaded
        .open
        .save_to(&lacking, &ghosted, SavedPaths::Relative, Overwrite::Always)
        .unwrap();
    let again = OpenDocument::load(ghosted.clone(), &lacking).unwrap();
    assert!(
        again.report.is_empty() && !again.open.dirty,
        "a ghost that stays one is no repair: {:?}",
        again.report
    );
    assert_eq!(again.open.document, loaded.open.document);

    let reattached = OpenDocument::load(ghosted, &chain.library()).unwrap();
    assert_eq!(
        reattached.report.reconciled.repairs,
        [
            DocumentRepair::Graph {
                graph: GraphId::Main,
                repair: Repair::Reattached { node_id: mid_id },
            },
            DocumentRepair::Graph {
                graph: GraphId::Main,
                repair: Repair::RestoredBinding {
                    port: into_mid,
                    binding: Binding::wire(src_id, PortId::new(1)),
                },
            },
        ]
    );
    let document = &reattached.open.document;
    assert!(document.graphs.main().ghost_node(mid_id).is_none());
    assert!(document.graphs.main().ghost_wiring().is_empty());
    assert_eq!(
        document.graphs.main().wiring().binding(into_mid),
        Some(&Binding::wire(src_id, PortId::new(1)))
    );
    assert_eq!(
        document.graphs.main().wiring().binding(into_dst),
        Some(&Binding::wire(src_id, PortId::new(1))),
        "the input bound while `mid` was a ghost node keeps its binding"
    );
}

/// `src → mid → dst`, each carrying an `Int` through port 1, under fixed node ids so the bindings
/// sort `mid` before `dst`.
#[derive(Debug)]
struct Chain {
    src: Func,
    mid: Func,
    dst: Func,
    graph: Graph,
    src_id: NodeId,
    mid_id: NodeId,
    dst_id: NodeId,
    into_mid: InputPort,
    into_dst: InputPort,
}

impl Chain {
    fn new() -> Self {
        let int_func = |name: &str| internals::stub_func(FuncId::unique(), name).pure();
        let src = int_func("src")
            .output(1, OutputDecl::new("out", DataType::Int))
            .build();
        let mid = int_func("mid")
            .input(1, InputDecl::required("in", DataType::Int))
            .output(1, OutputDecl::new("out", DataType::Int))
            .build();
        let dst = internals::stub_func(FuncId::unique(), "dst")
            .sink()
            .input(1, InputDecl::required("in", DataType::Int))
            .build();
        let [src_id, mid_id, dst_id] = [1, 2, 3].map(NodeId::from_u128);
        let mut graph = Graph::default();
        graph.insert(src_id, Node::from(&src));
        graph.insert(mid_id, Node::from(&mid));
        graph.insert(dst_id, Node::from(&dst));
        let into_mid = InputPort::new(mid_id, PortId::new(1));
        let into_dst = InputPort::new(dst_id, PortId::new(1));
        graph.set_input_binding(into_mid, Binding::wire(src_id, PortId::new(1)));
        graph.set_input_binding(into_dst, Binding::wire(mid_id, PortId::new(1)));
        Self {
            src,
            mid,
            dst,
            graph,
            src_id,
            mid_id,
            dst_id,
            into_mid,
            into_dst,
        }
    }

    fn library(&self) -> Library {
        let mut library = Library::default();
        for func in [&self.src, &self.mid, &self.dst] {
            library.add(func.clone());
        }
        library
    }
}

/// A drained batch whose every step joins a held gesture folds into that gesture's entry. A frame
/// sharing its batch with another edit records a plain entry, which seals the gesture before it;
/// a camera move between two frames records nothing and seals nothing.
#[test]
fn only_a_batch_wholly_in_a_gesture_folds_into_it() {
    type Edit = (Option<GestureId>, GraphIntent);

    let fixture = DocumentFixture::sample();
    let (node, other) = (fixture.node(0), fixture.node(1));
    let DocumentFixture { document, library } = fixture;
    let mut open = OpenDocument::over(document);
    let start = open.document.main_view.node_placements[&node].pos;
    let mut queue = DocumentQueue::default();
    let gesture = queue.open_gesture();
    let members: Rc<[DragStart]> = Rc::from([DragStart {
        item: ItemId::Node(node),
        pos: start,
    }]);
    let frame = |x: f32| {
        let offset = Vec2::new(x, 0.0);
        let members = Rc::clone(&members);
        (
            Some(gesture),
            GraphIntent::MoveSelection { members, offset },
        )
    };
    // Moving and selecting remeasure nothing; each step touches the main graph, and a camera
    // move, which records no step, touches none.
    let main = EditFacts {
        committed: true,
        touched: Touched::Graph(GraphId::Main),
        ..EditFacts::NONE
    };

    let mut drain = |open: &mut OpenDocument, edits: Vec<Edit>, facts: EditFacts| {
        for (gesture, intent) in edits {
            match gesture {
                Some(gesture) => queue.extend_graph_in(gesture, GraphId::Main, [intent]),
                None => queue.push_graph(GraphId::Main, intent),
            }
        }
        assert_eq!(open.drain_requests(&mut queue, &library), facts);
    };

    drain(&mut open, vec![frame(5.0)], main);
    let zoomed = Viewport {
        pan: Vec2::new(30.0, 0.0),
        zoom: 2.0,
    };
    drain(
        &mut open,
        vec![(None, GraphIntent::SetViewport { to: zoomed })],
        EditFacts::NONE,
    );
    drain(&mut open, vec![frame(9.0)], main);
    drain(
        &mut open,
        vec![
            frame(12.0),
            (
                None,
                GraphIntent::SetSelection {
                    to: BTreeSet::from([ItemId::Node(other)]),
                },
            ),
        ],
        main,
    );
    drain(&mut open, vec![frame(20.0)], main);

    let pos = |open: &OpenDocument| open.document.main_view.node_placements[&node].pos - start;
    assert_eq!(pos(&open), Vec2::new(20.0, 0.0));
    assert!(open.can_undo());
    assert_eq!(open.undo(), main);
    assert_eq!(
        pos(&open),
        Vec2::new(12.0, 0.0),
        "the frame after the batch"
    );
    assert!(open.can_undo());
    assert_eq!(open.undo(), main);
    assert_eq!(
        pos(&open),
        Vec2::new(9.0, 0.0),
        "the shared batch, as one entry"
    );
    assert!(open.document.main_view.selected.is_empty());
    assert!(open.can_undo());
    assert_eq!(open.undo(), main);
    assert_eq!(
        pos(&open),
        Vec2::ZERO,
        "the two frames before it, as one entry, the zoom between them none"
    );
    assert!(!open.can_undo());
    assert_eq!(
        open.document.main_view.viewport, zoomed,
        "no undo moves the camera"
    );
}

/// A graph's revision moves on a change of its node set alone, not on a move, a selection, or an
/// edit of another graph; the definition revision on what a digest reads, a name among it, and not
/// on a move; an edit, its undo and its redo each leave the document dirty.
#[test]
fn the_revisions_follow_what_they_name_and_every_edit_dirties() {
    let fixture = DocumentFixture::sample();
    let node = fixture.node(0);
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    let other = GraphId::Compound(CompoundId::from_u128(5));
    insert_compound(
        &mut document,
        CompoundId::from_u128(5),
        Compound::new("other", Interface::default()),
    );
    let mut open = OpenDocument::over(document);
    let mut queue = DocumentQueue::default();
    let mut drain = |open: &mut OpenDocument, intent: GraphIntent| {
        queue.push_graph(GraphId::Main, intent);
        let _ = open.drain_requests(&mut queue, &library);
    };
    let start = open.graph_revision(GraphId::Main);

    let placed = open.document.main_view.node_placements[&node].pos;
    drain(
        &mut open,
        GraphIntent::MoveSelection {
            members: Rc::from([DragStart {
                item: ItemId::Node(node),
                pos: placed,
            }]),
            offset: Vec2::new(5.0, 0.0),
        },
    );
    drain(
        &mut open,
        GraphIntent::SetSelection {
            to: BTreeSet::from([ItemId::Node(node)]),
        },
    );
    assert_eq!(
        open.graph_revision(GraphId::Main),
        start,
        "a move and a selection keep it"
    );
    assert_eq!(open.definition_revision(), 0, "and leave each definition");
    assert!(open.dirty, "a move is an edit");
    drain(
        &mut open,
        GraphIntent::RenameNode {
            node_id: node,
            to: "Renamed".to_owned(),
        },
    );
    assert_eq!(open.graph_revision(GraphId::Main), start);
    assert_eq!(open.definition_revision(), 1);
    let _ = open.undo();
    let _ = open.undo();
    assert_eq!(open.definition_revision(), 2, "the rename's undo alone");

    drain(&mut open, GraphIntent::RemoveNode { node_id: node });
    let removed = open.graph_revision(GraphId::Main);
    assert_ne!(removed, start, "a removal changes the node set");
    assert_eq!(
        open.graph_revision(other),
        GraphRevision::default(),
        "an edit of the main graph leaves another graph's revision"
    );
    open.dirty = false;
    let _ = open.undo();
    assert!(open.dirty, "undo dirties");
    let restored = open.graph_revision(GraphId::Main);
    assert_ne!(restored, removed, "undo brings the node back");

    open.dirty = false;
    let _ = open.redo();
    assert!(open.dirty, "redo dirties");
    assert_ne!(
        open.graph_revision(GraphId::Main),
        restored,
        "redo takes it out again"
    );
}

/// Esc on a held gesture takes its whole entry back, including an edit that joined it: a node
/// spawned in a drag and moved by it is gone. A cancel of a gesture an edit since sealed falls
/// back on its move.
#[test]
fn a_cancel_takes_the_gesture_back_whole() {
    let fixture = DocumentFixture::sample();
    let node = fixture.node(0);
    let DocumentFixture { document, library } = fixture;
    let mut open = OpenDocument::over(document);
    let before = open.document.clone();
    let mut queue = DocumentQueue::default();
    let gesture = queue.open_gesture();
    let spawned = NodeId::unique();
    let spawn = GraphIntent::add_node(
        Vec2::new(40.0, 40.0),
        spawned,
        open.document.graphs.main().find(node).unwrap().clone(),
    );
    let placed: Rc<[DragStart]> = Rc::from([DragStart {
        item: ItemId::Node(spawned),
        pos: Vec2::new(40.0, 40.0),
    }]);
    let frame = |x: f32| GraphIntent::MoveSelection {
        members: Rc::clone(&placed),
        offset: Vec2::new(x, 0.0),
    };
    let drain = |open: &mut OpenDocument, queue: &mut DocumentQueue| {
        let _ = open.drain_requests(queue, &library);
    };

    queue.extend_graph_in(gesture, GraphId::Main, [spawn]);
    drain(&mut open, &mut queue);
    queue.extend_graph_in(gesture, GraphId::Main, [frame(10.0)]);
    drain(&mut open, &mut queue);
    assert!(open.document.graphs.main().find(spawned).is_some());
    queue.push_cancel(gesture, GraphId::Main, frame(0.0));
    drain(&mut open, &mut queue);
    assert_eq!(
        open.document, before,
        "the spawn and its move are both gone"
    );
    assert!(!open.can_undo(), "and no entry is left");

    // Split by an edit in between, the gesture is a packed entry and the open one of the frames
    // after it: the cancel takes the open one back, and a move of its own puts the member where the
    // drag began.
    let start = open.document.main_view.node_placements[&node].pos;
    let gesture = queue.open_gesture();
    let members: Rc<[DragStart]> = Rc::from([DragStart {
        item: ItemId::Node(node),
        pos: start,
    }]);
    let moved = |x: f32| GraphIntent::MoveSelection {
        members: Rc::clone(&members),
        offset: Vec2::new(x, 0.0),
    };
    queue.extend_graph_in(gesture, GraphId::Main, [moved(10.0)]);
    drain(&mut open, &mut queue);
    queue.push_graph(
        GraphId::Main,
        GraphIntent::SetSelection {
            to: BTreeSet::from([ItemId::Node(node)]),
        },
    );
    drain(&mut open, &mut queue);
    queue.extend_graph_in(gesture, GraphId::Main, [moved(25.0)]);
    drain(&mut open, &mut queue);
    queue.push_cancel(gesture, GraphId::Main, moved(0.0));
    drain(&mut open, &mut queue);
    assert_eq!(open.document.main_view.node_placements[&node].pos, start);
    let _ = open.undo();
    assert_eq!(
        open.document.main_view.node_placements[&node].pos,
        start + Vec2::new(10.0, 0.0),
        "the cancel is one entry, over the frames before the selection"
    );
    assert!(
        open.can_undo(),
        "the drag and the selection stay in the history"
    );
}

/// A file can carry wiring on a port or event its func does not declare, which no save or graph
/// check refuses, so the load holds every binding and subscription to the library as the edit
/// gate does and removes what it refuses. Port 1 of each loads untouched; port 2, which the
/// probe leaves undeclared, is removed, reported, and leaves the document dirty.
#[test]
fn wiring_the_library_refuses_is_removed_at_load() {
    let dir = TempDir::new("darkroom-open-document-declaration");
    let path = dir.join("wired.darkroom");
    let probe = internals::stub_func(FuncId::unique(), "probe")
        .sink()
        .input(1, InputDecl::optional("a", DataType::Int))
        .output(1, OutputDecl::new("out", DataType::Int))
        .event(1, EventDecl::new("tick"), internals::stub_event())
        .build();
    let mut library = Library::default();
    library.add(probe.clone());
    let (producer, consumer) = (NodeId::unique(), NodeId::unique());
    let load = |wire: &dyn Fn(&mut Graph)| {
        let mut graph = Graph::default();
        graph.insert(producer, Node::from(&probe));
        graph.insert(consumer, Node::from(&probe));
        wire(&mut graph);
        document::save(
            &Document::from(GraphSet::from(graph)),
            &library,
            &path,
            SavedPaths::Relative,
            Replace::Any,
        )
        .unwrap();
        OpenDocument::load(path.clone(), &library).unwrap()
    };

    let declared = load(&|graph| {
        graph.set_input_binding(
            InputPort::new(consumer, PortId::new(1)),
            Binding::wire(producer, PortId::new(1)),
        );
        graph.subscribe(EventPort::new(producer, PortId::new(1)), consumer);
    });
    assert!(declared.report.is_empty());
    assert!(!declared.open.dirty);

    let refused = |loaded: &Loaded| {
        assert!(loaded.open.dirty);
        assert_eq!(
            loaded.open.document.graphs.main().wiring().bindings().len(),
            0
        );
        assert_eq!(
            loaded
                .open
                .document
                .graphs
                .main()
                .wiring()
                .subscriptions()
                .len(),
            0
        );
        let [
            DocumentRepair::Graph {
                graph: GraphId::Main,
                repair,
            },
        ] = &*loaded.report.reconciled.repairs
        else {
            panic!(
                "one graph repair, got {:?}",
                loaded.report.reconciled.repairs
            );
        };
        repair.clone()
    };
    let constant = Binding::Const(ConstValue::from(1i64));
    let loaded = load(&|graph| {
        graph.set_input_binding(InputPort::new(consumer, PortId::new(2)), constant.clone());
    });
    assert_eq!(
        refused(&loaded),
        Repair::GhostedBinding {
            port: InputPort::new(consumer, PortId::new(2)),
            binding: constant,
            rejection: BindingRejection::UndeclaredInput.into(),
        }
    );
    let loaded = load(&|graph| {
        graph.set_input_binding(
            InputPort::new(consumer, PortId::new(1)),
            Binding::wire(producer, PortId::new(2)),
        );
    });
    assert_eq!(
        refused(&loaded),
        Repair::GhostedBinding {
            port: InputPort::new(consumer, PortId::new(1)),
            binding: Binding::wire(producer, PortId::new(2)),
            rejection: BindingRejection::UndeclaredOutput.into(),
        }
    );
    let event = EventPort::new(producer, PortId::new(2));
    let loaded = load(&|graph| graph.subscribe(event, consumer));
    assert_eq!(
        refused(&loaded),
        Repair::GhostedSubscription {
            subscription: Subscription::new(event, consumer),
            rejection: SubscriptionRejection::UndeclaredEvent.into(),
        }
    );
}

/// A constant outside its input's span, as a file holds it when its func's span narrowed, loads
/// as a ghost constant, reported, as any constant the gate refuses does; one inside it loads
/// untouched.
#[test]
fn a_constant_outside_its_span_loads_as_a_ghost() {
    use scenarium::FloatSpan;

    let dir = TempDir::new("darkroom-open-document-span");
    let path = dir.join("spanned.darkroom");
    let blend = internals::stub_func(FuncId::unique(), "blend")
        .sink()
        .input(
            1,
            InputDecl::optional("Alpha", DataType::Float).float_span(FloatSpan::between(0.0, 1.0)),
        )
        .build();
    let mut library = Library::default();
    library.add(blend.clone());
    let node = NodeId::unique();
    let alpha = InputPort::new(node, PortId::new(1));
    let load = |value: f64| {
        let mut graph = Graph::default();
        graph.insert(node, Node::from(&blend));
        graph.set_input_binding(alpha, Binding::Const(ConstValue::Float(value)));
        document::save(
            &Document::from(GraphSet::from(graph)),
            &library,
            &path,
            SavedPaths::Relative,
            Replace::Any,
        )
        .unwrap();
        OpenDocument::load(path.clone(), &library).unwrap()
    };

    let inside = load(0.5);
    assert!(inside.report.is_empty(), "{:?}", inside.report);
    let outside = load(1.7);
    assert_eq!(
        outside.report.reconciled.repairs,
        [DocumentRepair::Graph {
            graph: GraphId::Main,
            repair: Repair::GhostedBinding {
                port: alpha,
                binding: Binding::Const(ConstValue::Float(1.7)),
                rejection: BindingRejection::ConstMismatch.into(),
            },
        }]
    );
    assert!(outside.open.dirty);
}

/// The sample project opens on the editor's own library with nothing to repair, as plain RON, its
/// paths naming the inputs beside it.
#[test]
fn the_sample_project_opens_clean() {
    use lens::MlModelPaths;

    use crate::core::document::sync_state::{DefinitionDigest, Synced};
    use crate::core::runtime_library::RuntimeLibrary;
    use crate::core::shared_library;

    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("sample/sample.darkroom");
    let library = RuntimeLibrary::new(&MlModelPaths::default());
    let Loaded { open, report } = OpenDocument::load(sample.clone(), library.cur()).unwrap();
    assert!(report.is_empty(), "{report:?}");
    // Each compound it last shared with the library beside it both hold as they shared it: a change
    // to what a digest reads is saved into the sample with it.
    let shared = shared_library::scan(&sample.parent().unwrap().join("library"));
    let mut shares = 0;
    for (&id, side) in &open.document.sides {
        if let Some(synced) = &side.synced {
            let theirs = shared.document(shared.entry(id).unwrap());
            let held = Synced {
                library: DefinitionDigest::of(&theirs.graphs, id),
                local: DefinitionDigest::of(&open.document.graphs, id),
            };
            assert_eq!(*synced, held, "{id:?}");
            shares += 1;
        }
    }
    assert_eq!(shares, 1);
    let mut paths = Vec::new();
    open.document
        .for_each_path(|_, path| paths.push(PathBuf::from(path)));
    paths.sort();
    let inputs = sample.parent().unwrap().join("inputs");
    assert_eq!(
        paths,
        [inputs.join("full_example.fits"), inputs.join("lena.tiff")]
    );
}

/// A load reports the path that is absolute on the other system alone, and it leaves the document
/// clean, as it changed nothing: each of these two paths is foreign on exactly one system.
#[test]
fn a_path_of_another_system_is_reported_and_leaves_the_document_clean() {
    let dir = TempDir::new("darkroom-open-foreign");
    let path = dir.join("scene.darkroom");
    let library = RuntimeLibrary::new(&MlModelPaths::default());
    let load_image = library.cur().by_name("Load Image").unwrap().clone();
    let mut fixture = DocumentFixture::default();
    let bound = [
        (fixture.add(&load_image), "/data/a.fit"),
        (fixture.add(&load_image), r"C:\data\a.fit"),
    ];
    let mut document = fixture.document;
    for (node_id, value) in bound {
        document.graphs.main_mut().set_input_binding(
            InputPort::new(node_id, PortId::new(1)),
            Binding::Const(ConstValue::FsPath(value.to_string())),
        );
    }
    document::save(
        &document,
        library.cur(),
        &path,
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();

    let loaded = OpenDocument::load(path, library.cur()).unwrap();

    let foreign: Vec<_> = bound
        .into_iter()
        .filter(|(_, value)| !Path::new(value).is_absolute())
        .map(|(node_id, value)| ForeignPath {
            holder: PathHolder::Input(NodeAddr::new(GraphId::Main, node_id)),
            path: value.to_string(),
        })
        .collect();
    assert_eq!(
        foreign.len(),
        1,
        "one is absolute here and the other is not"
    );
    assert_eq!(loaded.report.reconciled.foreign_paths, foreign);
    assert!(loaded.report.reconciled.repairs.is_empty());
    assert!(!loaded.open.dirty);
    assert_eq!(
        loaded.report.to_string(),
        "the document names 1 path(s) this system cannot read as written"
    );
}

/// A file whose pane layout palantir refuses, one of a split past its bounds, opens with its graph
/// on one pane, the main graph active, dirty, and says so; text that is no layout fails the load.
#[test]
fn a_layout_that_does_not_load_is_reset_and_reported() {
    let dir = TempDir::new("darkroom-open-layout");
    let held = CompoundId::from_u128(1);
    let path = dir.join("scene.darkroom");
    let mut fixture = DocumentFixture::default();
    fixture.node_at(Vec2::new(10.0, 20.0));
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    document.layout = OpenDocument::new_document().document.layout;
    insert_compound(
        &mut document,
        held,
        Compound::new("held", Interface::default()),
    );
    document.enter(held, None);
    let (paths, replace) = (SavedPaths::Relative, Replace::Any);
    document::save(&document, &library, &path, paths, replace).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let ratio = text.find("Ratio(").unwrap() + "Ratio(".len();
    let end = ratio + text[ratio..].find(')').unwrap();
    let with_ratio = |ratio_text: &str| {
        fs::write(&path, [&text[..ratio], ratio_text, &text[end..]].concat()).unwrap();
        OpenDocument::load(path.clone(), &library)
    };

    let Loaded { open, report } = with_ratio("7.5").unwrap();
    let error = DockError::SplitSize {
        size: SplitSize::Ratio(7.5),
    };
    assert_eq!(
        report.reconciled.repairs,
        [
            DocumentRepair::LayoutReset { error },
            DocumentRepair::ActiveReset {
                graph: GraphId::Compound(held)
            },
        ]
    );
    assert_eq!(
        report.reconciled.repairs[0].to_string(),
        "reset the panes: split size Ratio(7.5) out of bounds"
    );
    let tabs: Vec<TabRef> = open.document.layout.all_tabs().collect();
    assert_eq!(tabs, [TabRef::Graph(GraphId::Main)]);
    assert_eq!(open.document.active(), GraphId::Main);
    assert_eq!(open.document.graphs, document.graphs);
    assert_eq!(open.document.main_view, document.main_view);
    assert!(open.is_dirty(), "a save keeps the reset");

    assert!(matches!(
        with_ratio("wide").unwrap_err(),
        DocumentLoadError::Deserialize { .. }
    ));
}

/// A file whose two compounds place each other opens with the loop broken at one instance, kept
/// as a ghost node whose reason is `Recursive`, and opens the same way each time.
#[test]
fn a_loop_between_two_compounds_opens_with_one_recursive_ghost_node_every_time() {
    let dir = TempDir::new("darkroom-open-loop");
    let path = dir.join("scene.darkroom");
    let [a, b] = [1, 2].map(CompoundId::from_u128);
    let mut fixture = DocumentFixture::default();
    for id in [a, b] {
        insert_compound(
            &mut fixture.document,
            id,
            Compound::new(format!("{id:?}"), Interface::default()),
        );
    }
    // Each places the other, past the edit gate that refuses the second placement.
    for (graph, placed, node_id) in [(a, b, 10), (b, a, 20)] {
        let node = Node::instance(placed);
        let slot = fixture.document.slot_mut(GraphId::Compound(graph));
        slot.graph.insert(NodeId::from_u128(node_id), node);
        slot.view
            .node_placements
            .insert(NodeId::from_u128(node_id), NodePlacement::default());
    }
    fixture.add_instance(a);
    document::save(
        &fixture.document,
        &Library::default(),
        &path,
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();

    let first = OpenDocument::load(path.clone(), &Library::default()).unwrap();
    let ghosted: Vec<(GraphId, NodeId, DetachReason)> = first
        .report
        .reconciled
        .repairs
        .iter()
        .filter_map(|repair| match repair {
            DocumentRepair::Graph {
                graph,
                repair: Repair::GhostedNode { node_id, reason },
            } => Some((*graph, *node_id, *reason)),
            _ => None,
        })
        .collect();
    assert_eq!(ghosted.len(), 1, "{:?}", first.report.reconciled.repairs);
    assert_eq!(ghosted[0].2, DetachReason::Recursive);
    let second = OpenDocument::load(path, &Library::default()).unwrap();
    assert_eq!(
        second.report.reconciled.repairs,
        first.report.reconciled.repairs
    );
    assert_eq!(second.open.document(), first.open.document());
}

/// A compound whose interface names a type this build does not register loads as written, an
/// enum's default and an instance's constant of it included: the load reports each type and each
/// port that names it, and leaves the document clean. A repair inside a compound names the
/// compound it was made in.
#[test]
fn a_compounds_unknown_type_is_reported_and_its_repairs_name_the_compound() {
    let dir = TempDir::new("darkroom-open-unknown-type");
    let path = dir.join("scene.darkroom");
    let unknown = DataType::Custom(CustomTypeId::from_u128(77));
    let unknown_enum = DataType::Enum(EnumId::from_u128(78));
    let [port, choice] = [1, 2].map(PortId::new);
    let interface = Interface::new(Ports {
        inputs: vec![
            Numbered::new(port, InputDecl::optional("mystery", unknown)),
            Numbered::new(
                choice,
                InputDecl::optional("filter", unknown_enum)
                    .default(ConstValue::Enum("Lanczos".to_string())),
            ),
        ],
        outputs: vec![],
    });
    let id = CompoundId::from_u128(5);
    let mut fixture = DocumentFixture::default();
    insert_compound(
        &mut fixture.document,
        id,
        Compound::new("holder", interface),
    );
    let instance = fixture.add_instance(id);
    let mut document = fixture.document;
    document.graphs.main_mut().set_input_binding(
        InputPort::new(instance, choice),
        Binding::Const(ConstValue::Enum("Bicubic".to_string())),
    );
    document::save(
        &document,
        &Library::default(),
        &path,
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();

    let loaded = OpenDocument::load(path.clone(), &Library::default()).unwrap();
    let named = |data_type, port| UnknownType {
        data_type,
        ports: vec![InterfacePort {
            compound: id,
            list: PortList::Inputs,
            port,
        }],
    };
    assert_eq!(
        loaded.report.reconciled.unknown_types,
        [named(unknown, port), named(unknown_enum, choice)]
    );
    assert_eq!(loaded.open.document(), &document, "kept as written");
    assert!(loaded.report.reconciled.repairs.is_empty());
    assert!(!loaded.open.dirty, "a type kept as written is no change");

    let ghost = NodeId::from_u128(9);
    let gone = internals::stub_func(FuncId::from_u128(99), "gone").build();
    let slot = document.slot_mut(GraphId::Compound(id));
    slot.graph.insert(ghost, Node::from(&gone));
    slot.view
        .node_placements
        .insert(ghost, NodePlacement::default());
    let mut holding = Library::default();
    holding.add(gone);
    document::save(
        &document,
        &holding,
        &path,
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();
    let loaded = OpenDocument::load(path, &Library::default()).unwrap();
    assert_eq!(
        loaded.report.reconciled.repairs,
        [DocumentRepair::Graph {
            graph: GraphId::Compound(id),
            repair: Repair::GhostedNode {
                node_id: ghost,
                reason: DetachReason::Unresolved(Unresolved::MissingFunc),
            },
        }]
    );
    assert_eq!(
        loaded.report.reconciled.repairs[0].to_string(),
        format!(
            "in compound {id:?}, kept {ghost:?} as a ghost node: the library holds no func under \
             its id"
        )
    );
    assert!(loaded.open.dirty);
}

/// A save over the file as this document left it meets no conflict, twice in a row and once it is
/// deleted; one over another program's version writes nothing unless told to.
#[test]
fn a_save_asks_before_it_writes_over_another_version() {
    let dir = TempDir::new("darkroom-save-conflict");
    let path = dir.join("a.darkroom");
    let library = Library::default();
    OpenDocument::new_document()
        .save_to(&library, &path, SavedPaths::Relative, Overwrite::Always)
        .unwrap();
    let mut open = OpenDocument::load(path.clone(), &library).unwrap().open;
    let save = |open: &mut OpenDocument, overwrite| {
        open.set_dirty(true);
        open.save_to(&library, &path, SavedPaths::Relative, overwrite)
    };
    save(&mut open, Overwrite::IfUnchanged).unwrap();
    save(&mut open, Overwrite::IfUnchanged).unwrap();
    let ours = fs::read(&path).unwrap();

    fs::write(&path, b"theirs").unwrap();
    let error = save(&mut open, Overwrite::IfUnchanged).unwrap_err();
    assert!(
        matches!(&error, DocumentSaveError::ChangedOnDisk { path: named } if *named == path),
        "{error:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), b"theirs");
    assert!(open.is_dirty());

    save(&mut open, Overwrite::Always).unwrap();
    assert_eq!(fs::read(&path).unwrap(), ours);
    assert!(!open.is_dirty());

    fs::remove_file(&path).unwrap();
    save(&mut open, Overwrite::IfUnchanged).unwrap();
    assert_eq!(fs::read(&path).unwrap(), ours);
}

/// A launch through `..` opens the file under its folder's own name, so a file picked in that
/// folder is saved relative to it; through a folder that is not there it opens nothing.
#[test]
fn a_launch_through_a_parent_folder_names_the_folder_itself() {
    let dir = TempDir::new("darkroom-launch-parent");
    let path = dir.join("a.darkroom");
    let library = Library::default();
    OpenDocument::new_document()
        .save_to(&library, &path, SavedPaths::Relative, Overwrite::Always)
        .unwrap();
    let argument = dir.join("sub").join("..").join("a.darkroom");
    let launch = || {
        let mut status = StatusLog::default();
        let launched =
            OpenDocument::open_at_launch(Some(argument.clone()), None, &mut status, &library);
        let failed = status
            .cur()
            .is_some_and(|message| message.line.starts_with("load failed: "));
        assert_eq!(failed, launched.open.path().is_none());
        launched.open.path().map(Path::to_path_buf)
    };
    let climbs = |path: &Path| path.components().any(|part| part == Component::ParentDir);
    // Windows folds `..` as text, and then the folder that is not there is no matter.
    assert!(!launch().is_some_and(|path| climbs(&path)));

    fs::create_dir(dir.join("sub")).unwrap();
    let opened = launch().expect("the document opened");
    assert!(!climbs(&opened), "{}", opened.display());
    let base = opened.parent().unwrap();
    assert_eq!(
        fs::canonicalize(base).unwrap(),
        fs::canonicalize(dir.path()).unwrap()
    );

    let picked = base.join("x.fits").to_str().unwrap().to_owned();
    let mut fixture = DocumentFixture::sample();
    let input = fixture
        .document
        .graphs
        .main()
        .wiring()
        .bindings()
        .next()
        .unwrap()
        .0;
    fixture
        .document
        .graphs
        .main_mut()
        .set_input_binding(input, Binding::Const(ConstValue::FsPath(picked)));
    OpenDocument::over(fixture.document)
        .save_to(
            &fixture.library,
            &opened,
            SavedPaths::Relative,
            Overwrite::Always,
        )
        .unwrap();
    let text = fs::read_to_string(&opened).unwrap();
    assert!(text.contains("\"x.fits\""), "{text}");
}

/// An edit raised in a pane makes its graph the active one; one the app raised, as a landed pack
/// does, leaves it, and so does one of a graph no tab shows.
#[test]
fn an_edit_of_the_app_leaves_the_active_graph() {
    let active = |source: EditSource, tabbed: bool| {
        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        let mut held = Compound::new("held", Interface::default());
        let node_id = held.graph.add(fixture.plain_node());
        insert_compound(&mut fixture.document, id, held);
        let graph = GraphId::Compound(id);
        let DocumentFixture {
            mut document,
            library,
        } = fixture;
        if tabbed {
            document.enter(id, None);
            document.activate(GraphId::Main);
        }
        let mut open = OpenDocument::over(document);
        let to = "Renamed".to_owned();
        let edit = DocumentRequest::edit(graph, GraphIntent::RenameNode { node_id, to });
        let facts = open.commit([edit], &library, source);
        assert_eq!(facts.touched, Touched::Graph(graph));
        open.document.active() == graph
    };
    assert!(active(EditSource::Pane, true));
    assert!(!active(EditSource::App, true));
    assert!(!active(EditSource::Pane, false));
}
