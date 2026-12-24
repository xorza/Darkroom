use std::collections::BTreeMap;
use std::iter;

use common::Buffer2;
use common::Libm;
use glam::{DVec2, USizeVec2};
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::math::lanczos::lanczos_lut::{LANCZOS_LUT_RESOLUTION, LanczosOrder};
use crate::registration::resample::cut_window::WindowScratch;
use crate::registration::resample::flagged_sources::{FlagScratch, FlaggedSources, Validity};
use crate::registration::resample::frame_sampler::{
    FilterSampling, FrameSampler, RowOutput, SampleMethod, SampleRow,
};
use crate::registration::resample::source_pos::{AxisPos, SourcePos};
use crate::registration::resample::tap_window::SourcePlane;
use crate::registration::resample::warp_config::{InterpolationMethod, Ringing, WarpConfig};
use crate::registration::resample::warp_kernel::internals::bicubic_kernel;
use crate::registration::resample::warp_kernel::{Filter, WarpKernel};
use crate::registration::resample::{WarpExtent, WarpSizes};
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use common::USize2;
use simd::IsaTier;

/// What the rules give at a position; the ringing floor decides between each channel's two values.
#[derive(Debug, Clone)]
struct Expected {
    channels: Vec<ExpectedValue>,
    coverage: f64,
    confidence: f64,
    tolerance: f64,
    flags: QualityFlags,
}

#[derive(Debug, Clone, Copy)]
struct ExpectedValue {
    kept: f64,
    /// The least pixel around the position, `−∞` where nothing holds the value from below.
    floor: f64,
}

impl ExpectedValue {
    const fn kept(kept: f64) -> Self {
        Self {
            kept,
            floor: f64::NEG_INFINITY,
        }
    }

    const fn under(self, ringing: Ringing) -> f64 {
        match ringing {
            Ringing::Floored => self.kept.max(self.floor),
            Ringing::Kept => self.kept,
        }
    }
}

/// A frame's planes, its validity when it excludes pixels, and its flags when it has any.
#[derive(Debug)]
struct Oracle<'a> {
    planes: Vec<SourcePlane<'a>>,
    validity: Option<Validity<'a>>,
    flags: Option<&'a PixelFlags>,
    size: USize2,
}

/// A window's weight on each source pixel, its excluded taps' moved onto their neighbours.
#[derive(Debug, Default)]
struct OracleWindow {
    weights: BTreeMap<(i64, i64), f64>,
    /// `Σ|L|` of the taps that hold data, and of all.
    measured: f64,
    whole: f64,
    taps: usize,
}

impl OracleWindow {
    fn total(&self) -> f64 {
        self.weights.values().sum()
    }

    fn square(&self) -> f64 {
        self.weights.values().map(|weight| weight * weight).sum()
    }

    fn magnitude(&self) -> f64 {
        self.weights.values().map(|weight| weight.abs()).sum()
    }
}

