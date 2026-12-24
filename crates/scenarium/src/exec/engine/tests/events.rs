use super::*;

use crate::decl::func::event_lambda::EventLambda;
use crate::graph::node::special::SpecialNode;

/// An impure source carrying a `tick` event and emitting its own call count, so one logged value
/// says both that it ran and how many times.
fn emitter(calls: &Calls) -> impl FnOnce(NodeSpec) -> NodeSpec {
    let body = calls.tally();
    move |n: NodeSpec| {
        n.output(DataType::Int)
            .event("tick", EventLambda::new(|_state| async move {}))
            .compute(body)
    }
}

/// The graph and the counter its emitter body bumps.
#[derive(Debug)]
struct EventPair {
    g: TestGraph,
    calls: Calls,
}

/// `emit`: impure source with an output and one `tick` event, subscribed to by `recv`, a sink that
/// records emit's output.
fn event_pair() -> EventPair {
    let calls = Calls::default();
    let mut g = TestGraph::new();
    g.add("emit", emitter(&calls));
    g.add("recv", NodeSpec::records);
    g.subscribe("emit", 0, "recv");
    g.wire("emit", "recv");
    EventPair { g, calls }
}

#[tokio::test]
async fn execute_events_runs_subscribers() {
    let EventPair { g, calls } = event_pair();
    let mut e = TestEngine::over(g);

    let tick = e.graph.event("emit", 0);
    let run = e.run_events([tick]).await;

    // recv subscribes to emit's tick, so recv is the root and emit runs as its dependency.
    assert_eq!(run.ran(), ["emit", "recv"]);
    assert_eq!(calls.count(), 1);
    assert_eq!(run.logs(), ["1"]);
}

#[tokio::test]
async fn event_sources_collects_nodes_with_subscribers() {
    let EventPair { g, calls } = event_pair();
    let mut e = TestEngine::over(g);

    // sinks=false, event_sources=true: emit (which owns a subscribed event) is a root; recv is
    // downstream of emit.
    let run = e.run_event_sources().await;

    assert_eq!(run.ran(), ["emit"]);
    assert_eq!(calls.count(), 1);
    assert!(run.logs().is_empty(), "recv is not reached");
}

/// The bootstrap run re-initializes its event sources every time, bypassing the cache: the shared
/// state its event lambdas read has to be freshly built even when the digest is unchanged.
#[tokio::test]
async fn bootstrap_prepares_events_and_bypasses_source_cache() {
    let EventPair { mut g, calls } = event_pair();
    g.edit_func("emit", |func| func.behavior = FuncBehavior::Pure);
    g.cache("emit", CacheMode::ALWAYS);
    let mut e = TestEngine::over(g);

    let tick = e.graph.event("emit", 0);
    for expected in [1, 2] {
        let run = e.run_event_sources().await;
        assert_eq!(calls.count(), expected, "a pure, cached source re-runs");
        assert_eq!(run.armed_events, [tick]);
    }
}

