//! [`FrameChunk`]: one frame over one chunk of rows, as the combine reads it.

use std::convert::Infallible;
use std::mem;
use std::ops::Range;

use arrayvec::ArrayVec;
use bytemuck::Pod;
use common::{Buffer2, CancelToken, thread};

use crate::error::Cancelled;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::frame_buffers::FrameBuffers;
use crate::frame_store::stored_frame::StoredFrame;
use crate::frame_store::stored_plane::StoredPlane;
use crate::image::flags::pixel_flags::PixelFlags;

/// One frame over one chunk of pixels: every channel, its quality planes and its flags, each the
/// chunk's part alone — borrowed from planes in RAM, or from a [`ChunkCopy`] of planes on disk.
#[derive(Debug)]
pub(crate) struct FrameChunk<'a> {
    pub(crate) channels: ArrayVec<&'a [f32], 3>,
    pub(crate) quality: FrameQuality<&'a [f32]>,
    pub(crate) flags: Option<&'a [u8]>,
}

impl<'a> FrameChunk<'a> {
    /// `frame`'s pixels `range`, read in place from its planes.
    pub(crate) fn borrowed(frame: &'a StoredFrame, range: Range<usize>) -> Self {
        Self {
            channels: frame
                .image
                .channels
                .iter()
                .map(|plane| plane.chunk(range.clone()))
                .collect(),
            quality: frame
                .quality
                .try_map(|_, plane| Ok::<_, Infallible>(plane.chunk(range.clone())))
                .unwrap_or_else(|never| match never {}),
            flags: frame.flags().map(|plane| plane.chunk(range.clone())),
        }
    }

    /// The whole frame `buffers` holds, with the flags a tier would store of it.
    pub(crate) fn of_buffers(buffers: &'a impl FrameBuffers) -> Self {
        let image = buffers.image();
        let quality = buffers.quality();
        Self {
            channels: (0..image.desc().channel_count())
                .map(|channel| image.channel(channel).pixels())
                .collect(),
            flags: image
                .flags()
                .filter(|flags| quality.keeps(flags.counts()))
                .map(PixelFlags::bytes),
            quality: quality.map(Buffer2::pixels),
        }
    }
}

/// The threads a chunk is read on, so a solid-state disk has more than one read in flight. Measured
/// on a cold spilled mean of 40 frames, on an NVMe disk with 16 threads: 208 ms with 2, 194 with 4,
/// 198 with 8, against 235 reading through the maps.
const READERS: usize = 4;

/// The planes over one chunk of every frame on the disk, copied out of their maps into buffers kept
/// from chunk to chunk: the bytes a spilled combine reads, held where its budget counts them rather
/// than in the page cache, and read front to back once per plane, so the cache needs no more than
/// its readahead.
///
/// One buffer of samples and one of flag bytes, each plane `stride` long: a frame's channels and
/// then its quality planes in [`FrameQuality::present`] order take consecutive planes of the
/// samples, frame after frame, and each frame with flags a plane of the flag bytes.
#[derive(Debug)]
pub(crate) struct ChunkCopy {
    samples: Vec<f32>,
    flags: Vec<u8>,
    frames: Vec<FramePlanes>,
    /// The pixels a plane has room for: the largest chunk.
    stride: usize,
    /// The pixels of each frame the last [`Self::fill`] copied.
    range: Range<usize>,
}

/// Where the planes of the frame at `frame` of its set lie in a [`ChunkCopy`]: its planes of
/// samples, and its plane of flag bytes when it carries flags.
#[derive(Debug, Clone)]
struct FramePlanes {
    frame: usize,
    samples: Range<usize>,
    flags: Option<usize>,
}

impl ChunkCopy {
    /// Buffers for the planes of those of `frames` on the disk, each sized for a chunk of `pixels`
    /// and filled by [`Self::fill`].
    pub(crate) fn new(frames: &[StoredFrame], pixels: usize) -> Self {
        let (mut sample_planes, mut flag_planes) = (0, 0);
        let frames: Vec<FramePlanes> = frames
            .iter()
            .enumerate()
            .filter(|(_, frame)| frame.is_mapped())
            .map(|(idx, frame)| {
                let start = sample_planes;
                sample_planes += frame.image.channels.len() + frame.quality.present().count();
                let flags = frame.flags().map(|_| {
                    flag_planes += 1;
                    flag_planes - 1
                });
                FramePlanes {
                    frame: idx,
                    samples: start..sample_planes,
                    flags,
                }
            })
            .collect();
        Self {
            samples: vec![0.0; sample_planes * pixels],
            flags: vec![0; flag_planes * pixels],
            frames,
            stride: pixels,
            range: 0..0,
        }
    }

