//! Natural cubic spline numerics: the tridiagonal solve for second derivatives and per-interval
//! evaluation.

pub(crate) mod natural_spline;
pub(crate) mod spline_segment;

#[cfg(test)]
mod tests;
