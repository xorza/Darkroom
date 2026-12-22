//! What a frame has to satisfy before the combine will read it.
//!
//! Geometry first, then contents: every read slices a plane to `pixel_count`, so a short plane is
//! named here rather than panicking on a slice index. Each pass is chunked so cancellation is
//! polled once per chunk; the sample index is recomputed only on the error path.

use common::CancelToken;
use imaginarium::PlanarDesc;

use crate::error::Cancelled;
use crate::frame::frame_plane::FramePlane;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::stored_frame::StoredFrame;
use crate::frame_store::stored_plane::StoredPlane;
use crate::image::frame::{Frame, Samples};
use crate::ingest::error::AdmissionError;

/// The checks one frame of a set must pass, reporting their failures against its `idx` and
/// polling `cancel` once per chunk.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameCheck<'a> {
    pub(crate) idx: usize,
    pub(crate) cancel: &'a CancelToken,
}

impl FrameCheck<'_> {
    pub(crate) fn samples(self, image: &Frame<impl Samples>) -> Result<(), AdmissionError> {
        self.sample_channels(
            (0..image.desc().channel_count()).map(|channel| image.channel(channel).pixels()),
        )
    }

    /// A stored frame, in the one order every cache constructor uses: its geometry against the
    /// cache's, then its samples and quality planes. Its facts are the set's to check, before any
    /// frame's pixels: see [`SetFacts::check_set`](crate::ingest::set_facts::SetFacts::check_set).
    pub(crate) fn stored(
        self,
        frame: &StoredFrame,
        desc: PlanarDesc,
    ) -> Result<(), AdmissionError> {
        Cancelled::check(self.cancel)?;
        self.geometry(frame, desc)?;
        self.stored_samples(&frame.image.channels, desc.pixel_count())?;
        self.stored_quality(frame, desc)
    }

    /// The quality pair of a stored frame, if it carries one; see [`Self::quality_pair`].
    pub(crate) fn stored_quality(
        self,
        frame: &StoredFrame,
        desc: PlanarDesc,
    ) -> Result<(), AdmissionError> {
        let pixel_count = desc.pixel_count();
        match &frame.quality {
            FrameQuality::Planes {
                coverage,
                confidence,
            } => self.quality_pair(
                FramePlane::Coverage,
                coverage.chunk(0..pixel_count),
                confidence.chunk(0..pixel_count),
            ),
            FrameQuality::Drizzled { drops } => drops.iter().try_for_each(|drops| {
                self.quality_pair(
                    FramePlane::DropWeight,
                    drops.weight.chunk(0..pixel_count),
                    drops.confidence.chunk(0..pixel_count),
                )
            }),
            FrameQuality::None | FrameQuality::Mask { .. } => Ok(()),
        }
    }

    pub(crate) fn stored_samples(
        self,
        channels: &[StoredPlane],
        pixel_count: usize,
    ) -> Result<(), AdmissionError> {
        self.sample_channels(channels.iter().map(|plane| plane.chunk(0..pixel_count)))
    }

    /// A frame-quality pair: the `support` plane, a warp's coverage or a drizzle's drop weight,
    /// and its confidence, each in its own range, and agreeing on where the frame has support.
    ///
    /// That agreement, `support == 0` exactly where `confidence == 0` (the invariant
    /// [`FrameQuality`] documents), lets the combine gate a sample on support and divide its noise
    /// by a positive confidence, and keeps `SlotPlanes::noise_variance`'s reciprocal finite. This
    /// is where caller-supplied and spilled planes are held to it, in one walk over the pair.
    fn quality_pair(
        self,
        kind: FramePlane,
        support: &[f32],
        confidence: &[f32],
    ) -> Result<(), AdmissionError> {
        debug_assert_eq!(
            support.len(),
            confidence.len(),
            "frame quality planes are validated for geometry before their values"
        );
        let idx = self.idx;
        for (chunk, (support, confidence)) in support
            .chunks(CancelToken::POLL_CHUNK)
            .zip(confidence.chunks(CancelToken::POLL_CHUNK))
            .enumerate()
        {
            Cancelled::check(self.cancel)?;
            let pixel = |offset| chunk * CancelToken::POLL_CHUNK + offset;
            for (offset, (&support, &confidence)) in support.iter().zip(confidence).enumerate() {
                for (kind, value) in [(kind, support), (FramePlane::Confidence, confidence)] {
                    if !kind.accepts(value) {
                        return Err(AdmissionError::InvalidQualityPlaneValue {
                            idx,
                            plane: kind,
                            pixel: pixel(offset),
                            value,
                        });
                    }
                }
                if (support > 0.0) != (confidence > 0.0) {
                    return Err(AdmissionError::FrameQualityPairMismatch {
                        idx,
                        pixel: pixel(offset),
                        plane: kind,
                        support,
                        confidence,
                    });
                }
            }
        }
        Ok(())
    }

    /// A stored frame's shape against the geometry the cache was built for. A stored plane carries
    /// no width or height, so this compares plane and sample counts, enough to keep every
    /// `chunk(..)` below in range.
    fn geometry(self, frame: &StoredFrame, desc: PlanarDesc) -> Result<(), AdmissionError> {
        let idx = self.idx;
        if frame.image.channels.len() != desc.channel_count() {
            return Err(AdmissionError::StoredFrameChannels {
                idx,
                expected: desc.channel_count(),
                actual: frame.image.channels.len(),
            });
        }
        if let FrameQuality::Drizzled { drops } = &frame.quality {
            assert!(
                drops.len() == 1 || drops.len() == desc.channel_count(),
                "a drizzled frame's drops are shared or one per channel, not {} for {}",
                drops.len(),
                desc.channel_count()
            );
        }
        let expected = desc.pixel_count();
        let planes = frame
            .image
            .channels
            .iter()
            .map(|plane| (FramePlane::Channel, plane))
            .chain(frame.quality.present());
        for (kind, plane) in planes {
            if plane.samples() != expected {
                return Err(AdmissionError::StoredFramePlaneSamples {
                    idx,
                    plane: kind,
                    expected,
                    actual: plane.samples(),
                });
            }
        }
        Ok(())
    }

    fn sample_channels<'s>(
        self,
        channels: impl IntoIterator<Item = &'s [f32]>,
    ) -> Result<(), AdmissionError> {
        for (channel, samples) in channels.into_iter().enumerate() {
            for (chunk, values) in samples.chunks(CancelToken::POLL_CHUNK).enumerate() {
                Cancelled::check(self.cancel)?;
                for (offset, value) in values.iter().copied().enumerate() {
                    if !value.is_finite() {
                        return Err(AdmissionError::NonFiniteImageSample {
                            idx: self.idx,
                            channel,
                            pixel: chunk * CancelToken::POLL_CHUNK + offset,
                            value,
                        });
                    }
                }
            }
        }
        Ok(())
    }
}
