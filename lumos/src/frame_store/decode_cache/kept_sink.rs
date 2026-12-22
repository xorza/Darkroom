//! [`KeptSink`]: where a kept frame's planes go.

use bytemuck::Pod;

use crate::frame_store::decode_cache::frame_spill::{FrameSpill, PlaneDigests};
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::plane_sink::{PlaneRole, PlaneSink};
use crate::frame_store::stored_plane::{PublishedPlane, StoredPlane};

/// A kept frame's files as a [`PlaneSink`]: each plane published under the name of its role, and
/// the digest of the bytes it wrote.
#[derive(Debug)]
pub(super) struct KeptSink<'a> {
    spill: &'a FrameSpill<'a>,
    digests: PlaneDigests,
}

impl<'a> KeptSink<'a> {
    pub(super) fn new(spill: &'a FrameSpill<'a>) -> Self {
        Self {
            spill,
            digests: PlaneDigests::default(),
        }
    }

    /// The digests of the planes written.
    pub(super) fn into_digests(self) -> PlaneDigests {
        self.digests
    }
}

impl PlaneSink for KeptSink<'_> {
    fn write<T: Pod>(
        &mut self,
        role: PlaneRole,
        pixels: &[T],
    ) -> Result<StoredPlane<T>, FrameStoreError> {
        let spill = self.spill;
        let all = &mut self.digests;
        let (path, digests, idx) = match role {
            PlaneRole::Channel(channel) => {
                (spill.channel_path(channel), &mut all.channels, channel)
            }
            PlaneRole::Samples(slot) => (spill.samples_path(slot), &mut all.samples, slot),
            PlaneRole::Flags => {
                let PublishedPlane { plane, digest } =
                    StoredPlane::publish(&spill.flags_path(), pixels)?;
                all.flags = Some(digest);
                return Ok(plane);
            }
            PlaneRole::Quality => {
                unreachable!("a kept frame is unwarped, and carries no quality plane")
            }
            PlaneRole::Gain(_) => {
                unreachable!("a kept frame's gain is a source gain, which its key keeps once")
            }
        };
        let PublishedPlane { plane, digest } = StoredPlane::publish(&path, pixels)?;
        debug_assert_eq!(
            digests.len(),
            idx,
            "the planes of a role are written in order"
        );
        digests.push(digest);
        Ok(plane)
    }
}
