use super::*;

use crate::identity::program_id::ProgramId;

use crate::decl::func::func_lambda::internals;
use crate::exec::error::RunError;
use crate::exec::report::node_status::NodeExecStatus;
use crate::identity::{NodeId, PortId};
use crate::runtime::log_entry::LogLevel;

/// Publishing is a move, not a reduction: the rows reach the host in the order and shape the run
/// gave them, plus the whole-run header.
#[test]
fn a_summary_publishes_the_runs_rows_verbatim() {
    let executed = ProgramId::from(NodeId::unique());
    let missing = ProgramId::from(NodeId::unique());
    let failed = ProgramId::from(NodeId::unique());
    let resident = ProgramId::from(NodeId::unique());
    // Built twice, once to publish and once to compare: a row is no `Clone`, as it owns its error.
    let rows = || {
        vec![
            NodeStatus {
                program_id: executed,
                status: Some(NodeExecStatus::Executed { elapsed_secs: 0.5 }),
                ram_bytes: 3,
            },
            NodeStatus {
                program_id: missing,
                status: Some(NodeExecStatus::MissingInputs {
                    ports: [1, 3].map(PortId::new).to_vec(),
                }),
                ram_bytes: 0,
            },
            NodeStatus {
                program_id: failed,
                status: Some(NodeExecStatus::Errored {
                    error: RunError::Invoke(internals::failure("failed")),
                }),
                ram_bytes: 0,
            },
            NodeStatus {
                program_id: resident,
                status: None,
                ram_bytes: 5,
            },
        ]
    };
    let mut outcome = ExecOutcome {
        nodes: rows(),
        executed_node_count: 2,
        logs: vec![LogEntry {
            program_id: executed,
            level: LogLevel::Warn,
            message: "warning".into(),
        }],
        cancelled: true,
        cache_ram_bytes: 13,
        ..ExecOutcome::default()
    };
    let looping = WorkerActivity {
        run: None,
        event_loop: true,
    };
    let summary = RunSummaryPublisher::default().publish(RunKind::Asked, looping, &mut outcome);

    assert_eq!(summary.kind, RunKind::Asked);
    assert_eq!(summary.activity, looping);
    assert_eq!((summary.executed_node_count, summary.cancelled), (2, true));
    assert_eq!(summary.cache_ram_bytes, 13);
    assert_eq!(summary.logs.len(), 1);
    assert_eq!(summary.logs[0].message, "warning");

    let rows = rows();
    assert_eq!(summary.nodes.len(), rows.len());
    for (published, produced) in summary.nodes.iter().zip(&rows) {
        assert_eq!(published.program_id, produced.program_id);
        assert_eq!(published.ram_bytes, produced.ram_bytes);
        match (&published.status, &produced.status) {
            (
                Some(NodeExecStatus::Executed { elapsed_secs: a }),
                Some(NodeExecStatus::Executed { elapsed_secs: b }),
            ) => assert_eq!(a, b),
            (
                Some(NodeExecStatus::MissingInputs { ports: a }),
                Some(NodeExecStatus::MissingInputs { ports: b }),
            ) => assert_eq!(a, b, "the exact unfed ports survive publication"),
            (
                Some(NodeExecStatus::Errored { error: a }),
                Some(NodeExecStatus::Errored { error: b }),
            ) => assert_eq!(a.to_string(), b.to_string()),
            (None, None) => {}
            (published, produced) => panic!("row changed shape: {produced:?} → {published:?}"),
        }
    }
    assert!(
        outcome.nodes.is_empty() && outcome.logs.is_empty(),
        "the rows moved out of the outcome rather than being copied"
    );
}

/// A summary the host dropped hands its allocation to the next run; one still held is never written
/// into, so the next run publishes into a fresh one.
#[test]
fn a_dropped_summary_is_reused_and_a_held_one_is_left_alone() {
    let row = || NodeStatus {
        program_id: ProgramId::from(NodeId::unique()),
        status: Some(NodeExecStatus::Cached),
        ram_bytes: 0,
    };
    let mut publisher = RunSummaryPublisher::default();
    let mut outcome = ExecOutcome::default();

    outcome.nodes.push(row());
    let first = publisher.publish(RunKind::Unasked, WorkerActivity::default(), &mut outcome);
    let allocation = Arc::as_ptr(&first);
    drop(first);
    outcome.nodes.push(row());
    let second = publisher.publish(RunKind::Unasked, WorkerActivity::default(), &mut outcome);
    assert_eq!(Arc::as_ptr(&second), allocation);

    outcome.nodes.extend([row(), row()]);
    let third = publisher.publish(RunKind::Unasked, WorkerActivity::default(), &mut outcome);
    assert!(!Arc::ptr_eq(&second, &third));
    assert_eq!((second.nodes.len(), third.nodes.len()), (1, 2));
}
