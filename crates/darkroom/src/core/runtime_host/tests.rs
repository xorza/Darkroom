use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use common::{TempDir, fs};
use scenarium::{
    Binding, CacheMode, CompiledGraph, Compound, CompoundId, ConstValue, DynamicValue, EventPort,
    FuncId, GraphId, GraphSet, InputPort, InstancePath, Interface, Keep, Library, LogEntry,
    LogLevel, Node, NodeAddr, NodeExecStatus, NodeId, NodeStatus, PortId, ProgramId, RunKind,
    RunPhase, RunSummary, SpecialNode, WorkerActivity, WorkerMessage, WorkerReport,
};

use crate::core::document::Document;
use crate::core::document::navigation::Navigation;
use crate::core::document_file;
use crate::core::runtime_host::error::NoCompiledWork;
use crate::core::runtime_host::memory_headroom::MemoryHeadroom;
use crate::core::runtime_host::run_ask::RunAsk;
use crate::core::runtime_host::run_mode::RunMode;
use crate::core::runtime_host::{RuntimeHost, has_live_preview, refresh_seeds};
use crate::core::runtime_library::RuntimeLibrary;
use crate::core::status_log::StatusLog;
use crate::core::view_tap;
use crate::core::wake;
use crate::core::worker_bridge::test_internals::HeldRun;
use crate::core::worker_outbox::test_internals::{PATIENCE, reports_until};
use crate::internals::fixture;

/// An eviction reaches the seed's consumer cone in the program it installs (here the seed alone,
/// as nothing reads it) and nothing for a node the program holds no work for. A node in a
/// compound is evicted in every instance, as its cache mode is the authored node's.
#[test]
fn an_eviction_reaches_the_seed_cone_of_the_installed_program() {
    let (mut host, woken) = host();
    let library = library();
    let func = library.by_name("ML Denoise").expect("built-in present");
    let mut graphs = GraphSet::default();
    let node = graphs.main_mut().add_func_node(func);
    let compound = CompoundId::unique();
    let mut inner = Compound::new("inner", Interface::default());
    let inside = inner.graph.add_func_node(func);
    graphs.insert_compound(compound, inner);
    let instances = [NodeId::unique(), NodeId::unique()];
    for instance in instances {
        let placed = Node::instance(compound);
        graphs.main_mut().insert(instance, placed);
    }

    let document = Document::from(graphs);
    ask(&mut host, &document, RunAsk::Sinks).unwrap();
    let main = |node_id| NodeAddr::new(GraphId::Main, node_id);
    let evicted = |host: &mut RuntimeHost, addr| {
        host.evict_cache(&library, &document, addr)?;
        let evicted = |report: &WorkerReport| match report {
            WorkerReport::Evicted { program_ids, .. } => Some(program_ids.clone()),
            _ => None,
        };
        let reports = reports_until(
            &woken,
            |into| host.worker.drain(into),
            |report| evicted(report).is_some(),
        );
        Ok(reports.iter().find_map(evicted).unwrap())
    };
    assert_eq!(
        evicted(&mut host, main(node)),
        Ok(vec![ProgramId::from(node)])
    );
    let mut each_instance =
        instances.map(|instance| ProgramId::of(InstancePath::new(&[instance]), inside));
    each_instance.sort_unstable();
    assert_eq!(
        evicted(
            &mut host,
            NodeAddr::new(GraphId::Compound(compound), inside)
        ),
        Ok(each_instance.to_vec())
    );
    let gone = NodeId::unique();
    assert_eq!(
        evicted(&mut host, main(gone)),
        Err(NoCompiledWork),
        "a node the program has no work for reaches nothing"
    );
    assert_eq!(
        ask(&mut host, &document, RunAsk::Node(ProgramId::from(gone))),
        Err(NoCompiledWork)
    );
    assert_eq!(
        host.flush_cache(&library, &document, main(gone)),
        Err(NoCompiledWork)
    );
    assert_eq!(
        ask(&mut host, &document, RunAsk::Node(ProgramId::from(node))),
        Ok(())
    );
    assert_eq!(
        ask(&mut host, &document, RunAsk::Node(each_instance[1])),
        Ok(())
    );
}

