use super::*;
use crate::decl::cache_mode::Keep;

use std::time::SystemTime;

use common::{fs, internals};

use crate::exec::cache::disk_store::DiskStore;
use crate::exec::cache::disk_store::error::PruneError;

/// An eviction answers with the nodes it reached, the one named and its readers, after the install
/// of its batch; a node nothing reads is left out.
#[tokio::test]
async fn an_eviction_names_the_nodes_it_reached() {
    let mut w = TestWorker::over(TestGraph::sample());
    let compiled = w.graph.program();
    let get_a = w.id("get_a");

    w.settle([
        WorkerMessage::Update {
            compiled: Arc::clone(&compiled),
        },
        WorkerMessage::EvictCache {
            program_ids: vec![get_a],
        },
    ])
    .await;

    let WorkerReport::Installed {
        compiled: installed,
        ..
    } = w.report().await
    else {
        panic!("installation must be reported before cache eviction");
    };
    assert!(Arc::ptr_eq(&installed, &compiled));
    let WorkerReport::Evicted {
        program_ids,
        cache_ram_bytes,
    } = w.report().await
    else {
        panic!("the eviction answers");
    };
    let mut cone = ["get_a", "sum", "mult", "Print"].map(|name| w.id(name));
    cone.sort_unstable();
    assert_eq!(program_ids, cone);
    assert_eq!(cache_ram_bytes, 0, "nothing ran");
    w.quiet();
}

/// The sample with `get_a` saved to disk.
fn saving_sample() -> TestGraph {
    let mut graph = TestGraph::sample();
    graph.cache(
        "get_a",
        CacheMode {
            ram: Keep::Never,
            disk: true,
        },
    );
    graph
}

#[tokio::test]
async fn an_eviction_failure_uses_the_general_worker_error_report() {
    let dir = TempDir::new("eviction-error");
    let mut w = TestWorker::over(saving_sample());
    let blocked = w.id("get_a");
    // A directory where the blob file belongs: removal fails on it.
    let blocked_path = DiskStore::new(Some(dir.path().to_path_buf())).blob_path(blocked);
    fs::create_dir(&blocked_path).unwrap();

    w.settle([
        TestWorker::disk_store(dir.path()),
        w.update(),
        WorkerMessage::EvictCache {
            program_ids: vec![blocked],
        },
    ])
    .await;

    assert!(matches!(w.report().await, WorkerReport::Installed { .. }));
    let WorkerReport::Evicted { program_ids, .. } = w.report().await else {
        panic!("the eviction answers before its error");
    };
    assert!(!program_ids.contains(&blocked), "{program_ids:?}");
    let WorkerReport::Error(error) = w.report().await else {
        panic!("a cache deletion failure must use the general worker error report");
    };
    let WorkerError::CacheEviction { failures } = &error else {
        panic!("a deletion failure is an eviction error, got {error:?}");
    };
    let [failure] = failures.as_slice() else {
        panic!("only the blocked node fails, got {failures:?}");
    };
    assert_eq!(failure.program_id, blocked);
    let CacheNodeError::Removal(removal) = &failure.cause else {
        panic!(
            "a blocked deletion is a removal failure, got {:?}",
            failure.cause
        );
    };
    assert_eq!(removal.path, blocked_path);
    // The typed payload still renders as the line a host displays.
    assert!(
        error.to_string().contains(&format!("{blocked:?}")),
        "{error}"
    );
    w.quiet();
}