impl Oracle<'_> {
    fn size(&self) -> USize2 {
        self.size
    }

    fn at(plane: SourcePlane<'_>, (x, y): (usize, usize)) -> f32 {
        plane.pixels[y * plane.width + x]
    }

    fn idx(x: i64, y: i64) -> (usize, usize) {
        (usize::try_from(x).unwrap(), usize::try_from(y).unwrap())
    }

    fn valid(&self, x: i64, y: i64) -> bool {
        let size = self.size();
        (0..size.width as i64).contains(&x)
            && (0..size.height as i64).contains(&y)
            && self.validity.is_none_or(|validity| {
                let (x, y) = Self::idx(x, y);
                validity.holds(y * size.width + x)
            })
    }

    /// The taps of `filter` at `stretch` around `at` and their f32 weights: the fixed window of
    /// `2·radius` taps unstretched, every tap whose f32 distance is within the reach otherwise,
    /// and a tap at or past the reach weighing zero. The reach stops short of the stretched radius
    /// by where the kernel falls under `w = 2⁻²⁷`: `a·√w/(1 + √w)` for Lanczos-`a`, `√(2w)` for
    /// Catmull-Rom, `w` for the tent.
    fn axis(filter: Filter, stretch: f32, at: AxisPos) -> Vec<(i64, f32)> {
        let AxisPos { cell, frac } = at;
        let w = 2f64.libm_powi(-27);
        let (radius, tolerance) = match filter {
            Filter::Bilinear => (1, w),
            Filter::Bicubic => (2, (2.0 * w).sqrt()),
            Filter::Lanczos(order) => (
                order.a() as i32,
                order.a() as f64 * w.sqrt() / (1.0 + w.sqrt()),
            ),
        };
        let reach = ((f64::from(radius) - tolerance) * f64::from(stretch)) as f32;
        let distance = |t: i32| (t as f32 - frac).abs();
        let taps: Vec<i32> = if stretch == 1.0 {
            (1 - radius..=radius).collect()
        } else {
            (-4 * radius..=4 * radius + 1)
                .filter(|&t| distance(t) < reach)
                .collect()
        };
        taps.into_iter()
            .map(|t| {
                let distance = distance(t);
                let weight = match filter {
                    _ if distance >= reach => 0.0,
                    Filter::Lanczos(order) => order
                        .lut()
                        .at(distance * (LANCZOS_LUT_RESOLUTION as f32 / stretch)),
                    Filter::Bicubic => bicubic_kernel(distance * (1.0 / stretch)),
                    Filter::Bilinear => (1.0 - distance * (1.0 / stretch)).max(0.0),
                };
                (i64::from(cell + t), weight)
            })
            .collect()
    }

    /// The taps `xs × ys`. An excluded one takes `(4f(−1) + 4f(1) − f(−2) − f(2))/6` along an axis
    /// whose four neighbours hold data, the mean of the nearest two where only they do, and the
    /// average of the axes that give one; with neither it is dropped.
    fn window(&self, xs: &[(i64, f32)], ys: &[(i64, f32)]) -> OracleWindow {
        let mut window = OracleWindow {
            taps: xs.len().max(ys.len()),
            ..OracleWindow::default()
        };
        for &(y, wy) in ys {
            for &(x, wx) in xs {
                let weight = f64::from(wx) * f64::from(wy);
                window.whole += weight.abs();
                let inside = (0..self.size.width as i64).contains(&x)
                    && (0..self.size.height as i64).contains(&y);
                if !inside {
                    continue;
                }
                if self.valid(x, y) {
                    window.measured += weight.abs();
                    *window.weights.entry((x, y)).or_default() += weight;
                    continue;
                }
                let axes: Vec<Vec<((i64, i64), f64)>> = [(1, 0), (0, 1)]
                    .into_iter()
                    .filter_map(|(dx, dy)| {
                        let at = |k: i64| (x + k * dx, y + k * dy);
                        let holds = |k: i64| self.valid(at(k).0, at(k).1);
                        if !(holds(-1) && holds(1)) {
                            None
                        } else if holds(-2) && holds(2) {
                            let share = [(-2, -1.0), (-1, 4.0), (1, 4.0), (2, -1.0)];
                            Some(share.map(|(k, share)| (at(k), share / 6.0)).to_vec())
                        } else {
                            Some(vec![(at(-1), 0.5), (at(1), 0.5)])
                        }
                    })
                    .collect();
                for &(at, share) in axes.iter().flatten() {
                    *window.weights.entry(at).or_default() += weight * share / axes.len() as f64;
                }
            }
        }
        window
    }

    /// The least valid pixel of `plane` in the 4 × 4 around `pos`, or within `2·stretch` of it.
    fn floor(&self, plane: SourcePlane<'_>, pos: SourcePos, stretch: f32) -> f64 {
        let near = |cell: i32, frac: f32| {
            (-20..=20)
                .filter(move |&t: &i32| {
                    if stretch == 1.0 {
                        (-1..=2).contains(&t)
                    } else {
                        (t as f32 - frac).abs() < 2.0 * stretch
                    }
                })
                .map(move |t| i64::from(cell + t))
        };
        let mut least = f64::INFINITY;
        for y in near(pos.cell_y, pos.fy) {
            for x in near(pos.cell_x, pos.fx) {
                if self.valid(x, y) {
                    least = least.min(f64::from(Self::at(plane, Self::idx(x, y))));
                }
            }
        }
        if least.is_finite() {
            least
        } else {
            f64::NEG_INFINITY
        }
    }

    fn largest(&self) -> f64 {
        self.planes
            .iter()
            .flat_map(|plane| plane.pixels)
            .fold(0.0f64, |m, &v| m.max(f64::from(v).abs()))
    }

    fn no_data(&self) -> Expected {
        Expected {
            channels: vec![ExpectedValue::kept(0.0); self.planes.len()],
            coverage: 0.0,
            confidence: 0.0,
            tolerance: 0.0,
            flags: QualityFlags::default(),
        }
    }

    fn carried(&self, idx: usize) -> QualityFlags {
        let Some(flags) = self.flags.map(|flags| flags.at(idx)) else {
            return QualityFlags::default();
        };
        if flags.intersects(QualityFlags::RESAMPLE_EXCLUDED) {
            QualityFlags::default()
        } else {
            flags.intersection(QualityFlags::RESAMPLE_CARRIED)
        }
    }

    fn carried_in(&self, window: &OracleWindow) -> QualityFlags {
        window
            .weights
            .iter()
            .filter(|&(_, &weight)| weight != 0.0)
            .fold(QualityFlags::default(), |carried, (&(x, y), _)| {
                let (x, y) = Self::idx(x, y);
                carried.union(self.carried(y * self.size.width + x))
            })
    }

    fn sample(&self, pos: Option<SourcePos>, filter: Option<Stretched>) -> Expected {
        let Some(pos) = pos else {
            return self.no_data();
        };
        let Some(Stretched { filter, stretch }) = filter else {
            let idx = pos.nearest_idx(self.size());
            let (x, y) = (idx % self.size().width, idx / self.size().width);
            if !self.valid(x as i64, y as i64) {
                return self.no_data();
            }
            return Expected {
                channels: self
                    .planes
                    .iter()
                    .map(|&plane| ExpectedValue::kept(f64::from(Self::at(plane, (x, y)))))
                    .collect(),
                coverage: 1.0,
                confidence: 1.0,
                tolerance: 0.0,
                flags: self.carried(idx),
            };
        };
        let xs = Self::axis(filter, stretch, pos.x());
        let ys = Self::axis(filter, stretch, pos.y());
        let mut window = self.window(&xs, &ys);
        let coverage = (window.measured / window.whole).min(1.0);
        if coverage <= 0.0 {
            return self.no_data();
        }
        let total = window.total();
        if total <= 0.0 || total * total < window.square() * (1.0 - 1e-6) {
            let xs = Self::axis(Filter::Bilinear, stretch, pos.x());
            let ys = Self::axis(Filter::Bilinear, stretch, pos.y());
            window = self.window(&xs, &ys);
            if window.total() <= 0.0 {
                return self.no_data();
            }
        }
        let total = window.total();
        let n = (window.taps * window.taps) as f64;
        let tolerance =
            4.0 * n * f64::from(f32::EPSILON) * self.largest() * window.magnitude() / total;
        let channels = self
            .planes
            .iter()
            .map(|&plane| ExpectedValue {
                kept: window
                    .weights
                    .iter()
                    .map(|(&(x, y), weight)| weight * f64::from(Self::at(plane, Self::idx(x, y))))
                    .sum::<f64>()
                    / total,
                floor: self.floor(plane, pos, stretch),
            })
            .collect();
        Expected {
            channels,
            coverage,
            confidence: total * total / window.square(),
            tolerance,
            flags: self.carried_in(&window),
        }
    }
}

