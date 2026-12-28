mod cpu;

use common::USize2;

use crate::interleaved::interleaved_image::InterleavedImage;
use crate::planar::planar_image::PlanarImage;

/// What [`Preview::mapped_planes_to_rgba8`] maps the samples by: given a channel's index and a row
/// of it, it writes the mapped row into the one beside it. A name for each closure that does;
/// nothing implements it by hand.
pub trait PlaneRowMap: Fn(usize, &[f32], &mut [f32]) + Sync {}

impl<F> PlaneRowMap for F where F: Fn(usize, &[f32], &mut [f32]) + Sync {}

/// Box-average and convert to `RGBA_U8` in one pass to avoid undersampling during reduction. Mono
/// and RGB get opaque alpha. Alpha-weighted color excludes fully transparent pixels.
#[derive(Debug, Clone, Copy)]
pub struct Preview {
    pub size: USize2,
}

impl Preview {
    pub const fn new(size: USize2) -> Self {
        Self { size }
    }

    /// Area-averages `input` down to the target size and converts it to `RGBA_U8`.
    ///
    /// The target is clamped to at least 1×1. A target larger than the source in a dimension
    /// samples that axis nearest: a preview never upscales.
    pub fn to_rgba8(self, input: &InterleavedImage) -> InterleavedImage {
        cpu::generate(self, input)
    }

    /// [`Self::to_rgba8`] of `f32` planes, read where they lie rather than interleaved first.
    pub fn planes_to_rgba8(self, input: &PlanarImage) -> InterleavedImage {
        cpu::generate_planar(self, input)
    }

    /// [`Self::planes_to_rgba8`] of `input` with each sample mapped first by `map`. A row a worker
    /// is held at a time, never a mapped image.
    pub fn mapped_planes_to_rgba8(
        self,
        input: &PlanarImage,
        map: impl PlaneRowMap,
    ) -> InterleavedImage {
        cpu::generate_mapped(self, input, map)
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
