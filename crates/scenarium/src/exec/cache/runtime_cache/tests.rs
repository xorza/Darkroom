use crate::containers::col::Idx;
use crate::identity::program_id::ProgramId;
use crate::identity::{FuncId, NodeId};
use std::panic;
use std::sync::Arc;

use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::data::dynamic_value::DynamicValue;
use crate::data::ram_counter::RamCounter;
use crate::decl::cache_mode::{CacheMode, Keep};
use crate::decl::func::FuncBehavior;
use crate::decl::func::func_lambda::OutputDemand;
use crate::exec::cache::digest::Digest;
use crate::exec::cache::runtime_cache::RuntimeCache;
use crate::exec::cache::runtime_slot::{OutputSnapshot, RuntimeSlot, Stamp};
use crate::exec::compile::compiled_graph::CompiledGraph;
use crate::exec::idx::NodeIdx;
use crate::internals::program::ProgramBuilder;

fn out() -> Vec<DynamicValue> {
    vec![DynamicValue::Static(ConstValue::Int(1))]
}

const DEMANDED: &[OutputDemand] = &[OutputDemand::Produce];

/// The stamp a node keyed by `digest` carries; no digest is a node with no key.
fn keyed(digest: Option<Digest>) -> Stamp {
    digest.map_or(Stamp::Unkeyed, Stamp::Keyed)
}

/// Make `slot` hold [`out`] produced under `digest`, also its current digest: a resident hit.
fn make_resident(slot: &mut RuntimeSlot, digest: Digest) {
    slot.set_stamp(Stamp::Keyed(digest));
    slot.load_output(OutputSnapshot::new(out()), Some(digest));
}

/// A slot holding `values`, stamped `stamp` and produced under `produced_under`, the two every
/// residency test varies independently.
fn resident_slot(
    stamp: Stamp,
    produced_under: Option<Digest>,
    values: Vec<DynamicValue>,
) -> RuntimeSlot {
    let mut slot = RuntimeSlot::default();
    slot.set_stamp(stamp);
    slot.load_output(OutputSnapshot::new(values), produced_under);
    slot
}

fn keyed_slot(stamped: Option<Digest>) -> RuntimeSlot {
    let mut slot = RuntimeSlot::default();
    slot.set_stamp(keyed(stamped));
    slot
}

/// One node per `(cache, behavior)` pair, each declaring a single `Int` output, which
/// `release_dead_outputs` compares a resident snapshot's length against.
fn program_of(nodes: impl IntoIterator<Item = (CacheMode, FuncBehavior)>) -> CompiledGraph {
    let mut prog = ProgramBuilder::default();
    for (cache, behavior) in nodes {
        let node = prog.node().cache(cache).output_types([DataType::Int]);
        let node = match behavior {
            FuncBehavior::Pure => node.pure(),
            FuncBehavior::Impure => node,
        };
        node.add();
    }
    prog.into_program()
}

fn ram_program(count: usize) -> CompiledGraph {
    program_of((0..count).map(|_| (CacheMode::ALWAYS, FuncBehavior::Pure)))
}

/// Install `program` and fill the slots it opens, in index order. The only way a test gets slots.
fn install(
    cache: &mut RuntimeCache,
    program: &CompiledGraph,
    slots: impl IntoIterator<Item = RuntimeSlot>,
) {
    cache.install_for_test(program);
    for (idx, slot) in slots.into_iter().enumerate() {
        cache.slots[NodeIdx::from_idx(idx)] = slot;
    }
}

/// Recompile: move the slots onto `next`, handing back the newly installed program so a chain of
/// reinstalls always names the one it is leaving, as
/// [`ExecEngine::install`](crate::exec::engine::ExecEngine) does.
fn reinstall(cache: &mut RuntimeCache, prev: &CompiledGraph, next: CompiledGraph) -> CompiledGraph {
    cache.reconcile(prev, &next);
    next
}

#[tokio::test]
async fn eviction_clears_only_the_output_cache() {
    let digest = Digest([7u8; 32]);
    let slot = resident_slot(Stamp::Keyed(digest), Some(digest), out());

    let mut cache = RuntimeCache::default();
    let node_idx = NodeIdx::from_idx(0);
    let program = ram_program(1);
    install(&mut cache, &program, [slot]);
    let program_id = ProgramId::from(NodeId::from_u128(1));
    let eviction = cache.evict(&program, [program_id]).await;

    assert_eq!(eviction.evicted, [program_id]);
    assert!(eviction.failures.is_empty());
    assert!(cache.slots[node_idx].output_values().is_none());
    assert_eq!(
        cache.slots[node_idx].stamp().digest(),
        Some(digest),
        "eviction drops the value, not the digest the node is keyed by"
    );
}