fn fixture(size: USize2, seed: usize) -> Buffer2<f32> {
    Buffer2::from_fn(size, |at| {
        let i = at.y * size.width + at.x;
        if (i + seed).is_multiple_of(37) {
            40.0
        } else {
            ((i * 13 + seed + at.y * 7) % 31) as f32 / 9.0 - 1.0
        }
    })
}

/// The positions of a rotated, enlarged grid over a `size` source: interior, edge band, rim and
/// outside.
fn poss(size: USize2) -> Vec<Option<SourcePos>> {
    let mut poss = Vec::new();
    for j in 0..26 {
        for i in 0..34 {
            let p = DVec2::new(
                -1.7 + 0.83 * f64::from(i) + 0.11 * f64::from(j),
                -1.3 + 0.79 * f64::from(j) - 0.07 * f64::from(i),
            );
            poss.push(SourcePos::within(p, size));
        }
    }
    poss
}

/// What [`sample`] returns: every channel's samples, the two quality values and the flags.
#[derive(Debug)]
struct Sampled {
    channels: Vec<Vec<f32>>,
    coverage: Vec<f32>,
    confidence: Vec<f32>,
    flags: Vec<u8>,
}

fn sample(tier: IsaTier, sampler: &FrameSampler<'_>, poss: &[Option<SourcePos>]) -> Sampled {
    let mut channels = vec![vec![f32::NAN; poss.len()]; sampler.sources.len()];
    let mut coverage = vec![f32::NAN; poss.len()];
    let mut confidence = vec![f32::NAN; poss.len()];
    let mut flags = vec![u8::MAX; poss.len()];
    let mut rows: Vec<&mut [f32]> = channels.iter_mut().map(Vec::as_mut_slice).collect();
    let mut window = WindowScratch::default();
    tier.run(SampleRow {
        sampler,
        poss,
        window: &mut window,
        output: RowOutput {
            channels: &mut rows,
            coverage: &mut coverage,
            confidence: &mut confidence,
            flags: Some(&mut flags),
        },
    });
    Sampled {
        channels,
        coverage,
        confidence,
        flags,
    }
}

#[derive(Debug, Clone, Copy)]
struct Stretched {
    filter: Filter,
    stretch: f32,
}

impl Stretched {
    /// The method of `filter`, the nearest pixel for `None`.
    fn method(filter: Option<Self>, ringing: Ringing) -> SampleMethod {
        match filter {
            None => SampleMethod::Nearest,
            Some(Self { filter, stretch }) => SampleMethod::Filter(FilterSampling {
                kernel: WarpKernel::new(filter, stretch),
                ringing,
            }),
        }
    }
}

const RINGINGS: [Ringing; 2] = [Ringing::Floored, Ringing::Kept];

/// The filters the sampler offers: the nearest pixel, and every kernel at four stretches: none, one
/// within the edge tolerance of 1, 1.3, and 2.6, whose floor reads more than a vector of pixels a
/// row.
fn filters() -> Vec<Option<Stretched>> {
    let kernels = [
        Filter::Bilinear,
        Filter::Bicubic,
        Filter::Lanczos(LanczosOrder::Two),
        Filter::Lanczos(LanczosOrder::Three),
        Filter::Lanczos(LanczosOrder::Four),
    ];
    let stretched = kernels.into_iter().flat_map(|filter| {
        [1.0, 1.000_05, 1.3, 2.6].map(|stretch| Some(Stretched { filter, stretch }))
    });
    iter::once(None).chain(stretched).collect()
}

