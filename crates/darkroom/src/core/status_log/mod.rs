//! The user-facing outcome log shared by every frontend: the last failure or warning of each
//! family, which stands until a success of its family clears it or a person closes it. The window
//! shows each as a note at its lower left.
//! As each of VS Code's diagnostic collections is cleared alone
//! ([API](https://code.visualstudio.com/api/references/vscode-api#DiagnosticCollection)). Refused:
//! one slot, where an unrelated success erased a failed save.
//!
//! **A warning leaves by itself, an error does not**: what a warning tells is done, and what an error
//! tells is still to do. The pointer over a note holds the warnings, as a reader takes their own time
//! ([WCAG 2.2.1](https://www.w3.org/WAI/WCAG22/Understanding/timing-adjustable.html)).
//!
//! **`tracing` is the record.** Every entry is emitted through it, so nothing here keeps a
//! history. A worker report's entry is emitted as the worker posts it and parked later through
//! [`StatusLog::park_error`]. The history beside what stands is `cfg(test)` only, so a test can
//! assert which failures a path reported, and how many.

use std::time::Duration;

use scenarium::ProgramId;

/// How long a warning stands once shown: ten seconds, the longest a passing message stays in
/// [Material's snackbar](https://m3.material.io/components/snackbar/guidelines).
const WARNING_LIFE: Duration = Duration::from_secs(10);

/// What a failure, or the success that clears it, is about. A success clears only its own
/// family's failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StatusFamily {
    /// Compiling and running the graph.
    Run,
    /// Clearing a node's cache, saving it to disk and pruning the store.
    Cache,
    /// Loading and saving the document.
    Document,
    /// Reading and writing the preferences file.
    Preferences,
    /// Setting a node input from a dialog's pick.
    Edit,
    /// Copying or saving an image of the window.
    View,
    /// Reading the library folder.
    LibraryScan,
    /// Updating the document's compounds that follow the library.
    Follow,
    /// Publishing a compound of the document to the library folder.
    Publish,
    /// A file job: a pack, an export, or an archive that unpacks.
    Job,
    /// Writing this session's recovery copy and reading those of crashed ones.
    Recovery,
}

impl StatusFamily {
    /// Whether what it says is of the open document. A job is not: an export outlives the swap.
    const fn of_document(self) -> bool {
        match self {
            Self::Run
            | Self::Cache
            | Self::Document
            | Self::Edit
            | Self::Follow
            | Self::Publish => true,
            Self::Preferences | Self::View | Self::LibraryScan | Self::Job | Self::Recovery => {
                false
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Severity {
    Error,
    /// Something the user has to know that is not a failure, such as what a load repaired.
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StatusMessage<'a> {
    pub(crate) family: StatusFamily,
    pub(crate) severity: Severity,
    pub(crate) line: &'a str,
    /// The node to look at first, of a run's message.
    pub(crate) cause: Option<ProgramId>,
}

#[derive(Debug, Default)]
pub(crate) struct StatusLog {
    /// The last of each family that no success cleared, one a family at most, the latest last.
    standing: Vec<StatusEntry>,
}

#[derive(Debug)]
struct StatusEntry {
    family: StatusFamily,
    severity: Severity,
    line: String,
    cause: Option<ProgramId>,
    /// The UI time its life counts from; `None` until [`StatusLog::age`] first sees it.
    since: Option<Duration>,
}

impl StatusEntry {
    const fn message(&self) -> StatusMessage<'_> {
        StatusMessage {
            family: self.family,
            severity: self.severity,
            line: self.line.as_str(),
            cause: self.cause,
        }
    }
}

impl StatusLog {
    /// Record a failure: error-logged through `tracing` and parked.
    pub(crate) fn error(&mut self, family: StatusFamily, line: String) {
        log_error(&line);
        self.park_error(family, line);
    }

    /// Park a failure that [`log_error`] logged where it happened, such as a worker report.
    pub(crate) fn park_error(&mut self, family: StatusFamily, line: String) {
        self.park(family, Severity::Error, line, None);
    }

    /// Park what a completed run left to look at, `cause` first. The worker logged each node's
    /// failure.
    pub(crate) fn park_run(&mut self, severity: Severity, line: String, cause: Option<ProgramId>) {
        self.park(StatusFamily::Run, severity, line, cause);
    }

    /// Record something the user has to know that is not a failure: logged as a warning and
    /// parked like a failure.
    pub(crate) fn warn(&mut self, family: StatusFamily, line: String) {
        tracing::warn!(target: "darkroom::status", "{line}");
        self.park(family, Severity::Warning, line, None);
    }

    /// Warn of each of `lines` in one note, as a family has one; of none, nothing.
    pub(crate) fn warn_lines<const N: usize>(
        &mut self,
        family: StatusFamily,
        lines: [Option<String>; N],
    ) {
        let lines: Vec<String> = lines.into_iter().flatten().collect();
        if !lines.is_empty() {
            self.warn(family, lines.join("; "));
        }
    }

    fn park(
        &mut self,
        family: StatusFamily,
        severity: Severity,
        line: String,
        cause: Option<ProgramId>,
    ) {
        self.clear(family);
        self.standing.push(StatusEntry {
            family,
            severity,
            line,
            cause,
            since: None,
        });
    }

    /// Take down what stands of `family`, as a success of it does, and what stood before shows again.
    pub(crate) fn clear(&mut self, family: StatusFamily) {
        self.standing.retain(|entry| entry.family != family);
    }

    /// Drop each line about the document that was open: another took its place.
    pub(crate) fn document_replaced(&mut self) {
        self.standing.retain(|entry| !entry.family.of_document());
    }

    /// Take down each warning whose life is over at `now`, the frame's UI time. While `held`, a
    /// reader is over the notes, so every life starts over.
    pub(crate) fn age(&mut self, now: Duration, held: bool) {
        self.standing.retain_mut(|entry| {
            let since = *entry.since.get_or_insert(now);
            if held {
                entry.since = Some(now);
            }
            held || entry.severity == Severity::Error || now.saturating_sub(since) < WARNING_LIFE
        });
    }

    /// How long from `now` until the next warning leaves; `None` with none standing.
    pub(crate) fn next_leave(&self, now: Duration) -> Option<Duration> {
        self.standing
            .iter()
            .filter(|entry| entry.severity == Severity::Warning)
            .map(|entry| (entry.since.unwrap_or(now) + WARNING_LIFE).saturating_sub(now))
            .min()
    }

    /// What stands, the latest last.
    pub(crate) fn standing(&self) -> impl ExactSizeIterator<Item = StatusMessage<'_>> {
        self.standing.iter().map(StatusEntry::message)
    }
}

/// Log `line` as [`StatusLog::error`] logs it, for a failure parked later through
/// [`StatusLog::park_error`].
pub(crate) fn log_error(line: &str) {
    tracing::error!(target: "darkroom::status", "{line}");
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::core::status_log::{StatusEntry, StatusLog, StatusMessage};

    impl StatusLog {
        /// The latest that stands.
        pub(crate) fn cur(&self) -> Option<StatusMessage<'_>> {
            self.standing.last().map(StatusEntry::message)
        }
    }
}

#[cfg(test)]
mod tests;
