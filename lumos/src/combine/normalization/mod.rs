//! Putting every frame on one photometric scale before they are combined.
//!
//! Frames of the same field differ in sky level and transparency, so combining them raw would let
//! the brightest dominate and turn rejection into a vote about exposure. Each frame gets a gain and
//! a background per slot (a channel, or a color of a mosaic, whose colors drift apart over a
//! session of twilight flats), fitted against the set's reference ([`pair_fit`]) and then
//! re-expressed on the frame least noisy once normalized, whose scale the stack states
//! ([`norm_fit`]). The combine applies it as it gathers.
//!
//! `Normalization::Global` takes a frame's gain from the stars its registration matched
//! ([`star_gain`]), or as the median ratio of the pixels bright in both where they are too few; and
//! its background from what is left between the two ([`background_fit`]).
//! `Normalization::Multiplicative` takes the ratio of medians.
//! Each pair of frames is measured over the pixels the two share. Frames gathered in each channel
//! by their own rule, a drizzle of mosaics, are measured one by one when some pair shares no pixel.

mod background_fit;
pub(crate) mod common_domain;
pub(crate) mod fit_scratch;
pub(crate) mod fit_side;
pub(crate) mod norm_fit;
pub(crate) mod pair_fit;
pub(crate) mod planned_pair;
pub(crate) mod star_gain;

use common::IntrospectEnum;

/// Frame normalization method applied before stacking.
///
/// `type_id` is this enum's identity to an introspecting consumer, which stores it: lens's graphs
/// held it as their normalization choice, so it is fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "a784ccc5-0139-4a2b-93ec-902d6212539d")]
pub enum Normalization {
    /// No normalization.
    None,
    /// Match each frame's scale and its background, down to a gradient, to the reference's.
    /// Best for light frames.
    Global,
    /// Scale by ratio of medians (no additive offset).
    /// Best for flat frames where exposure varies.
    Multiplicative,
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