/// The disk cache is memory-only until a document has a path, then repoints as documents open and
/// the path goes away.
#[test]
fn the_cache_root_follows_the_document() {
    let dir = TempDir::new("darkroom-runtime-host");
    let (mut host, _woken) = host();
    let [first, second] = ["first", "second"].map(|name| dir.join(format!("{name}.darkroom")));
    assert_eq!(host.disk_root, None);
    host.set_document_cache(Some(&first));
    assert_eq!(host.disk_root, Some(document_file::cache_folder(&first)));
    host.set_document_cache(None);
    assert_eq!(host.disk_root, None);
    host.swap_document(Some(&second));
    assert_eq!(host.disk_root, Some(document_file::cache_folder(&second)));
}

/// A swap ends the outgoing document's run: the sink that waits is cancelled, the one that reads it
/// never runs, and the worker lets the program go.
#[test]
fn a_swap_ends_the_outgoing_documents_run() {
    let mut held = HeldRun::new();
    let (mut host, woken) = host();
    host.run_program(Arc::clone(&held.compiled), WorkerMessage::RunSinks);
    held.wait_entered();

    host.swap_document(None);
    let reports = reports_until(
        &woken,
        |into| host.worker.drain(into),
        |report| matches!(report, WorkerReport::Cleared(_)),
    );
    let ended: Vec<_> = reports
        .iter()
        .filter(|report| {
            matches!(
                report,
                WorkerReport::Completed(_) | WorkerReport::Cleared(_)
            )
        })
        .collect();
    assert!(
        matches!(
            ended.as_slice(),
            [WorkerReport::Completed(summary), WorkerReport::Cleared(_)] if summary.cancelled
        ),
        "{reports:?}"
    );
    assert_eq!(held.after.count(), 0);
}

/// What a drain means for the pictures, each named by the node it is shown for. A value counts where
/// the program installed last before it holds its node, and none of a program that went does: those
/// are left to free. An eviction takes the pictures of its nodes. Nothing said of a tap reaches the
/// record.
#[test]
fn a_drain_answers_what_it_means_for_the_pictures() {
    let [shown, other, viewed] = [1, 2, 3].map(|id| ProgramId::from(NodeId::from_u128(id)));
    let tap = view_tap::tap(viewed);
    let func = FuncId::from_u128(1);
    let program = || WorkerReport::Installed {
        compiled: Arc::new(CompiledGraph::bare([
            (shown, func),
            (viewed, func),
            (tap, view_tap::TAP_FUNC_ID),
        ])),
        cache_ram_bytes: 0,
    };
    let empty = || WorkerReport::Installed {
        compiled: Arc::default(),
        cache_ram_bytes: 0,
    };
    let evicted = WorkerReport::Evicted {
        program_ids: vec![shown, tap],
        cache_ram_bytes: 0,
    };
    let cases = [
        (vec![program()], vec![], vec![shown, viewed], 1),
        (vec![], vec![], vec![], 3),
        (vec![program(), empty()], vec![], vec![], 3),
        (
            vec![program(), evicted],
            vec![shown, viewed],
            vec![shown, viewed],
            1,
        ),
    ];
    for (reports, evicted, published, unshown) in cases {
        let case = format!("{reports:?}");
        let (mut host, _woken) = host();
        let values = [shown, other, tap].map(|program_id| WorkerReport::Published {
            program_id,
            value: DynamicValue::from(5_i64),
        });
        host.drained = reports.into_iter().chain(values).collect();
        let news = host.take_in(&mut StatusLog::default());
        assert!(host.drained.is_empty());
        assert_eq!(news.evicted, evicted, "{case}");
        assert_eq!(news.unshown.len(), unshown, "{case}");
        let news: Vec<_> = news.published.into_iter().map(|(id, _)| id).collect();
        assert_eq!(news, published, "{case}");
    }

    let (mut host, _woken) = host();
    let row = |program_id| NodeStatus {
        program_id,
        status: Some(NodeExecStatus::MissingInputs {
            ports: vec![PortId::new(1)],
        }),
        ram_bytes: 5,
    };
    let summary = RunSummary {
        kind: RunKind::Asked,
        nodes: vec![row(tap), row(viewed)],
        logs: vec![LogEntry {
            program_id: tap,
            level: LogLevel::Info,
            message: "of the tap".to_owned(),
        }],
        ..RunSummary::default()
    };
    let started = WorkerReport::Progress {
        program_id: tap,
        phase: RunPhase::Started { at: Instant::now() },
    };
    host.drained = [
        program(),
        started,
        WorkerReport::Completed(Box::new(summary)),
    ]
    .into();
    let mut status = StatusLog::default();
    host.take_in(&mut status);
    assert!(host.record.has_row(viewed));
    assert!(!host.record.has_row(tap));
    assert_eq!(
        status.cur().unwrap().line,
        "Run incomplete: 1 node missing an input"
    );
}