/// A store is pruned once against the program it serves: not at an attach with no program, but at
/// the install after it, and not again at the next. A blob no node names, and a temporary a killed
/// write left over a day ago, go; the blob of a live node that saves, a fresh temporary and a file
/// not the store's stay. What would not go is reported.
#[tokio::test]
async fn an_attached_store_is_pruned_once_against_the_installed_program() {
    let dir = TempDir::new("prune");
    let mut w = TestWorker::over(saving_sample());
    let store = DiskStore::new(Some(dir.path().to_path_buf()));
    let live = store.blob_path(w.id("get_a"));
    let dead = store.blob_path(ProgramId::from(NodeId::from_u128(0xdead)));
    let stuck = store.blob_path(ProgramId::from(NodeId::from_u128(0xbeef)));
    let dead_name = dead.file_name().unwrap().to_str().unwrap();
    let stale_temp = dir.path().join(format!("{dead_name}.1.0.tmp"));
    let fresh_temp = dir.path().join(format!("{dead_name}.1.1.tmp"));
    let foreign = dir.path().join(".gitignore");
    for path in [&live, &dead, &stale_temp, &fresh_temp, &foreign] {
        fs::write(path, b"x").unwrap();
    }
    let two_days = Duration::from_hours(48);
    internals::open_write(&stale_temp)
        .unwrap()
        .set_modified(SystemTime::now() - two_days)
        .unwrap();
    // A folder under a dead blob's name, which a file removal cannot take.
    fs::create_dir(&stuck).unwrap();
    let every = [&live, &dead, &stale_temp, &fresh_temp, &foreign, &stuck];

    w.settle([TestWorker::disk_store(dir.path())]).await;
    w.quiet();
    for path in every {
        assert!(
            fs::exists(path),
            "{path:?} stays while no program is installed"
        );
    }

    w.settle([w.update()]).await;
    assert!(matches!(w.report().await, WorkerReport::Installed { .. }));
    let WorkerReport::Error(WorkerError::CachePrune { failures }) = w.report().await else {
        panic!("a file the prune could not remove is reported");
    };
    let [failure] = failures.as_slice() else {
        panic!("only the folder stays, got {failures:?}");
    };
    let PruneError::Remove(removal) = failure else {
        panic!("a folder under a blob's name fails its removal, got {failure:?}");
    };
    assert_eq!(removal.path, stuck);
    for path in every {
        let kept = ![&dead, &stale_temp].contains(&path);
        assert_eq!(fs::exists(path), kept, "{path:?}");
    }

    // Pruned once: a blob no node names, written after, stays at the next install.
    fs::write(&dead, b"x").unwrap();
    w.settle([w.update()]).await;
    assert!(matches!(w.report().await, WorkerReport::Installed { .. }));
    w.quiet();
    assert!(fs::exists(&dead));
}

/// `source` (pure, RAM) → `square` (pure, Disk) → `print` (sink).
fn disk_cached_graph(calls: &Calls) -> TestGraph {
    let mut graph = TestGraph::new();
    let source = calls.returning(7i64);
    graph.add("source", move |node| {
        node.pure()
            .cache(CacheMode::ALWAYS)
            .output(DataType::Int)
            .compute(source)
    });
    graph.add("square", |node| {
        node.pure()
            .cache(CacheMode {
                ram: Keep::Never,
                disk: true,
            })
            .input(DataType::Int)
            .output(DataType::Int)
            .compute(|inputs| {
                let value = inputs[0].as_i64().unwrap();
                ConstValue::Int(value * value)
            })
    });
    graph.add("print", NodeSpec::records);
    graph.wire("source", "square");
    graph.wire("square", "print");
    graph
}

