use super::*;

use tokio::sync::oneshot;

use crate::identity::{FuncId, NodeId};

use crate::exec::compile::Compiler;
use crate::graph::graph_set::GraphSet;
use crate::library::Library;

fn batch_intent(msgs: impl IntoIterator<Item = WorkerMessage>) -> BatchIntent {
    let mut intent = BatchIntent::default();
    for msg in msgs {
        intent.push(msg);
    }
    intent
}

/// A trivially-valid `Update` payload; the program's content is irrelevant to batch reduction.
fn empty_compiled() -> Arc<CompiledGraph> {
    Compiler::default()
        .compile(&GraphSet::default(), &Library::default(), &[])
        .into()
}

#[test]
fn batch_intent_accumulates_simple_flags() {
    let (reply_ack, _ack_rx) = oneshot::channel();
    let program_id = ProgramId::from(NodeId::from_u128(1));
    let event = ProgramEvent {
        program_id: ProgramId::from(NodeId::unique()),
        event_idx: 0,
    };

    let mut intent = batch_intent([
        WorkerMessage::Clear(1),
        WorkerMessage::Clear(2),
        WorkerMessage::StartEventLoop,
        WorkerMessage::EvictCache {
            program_ids: vec![program_id],
        },
        WorkerMessage::FlushCache {
            program_ids: vec![program_id],
        },
        WorkerMessage::RunSinks,
        WorkerMessage::FireEvents {
            events: vec![event],
        },
        WorkerMessage::RunNodes {
            program_ids: vec![program_id],
        },
        WorkerMessage::RunNodes {
            program_ids: vec![program_id],
        },
        WorkerMessage::RefreshNodes {
            program_ids: vec![program_id, program_id],
        },
        WorkerMessage::Fence(3),
        WorkerMessage::Fence(4),
        WorkerMessage::Sync { reply: reply_ack },
    ]);

    assert_eq!(intent.cleared, Some(2));
    assert!(matches!(intent.loop_request, Some(LoopCommand::Start)));
    assert!(intent.seeds.sinks);
    assert_eq!(intent.seeds.events, [event]);
    assert_eq!(
        intent.seeds.program_ids,
        [program_id],
        "duplicate node seeds union to one"
    );
    assert_eq!(intent.refresh, [program_id]);
    assert_eq!(intent.evict_cache, [program_id]);
    assert_eq!(intent.flush_cache, [program_id]);
    assert_eq!(intent.fence, Some(4), "the last fence is answered");
    assert_eq!(intent.syncs.len(), 1);
    assert!(!intent.is_empty());

    let event_capacity = intent.seeds.events.capacity();
    let node_capacity = intent.seeds.program_ids.capacity();
    let eviction_capacity = intent.evict_cache.capacity();
    let flush_capacity = intent.flush_cache.capacity();
    let sync_capacity = intent.syncs.capacity();

    intent.clear();
    assert!(intent.is_empty(), "a cleared batch asks for nothing");
    intent.push(WorkerMessage::StopEventLoop);
    assert!(!intent.is_empty(), "a loop command alone is work");

    assert_eq!(intent.cleared, None);
    assert!(matches!(intent.loop_request, Some(LoopCommand::Stop)));
    assert!(!intent.seeds.sinks);
    assert!(!intent.seeds.event_sources);
    assert!(intent.seeds.events.is_empty());
    assert!(intent.seeds.program_ids.is_empty());
    assert!(intent.refresh.is_empty());
    assert!(intent.evict_cache.is_empty());
    assert!(intent.flush_cache.is_empty());
    assert!(intent.syncs.is_empty());
    assert_eq!(intent.seeds.events.capacity(), event_capacity);
    assert_eq!(intent.seeds.program_ids.capacity(), node_capacity);
    assert_eq!(intent.evict_cache.capacity(), eviction_capacity);
    assert_eq!(intent.flush_cache.capacity(), flush_capacity);
    assert_eq!(intent.syncs.capacity(), sync_capacity);
}

