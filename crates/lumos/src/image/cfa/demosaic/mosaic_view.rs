//! [`MosaicView`]: a frame's mosaic as a demosaic reads it, balanced, and the driver that runs a
//! kernel over its tiles.
//!
//! A kernel reads its input balanced, since its direction decisions compare neighbours of different
//! colors and would read a cast as structure; dcraw, RawTherapee, darktable and ART all balance
//! before they demosaic. [`OutputPlanes`] takes the balance out as the kernel writes: each native
//! sample goes out as it came in, exact, and each interpolated one by [`Balance::removed`].

use std::ops::Range;

use common::{Buffer2, CancelToken, PerWorker, par};
use rayon::prelude::*;

use crate::error::Cancelled;
use crate::image::cfa::demosaic::balance::Balance;
use crate::image::cfa::demosaic::tiled::{NativePixel, OutputPlanes, TileKernel, TilePlace};
use crate::image::cfa::mosaic_pattern::MosaicPattern;
use common::USize2;
use glam::USizeVec2;

/// A frame's mosaic as a demosaic reads it: its samples row by row (calibration may put them
/// outside `[0, 1]`), its size, its `pattern`, and the balance its kernel sees the colors in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MosaicView<'a, P> {
    data: &'a [f32],
    size: USize2,
    pattern: P,
    balance: Balance,
}

impl<'a, P: MosaicPattern> MosaicView<'a, P> {
    /// `data` under `pattern`, unbalanced.
    ///
    /// # Panics
    /// When `data` is empty.
    pub(crate) fn new(data: &'a Buffer2<f32>, pattern: P) -> Self {
        let size = data.size();
        assert!(
            size.pixel_count() > 0,
            "a mosaic of {size} holds no samples"
        );
        let data = data.pixels();
        debug_assert!(
            data.iter().all(|v| v.is_finite()),
            "a mosaic holds NaN or Infinity values"
        );
        Self {
            data,
            size,
            pattern,
            balance: Balance::NONE,
        }
    }

    pub(super) const fn with_balance(self, balance: Balance) -> Self {
        Self { balance, ..self }
    }

    pub(super) const fn frame_width(&self) -> usize {
        self.size.width
    }

    pub(crate) const fn pattern(&self) -> P {
        self.pattern
    }

    #[inline(always)]
    pub(crate) fn balanced(&self, at: USizeVec2) -> f32 {
        let sample = self.data[at.y * self.size.width + at.x];
        self.balance
            .applied(self.pattern.color_at(at).idx(), sample)
    }

    pub(super) const fn balance(&self) -> Balance {
        self.balance
    }

    #[inline(always)]
    pub(crate) fn samples(&self, y: usize, cols: Range<usize>) -> &[f32] {
        let start = y * self.size.width;
        &self.data[start + cols.start..start + cols.end]
    }

    #[inline(always)]
    pub(crate) fn native(&self, at: USizeVec2) -> NativePixel {
        let idx = at.y * self.size.width + at.x;
        NativePixel {
            idx,
            native: self.pattern.color_at(at).idx(),
            sample: self.data[idx],
        }
    }

    /// Demosaic the frame in tiles placed by `kernel.tiling`: each worker makes its tile with
    /// `kernel.new_tile` and runs `kernel.run` on it at each place, which writes into the planes
    /// the part of the place `tiling.margin` or more inside its edges, and nothing else. The
    /// border comes from [`Self::fill_border`].
    ///
    /// # Errors
    ///
    /// [`Cancelled`] when `cancel` is set, between tiles and before the border.
    pub(crate) fn demosaic<T: Send>(
        &self,
        kernel: TileKernel<
            impl Fn() -> T + Sync + Send,
            impl Fn(&mut T, TilePlace, OutputPlanes) + Sync,
        >,
        cancel: &CancelToken,
    ) -> Result<[Vec<f32>; 3], Cancelled> {
        let TileKernel {
            tiling,
            new_tile,
            run,
        } = kernel;
        let pixels = self.size.pixel_count();
        let mut planes = [
            vec![0.0f32; pixels],
            vec![0.0f32; pixels],
            vec![0.0f32; pixels],
        ];
        let places = tiling.places(self.size);
        let out = OutputPlanes::new(&mut planes, self.balance);
        // A tile is made where it is first used: a loop that splits runs on the workers alone and
        // one that does not on its caller alone, so at most the workers' count are made, which the
        // demosaic's footprint charges.
        let tiles = PerWorker::new(|| None);
        par::iter(&places).try_for_each(|&place| {
            let mut slot = tiles.get();
            let tile = slot.get_or_insert_with(&new_tile);
            Cancelled::check(cancel)?;
            run(tile, place, out);
            Ok(())
        })?;
        Cancelled::check(cancel)?;
        let border = if places.is_empty() {
            self.size.width.max(self.size.height)
        } else {
            tiling.border()
        };
        let [r, g, b] = &mut planes;
        self.fill_border([r, g, b], border);
        Ok(planes)
    }

