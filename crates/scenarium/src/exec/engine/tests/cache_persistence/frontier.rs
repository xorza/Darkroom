use super::*;
use crate::decl::cache_mode::Keep;
use common::fs;

#[tokio::test]
async fn explicit_cache_eviction_removes_the_downstream_ram_and_disk_cone() {
    let dir = TempDir::new("explicit-eviction");
    let (a_calls, b_calls) = (Calls::default(), Calls::default());

    // src_a -> sum -> mult -> print, with src_b feeding sum's second input: an upstream sibling
    // outside src_a's consumer cone.
    let mut g = TestGraph::new();
    g.add("src_a", |n| {
        n.counted(1i64, &a_calls).cache(CacheMode {
            ram: Keep::Always,
            disk: true,
        })
    });
    g.add("src_b", |n| {
        n.counted(11i64, &b_calls).cache(CacheMode {
            ram: Keep::Always,
            disk: true,
        })
    });
    g.add("sum", |n| {
        n.sum().cache(CacheMode {
            ram: Keep::Always,
            disk: true,
        })
    });
    g.add("mult", |n| {
        n.mult().cache(CacheMode {
            ram: Keep::Always,
            disk: true,
        })
    });
    g.add("print", NodeSpec::records);
    g.wire("src_a", "sum");
    g.wire("src_b", ("sum", 1));
    g.wire("sum", "mult");
    g.wire("src_b", ("mult", 1));
    g.wire("mult", "print");

    let mut e = TestEngine::over(g).with_disk_store(dir.path());
    e.run_sinks().await;
    let run = e.run_sinks().await;
    assert_eq!(a_calls.count(), 1);
    assert_eq!(b_calls.count(), 1);
    assert_eq!(run.logs(), ["132"], "(1 + 11) * 11");
    assert_eq!(dir.entry_count(), 4);

    // Evicting the source takes its whole consumer cone: a surviving consumer would reuse and
    // prune it again.
    let evicted = ["src_a", "sum", "mult", "print"];
    let mut cone = Vec::from(evicted.map(|name| e.id(name)));
    cone.sort_unstable();
    let eviction = e.evict(["src_a"]).await;
    assert!(eviction.failures.is_empty());
    assert_eq!(
        eviction.evicted, cone,
        "the selected source and its data consumers must all evict"
    );
    for name in evicted {
        assert!(
            !e.holds_output(name),
            "{name} must release its resident output"
        );
    }
    assert!(
        e.holds_output("src_b"),
        "an upstream sibling outside the consumer cone stays resident"
    );
    assert_eq!(dir.entry_count(), 1, "only src_b's disk blob remains");

    // Reopening recomputes exactly what was evicted; the retained sibling is served from its blob.
    let mut e = e.reopen();
    let run = e.run_sinks().await;
    assert_eq!(a_calls.count(), 2);
    assert_eq!(b_calls.count(), 1);
    assert_eq!(run.logs(), ["132"]);
    assert_eq!(
        run.ran(),
        evicted,
        "the evicted cone recomputes, and the retained sibling blob is reused"
    );

    // A blob that cannot be deleted is reported, and the rest of the cone still evicts.
    let blocked = e.blob_path("src_a");
    fs::remove_file(&blocked).unwrap();
    fs::create_dir(&blocked).unwrap();

    let eviction = e.evict(["src_a"]).await;
    let [failure] = eviction.failures.as_slice() else {
        panic!("the undeletable src_a path must be the only eviction failure");
    };
    cone.retain(|&program_id| program_id != e.id("src_a"));
    assert_eq!(eviction.evicted, cone, "the blocked node is not among them");
    assert_eq!(failure.program_id, e.id("src_a"));
    let CacheNodeError::Removal(error) = &failure.cause else {
        panic!(
            "an undeletable blob is a removal failure, got {:?}",
            failure.cause
        );
    };
    assert_eq!(error.path, blocked, "the failure names the blob it kept");
    assert!(
        e.holds_output("src_a"),
        "a failed disk deletion must leave the matching RAM value resident"
    );
    for name in ["sum", "mult", "print"] {
        assert!(
            !e.holds_output(name),
            "{name} must still evict when another target fails"
        );
    }
}

