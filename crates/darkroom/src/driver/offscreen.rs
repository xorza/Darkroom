//! [`Offscreen`]: the editor on the driver's own thread, in palantir's [`Harness`], a window with
//! no desktop on a stepped clock.

use std::time::Duration;

use glam::UVec2;
use palantir::{
    AgentWindow, Gpu, Harness, HarnessDepth, HarnessSession, PlayError, PowerPreference,
    RequestedGpu,
};

use crate::driver::error::DriverError;
use crate::driver::{BACKGROUND_WAIT, DisplayKind, SETTLE_FRAMES, SessionConfig};
use crate::gui::app::{App, LaunchInputs};
use crate::gui::ui_action::UiAction;

/// The UI time one frame takes, as the harness's own settle steps it.
const FRAME: Duration = Duration::from_nanos(16_666_667);

/// The app and the window it runs in.
#[derive(Debug)]
pub(crate) struct Offscreen {
    app: App,
    /// What the window paints with, which a lost device's replacement opens again.
    display: DisplayKind,
    /// Boxed: it holds a whole `Ui`, kilobytes a driver need not carry inline.
    harness: Box<Harness<UiAction>>,
}

/// A window of `size` on a device that makes textures up to `limit` per side, which a smaller
/// adapter than a desktop's can refuse.
pub(super) fn check_window(size: UVec2, limit: u32) -> Result<(), DriverError> {
    if size.max_element() > limit {
        return Err(DriverError::WindowTooLarge { size, limit });
    }
    Ok(())
}

impl Offscreen {
    /// An app on an empty document in a window `config` describes, or the error of a GPU display
    /// on a machine with no usable adapter.
    pub(crate) fn new(config: SessionConfig) -> Result<Self, DriverError> {
        let depth = match open_gpu(config.display, config.size)? {
            Some(gpu) => HarnessDepth::gpu(gpu),
            None => HarnessDepth::Record,
        };
        // The harness's own settles step a frame as this driver's do.
        let harness = Box::new(
            Harness::builder(config.size)
                .actions::<UiAction>()
                .system_scale(config.scale)
                .frame_dt(FRAME)
                .settle_frames(SETTLE_FRAMES)
                .background_wait(BACKGROUND_WAIT)
                .depth(depth)
                .build(),
        );
        let app = App::new(
            harness.assets(),
            harness.window().waker(),
            LaunchInputs::offscreen(),
        );
        Ok(Self {
            app,
            display: config.display,
            harness,
        })
    }

    pub(crate) const fn app(&self) -> &App {
        &self.app
    }

    pub(crate) fn session(&mut self) -> HarnessSession<'_, App> {
        self.harness.session(&mut self.app)
    }

    /// [`Self::session`] on a device that draws: a lost one is replaced first, through the call
    /// the start made, as a window's host replaces it before its next frame.
    /// `crates/darkroom/AGENTS.md`, "The editor harness", "A lost device is replaced offscreen
    /// too".
    pub(crate) fn painting_session(&mut self) -> Result<HarnessSession<'_, App>, DriverError> {
        if self.harness.is_device_lost() {
            // The window keeps its size on the new device, which must hold a texture of it.
            let size = self.harness.window().display().physical_size();
            let gpu = open_gpu(self.display, size)?.expect("a lost device was a GPU display's");
            self.harness.recover(gpu);
        }
        Ok(self.session())
    }

    /// Lose the window's device, as a GPU hang does; the next painting session replaces it.
    pub(crate) fn lose_device(&mut self) -> Result<(), PlayError> {
        #[cfg(feature = "internals")]
        assert!(
            !matches!(self.display, DisplayKind::TestGpu),
            "a test that loses the device takes DisplayKind::IsolatedTestGpu: the shared one is \
             every test's"
        );
        self.session().lose_device()
    }

    pub(crate) fn wait_wake(&self, timeout: Duration) {
        self.harness.wait_for_wake(timeout);
    }
}

/// The device `display` paints with, opened as the start and each replacement of a lost one open
/// it, or none for a display that paints nothing; refused when the window is past what it holds.
fn open_gpu(display: DisplayKind, size: UVec2) -> Result<Option<Gpu>, DriverError> {
    let gpu = match display {
        DisplayKind::Gpu => RequestedGpu::headless(PowerPreference::HighPerformance)?.gpu,
        #[cfg(feature = "internals")]
        #[expect(clippy::absolute_paths, reason = "a gated arm takes no gated import")]
        DisplayKind::TestGpu => palantir::internals::headless_test_gpu().handles(),
        #[cfg(feature = "internals")]
        #[expect(clippy::absolute_paths, reason = "a gated arm takes no gated import")]
        DisplayKind::IsolatedTestGpu => palantir::internals::isolated_headless_test_gpu().handles(),
        #[cfg(feature = "internals")]
        DisplayKind::Cpu => return Ok(None),
    };
    check_window(size, gpu.max_texture_dimension().get())?;
    Ok(Some(gpu))
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::driver::offscreen::Offscreen;
    use palantir::{Harness, ShownFrame};

    use crate::gui::app::App;
    use crate::gui::ui_action::UiAction;

    impl Offscreen {
        /// `f` against the app and the frame it last ran, for a test that reads what no report says.
        pub(crate) fn with_app<R>(&self, f: impl FnOnce(&App, ShownFrame<'_>) -> R) -> R {
            f(&self.app, self.harness.shown())
        }

        pub(crate) const fn harness_mut(&mut self) -> &mut Harness<UiAction> {
            &mut self.harness
        }

        pub(crate) fn is_device_lost(&self) -> bool {
            self.harness.is_device_lost()
        }
    }
}