/// `is_resident_hit`: a slot hits iff it has a current digest, holds values, and those were
/// produced under that exact digest. The four cases below are the full truth table.
#[test]
fn is_hit_requires_current_digest_values_and_matching_node_digest() {
    let d = Digest([7u8; 32]);
    let other = Digest([8u8; 32]);
    let mut cache = RuntimeCache::default();
    let (impure, empty, stale, cur) = (
        NodeIdx::from_idx(0),
        NodeIdx::from_idx(1),
        NodeIdx::from_idx(2),
        NodeIdx::from_idx(3),
    );
    install(
        &mut cache,
        &ram_program(4),
        [
            // 0: impure cone (no current digest): never hits, even holding values.
            resident_slot(Stamp::Unkeyed, Some(d), out()),
            // 1: a current digest but no values.
            keyed_slot(Some(d)),
            // 2: values produced under a different digest (stale).
            resident_slot(Stamp::Keyed(d), Some(other), out()),
            // 3: values produced under the current digest: the only hit.
            resident_slot(Stamp::Keyed(d), Some(d), out()),
        ],
    );

    assert!(
        !cache.is_resident_hit(impure, DEMANDED),
        "impure cone never hits"
    );
    assert!(
        !cache.is_resident_hit(empty, DEMANDED),
        "no cached values is a miss"
    );
    assert!(
        !cache.is_resident_hit(stale, DEMANDED),
        "values under a stale digest is a miss"
    );
    assert!(
        cache.is_resident_hit(cur, DEMANDED),
        "values under the current digest is a hit"
    );
}

#[test]
fn releases_every_resident_value_that_cannot_be_a_future_ram_hit() {
    let cur = Digest([7u8; 32]);
    let superseded = Digest([8u8; 32]);
    let cases = [
        (
            "current Ram",
            CacheMode::ALWAYS,
            FuncBehavior::Pure,
            Stamp::Keyed(cur),
            Some(cur),
            true,
        ),
        (
            "current Both",
            CacheMode {
                ram: Keep::Always,
                disk: true,
            },
            FuncBehavior::Pure,
            Stamp::Keyed(cur),
            Some(cur),
            true,
        ),
        (
            "impure Ram",
            CacheMode::ALWAYS,
            FuncBehavior::Impure,
            Stamp::Unkeyed,
            None,
            false,
        ),
        (
            "newly impure Ram",
            CacheMode::ALWAYS,
            FuncBehavior::Impure,
            Stamp::Keyed(cur),
            Some(cur),
            false,
        ),
        (
            "superseded Both",
            CacheMode {
                ram: Keep::Always,
                disk: true,
            },
            FuncBehavior::Pure,
            Stamp::Keyed(cur),
            Some(superseded),
            false,
        ),
        (
            "current None",
            CacheMode::NEVER,
            FuncBehavior::Pure,
            Stamp::Keyed(cur),
            Some(cur),
            false,
        ),
        (
            "current Disk",
            CacheMode {
                ram: Keep::Never,
                disk: true,
            },
            FuncBehavior::Pure,
            Stamp::Keyed(cur),
            Some(cur),
            false,
        ),
        (
            "keyed by a path not identified yet",
            CacheMode::ALWAYS,
            FuncBehavior::Pure,
            Stamp::Deferred,
            Some(cur),
            true,
        ),
        (
            "ran uncached",
            CacheMode::ALWAYS,
            FuncBehavior::Pure,
            Stamp::Deferred,
            None,
            false,
        ),
    ];
    let mut cache = RuntimeCache::default();
    let program = program_of(cases.map(|(_, mode, behavior, ..)| (mode, behavior)));
    install(
        &mut cache,
        &program,
        cases
            .map(|(_, _, _, stamp, produced_under, _)| resident_slot(stamp, produced_under, out())),
    );

    cache.release_dead_outputs(&program);

    for (idx, (name, _, _, _, _, expected_resident)) in cases.iter().enumerate() {
        assert_eq!(
            cache.slots[NodeIdx::from_idx(idx)]
                .output_values()
                .is_some(),
            *expected_resident,
            "{name}"
        );
    }
}