/// Fan-out: a producer feeding both a reuse hit and a running consumer must survive the cut, so
/// the cut is a backward union over consumers, not a forward "all consumers reused" filter.
#[tokio::test]
async fn shared_producer_read_by_a_running_consumer_is_not_cut() {
    let dir = TempDir::new("fanout");
    let calls = Calls::default();

    // src -> mult(Disk) -> print_mult; src -> print_direct.
    let mut g = TestGraph::new();
    g.add("src", |n| n.counted(7i64, &calls));
    g.add("mult", |n| {
        n.mult().cache(CacheMode {
            ram: Keep::Never,
            disk: true,
        })
    });
    g.add("print_mult", NodeSpec::records);
    g.instance("print_direct", "print_mult");
    g.wire("src", "mult");
    g.wire("src", ("mult", 1));
    g.wire("mult", "print_mult");
    g.wire("src", "print_direct");

    let mut e = TestEngine::over(g).with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!(calls.count(), 1);

    // Reopen: mult reuses from disk, so the src->mult edge is cut, but print_direct still reads
    // src, so the union keeps src alive.
    let mut e = e.reopen();
    let run = e.run_sinks().await;
    assert_eq!(
        calls.count(),
        2,
        "src is still read by print_direct, so the cut must keep it"
    );
    assert_eq!(
        run.ran(),
        ["src", "print_direct", "print_mult"],
        "the shared producer runs for its executing consumer"
    );
    assert_eq!(run.cached(), ["mult"], "mult still reuses from disk");
}

/// Two disk-cached nodes chained (`sum` -> `mult`) under an executing sink. On reopen only the
/// frontier `mult`, which the sink reads, is deserialized into RAM; `sum`, whose sole consumer is
/// reused from disk, is never hydrated.
#[tokio::test]
async fn chained_disk_cache_hydrates_only_the_live_frontier() {
    let dir = TempDir::new("chain-frontier");
    let calls = Calls::default();

    // src(7) -> sum (kept always, on disk) = 14 -> mult (likewise) = 98 -> print. Kept always so
    // the frontier the run reads stays resident, which this test asserts.
    let mut g = TestGraph::new();
    g.add("src", |n| n.counted(7i64, &calls));
    g.add("sum", |n| {
        n.sum().cache(CacheMode {
            ram: Keep::Always,
            disk: true,
        })
    });
    g.add("mult", |n| {
        n.mult().cache(CacheMode {
            ram: Keep::Always,
            disk: true,
        })
    });
    g.add("print", NodeSpec::records);
    g.wire("src", "sum");
    g.wire("src", ("sum", 1));
    g.wire("sum", "mult");
    g.wire("src", ("mult", 1));
    g.wire("mult", "print");

    let mut e = TestEngine::over(g).with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!(calls.count(), 1);

    // Reopen with fresh RAM. Resolution alone settles `mult` as a reuse (its blob header covers
    // the demand) without decoding the body, which enters RAM when the run loop reaches the node.
    let mut e = e.reopen();
    e.plan_sinks().await;
    assert_eq!(
        e.state("mult"),
        NodeState::Reuse,
        "the frontier blob is verified from its header during resolution"
    );
    assert!(!e.holds_output("mult"), "...and is not decoded there");

    let run = e.run_sinks().await;

    assert_eq!(
        calls.count(),
        1,
        "the cut prunes the memory-only source feeding only disk hits"
    );
    assert_eq!(
        run.cached(),
        ["mult"],
        "only the live frontier cache is hydrated and reported"
    );
    assert!(e.holds_output("mult"), "frontier cache is loaded into RAM");
    assert!(
        !e.holds_output("sum"),
        "an unneeded upstream disk cache is never hydrated — the blob stays \
         in the store until a later run's exact demand reaches it"
    );

    // Swap in an empty store: the resident frontier survives, but the deeper value must recompute.
    let empty = TempDir::new("chain-empty");
    e.attach_disk_store(empty.path());
    assert!(
        e.holds_output("mult"),
        "switching stores preserves resident values"
    );

    e.edit(|g| g.constant("mult", 1, 3i64));
    let run = e.run_sinks().await;
    assert_eq!(
        run.ran(),
        ["src", "sum", "mult", "print"],
        "a value absent from the new store recomputes when needed"
    );
    assert_eq!(
        calls.count(),
        2,
        "recomputing sum also restores its pruned memory-only input"
    );
}

