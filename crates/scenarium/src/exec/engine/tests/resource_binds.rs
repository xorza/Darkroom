use super::*;
use crate::decl::cache_mode::Keep;
use common::MutexExt;

use std::sync::Mutex;

use common::{TempDir, TempFile, Unreadable, fs};

use crate::async_lambda;
use crate::data::data_type::FileMode;
use crate::data::data_type::file_kind::FileKindId;

/// How often each counted node ran, and what the sink last saw.
#[derive(Debug, Default, Clone)]
struct Observed {
    loads: Calls,
    annotates: Calls,
    captured: Arc<Mutex<String>>,
}

impl Observed {
    fn loads(&self) -> usize {
        self.loads.count()
    }
    fn annotates(&self) -> usize {
        self.annotates.count()
    }
    fn captured(&self) -> String {
        self.captured.lock_unpoisoned().clone()
    }
}

/// One existing file of a kind the library does not register, which wires to itself alone.
fn file_path() -> DataType {
    DataType::File {
        kind: FileKindId::from_u128(1),
        mode: FileMode::Open,
    }
}

/// Reads the file its declared file input names, counting invocations.
fn loader(observed: Observed) -> impl FnOnce(NodeSpec) -> NodeSpec {
    move |n: NodeSpec| {
        n.pure()
            .input(file_path())
            .output(DataType::String)
            .lambda(async_lambda!(
                move |Invocation { inputs, outputs, .. }| { loads = observed.loads.clone() } => {
                    loads.bump();
                    let path = inputs[0].as_fs_path().unwrap().to_string();
                    let text = fs::read_to_string(&path).map_err(InvokeError::external)?;
                    outputs[0] = ConstValue::String(text).into();
                    Ok(())
                }
            ))
    }
}

/// The sink both fixtures share: records the received value's text.
fn capture(observed: Observed) -> impl FnOnce(NodeSpec) -> NodeSpec {
    move |n: NodeSpec| {
        n.sink().input(DataType::Any).lambda(async_lambda!(
            move |Invocation { inputs, .. }| { captured = Arc::clone(&observed.captured) } => {
                *captured.lock_unpoisoned() = inputs[0].as_string().unwrap_or_default().to_string();
                Ok(())
            }
        ))
    }
}

/// `make_path(const name) -> load_text -> annotate -> capture`, the three pure nodes on `mode`.
///
/// `make_path` is pure `String -> File`, so its own digest does not track the file. `annotate`
/// sits downstream of the late-stamped loader, proving the reach-time re-stamp cascades.
///
/// Declaration order fixes the node ids, so a reopened engine addresses the same slots.
fn path_graph(data_path: &str, mode: CacheMode, observed: Observed) -> TestGraph {
    let mut g = TestGraph::new();
    g.add("make_path", |n| {
        n.pure()
            .cache(mode)
            .input(DataType::String)
            .output(file_path())
            .compute(|inputs| ConstValue::FsPath(inputs[0].as_string().unwrap().to_string()))
    });
    g.add("load_text", |n| loader(observed.clone())(n).cache(mode));
    g.add("annotate", |n| {
        let annotate = observed
            .annotates
            .counting(|inputs| ConstValue::String(format!("[{}]", inputs[0].as_string().unwrap())));
        n.pure()
            .cache(mode)
            .input(DataType::String)
            .output(DataType::String)
            .compute(annotate)
    });
    g.add("capture", capture(observed));
    g.constant("make_path", 0, data_path);
    g.wire("make_path", "load_text");
    g.wire("load_text", "annotate");
    g.wire("annotate", "capture");
    g
}

