//! [`ExtensionChunks`]: how an extension is read, a chunk of rows at a time.

use std::io::{Read, Seek};
use std::ops::Range;

use arrayvec::ArrayVec;
use fits_well::ImageReader;
use fits_well::io::StreamSource;

use crate::io::fits::decode::plan;

/// The chunks an extension (flags, a flat gain, a mask or a quality plane) is read in: a chunk of
/// rows of one plane, or of the planes one tile spans, so it decodes once for them, of at most a
/// chunk's bytes of samples, a row at least. A section is plane-major, so each plane's samples are
/// one run of a chunk.
#[derive(Debug)]
pub(super) struct ExtensionChunks {
    shape: ArrayVec<usize, 3>,
    sample_bytes: usize,
    planes_per_chunk: usize,
    rows_per_chunk: usize,
}

impl ExtensionChunks {
    /// The chunks of `image`, the open extension.
    pub(super) fn of<R: Read + Seek>(
        image: &ImageReader<'_, StreamSource<R>>,
        chunk_bytes: usize,
    ) -> Self {
        let metadata = image.metadata();
        let shape: ArrayVec<usize, 3> = ArrayVec::try_from(metadata.shape)
            .expect("the extension's check admitted at most three axes");
        debug_assert!(shape.len() >= 2, "an extension is a plane at least");
        let sample_bytes = metadata.bitpix.elem_size();
        let planes_per_chunk = plan::chunk_planes(&shape, image.tiles());
        let row_bytes = shape[0] * planes_per_chunk * sample_bytes;
        let rows_per_chunk = (chunk_bytes / row_bytes.max(1)).clamp(1, shape[1].max(1));
        Self {
            shape,
            sample_bytes,
            planes_per_chunk,
            rows_per_chunk,
        }
    }

    pub(super) fn planes(&self) -> usize {
        plan::plane_count(&self.shape)
    }

    pub(super) fn plane_len(&self) -> usize {
        self.shape[0] * self.shape[1]
    }

    pub(super) fn regions(&self) -> impl Iterator<Item = ArrayVec<Range<usize>, 3>> + '_ {
        plan::chunk_regions(&self.shape, self.planes_per_chunk, self.rows_per_chunk)
    }

    /// What reading the extension holds: a chunk's words and the planes it reads into, leaving out
    /// fits-well's reader state (a section's shape, or a compressed extension's tiles).
    pub(super) fn read_bytes(&self) -> u64 {
        let words =
            (self.shape[0] * self.rows_per_chunk * self.planes_per_chunk * self.sample_bytes)
                .next_multiple_of(size_of::<u64>());
        (words + self.plane_len() * self.planes() * self.sample_bytes) as u64
    }
}
