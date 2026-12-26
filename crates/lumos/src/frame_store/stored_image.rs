//! [`StoredImage`]: an image whose planes are stored, between the stages that read it.

use arrayvec::ArrayVec;
use common::Buffer2;
use imaginarium::PlanarDesc;

use crate::frame::admitted::Admitted;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::plane_sink::{PlaneRole, PlaneSink};
use crate::frame_store::stored_frame::StoredFrame;
use crate::frame_store::stored_gain::StoredGain;
use crate::frame_store::stored_plane::StoredPlane;
use crate::image::flags::flag_counts::FlagCounts;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::frame::{Frame, FrameParts, Samples};
use crate::image::metadata::image_metadata::ImageMetadata;

/// An image whose channels, flags and flat gain are stored planes: a calibrated light parked between
/// detection and registration, or the image of a [`StoredFrame`].
#[derive(Debug)]
pub(crate) struct StoredImage {
    pub(crate) metadata: ImageMetadata,
    pub(crate) desc: PlanarDesc,
    pub(crate) channels: ArrayVec<StoredPlane, 3>,
    /// The image's [`PixelFlags`], for an image that carries any and keeps them. Stored with the
    /// channels: without them the fill under every null reads back as a measurement. Boxed, as
    /// its gain is: most images hold none.
    pub(crate) flags: Option<Box<StoredFlags>>,
    /// The gain a flat applied to the image's pixels, for an image a flat divided.
    pub(crate) flat_gain: Option<StoredGain>,
}

/// A stored image's flag bytes, and how many pixels hold each flag, counted before they were
/// written: what a frame keeps of them is decided without a read of the plane.
#[derive(Debug)]
pub(crate) struct StoredFlags {
    pub(crate) plane: StoredPlane<u8>,
    pub(crate) counts: FlagCounts,
}

impl StoredImage {
    /// `image`'s channels, `flags` (the image's own, or none when the frame does not keep them) and
    /// own flat gain written to `sink` and mapped back, a shared gain kept as the handle the run
    /// holds.
    pub(crate) fn write(
        image: &Frame<impl Samples>,
        flags: Option<&PixelFlags>,
        mut sink: impl PlaneSink,
    ) -> Result<Self, FrameStoreError> {
        let desc = image.desc();
        let channels = (0..desc.channel_count())
            .map(|channel| sink.write(PlaneRole::Channel(channel), image.channel(channel).pixels()))
            .collect::<Result<_, _>>()?;
        let flags = match flags {
            Some(flags) => Some(Box::new(StoredFlags {
                plane: sink.write(PlaneRole::Flags, flags.bytes())?,
                counts: *flags.counts(),
            })),
            None => None,
        };
        let flat_gain = image
            .flat_gain()
            .map(|gain| StoredGain::write(gain, &mut sink))
            .transpose()?;
        Ok(Self {
            metadata: image.metadata.clone(),
            desc,
            channels,
            flags,
            flat_gain,
        })
    }

    /// Each channel's samples, read in place from the map.
    pub(crate) fn planes(&self) -> impl Iterator<Item = &[f32]> {
        let samples = self.desc.pixel_count();
        self.channels
            .iter()
            .map(move |plane| plane.chunk(0..samples))
    }

    /// How many pixels hold each flag, for an image that keeps its flags.
    pub(crate) fn flag_counts(&self) -> Option<&FlagCounts> {
        self.flags.as_ref().map(|flags| &flags.counts)
    }

    /// The image read back into RAM, of `pattern`: its channels, flags, flat gain and metadata,
    /// each plane copied out of its map front to back.
    pub(crate) fn to_image<S: Samples>(&self, pattern: S::Pattern) -> Frame<S> {
        let size = self.desc.size();
        let planes = self
            .planes()
            .map(|plane| Buffer2::new(size, plane.to_vec()))
            .collect();
        let flags = self.flags.as_ref().and_then(|flags| {
            let bytes = flags.plane.chunk(0..size.pixel_count()).to_vec();
            PixelFlags::from_counted(Buffer2::new(size, bytes), flags.counts)
        });
        Frame::from(FrameParts {
            samples: S::from_planes(planes, pattern),
            metadata: self.metadata.clone(),
            flags,
            flat_gain: self.flat_gain.as_ref().map(StoredGain::to_frame_gain),
        })
    }

    /// The image as the reference frame of a registered stack, every plane where it lies: its
    /// quality is the mask of its flags [`FrameQuality::for_reference`] reads, which holds no
    /// plane, so nothing is written, and which keeps every flag plane with a flag set.
    pub(crate) fn into_reference_frame(self, admitted: Admitted) -> StoredFrame {
        let quality = FrameQuality::for_reference(self.flag_counts());
        debug_assert!(
            self.flag_counts()
                .is_none_or(|counts| quality.keeps(counts)),
            "a flag plane holds a flag"
        );
        StoredFrame {
            image: self,
            samples: None,
            quality,
            admitted,
            norm: None,
            median_fwhm: None,
            pixel_area: 1.0,
        }
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use crate::frame_store::stored_gain::StoredGain;
    use crate::frame_store::stored_image::StoredImage;

    impl StoredImage {
        /// Drop the image's pages from the page cache, its channels', its flags' and its gain's,
        /// so its next read comes from the disk; whether each plane went, which a resident one
        /// does not.
        pub(crate) fn evict(&self) -> bool {
            let flags = self.flags.as_ref().is_none_or(|flags| flags.plane.evict());
            self.channels
                .iter()
                .chain(self.flat_gain.iter().flat_map(StoredGain::planes))
                .fold(flags, |all, plane| plane.evict() & all)
        }
    }
}

#[cfg(test)]
mod tests {
    use common::{Buffer2, MappedFile, TempDir};

