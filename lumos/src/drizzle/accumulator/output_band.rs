//! One horizontal slice of the output grid, and the kernels that scatter flux into it.

use simd::Kernel;
use std::ops::Range;

use glam::{DVec2, USizeVec2};

use crate::drizzle::accumulator::band_scan::BandScan;
use crate::drizzle::accumulator::drop_quad::DropQuad;
use crate::drizzle::accumulator::frame_source::{DropOutcome, FrameSource, InputPixel};
use crate::drizzle::accumulator::gaussian_taps::GaussianTaps;
use crate::drizzle::accumulator::kernel_plan::{KernelPlan, LANCZOS_ORDER};
use crate::drizzle::accumulator::output_sums::SumsSpan;
use crate::math::lanczos::lanczos_lut::LANCZOS_LUT_RESOLUTION;
use crate::scratch_pool::{Scratch, ScratchPool, Shapeless};

/// The lattice points of [`QUAD_CORNERS`](crate::drizzle::accumulator::frame_source::QUAD_CORNERS)
/// about a pixel, as offsets from it: lattice point `(j, k)` is input point `(j − ½, k − ½)`.
const LATTICE_CORNERS: [USizeVec2; 4] = [
    USizeVec2::new(0, 0),
    USizeVec2::new(1, 0),
    USizeVec2::new(1, 1),
    USizeVec2::new(0, 1),
];

/// One radial drop's kernel along each axis, one value per output column and per output row of
/// its neighbourhood. Both kernels are separable, so a `(2r + 1)²` neighbourhood needs
/// `2·(2r + 1)` evaluations rather than one per tap, with the same values exactly.
#[derive(Debug, Default)]
pub(super) struct RadialScratch {
    cols: Vec<f32>,
    rows: Vec<f32>,
}

impl Shapeless for RadialScratch {}

/// The square kernel's lattice of pixel corners: lattice point `(j, k)` is input point
/// `(j − ½, k − ½)`, the corner up to four pixels meet at, mapped once for all of them: a fourth of
/// the transforms, and of a SIP map's Newton inversions. At pixfrac 1 the points are the ones each
/// drop would map itself, so the deposits are too.
///
/// Two lattice rows are held, the two an input row's drops span. Each point carries the lattice
/// row it was mapped for, so a band's next input row reuses a row without clearing it. Each lease
/// starts with no point mapped.
#[derive(Debug, Default)]
pub(super) struct CornerLattice {
    rows: [LatticeRow; 2],
}

#[derive(Debug, Default)]
struct LatticeRow {
    /// `k + 1` for a point mapped for lattice row `k`, 0 for one not mapped this frame.
    stamps: Vec<usize>,
    points: Vec<Option<DVec2>>,
}

/// Shaped by the input frame's width. A lease forgets every point: a lattice row has a point more
/// than a frame `width` pixels wide has pixels, and a new frame maps every one differently.
impl Scratch for CornerLattice {
    type Shape = usize;

    fn build(width: usize) -> Self {
        let mut lattice = Self::default();
        lattice.fit(width);
        lattice
    }

    fn fit(&mut self, width: usize) {
        for row in &mut self.rows {
            row.stamps.clear();
            row.stamps.resize(width + 1, 0);
            row.points.clear();
            row.points.resize(width + 1, None);
        }
    }

    fn has_shape(&self, width: usize) -> bool {
        self.rows
            .iter()
            .all(|row| row.stamps.len() == width + 1 && row.points.len() == width + 1)
    }
}

impl CornerLattice {
    /// The corners of the drop `half_drop` either side of `pixel`'s centre, in the order of
    /// [`LATTICE_CORNERS`]: the pixel's own, taken toward each other as a map bilinear over the
    /// pixel takes them, which at a half drop of ½ leaves them as they are. The map bends within a
    /// pixel by its second derivatives, a lens's under 1e-4 of a pixel a pixel², and the drop's
    /// corners move by `(⅛ − half_drop²/2)` of them: under 1e-5 of a pixel at pixfrac 0.8.
    #[inline]
    fn corners(
        &mut self,
        source: &FrameSource<'_>,
        pixel: USizeVec2,
        half_drop: f64,
    ) -> Option<[DVec2; 4]> {
        let mut corners = [DVec2::ZERO; 4];
        for (corner, offset) in corners.iter_mut().zip(LATTICE_CORNERS) {
            *corner = self.corner(source, pixel + offset)?;
        }
        let (near, far) = (0.5 + half_drop, 0.5 - half_drop);
        let [a, b, c, d] = corners;
        let taken = |own: DVec2, beside: DVec2, opposite: DVec2| {
            own * (near * near) + beside * (near * far) + opposite * (far * far)
        };
        Some([
            taken(a, b + d, c),
            taken(b, a + c, d),
            taken(c, b + d, a),
            taken(d, a + c, b),
        ])
    }

