use super::*;

impl StatusLog {
    fn lines(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().map(String::as_str)
    }
}

#[test]
fn the_last_failure_shows_and_history_keeps_both() {
    let mut log = StatusLog::default();

    assert_eq!(log.cur(), None);

    log.error(StatusFamily::Document, "save failed: a".into());
    log.error(StatusFamily::Run, "compile failed: b".into());
    assert_eq!(log.cur(), Some(error("compile failed: b")));
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["save failed: a", "compile failed: b"]
    );

    // What the later one hid still stands, and a family's next line takes the place of its last.
    log.succeeded(StatusFamily::Run);
    assert_eq!(log.cur(), Some(error("save failed: a")));
    log.error(StatusFamily::Run, "compile failed: c".into());
    log.error(StatusFamily::Document, "save failed: d".into());
    assert_eq!(log.cur(), Some(error("save failed: d")));
    log.succeeded(StatusFamily::Document);
    assert_eq!(log.cur(), Some(error("compile failed: c")));
    log.succeeded(StatusFamily::Run);
    assert_eq!(log.cur(), None);
}

/// A success clears its own family's failure and nothing else: a finished run leaves a failed
/// save on the bar, and a save clears it.
#[test]
fn a_success_clears_only_its_own_familys_failure() {
    let mut log = StatusLog::default();
    log.error(StatusFamily::Document, "save failed: disk full".into());

    for other in [StatusFamily::Run, StatusFamily::Preferences] {
        log.succeeded(other);
        assert_eq!(
            log.cur(),
            Some(error("save failed: disk full")),
            "{other:?} success"
        );
    }
    log.succeeded(StatusFamily::Document);
    assert_eq!(log.cur(), None);

    // A success with nothing on the bar is a no-op.
    log.succeeded(StatusFamily::Run);
    assert_eq!(log.cur(), None);

    // A warning parks as a failure does, painted as a warning, and its family's success clears it.
    log.warn(StatusFamily::Document, "the load made 2 repair(s)".into());
    assert_eq!(
        log.cur(),
        Some(StatusMessage {
            severity: Severity::Warning,
            line: "the load made 2 repair(s)",
        })
    );
    log.succeeded(StatusFamily::Document);
    assert_eq!(log.cur(), None);
}

/// Another document takes down what the bar says of the one it replaced, and leaves what is not
/// about it.
#[test]
fn a_replaced_document_takes_its_line_with_it() {
    for (family, stays) in [
        (StatusFamily::Run, false),
        (StatusFamily::Document, false),
        (StatusFamily::Edit, false),
        (StatusFamily::Preferences, true),
        (StatusFamily::View, true),
        (StatusFamily::LibraryScan, true),
        (StatusFamily::Follow, false),
        (StatusFamily::Publish, false),
        (StatusFamily::Cache, false),
        (StatusFamily::Job, true),
    ] {
        let mut log = StatusLog::default();
        log.error(family, "failed".into());
        log.document_replaced();
        assert_eq!(log.cur().is_some(), stays, "{family:?}");
    }
}

const fn error(line: &str) -> StatusMessage<'_> {
    StatusMessage {
        severity: Severity::Error,
        line,
    }
}
