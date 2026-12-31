use super::*;

use std::collections::BTreeSet;
use std::io;
use std::time::Duration;

use scenarium::InvokeError;
use scenarium::LogEntry;
use scenarium::NodeId;
use scenarium::NodeStatus;
use scenarium::RunKind;

use crate::core::status_log::Severity;
use crate::core::wake;
use crate::core::worker_outbox::WorkerOutbox;
use crate::gui::state::preview_store::StoredContent;

/// The func every node of a [`bare`] program runs.
const FUNC: FuncId = FuncId::from_u128(1);

impl RunState {
    fn status(&self, id: ProgramId) -> ExecStatus {
        self.node(id, FUNC)
            .map_or(ExecStatus::None, |node| node.status().clone())
    }

    fn ram_bytes(&self, id: ProgramId) -> usize {
        self.node(id, FUNC).map_or_default(NodeRunState::ram_bytes)
    }

    fn logs(&self, id: ProgramId) -> &[NodeLog] {
        self.node(id, FUNC).map_or(&[], NodeRunState::logs)
    }

    /// The row of `id`, to write what a run left there.
    fn row(&mut self, id: ProgramId) -> &mut NodeRunState {
        self.nodes
            .entry(id)
            .or_insert_with(|| NodeRunState::new(FUNC))
    }

    /// The fold of the instance at `path`, whatever the document holds there.
    fn folded(&self, path: InstancePath) -> Option<&InstanceRunState> {
        self.instances.get(&path)
    }
}

const fn running_as(kind: RunKind) -> WorkerActivity {
    WorkerActivity {
        run: Some(kind),
        event_loop: false,
    }
}

fn bare(nodes: impl IntoIterator<Item = ProgramId>) -> CompiledGraph {
    CompiledGraph::bare(nodes.into_iter().map(|id| (id, FUNC)))
}

fn node_id(n: u128) -> ProgramId {
    ProgramId::from(NodeId::from_u128(n))
}

fn completed_status(executed: &[(ProgramId, f64)], errored: &[ProgramId]) -> WorkerReport {
    let mut nodes = executed
        .iter()
        .map(|&(node_id, elapsed_secs)| NodeStatus {
            program_id: node_id,
            status: Some(NodeExecStatus::Executed { elapsed_secs }),
            ram_bytes: 0,
        })
        .collect::<Vec<_>>();
    nodes.extend(errored.iter().map(|&node_id| NodeStatus {
        program_id: node_id,
        status: Some(NodeExecStatus::Errored {
            error: RunError::Invoke(InvokeError::external(io::Error::other("test error"))),
        }),
        ram_bytes: 0,
    }));
    WorkerReport::Completed(Arc::new(RunSummary {
        executed_node_count: executed.len(),
        nodes,
        ..RunSummary::default()
    }))
}

fn drained(outbox: &WorkerOutbox) -> Vec<WorkerReport> {
    let mut drained = Drained::default();
    outbox.drain(&mut drained);
    drained.reports.into()
}

fn run_state(nodes: impl IntoIterator<Item = ProgramId>) -> RunState {
    RunState {
        compiled: Some(Arc::new(bare(nodes))),
        ..RunState::new(wake::internals::noop())
    }
}

/// An eviction the worker reports drops what the evicted nodes show and takes its measured total: a
/// node it did not reach keeps its RAM figure and its preview, because its value is still cached.
#[test]
fn an_eviction_drops_the_evicted_nodes_and_keeps_everything_else() {
    let evicted_node = node_id(1);
    let remaining_node = node_id(2);
    let mut state = run_state([evicted_node, remaining_node]);
    state.row(evicted_node).status = ExecStatus::Cached;
    state.row(evicted_node).ram_bytes = 11;
    state.row(remaining_node).logs.push(NodeLog {
        level: LogLevel::Info,
        message: "kept".into(),
    });
    state.row(remaining_node).ram_bytes = 13;
    state.cache_ram_bytes = 24;
    state
        .previews
        .seed(evicted_node, StoredContent::Text("shown".into()));
    state
        .previews
        .seed(remaining_node, StoredContent::Text("kept".into()));

    state.apply_report(
        WorkerReport::Evicted {
            program_ids: vec![evicted_node],
            cache_ram_bytes: 12,
        },
        &mut StatusLog::default(),
    );

    assert_eq!(state.cache_ram_bytes, 12, "what the worker measured");
    assert_eq!(state.ram_bytes(evicted_node), 0);
    assert_eq!(
        state.ram_bytes(remaining_node),
        13,
        "a node outside the cone still holds its value"
    );
    assert_eq!(state.status(evicted_node), ExecStatus::Cached);
    assert_eq!(state.nodes[&remaining_node].logs[0].message, "kept");
    assert!(
        state.previews.get(evicted_node).is_none(),
        "an evicted preview can no longer be re-derived without another run"
    );
    assert!(
        matches!(
            state.previews.get(remaining_node),
            Some(StoredContent::Text(text)) if text == "kept"
        ),
        "a preview outside the cone is still backed by a cached value"
    );
}