    /// Lattice point `point` on the output grid, mapped through `source` the first time it is
    /// asked for in its lattice row.
    #[inline]
    fn corner(&mut self, source: &FrameSource<'_>, point: USizeVec2) -> Option<DVec2> {
        let row = &mut self.rows[point.y % 2];
        if row.stamps[point.x] != point.y + 1 {
            row.points[point.x] = source.pos(point.as_dvec2() - DVec2::splat(0.5));
            row.stamps[point.x] = point.y + 1;
        }
        row.points[point.x]
    }
}

/// One horizontal slice of the output grid: the rows it owns, and every sum restricted to
/// them.
///
/// The scatter cannot be parallelized over the input, since neighbouring input pixels write
/// overlapping output pixels, so it runs over the *output*. A band owns its rows exclusively, so
/// deposits need no synchronisation, and it walks its inputs in the serial order, so every output
/// pixel accumulates in the serial order: bit-identical output whatever the band count, which
/// `band_count_does_not_change_the_result` pins.
#[derive(Debug)]
pub(super) struct OutputBand<'a> {
    pub(super) rows: Range<usize>,
    pub(super) width: usize,
    pub(super) sums: SumsSpan<'a>,
    /// Which band this is, and the input pixels every band scans for this frame, this one's and
    /// the earlier ones', which decide whether a failed inversion is this band's to count.
    pub(super) idx: usize,
    pub(super) scans: &'a [BandScan],
    pub(super) radial: &'a ScratchPool<RadialScratch>,
    pub(super) lattice: &'a ScratchPool<CornerLattice>,
}

