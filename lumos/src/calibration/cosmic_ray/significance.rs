//! [`Significance`]: what a pass decides by, worked out where it is asked for.

use std::array;
use std::ops::Range;

use glam::USizeVec2;

use crate::calibration::cosmic_ray::lattice::Lattice;
use crate::calibration::cosmic_ray::mosaic_view::MosaicView;
use crate::calibration::cosmic_ray::window_median::{
    LANES, WindowLanes, WindowMedian, median_of_lanes,
};
use crate::math::statistics;
use crate::math::statistics::float;

/// The rows a worker judges at a time.
pub(super) const BAND_ROWS: usize = 32;
/// The steps past its band a judged pixel reads `S` from: 2 that a hit grows by and `median₅`'s 2.
const BAND_REACH: usize = 4;

/// One worker's figures over a band of rows, eight pixels of one grid at a time, each such block
/// worked out once.
#[derive(Debug, Default)]
pub(super) struct BandScratch {
    /// The noise `N`.
    noise: Vec<f32>,
    /// `S = L⁺/(2N)`.
    edge: Vec<f32>,
    /// `S' = S − median₅(S)`.
    significance: Vec<f32>,
    edge_known: Vec<bool>,
    significance_known: Vec<bool>,
    lanes: WindowLanes,
    /// A window of values, or a row of them.
    values: Vec<f32>,
}

impl BandScratch {
    const PLANES: usize = 3;

    /// The bytes one worker's scratch takes over a `lattice`, but for its window of lanes.
    pub(super) const fn heap_bytes(lattice: Lattice) -> usize {
        let rows = band_rows_held(lattice);
        rows * lattice.size.width * Self::PLANES * size_of::<f32>()
            + rows * blocks_per_row(lattice) * 2 * size_of::<bool>()
            + lattice.size.width * size_of::<f32>()
    }

    /// A row of `width` values, for the caller to fill.
    pub(super) fn row(&mut self, width: usize) -> &mut [f32] {
        self.values.resize(width, 0.0);
        &mut self.values
    }
}

const fn band_rows_held(lattice: Lattice) -> usize {
    let rows = BAND_ROWS + 2 * BAND_REACH * lattice.step;
    if rows < lattice.size.height {
        rows
    } else {
        lattice.size.height
    }
}

const fn blocks_per_row(lattice: Lattice) -> usize {
    lattice.size.width.div_ceil(LANES * lattice.step) * lattice.step
}

/// The significance `S'` and the fine structure `F` of the pixels of one band, and of those a hit
/// in it grows into.
///
/// A median of 25 or 49 values a pixel is most of L.A.Cosmic's work, and few pixels have a
/// Laplacian that can pass, so each figure is taken for the pixels that ask.
#[derive(Debug)]
pub(super) struct Significance<'a> {
    view: MosaicView<'a>,
    first_row: usize,
    scratch: &'a mut BandScratch,
}

/// Eight pixels of one grid in a row, or the last of them, and their place in the band's figures.
#[derive(Debug, Clone, Copy)]
struct Block {
    /// Among the band's blocks.
    idx: usize,
    y: usize,
    /// The columns, the grid's last repeated past the row's end.
    cols: [usize; LANES],
}

impl<'a> Significance<'a> {
    pub(super) fn over(
        view: MosaicView<'a>,
        rows: &Range<usize>,
        scratch: &'a mut BandScratch,
    ) -> Self {
        debug_assert!(rows.len() <= BAND_ROWS);
        let lattice = view.lattice;
        let held = band_rows_held(lattice);
        for plane in [
            &mut scratch.noise,
            &mut scratch.edge,
            &mut scratch.significance,
        ] {
            plane.resize(held * lattice.size.width, 0.0);
        }
        for known in [&mut scratch.edge_known, &mut scratch.significance_known] {
            known.clear();
            known.resize(held * blocks_per_row(lattice), false);
        }
        Self {
            view,
            // A frame's last band is short, and its rows are held from as far up as the others'.
            first_row: rows
                .start
                .saturating_sub(BAND_REACH * lattice.step)
                .min(lattice.size.height - held),
            scratch,
        }
    }