/// A declared path with no determinate identity denies the node its **cache key**, not its turn.
///
/// The node runs, uncached, and only its lambda knows whether the path mattered: one that reads
/// the file fails with its own message; one that never reads it succeeds. The node must not go
/// quiet, since a node that asked to be cached and silently never is has no other symptom than a
/// cache that stops hitting. Hence the warning, and its own test below.
#[tokio::test]
async fn an_unidentifiable_path_runs_the_node_uncached() {
    let dir = TempDir::new("locked");
    let data = dir.join("data.txt");
    fs::write(&data, "v1").unwrap();
    let data_path = data.to_string_lossy().into_owned();
    // Where no path can be made unreadable, the test skips.
    let lock = || Unreadable::new(dir.path());
    let warned = |run: &RunRecord| {
        run.logs()
            .iter()
            .any(|line| line.contains("running uncached"))
    };

    // `loader` reads the file, so the locked directory reaches it as its own failure and
    // `dependent` skips as errored-upstream.
    let assert_lambda_failed = |run: &RunRecord, loader: &str, dependent: &str| {
        assert!(
            warned(run),
            "going uncached must be reported: {:?}",
            run.logs(),
        );
        assert!(
            matches!(run.error(loader), Some(RunError::Invoke { .. })),
            "the lambda's own error is what fails the node: {:?}",
            run.error(loader),
        );
        assert!(
            matches!(run.error(dependent), Some(RunError::SkippedUpstream)),
            "its dependent must skip as errored-upstream: {:?}",
            run.error(dependent),
        );
    };

    // A const path, known before the run: the sweep cannot stamp it, so the node re-stamps at its
    // turn.
    let mut g = TestGraph::new();
    g.add("load_text", loader(Observed::default()));
    g.add("capture", capture(Observed::default()));
    g.constant("load_text", 0, ConstValue::FsPath(data_path.clone()));
    g.wire("load_text", "capture");
    let mut e = TestEngine::over(g);

    let Some(locked) = lock() else {
        return;
    };
    let run = e.run_sinks().await;
    drop(locked);
    assert_lambda_failed(&run, "load_text", "capture");

    // The same file reached through a producer's value, known only at the node's turn.
    let mut e = TestEngine::over(path_graph(
        &data_path,
        CacheMode::NEVER,
        Observed::default(),
    ));
    let Some(locked) = lock() else {
        return;
    };
    let run = e.run_sinks().await;
    drop(locked);
    assert_lambda_failed(&run, "load_text", "annotate");

    // The path is unstampable, but this lambda never reads it, so it runs, succeeds, and is
    // merely uncached.
    let mut g = TestGraph::new();
    g.add("ignores_path", |n: NodeSpec| {
        n.pure()
            .input(file_path())
            .output(DataType::String)
            .compute(|_| ConstValue::String("ran".into()))
    });
    g.add("capture", capture(Observed::default()));
    g.constant("ignores_path", 0, ConstValue::FsPath(data_path.clone()));
    g.wire("ignores_path", "capture");
    let mut e = TestEngine::over(g);

    let Some(locked) = lock() else {
        return;
    };
    let run = e.run_sinks().await;
    drop(locked);
    assert!(
        warned(&run),
        "an unstampable path is still reported: {:?}",
        run.logs(),
    );
    assert!(
        run.error("ignores_path").is_none(),
        "a path the lambda never reads must not fail it: {:?}",
        run.error("ignores_path"),
    );
    assert_eq!(
        run.ran(),
        ["ignores_path", "capture"],
        "and the node runs rather than being skipped"
    );

    // A node a failed producer skips does not run, uncached or not, so it says nothing.
    let mut g = TestGraph::new();
    g.add("failing", |n| n.pure().output(DataType::Int).fails("boom"));
    g.add("load_text", |n| {
        loader(Observed::default())(n).input(DataType::Int)
    });
    g.add("capture", capture(Observed::default()));
    g.constant("load_text", 0, ConstValue::FsPath(data_path.clone()));
    g.wire("failing", ("load_text", 1));
    g.wire("load_text", "capture");
    let mut e = TestEngine::over(g);
    let Some(locked) = lock() else {
        return;
    };
    let run = e.run_sinks().await;
    drop(locked);
    assert!(matches!(
        run.error("load_text"),
        Some(RunError::SkippedUpstream)
    ));
    assert!(!warned(&run), "{:?}", run.logs());
}