/// Every pixel matches the rules computed in f64 from the same tap weights: the whole kernel in
/// the interior, its in-bounds taps with the excluded ones filled, normalized where well
/// conditioned, Bilinear likewise otherwise, the ringing floor where on, the quality of the
/// coefficients used, and the carried flags of the pixels it gave weight. Covers every method at
/// four stretches, floored and kept, with and without flags, across the interior, edge band, rim
/// and outside. The flags hold nulls, a cosmic ray, a block of defects no axis fills, saturated
/// pixels, one of them beside a defect that is filled from it, a flat-floor one and a saturated
/// pixel a cosmic ray also hit, which is excluded and carries nothing.
///
/// The engine sums in f32: each sum rounds by up to `n²·ε` of its absolute sum, so a normalized
/// value by `4·n²·ε·max|f|·Σ|L|/Σ L`, the bound each pixel is held to. Coverage and confidence are
/// ratios of such sums over magnitudes of order 1, so `1e-4`.
#[test]
fn every_pixel_follows_the_rules() {
    let size = USize2::new(24, 20);
    let planes = [fixture(size, 0), fixture(size, 5)];
    let flags = PixelFlags::from_fn(size, |idx| match idx {
        idx if [5 * 24 + 7, 5 * 24 + 8, 12 * 24 + 15, 19 * 24, 9 * 24 + 23].contains(&idx) => {
            QualityFlags::NO_DATA
        }
        idx if idx == 14 * 24 + 4 => QualityFlags::COSMIC_RAY,
        idx if idx == 3 * 24 + 5 => QualityFlags::DEFECT,
        idx if (6..9).contains(&(idx / 24)) && (17..20).contains(&(idx % 24)) => {
            QualityFlags::DEFECT
        }
        idx if [3 * 24 + 3, 3 * 24 + 4, 10 * 24 + 23, 16 * 24 + 11].contains(&idx) => {
            QualityFlags::SATURATED
        }
        idx if idx == 8 * 24 + 12 => QualityFlags::FLAT_FLOOR,
        idx if idx == 15 * 24 + 18 => QualityFlags::SATURATED.union(QualityFlags::COSMIC_RAY),
        _ => QualityFlags::default(),
    })
    .unwrap();
    let poss = poss(size);
    let mut decided = [0usize; 3];
    let mut carried = [0usize; 2];
    let rgb = LinearImage::from_planar_channels(
        PlanarDesc::new((size.width, size.height), ChannelLayout::Rgb),
        [
            planes[0].pixels().to_vec(),
            planes[1].pixels().to_vec(),
            planes[0].pixels().to_vec(),
        ],
    );
    for filter in filters() {
        for flagged in [false, true] {
            let mut scratch = FlagScratch::default();
            let reach = Stretched::method(filter, Ringing::Kept).window_reach();
            let sources = flagged.then(|| scratch.prepare(&flags, reach));
            let samplers = RINGINGS.map(|ringing| {
                let method = Stretched::method(filter, ringing);
                (ringing, FrameSampler::new(method, &rgb, sources.as_ref()))
            });
            let oracle = Oracle {
                planes: samplers[0].1.sources.iter().copied().collect(),
                validity: sources.as_ref().and_then(FlaggedSources::validity),
                flags: flagged.then_some(&flags),
                size,
            };
            let expected: Vec<Expected> =
                poss.iter().map(|&pos| oracle.sample(pos, filter)).collect();
            for (ringing, sampler) in &samplers {
                let Sampled {
                    channels,
                    coverage,
                    confidence,
                    flags: sampled_flags,
                } = sample(IsaTier::portable(), sampler, &poss);
                for (idx, (pos, expected)) in poss.iter().zip(&expected).enumerate() {
                    let what = format!("{filter:?} {ringing:?} flagged {flagged} at {pos:?}");
                    for (channel, value) in expected.channels.iter().enumerate() {
                        let (actual, value) =
                            (f64::from(channels[channel][idx]), value.under(*ringing));
                        assert!(
                            (actual - value).abs() <= expected.tolerance,
                            "{what} channel {channel}: {actual} against {value}"
                        );
                    }
                    assert!(
                        (f64::from(coverage[idx]) - expected.coverage).abs() <= 1e-4,
                        "{what}: coverage {} against {}",
                        coverage[idx],
                        expected.coverage
                    );
                    assert!(
                        (f64::from(confidence[idx]) - expected.confidence).abs()
                            <= 1e-4 * expected.confidence.max(1.0),
                        "{what}: confidence {} against {}",
                        confidence[idx],
                        expected.confidence
                    );
                    assert_eq!(
                        QualityFlags::from_byte(sampled_flags[idx]),
                        expected.flags,
                        "{what}: flags"
                    );
                    decided[usize::from(expected.coverage > 0.0)
                        + usize::from(expected.coverage == 1.0)] += 1;
                    carried[usize::from(expected.flags != QualityFlags::default())] += 1;
                }
            }
        }
    }
    // The positions reach every case: no data, partial coverage and the whole kernel, with and
    // without carried flags.
    assert!(decided.iter().all(|&count| count > 0), "{decided:?}");
    assert!(carried.iter().all(|&count| count > 0), "{carried:?}");
}