/// A file opened again during its own run shows nothing of that run, though its nodes have the same
/// ids: not its rows, not its values. The activity still ends.
#[test]
fn a_file_opened_again_during_its_run_shows_nothing_of_it() {
    let mut held = HeldRun::new();
    let (mut host, woken) = host();
    let mut status = StatusLog::default();
    host.run_program(Arc::clone(&held.compiled), WorkerMessage::RunSinks);
    held.wait_entered();
    host.sync(&mut status);
    assert!(host.record.has_row(held.held));
    assert!(host.record.activity().run.is_some());

    host.swap_document(None);
    loop {
        assert!(!host.record.has_row(held.held));
        assert!(host.record.compiled().is_none());
        assert_eq!(status.cur(), None);
        if host.record.activity().run.is_none() && host.record.cache_ram_bytes() == 0 {
            break;
        }
        woken
            .recv_timeout(PATIENCE)
            .expect("the worker says that the run ended");
        host.sync(&mut status);
    }
    host.run_program(Arc::clone(&held.compiled), WorkerMessage::RunSinks);
    held.release();
    while !host.runs_are_over() {
        woken.recv_timeout(PATIENCE).expect("the run ends");
        host.sync(&mut status);
    }
    assert!(host.record.has_row(held.held));
}

/// Run on Change runs each preview that is on, in the main graph and in an instance that is on. One
/// that is off, or lies in an instance that is, asks for nothing, as does another func's node.
#[test]
fn run_on_change_runs_the_previews_that_are_on() {
    let library = library();
    let preview = library.by_name("Preview").unwrap();
    let mut graphs = GraphSet::default();
    let compound = CompoundId::unique();
    let mut inner = Compound::new("inner", Interface::default());
    let inside = inner.graph.add_func_node(preview);
    graphs.insert_compound(compound, inner);
    let main = graphs.main_mut();
    main.add_func_node(library.by_name("Add").unwrap());
    let [on, off] = [(); 2].map(|()| main.add_func_node(preview));
    let [instance_on, instance_off] = [(); 2].map(|()| main.add(Node::instance(compound)));
    for node_id in [off, instance_off] {
        main.find_mut(node_id).unwrap().disabled = true;
    }
    let (mut host, _woken) = host();
    let compiled = host.compile(&library, &Document::from(graphs.clone()));
    let mut seeds = refresh_seeds(&compiled);
    seeds.sort_unstable();
    let inside_on = ProgramId::of(InstancePath::new(&[instance_on]), inside);
    let mut expected = [ProgramId::from(on), inside_on];
    expected.sort_unstable();
    assert_eq!(seeds, expected);

    let main = graphs.main_mut();
    for node_id in [on, instance_on] {
        main.find_mut(node_id).unwrap().disabled = true;
    }
    let document = Document::from(graphs);
    host.refresh(&library, &document, |_| true, RunMode::OnChange);
    assert_eq!(host.runs_asked(), 0, "no preview is on");
}

