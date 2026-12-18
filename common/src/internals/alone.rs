//! [`alone`]: a test in a process with nothing else to count, for a test that counts what the
//! whole process holds.

use std::{env, thread};

use crate::process;

/// Set in the child [`alone`] starts, so the body runs there rather than starting another.
const CHILD_VAR: &str = "DARKROOM_TEST_ALONE";

/// Run `body` in a child process that runs the calling test alone: its only other threads are the
/// harness's and the ones `body` starts.
///
/// # Panics
///
/// With the child's output, when the test fails there. Off a test's own thread, whose name is the
/// test's.
pub fn alone(body: impl FnOnce()) {
    if in_child() {
        body();
        return;
    }
    let name = thread::current()
        .name()
        .expect("the harness names each test's thread after the test")
        .to_owned();
    let output = process::output(
        env::current_exe().unwrap(),
        ["--exact", &name, "--test-threads=1"],
        [(CHILD_VAR, "1")],
    )
    .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed"),
        "{name} failed alone:\n{stdout}{}",
        String::from_utf8_lossy(&output.stderr),
    );
}

/// Whether this process is a child [`alone`] started, running one test and nothing beside it.
pub fn in_child() -> bool {
    env::var_os(CHILD_VAR).is_some()
}
