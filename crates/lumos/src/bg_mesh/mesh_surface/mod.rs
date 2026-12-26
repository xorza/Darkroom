//! [`MeshSurface`]: one component of a mesh carried to every pixel by the natural bicubic spline
//! through the tile centres, read a row or a pixel at a time rather than kept as a plane.

mod simd;

use std::mem;
use std::ops::RangeInclusive;

use crate::bg_mesh::mesh_axis::MeshAxis;
use crate::bg_mesh::mesh_surface::simd::{InterpolateSegment, SegmentRamp};
use crate::bg_mesh::spline::natural_spline::NaturalSpline;
use crate::bg_mesh::spline::spline_segment::{SplineNode, SplineSegment};
use crate::scratch_pool::{Pooled, Scratch, ScratchPool, Shapeless};
use ::simd::Kernel;
use common::USize2;
use glam::USizeVec2;

/// One component of a mesh (its sky or its σ) as the natural bicubic spline through the tile
/// centres carries it to every pixel of the frame.
///
/// A copy of what [`MeshSpline::solve`](crate::bg_mesh::mesh_spline::MeshSpline::solve) read off
/// the mesh, so the mesh's workspace can measure another plane while this one is read. A row or a
/// pixel is the value the whole plane would hold there, bit for bit.
#[derive(Debug, Default)]
pub(crate) struct MeshSurface {
    pub(super) values: Vec<f32>,
    pub(super) d2y: Vec<f32>,
    pub(super) centers_x: Vec<f32>,
    pub(super) centers_y: Vec<f32>,
    pub(super) size: USize2,
    /// The range a σ is held to: the spline overshoots and extrapolates, so where σ changes fast
    /// it reaches below zero, and photutils clips its maps to the mesh's range likewise. The sky is
    /// not clipped: its extrapolation follows a gradient past the outer tiles.
    pub(super) clip: Option<RangeInclusive<f32>>,
    pub(super) rows: ScratchPool<SplineRowScratch>,
}

impl Shapeless for MeshSurface {}

/// One row's spline in x, with the solve's scratch and the row a reader fills.
#[derive(Debug, Default)]
pub(crate) struct SplineRowScratch {
    nodes: Vec<f32>,
    d2x: Vec<f32>,
    solve: Vec<f32>,
    row: Vec<f32>,
    /// The image row `nodes` and `d2x` hold the spline of; each reader starts with none.
    solved_y: Option<usize>,
}

impl Scratch for SplineRowScratch {
    type Shape = usize;

    fn build(tiles_x: usize) -> Self {
        let mut scratch = Self::default();
        scratch.fit(tiles_x);
        scratch
    }

    fn fit(&mut self, tiles_x: usize) {
        self.nodes.resize(tiles_x, 0.0);
        self.d2x.resize(tiles_x, 0.0);
        self.solve.resize(tiles_x.saturating_sub(2), 0.0);
    }

    fn has_shape(&self, tiles_x: usize) -> bool {
        self.nodes.len() == tiles_x
            && self.d2x.len() == tiles_x
            && self.solve.len() == tiles_x.saturating_sub(2)
    }
}

/// The pixels of one interval between tile centres along a row, from `start` below `end`; the
/// first and last run on to the row's ends.
#[derive(Debug, Clone, Copy)]
struct Interval {
    tile: usize,
    start: usize,
    end: usize,
}

/// An interval's cubic, and the parameter of each of its pixels.
#[derive(Debug, Clone, Copy)]
struct IntervalCubic {
    segment: SplineSegment,
    ramp: SegmentRamp,
}

impl MeshSurface {
    /// The bytes a surface over a frame of `size` of `tile_size` tiles holds, read by `workers` at
    /// once: its tables and each reader's row scratch.
    pub(crate) const fn heap_bytes(size: USize2, tile_size: usize, workers: usize) -> usize {
        let tiles_x = MeshAxis::new(size.width, tile_size).count();
        let tiles_y = MeshAxis::new(size.height, tile_size).count();
        let reader = 3 * tiles_x + size.width;
        (2 * tiles_x * tiles_y + tiles_x + tiles_y + workers * reader) * size_of::<f32>()
    }

    const fn tiles_x(&self) -> usize {
        self.centers_x.len()
    }

    /// The last tile row whose centre is at or before `pos`, or the first when none is.
    fn lower_tile_row(&self, pos: f32) -> usize {
        self.centers_y
            .partition_point(|&centre| centre <= pos)
            .saturating_sub(1)
    }