impl OutputBand<'_> {
    /// Scatter one frame into this band, returning how many input pixels it is the first to scan
    /// could not be inverted through the warp's SIP correction.
    pub(super) fn distribute(&mut self, source: &FrameSource<'_>, plan: KernelPlan) -> usize {
        let unconverged = self.scatter(source, plan);
        self.sums.count_frame();
        unconverged
    }

    fn scatter(&mut self, source: &FrameSource<'_>, plan: KernelPlan) -> usize {
        match plan {
            // At pixfrac 1 a drop's corners are the lattice's own. A smaller drop's cost less mapped
            // directly than taken from it, but where each is an inversion.
            KernelPlan::Square { half_drop } if half_drop == 0.5 || source.inverts() => {
                let mut lattice = self.lattice.acquire();
                debug_assert!(lattice.has_shape(source.width()));
                self.distribute_square(source, |pixel| {
                    source.quad_of(pixel, || lattice.corners(source, pixel.pos, half_drop))
                })
            }
            KernelPlan::Square { half_drop } => {
                self.distribute_square(source, |pixel| source.quad(pixel, half_drop))
            }
            KernelPlan::Turbo {
                half_drop,
                inv_area,
            } => self.distribute_turbo(source, half_drop, inv_area),
            KernelPlan::Point => self.distribute_point(source),
            KernelPlan::Gaussian {
                radius,
                inv_2sigma_sq,
            } => self.distribute_radial(source, radius, |nearest, out| {
                GaussianTaps {
                    radius,
                    nearest,
                    inv_2sigma_sq,
                    out,
                }
                .dispatch();
            }),
            KernelPlan::Lanczos { radius } => {
                // The warp's table, within 1.1e-7 of the kernel: two `sin`s and two divisions a
                // tap, fourteen taps a drop, become two reads and a fused multiply-add.
                let lut = LANCZOS_ORDER.lut();
                self.distribute_radial(source, radius, |nearest, out| {
                    out.clear();
                    out.extend((-radius..=radius).map(|step| {
                        let distance = (step as f64 + nearest) as f32;
                        lut.at(distance.abs() * LANCZOS_LUT_RESOLUTION as f32)
                    }));
                })
            }
        }
    }

    /// Walk every input pixel whose drop can reach this band, and return how many of them this band
    /// is the first to scan and could not invert.
    ///
    /// The one place the input is scanned: the kernels differ in the shape they give a drop, not in
    /// how they find the pixels. A pixel that does not invert is visited by every band whose scan
    /// reaches its row but counted by the first, so each is counted once.
    #[inline]
    fn scan<T>(
        &mut self,
        source: &FrameSource<'_>,
        mut drop: impl FnMut(InputPixel) -> DropOutcome<T>,
        mut deposit: impl FnMut(&mut Self, InputPixel, T),
    ) -> usize {
        let width = source.width();
        let mut unconverged = 0;
        let scan = &self.scans[self.idx];
        for iy in scan.rows() {
            let row = iy * width;
            for ix in scan.cols(iy) {
                let pixel = InputPixel {
                    pos: USizeVec2::new(ix, iy),
                    idx: row + ix,
                };
                match drop(pixel) {
                    DropOutcome::Landed(landed) => deposit(self, pixel, landed),
                    DropOutcome::Empty => {}
                    DropOutcome::Unconverged => {
                        unconverged += usize::from(
                            !self.scans[..self.idx]
                                .iter()
                                .any(|scan| scan.contains(pixel.pos)),
                        );
                    }
                }
            }
        }
        unconverged
    }

    fn distribute_turbo(
        &mut self,
        source: &FrameSource<'_>,
        half_drop: f64,
        inv_area: f64,
    ) -> usize {
        self.scan(
            source,
            |pixel| source.centre(pixel),
            |band, pixel, centre| {
                // Integer-centred: input pixel `i` is at coordinate `i`, output pixel `o` the
                // cell `[o - 0.5, o + 0.5)`, so a drop touches `round(min) ..= round(max)`.
                let (top, bottom) = (centre.y - half_drop, centre.y + half_drop);
                let (left, right) = (centre.x - half_drop, centre.x + half_drop);
                let Some(rows) = band.deposit_rows(top, bottom) else {
                    return;
                };
                let cols = band.deposit_cols(left, right);
                if cols.is_empty() {
                    return;
                }

                let fluxes = source.fluxes(pixel, centre);
                for oy in rows {
                    // The drop is axis-aligned, so its vertical overlap is the same in every column.
                    let overlap_y = bottom.min(oy as f64 + 0.5) - top.max(oy as f64 - 0.5);
                    if overlap_y <= 0.0 {
                        continue;
                    }
                    let base = band.row_base(oy);
                    for ox in cols.clone() {
                        let overlap_x = right.min(ox as f64 + 0.5) - left.max(ox as f64 - 0.5);
                        if overlap_x > 0.0 {
                            band.sums.add(
                                &fluxes,
                                base + ox,
                                (inv_area * overlap_x * overlap_y) as f32,
                            );
                        }
                    }
                }
            },
        )
    }

    /// Square kernel: true polygon clipping, each output pixel in the drop's bounding box taking
    /// the exact overlap of [`DropQuad::overlap`]. Reference: `STScI` cdrizzlebox.c
    /// `do_kernel_square`.
    fn distribute_square(
        &mut self,
        source: &FrameSource<'_>,
        quad: impl FnMut(InputPixel) -> DropOutcome<DropQuad>,
    ) -> usize {
        self.scan(source, quad, |band, pixel, drop| {
            let min = drop
                .corners
                .iter()
                .copied()
                .fold(DVec2::splat(f64::INFINITY), DVec2::min);
            let max = drop
                .corners
                .iter()
                .copied()
                .fold(DVec2::splat(f64::NEG_INFINITY), DVec2::max);
            let Some(rows) = band.deposit_rows(min.y, max.y) else {
                return;
            };
            let cols = band.deposit_cols(min.x, max.x);
            if cols.is_empty() {
                return;
            }

            let fluxes = source.fluxes(pixel, drop.centre());
            for oy in rows {
                let base = band.row_base(oy);
                for ox in cols.clone() {
                    // The overlap clips against the unit square, so it takes the cell's lower-left
                    // corner, not its centre.
                    let corner = DVec2::new(ox as f64 - 0.5, oy as f64 - 0.5);
                    let overlap = drop.overlap(corner);
                    if overlap > 0.0 {
                        band.sums
                            .add(&fluxes, base + ox, (overlap * drop.density) as f32);
                    }
                }
            }
        })
    }

    /// Point kernel: fastest, needs good dithering.
    fn distribute_point(&mut self, source: &FrameSource<'_>) -> usize {
        self.scan(
            source,
            |pixel| source.centre(pixel),
            |band, pixel, centre| {
                // All the flux lands in the pixel nearest the drop's centre.
                let Some(rows) = band.deposit_rows(centre.y, centre.y) else {
                    return;
                };
                let cols = band.deposit_cols(centre.x, centre.x);
                if cols.is_empty() {
                    return;
                }

                let fluxes = source.fluxes(pixel, centre);
                let idx = band.row_base(rows.start) + cols.start;
                band.sums.add(&fluxes, idx, 1.0);
            },
        )
    }

    /// A separable radial kernel, shared by Gaussian and Lanczos: `kernel(dx)·kernel(dy)` over the
    /// output pixels within `radius` of the drop's rounded centre, normalized so the weights sum
    /// to 1.
    ///
    /// `taps(nearest, out)` fills `out` with one axis's `2·radius + 1` taps, from `−radius` to
    /// `radius` pixels off the drop's nearest output pixel, whose centre lies `nearest` from the
    /// drop's, at most half a pixel. A factor common to every tap of an axis cancels in the
    /// normalization, so a kernel may scale an axis to keep its sum representable, and must keep it
    /// positive.
    ///
    /// The normalizer runs over the drop's **whole** neighbourhood, past the edge of the output
    /// grid: it has to be the same number in every band, and flux that falls off the grid is lost
    /// rather than redistributed inward, so an edge pixel's weight records how little of the drop
    /// landed. Separable, it is the product of the two axes' sums.
    fn distribute_radial(
        &mut self,
        source: &FrameSource<'_>,
        radius: isize,
        taps: impl Fn(f64, &mut Vec<f32>),
    ) -> usize {
        let mut scratch = self.radial.acquire();
        let reach = radius as f64;
        self.scan(
            source,
            |pixel| source.centre(pixel),
            |band, pixel, centre| {
                // Integer-centred: output pixel `o` is centred at `o`, so the neighbourhood is the
                // `radius` pixels around the drop's rounded centre.
                let nearest_row = centre.y.round();
                let nearest_col = centre.x.round();

                // Both tests come before a single tap is evaluated: a drop landing outside this
                // band (every band's over-scan produces them) must not build one. They also bound
                // the neighbourhood's centre to the grid, so the offsets below cannot overflow.
                let Some(rows) = band.deposit_rows(nearest_row - reach, nearest_row + reach) else {
                    return;
                };
                if band
                    .deposit_cols(nearest_col - reach, nearest_col + reach)
                    .is_empty()
                {
                    return;
                }

                let centre_row = nearest_row as isize;
                let centre_col = nearest_col as isize;
                let offsets = -radius..=radius;
                taps(nearest_col - centre.x, &mut scratch.cols);
                taps(nearest_row - centre.y, &mut scratch.rows);
                debug_assert_eq!(scratch.cols.len(), offsets.clone().count());
                debug_assert_eq!(scratch.rows.len(), offsets.clone().count());
                let total = scratch.cols.iter().sum::<f32>() * scratch.rows.iter().sum::<f32>();
                debug_assert!(total > 0.0, "a radial kernel's taps sum to {total}");
                let fluxes = source.fluxes(pixel, centre);
                let normalizer = 1.0 / total;
                for (oy, &row_value) in offsets.clone().map(|dy| centre_row + dy).zip(&scratch.rows)
                {
                    let Ok(oy) = usize::try_from(oy) else {
                        continue;
                    };
                    if !rows.contains(&oy) {
                        continue;
                    }
                    let base = band.row_base(oy);
                    for (ox, &col_value) in
                        offsets.clone().map(|dx| centre_col + dx).zip(&scratch.cols)
                    {
                        if let Ok(ox) = usize::try_from(ox)
                            && ox < band.width
                        {
                            band.sums
                                .add(&fluxes, base + ox, col_value * row_value * normalizer);
                        }
                    }
                }
            },
        )
    }

    /// The rows of a drop spanning `[first, last]` output rows that this band owns, or `None` when
    /// it owns none: the early skip that keeps a band's cost proportional to what reaches it.
    #[inline]
    #[expect(
        clippy::cast_sign_loss,
        reason = "each bound is held at 0 or above first, and the cast saturates at the top"
    )]
    fn deposit_rows(&self, first: f64, last: f64) -> Option<Range<usize>> {
        let start = (first.round().max(0.0) as usize).max(self.rows.start);
        let end = ((last.round() + 1.0).max(0.0) as usize).min(self.rows.end);
        (start < end).then_some(start..end)
    }

    /// The columns of a drop spanning `[first, last]` output columns, clamped to the band, which
    /// spans the full output width.
    #[inline]
    #[expect(
        clippy::cast_sign_loss,
        reason = "each bound is held at 0 or above first, and the cast saturates at the top"
    )]
    fn deposit_cols(&self, first: f64, last: f64) -> Range<usize> {
        let start = (first.round().max(0.0) as usize).min(self.width);
        let end = ((last.round() + 1.0).max(0.0) as usize).min(self.width);
        start..end
    }

    #[inline]
    fn row_base(&self, oy: usize) -> usize {
        debug_assert!(self.rows.contains(&oy), "deposit outside the band");
        (oy - self.rows.start) * self.width
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::combine::combined::FrameTerms;
    use crate::drizzle::accumulator::frame_source::FrameTake;
    use crate::drizzle::deposit::Deposit;
    use crate::drizzle::drizzle_frame::DrizzleFrame;
    use crate::drizzle::drizzle_geometry::DrizzleGeometry;
    use crate::drizzle::drizzle_sampling::{DrizzleSampling, DrizzleScale};
    use crate::internals::images::mono_image;
    use crate::registration::distortion::sip::SipModel;
    use crate::registration::distortion::sip::sip_order::SipOrder;
    use crate::registration::transform::Transform;
    use crate::registration::warp_transform::WarpTransform;
    use common::USize2;

    #[derive(Debug)]
    struct LatticeCase {
        name: &'static str,
        warp: WarpTransform,
        folds: bool,
    }

    /// The corner lattice gives every drop at pixfrac 1 the quadrilateral it would map itself, bit
    /// for bit (corners, weight and the failures of a SIP inverse alike), whatever order its drops
    /// are asked for in: rows forward, as the scan walks them, and a column at a time, which
    /// leaves every lattice row half stale. Over a homography, whose corners each divide by their
    /// own denominator, and a SIP warp whose field `−0.05·d²` folds 10 pixels right of the centre,
    /// so its inverse fails at the input pixels past the fold, and only there.
    #[test]
    fn the_corner_lattice_maps_the_corners_each_drop_would() {
        let size = USize2::new(24, 16);
        let image = mono_image(size, vec![1.0; size.pixel_count()]);
        let centre = DVec2::new(12.0, 8.0);
        let reference: Vec<DVec2> = (0..size.height)
            .flat_map(|y| (0..size.width).map(move |x| DVec2::new(x as f64, y as f64)))
            .collect();
        let bend = |r: DVec2| {
            let d = r - centre;
            r + DVec2::new(-0.05 * d.x * d.x, 0.004 * d.x * d.y)
        };
        let target: Vec<DVec2> = reference.iter().map(|&r| bend(r)).collect();
        let identity = Transform::identity();
        let sip = SipModel {
            order: SipOrder::Three,
            origin: centre,
        }
        .fitted_under(&identity, &reference, &target);
        let warps = [
            LatticeCase {
                name: "homography",
                warp: WarpTransform::from(Transform::homography([
                    1.01, 0.02, 1.5, -0.01, 0.99, -0.7, 3e-4, -2e-4,
                ])),
                folds: false,
            },
            LatticeCase {
                name: "sip",
                warp: WarpTransform::with_sip(identity, sip),
                folds: true,
            },
        ];
        let same = |a: DropOutcome<DropQuad>, b: DropOutcome<DropQuad>| match (a, b) {
            (DropOutcome::Landed(a), DropOutcome::Landed(b)) => {
                a.corners.map(|c| c.to_array().map(f64::to_bits))
                    == b.corners.map(|c| c.to_array().map(f64::to_bits))
                    && a.density.to_bits() == b.density.to_bits()
            }
            (DropOutcome::Empty, DropOutcome::Empty)
            | (DropOutcome::Unconverged, DropOutcome::Unconverged) => true,
            _ => false,
        };
        for LatticeCase { name, warp, folds } in warps {
            let frame = DrizzleFrame::new(image.clone(), warp);
            let sampling = DrizzleSampling::Point {
                scale: DrizzleScale::new(2.0),
            };
            let geometry =
                DrizzleGeometry::checked(image.desc(), image.size(), Deposit::of(&image), sampling)
                    .unwrap();
            let terms = FrameTerms::alike(1);
            let take = FrameTake {
                terms: &terms,
                mask: None,
            };
            let source = FrameSource::new(&frame, take, geometry, false);
            let pixel = |x: usize, y: usize| InputPixel {
                pos: USizeVec2::new(x, y),
                idx: y * size.width + x,
            };
            let rows_first = (0..size.height).flat_map(|y| (0..size.width).map(move |x| (x, y)));
            let cols_first = (0..size.width).flat_map(|x| (0..size.height).map(move |y| (x, y)));
            let mut unconverged = 0;
            for (order, walk) in [
                ("rows", rows_first.collect::<Vec<_>>()),
                ("columns", cols_first.collect()),
            ] {
                let mut lattice = CornerLattice::build(size.width);
                for (x, y) in walk {
                    let own = source.quad(pixel(x, y), 0.5);
                    unconverged += usize::from(matches!(own, DropOutcome::Unconverged));
                    let shared = source.quad_of(pixel(x, y), || {
                        lattice.corners(&source, USizeVec2::new(x, y), 0.5)
                    });
                    assert!(same(own, shared), "{name} {order}: pixel ({x}, {y})");
                }
            }
            assert_eq!(
                unconverged > 0,
                folds,
                "{name}: {unconverged} drops unconverged"
            );
        }
    }

    /// A drop smaller than its pixel takes its corners from the lattice where it would map them
    /// itself: to rounding under an affine map, and to `(⅛ − h²/2)·(∂²x + ∂²y)` under one that
    /// bends, `h` the half drop. The warp bends by `10⁻⁴·dx²` in x, so its inverse by `−10⁻⁴·dx²`
    /// near the centre, a second derivative of `−2·10⁻⁴`, twice that on the output at scale 2: at
    /// `h = 0.4` each corner lies `0.045·4·10⁻⁴ = 1.8·10⁻⁵` off in x, and none in y.
    #[test]
    fn a_smaller_drops_corners_come_from_the_lattice() {
        let size = USize2::new(24, 16);
        let image = mono_image(size, vec![1.0; size.pixel_count()]);
        let centre = DVec2::new(12.0, 8.0);
        let reference: Vec<DVec2> = (0..size.pixel_count())
            .map(|idx| size.point_of(idx).as_dvec2())
            .collect();
        let target: Vec<DVec2> = reference
            .iter()
            .map(|&r| r + DVec2::new(1e-4 * (r.x - centre.x) * (r.x - centre.x), 0.0))
            .collect();
        let identity = Transform::identity();
        let bent = SipModel {
            order: SipOrder::Two,
            origin: centre,
        }
        .fitted_under(&identity, &reference, &target);
        let turned = Transform::similarity(DVec2::new(1.3, -0.4), 0.3, 1.02);
        for (name, warp, off_x, tolerance) in [
            ("affine", WarpTransform::from(turned), 0.0, 1e-9),
            (
                "bent",
                WarpTransform::with_sip(identity, bent),
                1.8e-5,
                2e-7,
            ),
        ] {
            let frame = DrizzleFrame::new(image.clone(), warp);
            let sampling = DrizzleSampling::Point {
                scale: DrizzleScale::new(2.0),
            };
            let geometry =
                DrizzleGeometry::checked(image.desc(), image.size(), Deposit::of(&image), sampling)
                    .unwrap();
            let terms = FrameTerms::alike(1);
            let take = FrameTake {
                terms: &terms,
                mask: None,
            };
            let source = FrameSource::new(&frame, take, geometry, false);
            let mut lattice = CornerLattice::build(size.width);
            for idx in 0..size.pixel_count() {
                let pos = size.point_of(idx);
                let DropOutcome::Landed(own) = source.quad(InputPixel { pos, idx }, 0.4) else {
                    panic!("{name}: the drop at {pos} lands");
                };
                let shared = lattice.corners(&source, pos, 0.4).unwrap();
                for (own, shared) in own.corners.into_iter().zip(shared) {
                    let off = (shared - own).abs() - DVec2::new(off_x, 0.0);
                    assert!(off.abs().max_element() < tolerance, "{name} {pos}: {off}");
                }
            }
        }
    }
}