/// Every tier samples every case to `Portable`'s bits: the fold of each sum is fixed.
#[test]
fn every_tier_samples_to_portables_bits() {
    let size = USize2::new(24, 20);
    let rgb = LinearImage::from_planar_channels(
        PlanarDesc::new((size.width, size.height), ChannelLayout::Rgb),
        [
            fixture(size, 0).pixels().to_vec(),
            fixture(size, 3).pixels().to_vec(),
            fixture(size, 9).pixels().to_vec(),
        ],
    );
    let flags = PixelFlags::from_fn(size, |idx| match idx {
        idx if idx == 6 * 24 + 6 || idx == 6 * 24 + 7 => QualityFlags::NO_DATA,
        idx if idx == 12 * 24 + 9 => QualityFlags::SATURATED,
        _ => QualityFlags::default(),
    })
    .unwrap();
    let poss = poss(size);
    let methods = filters()
        .into_iter()
        .flat_map(|filter| RINGINGS.map(|ringing| Stretched::method(filter, ringing)));
    for method in methods {
        for flagged in [false, true] {
            let mut scratch = FlagScratch::default();
            let sources = flagged.then(|| scratch.prepare(&flags, method.window_reach()));
            let sampler = FrameSampler::new(method, &rgb, sources.as_ref());
            let reference = sample(IsaTier::portable(), &sampler, &poss);
            for tier in IsaTier::supported() {
                let sampled = sample(tier, &sampler, &poss);
                let bits = |values: &[f32]| values.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
                for (channel, expected) in sampled.channels.iter().zip(&reference.channels) {
                    assert_eq!(
                        bits(channel),
                        bits(expected),
                        "{tier} {method:?} flagged {flagged}"
                    );
                }
                assert_eq!(
                    bits(&sampled.coverage),
                    bits(&reference.coverage),
                    "{tier} {method:?}"
                );
                assert_eq!(
                    bits(&sampled.confidence),
                    bits(&reference.confidence),
                    "{tier} {method:?}"
                );
                assert_eq!(sampled.flags, reference.flags, "{tier} {method:?}");
            }
        }
    }
}

/// Lanczos3 samples of a mono `image` at `poss`, their undershoot floored or kept.
fn lanczos3_sample(image: &LinearImage, poss: &[DVec2], ringing: Ringing) -> Sampled {
    let method = SampleMethod::Filter(FilterSampling {
        kernel: WarpKernel::new(Filter::Lanczos(LanczosOrder::Three), 1.0),
        ringing,
    });
    let mut scratch = FlagScratch::default();
    let sources = image
        .flags()
        .map(|flags| scratch.prepare(flags, method.window_reach()));
    let sampler = FrameSampler::new(method, image, sources.as_ref());
    let poss: Vec<Option<SourcePos>> = poss
        .iter()
        .map(|&pos| SourcePos::within(pos, image.desc().size()))
        .collect();
    sample(IsaTier::portable(), &sampler, &poss)
}

/// Lanczos3's weights of the six taps at a half-pixel phase, from the table's own entries.
fn half_phase_row() -> [f64; 6] {
    let lut = LanczosOrder::Three.lut();
    [2.5f32, 1.5, 0.5, 0.5, 1.5, 2.5]
        .map(|distance| f64::from(lut.at(distance * LANCZOS_LUT_RESOLUTION as f32)))
}

/// A bright pixel under Lanczos3's first negative lobe, by hand.
///
/// At a half-pixel phase in x on a row (phase 0 in y, so only the row itself carries weight), the
/// six taps weigh `L(2.5) = 0.0243`, `L(1.5) = −0.1351`, `L(0.5) = 0.6079` either side, 0.9943 in
/// all. A bright 1000 at the tap 1.5 px away over a sky of 10 reads
/// `10 + 990·L(1.5)/0.9943 = 10 − 134.5`: 13% of the peak below zero when kept, and the sky itself
/// when floored. With the bright tap half a pixel away the sample is `10 + 990·0.6114 = 615.3`,
/// far over the sky, and the floor leaves its bits. The f32 sums differ from the table's by under
/// `40·ε` of the window's absolute sum.
#[test]
fn the_floor_holds_an_undershoot_and_nothing_else() {
    let size = USize2::new(16, 9);
    let (bright, bg) = (1000.0f32, 10.0f32);
    let mut pixels = vec![bg; size.pixel_count()];
    pixels[4 * size.width + 7] = bright;
    let image = LinearImage::from_interleaved(PlanarDesc::new(size, ChannelLayout::Mono), pixels);
    let at =
        |x: f64, ringing| lanczos3_sample(&image, &[DVec2::new(x, 4.0)], ringing).channels[0][0];
    let row = half_phase_row();
    let total: f64 = row.iter().sum();
    let tolerance = 40.0 * f64::from(f32::EPSILON) * 1000.0;
    for (x, tap) in [(8.5, 1), (7.5, 2)] {
        let kept = f64::from(at(x, Ringing::Kept));
        let expected = f64::from(bg) + f64::from(bright - bg) * row[tap] / total;
        assert!(
            (kept - expected).abs() < tolerance,
            "{kept} against {expected}"
        );
    }
    assert!(at(8.5, Ringing::Kept) < -120.0);
    assert_eq!(at(8.5, Ringing::Floored), bg);
    assert_eq!(
        at(7.5, Ringing::Floored).to_bits(),
        at(7.5, Ringing::Kept).to_bits()
    );
}