    use std::sync::Arc;

    use glam::DVec2;
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::frame_store::run_scratch::RunScratch;
    use crate::frame_store::stored_gain::StoredGain;
    use crate::frame_store::stored_image::StoredImage;
    use crate::image::cfa::cfa_type::CfaType;
    use crate::image::flags::pixel_flags::PixelFlags;
    use crate::image::flat_gain::FlatGain;
    use crate::image::flat_gain::frame_gain::FrameGain;
    use crate::image::linear_image::LinearImage;
    use common::USize2;

    /// A parked image leaves the page cache whole where the system evicts, its flags with its
    /// channels, and loads back as it was spilled.
    #[test]
    fn an_evicted_image_leaves_every_plane_on_the_disk() {
        let dir = TempDir::new("stored_image_evict");
        let scratch = RunScratch::create_evictable(dir.path()).unwrap();
        let size = USize2::new(512, 512);
        let mut image = LinearImage::from_planar_channels(
            PlanarDesc::new(size, ChannelLayout::Rgb),
            [0.25f32, 0.5, 0.75].map(|level| vec![level; size.pixel_count()]),
        );
        let bytes: Vec<u8> = (0..size.pixel_count()).map(|idx| (idx % 2) as u8).collect();
        image.set_flags(PixelFlags::from_bytes(Buffer2::new(size, bytes.clone())));
        let parked = StoredImage::write(&image, image.flags(), &scratch).unwrap();
        assert_eq!(parked.evict(), MappedFile::EVICTS);
        let loaded: LinearImage = parked.to_image(());
        for channel in 0..3 {
            assert_eq!(
                loaded.channel(channel).pixels(),
                image.channel(channel).pixels()
            );
        }
        assert_eq!(loaded.flags().unwrap().bytes(), bytes);
    }

    /// A light parks its source gain as the handle its run holds, writing none of it, and reads
    /// back with that handle: one gain for every frame of a flat. A frame's own gain, a warp's, is
    /// written with its planes, not counted as the run's, and reads back with its nodes and the
    /// bins it carried over from its sensor, which its nodes alone would not give. A 9 × 9 mono
    /// frame's gain is 3 × 3 nodes.
    #[test]
    fn a_shared_gain_parks_as_its_handle_and_an_own_one_is_written() {
        let dir = TempDir::new("stored_image_gain");
        let scratch = RunScratch::create(dir.path()).unwrap();
        let size = USize2::new(9, 9);
        let divisor = Buffer2::from_fn((9, 9), |at| 0.5 + 0.05 * (at.x + at.y) as f32);
        let gain = Arc::new(FlatGain::of_divisor(&divisor, &CfaType::Mono, |_| false));
        let mut image = LinearImage::from_planar_channels(
            PlanarDesc::new(size, ChannelLayout::Mono),
            [vec![0.5f32; size.pixel_count()]],
        );
        image.set_flat_gain(Some(FrameGain::Shared(Arc::clone(&gain))));
        let parked = StoredImage::write(&image, None, &scratch).unwrap();
        let Some(StoredGain::Shared(held)) = &parked.flat_gain else {
            panic!("a source gain parks as its handle");
        };
        assert!(Arc::ptr_eq(held, &gain));
        assert_eq!(parked.flat_gain.as_ref().unwrap().own_channels(), 0);
        let loaded: LinearImage = parked.to_image(());
        let Some(FrameGain::Shared(read)) = loaded.flat_gain() else {
            panic!("a parked source gain reads back shared");
        };
        assert!(Arc::ptr_eq(read, &gain));

        let warped = gain.warped(|pos| pos + DVec2::new(1.5, 0.5), size);
        image.set_flat_gain(Some(FrameGain::Own(Box::new(warped.clone()))));
        let parked = StoredImage::write(&image, None, &scratch).unwrap();
        let stored = parked.flat_gain.as_ref().unwrap();
        assert!(matches!(stored, StoredGain::Mapped(_)));
        assert_eq!(stored.own_channels(), 1);
        let loaded: LinearImage = parked.to_image(());
        let Some(FrameGain::Own(read)) = loaded.flat_gain() else {
            panic!("a frame's own gain reads back its own");
        };
        assert!(read.planes().eq(warped.planes()));
        assert_eq!(read.bins(0), gain.bins(0));
        assert_ne!(
            FlatGain::from_nodes(
                size,
                [Buffer2::new((3, 3), read.planes().next().unwrap().to_vec())]
                    .into_iter()
                    .collect()
            )
            .bins(0),
            gain.bins(0),
            "the nodes alone give other bins"
        );
    }
}
