use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use common::thread;
use scenarium::internals::calls::Calls;
use scenarium::{
    CompiledGraph, CustomTypeId, CustomValue, DynamicValue, NodeId, ProgramId, WorkerReport,
};

use crate::core::worker_outbox::WorkerOutbox;

fn installed() -> WorkerReport {
    WorkerReport::Installed {
        compiled: Arc::new(CompiledGraph::default()),
        cache_ram_bytes: 0,
    }
}

fn value(program_id: ProgramId, value: impl Into<DynamicValue>) -> WorkerReport {
    WorkerReport::Published {
        program_id,
        value: value.into(),
    }
}

/// A drain's reports in order, each in short: a value by its node and its number.
fn drained(outbox: &WorkerOutbox) -> Vec<String> {
    let mut drained = VecDeque::new();
    outbox.drain(&mut drained);
    drained
        .into_iter()
        .map(|report| match report {
            WorkerReport::Installed { .. } => "installed".to_owned(),
            WorkerReport::Cleared(_) => "cleared".to_owned(),
            WorkerReport::Evicted { .. } => "evicted".to_owned(),
            WorkerReport::Published { program_id, value } => format!(
                "{} = {}",
                program_id.node_id().as_u128(),
                value.as_i64().unwrap()
            ),
            other => panic!("{other:?}"),
        })
        .collect()
}

/// A value keeps its place among the reports, behind the program that made it. A clear takes every
/// one published before it, though the next program, opened from the same file, holds the same
/// nodes, and an eviction its own nodes' alone. Of one node's values the last stays, whatever came
/// between, a program installed among it.
#[test]
fn a_report_that_takes_pictures_takes_the_values_published_before_it() {
    let [a, b] = [1, 2].map(|id| ProgramId::from(NodeId::from_u128(id)));
    let evicted = || WorkerReport::Evicted {
        program_ids: vec![a],
        cache_ram_bytes: 0,
    };
    let cleared = || WorkerReport::Cleared(1);
    let cases = [
        (
            vec![installed(), value(a, 1_i64), cleared()],
            "installed, cleared",
        ),
        (
            vec![value(a, 1_i64), cleared(), value(a, 2_i64)],
            "cleared, 1 = 2",
        ),
        (
            vec![value(a, 1_i64), value(b, 2_i64), evicted()],
            "2 = 2, evicted",
        ),
        (
            vec![value(a, 3_i64), installed(), value(a, 4_i64)],
            "installed, 1 = 4",
        ),
        (
            vec![value(a, 3_i64), value(b, 2_i64), value(a, 4_i64)],
            "2 = 2, 1 = 4",
        ),
    ];
    let outbox = WorkerOutbox::default();
    for (posted, kept) in cases {
        for report in posted {
            outbox.post(report);
        }
        assert_eq!(drained(&outbox).join(", "), kept);
        assert!(drained(&outbox).is_empty(), "a drain leaves nothing");
    }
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
        outbox.post(value(node, DynamicValue::from_custom(probe)));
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