/// `clear` drops everything derived from the open document and keeps everything describing the
/// *worker*. Node ids are persisted, so keeping the document half would reattach old statuses and
/// previews to a reopened document; dropping the worker half would turn an in-flight run's next
/// report, resolved through `compiled`, into a panic.
#[test]
fn clear_drops_the_document_half_and_keeps_the_worker_half() {
    let node = node_id(1);
    let mut state = run_state([node]);
    let compiled = state.compiled.clone().expect("the fixture installs one");
    state.row(node).status = ExecStatus::Executed(1.5);
    state.row(node).logs.push(NodeLog {
        level: LogLevel::Info,
        message: "from the old document".into(),
    });
    state
        .previews
        .seed(node, StoredContent::Text("stale".into()));
    state.cache_ram_bytes = 24;
    state.activity = running_as(RunKind::Asked);

    state.clear();

    // The document half: nothing survives to reattach to a reopened file.
    assert_eq!(state.status(node), ExecStatus::None);
    assert!(state.logs(node).is_empty());
    assert!(state.previews.is_empty());

    // The worker half: the acknowledged program still resolves later reports, the run is still in
    // flight, and the cache still holds what it holds.
    assert!(
        state
            .compiled
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(c, &compiled)),
        "the acknowledged program is untouched"
    );
    assert_eq!(
        state.activity,
        running_as(RunKind::Asked),
        "the run is still in flight"
    );
    assert_eq!(state.cache_ram_bytes, 24);

    state.apply_report(
        WorkerReport::Progress {
            program_id: node,
            phase: RunPhase::Succeeded { elapsed_secs: 0.5 },
        },
        &mut StatusLog::default(),
    );
    assert_eq!(state.status(node), ExecStatus::Executed(0.5));
}

/// The cache readout follows the worker's own measurements and nothing else: an install carries the
/// resident set left after reconciling, and a clear means the cache is gone.
#[test]
fn install_and_clear_reports_carry_the_cache_reading() {
    let node = node_id(1);
    let mut state = run_state([node]);
    let mut log = StatusLog::default();
    state.cache_ram_bytes = 24;
    state.row(node).status = ExecStatus::Cached;
    state
        .previews
        .seed(node, StoredContent::Text("stale".into()));

    // An install that dropped every cached node reports an empty cache, and the readout follows.
    let replacement = Arc::new(bare([node_id(2)]));
    state.apply_report(
        WorkerReport::Installed {
            compiled: Arc::clone(&replacement),
            cache_ram_bytes: 0,
        },
        &mut log,
    );
    assert_eq!(state.cache_ram_bytes, 0);
    assert!(
        state
            .compiled
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(c, &replacement)),
        "the acknowledged program is the one just installed"
    );
    assert_eq!(
        state.status(node),
        ExecStatus::Cached,
        "an install is not a run: it corrects the cache figure and nothing else"
    );

    state.apply_report(
        WorkerReport::Installed {
            compiled: replacement,
            cache_ram_bytes: 7,
        },
        &mut log,
    );
    assert_eq!(state.cache_ram_bytes, 7);

    // A cleared worker holds no program and no cache, and the document half goes with them.
    state.apply_report(WorkerReport::Cleared, &mut log);
    assert_eq!(state.cache_ram_bytes, 0);
    assert!(state.compiled.is_none());
    assert_eq!(state.status(node), ExecStatus::None);
    assert!(state.previews.is_empty());
}

fn running(since: Instant) -> ExecStatus {
    ExecStatus::Running { since, step: None }
}

