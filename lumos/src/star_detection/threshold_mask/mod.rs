//! Threshold masks of the pixels of a residual above a sigma threshold (the detection plane's
//! candidates, and the sources the sky is refined around), packed 64 pixels to a `BitBuffer2` word.

pub(super) mod simd;
pub(crate) mod threshold_params;

#[cfg(test)]
mod tests;
