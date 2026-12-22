//! [`FrameStep`]: what a decoded frame goes through before its checks and statistics.

use std::convert::Infallible;
use std::fmt::Debug;

/// A step each decoded frame of a run takes before its checks and statistics, given the frame's
/// index: the subtraction of a calibration master, for one. A frame through a step is not what its
/// source decodes to, so its decode is what a kept cache commits, never the frame; a run with no
/// step takes each frame as the planes the decode cache keeps for it.
pub(crate) trait FrameStep<I>: Sync + Debug {
    /// Why the step could not be taken on a frame.
    type Error;

    fn apply(&self, idx: usize, image: &mut I) -> Result<(), Self::Error>;
}

/// The step no run takes: a run with no step names it as its step's type.
impl<I> FrameStep<I> for Infallible {
    type Error = Self;

    fn apply(&self, _idx: usize, _image: &mut I) -> Result<(), Self> {
        match *self {}
    }
}
