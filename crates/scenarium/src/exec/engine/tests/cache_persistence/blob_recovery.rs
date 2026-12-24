use super::*;
use crate::decl::cache_mode::Keep;
use common::MutexExt;
use common::fs;

/// A disk-persisted node's output survives a fresh engine, its sole-consumer upstream is pruned on
/// the hit, and an input change invalidates it, overwriting the node's one blob.
#[tokio::test]
async fn persist_output_survives_reopen_and_invalidates_on_digest_change() {
    let dir = TempDir::new("e2e");
    let calls = Calls::default();

    let mut e = TestEngine::over(source_mult_print(
        CacheMode {
            ram: Keep::Never,
            disk: true,
        },
        7,
        &calls,
    ))
    .with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!(calls.count(), 1);

    // Reopen: `mult` loads from disk. Its only consumer of `src` is the reused `mult`, so the
    // pre-run cut prunes `src`; a RAM-only source is not recomputed.
    let mut e = e.reopen();
    let run = e.run_sinks().await;
    assert_eq!(
        calls.count(),
        1,
        "the cut prunes the memory-only source upstream of a disk hit"
    );
    assert_eq!(
        run.ran(),
        ["print"],
        "src was cut and mult did not recompute"
    );
    assert_eq!(run.cached(), ["mult"], "mult reused from disk");
    assert!(
        !e.holds_output("mult"),
        "a full run does not retain a Disk node after the run"
    );

    // A targeted run on `mult` hydrates the disk hit without making it an implicit RAM cache.
    let run = e.run_nodes(["mult"]).await;
    assert_eq!(run.cached(), ["mult"]);
    assert!(
        !e.holds_output("mult"),
        "a targeted run releases the hydrated Disk value"
    );

    // Changing one input to a const makes `mult` miss, while its other input still needs `src`.
    let mut e = e.reopen();
    e.edit(|g| g.constant("mult", 1, 3i64));
    let run = e.run_sinks().await;
    assert_eq!(
        calls.count(),
        2,
        "an input change makes mult miss and recompute from src"
    );
    assert!(
        run.cached().is_empty(),
        "mult should not be cached after a digest change"
    );
    // The blob is keyed by node id, so the recompute replaced the old bytes in place.
    assert_eq!(
        dir.entry_count(),
        1,
        "a digest change overwrites the node's blob, not adds a second"
    );
}

/// A blob that satisfies the header probe but fails to decode when the run loop reaches it. The
/// cut already pruned the node's producers, so the node fails, its consumers skip as
/// errored-upstream, and the blob is dropped so the next run recomputes.
#[tokio::test]
async fn a_probed_blob_that_stops_decoding_fails_its_node_and_self_heals() {
    let dir = TempDir::new("corrupt-frontier");
    let calls = Calls::default();

    let mut e = TestEngine::over(source_mult_print(
        CacheMode {
            ram: Keep::Never,
            disk: true,
        },
        7,
        &calls,
    ))
    .with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!(calls.count(), 1);

    // Reopen, then corrupt the stored value while leaving the header the probe reads untouched.
    let mut e = e.reopen();
    e.engine.disk_store().corrupt_payload(e.id("mult"), 1);
    e.plan_sinks().await;
    assert_eq!(
        e.state("mult"),
        NodeState::Reuse,
        "a header-only probe cannot see a corrupt payload"
    );

    let run = e.run_sinks().await;
    assert_eq!(
        calls.count(),
        1,
        "the reuse verdict already pruned the producer, so nothing recomputes"
    );
    assert!(
        matches!(run.error("mult"), Some(RunError::CacheLoadFailed)),
        "the node whose cache stopped loading fails, rather than serving nothing"
    );
    assert!(
        matches!(run.error("print"), Some(RunError::SkippedUpstream)),
        "its consumer skips as errored-upstream"
    );
    assert!(run.cached().is_empty());
    assert_eq!(
        dir.entry_count(),
        0,
        "the undecodable blob is dropped rather than left to fail every future run"
    );

    // Nothing left to reuse: the whole cone recomputes and republishes.
    let run = e.run_sinks().await;
    assert!(run.errored().is_empty(), "the next run is clean");
    assert_eq!(calls.count(), 2);
    assert_eq!(dir.entry_count(), 1);
}