/// Progress marks a node running, then executed or errored as its lambda finishes, and the
/// worker's activity follows its own reports.
#[test]
fn progress_marks_the_attributed_node_running_then_finished() {
    let (succeeds, fails) = (node_id(1), node_id(2));
    let mut rs = run_state([succeeds, fails]);
    let mut log = StatusLog::default();
    let mut progress = |rs: &mut RunState, node_id, phase| {
        rs.apply_report(
            WorkerReport::Progress {
                program_id: node_id,
                phase,
            },
            &mut log,
        );
    };

    rs.apply_report(
        WorkerReport::Activity(running_as(RunKind::Asked)),
        &mut StatusLog::default(),
    );
    assert_eq!(rs.activity, running_as(RunKind::Asked));
    let at = Instant::now();
    progress(&mut rs, succeeds, RunPhase::Started { at });
    assert_eq!(rs.status(succeeds), running(at));
    progress(&mut rs, succeeds, RunPhase::Succeeded { elapsed_secs: 0.5 });
    assert_eq!(rs.status(succeeds), ExecStatus::Executed(0.5));

    progress(&mut rs, fails, RunPhase::Started { at });
    progress(&mut rs, fails, RunPhase::Failed { elapsed_secs: 0.25 });
    assert_eq!(
        rs.status(fails),
        ExecStatus::Errored(None),
        "progress reports the failure before its message"
    );

    assert_eq!(rs.status(node_id(99)), ExecStatus::None);
}

/// The `done`th of three steps of `node`.
fn working(node: ProgramId, done: usize) -> WorkerReport {
    WorkerReport::Progress {
        program_id: node,
        phase: RunPhase::Working(step(done)),
    }
}

const fn step(done: usize) -> NodeStep {
    NodeStep {
        label: "Registering",
        done,
        total: 3,
    }
}

/// A step shows on a running node, and on the instance around it, and leaves its start alone. One
/// that comes with no start before it, after the finish, after the run, of a node the installed
/// program does not hold, or once no program is installed changes nothing.
#[test]
fn a_step_changes_a_running_node_alone() {
    let instance = NodeId::from_u128(7);
    let inside = ProgramId::new(&[instance, NodeId::from_u128(1)]);
    let idle = node_id(2);
    let mut rs = run_state([inside, idle]);
    let mut log = StatusLog::default();
    let mut apply = |rs: &mut RunState, report| {
        rs.apply_reports([report], &mut log);
    };
    let phase = |phase| WorkerReport::Progress {
        program_id: inside,
        phase,
    };

    apply(&mut rs, working(idle, 1));
    assert_eq!(rs.status(idle), ExecStatus::None);

    let since = Instant::now();
    apply(&mut rs, phase(RunPhase::Started { at: since }));
    assert_eq!(rs.status(inside), running(since));
    for done in [1, 2] {
        apply(&mut rs, working(inside, done));
        let expected = ExecStatus::Running {
            since,
            step: Some(step(done)),
        };
        assert_eq!(rs.status(inside), expected);
        let around = rs.folded(InstancePath::new(&[instance])).unwrap();
        assert_eq!(*around.status(), expected);
    }

    apply(&mut rs, installed(&[idle]));
    apply(&mut rs, working(inside, 3));
    assert_eq!(
        rs.status(inside),
        ExecStatus::Running {
            since,
            step: Some(step(2))
        },
        "the program does not hold the node"
    );

    apply(&mut rs, installed(&[inside, idle]));
    apply(&mut rs, phase(RunPhase::Succeeded { elapsed_secs: 0.5 }));
    apply(&mut rs, working(inside, 3));
    assert_eq!(rs.status(inside), ExecStatus::Executed(0.5));

    apply(&mut rs, completed_status(&[], &[]));
    apply(&mut rs, working(inside, 3));
    assert_eq!(rs.status(inside), ExecStatus::None);

    apply(&mut rs, WorkerReport::Cleared);
    apply(&mut rs, working(inside, 3));
    assert_eq!(rs.status(inside), ExecStatus::None);
}

/// The outbox holds the last step of each node, in its place after the node's start, and keeps
/// the start itself.
#[test]
fn a_step_supersedes_the_step_before_it_of_its_node() {
    let [a, b] = [1, 2].map(node_id);
    let outbox = WorkerOutbox::default();
    outbox.post(WorkerReport::Progress {
        program_id: a,
        phase: RunPhase::Started { at: Instant::now() },
    });
    outbox.post(working(b, 1));
    for done in [1, 2, 3] {
        outbox.post(working(a, done));
    }
    let kept = drained(&outbox);
    let kept: Vec<_> = kept
        .into_iter()
        .map(|report| match report {
            WorkerReport::Progress { program_id, phase } => (
                program_id,
                match phase {
                    RunPhase::Working(step) => Some(step),
                    _ => None,
                },
            ),
            other => panic!("only progress was posted: {other:?}"),
        })
        .collect();
    assert_eq!(kept, [(a, None), (b, Some(step(1))), (a, Some(step(3)))]);
}