/// A valid disk blob for a node's current digest is served even when the slot holds a RAM value
/// produced under a superseded digest.
///
/// The intervening run keeps RAM always with no disk so it can't overwrite the node's one disk
/// blob (a disk-backed run would, as the blob is keyed by node id).
#[tokio::test]
async fn stale_ram_value_does_not_mask_a_valid_disk_blob() {
    let dir = TempDir::new("flip_back");

    // Config A (Disk): mult = 2 * 3 = 6, the blob (digest D_A) on disk. Const binds detach mult
    // from any upstream, so its digest is a pure function of the two consts.
    let mut g = TestGraph::new();
    g.add("mult", |n| {
        n.mult().cache(CacheMode {
            ram: Keep::Never,
            disk: true,
        })
    });
    g.add("print", NodeSpec::records);
    g.constant("mult", 0, 2i64);
    g.constant("mult", 1, 3i64);
    g.wire("mult", "print");

    let mut e = TestEngine::over(g).with_disk_store(dir.path());
    let first = e.run_sinks().await;
    assert_eq!(first.logs(), ["6"]);

    // Config B (Ram): mult = 5 * 7 = 35, resident under B's digest; the disk blob still carries
    // D_A, since Ram never writes. The same engine keeps the slot across the reinstall.
    e.edit(|g| {
        g.constant("mult", 0, 5i64);
        g.constant("mult", 1, 7i64);
        g.cache("mult", CacheMode::ALWAYS);
    });
    let second = e.run_sinks().await;
    assert_eq!(second.logs(), ["35"]);

    // Flip back to A with Both, so the install preserves the B snapshot in RAM. Resolution then
    // stamps A's digest, making 35 superseded before the disk probe: it must serve 6 from disk.
    e.edit(|g| {
        g.constant("mult", 0, 2i64);
        g.constant("mult", 1, 3i64);
        g.cache(
            "mult",
            CacheMode {
                ram: Keep::Always,
                disk: true,
            },
        );
    });
    assert_eq!(
        e.output_i64("mult", 0),
        Some(35),
        "the stale B snapshot remains resident when the flip-back run begins"
    );

    let run = e.run_sinks().await;
    assert_eq!(
        run.ran(),
        ["print"],
        "mult is a disk cache hit on flip-back, not recomputed — without \
         this a recompute would yield 6 regardless and the stale-RAM path \
         would go untested"
    );
    assert_eq!(
        run.logs(),
        ["6"],
        "flip-back serves the disk blob (6), not the stale RAM value (35)"
    );
}

/// A persisted node is written to disk the moment it finishes, not in a batch at the end of the
/// run: the sink checks the store dir is non-empty when it runs.
#[tokio::test]
async fn persist_node_lands_on_disk_before_its_consumer_runs() {
    let dir = TempDir::new("per_node_store");
    let root = dir.path().to_path_buf();
    let blob_present = Arc::new(AtomicBool::new(false));

    // mult(const 2, const 3) = 6, Disk -> sink. Const binds detach mult from any upstream.
    let mut g = TestGraph::new();
    g.add("mult", |n| {
        n.mult().cache(CacheMode {
            ram: Keep::Never,
            disk: true,
        })
    });
    g.add("watch", |n| {
        let (root, flag) = (root.clone(), Arc::clone(&blob_present));
        n.sink().input(DataType::Int).observes(move |_| {
            let non_empty = fs::read_dir(&root).is_ok_and(|mut entries| entries.next().is_some());
            flag.store(non_empty, Ordering::SeqCst);
        })
    });
    g.constant("mult", 0, 2i64);
    g.constant("mult", 1, 3i64);
    g.wire("mult", "watch");

    let mut e = TestEngine::over(g).with_disk_store(dir.path());
    e.run_sinks().await;

    assert!(
        blob_present.load(Ordering::SeqCst),
        "mult's disk blob must exist when its consumer runs (persisted \
         per-node, not batched at the end of the run)"
    );
}