/// Run takes the place of a refresh, which would never end here: the refresh is cancelled, and the
/// run asked for is over.
#[test]
fn a_run_asked_for_takes_the_place_of_a_refresh() {
    let mut held = HeldRun::new();
    let (mut host, woken) = host();
    let refresh = WorkerMessage::RefreshNodes {
        program_ids: vec![held.held],
    };
    host.run_program(Arc::clone(&held.compiled), refresh);
    held.wait_entered();

    ask(&mut host, &Document::default(), RunAsk::Sinks).unwrap();
    let reports = reports_until(
        &woken,
        |into| host.worker.drain(into),
        |report| matches!(report, WorkerReport::Fence(2)),
    );
    let ended: Vec<_> = reports
        .iter()
        .filter(|report| matches!(report, WorkerReport::Completed(_) | WorkerReport::Fence(_)))
        .collect();
    assert!(
        matches!(
            ended.as_slice(),
            [WorkerReport::Completed(run), .., WorkerReport::Fence(2)] if run.cancelled
        ),
        "{reports:?}"
    );
}

/// An edit reaches a running event loop of a document with no preview: what a tick prints follows
/// the constant. The loop is on from its start until its stop, and a refresh after that asks for
/// nothing.
#[test]
fn a_refresh_hands_a_running_event_loop_the_edited_document() {
    let library = library();
    let (mut host, woken) = host();
    let mut document = Document::default();
    let graph = document.graphs.main_mut();
    let [frame, print] =
        ["Frame Event", "Print"].map(|name| graph.add_func_node(library.by_name(name).unwrap()));
    graph.set_input_binding(
        InputPort::new(frame, PortId::new(1)),
        Binding::from(ConstValue::Float(100.0)),
    );
    graph.subscribe(EventPort::new(frame, PortId::new(2)), print);
    let say = |document: &mut Document, line: &str| {
        document.graphs.main_mut().set_input_binding(
            InputPort::new(print, PortId::new(1)),
            Binding::from(ConstValue::String(line.to_owned())),
        );
    };
    let looping = |event_loop| WorkerActivity {
        run: None,
        event_loop,
    };
    let until_said = |host: &mut RuntimeHost, line: &str| {
        reports_until(
            &woken,
            |into| host.worker.drain(into),
            |report| {
                matches!(report, WorkerReport::Completed(run)
                    if run.activity == looping(true)
                        && run.logs.iter().any(|log| log.message == line))
            },
        );
    };

    say(&mut document, "1");
    ask(&mut host, &document, RunAsk::EventLoop).unwrap();
    until_said(&mut host, "1");
    say(&mut document, "2");
    host.owe_refresh();
    host.refresh(&library, &document, |_| true, RunMode::OnChange);
    assert_eq!(host.runs_asked(), 2);
    until_said(&mut host, "2");

    host.stop_event_loop();
    reports_until(
        &woken,
        |into| host.worker.drain(into),
        |report| matches!(report, WorkerReport::Activity(activity) if *activity == looping(false)),
    );
    host.owe_refresh();
    host.refresh(&library, &document, |_| true, RunMode::OnChange);
    assert_eq!(host.runs_asked(), 2, "nothing shows by itself");
}