/// The completed snapshot is the authority: it clears the previous run before writing, so a node
/// the new run does not report loses its old status, and one it reports carries its detail inside
/// the status.
#[test]
fn completed_snapshot_replaces_the_previous_run() {
    let executed = node_id(1);
    let errored = node_id(2);
    let mut rs = run_state([executed, errored]);

    let mut log = StatusLog::default();
    rs.apply_report(
        completed_status(&[(node_id(1), 1.0), (node_id(2), 0.25)], &[]),
        &mut log,
    );
    assert_eq!(rs.status(executed), ExecStatus::Executed(1.0));
    assert_eq!(rs.status(errored), ExecStatus::Executed(0.25));

    // Second run: only `errored` is reported, and it failed.
    rs.apply_report(completed_status(&[], &[node_id(2)]), &mut log);
    // The failure message rides along with the status.
    assert_eq!(
        rs.status(errored),
        ExecStatus::Errored(Some("test error".to_owned()))
    );
    assert_eq!(
        rs.status(executed),
        ExecStatus::None,
        "the previous run's verdict does not survive a snapshot that omits the node"
    );

    // A live re-run succeeds before any snapshot: the message goes with the status it belonged to.
    rs.apply_report(
        WorkerReport::Progress {
            program_id: errored,
            phase: RunPhase::Succeeded { elapsed_secs: 0.5 },
        },
        &mut log,
    );
    assert_eq!(rs.status(errored), ExecStatus::Executed(0.5));

    // Third run: `executed` went unfed on its second input.
    rs.apply_report(
        WorkerReport::Completed(Arc::new(RunSummary {
            nodes: vec![NodeStatus {
                program_id: executed,
                status: Some(NodeExecStatus::MissingInputs {
                    ports: vec![PortId::new(2)],
                }),
                ram_bytes: 0,
            }],
            ..RunSummary::default()
        })),
        &mut log,
    );
    assert_eq!(
        rs.status(executed),
        ExecStatus::MissingInputs(vec![PortId::new(2)])
    );
    assert_eq!(rs.status(errored), ExecStatus::None);

    // Fourth run: a log line goes to the node it names, and a node with no status keeps an entry
    // only for the RAM it holds.
    let holding = node_id(3);
    let idle = node_id(4);
    let mut rs = run_state([executed, errored, holding, idle]);
    rs.apply_report(
        WorkerReport::Completed(Arc::new(RunSummary {
            nodes: [(holding, 7), (idle, 0)]
                .map(|(node_id, cpu)| NodeStatus {
                    program_id: node_id,
                    status: None,
                    ram_bytes: cpu,
                })
                .into(),
            logs: vec![LogEntry {
                program_id: errored,
                level: LogLevel::Warn,
                message: "a warning".into(),
            }],
            ..RunSummary::default()
        })),
        &mut log,
    );
    assert_eq!(
        rs.logs(errored),
        [NodeLog {
            level: LogLevel::Warn,
            message: "a warning".into(),
        }]
    );
    assert!(rs.logs(executed).is_empty(), "a log names one node");
    assert_eq!(rs.ram_bytes(holding), 7);
    assert_eq!(
        rs.nodes.keys().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([errored, holding]),
        "the idle node holds nothing to keep"
    );
}

/// A failed run leaves no results to show, so an execution error clears the last run's statuses. A
/// flush that wrote nothing fails no run, so the last completed run's statuses stand, and what it
/// says stands past the next run.
#[test]
fn only_a_failed_run_clears_the_last_run_statuses() {
    let node = node_id(1);
    let mut rs = run_state([node]);
    let mut log = StatusLog::default();
    rs.apply_report(completed_status(&[(node, 1.0)], &[]), &mut log);

    rs.apply_report(flush_wrote_nothing(node), &mut log);
    assert_eq!(rs.status(node), ExecStatus::Executed(1.0));
    rs.apply_report(completed_status(&[(node, 1.0)], &[]), &mut log);
    assert!(log.cur().is_some(), "a good run says nothing of the cache");
    log.clear(StatusFamily::Cache);
    assert_eq!(log.cur(), None);

    rs.apply_report(
        WorkerReport::Error(WorkerError::Exec {
            error: scenarium::ExecError::NodeSeedNotFound { program_id: node },
        }),
        &mut log,
    );
    assert_eq!(rs.status(node), ExecStatus::None);
}