/// A blob whose header the store refuses (here one written under the previous format version) is
/// deleted when the reuse probe rejects it, so the same run recomputes and writes a fresh one.
/// Without the delete, `store_node`'s skip-if-exists keeps the old file and the node recomputes
/// on every run. Each session is a fresh engine, so the disk cache is the only source. (A blob
/// whose body fails to decode takes the other path, in
/// `a_probed_blob_that_stops_decoding_fails_its_node_and_self_heals`.)
#[tokio::test]
async fn an_older_format_blob_recomputes_and_is_replaced_in_the_same_run() {
    let dir = TempDir::new("older_format_replace");
    let calls = Calls::default();

    // Cold run: mult computes and stores its blob.
    let mut e = TestEngine::over(source_mult_print(
        CacheMode {
            ram: Keep::Never,
            disk: true,
        },
        1,
        &calls,
    ))
    .with_disk_store(dir.path());
    let run = e.run_sinks().await;
    assert_eq!(
        run.ran(),
        ["src", "mult", "print"],
        "the cold run computes mult"
    );
    assert_eq!(calls.count(), 1);

    let blob = e.blob_path("mult");
    e.engine.disk_store().age_format(e.id("mult"));

    // Reopen: the probe refuses the older version before the cut, so the blob is deleted and mult
    // recomputes in this same run.
    let mut e = e.reopen();
    let run = e.run_sinks().await;
    assert_eq!(
        run.ran(),
        ["src", "mult", "print"],
        "the refused blob is a same-run miss"
    );
    assert!(run.errored().is_empty(), "the recomputed run succeeds");
    assert_eq!(calls.count(), 2);
    assert!(
        fs::exists(&blob),
        "the refused blob is replaced by the same run"
    );

    // Reopen: mult's fresh blob is a clean hit, reused.
    let mut e = e.reopen();
    let run = e.run_sinks().await;
    assert_eq!(run.ran(), ["print"], "the replaced blob is a clean hit");
    assert_eq!(
        calls.count(),
        2,
        "the clean replacement prunes its producer"
    );
}

/// A persisted node whose disk blob is gone by the time the run reaches it recomputes, not panics.
#[tokio::test]
async fn vanished_frontier_blob_recomputes_instead_of_panicking() {
    let dir = TempDir::new("vanish");
    let calls = Calls::default();

    // src -> sum(Disk) -> print. print reads sum, so sum is the frontier the run must load.
    let mut g = TestGraph::new();
    g.add("src", |n| n.counted(7i64, &calls));
    g.add("sum", |n| {
        n.sum().cache(CacheMode {
            ram: Keep::Never,
            disk: true,
        })
    });
    g.add("print", NodeSpec::records);
    g.wire("src", "sum");
    g.wire("src", ("sum", 1));
    g.wire("sum", "print");

    let mut e = TestEngine::over(g).with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!(calls.count(), 1);

    // Reopen, then remove sum's blob before the run reaches it.
    let mut e = e.reopen();
    fs::remove_file(e.blob_path("sum")).unwrap();
    let run = e.run_sinks().await;

    // The run completes: the missing blob just misses.
    assert_eq!(
        run.ran(),
        ["src", "sum", "print"],
        "sum recomputes when its blob is gone"
    );
    assert!(
        run.cached().is_empty(),
        "a vanished blob is not served as a cache hit"
    );
    assert_eq!(calls.count(), 2, "src re-ran to feed sum's recompute");
}

/// A node kept always and on disk whose store failed is logged once and not retried by a run: a
/// store that takes nothing would fail on every run, unseen. The next install, as any edit makes,
/// owes the blob again, and the run after it pays it without recomputing.
///
/// Keeping RAM always makes this reachable: every later run is a resident hit, served without
/// naming the disk, and only an invoke stores. Disk with RAM kept never cannot reach it, as its
/// value is released after each run.
///
/// The debt is settled from memory, not by asking the filesystem: once a blob is known to be
/// there, a later run must not re-probe it (an event loop executes on every tick).
#[tokio::test]
async fn a_both_mode_node_whose_store_failed_republishes_without_recomputing() {
    let dir = TempDir::new("store-debt");
    let calls = Calls::default();

    let mut g = TestGraph::new();
    g.add("src", |n| {
        n.counted(7i64, &calls).cache(CacheMode {
            ram: Keep::Always,
            disk: true,
        })
    });
    g.add("print", NodeSpec::records);
    g.wire("src", "print");

    let mut e = TestEngine::over(g).with_disk_store(dir.path());

    // A directory where src's blob belongs: the publication cannot land.
    let blob = e.blob_path("src");
    fs::create_dir_all(&blob).unwrap();
    let run = e.run_sinks().await;
    assert_eq!(calls.count(), 1, "the cold run computes");
    assert!(fs::is_dir(&blob), "the blocked path is still what it was");
    let logs = run.logs();
    assert_eq!(
        logs.len(),
        2,
        "src's warning, then what print printed: {logs:?}"
    );
    assert!(
        logs[0].starts_with("its value was not written to the disk cache: "),
        "{logs:?}"
    );
    assert_eq!(logs[1], "7");

    // Clear the blockage. A run leaves the failed write alone.
    fs::remove_dir(&blob).unwrap();
    let run = e.run_sinks().await;
    assert_eq!(run.ran(), ["print"]);
    assert_eq!(run.logs(), ["7"], "no second warning");
    assert!(!fs::exists(&blob), "a run does not retry a failed write");

    // An install owes the blob again. The value is still resident, so the node does not recompute,
    // but the blob it owes is now written.
    e.reinstall();
    let run = e.run_sinks().await;
    assert_eq!(
        calls.count(),
        1,
        "a resident value is still served from RAM"
    );
    assert_eq!(
        run.ran(),
        ["print"],
        "settling the debt must not re-run the node"
    );
    assert!(
        fs::is_file(&blob),
        "the owed blob was published on the next run"
    );
    let published = fs::read(&blob).unwrap();

    // The debt is settled, and settled means remembered: overwrite the blob with bytes no
    // coverage probe would accept. A third run leaves them alone, which it can only do without
    // reading the file.
    fs::write(&blob, b"not a blob").unwrap();
    e.run_sinks().await;
    assert_eq!(calls.count(), 1);
    assert_eq!(
        fs::read(&blob).unwrap(),
        b"not a blob",
        "a settled debt costs no further disk reads"
    );

    // And the published blob is a real one: a fresh engine over the same store serves it without
    // computing.
    fs::write(&blob, published).unwrap();
    let mut e = e.reopen();
    let run = e.run_sinks().await;
    assert_eq!(calls.count(), 1, "the republished blob is served on reopen");
    assert_eq!(run.cached(), ["src"]);
}