/// Nothing is asked of the worker for the previews of a document that runs none, here one inside a
/// compound placed nowhere, for a node that is gone, or with no preview in it at all.
#[test]
fn a_document_that_runs_nothing_asks_nothing() {
    let library = library();
    let (mut host, _woken) = host();
    let mut document = Document::default();
    kept_on_disk(&library, &mut document);
    let mut unplaced = Compound::new("unplaced", Interface::default());
    let preview = library.by_name("Preview").unwrap();
    unplaced.graph.add_func_node(preview);
    let mut with_preview = Document::from(document.graphs.clone());
    with_preview
        .graphs
        .insert_compound(CompoundId::unique(), unplaced);
    assert!(!has_live_preview(&document.graphs));
    assert!(has_live_preview(&with_preview.graphs));

    for document in [&document, &with_preview] {
        host.owe_refresh();
        host.refresh(&library, document, |_| true, RunMode::OnChange);
        let gone = ProgramId::from(NodeId::unique());
        assert_eq!(
            ask(&mut host, document, RunAsk::Node(gone)),
            Err(NoCompiledWork)
        );
    }
    assert_eq!(host.runs_asked(), 0);
}

/// A document's first save writes the values it computed while it had nowhere to keep them, with no
/// run asked for after it. Another root after that gets none by itself: a flush there would write a
/// document's values into the cache of the one that takes its place.
#[test]
fn a_first_save_writes_the_values_computed_before_it() {
    let library = library();
    let dir = TempDir::new("darkroom-runtime-host-flush");
    let [first, other] = ["first", "other"].map(|name| dir.join(format!("{name}.darkroom")));
    let (mut host, woken) = host();
    let mut document = Document::default();
    let node = ProgramId::from(kept_on_disk(&library, &mut document));
    let until_fence = |host: &mut RuntimeHost, fence: u64| {
        reports_until(
            &woken,
            |into| host.worker.drain(into),
            |report| matches!(report, WorkerReport::Fence(over) if *over == fence),
        );
    };
    ask(&mut host, &document, RunAsk::Node(node)).unwrap();
    until_fence(&mut host, 1);
    for (path, fence) in [(&first, 2), (&other, 3)] {
        host.set_document_cache(Some(path));
        host.worker.post([WorkerMessage::Fence(fence)]);
        until_fence(&mut host, fence);
    }
    let kept = fs::read_dir(document_file::cache_folder(&first))
        .unwrap()
        .count();
    assert_eq!(kept, 2, "the folder's .gitignore and the one blob");
    assert!(!fs::exists(document_file::cache_folder(&other)));
}

/// The refresh an edit owes goes in the batch of the run asked for after it: in On Change with any
/// run, in Manual with a run of the graph alone, where it is owed until then. A look in On Change
/// owes one and sends nothing, and a run of a node that is gone leaves it owed.
#[test]
fn a_run_asked_for_pays_the_refresh_owed() {
    let library = library();
    let mut graphs = GraphSet::default();
    let preview = graphs
        .main_mut()
        .add_func_node(library.by_name("Preview").unwrap());
    let other = graphs
        .main_mut()
        .add_func_node(library.by_name("Add").unwrap());
    let document = Document::from(graphs);
    let node = |node_id: NodeId| ProgramId::from(node_id);
    let cases = [
        (RunAsk::Sinks, [true, true]),
        (RunAsk::Node(node(other)), [false, true]),
        (RunAsk::EventLoop, [false, true]),
        (RunAsk::View(node(preview)), [false, false]),
        (RunAsk::Node(node(NodeId::unique())), [false, false]),
    ];
    for (ask, pays) in cases {
        for (mode, pays) in [RunMode::Manual, RunMode::OnChange].into_iter().zip(pays) {
            let (mut host, woken) = host();
            let sent = host.ask(&library, &document, |_| true, mode, ask);
            let gone = matches!(ask, RunAsk::Node(id) if id != node(other));
            assert_eq!(sent.is_err(), gone);
            let asked = host.runs_asked();
            let sends = !gone && (mode, ask) != (RunMode::OnChange, RunAsk::View(node(preview)));
            assert_eq!(asked, u64::from(sends), "{ask:?} in {mode:?}");
            if pays {
                let reports = reports_until(
                    &woken,
                    |into| host.worker.drain(into),
                    |report| matches!(report, WorkerReport::Fence(1)),
                );
                let ran = reports.iter().any(|report| {
                    matches!(report, WorkerReport::Completed(run)
                        if run.nodes.iter().any(|ran| ran.program_id == node(preview)))
                });
                assert!(ran, "{ask:?} in {mode:?} runs the preview: {reports:?}");
            }
            host.refresh(&library, &document, |_| true, RunMode::OnChange);
            assert_eq!(
                host.runs_asked(),
                asked + u64::from(!pays),
                "{ask:?} in {mode:?}"
            );
        }
    }
}