/// The disk cache persists across worker restarts: a disk-backed reproducible node's output, stored
/// on a cold run, reloads on a fresh worker over the same store so its upstream never recomputes.
/// `SetDiskStore` shares the batch with `Update`, proving it is applied before the install
/// hydrates.
#[tokio::test]
async fn a_disk_cached_node_survives_a_worker_restart() {
    let dir = TempDir::new("diskcache");
    let calls = Calls::default();

    let mut w = TestWorker::over(disk_cached_graph(&calls));
    w.send_many([
        TestWorker::disk_store(dir.path()),
        w.update(),
        TestWorker::sinks(),
    ]);
    let cold = w.run().await;
    assert_eq!(
        cold.ran(),
        ["print", "source", "square"],
        "a cold run computes every node"
    );
    assert_eq!(calls.count(), 1);
    assert_eq!(cold.logs(), ["49"]);

    // Reopen on a fresh worker over the same store: `square` loads from disk and is reused. Its
    // input `source` feeds only the reused `square`, which never reads it, so the pre-run cut
    // prunes it.
    let mut w = w.restart();
    w.send_many([
        TestWorker::disk_store(dir.path()),
        w.update(),
        TestWorker::sinks(),
    ]);
    let warm = w.run().await;
    assert_eq!(
        calls.count(),
        1,
        "the cut prunes the Ram input feeding only a disk-cache hit"
    );
    assert_eq!(warm.ran(), ["print"], "only the sink re-ran");
    assert_eq!(
        warm.cached(),
        ["square"],
        "square is served from the disk cache"
    );
    assert_eq!(warm.logs(), ["49"]);
}

/// A flush that wrote nothing reports through the error the host shows for eviction, whether the
/// store was just attached or the host named the node; silence would read like success.
#[tokio::test]
async fn a_flush_failure_uses_the_general_worker_error_report() {
    let dir = TempDir::new("flush-error");
    let calls = Calls::default();
    let mut graph = disk_cached_graph(&calls);
    graph.cache(
        "square",
        CacheMode {
            ram: Keep::Always,
            disk: true,
        },
    );

    // Compute with no store attached, leaving the value resident and unwritten.
    let mut w = TestWorker::over(graph);
    w.send_many([w.update(), TestWorker::sinks()]);
    w.run().await;

    // A directory where the blob file belongs: the body streams into the temporary beside it, and
    // the publication onto the destination fails.
    let blocked = w.id("square");
    let blocked_path = DiskStore::new(Some(dir.path().to_path_buf())).blob_path(blocked);
    fs::create_dir(&blocked_path).unwrap();

    // The sweep the host asks for once the store is attached.
    w.settle([
        TestWorker::disk_store(dir.path()),
        WorkerMessage::FlushAllCaches,
    ])
    .await;
    let WorkerReport::Error(WorkerError::CacheFlush {
        failures,
        unsupported,
    }) = w.report().await
    else {
        panic!("a sweep that could not write must report it");
    };
    assert!(
        unsupported.is_empty(),
        "the type persists fine; the disk did not"
    );
    let [failure] = failures.as_slice() else {
        panic!("only `square` is disk-backed and resident, got {failures:?}");
    };
    assert_eq!(failure.program_id, blocked);
    let CacheNodeError::Store(StoreError::Publish { path, .. }) = &failure.cause else {
        panic!(
            "a blocked destination fails at publication, got {:?}",
            failure.cause
        );
    };
    assert_eq!(
        path, &blocked_path,
        "the failure names the blob it could not write"
    );
    w.quiet();

    // And again for the flush the host asks for by node — the `↓` chip's path.
    w.settle([WorkerMessage::FlushCache {
        program_ids: vec![blocked],
    }])
    .await;
    let WorkerReport::Error(WorkerError::CacheFlush { failures, .. }) = w.report().await else {
        panic!("a requested flush that could not write must report it");
    };
    assert_eq!(failures.len(), 1);
    w.quiet();
}

