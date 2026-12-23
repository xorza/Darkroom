//! [`FrameRegistration`]: how one light registered to the alignment reference.

use glam::IVec2;

use crate::pipeline::drop_reason::DropReason;
use crate::registration::registration_result::RegistrationResult;
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;

#[derive(Debug, Clone)]
pub enum FrameRegistration {
    /// The light whose pixel grid the master takes.
    Reference {
        /// The light's pixel the master's first pixel is: zero but for a master of another
        /// [`Framing`](crate::Framing).
        origin: IVec2,
    },
    Registered {
        /// The warp the light was resampled through, from the master's pixels to the light's;
        /// boxed, as its SIP correction would size every record.
        warp: Box<WarpTransform>,
        inliers: usize,
        /// Their RMS residual, in pixels.
        rms_error: f64,
    },
    /// Left out of the stack.
    Dropped(DropReason),
}

impl FrameRegistration {
    /// As `registration` found it, on a master whose first pixel is `origin` of the grid it
    /// registered to.
    pub(super) fn registered(registration: RegistrationResult, origin: IVec2) -> Self {
        Self::Registered {
            inliers: registration.matches().len(),
            rms_error: registration.rms_error_px(),
            warp: Box::new(registration.into_warp().onto(origin)),
        }
    }

    pub const fn is_stacked(&self) -> bool {
        !matches!(self, Self::Dropped(_))
    }

    /// The warp from the master's pixels to the light's; `None` for a light left out.
    pub fn warp(&self) -> Option<WarpTransform> {
        match self {
            Self::Reference { origin } => {
                Some(WarpTransform::from(Transform::identity()).onto(*origin))
            }
            Self::Registered { warp, .. } => Some((**warp).clone()),
            Self::Dropped(_) => None,
        }
    }
}