/// A run cancelled in Manual brought up nothing it is sure of, so the refresh it paid is owed again, and
/// turning Run on Change on shows what changed. In On Change a cancel stops the work, and one that finds
/// each run over owes nothing.
#[test]
fn a_run_cancelled_in_manual_owes_the_refresh_again() {
    let library = library();
    let mut graphs = GraphSet::default();
    graphs
        .main_mut()
        .add_func_node(library.by_name("Preview").unwrap());
    let document = Document::from(graphs);
    let cases = [
        (RunMode::Manual, false, 2),
        (RunMode::OnChange, false, 1),
        (RunMode::Manual, true, 1),
        (RunMode::OnChange, true, 1),
    ];
    for (mode, over, asked) in cases {
        let (mut host, woken) = host();
        host.ask(&library, &document, |_| true, mode, RunAsk::Sinks)
            .unwrap();
        while over && !host.runs_are_over() {
            woken.recv_timeout(PATIENCE).unwrap();
            host.sync(&mut StatusLog::default());
        }
        host.cancel_run(mode);
        host.refresh(&library, &document, |_| true, RunMode::OnChange);
        assert_eq!(host.runs_asked(), asked, "{mode:?}, over: {over}");
    }
}

/// Each program a cache command sends holds a tap on what a viewer shows, as a run's does: without
/// it, the picture a run published ahead of the command is of a program that went.
#[test]
fn a_cache_command_keeps_what_the_viewers_show_in_the_program() {
    let library = library();
    let (mut host, woken) = host();
    let load = library.by_name("Load Image").unwrap();
    let mut graphs = GraphSet::default();
    let node = graphs.main_mut().add_func_node(load);
    let addr = NodeAddr::new(GraphId::Main, node);
    let mut document = Document::from(graphs);
    document.navigate(Navigation::ViewNode(ProgramId::from(node)));
    let tap = view_tap::tap(ProgramId::from(node));

    ask(&mut host, &document, RunAsk::View(ProgramId::from(node))).unwrap();
    host.flush_cache(&library, &document, addr).unwrap();
    host.evict_cache(&library, &document, addr).unwrap();
    let reports = reports_until(
        &woken,
        |into| host.worker.drain(into),
        |report| matches!(report, WorkerReport::Evicted { .. }),
    );
    let tapped: Vec<_> = reports
        .iter()
        .filter_map(|report| match report {
            WorkerReport::Installed { compiled, .. } => Some(compiled.contains(tap)),
            _ => None,
        })
        .collect();
    assert!(!tapped.is_empty());
    assert!(tapped.iter().all(|&tapped| tapped), "{tapped:?}");
}

/// Short of memory, a run keeps what a viewer shows, as the editor holds the same image: shown
/// anew, the picture comes of the kept one, where its node would load its file again.
#[test]
fn a_run_short_of_memory_keeps_what_a_viewer_shows() {
    let dir = TempDir::new("darkroom-runtime-host-held");
    let library = library();
    let (mut host, woken) = host();
    // No machine keeps this much free, so each run is short of it.
    host.set_memory_headroom(MemoryHeadroom::Gib(u32::MAX));
    let project = fixture::pictures(dir.path());
    let mut document = document_file::load(&project).unwrap().document.document;
    let photo = ProgramId::from(named(&document, "Photo"));
    document.navigate(Navigation::ViewNode(photo));
    for run in 1..=2 {
        let look = RunAsk::View(photo);
        host.ask(&library, &document, |_| false, RunMode::Manual, look)
            .unwrap();
        let reports = reports_until(
            &woken,
            |into| host.worker.drain(into),
            |report| matches!(report, WorkerReport::Fence(over) if *over == run),
        );
        let cached = reports.iter().any(|report| {
            matches!(report, WorkerReport::Completed(run)
                if run.nodes.iter().any(|row| row.program_id == photo
                    && matches!(row.status, Some(NodeExecStatus::Cached))))
        });
        assert_eq!(cached, run == 2, "run {run}: {reports:?}");
    }
}

