//! [`TemperatureDifference`]: a dark taken at another temperature than the frame it calibrates.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::image::metadata::temperature_source::TemperatureSource;

/// A master holding dark signal taken at another temperature than the frame it was subtracted
/// from, past the 1 °C tolerance, by the reading both state. A warning, not a refusal, as no
/// reference refuses on temperature. Dark current changes by about 12% per degree, so an unscaled
/// dark removes the wrong amount; a scale fitted on the hot pixels corrects that.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TemperatureDifference {
    pub reading: TemperatureSource,
    /// °C.
    pub frame: f64,
    /// °C.
    pub dark: f64,
}

impl fmt::Display for TemperatureDifference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the dark's {} temperature {} °C differs from the frame's {} °C",
            self.reading, self.dark, self.frame
        )
    }
}
