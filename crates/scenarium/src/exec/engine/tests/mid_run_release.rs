use super::*;
use common::MutexExt;

use std::fmt;
use std::fmt::Display;
use std::fmt::Formatter;
use std::mem;
use std::sync::Mutex;

use crate::async_lambda;
use crate::data::data_type::custom_type::CustomType;
use crate::data::data_type::custom_type::CustomTypeId;
use crate::data::dynamic_value::CustomValue;

const TRACKED_TYPE: CustomTypeId = CustomTypeId::literal("7266406a-8083-4e46-b661-de4308bcec96");

/// Live/peak count of [`Tracked`] values resident at once during a run.
#[derive(Debug, Default)]
struct LiveTracker {
    cur: usize,
    peak: usize,
}

/// A custom value that registers as live on creation and deregisters on `Drop`, so the shared
/// [`LiveTracker`] captures the peak number resident at once. Cloning a `DynamicValue::Custom`
/// clones the `Arc`, not the `Tracked`, so a value stays live until its last reference drops,
/// which is what peak RAM tracks.
#[derive(Debug)]
struct Tracked {
    tracker: Arc<Mutex<LiveTracker>>,
}

impl Tracked {
    fn new(tracker: Arc<Mutex<LiveTracker>>) -> Self {
        {
            let mut t = tracker.lock_unpoisoned();
            t.cur += 1;
            t.peak = t.peak.max(t.cur);
        }
        Self { tracker }
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.tracker.lock_unpoisoned().cur -= 1;
    }
}

impl Display for Tracked {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "Tracked")
    }
}

impl CustomValue for Tracked {
    fn custom_type_id(&self) -> CustomTypeId {
        TRACKED_TYPE
    }
}

fn tracked() -> DataType {
    DataType::Custom(TRACKED_TYPE)
}

/// A pure custom->custom node emitting a fresh [`Tracked`] on every call.
fn relay(tracker: Arc<Mutex<LiveTracker>>, mode: CacheMode) -> impl FnOnce(NodeSpec) -> NodeSpec {
    move |n: NodeSpec| {
        n.pure()
            .cache(mode)
            .optional(tracked())
            .output(tracked())
            .lambda(async_lambda!(
                move |Invocation { outputs, .. }| { tracker = Arc::clone(&tracker) } => {
                    outputs[0] = DynamicValue::Custom(Arc::new(Tracked::new(Arc::clone(&tracker))));
                    Ok(())
                }
            ))
    }
}

fn tracked_graph() -> TestGraph {
    let mut g = TestGraph::new();
    g.library
        .add_custom_type(TRACKED_TYPE, CustomType::new("Tracked"));
    g
}

/// Run a 4-stage relay chain into a sink with every relay set to `relay_mode` and the first one
/// `head`, and return the peak number of tracked outputs resident at once.
async fn chain_peak(relay_mode: CacheMode, head: FuncBehavior) -> usize {
    let tracker = Arc::new(Mutex::new(LiveTracker::default()));
    let mut g = tracked_graph();
    for stage in 0..4 {
        g.add(
            &format!("relay{stage}"),
            relay(Arc::clone(&tracker), relay_mode),
        );
    }
    g.edit_func("relay0", |func| func.behavior = head);
    g.add("sink", |n| n.sink().input(tracked()));
    for stage in 1..4 {
        g.wire(&format!("relay{}", stage - 1), &format!("relay{stage}"));
    }
    g.wire("relay3", "sink");

    let mut e = TestEngine::over(g);
    e.run_sinks().await;
    tracker.lock_unpoisoned().peak
}

