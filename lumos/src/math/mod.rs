//! Mathematical primitives for image processing.

pub(crate) mod dmat3;
pub(crate) mod floor_i32;
pub(crate) mod fwhm;
pub(crate) mod grid;
pub(crate) mod wavelet;

pub(crate) mod lanczos;
pub(crate) mod lm_controller;
pub(crate) mod lstsq;
pub(crate) mod normal;
pub(crate) mod pixel_gaussian;
pub(crate) mod pixel_quadrature;
pub(crate) mod plane_moments;
pub(crate) mod statistics;
pub(crate) mod students_t;
pub(crate) mod sum;

#[cfg(feature = "internals")]
pub(crate) mod bench;