#[test]
fn reconcile_applies_ram_mode_downgrades_without_waiting_for_a_run() {
    let digest = Digest([9u8; 32]);
    let cases = [
        (CacheMode::NEVER, false),
        (
            CacheMode {
                ram: Keep::Never,
                disk: true,
            },
            false,
        ),
        (CacheMode::ALWAYS, true),
        (
            CacheMode {
                ram: Keep::Always,
                disk: true,
            },
            true,
        ),
    ];
    // One program per install: values are produced under the first, where every node retains in
    // RAM; the second downgrades each node to its case's mode.
    let build = |modes: [CacheMode; 4]| program_of(modes.map(|mode| (mode, FuncBehavior::Pure)));

    let mut cache = RuntimeCache::default();
    let retaining = build([CacheMode::ALWAYS; 4]);
    cache.install_for_test(&retaining);
    for (idx, _) in cases.iter().enumerate() {
        make_resident(&mut cache.slots[NodeIdx::from_idx(idx)], digest);
    }

    cache.reconcile(&retaining, &build(cases.map(|(mode, _)| mode)));

    for (idx, (mode, expected_resident)) in cases.iter().enumerate() {
        assert_eq!(
            cache.slots[NodeIdx::from_idx(idx)]
                .output_values()
                .is_some(),
            *expected_resident,
            "{mode:?}"
        );
    }
}

/// A recompile that changes a node's implementation keeps its resident value: the digest folds
/// the func identity.
#[test]
fn reconcile_keeps_the_value_when_the_implementation_changes() {
    let program_id = ProgramId::from(NodeId::from_u128(1));
    let build = move |func_id| {
        let mut prog = ProgramBuilder::default();
        prog.node()
            .id(program_id)
            .func(func_id)
            .pure()
            .cache(CacheMode::ALWAYS)
            .output_types([DataType::Int])
            .add();
        prog.into_program()
    };

    let mut cache = RuntimeCache::default();
    let installed = build(FuncId::from_u128(77));
    cache.install_for_test(&installed);
    let node_idx = NodeIdx::from_idx(0);
    make_resident(&mut cache.slots[node_idx], Digest([5u8; 32]));

    reinstall(&mut cache, &installed, build(FuncId::from_u128(78)));
    assert!(cache.slots[node_idx].output_values().is_some());
}

/// Slots follow their stable id when a recompile shifts the dense index space.
#[test]
fn reconcile_follows_ids_when_the_index_space_shifts() {
    let build = |ids: &[u128]| {
        let mut prog = ProgramBuilder::default();
        for id in ids {
            prog.node()
                .id(ProgramId::from(NodeId::from_u128(*id)))
                .pure()
                .cache(CacheMode::ALWAYS)
                .add();
        }
        prog.into_program()
    };
    let digest = |id: u128| Digest([id as u8; 32]);

    // Ids 1, 2, 3 at indices 0, 1, 2, each slot stamped with its own digest.
    let mut cache = RuntimeCache::default();
    let installed = build(&[1, 2, 3]);
    cache.install_for_test(&installed);
    for i in 0..3u32 {
        let slot = &mut cache.slots[NodeIdx::from_idx(i as usize)];
        make_resident(slot, digest(u128::from(i) + 1));
    }

    // Node 1 is deleted and node 4 appended: ids sort to 2, 3, 4, so every surviving node slides
    // down one index.
    reinstall(&mut cache, &installed, build(&[2, 3, 4]));

    assert_eq!(
        cache.slots[NodeIdx::from_idx(0)].stamp().digest(),
        Some(digest(2)),
        "node 2's slot moved from index 1 to index 0"
    );
    assert_eq!(
        cache.slots[NodeIdx::from_idx(1)].stamp().digest(),
        Some(digest(3)),
        "node 3's slot moved from index 2 to index 1"
    );
    assert_eq!(
        cache.slots[NodeIdx::from_idx(2)].stamp().digest(),
        None,
        "the appended node 4 gets a fresh slot"
    );
    assert!(cache.slots[NodeIdx::from_idx(2)].output_values().is_none());
    assert_eq!(cache.slots.len(), 3, "the deleted node 1's slot is dropped");
}