    /// Copy the pixels `range` of those of `frames` on the disk into the buffers, plane by plane,
    /// on [`READERS`] threads of its own, each taking a run of the frames and the disjoint run of
    /// planes they own.
    ///
    /// # Errors
    ///
    /// `cancel` was set: the planes then hold part of the chunk.
    pub(crate) fn fill(
        &mut self,
        frames: &[StoredFrame],
        range: Range<usize>,
        cancel: &CancelToken,
    ) -> Result<(), Cancelled> {
        debug_assert!(range.len() <= self.stride, "a chunk fits its planes");
        self.range = range.clone();
        let stride = self.stride;
        let per_reader = self.frames.len().div_ceil(READERS).max(1);
        let (mut samples, mut flags) = (self.samples.as_mut_slice(), self.flags.as_mut_slice());
        thread::scope(|scope| {
            let mut readers = ArrayVec::<_, READERS>::new();
            for planes in self.frames.chunks(per_reader) {
                let sample_planes = planes
                    .iter()
                    .map(|planes| planes.samples.len())
                    .sum::<usize>();
                let flag_planes = planes
                    .iter()
                    .filter(|planes| planes.flags.is_some())
                    .count();
                let (own_samples, rest) =
                    mem::take(&mut samples).split_at_mut(sample_planes * stride);
                samples = rest;
                let (own_flags, rest) = mem::take(&mut flags).split_at_mut(flag_planes * stride);
                flags = rest;
                let range = range.clone();
                readers.push(scope.spawn("lumos-reader", move || {
                    let frames = planes.iter().map(|planes| &frames[planes.frame]);
                    Self::fill_frames(frames, own_samples, own_flags, stride, &range, cancel)
                }));
            }
            readers
                .into_iter()
                .try_for_each(|reader| reader.join().expect("a chunk reader does not panic"))
        })
    }

    /// Copy each of `frames`' planes over `range` into the next plane of `samples` or `flags`,
    /// `stride` apart.
    fn fill_frames<'f>(
        frames: impl Iterator<Item = &'f StoredFrame>,
        samples: &mut [f32],
        flags: &mut [u8],
        stride: usize,
        range: &Range<usize>,
        cancel: &CancelToken,
    ) -> Result<(), Cancelled> {
        let mut sample_planes = samples.chunks_mut(stride);
        let mut flag_planes = flags.chunks_mut(stride);
        for frame in frames {
            let quality = frame.quality.present().map(|(_, plane)| plane);
            for plane in frame.image.channels.iter().chain(quality) {
                let buffer = sample_planes
                    .next()
                    .expect("a plane for every sample plane");
                copy_polled(plane, range, buffer, cancel)?;
            }
            if let Some(plane) = frame.flags() {
                let buffer = flag_planes.next().expect("a plane for every flag plane");
                copy_polled(plane, range, buffer, cancel)?;
            }
        }
        Ok(())
    }

    /// Into `out`, cleared first, each of `frames`' chunk of the pixels the last [`Self::fill`]
    /// read: in the buffers of one on the disk, in its planes of one in memory.
    pub(crate) fn views_into<'a>(
        &'a self,
        frames: &'a [StoredFrame],
        out: &mut Vec<FrameChunk<'a>>,
    ) {
        let Self {
            samples,
            flags,
            stride,
            range,
            frames: copied,
        } = self;
        let len = range.len();
        let plane = |idx: usize| &samples[idx * stride..][..len];
        let mut copied = copied.iter().peekable();
        out.clear();
        out.extend(frames.iter().enumerate().map(|(idx, frame)| {
            let Some(planes) = copied.next_if(|planes| planes.frame == idx) else {
                return FrameChunk::borrowed(frame, range.clone());
            };
            let channels = frame.image.channels.len();
            let mut quality = planes.samples.start + channels..planes.samples.end;
            FrameChunk {
                channels: (planes.samples.start..planes.samples.start + channels)
                    .map(plane)
                    .collect(),
                quality: frame
                    .quality
                    .try_map(|_, _| {
                        Ok::<_, Infallible>(plane(
                            quality.next().expect("a plane for every quality plane"),
                        ))
                    })
                    .unwrap_or_else(|never| match never {}),
                flags: planes.flags.map(|idx| &flags[idx * stride..][..len]),
            }
        }));
    }
}

