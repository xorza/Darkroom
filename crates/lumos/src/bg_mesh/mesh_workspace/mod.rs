//! [`MeshWorkspace`]: the buffers a tile mesh is measured in, kept across frames.

use common::Buffer2;

use crate::bg_mesh::BgMesh;
use crate::bg_mesh::tile_stats::{ColorSites, TileInput, TileScratch, TileStats};
use crate::bit_buffer2::BitBuffer2;
use crate::scratch_pool::ScratchPool;

/// The default σ-clip passes of each tile a mesh measures.
pub(crate) const DEFAULT_SIGMA_CLIP_MAX_ITERATIONS: usize = 3;

/// The buffers a tile mesh is measured in: the grid, the median filter's second grid, and each
/// worker's tile scratch.
#[derive(Debug, Default)]
pub(crate) struct MeshWorkspace {
    grid: Option<BgMesh>,
    median_filter_scratch: Option<Buffer2<TileStats>>,
    tile_scratch: ScratchPool<TileScratch>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MeshParams {
    pub(crate) tile_size: usize,
    pub(crate) sigma_clip_max_iterations: usize,
    pub(crate) median_filter: MedianFilter,
    /// What no tile's σ or noise reads under: the σ of the frame's own quantization, 0 where
    /// nothing states one. The MAD of integers is a whole or a half, so of a noise under 0.7 of a
    /// step it reads none.
    pub(crate) noise_floor: f32,
}

/// Whether each tile takes the median of its 3×3 neighbourhood, so a tile a bright object spoiled
/// does not reach the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MedianFilter {
    Apply,
    Skip,
}

impl MeshWorkspace {
    /// The tile grid of `pixels` with its statistics, leaving out the pixels `mask` sets, over the
    /// photosites of `color` alone when given.
    pub(crate) fn measure(
        &mut self,
        pixels: &Buffer2<f32>,
        mask: Option<&BitBuffer2>,
        color: Option<ColorSites>,
        params: MeshParams,
    ) -> &BgMesh {
        let MeshParams {
            tile_size,
            sigma_clip_max_iterations,
            median_filter,
            noise_floor,
        } = params;
        let size = pixels.size();
        if self
            .grid
            .as_ref()
            .is_some_and(|grid| !grid.matches_layout(size, tile_size))
        {
            self.grid = None;
            self.median_filter_scratch = None;
        }
        let grid = self
            .grid
            .get_or_insert_with(|| BgMesh::new_uninit(size, tile_size));
        let input = TileInput {
            pixels,
            mask,
            color,
            sigma_clip_max_iterations,
            noise_floor,
        };
        grid.fill_tile_stats(&input, &self.tile_scratch);
        if median_filter == MedianFilter::Apply {
            let scratch = self
                .median_filter_scratch
                .get_or_insert_with(|| Buffer2::new_default(grid.stats.size()));
            grid.apply_median_filter(scratch);
        }
        grid
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use common::Buffer2;

    use crate::bg_mesh::BgMesh;
    use crate::bg_mesh::mesh_workspace::{MeshParams, MeshWorkspace};
    use crate::bit_buffer2::BitBuffer2;

    impl BgMesh {
        pub(crate) fn computed(
            pixels: &Buffer2<f32>,
            mask: Option<&BitBuffer2>,
            params: MeshParams,
        ) -> Self {
            let mut workspace = MeshWorkspace::default();
            workspace.measure(pixels, mask, None, params);
            workspace.grid.take().unwrap()
        }
    }
}

#[cfg(test)]
mod tests;