/// A failed write is tried again by each of the three that may bring a store that takes it: an
/// install, a new store, and a requested flush. Each publishes `src`'s resident value without
/// recomputing it.
#[tokio::test]
async fn a_failed_write_is_retried_by_an_install_a_new_store_and_a_flush() {
    #[derive(Clone, Copy, Debug)]
    enum Retry {
        Install,
        NewStore,
        Flush,
    }
    for retry in [Retry::Install, Retry::NewStore, Retry::Flush] {
        let dir = TempDir::new("store-retry");
        let calls = Calls::default();
        let mut g = TestGraph::new();
        g.add("src", |n| {
            n.counted(7i64, &calls).cache(CacheMode {
                ram: Keep::Always,
                disk: true,
            })
        });
        g.add("print", NodeSpec::records);
        g.wire("src", "print");
        let mut e = TestEngine::over(g).with_disk_store(dir.path());
        let blob = e.blob_path("src");
        fs::create_dir_all(&blob).unwrap();
        e.run_sinks().await;
        fs::remove_dir(&blob).unwrap();
        e.run_sinks().await;
        assert!(!fs::exists(&blob), "{retry:?}: a run does not retry");

        match retry {
            Retry::Install => e.reinstall(),
            Retry::NewStore => e.attach_disk_store(dir.path()),
            Retry::Flush => e.flush(["src"]).await,
        }
        e.run_sinks().await;
        assert!(fs::is_file(&blob), "{retry:?} retries the write");
        assert_eq!(calls.count(), 1, "{retry:?}: from RAM, not recomputed");
    }
}

/// A func whose revision is raised computes something else under the same id and ports, so the blob
/// of the revision before is not served; the same revision's is.
#[tokio::test]
async fn a_raised_revision_recomputes_what_disk_holds() {
    let dir = TempDir::new("revision");
    let calls = Calls::default();
    let mut g = TestGraph::new();
    g.add("make", |n| {
        n.counted(7, &calls).cache(CacheMode {
            ram: Keep::Never,
            disk: true,
        })
    });
    g.add("print", NodeSpec::records);
    g.wire("make", "print");
    let mut e = TestEngine::over(g).with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!(calls.count(), 1);

    let mut e = e.reopen();
    e.run_sinks().await;
    assert_eq!(calls.count(), 1);

    e.graph.edit_func("make", |func| func.revision = 1);
    let mut e = e.reopen();
    e.run_sinks().await;
    assert_eq!(calls.count(), 2);
}

/// A redefined output type can't serve a stale blob: `produce`'s func changes `Int -> Float` with
/// the same id, but the output signature is folded into the content digest, so the node re-keys
/// away from the Int blob and recomputes.
#[tokio::test]
async fn redefined_output_type_rekeys_and_recomputes() {
    let dir = TempDir::new("wrong-type");
    let runs = Calls::default();
    let received = Arc::new(Mutex::new(f64::NAN));

    // `produce` is a pure, Disk-persisted source whose output is `Int` or `Float`; its id and
    // inputs stay unchanged, isolating output-signature invalidation.
    let build = |as_float: bool, runs: &Calls, received: &Arc<Mutex<f64>>| {
        let received = Arc::clone(received);
        let value = if as_float {
            ConstValue::Float(1.5)
        } else {
            ConstValue::Int(7)
        };
        let produce = runs.clone();
        let mut g = TestGraph::new();
        g.add("produce", move |n: NodeSpec| {
            n.counted(value, &produce).cache(CacheMode {
                ram: Keep::Never,
                disk: true,
            })
        });
        g.add("consume", move |n: NodeSpec| {
            n.sink().input(DataType::Any).observes(move |inputs| {
                *received.lock_unpoisoned() = inputs[0].as_f64().unwrap_or(f64::NAN);
            })
        });
        g.wire("produce", "consume");
        g
    };

    let mut e = TestEngine::over(build(false, &runs, &received)).with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!(runs.count(), 1);
    assert_eq!(*received.lock_unpoisoned(), 7.0);

    // Run 2 (Float): the output re-keys produce's digest away from the Int blob's key.
    let mut e = TestEngine::over(build(true, &runs, &received)).with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!(
        runs.count(),
        2,
        "the Float output re-keys away from the stale Int blob, so produce recomputes"
    );
    assert_eq!(
        *received.lock_unpoisoned(),
        1.5,
        "consume receives the recomputed Float, never the stale Int"
    );
}