/// Nulls under a half-pixel sample of the ramp `f = x + 10y`, by hand. Coverage is the valid share
/// of Lanczos3's magnitude, `(Σ|w|)² = 1.5346²` with `Σ|w| = 2·(0.6079 + 0.1351 + 0.0243)`.
///
/// - Two side by side, at (8, 8) and (9, 8): each has no neighbour on one side in x and four in y,
///   so each reads the ramp's own value and the sample is the whole kernel's, `8.5 + 85 = 93.5`.
///   Coverage `1 − 2·L(½)²/(Σ|w|)² = 0.686`.
/// - Four, (8, 7) and (9, 7) with them: no axis of any holds both nearest neighbours, so all four
///   are dropped. What is left sums to `0.9886 − 2·0.3696 − 2·L(½)·L(1.5) = 0.414` while its
///   squares sum to 0.317, so normalizing would amplify the noise by `0.317/0.414² = 1.85` pixels'
///   worth. Bilinear takes over: its two valid taps of four, 0.25 each, average `f(8, 9) = 98` and
///   `f(9, 9) = 99` to 98.5, with confidence `0.5²/(2·0.25²) = 2`. Coverage stays Lanczos3's.
#[test]
fn nulls_are_filled_or_fall_back_to_bilinear() {
    let size = USize2::new(18, 18);
    let sampled = |nulls: &[usize]| {
        let ramp = (0..size.pixel_count())
            .map(|idx| match idx {
                idx if nulls.contains(&idx) => f32::NAN,
                idx => (idx % 18) as f32 + 10.0 * (idx / 18) as f32,
            })
            .collect();
        let mut image =
            LinearImage::from_interleaved(PlanarDesc::new(size, ChannelLayout::Mono), ramp);
        image.set_flags(PixelFlags::from_fn(size, |idx| {
            if nulls.contains(&idx) {
                QualityFlags::NO_DATA
            } else {
                QualityFlags::default()
            }
        }));
        lanczos3_sample(&image, &[DVec2::new(8.5, 8.5)], Ringing::Floored)
    };
    let row = half_phase_row();
    let magnitude = row
        .iter()
        .map(|weight| weight.abs())
        .sum::<f64>()
        .libm_powi(2);
    let share = |lost: f64| 1.0 - lost / magnitude;

    let filled = sampled(&[8 * 18 + 8, 8 * 18 + 9]);
    // 36 taps and the 8 filled ones round by an ulp of the ramp's largest under them each.
    let tolerance = 44.0 * f32::EPSILON * 130.0 * 2.4;
    let value = filled.channels[0][0];
    assert!((value - 93.5).abs() <= tolerance, "{value}");
    let coverage = f64::from(filled.coverage[0]);
    let expected = share(2.0 * row[2] * row[2]);
    assert!((coverage - expected).abs() < 1e-6, "{coverage}");
    assert!((expected - 0.686).abs() < 1e-3, "{expected}");

    let fallback = sampled(&[8 * 18 + 8, 8 * 18 + 9, 7 * 18 + 8, 7 * 18 + 9]);
    assert_eq!(fallback.channels[0][0], 98.5);
    assert_eq!(fallback.confidence[0], 2.0);
    let coverage = f64::from(fallback.coverage[0]);
    let expected = share(2.0 * row[2] * row[2] + 2.0 * (row[2] * row[1]).abs());
    assert!((coverage - expected).abs() < 1e-6, "{coverage}");
}

/// One flagged pixel, a NaN, leaves a warp of a polynomial its filling reproduces unchanged to
/// rounding, wherever the pixel lies under the window:
/// - a quadratic, for a pixel with two neighbours on every side;
/// - a plane, for any pixel but a corner: beside the edge the nearest two average it, and on the
///   edge the other axis fills it.
///
/// Dropping the tap instead moves the quadratic's sample by over 1, which the second half shows on
/// a pixel no axis can fill. The bound is the window's 36 taps and 8 filled shares, each an ulp of
/// the field's largest, over the weight sum of 0.98 with `Σ|L| ≤ 2.36`, on each side.
#[test]
fn a_flagged_pixel_reads_what_its_neighbours_interpolate() {
    let size = USize2::new(12, 12);
    let quadratic = |x: f64, y: f64| 0.3 * x * x - 0.2 * x * y + 0.4 * y * y - x + 2.0;
    let plane = |x: f64, y: f64| 2.0 * x - 3.0 * y + 40.0;
    let image = |field: &dyn Fn(f64, f64) -> f64, flagged: &[USizeVec2]| {
        let hit = |idx: usize| flagged.contains(&USizeVec2::new(idx % 12, idx / 12));
        let pixels = (0..size.pixel_count())
            .map(|idx| {
                if hit(idx) {
                    f32::NAN
                } else {
                    field((idx % 12) as f64, (idx / 12) as f64) as f32
                }
            })
            .collect();
        let mut image =
            LinearImage::from_interleaved(PlanarDesc::new(size, ChannelLayout::Mono), pixels);
        image.set_flags(PixelFlags::from_fn(size, |idx| {
            if hit(idx) {
                QualityFlags::DEFECT
            } else {
                QualityFlags::default()
            }
        }));
        image
    };
    let poss = [
        DVec2::new(5.3, 5.8),
        DVec2::new(2.1, 2.6),
        DVec2::new(8.9, 8.4),
    ];
    let largest = 80.0f32;
    let tolerance = 2.0 * 44.0 * f32::EPSILON * largest * 2.4;
    let mut touched = 0;
    let mut check = |field: &dyn Fn(f64, f64) -> f64, margin: usize| {
        let whole = lanczos3_sample(&image(field, &[]), &poss, Ringing::Kept);
        for y in margin..size.height - margin {
            for x in margin..size.width - margin {
                let on_edge = |at: usize| at == 0 || at == 11;
                if on_edge(x) && on_edge(y) {
                    continue;
                }
                let flagged = image(field, &[USizeVec2::new(x, y)]);
                let flagged = lanczos3_sample(&flagged, &poss, Ringing::Kept);
                for (idx, pos) in poss.iter().enumerate() {
                    if flagged.coverage[idx] <= 0.0 {
                        continue;
                    }
                    touched += usize::from(flagged.coverage[idx] < whole.coverage[idx]);
                    let (actual, expected) = (flagged.channels[0][idx], whole.channels[0][idx]);
                    assert!(
                        (actual - expected).abs() <= tolerance,
                        "margin {margin}, ({x}, {y}) flagged, at {pos}: {actual} against {expected}"
                    );
                }
            }
        }
    };
    check(&quadratic, 2);
    check(&plane, 0);
    assert!(touched > 100, "{touched}");

    let cross = [(5, 6), (4, 6), (5, 5)].map(|(x, y)| USizeVec2::new(x, y));
    let dropped = lanczos3_sample(&image(&quadratic, &cross), &poss[..1], Ringing::Kept);
    let whole = lanczos3_sample(&image(&quadratic, &[]), &poss[..1], Ringing::Kept);
    let moved = (dropped.channels[0][0] - whole.channels[0][0]).abs();
    assert!(moved > 100.0 * tolerance, "{moved}");
}