    /// `S'` at `pos`.
    pub(super) fn at(&mut self, pos: USizeVec2) -> f32 {
        let block = self.block(pos);
        if !self.scratch.significance_known[block.idx] {
            self.take_significance(block);
        }
        self.scratch.significance[self.idx(pos.x, pos.y)]
    }

    /// The fine structure `F = median₃ − median₇(median₃)` at `pos` over its noise: large for a
    /// star, about 0 at a hit, which `median₃` has erased.
    pub(super) fn fine_structure(&mut self, pos: USizeVec2) -> f32 {
        const REACH: isize = 3;
        const SIDE: usize = 7;
        let lattice = self.view.lattice;
        let BandScratch {
            lanes,
            values: window,
            ..
        } = &mut *self.scratch;
        // The seven columns, and one more to fill the lanes.
        let cols = array::from_fn(|lane| lattice.col(pos.x, lane as isize - REACH));
        let median3 = WindowMedian {
            data: self.view.data,
            lattice,
            radius: 1,
        };
        window.clear();
        for dy in -REACH..=REACH {
            let row = median3.at(lattice.row(pos.y, dy), &cols, lanes);
            window.extend_from_slice(&row[..SIDE]);
        }
        let own = window[SIDE * SIDE / 2];
        let fine = (own - statistics::median_mut(window)).max(0.0);
        // `S'` at `pos` was asked for first, and took its noise.
        fine / self.scratch.noise[self.idx(pos.x, pos.y)]
    }

    fn take_significance(&mut self, block: Block) {
        const REACH: isize = 2;
        let lattice = self.view.lattice;
        let last = LANES - 1;
        for dy in -REACH..=REACH {
            let y = lattice.row(block.y, dy);
            // The windows span the block and at most one to either side of it.
            for x in [
                lattice.col(block.cols[0], -REACH),
                block.cols[0],
                lattice.col(block.cols[last], REACH),
            ] {
                let beside = self.block(USizeVec2::new(x, y));
                if !self.scratch.edge_known[beside.idx] {
                    self.take_edge(beside);
                }
            }
        }
        self.scratch.lanes.clear();
        for dy in -REACH..=REACH {
            let start = self.idx(0, lattice.row(block.y, dy));
            let BandScratch { edge, lanes, .. } = &mut *self.scratch;
            let row = &edge[start..start + lattice.size.width];
            for dx in -REACH..=REACH {
                lanes.push(
                    block
                        .cols
                        .map(|x| float::signed_key(row[lattice.col(x, dx)])),
                );
            }
        }
        let medians = median_of_lanes(&mut self.scratch.lanes);
        for (x, median) in block.cols.into_iter().zip(medians) {
            let idx = self.idx(x, block.y);
            self.scratch.significance[idx] = self.scratch.edge[idx] - median;
        }
        self.scratch.significance_known[block.idx] = true;
    }

    fn take_edge(&mut self, block: Block) {
        let view = self.view;
        let signals = WindowMedian {
            data: view.data,
            lattice: view.lattice,
            radius: 2,
        }
        .at(block.y, &block.cols, &mut self.scratch.lanes);
        for (x, signal) in block.cols.into_iter().zip(signals) {
            let pos = USizeVec2::new(x, block.y);
            let noise = view.noise.noise(signal, view.bg(pos));
            let idx = self.idx(x, block.y);
            self.scratch.noise[idx] = noise;
            self.scratch.edge[idx] = view.laplacian(pos) / (2.0 * noise);
        }
        self.scratch.edge_known[block.idx] = true;
    }

    fn block(&self, pos: USizeVec2) -> Block {
        let lattice = self.view.lattice;
        let span = LANES * lattice.step;
        let first = pos.x / span * span + pos.x % lattice.step;
        Block {
            idx: (pos.y - self.first_row) * blocks_per_row(lattice)
                + pos.x / span * lattice.step
                + pos.x % lattice.step,
            y: pos.y,
            cols: array::from_fn(|lane| lattice.col(first, lane as isize)),
        }
    }

    const fn idx(&self, x: usize, y: usize) -> usize {
        (y - self.first_row) * self.view.lattice.size.width + x
    }
}
