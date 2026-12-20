//! Distortion models for optical corrections: SIP, a polynomial correction applied after RANSAC
//! to refine transformation accuracy, and non-parametric thin-plate spline (TPS) interpolation.
//!
//! SIP maps the reference frame onto a target frame, not pixels onto the sky. It is no FITS WCS
//! SIP header, and none is written; see the `sip` module for its form.
//!
//! TPS is smooth RBF interpolation that minimizes bending energy, for distortion that is
//! non-radial or non-uniform:
//!
//! ```text
//! f(x,y) = a₀ + a₁x + a₂y + Σᵢ wᵢ U(||(x,y) - (xᵢ,yᵢ)||)
//! ```
//!
//! where U(r) = r² log(r).

pub(crate) mod sip;
mod tps;