/// A flush must not write a value under a digest it wasn't produced under. After an input change
/// recompiles the program, a node's resident value is stale against its new digest; flushing it
/// stamped with `D_B` would overwrite the blob with bytes a later run at `D_B` would load as a
/// false hit.
///
/// Kept always and on disk, so the value is still resident at the flush, and a plan between the
/// edit and the flush, so the slot's current digest has moved to `D_B`.
#[tokio::test]
async fn flush_skips_a_value_stale_for_the_current_digest() {
    let dir = TempDir::new("stale_flush");

    let mut g = TestGraph::new();
    g.add("mult", |n| {
        n.mult().cache(CacheMode {
            ram: Keep::Always,
            disk: true,
        })
    });
    g.add("print", NodeSpec::records);
    g.constant("mult", 0, 2i64);
    g.constant("mult", 1, 3i64);
    g.wire("mult", "print");

    // Config A: mult runs and is stored, stamped with D_A.
    let mut e = TestEngine::over(g).with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!(dir.entry_count(), 1, "config A's blob is stored");
    let blob_a = e.blob("mult");

    // Config B: mult's inputs change, so its current digest is `D_B`, but the resident value was
    // produced under D_A. Recompile and re-plan, do not re-run, then flush: the stale value must
    // not be re-stamped. The blob is keyed by node id, so a bad flush shows as an overwrite.
    e.edit(|g| {
        g.constant("mult", 0, 5i64);
        g.constant("mult", 1, 7i64);
    });
    e.plan_sinks().await;
    assert!(
        e.holds_output("mult"),
        "the stale value is still resident, so the flush has one to mis-stamp"
    );
    e.flush_all().await;
    assert_eq!(
        e.blob("mult"),
        blob_a,
        "a value stale for the current digest is not flushed (blob untouched)"
    );

    // The same flush over the node named directly: the skip is the value's, not the walk's.
    e.flush(["mult"]).await;
    assert_eq!(e.blob("mult"), blob_a, "the per-node flush skips it too");
}

/// A new store holds none of the old one's blobs, so each value is owed again: attaching writes
/// nothing, the next run writes the value it serves from RAM, and a fresh engine over the new
/// store serves it from there.
#[tokio::test]
async fn a_new_store_is_owed_every_value() {
    let (first, second) = (TempDir::new("store-a"), TempDir::new("store-b"));
    let calls = Calls::default();
    let mut g = TestGraph::new();
    g.add("src", |n| {
        n.counted(3i64, &calls).cache(CacheMode {
            ram: Keep::Always,
            disk: true,
        })
    });
    g.add("sink", |n| n.sink().input(DataType::Int));
    g.wire("src", "sink");
    let mut e = TestEngine::over(g).with_disk_store(first.path());
    e.run_sinks().await;
    assert_eq!((first.entry_count(), calls.count()), (1, 1));

    e.attach_disk_store(second.path());
    assert_eq!(second.entry_count(), 0);
    e.run_sinks().await;
    assert_eq!((second.entry_count(), calls.count()), (1, 1));

    let mut e = e.reopen();
    let run = e.run_sinks().await;
    assert_eq!(run.cached(), ["src"]);
    assert_eq!(calls.count(), 1);
}

/// A store is pruned to the nodes that save to it: a node whose disk bit is off loses its blob,
/// and its neighbor's still serves.
#[tokio::test]
async fn a_prune_frees_the_blob_of_a_node_that_no_longer_saves() {
    let dir = TempDir::new("prune-bit");
    let calls = Calls::default();
    let mut g = TestGraph::new();
    for (name, sink) in [("a", "sink_a"), ("b", "sink_b")] {
        g.add(name, |n| {
            n.counted(3i64, &calls).cache(CacheMode {
                ram: Keep::Never,
                disk: true,
            })
        });
        g.add(sink, |n| n.sink().input(DataType::Int));
        g.wire(name, sink);
    }
    let mut e = TestEngine::over(g).with_disk_store(dir.path());
    e.run_sinks().await;
    assert_eq!((dir.entry_count(), calls.count()), (2, 2));

    e.edit(|g| g.cache("a", CacheMode::NEVER));
    let mut e = e.reopen();
    assert!(e.engine.prune_store().await.is_empty());
    assert_eq!(dir.entry_count(), 1);
    let run = e.run_sinks().await;
    assert_eq!(run.cached(), ["b"]);
    assert_eq!(calls.count(), 3, "`a` alone ran again");
}