/// A node no stamp can key, as it reads an impure producer, is not stamped again at its turn: a
/// missing path it reads costs no second walk and no warning.
#[tokio::test]
async fn an_impure_cone_is_not_stamped_again_at_its_turn() {
    let dir = TempDir::new("impure-cone");
    let missing = dir.join("missing.txt").to_string_lossy().into_owned();
    let mut g = TestGraph::new();
    g.add("noise", |n| n.output(DataType::Int).compute(|_| 1.into()));
    g.add("use", |n| {
        n.sink().pure().input(file_path()).input(DataType::Int)
    });
    g.constant("use", 0, ConstValue::FsPath(missing));
    g.wire("noise", ("use", 1));
    let mut e = TestEngine::over(g);

    let run = e.run_sinks().await;
    assert_eq!(run.ran(), ["noise", "use"]);
    assert!(run.logs().is_empty(), "{:?}", run.logs());
}

/// The core regression: a path arriving over a **Bind** edge keys the loader on the file behind
/// the delivered value. Editing the file re-keys and recomputes the loader, while an unchanged
/// file still reuses the cache.
#[tokio::test]
async fn wired_path_rekeys_loader_on_file_change() {
    let data = TempFile::new("ram");
    fs::write(data.path(), "v1").unwrap();
    let observed = Observed::default();
    let mut e = TestEngine::over(path_graph(
        &data.to_str(),
        CacheMode::ALWAYS,
        observed.clone(),
    ));

    // Cold run: everything computes. The loader's pre-run key is deferred, so it re-stamps at
    // reach time and runs.
    e.run_sinks().await;
    assert_eq!((observed.loads(), observed.annotates()), (1, 1));
    assert_eq!(observed.captured(), "[v1]");

    // Unchanged file: the loader reuses its RAM value under the full digest (producer port + live
    // file identity), and its downstream skips too.
    let run = e.run_sinks().await;
    assert_eq!(
        observed.loads(),
        1,
        "unchanged file ⇒ the loader stays cached"
    );
    assert_eq!(
        observed.annotates(),
        1,
        "downstream of the late-stamped loader skips compute on its hit"
    );
    assert_eq!(run.cached(), ["annotate", "load_text", "make_path"]);

    // Edit the file (different length, so an unambiguous identity change). The loader re-keys off
    // the file identity and the change propagates downstream; the structural upstream stays a hit.
    fs::write(data.path(), "v2-longer").unwrap();
    let run = e.run_sinks().await;
    assert_eq!(
        observed.loads(),
        2,
        "a file edit re-keys the loader through the wired path"
    );
    assert_eq!(
        observed.annotates(),
        2,
        "the loader's new digest invalidates its downstream"
    );
    assert_eq!(
        observed.captured(),
        "[v2-longer]",
        "fresh content flows down"
    );
    assert_eq!(
        run.ran(),
        ["load_text", "annotate", "capture"],
        "the path producer itself stays cached — nothing structural changed"
    );
}

/// A cancelled run leaves the values whose key it did not work out: a file it did not get to
/// identify, or a path its producer did not deliver, says nothing about the value. The next run
/// serves them.
#[tokio::test]
async fn a_cancelled_run_keeps_values_whose_key_waits_on_a_path() {
    let data = TempFile::new("cancelled");
    fs::write(data.path(), "v1").unwrap();
    let path = data.to_str();

    let const_path = |observed: &Observed| {
        let mut g = TestGraph::new();
        g.add("load_text", |n| {
            loader(observed.clone())(n).cache(CacheMode::ALWAYS)
        });
        g.add("capture", capture(observed.clone()));
        g.constant("load_text", 0, ConstValue::FsPath(path.clone()));
        g.wire("load_text", "capture");
        g
    };
    let wired_path = |observed: &Observed| {
        let mut g = path_graph(&path, CacheMode::ALWAYS, observed.clone());
        g.cache("make_path", CacheMode::NEVER);
        g
    };
    let [of_const, of_wired] = [(); 2].map(|()| Observed::default());
    for (label, graph, observed) in [
        ("const", const_path(&of_const), &of_const),
        ("wired", wired_path(&of_wired), &of_wired),
    ] {
        let mut e = TestEngine::over(graph);
        e.run_sinks().await;
        assert_eq!(observed.loads(), 1, "{label}");

        let cancel = CancelToken::new();
        cancel.cancel();
        let run = e.run_cancellable(RunSeeds::sinks(), cancel).await;
        assert!(run.cancelled, "{label}");
        assert!(run.ran().is_empty(), "{label}: {:?}", run.ran());
        assert!(e.holds_output("load_text"), "{label}");
        e.reinstall();
        assert!(e.holds_output("load_text"), "{label}");

        let run = e.run_sinks().await;
        assert_eq!(observed.loads(), 1, "{label}");
        assert!(run.cached().contains(&"load_text"), "{label}");
    }
}

