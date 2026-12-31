use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use common::{TempDir, fs};
use lens::MlModelPaths;
use scenarium::{
    Binding, CacheMode, Compound, CompoundId, ConstValue, EventPort, GraphId, GraphSet, InputPort,
    InstancePath, Interface, Keep, Node, NodeAddr, NodeId, PortId, ProgramId, WorkerActivity,
    WorkerReport,
};

use crate::core::document::Document;
use crate::core::io::cache;
use crate::core::io::preferences::memory_headroom::MemoryHeadroom;
use crate::core::runtime_host::error::NoCompiledWork;
use crate::core::runtime_host::{CacheRootChange, RuntimeHost};
use crate::core::wake;
use crate::core::worker_bridge::RunAsk;
use crate::core::worker_bridge::test_internals::HeldRun;
use crate::core::worker_outbox::test_internals::reports_until;

/// The default value seeded into `func`'s model-path input (index 1), read back through the
/// published library.
fn ml_model_default(host: &RuntimeHost, func: &str) -> Option<ConstValue> {
    host.library.cur().by_name(func).unwrap().inputs()[1]
        .default_value
        .clone()
}

/// An eviction reaches the seed's consumer cone in the program it installs (here the seed alone,
/// as nothing reads it) and nothing for a node the program holds no work for. A node in a
/// compound is evicted in every instance, as its cache mode is the authored node's.
#[test]
fn an_eviction_reaches_the_seed_cone_of_the_installed_program() {
    let (mut host, woken) = host();
    let func = host
        .library
        .cur()
        .by_name("ML Denoise")
        .expect("built-in present");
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
    let graphs = &document.graphs;
    host.run_once(&document, |_| true);
    let main = |node_id| NodeAddr::new(GraphId::Main, node_id);
    let evicted = |host: &mut RuntimeHost, addr| {
        host.evict_cache(graphs, addr)?;
        let evicted = |report: &WorkerReport| match report {
            WorkerReport::Evicted { program_ids, .. } => Some(program_ids.clone()),
            _ => None,
        };
        let reports = reports_until(
            &woken,
            |into| host.drain(into),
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
        host.run_node(&document, |_| true, ProgramId::from(gone)),
        Err(NoCompiledWork)
    );
    assert_eq!(host.flush_cache(graphs, main(gone)), Err(NoCompiledWork));
    assert_eq!(
        host.run_node(&document, |_| true, ProgramId::from(node)),
        Ok(())
    );
    assert_eq!(host.run_node(&document, |_| true, each_instance[1]), Ok(()));
}

#[test]
fn ml_defaults_follow_preferences_and_the_cache_root_follows_the_document() {
    let dir = TempDir::new("darkroom-runtime-host");
    // Under the temp dir, so absolute on every platform: a rooted Unix path has no drive on
    // Windows.
    let model = |name: &str| dir.join(name).to_str().unwrap().to_owned();
    let denoise_path = model("host-denoise.onnx");
    let star_removal_path = model("host-stars.onnx");
    let mut ml_models = MlModelPaths {
        denoise: Some(denoise_path.as_str().into()),
        star_removal: Some(star_removal_path.as_str().into()),
    };
    let mut host = RuntimeHost::new(
        wake::internals::noop(),
        &ml_models,
        MemoryHeadroom::default(),
    );

    // Startup seeds the ML nodes' path inputs from the preferences.
    assert_eq!(
        ml_model_default(&host, "ML Denoise"),
        Some(ConstValue::FsPath(denoise_path))
    );
    assert_eq!(
        ml_model_default(&host, "ML Star Removal"),
        Some(ConstValue::FsPath(star_removal_path))
    );

    // A later preferences edit republishes the library with the new paths.
    let updated_denoise_path = model("updated-denoise.onnx");
    let updated_star_removal_path = model("updated-stars.onnx");
    ml_models.denoise = Some(updated_denoise_path.as_str().into());
    ml_models.star_removal = Some(updated_star_removal_path.as_str().into());
    host.set_ml_model_paths(&ml_models);
    assert_eq!(
        ml_model_default(&host, "ML Denoise"),
        Some(ConstValue::FsPath(updated_denoise_path))
    );
    assert_eq!(
        ml_model_default(&host, "ML Star Removal"),
        Some(ConstValue::FsPath(updated_star_removal_path))
    );

    // The disk cache is memory-only until a document has a path, then repoints as documents open
    // and the path goes away. Pointing it creates nothing on disk: the root appears, with its
    // `.gitignore`, only when a compiled program holds a disk-backed node.
    let first_path = dir.join("first.darkroom");
    let second_path = dir.join("second.darkroom");
    let (first_root, second_root) = (cache::root(&first_path), cache::root(&second_path));
    assert_eq!(root_of(&host), None);
    host.set_document_cache(Some(&first_path));
    assert_eq!(root_of(&host), Some(first_root.as_path()));
    assert!(
        !fs::exists(&first_root),
        "opening a document writes nothing"
    );

    let mut document = Document::default();
    let func = host
        .library
        .cur()
        .by_name("ML Denoise")
        .expect("built-in present");
    let node = document.graphs.main_mut().add_func_node(func);
    host.run_once(&document, |_| true);
    assert!(
        !fs::exists(&first_root),
        "a memory-only program writes nothing"
    );

    *document
        .graphs
        .main_mut()
        .find_mut(node)
        .unwrap()
        .cache_mut()
        .unwrap() = CacheMode {
        ram: Keep::Never,
        disk: true,
    };
    host.run_once(&document, |_| true);
    assert!(
        fs::is_file(first_root.join(".gitignore")),
        "a disk-backed program prepares the root before it can write"
    );

    // A new root under a disk-backed program is prepared at once: the installed program writes
    // into it from the next value.
    host.set_document_cache(Some(&second_path));
    assert_eq!(root_of(&host), Some(second_root.as_path()));
    assert!(fs::is_file(second_root.join(".gitignore")));
    host.set_document_cache(None);
    assert_eq!(root_of(&host), None);

    // So is the root an unsaved document gains on its first save, which the flush writes into.
    let third_path = dir.join("third.darkroom");
    host.set_document_cache(Some(&third_path));
    assert!(fs::is_file(cache::root(&third_path).join(".gitignore")));

    // A cleared program holds no disk-backed node, so a root after it waits.
    let fourth_path = dir.join("fourth.darkroom");
    host.swap_document(Some(&fourth_path));
    assert_eq!(root_of(&host), Some(cache::root(&fourth_path).as_path()));
    assert!(
        !fs::exists(cache::root(&fourth_path)),
        "nothing can write there"
    );
}

/// A swap ends the outgoing document's run: the sink that waits is cancelled, the one that reads it
/// never runs, and the worker lets the program go.
#[test]
fn a_swap_ends_the_outgoing_documents_run() {
    let mut held = HeldRun::new();
    let (mut host, woken) = host();
    host.run_program(
        Arc::clone(&held.compiled),
        RunAsk::Sinks { also: Vec::new() },
    );
    held.wait_entered();

    host.swap_document(None);
    let reports = reports_until(
        &woken,
        |into| host.drain(into),
        |report| matches!(report, WorkerReport::Cleared),
    );
    let ended: Vec<_> = reports
        .iter()
        .filter(|report| matches!(report, WorkerReport::Completed(_) | WorkerReport::Cleared))
        .collect();
    assert!(
        matches!(
            ended.as_slice(),
            [WorkerReport::Completed(summary), WorkerReport::Cleared] if summary.cancelled
        ),
        "{reports:?}"
    );
    assert_eq!(held.after.count(), 0);
}

/// Run takes the place of a refresh, which would never end here: the refresh is cancelled, and the
/// run asked for is over.
#[test]
fn a_run_asked_for_takes_the_place_of_a_refresh() {
    let mut held = HeldRun::new();
    let (mut host, woken) = host();
    let refresh = RunAsk::Refresh(vec![held.held]);
    host.run_program(Arc::clone(&held.compiled), refresh);
    held.wait_entered();

    host.run_once(&Document::default(), |_| true);
    let reports = reports_until(
        &woken,
        |into| host.drain(into),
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
    let (mut host, woken) = host();
    let mut document = Document::default();
    let graph = document.graphs.main_mut();
    let [frame, print] = ["Frame Event", "Print"]
        .map(|name| graph.add_func_node(host.library.cur().by_name(name).unwrap()));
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
            |into| host.drain(into),
            |report| {
                matches!(report, WorkerReport::Completed(run)
                    if run.activity == looping(true)
                        && run.logs.iter().any(|log| log.message == line))
            },
        );
    };

    say(&mut document, "1");
    host.start_event_loop(&document, |_| true);
    until_said(&mut host, "1");
    say(&mut document, "2");
    host.refresh(&document, |_| true);
    assert_eq!(host.runs_asked(), 2);
    until_said(&mut host, "2");

    host.stop_event_loop();
    reports_until(
        &woken,
        |into| host.drain(into),
        |report| matches!(report, WorkerReport::Activity(activity) if *activity == looping(false)),
    );
    host.refresh(&document, |_| true);
    assert_eq!(host.runs_asked(), 2, "nothing shows by itself");
}

