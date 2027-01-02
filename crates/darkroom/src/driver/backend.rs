//! [`Backend`]: what a driver runs the editor through, each verb written once over palantir's
//! [`AgentWindow`]. `crates/darkroom/AGENTS.md`, "The editor harness", "One driver, two backends".

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{slice, thread};

use palantir::{AgentWindow, AppQuery, AppRead, InspectedWidget, PlayError};

use crate::driver::action::Play;
use crate::driver::error::DriverError;
use crate::driver::offscreen::Offscreen;
use crate::driver::shot::{EditorRegion, ShotCapture};
use crate::driver::window_link::WindowLink;
use crate::gui::app::{App, UnsavedEdits};

/// How long a wait on the window's background work sleeps between two looks at the app.
const WINDOW_POLL: Duration = Duration::from_millis(5);

/// How long a step waits for the editor to settle, its work off the frame landed, in real time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WorkBound {
    /// While the work brings no frame, as its progress and its end do.
    pub(crate) stalled: Duration,
    pub(crate) total: Duration,
}

impl WorkBound {
    const STEP: Self = Self {
        stalled: Duration::from_secs(30),
        total: Duration::from_mins(10),
    };
}

/// The two places the editor runs: offscreen on the driver's thread, or in the desktop window on
/// the main thread. Each verb refuses once the editor is gone, by [`Self::running`], before it and
/// after: a quit it met says so in place of what the window then failed with.
#[derive(Debug)]
pub(crate) enum Backend {
    /// Boxed: it holds a whole app and its window, kilobytes the enum need not carry inline.
    Offscreen(Box<Offscreen>),
    Window(WindowLink),
}

impl Backend {
    /// Refuse to go on once the editor quit, or its window is gone otherwise: the session ends with
    /// it.
    pub(crate) fn running(&self) -> Result<(), DriverError> {
        if self.has_quit() {
            return Err(DriverError::Quit);
        }
        match self {
            Self::Window(window) if !window.is_open() => Err(DriverError::WindowClosed),
            Self::Window(_) | Self::Offscreen(_) => Ok(()),
        }
    }

    pub(crate) fn has_quit(&self) -> bool {
        let quit = match self {
            Self::Offscreen(offscreen) => offscreen.app().quit_flag(),
            Self::Window(window) => window.quit_flag(),
        };
        quit.is_raised()
    }

    /// What the window `answered` to `step`, unless the editor ended meanwhile.
    fn answer<R>(&self, step: &str, answered: Result<R, PlayError>) -> Result<R, DriverError> {
        self.running()?;
        answered.map_err(|error| DriverError::played(step, error))
    }