#[test]
fn hydrate_turns_a_miss_into_a_hit() {
    let d = Digest([3u8; 32]);
    let mut cache = RuntimeCache::default();
    let node_idx = NodeIdx::from_idx(0);
    install(&mut cache, &ram_program(1), [keyed_slot(Some(d))]);
    assert!(
        !cache.is_resident_hit(node_idx, DEMANDED),
        "empty slot misses"
    );

    cache.hydrate(node_idx, OutputSnapshot::new(out()), d);
    assert!(
        cache.is_resident_hit(node_idx, DEMANDED),
        "a slot hydrated under its current digest hits"
    );

    cache.slots[node_idx].set_stamp(Stamp::Keyed(Digest([9u8; 32])));
    assert!(
        !cache.is_resident_hit(node_idx, DEMANDED),
        "current digest moved on ⇒ miss"
    );
}

#[test]
fn resident_hit_derives_coverage_from_values() {
    let digest = Digest([5; 32]);
    let mut cache = RuntimeCache::default();
    let mut slot = keyed_slot(Some(digest));
    slot.invoke_outputs(&[OutputDemand::Produce, OutputDemand::Produce])[0] =
        ConstValue::Int(10).into();
    slot.stamp_produced();
    let node_idx = NodeIdx::from_idx(0);
    install(&mut cache, &ram_program(1), [slot]);

    let values = cache.slots[node_idx]
        .output_values()
        .expect("the invocation result was stamped resident");
    assert_eq!(values[0].as_i64(), Some(10));
    assert!(matches!(values[1], DynamicValue::Unbound));

    assert!(cache.is_resident_hit(node_idx, &[OutputDemand::Produce, OutputDemand::Skip]));
    assert!(!cache.is_resident_hit(node_idx, &[OutputDemand::Produce, OutputDemand::Produce]));

    cache.slot_mut(node_idx).clear_output_port(0);
    let values = cache.slots[node_idx]
        .output_values()
        .expect("clearing one output keeps the snapshot resident");
    assert!(matches!(
        values,
        [DynamicValue::Unbound, DynamicValue::Unbound]
    ));

    let missing_invocation = panic::catch_unwind(|| {
        RuntimeSlot::default().stamp_produced();
    });
    assert!(
        missing_invocation.is_err(),
        "only an invoked resident output can be stamped produced"
    );
}

#[test]
#[cfg(debug_assertions)]
fn debug_assertions_reject_invalid_cache_arities_and_ports() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use crate::exec::cache::runtime_slot::OutputRead;
    use crate::exec::idx::OutputAddr;

    let snapshot = OutputSnapshot::new(vec![DynamicValue::Unbound]);
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            snapshot.covers_demand(&[OutputDemand::Produce, OutputDemand::Skip]);
        }))
        .is_err(),
        "resident values and output demand require equal arity"
    );

    // Two declared outputs, one resident value: the arity check fires.
    let mut prog = ProgramBuilder::default();
    prog.node().outputs(2).add();
    let program = prog.into_program();
    let mut cache = RuntimeCache::default();
    install(
        &mut cache,
        &program,
        [resident_slot(
            Stamp::Unkeyed,
            None,
            vec![DynamicValue::Unbound],
        )],
    );
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            cache.read_output_port(
                &program,
                OutputAddr {
                    node_idx: NodeIdx::from_idx(0),
                    port_idx: 0,
                },
                OutputRead::Clone,
            );
        }))
        .is_err(),
        "resident values must match the compiled output arity"
    );
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            cache.slot_mut(NodeIdx::from_idx(0)).clear_output_port(1);
        }))
        .is_err(),
        "a released output port must be in range"
    );
}