/// A node another's failure stopped reads as skipped, not failed, by the kind of the failure, so
/// the one node that failed stands out as the cause; the outcome counts each kind and names the
/// first failed node in the run's order.
#[test]
fn a_skipped_node_is_not_a_failure_and_the_outcome_names_the_cause() {
    let [ran, failed, later_failed, skipped, twin] = [1, 2, 3, 4, 5].map(node_id);
    let mut rs = run_state([ran, failed, later_failed, skipped, twin]);
    let row = |node_id, status| NodeStatus {
        program_id: node_id,
        status: Some(status),
        ram_bytes: 0,
    };
    let invoke = || NodeExecStatus::Errored {
        error: RunError::Invoke(InvokeError::external(io::Error::other("boom"))),
    };
    let errored = |error| NodeExecStatus::Errored { error };
    let summary = RunSummary {
        nodes: vec![
            row(ran, NodeExecStatus::Executed { elapsed_secs: 0.5 }),
            row(skipped, errored(RunError::SkippedUpstream)),
            row(failed, invoke()),
            row(later_failed, invoke()),
            row(twin, errored(RunError::SkippedTwin)),
        ],
        ..RunSummary::default()
    };
    let mut log = StatusLog::default();
    rs.apply_report(WorkerReport::Completed(Arc::new(summary)), &mut log);
    assert_eq!(
        rs.status(failed),
        ExecStatus::Errored(Some("boom".to_owned()))
    );
    assert_eq!(rs.status(skipped), ExecStatus::Skipped(SkipCause::Upstream));
    assert_eq!(rs.status(twin), ExecStatus::Skipped(SkipCause::Twin));
    let told = |log: &StatusLog| {
        log.cur()
            .map(|message| (message.severity, message.line.to_owned(), message.cause))
    };
    let two_failed = Some((
        Severity::Error,
        "Run failed: 2 errors, 2 skipped".to_owned(),
        Some(failed),
    ));
    assert_eq!(told(&log), two_failed);
    // The next run that ends takes it down.
    let summary = Arc::new(RunSummary::default());
    rs.apply_report(WorkerReport::Completed(summary), &mut log);
    assert_eq!(told(&log), None);
}

/// With no failure, the cause is the first node the run could not feed.
#[test]
fn with_no_failure_the_cause_is_the_first_node_missing_an_input() {
    let [cached, missing] = [1, 2].map(node_id);
    let row = |node_id, status| NodeStatus {
        program_id: node_id,
        status: Some(status),
        ram_bytes: 0,
    };
    let summary = RunSummary {
        nodes: vec![
            row(cached, NodeExecStatus::Cached),
            row(
                missing,
                NodeExecStatus::MissingInputs {
                    ports: vec![PortId::new(1)],
                },
            ),
        ],
        cancelled: true,
        ..RunSummary::default()
    };
    let outcome = RunOutcome::of(&summary, |_| true);
    assert_eq!(
        outcome,
        RunOutcome {
            ran_count: 0,
            cached_count: 1,
            failed_count: 0,
            skipped_count: 0,
            missing_count: 1,
            cause: Some(missing),
            cancelled: true,
            kind: RunKind::Unasked,
        }
    );
    let without = RunOutcome::of(&summary, |program_id| program_id != missing);
    assert_eq!((without.cached_count, without.missing_count), (1, 0));
    assert_eq!(without.cause, None);
}

/// The run reports of one cycle of a live event loop: it executes, `node` makes progress, and the
/// run ends in `end`.
fn event_run(node: ProgramId, end: WorkerReport) -> [WorkerReport; 4] {
    [
        WorkerReport::Activity(WorkerActivity {
            run: Some(RunKind::Unasked),
            event_loop: true,
        }),
        WorkerReport::Progress {
            program_id: node,
            phase: RunPhase::Succeeded { elapsed_secs: 0.5 },
        },
        end,
        WorkerReport::Activity(WorkerActivity {
            run: None,
            event_loop: true,
        }),
    ]
}