/// A value whose type has no registered codec never reaches disk. A flush the host asked for by
/// node reports that; the sweep of a store attach stays silent, since nobody named those nodes.
#[tokio::test]
async fn an_unpersistable_type_is_reported_only_when_the_flush_was_requested() {
    use crate::data::data_type::custom_type::CustomType;
    use crate::internals::blob::{BLOB_TYPE, Blob};

    let dir = TempDir::new("flush-unsupported");
    let mut graph = TestGraph::new();
    // Registered without a codec; the store takes its codecs from this same library, so the value
    // is unwritable by construction.
    graph
        .library
        .add_custom_type(BLOB_TYPE, CustomType::new("Blob"));
    graph.add("make_blob", |node| {
        node.pure()
            .sink()
            .cache(CacheMode {
                ram: Keep::Always,
                disk: true,
            })
            .output(DataType::Custom(BLOB_TYPE))
            .lambda(async_lambda!(|Invocation { outputs, .. }| {
                outputs[0] = Blob::value([1]);
                Ok(())
            }))
    });

    // Compute with no store attached: the value kept always and on disk is resident, unwritten.
    let mut w = TestWorker::over(graph);
    w.send_many([w.update(), TestWorker::sinks()]);
    w.run().await;

    w.settle([
        TestWorker::disk_store(dir.path()),
        WorkerMessage::FlushAllCaches,
    ])
    .await;
    w.quiet();
    assert_eq!(dir.entry_count(), 0, "nothing could be written");

    w.settle([WorkerMessage::FlushCache {
        program_ids: vec![w.id("make_blob")],
    }])
    .await;
    let WorkerReport::Error(WorkerError::CacheFlush {
        failures,
        unsupported,
    }) = w.report().await
    else {
        panic!("a requested flush of an unpersistable value must report it");
    };
    assert!(
        failures.is_empty(),
        "nothing was attempted, so nothing failed"
    );
    let [skipped] = unsupported.as_slice() else {
        panic!("the one unpersistable node is the whole report, got {unsupported:?}");
    };
    assert_eq!(skipped.program_id, w.id("make_blob"));
    assert_eq!(
        skipped.type_id, BLOB_TYPE,
        "the report names the type that cannot persist"
    );
    w.quiet();
}

/// An install re-measures the cache it reconciled onto and the report carries the figure: a program
/// that dropped a node releases its value there and then, and an empty program never runs to
/// correct the host. An eviction does the same for what it let go.
#[tokio::test]
async fn an_install_and_an_eviction_report_the_cache_they_left() {
    use crate::data::data_type::custom_type::CustomType;
    use crate::internals::blob::{BLOB_TYPE, Blob};

    // A blob weighs its length.
    const HEAVY_CPU: usize = 4096;

    let mut graph = TestGraph::new();
    graph
        .library
        .add_custom_type(BLOB_TYPE, CustomType::new("Blob"));
    graph.add("heavy", |node| {
        node.pure()
            .sink()
            .cache(CacheMode::ALWAYS)
            .output(DataType::Custom(BLOB_TYPE))
            .lambda(async_lambda!(|Invocation { outputs, .. }| {
                outputs[0] = Blob::value(vec![0; HEAVY_CPU]);
                Ok(())
            }))
    });

    // The first install lands on an empty cache; the run then fills it.
    let mut w = TestWorker::over(graph);
    w.send(w.update());
    let WorkerReport::Installed {
        cache_ram_bytes, ..
    } = w.report().await
    else {
        panic!("the fixture installs before it runs");
    };
    assert_eq!(cache_ram_bytes, 0, "a fresh worker reconciles onto nothing");

    w.send(TestWorker::sinks());
    let run = w.run().await;
    assert_eq!(
        run.cache_ram_bytes, HEAVY_CPU,
        "the one Ram-cached node's value is the whole resident set"
    );

    // An eviction measures after it let the value go; the next run computes it again.
    let heavy = w.id("heavy");
    w.settle([WorkerMessage::EvictCache {
        program_ids: vec![heavy],
    }])
    .await;
    let WorkerReport::Evicted {
        program_ids,
        cache_ram_bytes,
    } = w.report().await
    else {
        panic!("the eviction answers");
    };
    assert_eq!(program_ids, [heavy]);
    assert_eq!(cache_ram_bytes, 0);
    w.send(TestWorker::sinks());
    assert_eq!(w.run().await.cache_ram_bytes, HEAVY_CPU);

    // Install a program without that node: reconcile drops its slot, and the install says so, since
    // an empty program never runs.
    w.graph = TestGraph::new();
    w.send(w.update());
    let WorkerReport::Installed {
        cache_ram_bytes, ..
    } = w.report().await
    else {
        panic!("the replacement program installs");
    };
    assert_eq!(
        cache_ram_bytes, 0,
        "the dropped node's value left with its slot"
    );

    w.settle([TestWorker::sinks()]).await;
    w.quiet();
}

