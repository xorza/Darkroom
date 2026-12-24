//! [`FramePlane`]: which of a frame's planes a check is about, and the range its values take.

use std::fmt;
use std::fmt::{Display, Formatter};

/// Which of a frame's planes a validation failure is about.
///
/// Coverage is the fraction of a pixel with support; confidence is an interpolation's noise
/// factor and has no upper bound. The kind selects the validation range without comparing labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramePlane {
    /// One of the image's color planes.
    Channel,
    /// Per-pixel warp support, in `[0, 1]`.
    Coverage,
    /// Per-pixel interpolation confidence, non-negative.
    Confidence,
    /// The per-pixel weight a caller gives a drizzle frame's input pixels, non-negative.
    PixelWeight,
}

impl FramePlane {
    /// Whether `value` is in range for this plane. Non-finite is out of range for all of them.
    pub(crate) fn accepts(self, value: f32) -> bool {
        value.is_finite()
            && match self {
                // Finiteness is the whole rule for image data: dark subtraction takes a calibrated
                // channel below zero legitimately.
                Self::Channel => true,
                Self::Coverage => (0.0..=1.0).contains(&value),
                Self::Confidence | Self::PixelWeight => value >= 0.0,
            }
    }
}

impl Display for FramePlane {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Channel => "a channel",
            Self::Coverage => "coverage",
            Self::Confidence => "confidence",
            Self::PixelWeight => "pixel weight map",
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::frame::frame_plane::FramePlane;

    #[test]
    fn each_plane_carries_its_own_range_and_label() {
        for (plane, value, accepted) in [
            // Coverage is the fraction of the pixel that had support.
            (FramePlane::Coverage, 0.0, true),
            (FramePlane::Coverage, 1.0, true),
            (FramePlane::Coverage, -0.001, false),
            (FramePlane::Coverage, 1.001, false),
            // Confidence is an interpolation weight — non-negative, no upper bound.
            (FramePlane::Confidence, 0.0, true),
            (FramePlane::Confidence, 5.0, true),
            (FramePlane::Confidence, -0.001, false),
            // A caller's weight has no upper bound either.
            (FramePlane::PixelWeight, 0.0, true),
            (FramePlane::PixelWeight, 2.0, true),
            (FramePlane::PixelWeight, -0.1, false),
            // A calibrated channel may sit below zero once the dark is subtracted.
            (FramePlane::Channel, -1000.0, true),
            (FramePlane::Channel, 1000.0, true),
        ] {
            assert_eq!(plane.accepts(value), accepted, "{plane} accepting {value}");
        }

        for plane in [
            FramePlane::Channel,
            FramePlane::Coverage,
            FramePlane::Confidence,
            FramePlane::PixelWeight,
        ] {
            assert!(!plane.accepts(f32::NAN), "{plane} accepted NaN");
            assert!(!plane.accepts(f32::INFINITY), "{plane} accepted infinity");
        }

        // The labels reach users through the error messages below.
        assert_eq!(FramePlane::Channel.to_string(), "a channel");
        assert_eq!(FramePlane::Coverage.to_string(), "coverage");
        assert_eq!(FramePlane::Confidence.to_string(), "confidence");
        assert_eq!(FramePlane::PixelWeight.to_string(), "pixel weight map");
    }
}