fn run_error(node: ProgramId) -> WorkerReport {
    WorkerReport::Error(WorkerError::Exec {
        error: scenarium::ExecError::NodeSeedNotFound { program_id: node },
    })
}

/// A worker error that ends no run: a flush that could not persist `node`'s type.
fn flush_wrote_nothing(node: ProgramId) -> WorkerReport {
    WorkerReport::Error(WorkerError::CacheFlush {
        failures: Vec::new(),
        unsupported: vec![scenarium::CacheFlushUnsupported {
            program_id: node,
            type_id: scenarium::CustomTypeId::from_u128(1),
        }],
    })
}

fn installed(nodes: &[ProgramId]) -> WorkerReport {
    WorkerReport::Installed {
        compiled: Arc::new(bare(nodes.iter().copied())),
        cache_ram_bytes: 7,
    }
}

/// The runs of a live event loop: two that fail and two that end, a structural error, then three
/// more, so each merge rule and the barrier meet runs on each side of them.
fn event_loop_stream([a, b]: [ProgramId; 2]) -> Vec<WorkerReport> {
    let mut stream = vec![installed(&[a, b])];
    stream.extend(event_run(a, completed_status(&[(a, 1.0)], &[])));
    stream.extend(event_run(b, run_error(b)));
    stream.extend(event_run(a, completed_status(&[(a, 2.0)], &[b])));
    stream.extend(event_run(b, run_error(a)));
    stream.push(flush_wrote_nothing(a));
    stream.extend(event_run(a, run_error(b)));
    stream.extend(event_run(b, completed_status(&[(b, 3.0)], &[])));
    stream.extend(event_run(a, run_error(a)));
    stream
}

/// Each prefix of [`event_loop_stream`] folds through the outbox to what folding each of its
/// reports leaves. The whole stream keeps 8 of its 30 reports: on each side of the barrier, the
/// last `Completed`, the error after it and the last `Activity`, with the `Installed` and the
/// barrier: the run 3 `Completed` drops the run 1 one, the run 4 error the run 2 one, and the run 7
/// error the run 5 one.
#[test]
fn a_merged_report_stream_folds_as_the_whole_stream() {
    let nodes = [1, 2].map(node_id);
    let whole_len = event_loop_stream(nodes).len();
    assert_eq!(whole_len, 30);
    for prefix_len in 0..=whole_len {
        let mut folded = RunState::new(wake::internals::noop());
        let mut folded_log = StatusLog::default();
        for report in event_loop_stream(nodes).into_iter().take(prefix_len) {
            folded.apply_report(report, &mut folded_log);
        }

        let outbox = WorkerOutbox::default();
        for report in event_loop_stream(nodes).into_iter().take(prefix_len) {
            outbox.post(report);
        }
        let mut merged = RunState::new(wake::internals::noop());
        let mut merged_log = StatusLog::default();
        let kept = drained(&outbox);
        if prefix_len == whole_len {
            assert_eq!(kept.len(), 8);
        }
        for report in kept {
            merged.apply_report(report, &mut merged_log);
        }

        assert_eq!(merged.nodes, folded.nodes, "prefix {prefix_len}");
        assert_eq!(merged.activity, folded.activity, "prefix {prefix_len}");
        assert_eq!(
            merged.cache_ram_bytes, folded.cache_ram_bytes,
            "prefix {prefix_len}"
        );
        assert_eq!(
            format!("{:?}", merged_log.cur()),
            format!("{:?}", folded_log.cur()),
            "prefix {prefix_len}"
        );
    }
}

/// A long event loop behind a hidden window keeps the install and the last run alone: 100 runs that
/// each complete leave the `Installed`, the last `Completed` and the last `Activity`.
#[test]
fn a_long_event_loop_keeps_its_last_run_alone() {
    let [a, b] = [1, 2].map(node_id);
    let outbox = WorkerOutbox::default();
    outbox.post(installed(&[a, b]));
    for _ in 0..100 {
        for report in event_run(a, completed_status(&[(a, 1.0)], &[])) {
            outbox.post(report);
        }
    }
    let kept = drained(&outbox);
    assert!(matches!(
        kept.as_slice(),
        [
            WorkerReport::Installed { .. },
            WorkerReport::Completed(_),
            WorkerReport::Activity(WorkerActivity {
                run: None,
                event_loop: true
            }),
        ]
    ));
}