#[test]
fn batch_intent_deduplicates_events() {
    let program_id = ProgramId::from(NodeId::unique());
    let event = ProgramEvent {
        program_id,
        event_idx: 0,
    };

    let mut intent = batch_intent([
        WorkerMessage::FireEvents {
            events: vec![event],
        },
        WorkerMessage::FireEvents {
            events: vec![event],
        },
        WorkerMessage::FireEvents {
            events: vec![event, event],
        },
    ]);
    intent.push_event(event);

    assert_eq!(
        intent.seeds.events.len(),
        1,
        "duplicate events must collapse to one"
    );
}

/// The two cache commands accumulate the same way, unique and in the order first named, into
/// separate sets.
#[test]
fn batch_intent_accumulates_unique_cache_nodes_in_order() {
    let first = ProgramId::from(NodeId::from_u128(1));
    let second = ProgramId::from(NodeId::from_u128(2));
    let third = ProgramId::from(NodeId::from_u128(3));
    let intent = batch_intent([
        WorkerMessage::EvictCache {
            program_ids: vec![first, second],
        },
        WorkerMessage::EvictCache {
            program_ids: vec![second, first],
        },
        WorkerMessage::FlushCache {
            program_ids: vec![third, first],
        },
        WorkerMessage::FlushCache {
            program_ids: vec![first],
        },
    ]);

    assert_eq!(
        intent.evict_cache.into_iter().collect::<Vec<_>>(),
        vec![first, second]
    );
    assert_eq!(
        intent.flush_cache.into_iter().collect::<Vec<_>>(),
        vec![third, first]
    );
}

/// A node seed or a refresh named before a graph op survives only if the program the op leaves holds
/// it; one named after the op is kept as named, so an absent one still fails the run.
#[test]
fn batch_intent_graph_op_drops_node_seeds_its_program_lacks() {
    let kept = ProgramId::from(NodeId::from_u128(1));
    let deleted = ProgramId::from(NodeId::from_u128(2));
    let after = ProgramId::from(NodeId::from_u128(3));
    let func = FuncId::from_u128(1);
    let both = Arc::new(CompiledGraph::bare([(kept, func), (deleted, func)]));
    let without_deleted = Arc::new(CompiledGraph::bare([(kept, func)]));
    let update = |compiled: &Arc<CompiledGraph>| WorkerMessage::Update {
        compiled: Arc::clone(compiled),
    };
    let run = |program_id| WorkerMessage::RunNodes {
        program_ids: vec![program_id],
    };

    let refresh = |program_id| WorkerMessage::RefreshNodes {
        program_ids: vec![program_id],
    };

    // `deleted` was named against `both`; `without_deleted` replaced it.
    let intent = batch_intent([
        update(&both),
        run(kept),
        run(deleted),
        refresh(kept),
        refresh(deleted),
        update(&without_deleted),
        run(after),
        refresh(after),
    ]);
    assert_eq!(intent.seeds.program_ids, [kept, after]);
    assert_eq!(intent.refresh, [kept, after]);

    let intent = batch_intent([
        update(&both),
        run(kept),
        refresh(kept),
        WorkerMessage::RunSinks,
        WorkerMessage::Clear(1),
        update(&both),
    ]);
    assert!(
        intent.seeds.is_empty() && intent.refresh.is_empty(),
        "a Clear voids every seed before it, even one the next program holds"
    );
}

/// A clear voids every event fired before it; an `Update` keeps them for the install to judge.
#[test]
fn batch_intent_clear_voids_the_events_fired_before_it() {
    let event = |event_idx| ProgramEvent {
        program_id: ProgramId::from(NodeId::from_u128(1)),
        event_idx,
    };
    let fire = |event_idx| WorkerMessage::FireEvents {
        events: vec![event(event_idx)],
    };
    let update = || WorkerMessage::Update {
        compiled: empty_compiled(),
    };

    assert_eq!(batch_intent([fire(0), update()]).seeds.events, [event(0)]);
    assert_eq!(
        batch_intent([fire(0), WorkerMessage::Clear(1)])
            .seeds
            .events,
        []
    );
    assert_eq!(
        batch_intent([fire(0), WorkerMessage::Clear(1), update(), fire(1)])
            .seeds
            .events,
        [event(1)]
    );
}

