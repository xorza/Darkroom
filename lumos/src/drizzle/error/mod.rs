//! Error types for drizzle stacking.

use thiserror::Error;

use crate::combine::error::StackError;
use crate::error::InvalidConfigField;
use crate::frame_store::error::FrameStoreError;
use crate::image::error::FrameDescError;
use crate::ingest::error::{AdmissionError, FrameLoadError};
use crate::io::error::ImageError;

/// Errors that can occur during drizzle stacking: the drizzle's own configuration, or a failure of
/// the run it shares with the combine, each with the one spelling [`StackError`] gives it.
#[derive(Debug, Error)]
pub enum DrizzleError {
    #[error("invalid drizzle configuration")]
    Config(#[from] InvalidConfigField),

    #[error(transparent)]
    Stack(#[from] StackError),

    #[error("drizzle output grid")]
    OutputSize(#[from] FrameDescError),
}

impl DrizzleError {
    /// Whether the run's cancel token stopped it, in any phase.
    pub const fn is_cancelled(&self) -> bool {
        matches!(self, Self::Stack(StackError::Cancelled))
    }
}

impl From<ImageError> for DrizzleError {
    fn from(error: ImageError) -> Self {
        Self::Stack(StackError::from(error))
    }
}

impl From<AdmissionError> for DrizzleError {
    fn from(error: AdmissionError) -> Self {
        Self::Stack(StackError::from(error))
    }
}

impl From<FrameLoadError> for DrizzleError {
    fn from(error: FrameLoadError) -> Self {
        Self::Stack(StackError::from(error))
    }
}

impl From<FrameStoreError> for DrizzleError {
    fn from(error: FrameStoreError) -> Self {
        Self::Stack(StackError::from(error))
    }
}

#[cfg(test)]
mod tests;