/// So does a source whose key waits on a wired path, stamped only at its turn, when its value of the
/// run before is a hit; and its blob keeps the output a bootstrap skips, so a reader of it is
/// served.
#[tokio::test]
async fn a_source_keyed_at_its_turn_arms_its_events() {
    use common::{TempDir, TempFile, fs};

    use crate::data::data_type::FileMode;
    use crate::data::data_type::file_kind::FileKindId;
    use crate::decl::cache_mode::Keep;

    let store = TempDir::new("late-source-store");
    let data = TempFile::new("late-source");
    fs::write(data.path(), "x").unwrap();
    let path = data.to_str();
    let file = DataType::File {
        kind: FileKindId::from_u128(1),
        mode: FileMode::Open,
    };
    for cache in [
        CacheMode::ALWAYS,
        CacheMode {
            ram: Keep::Never,
            disk: true,
        },
    ] {
        let calls = Calls::default();
        let mut g = TestGraph::new();
        g.add("make_path", |n| {
            let path = path.clone();
            n.pure()
                .output(file)
                .compute(move |_| ConstValue::FsPath(path.clone()))
        });
        g.add("emit", |n| {
            emitter(&calls)(n.pure().cache(cache).input(file))
        });
        g.add("recv", NodeSpec::records);
        g.wire("make_path", "emit");
        g.wire("emit", "recv");
        g.subscribe("emit", 0, "recv");
        let mut e = TestEngine::over(g).with_disk_store(store.path());

        let tick = e.graph.event("emit", 0);
        e.run_sinks().await;
        assert_eq!(calls.count(), 1);
        for expected in [2, 3] {
            let run = e.run_event_sources().await;
            assert_eq!(calls.count(), expected, "{cache:?}");
            assert_eq!(run.armed_events, [tick], "{cache:?}");
        }
        e.run_sinks().await;
        assert_eq!(calls.count(), 3, "{cache:?}: the output is still served");
    }
}

#[tokio::test]
async fn bootstrap_prepares_no_events_without_subscribers() {
    let EventPair { mut g, .. } = event_pair();
    // Drop the subscriber but keep emit reachable by making it a sink.
    g.unsubscribe("emit", 0, "recv");
    g.edit_func("emit", |func| func.sink = true);
    let mut e = TestEngine::over(g);

    let run = e.run_sinks().await;

    assert_eq!(run.ran(), ["emit", "recv"]);
    assert!(
        run.armed_events.is_empty(),
        "emit's event has no subscribers, so nothing is armed"
    );
}

#[tokio::test]
async fn failed_event_source_prepares_no_trigger() {
    let EventPair { mut g, .. } = event_pair();
    g.fails("emit", "bootstrap failed");
    let mut e = TestEngine::over(g);

    let run = e.run_event_sources().await;

    assert_eq!(run.errored(), ["emit"]);
    assert!(run.armed_events.is_empty());
}

/// A `RunSinks` special node subscribed to an event fires no cone of its own (it has no ports);
/// firing that event runs *every* sink, as pressing "Run" would. `emit`'s tick reaches only the
/// `RunSinks` sink, yet the independent `source -> sink` cone runs, while `emit` does not.
#[tokio::test]
async fn run_sinks_node_runs_all_sinks_on_event() {
    let source_calls = Calls::default();

    let mut g = TestGraph::new();
    g.add("emit", emitter(&Calls::default()));
    g.add("source", emitter(&source_calls));
    g.add("sink", NodeSpec::records);
    g.add_special("trigger", SpecialNode::RunSinks);
    // The sink's cone (source -> sink) is independent of emit.
    g.wire("source", "sink");
    g.subscribe("emit", 0, "trigger");

    let mut e = TestEngine::over(g);
    let run = e.run_events([e.graph.event("emit", 0)]).await;

    // The sink cone ran; emit did not. The `RunSinks` node is itself a sink, so it runs its no-op
    // lambda too. The stack pops the later-declared root first, so the portless trigger settles
    // before the cone it promoted.
    assert_eq!(run.ran(), ["trigger", "source", "sink"]);
    assert_eq!(source_calls.count(), 1);
    assert_eq!(run.logs(), ["1"]);
}

/// Without the `RunSinks` sink, firing `emit`'s tick reaches no subscriber, isolating the sink as
/// the cause.
#[tokio::test]
async fn event_without_run_sinks_sink_runs_nothing() {
    let source_calls = Calls::default();

    let mut g = TestGraph::new();
    g.add("emit", emitter(&Calls::default()));
    g.add("source", emitter(&source_calls));
    g.add("sink", |n| n.sink().input(DataType::Int));
    g.wire("source", "sink");

    let mut e = TestEngine::over(g);
    let run = e.run_events([e.graph.event("emit", 0)]).await;

    assert!(run.ran().is_empty());
    assert_eq!(source_calls.count(), 0);
}
