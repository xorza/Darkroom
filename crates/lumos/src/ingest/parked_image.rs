//! [`ParkedImage`]: a frame waiting for the next stage that reads it.

use imaginarium::{PlanarDesc, PlanarImage};

use crate::frame_store::error::FrameStoreError;
use crate::frame_store::set_tier::FrameHome;
use crate::frame_store::stored_image::StoredImage;
use crate::image::frame::sealed::Planes;
use crate::image::frame::{Frame, Samples};
use crate::ingest::file_set::Loaded;

/// A frame waiting for a later stage, held wherever its place in its set put it.
///
/// The two variants are the whole difference between the all-RAM and the memory-bounded runs: the
/// next stage reads either from RAM, a spilled frame read back whole first
/// ([`Self::into_resident`]).
#[derive(Debug)]
pub(crate) enum ParkedImage<S: Samples = PlanarImage> {
    Resident(Frame<S>),
    Spilled {
        stored: StoredImage,
        pattern: <S as Planes>::Pattern,
    },
}

impl<S: Samples + Clone> ParkedImage<S> {
    /// A second `frame`, kept at `home` until a later stage beside what becomes of the first.
    pub(crate) fn copied(home: FrameHome<'_>, frame: &Frame<S>) -> Result<Self, FrameStoreError> {
        Ok(match home {
            FrameHome::Memory => Self::Resident(frame.clone()),
            FrameHome::Disk(scratch) => Self::Spilled {
                pattern: frame.pattern(),
                stored: StoredImage::write(frame, frame.flags(), scratch)?,
            },
        })
    }
}

impl<S: Samples> ParkedImage<S> {
    /// `frame` kept at `home` until a later stage: where it lies, in memory; on the disk, in the
    /// planes the decode cache keeps of it, when it keeps any, else written to the scratch.
    pub(crate) fn parked(
        home: FrameHome<'_>,
        frame: Loaded<Frame<S>>,
    ) -> Result<Self, FrameStoreError> {
        let Loaded { image, kept } = frame;
        let FrameHome::Disk(scratch) = home else {
            return Ok(Self::Resident(image));
        };
        Ok(Self::Spilled {
            pattern: image.pattern(),
            stored: match kept {
                Some(kept) => kept.image,
                None => StoredImage::write(&image, image.flags(), scratch)?,
            },
        })
    }

    /// The frame moved to `home`: one in memory written to the scratch where that lies on the disk,
    /// any other as it lies.
    pub(crate) fn moved_to(self, home: FrameHome<'_>) -> Result<Self, FrameStoreError> {
        match self {
            Self::Resident(image) => Self::parked(home, Loaded { image, kept: None }),
            spilled @ Self::Spilled { .. } => Ok(spilled),
        }
    }

    /// The frame in RAM. A spilled one is read back whole, so the stage's reads hit memory the
    /// plan charges for, not pages of a map it does not count.
    pub(crate) fn into_resident(self) -> Frame<S> {
        match self {
            Self::Resident(image) => image,
            Self::Spilled { stored, pattern } => stored.to_image(pattern),
        }
    }

    pub(crate) fn desc(&self) -> PlanarDesc {
        match self {
            Self::Resident(image) => image.desc(),
            Self::Spilled { stored, .. } => stored.desc,
        }
    }
}

#[cfg(test)]
mod tests {
    use common::TempDir;
    use imaginarium::{ChannelLayout, PlanarDesc, PlanarImage};

    use crate::frame_store::run_scratch::RunScratch;
    use crate::frame_store::set_tier::FrameHome;
    use crate::frame_store::stored_image::StoredImage;
    use crate::image::flags::pixel_flags::PixelFlags;
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::image::linear_image::LinearImage;
    use crate::ingest::parked_image::ParkedImage;

    /// A parked frame reaches its next stage read back whole: its planes in RAM, not the map's pages,
    /// holding what was parked, and its flags with them.
    #[test]
    fn a_spilled_frame_is_read_back_whole() {
        let dir = TempDir::new("parked_image");
        let scratch = RunScratch::create(dir.path()).unwrap();
        let desc = PlanarDesc::new((3, 2), ChannelLayout::Rgb);
        let mut image = LinearImage::from_planar_channels(
            desc,
            [
                vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
                vec![6.0; 6],
                vec![-1.0; 6],
            ],
        );
        image.set_flags(PixelFlags::of_non_finite(
            desc.size(),
            &[&[0.0, 0.0, f32::NAN, 0.0, 0.0, 0.0]],
        ));
        let stored = StoredImage::write(&image, image.flags(), &scratch).unwrap();
        let mapped: Vec<*const f32> = stored.planes().map(<[f32]>::as_ptr).collect();
        let resident = ParkedImage::<PlanarImage>::Spilled {
            stored,
            pattern: (),
        }
        .into_resident();
        assert_eq!(resident.desc(), desc);
        for (channel, &pointer) in mapped.iter().enumerate() {
            let plane = resident.channel(channel).pixels();
            assert_ne!(plane.as_ptr(), pointer, "channel {channel} reads the map");
            assert_eq!(plane, image.channel(channel).pixels());
        }
        assert_eq!(resident.flags().unwrap().count(QualityFlags::NO_DATA), 1);
    }

    /// Moved to the disk, a frame in memory is written there, and one already written stays the
    /// file it is; moved to memory, either stays as it lies.
    #[test]
    fn a_frame_moves_to_the_disk_once() {
        let dir = TempDir::new("parked_tier");
        let scratch = RunScratch::create(dir.path()).unwrap();
        let disk = FrameHome::Disk(&scratch);
        let desc = PlanarDesc::new((3, 2), ChannelLayout::Mono);
        let samples = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let resident =
            ParkedImage::Resident(LinearImage::from_planar_channels(desc, [samples.clone()]))
                .moved_to(FrameHome::Memory)
                .unwrap();
        assert!(matches!(resident, ParkedImage::Resident(_)));
        let spilled = resident.moved_to(disk).unwrap();
        let mapped = |parked: &ParkedImage| match parked {
            ParkedImage::Spilled { stored, .. } => stored.planes().next().unwrap().as_ptr(),
            ParkedImage::Resident(_) => panic!("the frame lies in memory"),
        };
        let file = mapped(&spilled);
        let spilled = spilled.moved_to(disk).unwrap();
        assert_eq!(mapped(&spilled), file);
        let spilled = spilled.moved_to(FrameHome::Memory).unwrap();
        assert_eq!(mapped(&spilled), file);
        assert_eq!(spilled.into_resident().channel(0).pixels(), samples);
    }
}
