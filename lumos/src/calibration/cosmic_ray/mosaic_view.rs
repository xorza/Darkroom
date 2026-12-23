//! [`MosaicView`]: a mosaic with what each of its pixels is judged against.

use common::{Buffer2, Libm};
use glam::USizeVec2;

use crate::calibration::cosmic_ray::lattice::Lattice;
use crate::calibration::cosmic_ray::noise_model::{NoiseModel, PixelBg, PixelBgs};
use crate::image::cfa::cfa_type::CfaType;

/// The share of a seed's light that each opposite pair of its neighbours holds, on average, when
/// it is a star, and the noise allowed for on either side, in σ. LSST takes 0.35 of the share its
/// PSF gives, and 2σ. The pass runs before any star is measured, and a neighbour is of another
/// color, so the share is a bound under a red star's in green and blue: 0.15 takes more of their
/// cores. 2σ loses 3 % of the pixels of small hits.
const STAR_SHARE: f32 = 0.1;
const STAR_SIGMAS: f32 = 1.0;

/// A calibrated mosaic, its same-color grids, and each pixel's background and noise.
#[derive(Debug, Clone, Copy)]
pub(super) struct MosaicView<'a> {
    pub(super) data: &'a Buffer2<f32>,
    pub(super) cfa_type: CfaType,
    pub(super) lattice: Lattice,
    pub(super) noise: NoiseModel,
    pub(super) bgs: PixelBgs<'a>,
}

impl MosaicView<'_> {
    pub(super) fn bg(&self, pos: USizeVec2) -> PixelBg {
        self.bgs.at(self.cfa_type.slot_at(pos), pos)
    }

    /// The clipped Laplacian `L⁺` of the ×2-subsampled plane at `pos`.
    pub(super) fn laplacian(&self, pos: USizeVec2) -> f32 {
        let lattice = self.lattice;
        let row = self.data.row(pos.y);
        laplacian_of(
            row[pos.x],
            [
                self.data.row(lattice.row(pos.y, -1))[pos.x],
                self.data.row(lattice.row(pos.y, 1))[pos.x],
                row[lattice.col(pos.x, -1)],
                row[lattice.col(pos.x, 1)],
            ],
        )
    }

    /// [`Self::laplacian`] at every pixel of row `y`.
    pub(super) fn laplacian_row(&self, y: usize, out: &mut [f32]) {
        let Lattice { size, step } = self.lattice;
        let row = self.data.row(y);
        let up = self.data.row(self.lattice.row(y, -1));
        let down = self.data.row(self.lattice.row(y, 1));
        let inner = step..size.width.saturating_sub(step).max(step);
        for x in (0..step.min(size.width)).chain(inner.end..size.width) {
            out[x] = self.laplacian(USizeVec2::new(x, y));
        }
        if inner.is_empty() {
            return;
        }
        for (((((out, &value), &up), &down), &left), &right) in out[inner.clone()]
            .iter_mut()
            .zip(&row[inner.clone()])
            .zip(&up[inner.clone()])
            .zip(&down[inner])
            .zip(row)
            .zip(&row[2 * step..])
        {
            *out = laplacian_of(value, [up, down, left, right]);
        }
    }

    /// No more than the local σ of any pixel in row `y`.
    pub(super) fn noise_floor(&self, y: usize) -> f32 {
        (0..self.lattice.step)
            .map(|x| self.cfa_type.slot_at(USizeVec2::new(x, y)))
            .map(|color| self.bgs.mesh.noise_floor(color, y))
            .fold(f32::INFINITY, f32::min)
    }

    /// Whether the light at `pos` spreads as a star's does, over all four directions: the third
    /// condition of LSST's cosmic-ray finder (`condition_3` in [`CR.cc`]). Each opposite pair of
    /// the eight pixels around holds, on average, [`STAR_SHARE`] of its light. A hit has a
    /// direction without.
    ///
    /// The neighbours are the mosaic's nearest, each over its own color's sky, as the nearest of
    /// one color are two pixels off, where a sharp star has no light left. On the frame's border,
    /// where a pair lacks a pixel, nothing is told to be a star.
    ///
    /// [`CR.cc`]: https://github.com/lsst/meas_algorithms/blob/main/src/CR.cc
    pub(super) fn is_star(&self, pos: USizeVec2) -> bool {
        let size = self.lattice.size;
        if pos.x == 0 || pos.y == 0 || pos.x + 1 == size.width || pos.y + 1 == size.height {
            return false;
        }
        let value = self.data[size.idx_of(pos)];
        let bg = self.bg(pos);
        let least = STAR_SHARE * (value - bg.local.sky - STAR_SIGMAS * self.noise.noise(value, bg));
        let around = |dx: usize, dy: usize| {
            let at = USizeVec2::new(pos.x + dx - 1, pos.y + dy - 1);
            let local = self.bg(at).local;
            (self.data[size.idx_of(at)] - local.sky, local.noise)
        };
        [
            ((0, 1), (2, 1)),
            ((1, 0), (1, 2)),
            ((0, 0), (2, 2)),
            ((2, 0), (0, 2)),
        ]
        .into_iter()
        .all(|(a, b)| {
            let ((light_a, sigma_a), (light_b, sigma_b)) = (around(a.0, a.1), around(b.0, b.1));
            let sigma = 0.5 * sigma_a.libm_hypot(sigma_b);
            f32::midpoint(light_a, light_b) + STAR_SIGMAS * sigma >= least
        })
    }
}

/// The Laplacian `[[0,−1,0],[−1,4,−1],[0,−1,0]]` of the plane with each pixel doubled on both axes,
/// its negatives clipped and each 2×2 block averaged, from a pixel and its neighbours above, below,
/// left and right. Two of a quarter pixel's four neighbours are the pixel itself.
#[inline(always)]
const fn laplacian_of(value: f32, [up, down, left, right]: [f32; 4]) -> f32 {
    let twice = value + value;
    0.25 * ((twice - up - left).max(0.0)
        + (twice - up - right).max(0.0)
        + (twice - down - left).max(0.0)
        + (twice - down - right).max(0.0))
}
