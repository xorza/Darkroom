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
    assert_eq!(
        log.cur(),
        Some(error(StatusFamily::Run, "compile failed: b"))
    );
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["save failed: a", "compile failed: b"]
    );

    // What the later one hid still stands, and a family's next line takes the place of its last.
    log.clear(StatusFamily::Run);
    assert_eq!(
        log.cur(),
        Some(error(StatusFamily::Document, "save failed: a"))
    );
    log.error(StatusFamily::Run, "compile failed: c".into());
    log.error(StatusFamily::Document, "save failed: d".into());
    assert_eq!(
        log.cur(),
        Some(error(StatusFamily::Document, "save failed: d"))
    );
    log.clear(StatusFamily::Document);
    assert_eq!(
        log.cur(),
        Some(error(StatusFamily::Run, "compile failed: c"))
    );
    log.clear(StatusFamily::Run);
    assert_eq!(log.cur(), None);
}

/// A success clears its own family's failure and nothing else: a finished run leaves a failed
/// save on the bar, and a save clears it.
#[test]
fn a_success_clears_only_its_own_familys_failure() {
    let mut log = StatusLog::default();
    log.error(StatusFamily::Document, "save failed: disk full".into());

    for other in [StatusFamily::Run, StatusFamily::Preferences] {
        log.clear(other);
        assert_eq!(
            log.cur(),
            Some(error(StatusFamily::Document, "save failed: disk full")),
            "{other:?} success"
        );
    }
    log.clear(StatusFamily::Document);
    assert_eq!(log.cur(), None);

    // A success with nothing on the bar is a no-op.
    log.clear(StatusFamily::Run);
    assert_eq!(log.cur(), None);

    // A warning parks as a failure does, painted as a warning, and its family's success clears it.
    log.warn(StatusFamily::Document, "the load made 2 repair(s)".into());
    assert_eq!(
        log.cur(),
        Some(StatusMessage {
            family: StatusFamily::Document,
            severity: Severity::Warning,
            line: "the load made 2 repair(s)",
            cause: None,
        })
    );
    log.clear(StatusFamily::Document);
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

const fn error(family: StatusFamily, line: &str) -> StatusMessage<'_> {
    StatusMessage {
        family,
        severity: Severity::Error,
        line,
        cause: None,
    }
}

/// A warning leaves ten seconds after the update that first saw it, not after it was parked, and
/// ten after the pointer left the notes; an error outlives any time.
#[test]
fn a_warning_leaves_in_its_time_and_an_error_stays() {
    let mut log = StatusLog::default();
    let at = Duration::from_millis;
    log.error(StatusFamily::Document, "save failed".into());
    assert_eq!(log.next_leave(at(0)), None, "an error does not leave");
    log.warn(StatusFamily::Follow, "updated 1".into());
    let standing = |log: &StatusLog| log.standing().map(|m| m.family).collect::<Vec<_>>();
    let both = [StatusFamily::Document, StatusFamily::Follow];

    log.age(at(5_000), false);
    assert_eq!(log.next_leave(at(5_000)), Some(at(10_000)));
    log.age(at(14_999), false);
    assert_eq!(standing(&log), both);
    assert_eq!(log.next_leave(at(14_999)), Some(at(1)));
    log.age(at(20_000), true);
    assert_eq!(standing(&log), both, "held");
    assert_eq!(log.next_leave(at(20_000)), Some(at(10_000)));
    log.age(at(29_999), false);
    assert_eq!(standing(&log), both);
    log.age(at(30_000), false);
    assert_eq!(standing(&log), [StatusFamily::Document]);
    assert_eq!(log.next_leave(at(30_000)), None);
}
