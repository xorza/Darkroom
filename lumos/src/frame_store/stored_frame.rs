//! One frame as the combine engine sees it, and the writer every frame a sink holds goes through.

use arrayvec::ArrayVec;
use common::Buffer2;

use crate::frame::admitted::Admitted;
use crate::frame::frame_norm::FrameNorm;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::plane_sink::{PlaneRole, PlaneSink};
use crate::frame_store::stored_gain::StoredGain;
use crate::frame_store::stored_image::{StoredFlags, StoredImage};
use crate::frame_store::stored_plane::StoredPlane;
use crate::frame_store::stratified_samples::StratifiedSamples;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::frame::{Frame, FrameParts, Samples};

/// One frame as the combine engine sees it, wherever its planes lie and whoever wrote them: its
/// image, the per-pixel quality it carries if a warp produced one or its source declared pixels
/// with no measurement, and the statistics measured on the source before any interpolation.
#[derive(Debug)]
pub(crate) struct StoredFrame {
    /// The frame's channels, metadata and flat gain, and its flags only when its quality
    /// [keeps](FrameQuality::keeps) them.
    pub(crate) image: StoredImage,
    /// Each slot's [`StratifiedSamples`], gathered as a frame of no quality in a set of
    /// [`SetKind::Unwarped`] went to disk, where reading them from its planes would read every
    /// page; `None` for a frame in memory, one read back into it, or one that normalization samples
    /// from shared pixels.
    pub(crate) samples: Option<ArrayVec<StoredPlane, 3>>,
    pub(crate) quality: FrameQuality<StoredPlane>,
    /// The source's statistics and facts, as its admission found them.
    pub(crate) admitted: Admitted,
    /// How it maps onto the set's reference, for a frame fitted to it while both were in memory: a
    /// registered run's, every frame of it or none.
    pub(crate) norm: Option<FrameNorm>,
    /// The median FWHM of its stars, in the set's pixels; `None` where no detection measured one.
    pub(crate) median_fwhm: Option<f32>,
}

impl StoredFrame {
    /// `image` with `quality` in RAM, as the resident tier keeps it: its buffers moved in.
    pub(crate) fn from_memory(
        image: Frame<impl Samples>,
        quality: FrameQuality<Buffer2<f32>>,
        admitted: Admitted,
    ) -> Self {
        let desc = image.desc();
        let FrameParts {
            samples,
            metadata,
            flags,
            flat_gain,
        } = FrameParts::from(image);
        let planes = samples.into_planes();
        let flags = flags
            .filter(|flags| quality.keeps(flags.counts()))
            .map(|flags| {
                let counts = *flags.counts();
                StoredFlags {
                    plane: StoredPlane::Memory(flags.into_buffer()),
                    counts,
                }
            });
        Self {
            image: StoredImage {
                metadata,
                desc,
                channels: planes.into_iter().map(StoredPlane::Memory).collect(),
                flags,
                flat_gain: flat_gain.map(StoredGain::from),
            },
            samples: None,
            quality: quality.map(StoredPlane::Memory),
            admitted,
            norm: None,
            median_fwhm: None,
        }
    }

    pub(crate) fn flags(&self) -> Option<&StoredPlane<u8>> {
        self.image.flags.as_ref().map(|flags| &flags.plane)
    }
}

/// How the frames of a set cover its pixels, which decides whether a frame of no quality gathers
/// its own samples as it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetKind {
    /// Frames nothing warped, each of which may cover every pixel: normalization then samples
    /// each slot at the same stratified pixels of every frame.
    Unwarped,
    /// Frames registered onto one grid, by a warp or a drizzle, each covering a part of it:
    /// normalization samples the pixels they share, and reads no frame's own samples, the
    /// reference's among them.
    Registered,
}

/// A frame on its way to a [`PlaneSink`]: its image and its quality planes, borrowed, the kind
/// of set it is of, and what its admission found.
#[derive(Debug)]
pub(crate) struct FrameWrite<'a, I> {
    pub(crate) image: &'a I,
    pub(crate) quality: FrameQuality<&'a Buffer2<f32>>,
    pub(crate) set: SetKind,
    pub(crate) admitted: Admitted,
}

