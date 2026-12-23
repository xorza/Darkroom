//! [`BlotRejection`]: how far a frame's pixel may lie from the stack before its drizzle leaves it
//! out.

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;

/// How far a pixel `x` may lie from `m`, what the registered stack says it should hold:
/// `|x − m| ≤ noise_sigmas·σ + gradient·g`. `g` is the largest step from `m` to one of its four
/// neighbours: it lets through what a sub-pixel error of the registration or the stack's own
/// resampling changes at a star's flank. `σ` is the frame's noise at `m`, larger where the frames
/// the stack kept scatter more than theirs: a star the seeing sharpens lies far past its noise
/// from the stack of the set, and its peak would be cut as a cosmic ray is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlotBand {
    pub noise_sigmas: f32,
    pub gradient: f32,
}

/// Leaves a frame's pixels out of its drizzle where they lie too far from the registered stack,
/// itself clean of what one frame alone holds: DrizzlePac's `driz_cr`, with its defaults, and a
/// noise that knows the seeing, which a space telescope's need not.
///
/// Compared on the frame's own pixels, before any drop spreads them: samples drizzled first differ
/// by their phase on a star, and a clip takes that for an outlier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlotRejection {
    /// Past this a pixel is a hit.
    pub hit: BlotBand,
    /// Past this a pixel is one too, among the eight around a hit: the faint edge of a cosmic ray
    /// or a trail.
    pub neighbour: BlotBand,
}

impl Default for BlotRejection {
    fn default() -> Self {
        Self {
            hit: BlotBand {
                noise_sigmas: 3.5,
                gradient: 1.2,
            },
            neighbour: BlotBand {
                noise_sigmas: 3.0,
                gradient: 0.7,
            },
        }
    }
}

impl BlotRejection {
    pub(crate) fn validate(&self) -> Result<(), InvalidConfigField> {
        let Self { hit, neighbour } = *self;
        for (field, value) in [
            ("rejection.hit.noise_sigmas", hit.noise_sigmas),
            ("rejection.hit.gradient", hit.gradient),
            ("rejection.neighbour.noise_sigmas", neighbour.noise_sigmas),
            ("rejection.neighbour.gradient", neighbour.gradient),
        ] {
            ConfigField::new(field, value)
                .finite_and("finite and at least 0", |value| value >= 0.0)?;
        }
        Ok(())
    }
}