/// A node reports all it holds and the total counts each allocation once, a whole value two slots
/// hold as well as a part two values share: with `shared` 100/10 in slots A and B, a 5/0 value in
/// A, and in C and D a value each of 1/0 and 2/0 about one part of 40/4, A holds 105/10, B 100/10,
/// C 41/4 and D 42/4, and all of them 100 + 5 + 1 + 2 + 40 = 148 and 10 + 4 = 14. C holds its
/// value twice, which is still one.
#[test]
fn measure_resident_ram_reports_each_nodes_own_and_counts_what_is_shared_once() {
    use std::fmt;

    use crate::data::data_type::custom_type::CustomTypeId;
    use crate::data::dynamic_value::CustomValue;

    #[derive(Debug)]
    struct Payload {
        own: usize,
        part: Option<Arc<usize>>,
    }
    impl fmt::Display for Payload {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "payload")
        }
    }
    impl CustomValue for Payload {
        fn custom_type_id(&self) -> CustomTypeId {
            CustomTypeId::from_u128(0x5123)
        }
        fn count_ram(&self, ram: &mut RamCounter) {
            ram.add(self.own);
            if let Some(part) = &self.part {
                ram.share(part, |part, ram| ram.add(*part));
            }
        }
    }

    let d = Digest([1u8; 32]);
    let value = |own, part: Option<&Arc<usize>>| {
        DynamicValue::from_custom(Payload {
            own,
            part: part.cloned(),
        })
    };
    let slot = |values| resident_slot(Stamp::Keyed(d), Some(d), values);
    let shared = value(100, None);
    let part = Arc::new(40);
    let twice = value(1, Some(&part));

    let mut cache = RuntimeCache::default();
    install(
        &mut cache,
        &ram_program(5),
        [
            slot(vec![
                shared.clone(),
                value(5, None),
                DynamicValue::Static(ConstValue::Int(9)),
            ]),
            slot(vec![shared]),
            slot(vec![twice.clone(), twice]),
            slot(vec![value(2, Some(&part))]),
            RuntimeSlot::default(),
        ],
    );

    let per_node = [105, 100, 41, 42, 0];
    assert_eq!(cache.measure_resident_ram(), 148);
    let capacity = cache.node_ram().capacity();
    // A second measurement counts from nothing again and refills the column in place.
    assert_eq!(cache.measure_resident_ram(), 148);
    assert_eq!(cache.node_ram().capacity(), capacity);
    assert_eq!(cache.node_ram().len(), per_node.len());
    for (idx, held) in per_node.into_iter().enumerate() {
        assert_eq!(cache.node_ram()[NodeIdx::from_idx(idx)], held, "node {idx}");
        assert_eq!(cache.held_ram(NodeIdx::from_idx(idx)), held, "node {idx}");
    }
}

/// Memory pressure drops values kept while memory allows, least recently used first and largest
/// first among those used in one run, until the dropped ones held the deficit: with `a` (100 B,
/// run 1), `b` (300 B, run 2) and `c` (50 B, run 2), a deficit of 350 drops `a`, then `b`, 400 B,
/// and keeps `c`; with `a` still read, the same deficit keeps it and drops `b`, then `c`, 350 B.
/// `d`, kept always, stays though oldest and largest, and a deficit of none drops nothing.
#[test]
fn relief_drops_the_least_recently_used_kept_values_largest_first() {
    use std::fmt;

    use crate::data::data_type::custom_type::CustomTypeId;
    use crate::data::dynamic_value::CustomValue;

    #[derive(Debug)]
    struct Payload(usize);
    impl fmt::Display for Payload {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "payload")
        }
    }
    impl CustomValue for Payload {
        fn custom_type_id(&self) -> CustomTypeId {
            CustomTypeId::from_u128(0x5124)
        }
        fn count_ram(&self, ram: &mut RamCounter) {
            ram.add(self.0);
        }
    }

    let d = Digest([2u8; 32]);
    let held = |bytes: usize, used_in: u64| {
        let mut slot = resident_slot(
            Stamp::Keyed(d),
            Some(d),
            vec![DynamicValue::Custom(Arc::new(Payload(bytes)))],
        );
        slot.mark_used(used_in);
        slot
    };
    let program = program_of([
        (CacheMode::AUTO, FuncBehavior::Pure),
        (CacheMode::AUTO, FuncBehavior::Pure),
        (CacheMode::AUTO, FuncBehavior::Pure),
        (CacheMode::ALWAYS, FuncBehavior::Pure),
    ]);
    let filled = || {
        let mut cache = RuntimeCache::default();
        install(
            &mut cache,
            &program,
            [held(100, 1), held(300, 2), held(50, 2), held(1000, 0)],
        );
        cache
    };
    let resident = |cache: &RuntimeCache| {
        (0..4)
            .map(|idx| {
                cache.slots[NodeIdx::from_idx(idx)]
                    .output_values()
                    .is_some()
            })
            .collect::<Vec<_>>()
    };
    let any = |_, _: &RuntimeSlot| true;

    let mut cache = filled();
    assert_eq!(cache.relieve(&program, 0, any), 0);
    assert_eq!(resident(&cache), [true, true, true, true]);
    assert_eq!(cache.relieve(&program, 350, any), 400);
    assert_eq!(resident(&cache), [false, false, true, true]);

    let mut cache = filled();
    assert_eq!(
        cache.relieve(&program, 350, |idx, _| idx != NodeIdx::from_idx(0)),
        350
    );
    assert_eq!(resident(&cache), [true, false, false, true]);
}
