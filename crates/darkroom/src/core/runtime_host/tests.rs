use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::time::Duration;

use common::{TempDir, fs};
use lens::MlModelPaths;
use scenarium::{
    CacheMode, Compound, CompoundId, ConstValue, GraphId, GraphSet, InstancePath, Interface, Keep,
    Node, NodeAddr, NodeId, ProgramId,
};

use crate::core::document::Document;
use crate::core::io::cache;
use crate::core::io::preferences::memory_headroom::MemoryHeadroom;
use crate::core::runtime_host::error::NoCompiledWork;
use crate::core::runtime_host::{CacheRootChange, RuntimeHost};
use crate::core::wake;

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
    let mut host = RuntimeHost::new(
        wake::internals::noop(),
        &MlModelPaths::default(),
        MemoryHeadroom::default(),
    );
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

    let document = Document {
        graphs,
        ..Document::default()
    };
    let graphs = &document.graphs;
    host.run_once(&document, |_| true);
    let main = |node_id| NodeAddr::new(GraphId::Main, node_id);
    assert_eq!(
        host.evict_cache(graphs, main(node)),
        Ok(vec![ProgramId::from(node)])
    );
    let mut each_instance =
        instances.map(|instance| ProgramId::of(InstancePath::new(&[instance]), inside));
    each_instance.sort_unstable();
    assert_eq!(
        host.evict_cache(graphs, NodeAddr::new(GraphId::Compound(compound), inside)),
        Ok(each_instance.to_vec())
    );
    let gone = NodeId::unique();
    assert_eq!(
        host.evict_cache(graphs, main(gone)),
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
    use std::sync::Arc;
    use std::thread;
    use std::time::Instant;

    use scenarium::internals::calls::Calls;
    use scenarium::internals::test_graph::TestGraph;
    use scenarium::{Compiler, DataType, Invocation, InvokeError, WorkerReport};
    use tokio::sync::mpsc;
    use tokio::time;

    let (entered, mut has_entered) = mpsc::unbounded_channel();
    let calls = Calls::default();
    let mut graph = TestGraph::new();
    graph.add("held", |node| {
        node.output(DataType::Int).lambda(scenarium::async_lambda!(
            move |Invocation { ctx, .. }| { entered = entered.clone() } => {
                let cancel = ctx.cancel_flag();
                entered.send(()).unwrap();
                while !cancel.is_cancelled() {
                    time::sleep(Duration::from_millis(1)).await;
                }
                Err(InvokeError::Cancelled)
            }
        ))
    });
    graph.add("after", |node| {
        let calls = calls.clone();
        node.sink()
            .input(DataType::Int)
            .observes(move |_| calls.bump())
    });
    graph.wire("held", "after");
    let mut host = RuntimeHost::new(
        wake::internals::noop(),
        &MlModelPaths::default(),
        MemoryHeadroom::default(),
    );
    let compiled = Compiler::default().compile(&graph.graphs, &graph.library);
    host.worker.install(Arc::new(compiled)).unwrap();
    host.worker.run_sinks().unwrap();
    has_entered.blocking_recv().expect("the run starts");

    host.swap_document(None);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ended = Vec::new();
    while ended.len() < 2 {
        assert!(Instant::now() < deadline, "the run ends: {ended:?}");
        let mut reports = VecDeque::new();
        host.drain(&mut reports, &mut HashMap::new());
        ended.extend(
            reports.into_iter().filter(|report| {
                matches!(report, WorkerReport::Completed(_) | WorkerReport::Cleared)
            }),
        );
        thread::yield_now();
    }
    assert!(
        matches!(
            ended.as_slice(),
            [WorkerReport::Completed(summary), WorkerReport::Cleared] if summary.cancelled
        ),
        "{ended:?}"
    );
    assert_eq!(calls.count(), 0);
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