/// A cancel voids every run a batch asks for, sinks, event sources, fired events, node seeds and
/// refreshes, and keeps everything that is no run.
#[test]
fn batch_intent_void_runs_keeps_what_is_no_run() {
    let program_id = ProgramId::from(NodeId::from_u128(1));
    let mut intent = batch_intent([
        WorkerMessage::Clear(1),
        WorkerMessage::RunSinks,
        WorkerMessage::RunNodes {
            program_ids: vec![program_id],
        },
        WorkerMessage::FireEvents {
            events: vec![ProgramEvent {
                program_id,
                event_idx: 0,
            }],
        },
        WorkerMessage::StartEventLoop,
        WorkerMessage::SetRamHeadroom(7),
        WorkerMessage::HoldValues {
            program_ids: vec![],
        },
        WorkerMessage::EvictCache {
            program_ids: vec![program_id],
        },
    ]);
    intent.seeds.event_sources = true;
    intent.refresh.push(program_id);

    intent.void_runs();
    assert!(intent.seeds.is_empty());
    assert!(intent.refresh.is_empty());
    assert_eq!(intent.cleared, Some(1));
    assert!(matches!(intent.loop_request, Some(LoopCommand::Start)));
    assert_eq!(intent.ram_headroom, Some(7));
    assert_eq!(intent.hold, Some(vec![]));
    assert_eq!(intent.evict_cache, [program_id]);
}

/// Each slot keeps the last message that wrote it — a graph op by identity,
/// so a burst of edits installs the newest program, a loop request, and a headroom.
#[test]
fn batch_intent_last_write_wins_per_slot() {
    let first = empty_compiled();
    let second = empty_compiled();
    let update = |compiled: &Arc<CompiledGraph>| WorkerMessage::Update {
        compiled: Arc::clone(compiled),
    };
    let state = |msgs: Vec<WorkerMessage>| {
        let intent = batch_intent(msgs);
        (intent.cleared, intent.install.as_ref().map(Arc::as_ptr))
    };
    let clear = || WorkerMessage::Clear(1);
    let [one, two] = [&first, &second].map(|compiled| Some(Arc::as_ptr(compiled)));
    assert_eq!(state(vec![update(&first), update(&second)]), (None, two));
    // A clear is a fact of its own, which an install after it does not hide.
    assert_eq!(state(vec![clear(), update(&first)]), (Some(1), one));
    assert_eq!(state(vec![update(&first), clear()]), (Some(1), None));

    let intent = batch_intent([WorkerMessage::StartEventLoop, WorkerMessage::StopEventLoop]);
    assert!(matches!(intent.loop_request, Some(LoopCommand::Stop)));
    let intent = batch_intent([WorkerMessage::StopEventLoop, WorkerMessage::StartEventLoop]);
    assert!(matches!(intent.loop_request, Some(LoopCommand::Start)));

    let mut intent = batch_intent([
        WorkerMessage::SetRamHeadroom(1),
        WorkerMessage::SetRamHeadroom(2),
    ]);
    assert_eq!(intent.ram_headroom, Some(2), "a headroom then a headroom");
    assert!(!intent.is_empty(), "a headroom is work");
    intent.clear();
    assert!(intent.is_empty(), "a cleared batch forgets it");
}

/// A clear stops the loop of the program it drops, whatever start came before it and also where an
/// install follows; a start after it is the next program's.
#[test]
fn batch_intent_clear_stops_the_loop_started_before_it() {
    let update = || WorkerMessage::Update {
        compiled: empty_compiled(),
    };
    let start = || WorkerMessage::StartEventLoop;
    for (msgs, starts) in [
        (vec![WorkerMessage::Clear(1), update()], false),
        (vec![WorkerMessage::Clear(1), update(), start()], true),
        (vec![start(), WorkerMessage::Clear(1), update()], false),
    ] {
        let request = batch_intent(msgs).loop_request;
        assert_eq!(matches!(request, Some(LoopCommand::Start)), starts);
        assert_eq!(matches!(request, Some(LoopCommand::Stop)), !starts);
    }
}

/// A cancel takes a run back and leaves its fence, which the worker still owes an answer.
#[test]
fn a_cancel_leaves_the_fence() {
    let mut intent = batch_intent([WorkerMessage::RunSinks, WorkerMessage::Fence(1)]);
    intent.void_runs();
    assert!(intent.seeds.is_empty());
    assert_eq!(intent.fence, Some(1));
    assert!(!intent.is_empty());
    intent.clear();
    assert!(intent.is_empty());
}
