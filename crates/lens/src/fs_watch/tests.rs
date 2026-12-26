use std::sync::Arc;

use common::{TempDir, WatchDepth, fs};
use scenarium::internals::func_invoker::FuncInvoker;
use scenarium::{ConstValue, DynamicValue, Func, FuncBehavior, InvokeError, SharedAnyState};
use tokio::sync::Notify;
use tokio::task;
use tokio::time::{Duration, Instant, sleep, timeout};

use crate::fs_watch::{WATCH_DIR_FUNC_ID, WatchState, fs_watch_library};

/// One Watch Directory node, called repeatedly as across graph runs; its state persists.
#[derive(Debug)]
struct WatchNode {
    func: Func,
    invoker: FuncInvoker,
}

impl WatchNode {
    fn new() -> Self {
        Self {
            func: fs_watch_library()
                .build()
                .by_name("Watch Directory")
                .unwrap()
                .clone(),
            invoker: FuncInvoker::default(),
        }
    }

    async fn try_call(
        &mut self,
        path: &str,
        recursive: bool,
        debounce_ms: i64,
    ) -> Result<DynamicValue, InvokeError> {
        let inputs = [
            ConstValue::FsPath(path.to_string()).into(),
            ConstValue::Bool(recursive).into(),
            ConstValue::Int(debounce_ms).into(),
        ];
        let mut outputs = self.invoker.call(&self.func, inputs).await?;
        Ok(outputs.remove(0))
    }

    async fn call(&mut self, path: &str, recursive: bool) -> DynamicValue {
        self.try_call(path, recursive, 250).await.unwrap()
    }

    fn event_state(&self) -> SharedAnyState {
        self.invoker.event_state()
    }
}

fn stored_signal(event_state: &SharedAnyState) -> Option<Arc<Notify>> {
    event_state
        .lock()
        .get::<WatchState>()
        .map(|w| Arc::clone(&w.signal))
}

#[test]
fn registers_watch_dir_func() {
    let lib = fs_watch_library().build();
    let func = lib.by_name("Watch Directory").expect("func registered");

    assert_eq!(func.id(), WATCH_DIR_FUNC_ID);
    assert_eq!(func.inputs().len(), 3);
    assert_eq!(func.inputs()[0].name, "Directory");
    assert_eq!(func.inputs()[1].name, "Recursive");
    assert_eq!(func.inputs()[1].default_value, Some(ConstValue::Bool(true)));
    assert_eq!(func.inputs()[2].name, "Debounce (ms)");
    assert_eq!(func.inputs()[2].default_value, Some(ConstValue::Int(1000)));
    assert_eq!(func.outputs().len(), 1);
    assert_eq!(func.outputs()[0].name, "Directory");
    assert_eq!(func.events().len(), 1);
    assert_eq!(func.events()[0].name, "Changed");
    // Impure so it re-executes (and re-emits the passthrough) on every fire.
    assert!(matches!(func.behavior(), FuncBehavior::Impure));
}

#[tokio::test]
async fn passes_directory_through_and_seeds_watcher() {
    let dir = TempDir::new("lens-watch");
    let dir_str = dir.path().to_str().unwrap();
    let mut node = WatchNode::new();
    let event_state = node.event_state();

    let out = node.call(dir_str, true).await;
    assert_eq!(out.as_fs_path(), Some(dir_str));

    let guard = event_state.lock();
    let ws = guard.get::<WatchState>().expect("watcher seeded");
    assert_eq!(ws.watch.folder(), dir.path());
    assert_eq!(ws.watch.depth(), WatchDepth::Tree);
}

