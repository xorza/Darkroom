//! [`WarpTransform`]: a transform and its distortion, as a warp applies them, and the inverse it
//! hands out.

pub(crate) mod inverse_warp;
pub(crate) mod warp_footprint;

use glam::{DMat2, DVec2, IVec2};

use crate::registration::distortion::sip::SipPolynomial;
use crate::registration::transform::Transform;
use crate::registration::warp_transform::inverse_warp::InverseWarp;

/// A linear transform under an optional SIP distortion correction, as a warp applies them: from
/// each output pixel `p`, which is `r = p + origin` of the reference, the source coordinate
/// `linear.apply(sip.correct(r))`, or `linear.apply(r)` with no correction. One value, so a warp
/// cannot leave the correction or the origin out.
#[derive(Debug, Clone)]
pub struct WarpTransform {
    origin: IVec2,
    linear: Transform,
    sip: Option<SipPolynomial>,
}

impl From<Transform> for WarpTransform {
    fn from(linear: Transform) -> Self {
        Self {
            origin: IVec2::ZERO,
            linear,
            sip: None,
        }
    }
}

impl WarpTransform {
    pub(crate) const fn with_sip(linear: Transform, sip: SipPolynomial) -> Self {
        Self {
            origin: IVec2::ZERO,
            linear,
            sip: Some(sip),
        }
    }

    /// This warp onto an output whose first pixel is `origin` of the reference.
    pub(crate) fn onto(self, origin: IVec2) -> Self {
        Self { origin, ..self }
    }

    /// The pixel of the reference the output's first one is, whole, so a frame that needs no
    /// resampling gets none.
    pub const fn origin(&self) -> IVec2 {
        self.origin
    }

    /// The transform from the reference's pixels to the source's.
    pub const fn linear(&self) -> Transform {
        self.linear
    }

    pub const fn sip(&self) -> Option<&SipPolynomial> {
        self.sip.as_ref()
    }

    pub fn apply(&self, p: DVec2) -> DVec2 {
        let on_reference = p + self.origin.as_dvec2();
        let corrected = match &self.sip {
            Some(sip) => sip.correct(on_reference),
            None => on_reference,
        };
        self.linear.apply(corrected)
    }

    /// This warp run backwards, from source pixels to output pixels; see [`InverseWarp`].
    ///
    /// # Panics
    /// When the transform has no usable inverse ([`Transform::try_inverse`]).
    pub fn inverse(&self) -> InverseWarp {
        InverseWarp {
            to_reference: self.linear.inverse(),
            sip: self.sip.clone(),
            origin: self.origin.as_dvec2(),
        }
    }

    /// Whether output pixel `p` maps to a real image, on the near side of a homography's horizon.
    pub(super) fn maps_forward(&self, p: DVec2) -> bool {
        self.linear.maps_forward(p + self.origin.as_dvec2())
    }

    /// The Jacobian of [`Self::apply`] at `p`: the transform's at the corrected point times the
    /// correction's.
    pub(crate) fn jacobian(&self, p: DVec2) -> DMat2 {
        let r = p + self.origin.as_dvec2();
        match &self.sip {
            Some(sip) => self.linear.jacobian(sip.correct(r)) * sip.jacobian(r),
            None => self.linear.jacobian(r),
        }
    }
}

#[cfg(test)]
mod tests;