impl<S: Samples> FrameWrite<'_, Frame<S>> {
    /// Write the planes the frame keeps to `sink` and map them back: its channels, its flags when
    /// its quality [keeps](FrameQuality::keeps) them, each slot's samples when it has no quality
    /// in a set of [`SetKind::Unwarped`], its quality planes and its own flat gain; a shared gain
    /// stays the handle the run holds.
    ///
    /// Borrows everything it writes, so a producer can fill the same buffers for its next frame
    /// rather than a fresh set to fault in.
    pub(crate) fn write(self, mut sink: impl PlaneSink) -> Result<StoredFrame, FrameStoreError> {
        let Self {
            image,
            quality,
            set,
            admitted,
        } = self;
        let flags = image.flags().filter(|flags| quality.keeps(flags.counts()));
        let stored = StoredImage::write(image, flags, &mut sink)?;
        let samples = (quality.is_none() && set == SetKind::Unwarped)
            .then(|| store_samples(image, &mut sink))
            .transpose()?;
        let quality = quality.try_map(|_, plane| sink.write(PlaneRole::Quality, plane.pixels()))?;
        Ok(StoredFrame {
            image: stored,
            samples,
            quality,
            admitted,
            norm: None,
            median_fwhm: None,
        })
    }
}

/// Each slot's [`StratifiedSamples`] of `image`, written to `sink` from one buffer the slots take
/// in turn.
fn store_samples(
    image: &Frame<impl Samples>,
    mut sink: impl PlaneSink,
) -> Result<ArrayVec<StoredPlane, 3>, FrameStoreError> {
    let size = image.desc().size();
    let mosaic = image.sensor_pattern().and_then(CfaType::mosaic);
    let slots = mosaic.map_or_else(
        || image.desc().channel_count(),
        |mosaic| mosaic.color_count(),
    );
    let mut samples = Vec::new();
    (0..slots)
        .map(|slot| {
            let plane = image.channel(if mosaic.is_some() { 0 } else { slot });
            StratifiedSamples::new(size, mosaic, slot).gather(plane, &mut samples);
            sink.write(PlaneRole::Samples(slot), &samples)
        })
        .collect()
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use arrayvec::ArrayVec;

    use crate::frame::frame_quality::FrameQuality;
    use crate::frame_store::stored_frame::StoredFrame;
    use crate::frame_store::stored_gain::StoredGain;
    use crate::frame_store::stored_plane::StoredPlane;

    impl StoredFrame {
        /// Every `f32` plane the frame holds: its channels, its samples, its quality planes and
        /// its flat gain's.
        pub(crate) fn planes(&self) -> impl Iterator<Item = &StoredPlane> {
            let quality: ArrayVec<&StoredPlane, 6> = match &self.quality {
                FrameQuality::None | FrameQuality::Mask { .. } => ArrayVec::new(),
                FrameQuality::Planes {
                    coverage,
                    confidence,
                } => [coverage, confidence].into_iter().collect(),
                FrameQuality::Drizzled { drops } => drops
                    .iter()
                    .flat_map(|drop| [&drop.weight, &drop.confidence])
                    .collect(),
            };
            self.image
                .channels
                .iter()
                .chain(self.samples.iter().flatten())
                .chain(quality)
                .chain(self.image.flat_gain.iter().flat_map(StoredGain::planes))
        }

        /// Drop every page of the frame from the page cache, its flags' too, so the combine's next
        /// read of it comes from the disk; whether each plane went, which a resident one does not.
        pub(crate) fn evict(&self) -> bool {
            let flags = self.flags().is_none_or(StoredPlane::evict);
            self.planes().fold(flags, |all, plane| plane.evict() & all)
        }
    }
}

