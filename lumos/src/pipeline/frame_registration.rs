//! [`FrameRegistration`]: how one light registered to the alignment reference.

use crate::registration::error::RegistrationError;
use crate::registration::warp_transform::WarpTransform;

#[derive(Debug, Clone)]
pub enum FrameRegistration {
    Reference,
    Registered {
        /// The warp the light was resampled through, from reference to light coordinates; boxed,
        /// as its SIP correction would size every record.
        warp: Box<WarpTransform>,
        inliers: usize,
        /// Their RMS residual, in pixels.
        rms_error: f64,
    },
    /// Left out of the stack: why registration refused it.
    Dropped(RegistrationError),
}

impl FrameRegistration {
    pub const fn is_stacked(&self) -> bool {
        !matches!(self, Self::Dropped(_))
    }
}