/// Copy `plane`'s pixels `range` to the start of `buffer`, polling `cancel` before each run of
/// [`CancelToken::POLL_CHUNK`]: a cold disk pages in a whole plane's chunk for seconds.
fn copy_polled<T: Pod>(
    plane: &StoredPlane<T>,
    range: &Range<usize>,
    buffer: &mut [T],
    cancel: &CancelToken,
) -> Result<(), Cancelled> {
    let source = plane.chunk(range.clone());
    for (into, from) in buffer[..range.len()]
        .chunks_mut(CancelToken::POLL_CHUNK)
        .zip(source.chunks(CancelToken::POLL_CHUNK))
    {
        Cancelled::check(cancel)?;
        into.copy_from_slice(from);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use common::{Buffer2, CancelToken, TempDir};
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::combine::frame_read::frame_chunk::{ChunkCopy, FrameChunk};
    use crate::error::Cancelled;
    use crate::frame::admitted::Admitted;
    use crate::frame::frame_quality::FrameQuality;
    use crate::frame_store::run_scratch::RunScratch;
    use crate::frame_store::stored_frame::{FrameWrite, SetKind, StoredFrame};
    use crate::image::flags::pixel_flags::PixelFlags;
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::image::linear_image::LinearImage;

    /// A chunk reads what the planes hold there, plane for plane, for a frame with warp planes and
    /// flags, the one on the disk copied and the ones in memory before and after it read where they
    /// lie: six pixels of three channels, the chunk pixels 2 to 5, then the last pixel alone. The
    /// buffers hold the one frame's five planes and its flags, three pixels of each.
    #[test]
    fn a_copied_chunk_reads_as_the_planes_do() {
        let dir = TempDir::new("frame_chunk_copy");
        let scratch = RunScratch::create(dir.path()).unwrap();
        let desc = PlanarDesc::new((6, 1), ChannelLayout::Rgb);
        let ramp = |offset: f32| -> Vec<f32> { (0..6).map(|x| offset + x as f32).collect() };
        let mut image =
            LinearImage::from_planar_channels(desc, [ramp(0.0), ramp(10.0), ramp(20.0)]);
        image.set_flags(PixelFlags::from_fn(desc.size(), |idx| {
            if idx == 3 {
                QualityFlags::SATURATED
            } else {
                QualityFlags::default()
            }
        }));
        let warped = FrameQuality::Planes {
            coverage: Buffer2::new((6, 1), ramp(0.5)),
            confidence: Buffer2::new((6, 1), ramp(0.25)),
        };
        let stats = Admitted::measure(&image);
        let resident = || StoredFrame::from_memory(image.clone(), warped.clone(), stats.clone());
        let frames = vec![
            resident(),
            FrameWrite {
                image: &image,
                quality: warped.as_ref(),
                set: SetKind::Registered,
                admitted: stats.clone(),
            }
            .write(&scratch)
            .unwrap(),
            resident(),
        ];
        let mut copy = ChunkCopy::new(&frames, 3);
        assert_eq!((copy.samples.len(), copy.flags.len()), (5 * 3, 3));
        // A token set before the read copies nothing.
        let cancelled = CancelToken::new();
        cancelled.cancel();
        assert_eq!(copy.fill(&frames, 2..5, &cancelled), Err(Cancelled));
        assert!(copy.samples.iter().all(|&sample| sample == 0.0));
        assert!(copy.flags.iter().all(|&flags| flags == 0));

        let running = CancelToken::new();
        copy.fill(&frames, 2..5, &running).unwrap();
        let mut views = Vec::new();
        copy.views_into(&frames, &mut views);
        for (frame, copied) in frames.iter().zip(views) {
            let borrowed = FrameChunk::borrowed(frame, 2..5);
            assert_eq!(
                copied.channels[0].as_ptr() != borrowed.channels[0].as_ptr(),
                frame.is_mapped()
            );
            assert_eq!(copied.channels, borrowed.channels);
            assert_eq!(copied.flags, borrowed.flags);
            assert_eq!(
                copied.flags,
                Some(&[0, QualityFlags::SATURATED.byte(), 0][..])
            );
            let planes = |chunk: &FrameChunk<'_>| -> Vec<Vec<f32>> {
                chunk
                    .quality
                    .present()
                    .map(|(_, plane)| plane.to_vec())
                    .collect()
            };
            assert_eq!(planes(&copied), planes(&borrowed));
            assert_eq!(copied.channels[1], [12.0, 13.0, 14.0]);
        }

        // The last chunk is shorter than the planes' room, one pixel: each plane reads it alone.
        copy.fill(&frames, 5..6, &running).unwrap();
        let mut last = Vec::new();
        copy.views_into(&frames, &mut last);
        for (frame, copied) in frames.iter().zip(&last) {
            let borrowed = FrameChunk::borrowed(frame, 5..6);
            assert_eq!(copied.channels, borrowed.channels);
            assert_eq!(copied.flags, borrowed.flags);
            assert_eq!(copied.channels[2], [25.0]);
        }
    }
}