/// Memory pressure keeps the value of a node a re-stamp may still serve: `make_path`, kept never,
/// recomputes, so `load_blob` reaches its turn with no digest; `grower`, walked first, makes 64
/// bytes and relieves memory with none left; and `load_blob`, kept while memory allows, is served
/// from RAM once its re-stamp completes its key. The file is read once, by the first run.
#[tokio::test]
async fn memory_pressure_keeps_a_value_a_restamp_may_serve() {
    use crate::data::data_type::custom_type::CustomType;
    use crate::internals::blob::Blob;

    let data = TempFile::new("ram");
    fs::write(data.path(), "v1").unwrap();
    let loads = Calls::default();
    let counted = loads.clone();
    let mut g = TestGraph::new();
    g.library
        .add_custom_type(BLOB_TYPE, CustomType::new("Blob"));
    g.add("make_path", |n| {
        n.pure()
            .input(DataType::String)
            .output(file_path())
            .compute(|inputs| ConstValue::FsPath(inputs[0].as_string().unwrap().to_string()))
    });
    g.add("load_blob", |n| {
        n.pure()
            .cache(CacheMode::AUTO)
            .input(file_path())
            .output(DataType::Custom(BLOB_TYPE))
            .lambda(async_lambda!(
                move |Invocation { inputs, outputs, .. }| { loads = counted.clone() } => {
                    loads.bump();
                    let bytes = fs::read(inputs[0].as_fs_path().unwrap())
                        .map_err(InvokeError::external)?;
                    outputs[0] = DynamicValue::Custom(Arc::new(Blob(bytes)));
                    Ok(())
                }
            ))
    });
    g.add("capture", |n| n.sink().input(DataType::Any));
    g.add("grower", grows(CacheMode::AUTO));
    g.constant("make_path", 0, data.to_str());
    g.wire("make_path", "load_blob");
    g.wire("load_blob", "capture");
    let mut e = TestEngine::over(g);
    e.run_sinks().await;
    assert_eq!(loads.count(), 1);

    // 512 B: memory is read after every 512 / 8 = 64 B a run makes, so after `grower`.
    e.engine.set_ram_headroom(512);
    e.engine.set_memory_probe(|| 0);
    let grower = e.id("grower");
    let run = e
        .run(RunSeeds {
            sinks: true,
            program_ids: vec![grower],
            ..RunSeeds::default()
        })
        .await;
    assert_eq!(run.ran(), ["grower", "make_path", "capture"]);
    assert_eq!(run.cached(), ["load_blob"]);
    assert_eq!(loads.count(), 1);
}