#[cfg(test)]
mod tests {
    use common::{Buffer2, MappedFile, TempDir, USize2};
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::frame::admitted::Admitted;
    use crate::frame::frame_quality::FrameQuality;
    use crate::frame_store::run_scratch::RunScratch;
    use crate::frame_store::stored_frame::{FrameWrite, SetKind, StoredFrame};
    use crate::frame_store::stored_image::StoredImage;
    use crate::image::flags::pixel_flags::PixelFlags;
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::image::linear_image::LinearImage;

    /// A spilled frame with quality planes leaves the page cache whole where the system evicts:
    /// its three channels and its coverage and confidence, 512² × 4 bytes = 1 MiB each, every page
    /// out by the `mincore` count each plane's eviction ends with, and its channels read back as
    /// written.
    #[test]
    fn an_evicted_frame_leaves_every_plane_on_the_disk() {
        let dir = TempDir::new("stored_frame_evict");
        let scratch = RunScratch::create_evictable(dir.path()).unwrap();
        let size = USize2::new(512, 512);
        let image = LinearImage::from_planar_channels(
            PlanarDesc::new(size, ChannelLayout::Rgb),
            [0.25f32, 0.5, 0.75].map(|level| vec![level; size.pixel_count()]),
        );
        let plane = |level| Buffer2::new_filled(size, level);
        let quality = FrameQuality::Planes {
            coverage: plane(1.0),
            confidence: plane(0.5),
        };
        let frame = FrameWrite {
            image: &image,
            quality: quality.as_ref(),
            set: SetKind::Unwarped,
            admitted: Admitted::measure(&image),
        }
        .write(&scratch)
        .unwrap();
        assert_eq!(frame.planes().count(), 5);
        assert_eq!(frame.evict(), MappedFile::EVICTS);
        for (channel, level) in frame.image.channels.iter().zip([0.25, 0.5, 0.75]) {
            let read = channel.chunk(0..size.pixel_count());
            assert!(read.iter().all(|&value| value == level));
        }
    }

    /// A warp's coverage already holds what its nulls left out, so a warped frame whose only flags
    /// are `NO_DATA` stores none, moved in or written; with a saturated pixel beside the null it
    /// stores both. The same image as a reference keeps its flags, which its mask reads.
    #[test]
    fn a_frame_stores_its_flags_when_its_quality_keeps_them() {
        let dir = TempDir::new("stored_frame_flags");
        let scratch = RunScratch::create(dir.path()).unwrap();
        let desc = PlanarDesc::new((3, 1), ChannelLayout::Mono);
        let (null, clipped) = (QualityFlags::NO_DATA, QualityFlags::SATURATED);
        for (last, warped) in [
            (QualityFlags::default(), None),
            (clipped, Some([0, null.byte(), clipped.byte()])),
        ] {
            let mut image = LinearImage::from_interleaved(desc, vec![0.25, 0.0, 1.0]);
            image.set_flags(PixelFlags::from_fn(desc.size(), |idx| {
                [QualityFlags::default(), null, last][idx]
            }));
            let support = || Buffer2::new((3, 1), vec![1.0f32, 0.0, 1.0]);
            let quality = FrameQuality::Planes {
                coverage: support(),
                confidence: support(),
            };
            let admitted = Admitted::measure(&image);
            let written = FrameWrite {
                image: &image,
                quality: quality.as_ref(),
                set: SetKind::Registered,
                admitted: admitted.clone(),
            }
            .write(&scratch)
            .unwrap();
            let moved = StoredFrame::from_memory(image.clone(), quality, admitted.clone());
            for frame in [&written, &moved] {
                assert_eq!(
                    frame.flags().map(|plane| plane.chunk(0..3)),
                    warped.as_ref().map(<[u8; 3]>::as_slice)
                );
            }
            let reference = StoredImage::write(&image, image.flags(), &scratch)
                .unwrap()
                .into_reference_frame(admitted);
            assert_eq!(
                reference.flags().unwrap().chunk(0..3),
                [0, null.byte(), last.byte()]
            );
        }
    }
}