/// The two quality values reach zero together, and coverage never leaves `[0, 1]`, for every
/// method across every border, the rim and the outside.
#[test]
fn coverage_and_confidence_vanish_together() {
    let size = USize2::new(24, 20);
    let rgb = LinearImage::from_interleaved(
        PlanarDesc::new((size.width, size.height), ChannelLayout::Mono),
        fixture(size, 1).pixels().to_vec(),
    );
    let poss = poss(size);
    for method in InterpolationMethod::ALL {
        let sample_method = SampleMethod::for_frame(
            WarpConfig::with_method(method),
            &WarpTransform::from(Transform::identity()),
            &WarpExtent::whole(WarpSizes {
                source: size,
                output: size,
            }),
        );
        let sampler = FrameSampler::new(sample_method, &rgb, None);
        let sampled = sample(IsaTier::portable(), &sampler, &poss);
        for (&coverage, &confidence) in sampled.coverage.iter().zip(&sampled.confidence) {
            assert_eq!(
                coverage == 0.0,
                confidence == 0.0,
                "{method:?}: {coverage}, {confidence}"
            );
            assert!((0.0..=1.0).contains(&coverage), "{method:?}: {coverage}");
        }
    }
}

/// A Nyquist grating shrunk to half size aliases to a flat field unless the kernel is stretched.
///
/// Columns alternate 2 and 0, `1 + cos(πx)`. A warp with output-to-source scale 2 samples every
/// even column at phase 0, so the unstretched Lanczos3 reads 2 everywhere: the grating folds to an
/// offset of its whole amplitude. Stretched by 2, the taps `t = −5..=5` weigh `L(|t|/2)`: 1,
/// 0.6079, 0, −0.1351, 0, 0.0243 from the centre out, and the sample is
/// `1 + Σ(−1)ᵗL(t/2)/ΣL(t/2)` =
/// `1 + (1 − 1.2158 + 0.2702 − 0.0486)/ (1 + 1.2158 − 0.2702 + 0.0486)` = `1 + 0.0058/1.9942` =
/// 1.0029: the alias is 0.3% of the grating. The expectations come from the table's own entries;
/// the f32 sums of up to 121 terms of at most 2 round within `121·ε·2·2`.
#[test]
fn a_halved_nyquist_grating_does_not_alias() {
    let size = USize2::new(64, 64);
    let grating: Vec<f32> = (0..size.pixel_count())
        .map(|i| if (i % 64).is_multiple_of(2) { 2.0 } else { 0.0 })
        .collect();
    let image =
        LinearImage::from_interleaved(PlanarDesc::new((64, 64), ChannelLayout::Mono), grating);
    let halving = WarpTransform::from(Transform::similarity(DVec2::ZERO, 0.0, 2.0));
    let warped = WarpConfig::with_method(InterpolationMethod::Lanczos3).warp(&image, &halving);

    let lut = LanczosOrder::Three.lut();
    let entry = |distance: f32| f64::from(lut.at(distance * LANCZOS_LUT_RESOLUTION as f32));
    let (alternating, total) = (-5i32..=5).fold((0.0, 0.0), |(alternating, total), t| {
        let weight = entry(t.unsigned_abs() as f32 / 2.0);
        let sign = if t % 2 == 0 { 1.0 } else { -1.0 };
        (alternating + sign * weight, total + weight)
    });
    let expected = 1.0 + alternating / total;
    assert!((expected - 1.0029).abs() < 1e-4, "{expected}");
    let tolerance = 121.0 * f64::from(f32::EPSILON) * 2.0 * 2.0;
    // The output pixels whose stretched window, ±5 source pixels about `2x`, lies in the source.
    for y in 3..=29 {
        for x in 3..=29 {
            let value = f64::from(warped.image.channel(0)[(x, y)]);
            assert!(
                (value - expected).abs() <= tolerance,
                "({x}, {y}): {value} against {expected}"
            );
        }
    }

    let unstretched = SampleMethod::Filter(FilterSampling {
        kernel: WarpKernel::new(Filter::Lanczos(LanczosOrder::Three), 1.0),
        ringing: Ringing::default(),
    });
    let sampler = FrameSampler::new(unstretched, &image, None);
    let poss = [SourcePos::within(DVec2::new(20.0, 20.0), size)];
    let aliased = sample(IsaTier::portable(), &sampler, &poss).channels[0][0];
    assert!((aliased - 2.0).abs() < 1e-5, "{aliased}");
}