/// A viewer follows an event that runs the sinks, as a Preview node does, though the node it shows is
/// no sink: the first run a frame event fires publishes the picture. A loop asked for in Manual gives
/// none by itself.
#[test]
fn a_viewer_follows_an_event_that_runs_the_sinks() {
    let library = library();
    let dir = TempDir::new("darkroom-runtime-host-viewed-event");
    let (mut host, woken) = host();
    let project = fixture::pictures(dir.path());
    let mut document = document_file::load(&project).unwrap().document.document;
    let photo = named(&document, "Photo");
    let main = document.graphs.main_mut();
    let frame = main.add_func_node(library.by_name("Frame Event").unwrap());
    let run_sinks = main.add(Node::from(SpecialNode::RunSinks));
    main.set_input_binding(
        InputPort::new(frame, PortId::new(1)),
        Binding::from(ConstValue::Float(100.0)),
    );
    main.subscribe(EventPort::new(frame, PortId::new(2)), run_sinks);
    document.navigate(Navigation::ViewNode(ProgramId::from(photo)));

    ask(&mut host, &document, RunAsk::EventLoop).unwrap();
    let mut published = Vec::new();
    reports_until(
        &woken,
        |into| {
            host.worker.drain(into);
            published.extend(into.iter().filter_map(|report| match report {
                WorkerReport::Published { program_id, .. } => Some(*program_id),
                _ => None,
            }));
        },
        |report| {
            matches!(report, WorkerReport::Completed(run)
            if run.nodes.iter().any(|ran| {
                ran.program_id == ProgramId::from(run_sinks)
                    && matches!(ran.status, Some(NodeExecStatus::Executed { .. }))
            }))
        },
    );
    assert_eq!(published, [view_tap::tap(ProgramId::from(photo))]);
}

/// The editor's library, which a test reads beside its host.
fn library() -> Library {
    RuntimeLibrary::stock().into_cur()
}

/// Ask `host` for a run of `document` in Manual, with every value shown.
fn ask(host: &mut RuntimeHost, document: &Document, ask: RunAsk) -> Result<(), NoCompiledWork> {
    host.ask(&library(), document, |_| true, RunMode::Manual, ask)
}

/// A host of a test, and the wakes its worker sends.
fn host() -> (RuntimeHost, Receiver<()>) {
    let (wake, woken) = wake::test_internals::channel();
    let host = RuntimeHost::new(wake, MemoryHeadroom::default());
    (host, woken)
}

/// The node of `document`'s main graph that is named `name`.
fn named(document: &Document, name: &str) -> NodeId {
    let main = document.graphs.main();
    main.iter()
        .find(|node| node.name.as_deref() == Some(name))
        .expect("the document holds it")
        .node_id
}

/// Add a node to `document` that computes a number and keeps it in RAM and on disk.
fn kept_on_disk(library: &Library, document: &mut Document) -> NodeId {
    let add = library.by_name("Add").expect("built-in present");
    let graph = document.graphs.main_mut();
    let node = graph.add_func_node(add);
    for input in add.inputs() {
        graph.set_input_binding(
            InputPort::new(node, input.id),
            Binding::from(ConstValue::Float(1.0)),
        );
    }
    *graph.find_mut(node).unwrap().cache_mut().unwrap() = CacheMode {
        ram: Keep::Always,
        disk: true,
    };
    node
}
