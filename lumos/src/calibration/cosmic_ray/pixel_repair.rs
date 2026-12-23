//! [`PixelRepair`]: the in-painting of the pixels a pass found.

use common::par;
use glam::USizeVec2;
use rayon::prelude::*;

use crate::bit_buffer2::BitBuffer2;
use crate::calibration::cosmic_ray::mosaic_view::MosaicView;
use crate::math::statistics;

/// Each pixel `flagged` holds takes the median of its 5×5 neighbours on its grid that neither
/// `flagged` nor `unread` holds, as L.A.Cosmic does. Where none is measured, the window widens a
/// ring at a time up to [`REPAIR_REACH`], and past that the pixel takes its local sky.
#[derive(Debug, Clone, Copy)]
pub(super) struct PixelRepair<'a> {
    pub(super) view: MosaicView<'a>,
    pub(super) flagged: &'a BitBuffer2,
    pub(super) unread: Option<&'a BitBuffer2>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Replacement {
    pub(super) pos: USizeVec2,
    pub(super) value: f32,
}

/// L.A.Cosmic's 5×5.
const WINDOW_REACH: usize = 2;
/// The widest ring a repair reaches for a measured neighbour, a 15×15 window: past that, a pixel's
/// neighbours describe the star or gradient around the hit less well than the local sky does.
const REPAIR_REACH: usize = 7;
/// The rows of flagged pixels one parallel task repairs.
const TASK_ROWS: usize = 64;

impl PixelRepair<'_> {
    /// The new value of every flagged pixel it changes, in row-major order.
    pub(super) fn replacements(self) -> Vec<Replacement> {
        let size = self.view.lattice.size;
        par::into_iter(0..size.height.div_ceil(TASK_ROWS))
            .flat_map_iter(|task| {
                let rows = task * TASK_ROWS..((task + 1) * TASK_ROWS).min(size.height);
                let mut replaced = Vec::new();
                let mut window = Vec::new();
                self.flagged.for_each_set_in(rows, |pos| {
                    let value = self.value(pos, &mut window);
                    if value.to_bits() != self.view.data[size.idx_of(pos)].to_bits() {
                        replaced.push(Replacement { pos, value });
                    }
                });
                replaced
            })
            .collect()
    }

    fn value(self, pos: USizeVec2, window: &mut Vec<f32>) -> f32 {
        let lattice = self.view.lattice;
        window.clear();
        for reach in 0..=REPAIR_REACH {
            if reach > WINDOW_REACH && !window.is_empty() {
                break;
            }
            let reach = reach as isize;
            for dy in -reach..=reach {
                let row = lattice.row(pos.y, dy);
                // The ring's whole top and bottom rows, and the ends of the others.
                let step = if dy.abs() == reach { 1 } else { 2 * reach };
                for dx in (-reach..=reach).step_by(step.unsigned_abs().max(1)) {
                    let at = USizeVec2::new(lattice.col(pos.x, dx), row);
                    if !self.flagged.get_at(at)
                        && self.unread.is_none_or(|unread| !unread.get_at(at))
                    {
                        window.push(self.view.data[lattice.size.idx_of(at)]);
                    }
                }
            }
        }
        if window.is_empty() {
            self.view.bg(pos).local.sky
        } else {
            statistics::median_mut(window)
        }
    }
}
