//! The user-facing outcome log shared by every frontend: the last failure or warning as a sticky
//! slot, shown in the status bar until a success of the same family clears it.
//!
//! **`tracing` is the record.** Every entry is emitted through it, so nothing here keeps a
//! history. A worker report's entry is emitted as the worker posts it and parked later through
//! [`StatusLog::park_error`]. The history beside the slot is `cfg(test)` only, so a test can
//! assert which failures a path reported, and how many.

/// What a failure, or the success that clears it, is about. A success clears only its own
/// family's failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StatusFamily {
    /// Compiling and running the graph.
    Run,
    /// Loading and saving the document.
    Document,
    /// Reading and writing the preferences file.
    Preferences,
    /// Setting a node input from a dialog's pick.
    Edit,
    /// Copying or saving an image of the window.
    View,
    /// Reading the library folder, and publishing to it.
    Library,
    /// Packing resources and exporting a compound, off the frame.
    Job,
}

impl StatusFamily {
    /// Whether what it says is of the open document. A job is not: an export outlives the swap.
    const fn of_document(self) -> bool {
        match self {
            Self::Run | Self::Document | Self::Edit => true,
            Self::Preferences | Self::View | Self::Library | Self::Job => false,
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
    pub(crate) severity: Severity,
    pub(crate) line: &'a str,
}

#[derive(Debug, Default)]
pub(crate) struct StatusLog {
    slot: Option<StatusEntry>,
    /// Every failure reported, oldest first, which only tests read; gated, as a field cannot move
    /// to the end of the file.
    #[cfg(test)]
    lines: Vec<String>,
}

#[derive(Debug)]
struct StatusEntry {
    family: StatusFamily,
    severity: Severity,
    line: String,
}

impl StatusLog {
    /// Record a failure: error-logged through `tracing` and parked in the sticky slot.
    pub(crate) fn error(&mut self, family: StatusFamily, line: String) {
        log_error(&line);
        self.park_error(family, line);
    }

    /// Park a failure that [`log_error`] logged where it happened, such as a worker report.
    pub(crate) fn park_error(&mut self, family: StatusFamily, line: String) {
        self.park(family, Severity::Error, line);
    }

    /// Record something the user has to know that is not a failure: logged as a warning and
    /// parked like a failure.
    pub(crate) fn warn(&mut self, family: StatusFamily, line: String) {
        tracing::warn!(target: "darkroom::status", "{line}");
        self.park(family, Severity::Warning, line);
    }

    fn park(&mut self, family: StatusFamily, severity: Severity, line: String) {
        #[cfg(test)]
        self.lines.push(line.clone());
        self.slot = Some(StatusEntry {
            family,
            severity,
            line,
        });
    }

    /// Record a success: it clears the slot only when the line there is of the same family.
    pub(crate) fn succeeded(&mut self, family: StatusFamily) {
        if self
            .slot
            .as_ref()
            .is_some_and(|entry| entry.family == family)
        {
            self.slot = None;
        }
    }

    /// Drop a line about the document that was open: another took its place.
    pub(crate) fn document_replaced(&mut self) {
        self.slot.take_if(|entry| entry.family.of_document());
    }

    pub(crate) fn cur(&self) -> Option<StatusMessage<'_>> {
        self.slot.as_ref().map(|entry| StatusMessage {
            severity: entry.severity,
            line: &entry.line,
        })
    }
}

/// Log `line` as [`StatusLog::error`] logs it, for a failure parked later through
/// [`StatusLog::park_error`].
pub(crate) fn log_error(line: &str) {
    tracing::error!(target: "darkroom::status", "{line}");
}

#[cfg(test)]
pub(crate) mod internals {
    use crate::core::status_log::StatusLog;

    impl StatusLog {
        pub(crate) fn lines(&self) -> impl Iterator<Item = &str> {
            self.lines.iter().map(String::as_str)
        }
    }
}

#[cfg(test)]
mod tests;