    /// `f`, which reads the app, against the app and the frame it last ran. It asks no frame, so a
    /// hidden window answers and its next settle ends as it would have.
    pub(crate) fn read<R: Send + 'static>(
        &mut self,
        f: impl AppRead<App, R>,
    ) -> Result<R, DriverError> {
        self.running()?;
        let answered = match self {
            Self::Offscreen(offscreen) => offscreen.session().read(f),
            Self::Window(window) => window.remote().read(f),
        };
        self.answer("the read", answered)
    }

    /// `f`, run as an update of the app between two frames.
    /// The next frame records, so the next settle shows what `f` changed. A panic in `f` on the
    /// window's thread ends the process, as any panic there does.
    pub(crate) fn with_app<R: Send + 'static>(
        &mut self,
        f: impl AppQuery<App, R>,
    ) -> Result<R, DriverError> {
        self.running()?;
        let answered = match self {
            Self::Offscreen(offscreen) => offscreen.session().query(f),
            Self::Window(window) => window.remote().query(f),
        };
        self.answer("the query", answered)
    }

    /// Drop the dialog answers no dialog took; how many there were. A window that does not answer
    /// in time drops them once its thread goes on, as one left would answer the person's own dialog.
    pub(crate) fn drop_unanswered(&mut self) -> Result<usize, DriverError> {
        let dropped = self.with_app(|app, _, _| app.dialogs_mut().drop_unanswered());
        if dropped.is_err()
            && let Self::Window(window) = self
        {
            window.drop_unanswered_later();
        }
        dropped
    }

    /// Play `action` as palantir plays it, settling after each step, and wait the work it started
    /// out; the frames it recorded.
    pub(crate) fn play(&mut self, action: &Play) -> Result<u32, DriverError> {
        self.running()?;
        let start = Instant::now();
        let action = slice::from_ref(action);
        let played = match self {
            Self::Offscreen(offscreen) => offscreen.painting_session()?.play(action),
            Self::Window(window) => window.remote().play(action),
        };
        let step = format!("{:?}", action[0]);
        let frames = self.answer(&step, played.map_err(|failed| failed.source))?;
        Ok(frames + self.land_work(&step, start, WorkBound::STEP)?)
    }

    /// The visible interactive widgets of the last frame whose text contains `filter`, ignoring
    /// case, in paint order, as palantir lists them.
    pub(crate) fn widgets(
        &mut self,
        filter: Option<&str>,
    ) -> Result<Vec<InspectedWidget>, DriverError> {
        self.running()?;
        let answered = match self {
            Self::Offscreen(offscreen) => offscreen.session().widgets(filter),
            Self::Window(window) => window.remote().widgets(filter),
        };
        self.answer("the widget list", answered)
    }

    /// Sleep until background work may have posted a result, or `timeout` passes; whether it may
    /// have: offscreen, whether the app's wake came; the window's frames run themselves, so a
    /// moment of its real time, after which it may. A hidden window is refused, as it runs no frame
    /// to take a result in.
    pub(crate) fn wait_wake(&self, timeout: Duration) -> Result<bool, DriverError> {
        match self {
            Self::Offscreen(offscreen) => Ok(offscreen.wait_wake(timeout)),
            Self::Window(window) if window.is_hidden() => Err(DriverError::WindowHidden),
            Self::Window(_) => {
                thread::sleep(WINDOW_POLL.min(timeout));
                Ok(true)
            }
        }
    }

    /// Lose the device the editor paints with, as a GPU hang does; the next frame paints on a new
    /// one. In the window every window of the app loses it.
    pub(crate) fn lose_device(&mut self) -> Result<(), DriverError> {
        self.running()?;
        let lost = match self {
            Self::Offscreen(offscreen) => offscreen.lose_device(),
            Self::Window(window) => window.remote().lose_device(),
        };
        self.answer("the device loss", lost)
    }

    /// Frames until the window settles and no work of the editor runs off the frame
    /// ([`App::is_busy`]), bounded; how many. Every step ends here or in [`Self::play`], so no call
    /// goes on past a quit.
    pub(crate) fn settle(&mut self, step: &str) -> Result<u32, DriverError> {
        self.settle_in(step, WorkBound::STEP)
    }

    /// [`Self::settle`] for at most `limit` of real time; whether the editor settled in it.
    pub(crate) fn settle_within(
        &mut self,
        step: &str,
        limit: Duration,
    ) -> Result<bool, DriverError> {
        let bound = WorkBound {
            stalled: limit,
            total: limit,
        };
        match self.settle_in(step, bound) {
            Ok(_) => Ok(true),
            Err(DriverError::UnsettledInTime { .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn settle_in(&mut self, step: &str, bound: WorkBound) -> Result<u32, DriverError> {
        let start = Instant::now();
        let frames = self.settle_window(step, start, bound.total)?;
        Ok(frames + self.land_work(step, start, bound)?)
    }

    /// Wait until no work of the editor runs off the frame, settling the window after each wake,
    /// within `bound` from `start`; the frames recorded.
    fn land_work(
        &mut self,
        step: &str,
        start: Instant,
        bound: WorkBound,
    ) -> Result<u32, DriverError> {
        let mut progressed = Instant::now();
        let mut seen = None;
        let mut frames = 0;
        loop {
            let (busy, shown) =
                self.read(|app, frame| (app.is_busy(), frame.record_frame_idx()))?;
            if !busy {
                return Ok(frames);
            }
            let now = Instant::now();
            if seen != Some(shown) {
                seen = Some(shown);
                progressed = now;
            }
            let waited = now - start;
            let left = bound
                .stalled
                .saturating_sub(now - progressed)
                .min(bound.total.saturating_sub(waited));
            if left.is_zero() {
                return Err(DriverError::UnsettledInTime {
                    step: step.to_string(),
                    waited,
                });
            }
            // A settle offscreen records a frame of its own, which is no progress of the work.
            if self.wait_wake(left)? {
                frames += self.settle_window(step, start, bound.total)?;
            }
        }
    }

    /// palantir's settle, which knows of no work off the frame: frames until one that saw every
    /// sent event asks no repaint, no screenshot is on its way back and no wake waits, until
    /// `total` has passed since `start`.
    fn settle_window(
        &mut self,
        step: &str,
        start: Instant,
        total: Duration,
    ) -> Result<u32, DriverError> {
        self.running()?;
        let limit = total.saturating_sub(start.elapsed());
        let settled = match self {
            Self::Offscreen(offscreen) => offscreen.painting_session()?.settle_within(limit),
            Self::Window(window) => window.remote().settle_within(limit),
        };
        let settled = settled.map_err(|error| match error {
            PlayError::UnsettledInTime { .. } => PlayError::UnsettledInTime {
                waited: start.elapsed(),
            },
            error => error,
        });
        self.answer(step, settled)
    }

    /// Open `document`, an absolute path, or a new document for none, in place of the open one, as
    /// File ▸ Open and File ▸ New do; the runs asked for before it, read where it opens, as a later
    /// frame asks for its own. Unsaved edits are refused in the window, which a person may have
    /// made, a value typed in a field and not entered among them, and discarded offscreen, where
    /// only the driver did.
    pub(crate) fn open(&mut self, document: Option<PathBuf>) -> Result<u64, DriverError> {
        let unsaved = match self {
            Self::Offscreen(_) => UnsavedEdits::Discard,
            Self::Window(_) => UnsavedEdits::Refuse,
        };
        if unsaved == UnsavedEdits::Refuse {
            // An open field holds the focus, so with none there is no edit to wait for.
            let focused = self.with_app(|_, window, commands| {
                commands.commit_edit();
                window.focused().is_some()
            })?;
            if focused {
                self.settle("the commit of the open edit")?;
            }
        }
        let opened = self.with_app(move |app, _, _| {
            match &document {
                Some(document) => app.open_driven(document, unsaved),
                None => app.new_driven(unsaved),
            }
            .map(|()| app.runs_asked())
        })?;
        Ok(opened?)
    }

    /// A capture of `region`, as a later frame paints it.
    pub(crate) fn shot(
        &mut self,
        region: &EditorRegion,
        max_side: NonZeroU32,
    ) -> Result<ShotCapture, DriverError> {
        self.running()?;
        let captured = match self {
            Self::Offscreen(offscreen) => {
                ShotCapture::take(&mut offscreen.painting_session()?, region, max_side)
            }
            Self::Window(window) => ShotCapture::take(window.remote(), region, max_side),
        };
        self.running()?;
        captured
    }
}
