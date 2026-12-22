//! [`PipelineFrame`]: the frame carrier the registered-stacking pipeline moves between stages.

use imaginarium::PlanarDesc;

use crate::frame::admitted::Admitted;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::frame_buffers::NewFrame;
use crate::frame_store::storage_tier::StorageTier;
use crate::frame_store::stored_frame::{SetKind, StoredFrame};
use crate::frame_store::stored_image::StoredImage;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;

/// A calibrated frame waiting to be registered, held wherever the memory tier put it.
///
/// The two variants are the whole difference between the all-RAM and the memory-bounded runs: the
/// warp reads either from RAM, a spilled frame read back whole first ([`Self::into_resident`]).
#[derive(Debug)]
pub(super) enum PipelineFrame {
    Resident(LinearImage),
    Spilled(StoredImage),
}

impl PipelineFrame {
    /// A calibrated light where it lies: on a `tier` that spills, in the planes the decode cache
    /// keeps of it, when it keeps any; in RAM otherwise.
    pub(super) fn in_place(tier: &StorageTier, light: Loaded<LinearImage>) -> Self {
        let Loaded { image, kept } = light;
        match kept.filter(|_| tier.spills()) {
            Some(kept) => Self::Spilled(kept.image),
            None => Self::Resident(image),
        }
    }

    /// A calibrated light parked between its detection and its registration: [`Self::in_place`],
    /// but written to the scratch when `tier` spills and the decode cache keeps no planes of it.
    pub(super) fn parked(
        tier: &StorageTier,
        light: Loaded<LinearImage>,
    ) -> Result<Self, FrameStoreError> {
        match (tier, &light) {
            (StorageTier::Spilled { scratch, .. }, Loaded { image, kept: None }) => Ok(
                Self::Spilled(StoredImage::write(image, image.flags(), scratch)?),
            ),
            _ => Ok(Self::in_place(tier, light)),
        }
    }

    /// The reference frame stored in `tier` unwarped: it carries a mask of its flags only if its
    /// source flagged pixels the warp leaves out of every other frame, and its flags only for that
    /// mask or a flag the warp carries — see [`FrameQuality::for_reference`]. One already parked on
    /// disk keeps its planes there.
    pub(super) fn store_reference(
        self,
        tier: &StorageTier,
        admitted: Admitted,
    ) -> Result<StoredFrame, FrameStoreError> {
        match (tier, self) {
            (_, Self::Resident(image)) => {
                let quality = FrameQuality::for_reference(image.flag_counts());
                Ok(tier
                    .store(NewFrame { image, quality }, admitted, SetKind::Registered)?
                    .frame)
            }
            (StorageTier::Spilled { .. }, Self::Spilled(stored)) => {
                Ok(stored.into_reference_frame(admitted))
            }
            (StorageTier::Resident { .. }, Self::Spilled(_)) => {
                unreachable!("the resident tier parks no frame on disk")
            }
        }
    }

    /// The frame in RAM, as the warp reads it. A parked frame is read back whole, so the warp's
    /// reads hit memory the plan charges for, not pages of a map it does not count.
    pub(super) fn into_resident(self) -> LinearImage {
        match self {
            Self::Resident(image) => image,
            Self::Spilled(stored) => stored.into_image(()),
        }
    }

    pub(super) fn desc(&self) -> PlanarDesc {
        match self {
            Self::Resident(image) => image.desc(),
            Self::Spilled(stored) => stored.desc,
        }
    }
}

#[cfg(test)]
mod tests;
