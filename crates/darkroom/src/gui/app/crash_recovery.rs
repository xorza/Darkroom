//! [`CrashRecovery`]: the copy of this session's unsaved work, and the question about those crashed
//! sessions left.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use common::ErrorChain;
use palantir::Commands;
use scenarium::Library;

use crate::core::document::read_document::ReadDocument;
use crate::core::open_document::OpenDocument;
use crate::core::recovery::recovery_file::RecoveryFile;
use crate::core::recovery::{OpenedRecovery, Recovery};
use crate::core::status_log::{StatusFamily, StatusLog};
use crate::core::wake::Wake;
use crate::gui::app::recover_dialog::RecoverPrompt;
use crate::gui::frame::dialog_choice::RecoverChoice;
use crate::gui::ui_action::UiAction;

/// The recovery copies as a launch takes them.
#[derive(Debug)]
pub(crate) struct RecoveryInputs {
    pub(crate) folder: PathBuf,
    pub(crate) left: LeftCopies,
}

/// What a launch does with the copies crashed sessions left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LeftCopies {
    /// Ask the person about each.
    Offer,
    /// Leave them to the next launch that offers them.
    Leave,
}

/// Dropped as the session ends, so nothing writes a copy after.
#[derive(Debug)]
pub(super) struct CrashRecovery {
    own: Recovery,
    /// Asked while no dialog of the document is up. Not the document's: a person who opens their
    /// file from the desktop after a crash is still asked.
    prompt: Option<RecoverPrompt>,
}

impl CrashRecovery {
    /// `None` where the folder cannot be used. A copy that does not read is not offered: `status`
    /// says so, and the log names each.
    pub(super) fn open(
        inputs: &RecoveryInputs,
        wake: &Wake,
        status: &mut StatusLog,
    ) -> Option<Self> {
        let OpenedRecovery {
            recovery,
            left,
            unread,
        } = match Recovery::open(&inputs.folder, Arc::clone(wake)) {
            Ok(opened) => opened,
            Err(error) => {
                status.error(
                    StatusFamily::Recovery,
                    format!(
                        "unsaved work has no recovery copy in this session: {}",
                        ErrorChain::new(&error)
                    ),
                );
                return None;
            }
        };
        for copy in &unread {
            tracing::warn!(target: "darkroom::recovery", "{}", ErrorChain::new(copy));
        }
        let folder = inputs.folder.display();
        match unread.len() {
            0 => {}
            1 => status.warn(
                StatusFamily::Recovery,
                format!("1 recovery copy in {folder} was not read"),
            ),
            count => status.warn(
                StatusFamily::Recovery,
                format!("{count} recovery copies in {folder} were not read"),
            ),
        }
        let prompt = match inputs.left {
            LeftCopies::Offer => RecoverPrompt::new(left),
            // Their claims go with them, and the files stay.
            LeftCopies::Leave => None,
        };
        Some(Self {
            own: recovery,
            prompt,
        })
    }

    pub(super) const fn prompt(&self) -> Option<&RecoverPrompt> {
        self.prompt.as_ref()
    }

    /// Take the answer to the question that is up. What a restored copy holds comes back, to open
    /// unsaved as it was.
    pub(super) fn answer(
        &mut self,
        choice: RecoverChoice,
        commands: &mut Commands<UiAction>,
    ) -> Option<RecoveryFile<ReadDocument>> {
        let prompt = self.prompt.take()?;
        match choice {
            RecoverChoice::Later => None,
            RecoverChoice::Discard => {
                self.prompt = prompt.discard();
                if self.prompt.is_some() {
                    commands.focus(RecoverPrompt::default_wid());
                }
                None
            }
            RecoverChoice::Restore => Some(self.own.restore(prompt.into_asked())),
        }
    }

    /// Write the copy of `open` where it is due, and say how the last write ended.
    pub(super) fn tick(
        &mut self,
        open: &OpenDocument,
        library: &Library,
        now: Duration,
        status: &mut StatusLog,
    ) {
        match self.own.tick(open, library, now) {
            None => {}
            Some(Ok(())) => status.clear(StatusFamily::Recovery),
            Some(Err(error)) => status.error(
                StatusFamily::Recovery,
                format!(
                    "the recovery copy was not written: {}",
                    ErrorChain::new(&error)
                ),
            ),
        }
    }

    /// See [`Recovery::due`].
    pub(super) fn due(&self, open: &OpenDocument, now: Duration) -> Option<Duration> {
        self.own.due(open, now)
    }

    /// Remove this session's copy: its unsaved work was saved or given up.
    pub(super) fn remove(&mut self) {
        self.own.remove();
    }
}

#[cfg(test)]
mod test_internals {
    use crate::core::recovery::Recovery;
    use crate::gui::app::crash_recovery::CrashRecovery;

    impl CrashRecovery {
        pub(crate) const fn own_mut(&mut self) -> &mut Recovery {
            &mut self.own
        }
    }
}