/// The cache mode drives peak residency. With `None`, each stage's output is freed the moment the
/// next stage reads it, so only a producer/consumer pair is resident: peak 2, whatever the chain
/// length. Kept always, every stage is retained for cross-run reuse: peak 4, unless the chain
/// starts at an impure node: no later run can reuse a value below it, so each goes as with `None`.
#[tokio::test]
async fn none_cache_bounds_peak_residency_but_ram_accumulates() {
    assert_eq!(
        chain_peak(CacheMode::NEVER, FuncBehavior::Pure).await,
        2,
        "None frees each stage the instant it is drained"
    );
    assert_eq!(
        chain_peak(CacheMode::ALWAYS, FuncBehavior::Pure).await,
        4,
        "Ram retains every stage for the whole run"
    );
    assert_eq!(
        chain_peak(CacheMode::ALWAYS, FuncBehavior::Impure).await,
        2,
        "nothing below an impure node can be reused"
    );
}

/// Each probe's ownership observation, in invocation order, plus what stayed live.
#[derive(Debug)]
struct ProbeRun {
    unique_reads: Vec<bool>,
    live_after: usize,
}

/// Run `relay -> n_probes x probe` with the relay in `relay_mode` and of `behavior`.
///
/// A probe takes its input out of the invoke buffer and records whether it was uniquely owned
/// (`into_custom` succeeded): the observable contract of the executor's move-on-last-use.
async fn probe_run(relay_mode: CacheMode, behavior: FuncBehavior, probes: usize) -> ProbeRun {
    let tracker = Arc::new(Mutex::new(LiveTracker::default()));
    let reads = Arc::new(Mutex::new(Vec::new()));

    let mut g = tracked_graph();
    g.add("relay", relay(Arc::clone(&tracker), relay_mode));
    g.edit_func("relay", |func| func.behavior = behavior);
    for probe in 0..probes {
        let reads = Arc::clone(&reads);
        g.add(&format!("probe{probe}"), move |n: NodeSpec| {
            n.sink().input(tracked()).lambda(async_lambda!(
                move |Invocation { inputs, .. }| { reads = Arc::clone(&reads) } => {
                    let value = mem::take(&mut inputs[0]);
                    reads.lock_unpoisoned().push(value.into_custom::<Tracked>().is_ok());
                    Ok(())
                }
            ))
        });
        g.wire("relay", &format!("probe{probe}"));
    }

    // The engine stays bound: dropping it drops its cache, which would release the retained value.
    let mut e = TestEngine::over(g);
    e.run_sinks().await;
    let unique_reads = reads.lock_unpoisoned().clone();
    let live_after = tracker.lock_unpoisoned().cur;
    ProbeRun {
        unique_reads,
        live_after,
    }
}

/// Move-on-last-use: the last read of a non-RAM output hands the consumer the slot's own value,
/// uniquely held, so `into_custom` succeeds without a copy, and nothing stays live after the run.
/// A RAM-cached producer keeps its slot copy, so the probe observes a shared value; with fan-out
/// only the final read is the move. An impure producer keeps nothing, whatever its mode.
#[tokio::test]
async fn last_read_of_non_ram_output_is_uniquely_owned() {
    let run = probe_run(CacheMode::NEVER, FuncBehavior::Pure, 1).await;
    assert_eq!(
        run.unique_reads,
        [true],
        "sole consumer of a None producer owns the value"
    );
    assert_eq!(run.live_after, 0, "moved value dropped with the probe");

    let run = probe_run(CacheMode::ALWAYS, FuncBehavior::Pure, 1).await;
    assert_eq!(
        run.unique_reads,
        [false],
        "the RAM slot keeps a second Arc holder"
    );
    assert_eq!(run.live_after, 1, "the RAM slot retains the value");

    let run = probe_run(CacheMode::ALWAYS, FuncBehavior::Impure, 1).await;
    assert_eq!(run.unique_reads, [true], "no later run can reuse the value");
    assert_eq!(run.live_after, 0);

    let run = probe_run(CacheMode::NEVER, FuncBehavior::Pure, 2).await;
    assert_eq!(
        run.unique_reads,
        [false, true],
        "with fan-out only the last read is the move"
    );
    assert_eq!(run.live_after, 0, "both probe copies dropped by run end");
}