/// A run is over by its fence, and by no run that ends: the one an earlier ask was cancelled in ends
/// after it. A fence answers for each before it, so the last alone is kept.
#[test]
fn a_run_asked_for_is_over_by_its_fence_alone() {
    let node = node_id(1);
    let mut rs = run_state([node]);
    let mut log = StatusLog::default();
    let outbox = WorkerOutbox::default();
    outbox.post(WorkerReport::Fence(1));
    outbox.post(WorkerReport::Fence(2));
    outbox.post(completed_status(&[(node, 1.0)], &[]));
    let kept = drained(&outbox);
    assert_eq!(kept.len(), 2);
    for report in kept {
        rs.apply_report(report, &mut log);
    }
    assert_eq!(rs.runs_over(), 2);
    rs.apply_report(completed_status(&[(node, 1.0)], &[]), &mut log);
    assert_eq!(rs.runs_over(), 2);
}

/// Each row folds into every instance its path lies inside, outermost first. Two instances of one
/// compound, `i1` and `i2`, each hold `a`, `b` and the nested instance `n` holding `c`. In `i1` all
/// execute: `i1` reads `Executed(1.0 + 2.0 + 0.5 = 3.5)`, `i1/n` `Executed(0.5)`. In `i2` `b`
/// fails: `i2` reads `Errored` with its executed time `1.25 + 0.25 = 1.5` still summed, while
/// `i2/n`, which holds no failure, reads `Executed(0.25)`. A progress row that lands after folds
/// again: `a` starting in `i1` turns `i1` `Running` and leaves `i1/n` as it was. Two rows of one
/// frame fold the instance once, after both.
#[test]
fn each_row_folds_into_every_instance_above_it() {
    let [i1, i2, a, b, n, c] = [1, 2, 3, 4, 5, 6].map(NodeId::from_u128);
    let id = |ids: &[NodeId]| ProgramId::new(ids);
    let path = |ids: &[NodeId]| InstancePath::new(ids);
    let mut state = run_state([
        id(&[i1, a]),
        id(&[i1, b]),
        id(&[i1, n, c]),
        id(&[i2, a]),
        id(&[i2, b]),
        id(&[i2, n, c]),
    ]);
    let mut log = StatusLog::default();
    state.apply_reports(
        [completed_status(
            &[
                (id(&[i1, a]), 1.0),
                (id(&[i1, b]), 2.0),
                (id(&[i1, n, c]), 0.5),
                (id(&[i2, a]), 1.25),
                (id(&[i2, n, c]), 0.25),
            ],
            &[id(&[i2, b])],
        )],
        &mut log,
    );
    let instance = |state: &RunState, ids: &[NodeId]| {
        state
            .folded(path(ids))
            .unwrap_or_else(|| panic!("{ids:?} holds a reported node"))
            .status()
            .clone()
    };
    assert_eq!(instance(&state, &[i1]), ExecStatus::Executed(3.5));
    assert_eq!(instance(&state, &[i1, n]), ExecStatus::Executed(0.5));
    assert!(
        matches!(instance(&state, &[i2]), ExecStatus::Errored(Some(_))),
        "the failure inside is the instance's"
    );
    assert_eq!(state.folded(path(&[i2])).unwrap().executed_secs, 1.5);
    assert_eq!(
        state.folded(path(&[i2])).unwrap().failed(),
        Some(id(&[i2, b]))
    );
    assert_eq!(state.folded(path(&[i1])).unwrap().failed(), None);
    assert_eq!(instance(&state, &[i2, n]), ExecStatus::Executed(0.25));
    assert!(
        state.folded(InstancePath::MAIN).is_none(),
        "the main graph is no instance"
    );

    let at = Instant::now();
    state.apply_reports(
        [
            WorkerReport::Progress {
                program_id: id(&[i1, b]),
                phase: RunPhase::Started { at },
            },
            WorkerReport::Progress {
                program_id: id(&[i1, a]),
                phase: RunPhase::Started { at },
            },
        ],
        &mut log,
    );
    assert_eq!(instance(&state, &[i1]), running(at));
    assert_eq!(instance(&state, &[i1, n]), ExecStatus::Executed(0.5));
    assert!(matches!(
        instance(&state, &[i2]),
        ExecStatus::Errored(Some(_))
    ));
}