#[tokio::test]
async fn reuses_watcher_until_params_change() {
    let dir = TempDir::new("lens-watch");
    let dir_str = dir.path().to_str().unwrap();
    let mut node = WatchNode::new();
    let event_state = node.event_state();

    node.call(dir_str, true).await;
    let sig1 = stored_signal(&event_state).unwrap();

    // Same params on re-run: the watcher must be kept, not rebuilt.
    node.call(dir_str, true).await;
    let sig2 = stored_signal(&event_state).unwrap();
    assert!(
        Arc::ptr_eq(&sig1, &sig2),
        "unchanged params must reuse watcher"
    );

    // Flipping `recursive` must rebuild the watcher with the new mode.
    node.call(dir_str, false).await;
    let sig3 = stored_signal(&event_state).unwrap();
    assert!(
        !Arc::ptr_eq(&sig2, &sig3),
        "changed params must rebuild watcher"
    );

    let guard = event_state.lock();
    assert_eq!(
        guard.get::<WatchState>().unwrap().watch.depth(),
        WatchDepth::Folder
    );
    drop(guard);
}

/// The debounce input reaches the watcher, and changing it alone retunes it in place without
/// rebuilding the OS watch. A negative debounce is none.
#[tokio::test]
async fn debounce_input_retunes_the_live_watcher() {
    let dir = TempDir::new("lens-watch");
    let dir_str = dir.path().to_str().unwrap();
    let mut node = WatchNode::new();
    let event_state = node.event_state();
    let debounce = || async {
        let guard = event_state.lock();
        let watch = guard.get::<WatchState>().unwrap();
        (Arc::clone(&watch.signal), watch.debounce)
    };

    node.try_call(dir_str, true, 250).await.unwrap();
    let (first, at_250) = debounce().await;
    assert_eq!(at_250, Duration::from_millis(250));

    node.try_call(dir_str, true, 40).await.unwrap();
    let (second, at_40) = debounce().await;
    assert_eq!(at_40, Duration::from_millis(40));
    assert!(
        Arc::ptr_eq(&first, &second),
        "a debounce change keeps the watcher"
    );

    node.try_call(dir_str, true, -5).await.unwrap();
    assert_eq!(debounce().await.1, Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn empty_path_skips_watcher_and_event_parks() {
    let mut node = WatchNode::new();
    let event_state = node.event_state();

    let out = node.call("", true).await;
    assert_eq!(out.as_fs_path(), Some(""));
    assert!(event_state.lock().get::<WatchState>().is_none());

    // Without a watcher the `changed` event must park forever, not panic.
    let fired = timeout(
        Duration::from_millis(200),
        node.func.event_lambdas()[0]
            .fires(event_state.clone())
            .next(),
    )
    .await;
    assert!(fired.is_err(), "event must not fire without a watcher");
}

/// Clearing the path tears the previous watcher down, or the old directory keeps firing `Changed`.
#[tokio::test]
async fn clearing_path_tears_down_previous_watcher() {
    let dir = TempDir::new("lens-watch");
    let dir_str = dir.path().to_str().unwrap();
    let mut node = WatchNode::new();
    let event_state = node.event_state();

    node.call(dir_str, true).await;
    assert!(event_state.lock().get::<WatchState>().is_some());

    node.call("", true).await;
    assert!(
        event_state.lock().get::<WatchState>().is_none(),
        "the stale watcher must be dropped with its OS watch"
    );
}

#[tokio::test]
async fn invalid_replacement_drops_previous_watcher() {
    let dir = TempDir::new("lens-watch");
    let mut node = WatchNode::new();
    let event_state = node.event_state();

    node.call(dir.path().to_str().unwrap(), true).await;

    let file = dir.join("not-a-directory.txt");
    fs::write(&file, b"content").unwrap();
    let error = node
        .try_call(file.to_str().unwrap(), false, 250)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("watch path is not a directory"));
    assert!(event_state.lock().get::<WatchState>().is_none());

    node.call(dir.path().to_str().unwrap(), true).await;
    let missing = dir.join("missing");
    let error = node
        .try_call(missing.to_str().unwrap(), false, 250)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("failed to inspect watch directory")
    );
    assert!(event_state.lock().get::<WatchState>().is_none());
}