/// Bilinear reproduces a plane and Catmull-Rom a quadratic (any `xⁱyʲ` with `i, j ≤ 2`, since its
/// 1-D weights reproduce `1, x, x²`) at interior fractions, to rounding; and every method, its
/// undershoot floored, reads a constant below zero back anywhere it has data.
///
/// The rounding: each f32 sum of up to 16 terms rounds by `16·ε` of its absolute sum, at most
/// `Σ|w|·max|v|`, with Catmull-Rom's `Σ|w|` largest at `f = ½`, `(2·0.5625 + 2·0.0625)² = 1.5625`;
/// a ratio of two sums doubles it. A constant through a normalized window is off by at most
/// `2·64·ε·8` of itself (see `an_image_smaller_than_the_kernel_reads_a_constant_back`). Bilinear
/// does not reproduce the quadratic, which makes the second claim a test: at a cell's centre it
/// averages four corners, high by `(0.02 + 0.05)/4 = 0.0175` on this one.
#[test]
fn filters_reproduce_their_polynomials() {
    let size = USize2::new(12, 10);
    let plane = |x: f64, y: f64| 0.25 * x - 0.5 * y + 3.0;
    let quadratic =
        |x: f64, y: f64| 0.02 * x * x - 0.03 * x * y + 0.05 * y * y + 0.1 * x - 0.2 * y + 1.0;
    let image = |field: &dyn Fn(f64, f64) -> f64| {
        LinearImage::from_interleaved(
            PlanarDesc::new((size.width, size.height), ChannelLayout::Mono),
            (0..size.pixel_count())
                .map(|i| field((i % size.width) as f64, (i / size.width) as f64) as f32)
                .collect(),
        )
    };
    let kept = |filter| {
        SampleMethod::Filter(FilterSampling {
            kernel: WarpKernel::new(filter, 1.0),
            ringing: Ringing::Kept,
        })
    };
    let at = |method, image: &LinearImage, p: DVec2| {
        let sampler = FrameSampler::new(method, image, None);
        sample(IsaTier::portable(), &sampler, &[SourcePos::within(p, size)]).channels[0][0]
    };
    let (plane_image, quadratic_image) = (image(&plane), image(&quadratic));
    let largest = |image: &LinearImage| {
        image
            .channel(0)
            .pixels()
            .iter()
            .fold(0.0f64, |m, &v| m.max(f64::from(v).abs()))
    };
    let epsilon = f64::from(f32::EPSILON);
    let plane_bound = 2.0 * 16.0 * epsilon * largest(&plane_image);
    let quadratic_bound = 2.0 * 16.0 * epsilon * 1.5625 * largest(&quadratic_image);
    for (fx, fy) in [(0.125, 0.375), (0.5, 0.5), (0.8, 0.1)] {
        for cell_y in 1..size.height - 2 {
            for cell_x in 1..size.width - 2 {
                let p = DVec2::new(cell_x as f64 + fx, cell_y as f64 + fy);
                let split = SourcePos::within(p, size).unwrap();
                // The kernels sample the narrowed fraction, so the truth is taken there.
                let (x, y) = (
                    f64::from(split.cell_x) + f64::from(split.fx),
                    f64::from(split.cell_y) + f64::from(split.fy),
                );
                let linear = f64::from(at(kept(Filter::Bilinear), &plane_image, p));
                assert!(
                    (linear - plane(x, y)).abs() <= plane_bound,
                    "Bilinear at {p:?}: {linear} against {}",
                    plane(x, y)
                );
                let cubic = f64::from(at(kept(Filter::Bicubic), &quadratic_image, p));
                assert!(
                    (cubic - quadratic(x, y)).abs() <= quadratic_bound,
                    "Bicubic at {p:?}: {cubic} against {}",
                    quadratic(x, y)
                );
            }
        }
    }
    let centre = DVec2::new(5.5, 4.5);
    let overshoot =
        f64::from(at(kept(Filter::Bilinear), &quadratic_image, centre)) - quadratic(5.5, 4.5);
    assert!(
        (overshoot - 0.0175).abs() <= quadratic_bound,
        "Bilinear on the quadratic is off by {overshoot}"
    );

    let constant = image(&|_, _| -2.5);
    let bound = 2.0 * 64.0 * epsilon * 8.0 * 2.5;
    for method in InterpolationMethod::ALL {
        let sample_method = SampleMethod::for_frame(
            WarpConfig::with_method(method),
            &WarpTransform::from(Transform::identity()),
            &WarpExtent::whole(WarpSizes {
                source: size,
                output: size,
            }),
        );
        let sampler = FrameSampler::new(sample_method, &constant, None);
        let sampled = sample(IsaTier::portable(), &sampler, &poss(size));
        for (&value, &coverage) in sampled.channels[0].iter().zip(&sampled.coverage) {
            if coverage > 0.0 {
                assert!(
                    (f64::from(value) + 2.5).abs() <= bound,
                    "{method:?}: {value} at coverage {coverage}"
                );
            } else {
                assert_eq!(value, 0.0, "{method:?}");
            }
        }
    }
}