    pub(crate) fn reader(&self) -> SurfaceReader<'_> {
        let mut scratch = self.rows.acquire();
        scratch.solved_y = None;
        SurfaceReader {
            surface: self,
            scratch,
        }
    }

    /// Into `scratch`, each tile column's y spline at image row `y` and the x spline's second
    /// derivatives through them; nothing when it holds that row already.
    fn solve_row(&self, y: usize, scratch: &mut SplineRowScratch) {
        if scratch.solved_y == Some(y) {
            return;
        }
        let fy = y as f32;
        let tiles_x = self.tiles_x();
        let tiles_y = self.centers_y.len();
        let ty0 = self.lower_tile_row(fy).min(tiles_y.saturating_sub(2));
        let ty1 = (ty0 + 1).min(tiles_y - 1);
        let cy0 = self.centers_y[ty0];
        let hy = self.centers_y[ty1] - cy0;
        let ty = if ty1 == ty0 { 0.0 } else { (fy - cy0) / hy };
        let nodes = &mut scratch.nodes[..tiles_x];
        for (tx, node) in nodes.iter_mut().enumerate() {
            let at = |ty: usize| SplineNode {
                value: self.values[ty * tiles_x + tx],
                d2: self.d2y[ty * tiles_x + tx],
            };
            *node = SplineSegment::new(at(ty0), at(ty1), hy).eval(ty);
        }
        NaturalSpline {
            values: nodes,
            centers: &self.centers_x,
        }
        .second_derivatives(&mut scratch.d2x[..tiles_x], &mut scratch.solve);
        scratch.solved_y = Some(y);
    }

    #[expect(clippy::cast_sign_loss, reason = "a tile centre is non-negative")]
    fn intervals(&self) -> impl Iterator<Item = Interval> + '_ {
        let tiles_x = self.tiles_x();
        (0..tiles_x - 1).scan(0, move |start, tile| {
            let end = if tile + 2 < tiles_x {
                (self.centers_x[tile + 1].ceil() as usize).min(self.size.width)
            } else {
                self.size.width
            };
            let interval = Interval {
                tile,
                start: *start,
                end,
            };
            *start = end;
            Some(interval)
        })
    }

    fn cubic(&self, interval: Interval, scratch: &SplineRowScratch) -> IntervalCubic {
        let (tx0, tx1) = (interval.tile, interval.tile + 1);
        let cx0 = self.centers_x[tx0];
        let hx = self.centers_x[tx1] - cx0;
        let inv_hx = 1.0 / hx;
        let node = |tx: usize| SplineNode {
            value: scratch.nodes[tx],
            d2: scratch.d2x[tx],
        };
        IntervalCubic {
            segment: SplineSegment::new(node(tx0), node(tx1), hx),
            ramp: SegmentRamp {
                start: (interval.start as f32 - cx0) * inv_hx,
                step: inv_hx,
            },
        }
    }

    /// Image row `y` into `row`, the frame's width. Past the outer tile centres the end interval's
    /// cubic continues on every side, as SEP extrapolates; holding the edge value would bend a
    /// sky gradient flat.
    fn row_into(&self, y: usize, row: &mut [f32], scratch: &mut SplineRowScratch) {
        debug_assert_eq!(row.len(), self.size.width, "a row spans the frame");
        self.solve_row(y, scratch);
        if self.tiles_x() == 1 {
            row.fill(scratch.nodes[0]);
        } else {
            for interval in self.intervals() {
                let IntervalCubic { segment, ramp } = self.cubic(interval, scratch);
                InterpolateSegment {
                    out: &mut row[interval.start..interval.end],
                    segment,
                    ramp,
                }
                .dispatch();
            }
        }
        if let Some(range) = &self.clip {
            for value in row.iter_mut() {
                *value = value.clamp(*range.start(), *range.end());
            }
        }
    }

    /// The value [`Self::row_into`] writes at `pos`.
    fn at(&self, pos: USizeVec2, scratch: &mut SplineRowScratch) -> f32 {
        self.solve_row(pos.y, scratch);
        let value = if self.tiles_x() == 1 {
            scratch.nodes[0]
        } else {
            let interval = self
                .intervals()
                .find(|interval| pos.x < interval.end)
                .expect("the last interval runs to the row's end");
            let IntervalCubic { segment, ramp } = self.cubic(interval, scratch);
            segment.eval(ramp.start + (pos.x - interval.start) as f32 * ramp.step)
        };
        match &self.clip {
            Some(range) => value.clamp(*range.start(), *range.end()),
            None => value,
        }
    }
}

/// A [`MeshSurface`] read a row or a pixel at a time, with one worker's scratch.
#[derive(Debug)]
pub(crate) struct SurfaceReader<'a> {
    surface: &'a MeshSurface,
    scratch: Pooled<SplineRowScratch>,
}

impl SurfaceReader<'_> {
    pub(crate) fn row(&mut self, y: usize) -> &[f32] {
        let mut row = mem::take(&mut self.scratch.row);
        row.resize(self.surface.size.width, 0.0);
        self.surface.row_into(y, &mut row, &mut self.scratch);
        self.scratch.row = row;
        &self.scratch.row
    }

    pub(crate) fn at(&mut self, pos: USizeVec2) -> f32 {
        self.surface.at(pos, &mut self.scratch)
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use common::USize2;

    use crate::bg_mesh::mesh_surface::MeshSurface;
    use crate::scratch_pool::ScratchPool;

    impl MeshSurface {
        /// A surface of `value` at every pixel of a frame of `size`: a mesh of one tile.
        pub(crate) fn uniform(value: f32, size: USize2) -> Self {
            Self {
                values: vec![value],
                d2y: vec![0.0],
                centers_x: vec![(size.width as f32 - 1.0) / 2.0],
                centers_y: vec![(size.height as f32 - 1.0) / 2.0],
                size,
                clip: None,
                rows: ScratchPool::new(1),
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::bg_mesh::mesh_surface::MeshSurface;
    use crate::scratch_pool::ScratchPool;

    impl MeshSurface {
        pub(crate) fn plane(&self) -> common::Buffer2<f32> {
            let mut plane = common::Buffer2::new_default(self.size);
            let mut reader = self.reader();
            for (y, row) in plane.pixels_mut().chunks_mut(self.size.width).enumerate() {
                row.copy_from_slice(reader.row(y));
            }
            plane
        }

        pub(crate) fn duplicate(&self) -> Self {
            Self {
                values: self.values.clone(),
                d2y: self.d2y.clone(),
                centers_x: self.centers_x.clone(),
                centers_y: self.centers_y.clone(),
                size: self.size,
                clip: self.clip.clone(),
                rows: ScratchPool::new(self.centers_x.len()),
            }
        }
    }
}

#[cfg(test)]
mod tests;