/// A directory that went away fails the run and keeps its watch, so the parked event hears it come
/// back.
#[tokio::test]
async fn a_deleted_directory_keeps_its_watch() {
    let dir = TempDir::new("lens-watch");
    let watched = dir.join("watched");
    fs::create_dir(&watched).unwrap();
    let mut node = WatchNode::new();
    let event_state = node.event_state();
    node.call(watched.to_str().unwrap(), true).await;
    let signal = stored_signal(&event_state).unwrap();

    fs::remove_dir(&watched).unwrap();
    let error = node
        .try_call(watched.to_str().unwrap(), true, 250)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("failed to inspect watch directory")
    );
    assert!(Arc::ptr_eq(&signal, &stored_signal(&event_state).unwrap()));
}

#[tokio::test]
async fn watcher_signals_on_content_change() {
    let dir = TempDir::new("lens-watch");
    let ws = WatchState::new(dir.path(), WatchDepth::Folder, Duration::ZERO).unwrap();
    let signal = Arc::clone(&ws.signal);

    // The directory existed before the watch began, so nothing it did fires the watcher; a
    // permit stored before the write is taken now, without waiting, so the one awaited below can
    // only be the write's.
    while timeout(Duration::ZERO, signal.notified()).await.is_ok() {}

    fs::write(dir.join("new.txt"), b"hello").unwrap();

    timeout(Duration::from_secs(5), signal.notified())
        .await
        .expect("creating a file in the watched dir must fire the watcher");

    drop(ws);
}

#[tokio::test(start_paused = true)]
async fn debounce_collapses_burst_into_one_fire() {
    let dir = TempDir::new("lens-watch");
    let lib = fs_watch_library().build();
    let func = lib.by_name("Watch Directory").unwrap();

    // Seed per-node state with a 200ms-debounce watcher, then drive the real
    // `changed` event lambda against a hand-pulsed signal (a "burst").
    let event_state = SharedAnyState::default();
    let ws = WatchState::new(dir.path(), WatchDepth::Folder, Duration::from_millis(200)).unwrap();
    let signal = Arc::clone(&ws.signal);
    event_state.lock().set(ws);

    let lambda = func.event_lambdas()[0].clone();
    let es = event_state.clone();
    let start = Instant::now();
    let handle = tokio::spawn(async move { lambda.fires(es).next().await });
    task::yield_now().await;

    // Two pulses 50ms apart, both inside the 200ms window: the window restarts
    // at the second pulse, so the one fire lands at 50 + 200 = 250ms.
    signal.notify_one();
    sleep(Duration::from_millis(50)).await;
    signal.notify_one();
    sleep(Duration::from_millis(199)).await;
    assert!(!handle.is_finished(), "must not fire inside the window");

    handle.await.unwrap();
    assert_eq!(start.elapsed(), Duration::from_millis(250));
}

/// A loop stopped inside the quiet window leaves the change to the next: with no pulse of its own,
/// that one fires a whole window after it starts, and once.
#[tokio::test(start_paused = true)]
async fn a_loop_stopped_in_the_quiet_window_leaves_the_change_to_the_next() {
    let debounce = Duration::from_millis(200);
    let dir = TempDir::new("lens-watch");
    let lib = fs_watch_library().build();
    let func = lib.by_name("Watch Directory").unwrap();
    let event_state = SharedAnyState::default();
    let ws = WatchState::new(dir.path(), WatchDepth::Folder, debounce).unwrap();
    let signal = Arc::clone(&ws.signal);
    event_state.lock().set(ws);
    let lambda = &func.event_lambdas()[0];

    let mut fires = lambda.fires(event_state.clone());
    let stopped = tokio::spawn(async move { fires.next().await });
    signal.notify_one();
    sleep(Duration::from_millis(50)).await;
    stopped.abort();
    assert!(stopped.await.unwrap_err().is_cancelled());

    let restarted = Instant::now();
    let mut fires = lambda.fires(event_state);
    fires.next().await;
    assert_eq!(restarted.elapsed(), debounce);
    timeout(Duration::from_secs(10), fires.next())
        .await
        .expect_err("one change is one fire");
}