/// `FlushAllCaches` writes resident disk-backed values into the attached store: a kept-always,
/// disk-backed value computed while no store root existed (an unsaved document) would otherwise be
/// a RAM hit on every later run, which never stores, and recompute on reopen.
///
/// Attaching the store *alone* writes nothing: a store is swapped for reasons that leave nothing
/// owed, so the sweep is asked for, not inferred.
#[tokio::test]
async fn resident_disk_backed_values_are_flushed_when_asked_and_not_on_a_bare_attach() {
    let dir = TempDir::new("storeswap");
    let calls = Calls::default();
    let mut graph = disk_cached_graph(&calls);
    graph.cache(
        "square",
        CacheMode {
            ram: Keep::Always,
            disk: true,
        },
    );

    // Run with no store root: the kept-always, disk-backed value stays resident only.
    let mut w = TestWorker::over(graph);
    w.send_many([w.update(), TestWorker::sinks()]);
    w.run().await;
    assert_eq!(dir.entry_count(), 0);

    w.settle([TestWorker::disk_store(dir.path())]).await;
    assert_eq!(
        dir.entry_count(),
        0,
        "attaching a store is not a request to write into it"
    );

    w.settle([WorkerMessage::FlushAllCaches]).await;
    assert_eq!(
        dir.entry_count(),
        1,
        "the sweep wrote the resident kept-always, disk-backed value into the attached store"
    );
}

/// The batch's graph op is the frame of reference for everything after it: a batch that repoints
/// the store *and* replaces the graph resolves the graph first, so nothing of the outgoing program
/// is written into the incoming root.
///
/// This is the document-open path. In the other order the closed document's resident values would
/// land in the opened document's cache directory, under ids nothing there would read.
#[tokio::test]
async fn a_batch_resolves_its_graph_before_the_store_it_repoints_to() {
    let outgoing = TempDir::new("outgoing-doc");
    let incoming = TempDir::new("incoming-doc");
    let calls = Calls::default();
    let mut graph = disk_cached_graph(&calls);
    graph.cache(
        "square",
        CacheMode {
            ram: Keep::Always,
            disk: true,
        },
    );

    // The outgoing document: computed against its own store, value resident.
    let mut w = TestWorker::over(graph);
    w.send_many([
        TestWorker::disk_store(outgoing.path()),
        w.update(),
        TestWorker::sinks(),
    ]);
    w.run().await;
    assert_eq!(outgoing.entry_count(), 1, "it wrote its own blob");

    // The control: the same repoint-and-sweep *without* a graph op does write, so the value really
    // is resident and would follow the store to a new root.
    let elsewhere = TempDir::new("no-graph-op");
    w.settle([
        TestWorker::disk_store(elsewhere.path()),
        WorkerMessage::FlushAllCaches,
    ])
    .await;
    assert_eq!(
        elsewhere.entry_count(),
        1,
        "with the program still installed, the sweep follows the store"
    );

    // Closing one document and opening another is one batch, drop the program and repoint the store, and the
    // host asks for the sweep too, the strongest form: even an explicit sweep has nothing left to
    // write, because the graph op ran first.
    w.settle([
        WorkerMessage::Clear(1),
        TestWorker::disk_store(incoming.path()),
        WorkerMessage::FlushAllCaches,
    ])
    .await;

    assert_eq!(
        incoming.entry_count(),
        0,
        "the closed document's values must not land in the opened document's store"
    );
    assert_eq!(
        outgoing.entry_count(),
        1,
        "and the store it did write stays as it was"
    );
}