    /// Fill the pixels within `border` of the frame's edge of `out`, row by row in parallel.
    fn fill_border(&self, [out_r, out_g, out_b]: [&mut [f32]; 3], border: usize) {
        let USize2 { width, height } = self.size;
        par::chunks_mut(out_r, width)
            .zip(par::chunks_mut(out_g, width))
            .zip(par::chunks_mut(out_b, width))
            .enumerate()
            .for_each(|(y, ((row_r, row_g), row_b))| {
                let mut fill_span = |span: Range<usize>| {
                    for x in span {
                        let [r, g, b] = self.border_pixel(USizeVec2::new(x, y));
                        row_r[x] = r;
                        row_g[x] = g;
                        row_b[x] = b;
                    }
                };
                if y < border || y + border >= height || 2 * border >= width {
                    fill_span(0..width);
                } else {
                    fill_span(0..border);
                    fill_span(width - border..width);
                }
            });
    }

    /// Each color at `at` of the border: the pixel's own sample in its color, and each other color
    /// from its 3×3 neighbours of that color, those beside it weighted twice the diagonal ones;
    /// where none is of the color, the mean of its samples in the smallest square window around
    /// the pixel that holds any.
    ///
    /// A mean of one color's samples is the same whatever balances that color, so the border
    /// reads the input as it is.
    fn border_pixel(&self, at: USizeVec2) -> [f32; 3] {
        let USize2 { width, height } = self.size;
        let USizeVec2 { x, y } = at;
        let mut sums = [0.0f32; 3];
        let mut weights = [0.0f32; 3];
        for neighbor_y in y.saturating_sub(1)..=(y + 1).min(height - 1) {
            for neighbor_x in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                let weight = match (neighbor_y.abs_diff(y), neighbor_x.abs_diff(x)) {
                    (0, 0) => 0.0,
                    (0, 1) | (1, 0) => 0.5,
                    (1, 1) => 0.25,
                    _ => unreachable!("a 3×3 neighbourhood"),
                };
                let color = self
                    .pattern
                    .color_at(USizeVec2::new(neighbor_x, neighbor_y))
                    .idx();
                sums[color] += self.data[neighbor_y * width + neighbor_x] * weight;
                weights[color] += weight;
            }
        }
        let native = self.pattern.color_at(at).idx();
        let sample = self.data[y * width + x];
        let channel = |color: usize| {
            if color == native {
                sample
            } else if weights[color] > 0.0 {
                sums[color] / weights[color]
            } else {
                self.nearest_mean(at, color).unwrap_or(sample)
            }
        };
        [channel(0), channel(1), channel(2)]
    }

    /// The mean of `color`'s samples in the smallest square window around `at` that holds any, for
    /// a border pixel whose 3×3 neighbourhood has none. `None` only when the whole frame has no
    /// sample of `color`, and the caller keeps the pixel's own sample.
    fn nearest_mean(&self, at: USizeVec2, color: usize) -> Option<f32> {
        let USize2 { width, height } = self.size;
        let USizeVec2 { x, y } = at;
        (2..width.max(height)).find_map(|radius| {
            let mut sum = 0.0f32;
            let mut count = 0usize;
            for neighbor_y in y.saturating_sub(radius)..=(y + radius).min(height - 1) {
                for neighbor_x in x.saturating_sub(radius)..=(x + radius).min(width - 1) {
                    if self
                        .pattern
                        .color_at(USizeVec2::new(neighbor_x, neighbor_y))
                        .idx()
                        == color
                    {
                        sum += self.data[neighbor_y * width + neighbor_x];
                        count += 1;
                    }
                }
            }
            (count > 0).then_some(sum / count as f32)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use common::{Buffer2, CancelToken, WorkerPool};

    use crate::error::Cancelled;
    use crate::image::cfa::bayer_pattern::BayerPattern;
    use crate::image::cfa::demosaic::balance::Balance;
    use crate::image::cfa::demosaic::mosaic_view::MosaicView;
    use crate::image::cfa::demosaic::tiled::{TileKernel, Tiling};
    use crate::internals::cfa::XTRANS_PATTERN;
    use common::USize2;
    use glam::USizeVec2;

    /// A view takes its plane's size, which must not be empty, reads each pixel's own sample as it
    /// is, and balances it by its color's gain: on RGGB, (1, 0) is green under 1, (1, 1) blue
    /// under 4, so 0.5 reads 0.5 and 2.
    #[test]
    fn a_view_reads_its_samples_and_balances_them_by_color() {
        let data = Buffer2::new_filled((6, 4), 0.5);
        let bayer = MosaicView::new(&data, BayerPattern::Rggb)
            .with_balance(Balance::of_gains([2.0, 1.0, 4.0]));
        assert_eq!(bayer.size, USize2::new(6, 4));
        let blue = bayer.native(USizeVec2::new(1, 1));
        assert_eq!((blue.idx, blue.native, blue.sample), (7, 2, 0.5));
        assert_eq!(bayer.balanced(USizeVec2::new(1, 0)), 0.5);
        assert_eq!(bayer.balanced(USizeVec2::new(1, 1)), 2.0);
        assert_eq!(
            MosaicView::new(&data, XTRANS_PATTERN).size,
            USize2::new(6, 4)
        );
        for size in [USize2::new(0, 2), USize2::new(2, 0)] {
            let data = Buffer2::new_default(size);
            let refused = std::panic::catch_unwind(|| {
                MosaicView::new(&data, BayerPattern::Rggb);
            });
            assert!(refused.is_err(), "{size:?}");
        }
    }

    /// A cancel ends the demosaic between tiles: of the nine tiles of 128 a frame of 240 × 238
    /// takes, one worker runs the first, which trips the token, and no other.
    #[test]
    fn a_cancel_stops_between_tiles() {
        let size = USize2::new(240, 238);
        let data = Buffer2::new_filled(size, 0.5);
        let tiling = Tiling {
            tile: 128,
            inset: 0,
            margin: 10,
        };
        assert_eq!(tiling.places(size).len(), 9);
        let cancel = CancelToken::new();
        let calls = AtomicUsize::new(0);
        let kernel = TileKernel {
            tiling,
            new_tile: || (),
            run: |(): &mut (), _, _| {
                calls.fetch_add(1, Ordering::Relaxed);
                cancel.cancel();
            },
        };
        let result = WorkerPool::new("lumos-test", 1)
            .run(|| MosaicView::new(&data, BayerPattern::Rggb).demosaic(kernel, &cancel));
        assert!(matches!(result, Err(Cancelled)), "{result:?}");
        assert_eq!(calls.into_inner(), 1);
    }

    /// The border by hand on RGGB. At (0, 0) of a 2 × 2, a red photosite: green is the mean of the
    /// two beside it, (0.2 + 0.4)/2, and blue the one on its diagonal. A single row holds no blue:
    /// its green takes red as (0.2 + 0.4)/2 and its own sample for blue, and its first red the
    /// green beside it.
    #[test]
    fn a_border_pixel_takes_its_neighbours() {
        let square = Buffer2::new((2, 2), vec![0.1, 0.2, 0.4, 0.8]);
        let row = Buffer2::new((3, 1), vec![0.2, 0.6, 0.4]);
        for (data, x, expected) in [
            (&square, 0, [0.1, 0.3, 0.8]),
            (&row, 1, [0.3, 0.6, 0.6]),
            (&row, 0, [0.2, 0.6, 0.2]),
        ] {
            let view = MosaicView::new(data, BayerPattern::Rggb);
            let found = view.border_pixel(USizeVec2::new(x, 0));
            for (found, expected) in found.into_iter().zip(expected) {
                let off: f32 = found - expected;
                assert!(
                    off.abs() <= f32::EPSILON * expected,
                    "{found} vs {expected}"
                );
            }
        }
    }
}