/// A path output its producer skipped is not there yet, not a value of another type: `size_only`
/// runs `probe` for its number alone, and the loader on its path output still keys on the file,
/// which a reopen after an edit shows.
#[tokio::test]
async fn a_skipped_path_output_keys_its_reader_on_the_file() {
    let dir = TempDir::new("skipped-path");
    let data = TempFile::new("skipped-path-data");
    fs::write(data.path(), "v1").unwrap();
    let observed = Observed::default();
    let mut g = TestGraph::new();
    let path = data.to_str();
    g.add("probe", |n| {
        n.pure()
            .cache(CacheMode::ALWAYS)
            .output(DataType::Int)
            .output(file_path())
            .lambda(async_lambda!(
                move |Invocation { demand, outputs, .. }| { path = path.clone() } => {
                    if !demand[0].is_skip() {
                        outputs[0] = ConstValue::Int(1).into();
                    }
                    if !demand[1].is_skip() {
                        outputs[1] = ConstValue::FsPath(path).into();
                    }
                    Ok(())
                }
            ))
    });
    g.add("size_only", |n| {
        n.pure()
            .input(DataType::Int)
            .output(DataType::Int)
            .compute(|_| 1.into())
    });
    g.add("load_text", |n| {
        loader(observed.clone())(n).cache(CacheMode {
            ram: Keep::Never,
            disk: true,
        })
    });
    g.add("capture", capture(observed.clone()));
    g.wire("probe", "size_only");
    g.wire(("probe", 1), "load_text");
    g.wire("load_text", "capture");
    let mut e = TestEngine::over(g).with_disk_store(dir.path());

    e.run_nodes(["size_only"]).await;
    e.run_sinks().await;
    assert_eq!(observed.loads(), 1);
    assert_eq!(observed.captured(), "v1");

    fs::write(data.path(), "v2-longer").unwrap();
    let mut e = e.reopen();
    e.run_nodes(["size_only"]).await;
    e.run_sinks().await;
    assert_eq!(observed.loads(), 2);
    assert_eq!(observed.captured(), "v2-longer");
}

/// Disk persistence across a reopen with a wired path: the loader's blob is keyed under the
/// delivered path's live identity, so a fresh engine reuses it while the file is unchanged
/// (hydrating the on-disk path producer just to stamp) and recomputes once the file changes, while
/// the producer stays a disk hit. `annotate` proves the re-stamp cascade: on reopen its own
/// pre-run key is deferred too, and its reach-time re-stamp lands on its blob.
#[tokio::test]
async fn wired_path_disk_reuse_survives_reopen_until_file_changes() {
    let dir = TempDir::new("disk");
    let data = TempFile::new("disk-data");
    fs::write(data.path(), "v1").unwrap();
    let observed = Observed::default();
    let path = data.to_str();

    // Cold run: computes and stores the blobs.
    let mut e = TestEngine::over(path_graph(
        &path,
        CacheMode {
            ram: Keep::Never,
            disk: true,
        },
        observed.clone(),
    ))
    .with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!((observed.loads(), observed.annotates()), (1, 1));

    // Reopen, unchanged file: the loader and its downstream are disk hits under the re-stamped
    // digest, each re-stamped at reach time, producer-first.
    let mut e = e.reopen();
    let run = e.run_sinks().await;
    assert_eq!(
        observed.loads(),
        1,
        "reopen with an unchanged file serves the loader from disk"
    );
    assert_eq!(
        observed.annotates(),
        1,
        "downstream of the late-stamped loader is a disk hit too"
    );
    assert_eq!(run.cached(), ["annotate", "load_text", "make_path"]);
    assert_eq!(
        observed.captured(),
        "[v1]",
        "the sink reads the hydrated disk value"
    );

    // Reopen after an edit: the loader's key moved, so it recomputes, propagating downstream; the
    // path producer's digest is unchanged, so it stays a disk hit.
    fs::write(data.path(), "v2-longer").unwrap();
    let mut e = e.reopen();
    let run = e.run_sinks().await;
    assert_eq!(
        observed.loads(),
        2,
        "reopen after a file edit recomputes the loader"
    );
    assert_eq!(
        observed.annotates(),
        2,
        "the loader's new digest invalidates its downstream"
    );
    assert_eq!(observed.captured(), "[v2-longer]");
    assert_eq!(
        run.ran(),
        ["load_text", "annotate", "capture"],
        "the path producer is served from its blob, not recomputed"
    );
}