/// A compile alone makes no cache folder, as for the previews of a document that runs none, here
/// one inside a compound placed nowhere, and for a node that is gone; and with no preview in it
/// at all, nothing is asked. The first run sent makes it.
#[test]
fn a_document_that_runs_nothing_makes_no_cache_folder() {
    let dir = TempDir::new("darkroom-runtime-host-idle");
    let path = dir.join("idle.darkroom");
    let (mut host, _woken) = host();
    host.set_document_cache(Some(&path));
    let mut document = Document::default();
    let node = kept_on_disk(&host, &mut document);
    let mut unplaced = Compound::new("unplaced", Interface::default());
    let preview = host.library.cur().by_name("Preview").unwrap();
    unplaced.graph.add_func_node(preview);
    let mut with_preview = Document::from(document.graphs.clone());
    with_preview
        .graphs
        .insert_compound(CompoundId::unique(), unplaced);
    assert!(!document.has_live_preview());
    assert!(with_preview.has_live_preview());

    for document in [&document, &with_preview] {
        host.refresh(document, |_| true);
        let gone = ProgramId::from(NodeId::unique());
        assert_eq!(host.run_node(document, |_| true, gone), Err(NoCompiledWork));
    }
    assert_eq!(host.runs_asked(), 0);
    assert!(!fs::exists(cache::root(&path)));

    host.run_node(&document, |_| true, ProgramId::from(node))
        .unwrap();
    assert!(fs::is_dir(cache::root(&path)));
}