/// Cache work is done for the program and in the store it was asked about, whatever replaced either
/// behind it while a run was under way, and a cancel takes none of it back. `square` is resident,
/// and written to `a` where the store was attached before its run; `gate` holds the next run while
/// the posts merge.
#[tokio::test]
async fn cache_work_lands_in_the_store_it_was_asked_about() {
    #[derive(Debug, Clone, Copy)]
    enum Behind {
        Clear,
        Store,
        StoreAfterEviction,
    }
    for (behind, in_a) in [
        (Behind::Clear, 1),
        (Behind::Store, 1),
        (Behind::StoreAfterEviction, 0),
    ] {
        let [a, b] = ["store-a", "store-b"].map(TempDir::new);
        let mut held_square = HeldSquare::start(match behind {
            Behind::Clear | Behind::Store => None,
            Behind::StoreAfterEviction => Some(&a),
        })
        .await;
        let w = &held_square.w;
        let [to_a, to_b] = [&a, &b].map(|dir| TestWorker::disk_store(dir.path()));
        match behind {
            Behind::Clear => {
                w.send_many([to_a, WorkerMessage::FlushAllCaches]);
                w.worker.cancel();
                w.send_many([WorkerMessage::Clear(1), to_b]);
            }
            Behind::Store => w.send_many([to_a, WorkerMessage::FlushAllCaches, to_b]),
            Behind::StoreAfterEviction => {
                assert_eq!(a.entry_count(), 1, "its run wrote it");
                let evict = WorkerMessage::EvictCache {
                    program_ids: vec![w.id("square")],
                };
                w.send_many([evict, to_b]);
            }
        }
        held_square.release.notify_one();
        held_square.w.run().await;
        held_square.w.sync().await;
        assert_eq!(a.entry_count(), in_a, "{behind:?}");
        assert_eq!(b.entry_count(), 0, "{behind:?}");
    }
}

/// An exit writes what a person saved before it, and starts none of the runs asked for beside it.
#[tokio::test]
async fn an_exit_does_the_cache_work_posted_before_it() {
    let dir = TempDir::new("exit-flush");
    let HeldSquare {
        mut w,
        release,
        gate_calls,
    } = HeldSquare::start(None).await;
    w.send_many([
        TestWorker::disk_store(dir.path()),
        WorkerMessage::FlushAllCaches,
        TestWorker::sinks(),
    ]);
    let (exited, ()) = tokio::join!(w.worker.exit(PATIENCE), async { release.notify_one() });
    assert!(exited.is_ok(), "{exited:?}");
    assert_eq!(dir.entry_count(), 1);
    assert_eq!(gate_calls.count(), 1);
    let runs = w
        .drain()
        .into_iter()
        .filter(|report| matches!(report, WorkerReport::Completed(_)))
        .count();
    assert_eq!(runs, 1, "the gate's own, cancelled");
}

/// A worker whose `square` is resident and disk-backed, inside a run of the sink `gate`, which ends
/// at `release`.
#[derive(Debug)]
struct HeldSquare {
    w: TestWorker,
    release: Arc<Notify>,
    gate_calls: Calls,
}

impl HeldSquare {
    /// `store` is attached before `square` runs.
    async fn start(store: Option<&TempDir>) -> Self {
        let [gate_entered, release] = [(); 2].map(|()| Arc::new(Notify::new()));
        let gate_calls = Calls::default();
        let mut graph = disk_cached_graph(&Calls::default());
        let ram = Keep::Always;
        graph.cache("square", CacheMode { ram, disk: true });
        graph.add("gate", |node| {
            held(node.sink(), &gate_entered, &release, &gate_calls)
        });
        let mut w = TestWorker::over(graph);
        let run = |name| WorkerMessage::RunNodes {
            program_ids: vec![w.id(name)],
        };
        let [square, gate] = ["square", "gate"].map(run);
        if let Some(store) = store {
            w.send(TestWorker::disk_store(store.path()));
        }
        w.send_many([w.update(), square]);
        w.run().await;
        w.send(gate);
        entered(&gate_entered).await;
        Self {
            w,
            release,
            gate_calls,
        }
    }
}
