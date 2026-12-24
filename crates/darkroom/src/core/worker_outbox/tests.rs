use std::sync::Arc;

use scenarium::{CompiledGraph, DynamicValue, NodeId, ProgramId, WorkerReport};

use crate::core::worker_outbox::{Drained, WorkerOutbox};

fn installed() -> WorkerReport {
    WorkerReport::Installed {
        compiled: Arc::new(CompiledGraph::default()),
        cache_ram_bytes: 0,
    }
}

/// The last drain's values as numbers, by the node that published each, in id order.
fn published(outbox: &WorkerOutbox) -> Vec<(ProgramId, Option<i64>)> {
    let mut drained = Drained::default();
    outbox.drain(&mut drained);
    let mut published: Vec<_> = drained
        .published
        .iter()
        .map(|(&program_id, value)| (program_id, value.as_i64()))
        .collect();
    published.sort_unstable();
    published
}

/// A value goes with what the worker let go: a clear takes every one published before it, though
/// the next program, opened from the same file, holds the same nodes, and an eviction its own
/// nodes' alone. One published after either stays, the last of its node.
#[test]
fn a_clear_and_an_eviction_take_the_values_published_before_them() {
    let [a, b] = [1, 2].map(|id| ProgramId::from(NodeId::from_u128(id)));
    let outbox = WorkerOutbox::default();
    outbox.post(installed());
    outbox.publish(a, DynamicValue::from(1_i64));
    outbox.post(WorkerReport::Cleared);
    outbox.post(installed());
    assert_eq!(published(&outbox), []);

    outbox.publish(a, DynamicValue::from(1_i64));
    outbox.publish(b, DynamicValue::from(2_i64));
    outbox.post(WorkerReport::Evicted {
        program_ids: vec![a],
        cache_ram_bytes: 0,
    });
    assert_eq!(published(&outbox), [(b, Some(2))]);

    for value in [3_i64, 4] {
        outbox.publish(a, DynamicValue::from(value));
    }
    assert_eq!(published(&outbox), [(a, Some(4))]);
    assert_eq!(published(&outbox), [], "a drain leaves nothing");
}
