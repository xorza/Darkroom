use std::fmt;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use common::thread;
use scenarium::internals::calls::Calls;
use scenarium::{
    CompiledGraph, CustomTypeId, CustomValue, DynamicValue, ExecError, NodeId, ProgramId,
    WorkerError, WorkerReport,
};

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

/// A value goes with the report that takes its picture, so one drain or two leave the same: a clear
/// takes every one published before it, though the next program, opened from the same file, holds
/// the same nodes, a run that failed likewise, and an eviction its own nodes' alone. One published
/// after any of them stays, the last of its node.
#[test]
fn a_report_that_takes_pictures_takes_the_values_published_before_it() {
    let [a, b] = [1, 2].map(|id| ProgramId::from(NodeId::from_u128(id)));
    let outbox = WorkerOutbox::default();
    outbox.post(installed());
    outbox.publish(a, DynamicValue::from(1_i64));
    outbox.post(WorkerReport::Cleared(1));
    outbox.post(installed());
    assert_eq!(published(&outbox), []);

    outbox.publish(a, DynamicValue::from(1_i64));
    outbox.post(WorkerReport::Error(WorkerError::Exec {
        error: ExecError::NodeSeedNotFound { program_id: b },
    }));
    outbox.publish(b, DynamicValue::from(2_i64));
    assert_eq!(published(&outbox), [(b, Some(2))]);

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

/// A value the outbox lets go is dropped once its lock is free: replaced by the next one of its
/// node, evicted or cleared, it finds another thread able to post while it is dropped.
#[test]
fn a_value_is_let_go_outside_the_lock() {
    #[derive(Debug)]
    struct Probe {
        outbox: Arc<WorkerOutbox>,
        posted: Calls,
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            let outbox = Arc::clone(&self.outbox);
            let (post, done) = mpsc::channel();
            thread::spawn("outbox-probe", move || {
                outbox.post(WorkerReport::Fence(0));
                post.send(()).ok();
            });
            if done.recv_timeout(Duration::from_secs(1)).is_ok() {
                self.posted.bump();
            }
        }
    }

    impl fmt::Display for Probe {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("probe")
        }
    }

    impl CustomValue for Probe {
        fn custom_type_id(&self) -> CustomTypeId {
            CustomTypeId::literal("2f123ee6-e227-4a37-b5c7-c5682eeeb301")
        }
    }

    let outbox = Arc::new(WorkerOutbox::default());
    let posted = Calls::default();
    let node = ProgramId::from(NodeId::from_u128(1));
    let publish = || {
        let probe = Probe {
            outbox: Arc::clone(&outbox),
            posted: posted.clone(),
        };
        outbox.publish(node, DynamicValue::from_custom(probe));
    };
    publish();
    publish();
    assert_eq!(posted.count(), 1, "the replaced one");
    outbox.post(WorkerReport::Evicted {
        program_ids: vec![node],
        cache_ram_bytes: 0,
    });
    assert_eq!(posted.count(), 2, "the evicted one");
    publish();
    outbox.post(WorkerReport::Cleared(1));
    assert_eq!(posted.count(), 3, "the cleared one");
}