/// An instance takes the status among its nodes that asks most for a look: `Errored` over `Skipped`
/// over `MissingInputs` over `Running` over `Executed` over `Cached`. Its executed time sums under
/// any of them, it takes the earliest of two starts, and missing inputs name none of its own ports.
#[test]
fn an_instance_takes_the_status_that_asks_most_for_a_look() {
    let late = Instant::now();
    let early = late.checked_sub(Duration::from_secs(1)).unwrap();
    let failed = ExecStatus::Errored(Some("boom".to_string()));
    let skipped = ExecStatus::Skipped(SkipCause::Upstream);
    let cases = [
        (vec![ExecStatus::None], ExecStatus::None, 0.0),
        (vec![ExecStatus::Cached], ExecStatus::Cached, 0.0),
        (
            vec![ExecStatus::Cached, ExecStatus::Executed(1.5)],
            ExecStatus::Executed(1.5),
            1.5,
        ),
        (
            vec![
                ExecStatus::Executed(1.0),
                running(late),
                ExecStatus::Executed(2.0),
            ],
            running(late),
            3.0,
        ),
        (vec![running(late), running(early)], running(early), 0.0),
        (
            vec![
                ExecStatus::Executed(1.0),
                ExecStatus::MissingInputs([1, 3].map(PortId::new).to_vec()),
            ],
            ExecStatus::MissingInputs(Vec::new()),
            1.0,
        ),
        (
            vec![
                skipped.clone(),
                ExecStatus::MissingInputs(vec![PortId::new(2)]),
            ],
            skipped.clone(),
            0.0,
        ),
        (
            vec![failed.clone(), skipped, ExecStatus::Executed(0.25)],
            failed,
            0.25,
        ),
    ];
    for (nodes, status, executed_secs) in cases {
        let mut rows = (1..)
            .map(node_id)
            .zip(nodes.iter().map(|status| NodeRunState {
                status: status.clone(),
                ..NodeRunState::new(FUNC)
            }));
        let (first, row) = rows.next().unwrap();
        let mut instance = InstanceRunState::new(first, &row);
        for (id, row) in rows {
            instance.absorb(id, &row);
        }
        assert_eq!(instance.status(), &status, "{nodes:?}");
        assert_eq!(instance.executed_secs, executed_secs, "{nodes:?}");
        // The first failure is the instance's: the last case fails at its first node.
        let failed = matches!(status, ExecStatus::Errored(_)).then(|| node_id(1));
        assert_eq!(instance.failed(), failed, "{nodes:?}");
    }
}

/// A value taken with the `Installed` of its program converts, and one of a node that program
/// lacks does not: the reports of a sync fold before its values.
#[test]
fn a_value_is_read_against_the_program_installed_with_it() {
    use scenarium::DynamicValue;

    use crate::core::document::internals::DocumentFixture;
    use crate::core::runtime_library::RuntimeLibrary;

    let runtime = RuntimeLibrary::stock();
    let mut fixture = DocumentFixture::default();
    let [p, q] =
        [(); 2].map(|()| ProgramId::from(fixture.add(runtime.cur().by_name("Preview").unwrap())));
    for (installed, converts) in [(p, true), (q, false)] {
        let mut state = RunState::new(wake::internals::noop());
        assert!(state.compiled.is_none());
        state.apply_reports(
            [WorkerReport::Installed {
                compiled: Arc::new(bare([installed])),
                cache_ram_bytes: 0,
            }],
            &mut StatusLog::default(),
        );
        let published = [(p, DynamicValue::from(5_i64))];
        state.queue_published(published.into_iter(), &fixture.document);
        assert_eq!(state.previews.holds(p), converts, "{installed:?}");
    }
}

/// A clear takes the failures of the program that went with it, which the worker reported ahead of
/// it; one reported after stands, as the next program's.
#[test]
fn a_clear_takes_the_failures_of_the_program_it_drops() {
    let node = node_id(1);
    let reports = |failures: fn(ProgramId) -> WorkerReport| [failures(node), WorkerReport::Cleared];
    for failure in [run_error, flush_wrote_nothing] {
        let mut status = StatusLog::default();
        run_state([node]).apply_reports(reports(failure), &mut status);
        assert_eq!(status.cur(), None);
        let after = reports(failure).into_iter().rev();
        run_state([node]).apply_reports(after, &mut status);
        assert!(status.cur().is_some());
    }
}