/// A document's first save writes the values it computed while it had nowhere to keep them: a run
/// that finds one in RAM stores nothing, so the flush alone can leave the blob beside `.gitignore`.
#[test]
fn a_first_save_writes_the_values_computed_before_it() {
    let dir = TempDir::new("darkroom-runtime-host-flush");
    let path = dir.join("saved.darkroom");
    let (mut host, woken) = host();
    let mut document = Document::default();
    let node = ProgramId::from(kept_on_disk(&host, &mut document));
    let run = |host: &mut RuntimeHost| {
        host.run_node(&document, |_| true, node).unwrap();
        let asked = host.runs_asked();
        reports_until(
            &woken,
            |into| host.drain(into),
            |report| matches!(report, WorkerReport::Fence(over) if *over == asked),
        );
    };
    run(&mut host);
    host.set_document_cache(Some(&path));
    // Its fence answers past the flush.
    run(&mut host);
    let kept = fs::read_dir(cache::root(&path)).unwrap().count();
    assert_eq!(kept, 2, "the folder's .gitignore and the one blob");
}

/// A host of a test, and the wakes its worker sends.
fn host() -> (RuntimeHost, Receiver<()>) {
    let (wake, woken) = wake::test_internals::channel();
    let host = RuntimeHost::new(wake, &MlModelPaths::default(), MemoryHeadroom::default());
    (host, woken)
}

/// Add a node to `document` that computes a number and keeps it in RAM and on disk.
fn kept_on_disk(host: &RuntimeHost, document: &mut Document) -> NodeId {
    let add = host.library.cur().by_name("Add").expect("built-in present");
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

fn root_of(host: &RuntimeHost) -> Option<&Path> {
    host.disk_root.as_ref().map(|root| root.path.as_path())
}

/// The policy behind what a root change tells the worker. Only the first save of an unsaved
/// document owes a flush of resident values; a wrong one writes a closed document's values into
/// the newly opened one's cache.
#[test]
fn only_gaining_a_first_root_owes_the_worker_a_flush() {
    let a = Path::new("/docs/a.darkroom-cache");
    let b = Path::new("/docs/b.darkroom-cache");
    for (prev, cur, expected, why) in [
        (None, None, CacheRootChange::Unchanged, "still unsaved"),
        (Some(a), Some(a), CacheRootChange::Unchanged, "a re-save"),
        (None, Some(a), CacheRootChange::Gained, "the first save"),
        (
            Some(a),
            Some(b),
            CacheRootChange::Repointed,
            "Save-As / open",
        ),
        (Some(a), None, CacheRootChange::Repointed, "File ▸ New"),
    ] {
        assert_eq!(
            CacheRootChange::of(prev, cur),
            expected,
            "{why}: {prev:?} -> {cur:?}"
        );
    }
}
