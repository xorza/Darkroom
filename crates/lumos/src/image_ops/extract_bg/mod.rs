//! Gradient / background extraction: model the smoothly varying unwanted background (light
//! pollution, sky glow, residual vignetting) on the **linear** master and remove it, without
//! eroding large-scale real signal.
//!
//! A robust tiled sky estimate feeds a **low-order 2D polynomial** surface, fit by least squares
//! with iterative outlier rejection and removed per channel. A degree ≤ 4 surface cannot represent
//! small-scale structure, and the rejection takes the tiles a nebula lifts out of the fit.
//!
//! Unlike `color_calibration::neutralize_bg`, which only equalizes per-channel offsets, this
//! removes a **spatial surface** per channel (light pollution is colored), on the linear master
//! before color calibration and the stretch.

use arrayvec::ArrayVec;
use common::Libm;
use common::{Buffer2, Introspect, IntrospectEnum, par};
use nalgebra::{DMatrix, DVector};
use rayon::prelude::*;

use crate::bg_mesh::mesh_workspace::{
    DEFAULT_SIGMA_CLIP_MAX_ITERATIONS, MedianFilter, MeshParams, MeshWorkspace,
};
use crate::bit_buffer2::BitBuffer2;
use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::Edit;
use crate::image_ops::error::OpError;
use crate::math::lstsq::Lstsq;
use crate::math::statistics::median_mad::MedianMad;
use common::USize2;

/// How the modeled background is removed from the image.
///
/// `type_id` is this enum's identity to an introspecting consumer; that
/// consumer stores it, so it is fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(
    type_id = "ed416b2d-378b-4eb1-9029-bc7a80a509aa",
    name = "Background Mode"
)]
pub enum BgMode {
    /// `out = in − (model − mean(model))`. For **additive** gradients (light pollution, sky/moon
    /// glow), the usual choice. Keeps the sky level and adds no noise.
    Subtract,
    /// `out = in / (model / mean(model))`, divisor floored. For **multiplicative** residuals
    /// (vignetting the master flat missed, differential absorption).
    Divide,
}

/// Model and remove the smooth background of an image in place, **per channel**, on linear data.
#[derive(Debug, Clone, Introspect)]
#[config(
    type_id = "47a71876-5db9-45f9-a21d-cc2ce40a80f2",
    name = "Extract Background"
)]
pub struct ExtractBg {
    /// Sample-tile size in px, one robust sky sample each. Larger → smoother, less able to absorb
    /// extended real signal; should be far larger than stars and smaller than the gradient.
    #[config(
        help = "Side of a sample tile in pixels: far larger than a star, smaller than the gradient. A larger tile gives a smoother model.",
        min = 8
    )]
    pub tile_size: usize,
    /// Polynomial degree (1–4). Capped at 4 (Siril: beyond 4 the fit is unstable).
    #[config(
        help = "Degree of the polynomial fitted to the sky. 1 is a plane; a higher one follows more bends.",
        min = 1,
        max = 4
    )]
    pub degree: usize,
    #[config(
        help = "Subtract takes out light added to the sky, as light pollution; Divide evens out shading a flat left."
    )]
    pub mode: BgMode,
    /// A sample tile further above the fitted surface than this many robust σ of the tiles kept is
    /// left out of the next fit: nebulosity, or stars. Tighter than [`Self::reject_below`], as what
    /// is no sky is nearly always brighter than it.
    #[config(
        help = "How many sigmas a tile may lie above the fitted sky before the next fit leaves it out, as nebulosity or stars."
    )]
    pub reject_above: f32,
    /// The same below the surface.
    #[config(
        help = "How many sigmas a tile may lie below the fitted sky before the next fit leaves it out."
    )]
    pub reject_below: f32,
    /// Refit passes at most; they end once a pass keeps the tiles the one before kept. 0 = a single
    /// unrefined fit.
    #[config(
        help = "The most times the sky is fitted again without the tiles left out. 0 fits it once.",
        min = 0
    )]
    pub iterations: usize,
    /// Minimum normalized divisor in [`BgMode::Divide`], capping noise amplification at `1/floor`×
    /// where the model is dark.
    #[config(
        help = "The least a pixel is divided by in Divide, above 0 and up to 1, which caps the noise raised where the sky is dark."
    )]
    pub divide_floor: f32,
}

impl Default for ExtractBg {
    fn default() -> Self {
        Self {
            tile_size: 128,
            degree: 2,
            mode: BgMode::Subtract,
            reject_above: 2.0,
            reject_below: 4.0,
            iterations: 20,
            divide_floor: 0.1,
        }
    }
}

impl ExtractBg {
    /// Model and remove the smooth background of `image` in place, per channel. Every channel's
    /// model is fitted before any is removed, so a failing channel leaves the image as it was.
    ///
    /// # Errors
    /// [`OpError::Config`] on out-of-range parameters; [`OpError::TooFewSamples`] when the image
    /// gives fewer sample tiles than the requested polynomial has terms;
    /// [`OpError::RankDeficient`] when the sample geometry cannot determine it;
    /// [`OpError::NonPositiveBg`] when [`BgMode::Divide`] meets a model whose mean
    /// is not positive.
    pub fn apply(&self, image: &mut LinearImage) -> Result<(), OpError> {
        self.validate()?;
        let mut workspace = MeshWorkspace::default();
        let fills = image.fills();
        let bgs = (0..image.channel_count())
            .map(|channel| self.fit_plane(image.channel(channel), fills.as_ref(), &mut workspace))
            .collect::<Result<ArrayVec<FittedBg, 3>, OpError>>()?;
        let edit = match self.mode {
            BgMode::Subtract => Edit::Shifts,
            BgMode::Divide => Edit::Rescales,
        };
        for (plane, bg) in image.planes_mut(edit).zip(&bgs) {
            self.remove_from(plane, bg, fills.as_ref());
        }
        Ok(())
    }

    fn fit_plane(
        &self,
        plane: &Buffer2<f32>,
        fills: Option<&BitBuffer2>,
        workspace: &mut MeshWorkspace,
    ) -> Result<FittedBg, OpError> {
        let samples = collect_samples(plane, fills, self.tile_size, workspace);
        let terms = Monomial::up_to(self.degree);
        if terms.len() > samples.len() {
            return Err(OpError::TooFewSamples {
                samples: samples.len(),
                degree: self.degree,
            });
        }
        let polynomial = self.fit_surface(&samples, &terms)?;
        let surface = Surface::new(&polynomial, plane.size());
        let mean = fills.map_or_else(|| surface.mean(), |fills| surface.mean_beside(fills));
        if self.mode == BgMode::Divide && mean <= 0.0 {
            return Err(OpError::NonPositiveBg { mean });
        }
        Ok(FittedBg { surface, mean })
    }

    /// The surface of the tiles its own residuals keep. Every pass judges every tile again, one an
    /// earlier pass left out too, against the median and MAD of the kept ones, as Siril's background
    /// extraction does (2σ above, 4σ below, 20 passes). Refused: a set that only shrinks. The first
    /// surface runs through a nebula, so it leaves out the true sky beside one, and that sky has to
    /// come back.
    ///
    /// The passes stop short of fitting fewer than two tiles a term, which a surface follows
    /// whatever they hold.
    fn fit_surface<'a>(
        &self,
        samples: &[Sample],
        terms: &'a [Monomial],
    ) -> Result<Polynomial<'a>, OpError> {
        let mut kept = samples.to_vec();
        let mut polynomial = Polynomial::fit(terms, &kept)?;
        let mut residuals = Vec::with_capacity(samples.len());
        for _ in 0..self.iterations {
            residuals.clear();
            residuals.extend(kept.iter().map(|sample| polynomial.residual(sample)));
            let spread = MedianMad::of_mut(&mut residuals);
            let sigma = spread.sigma();
            if sigma <= 0.0 {
                break;
            }
            let lowest = spread.median - f64::from(self.reject_below) * sigma;
            let highest = spread.median + f64::from(self.reject_above) * sigma;
            let judged: Vec<Sample> = samples
                .iter()
                .filter(|sample| (lowest..=highest).contains(&polynomial.residual(sample)))
                .copied()
                .collect();
            if judged == kept || judged.len() < 2 * terms.len() {
                break;
            }
            kept = judged;
            polynomial = Polynomial::fit(terms, &kept)?;
        }
        Ok(polynomial)
    }

    /// Take `bg` out of `plane`, whose `fills` keep their value.
    fn remove_from(&self, plane: &mut Buffer2<f32>, bg: &FittedBg, fills: Option<&BitBuffer2>) {
        let FittedBg { surface, mean } = bg;
        let mean = *mean as f32;
        match self.mode {
            BgMode::Subtract => {
                // The model's mean stays as the sky pedestal, as Siril does: without it the sky
                // sits at ≈0 and an auto stretch has no background to place. Each channel keeps
                // its own level; neutralizing the sky color is a separate op.
                surface.remove(plane, fills, |p, m| p - (m - mean));
            }
            BgMode::Divide => {
                let floor = self.divide_floor;
                surface.remove(plane, fills, |p, m| p / (m / mean).max(floor));
            }
        }
    }

    fn validate(&self) -> Result<(), InvalidConfigField> {
        ConfigField::count("background extraction degree", self.degree)
            .must_be("between 1 and 4", (1..=4).contains(&self.degree))?;
        ConfigField::count("background extraction tile_size", self.tile_size)
            .must_be("at least 8", self.tile_size >= 8)?;
        for (name, sigmas) in [
            ("background extraction reject_above", self.reject_above),
            ("background extraction reject_below", self.reject_below),
        ] {
            ConfigField::new(name, sigmas)
                .finite_and("finite and positive", |value| value > 0.0)?;
        }
        ConfigField::new("background extraction divide_floor", self.divide_floor)
            .finite_and("finite and in (0, 1]", |value| value > 0.0 && value <= 1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    x: f64,
    y: f64,
    z: f64,
}

/// One [`Sample`] per measured tile, from the shared [`crate::bg_mesh::BgMesh`] sky estimate. Its
/// grid median filter is **off** here (on for star detection): it would bias a real gradient's
/// boundary tiles, and outlier tiles are rejected by the surface fit's residual clip. The mask is
/// the pixels holding a fill; a tile of fills alone gives no sample, as the mesh would fill it
/// from its neighbours and weigh them twice. A star/bright-signal mask from the star detector
/// belongs in that slot too.
fn collect_samples(
    channel: &Buffer2<f32>,
    fills: Option<&BitBuffer2>,
    tile: usize,
    workspace: &mut MeshWorkspace,
) -> Vec<Sample> {
    let size = channel.size();
    let grid = workspace.measure(
        channel,
        fills,
        None,
        MeshParams {
            tile_size: tile,
            sigma_clip_max_iterations: DEFAULT_SIGMA_CLIP_MAX_ITERATIONS,
            median_filter: MedianFilter::Skip,
            noise_floor: 0.0,
        },
    );

    let mut samples = Vec::with_capacity(grid.stats.width() * grid.stats.height());
    for ty in 0..grid.stats.height() {
        let y = norm(f64::from(grid.centers_y[ty]), size.height);
        for (tx, &cx) in grid.centers_x.iter().enumerate() {
            if !grid.is_measured(tx, ty) {
                continue;
            }
            samples.push(Sample {
                x: norm(f64::from(cx), size.width),
                y,
                z: f64::from(grid.stats[(tx, ty)].sky),
            });
        }
    }
    samples
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Monomial {
    x: u8,
    y: u8,
}

impl Monomial {
    fn up_to(degree: usize) -> Vec<Self> {
        let mut terms = Vec::new();
        for total in 0..=u8::try_from(degree).expect("the degree is at most 4") {
            for x in 0..=total {
                terms.push(Self { x, y: total - x });
            }
        }
        terms
    }
}

#[derive(Debug)]
struct Polynomial<'a> {
    terms: &'a [Monomial],
    coeffs: DVector<f64>,
}

impl<'a> Polynomial<'a> {
    fn fit(terms: &'a [Monomial], samples: &[Sample]) -> Result<Self, OpError> {
        let (m, k) = (samples.len(), terms.len());
        let a = DMatrix::from_fn(m, k, |r, c| {
            let term = terms[c];
            samples[r].x.libm_powi(i32::from(term.x)) * samples[r].y.libm_powi(i32::from(term.y))
        });
        let z = DMatrix::from_fn(m, 1, |r, _| samples[r].z);
        let lstsq = Lstsq::new(a);
        let solution = lstsq.solve(&z).ok_or_else(|| OpError::RankDeficient {
            rank: lstsq.rank(),
            required_rank: k,
        })?;
        Ok(Self {
            terms,
            coeffs: DVector::from_column_slice(solution.as_slice()),
        })
    }

    fn at(&self, x: f64, y: f64) -> f64 {
        self.terms
            .iter()
            .zip(self.coeffs.iter())
            .map(|(term, &c)| c * x.libm_powi(i32::from(term.x)) * y.libm_powi(i32::from(term.y)))
            .sum()
    }

    /// How far `sample` lies above the surface.
    fn residual(&self, sample: &Sample) -> f64 {
        sample.z - self.at(sample.x, sample.y)
    }
}

fn norm(c: f64, n: usize) -> f64 {
    if n > 1 {
        2.0 * c / (n as f64 - 1.0) - 1.0
    } else {
        0.0
    }
}

/// A plane's background, and its mean over the pixels that hold data.
#[derive(Debug)]
struct FittedBg {
    surface: Surface,
    mean: f64,
}

/// The fitted polynomial surface, packed for fast evaluation. The coefficients form a
/// `(degree+1)²` matrix `C[i][j]`; for each row `y` the powers `y^j` collapse `C` into a 1-D
/// polynomial in `x` (`b[i] = Σ_j C[i][j]·y^j`) that every pixel in the row evaluates by Horner,
/// with no `powi` and no full-resolution model plane.
#[derive(Debug)]
struct Surface {
    /// Row-major `C[i*d1 + j]` for the monomials `x^i·y^j`; `(degree+1)² ≤ 25`.
    c_mat: [f64; 25],
    degree: usize,
    size: USize2,
}

impl Surface {
    fn new(polynomial: &Polynomial<'_>, size: USize2) -> Self {
        let degree = polynomial
            .terms
            .iter()
            .map(|term| usize::from(term.x + term.y))
            .max()
            .unwrap_or(0);
        // `validate` caps the degree at 4, so `degree + 1 ≤ 5` fits fixed buffers.
        debug_assert!(degree <= 4, "background surface degree {degree} exceeds 4");
        let d1 = degree + 1;
        let mut c_mat = [0.0f64; 25];
        for (term, &c) in polynomial.terms.iter().zip(polynomial.coeffs.iter()) {
            c_mat[usize::from(term.x) * d1 + usize::from(term.y)] = c;
        }
        Self {
            c_mat,
            degree,
            size,
        }
    }

    fn row_coeffs(&self, y: usize) -> [f64; 5] {
        let d1 = self.degree + 1;
        let ny = norm(y as f64, self.size.height);
        let mut yp = [0.0f64; 5];
        yp[0] = 1.0;
        for j in 1..d1 {
            yp[j] = yp[j - 1] * ny;
        }
        let mut b = [0.0f64; 5];
        for (i, b_i) in b[..d1].iter_mut().enumerate() {
            *b_i = (0..d1).map(|j| self.c_mat[i * d1 + j] * yp[j]).sum();
        }
        b
    }

    /// The surface at column `x` of the row `coeffs` is of ([`Self::row_coeffs`]).
    #[inline]
    fn at(&self, coeffs: &[f64; 5], x: usize) -> f64 {
        let nx = norm(x as f64, self.size.width);
        let mut value = coeffs[self.degree];
        for i in (0..self.degree).rev() {
            value = value * nx + coeffs[i];
        }
        value
    }

    /// `remove` each pixel's model from it, but from those `fills` names.
    fn remove(
        &self,
        plane: &mut Buffer2<f32>,
        fills: Option<&BitBuffer2>,
        remove: impl Fn(f32, f32) -> f32 + Sync,
    ) {
        let width = self.size.width;
        par::chunks_mut(plane.pixels_mut(), width)
            .enumerate()
            .for_each(|(y, row)| {
                let coeffs = self.row_coeffs(y);
                let removed = |x: usize, value: f32| remove(value, self.at(&coeffs, x) as f32);
                if let Some(fills) = fills {
                    for (x, value) in row.iter_mut().enumerate() {
                        if !fills.get(y * width + x) {
                            *value = removed(x, *value);
                        }
                    }
                } else {
                    for (x, value) in row.iter_mut().enumerate() {
                        *value = removed(x, *value);
                    }
                }
            });
    }

    /// Mean of the surface over the pixel grid, exact in `O(w + h)`: the monomials are separable.
    fn mean(&self) -> f64 {
        let d1 = self.degree + 1;
        let mx = axis_moments(self.size.width, d1);
        let my = axis_moments(self.size.height, d1);
        let mut mean = 0.0;
        for (i, &mx_i) in mx[..d1].iter().enumerate() {
            for (j, &my_j) in my[..d1].iter().enumerate() {
                mean += self.c_mat[i * d1 + j] * mx_i * my_j;
            }
        }
        mean
    }

    /// The mean of the surface over the pixels `fills` does not name, of which there is one: a sum
    /// a row, the rows added in order, so it does not depend on the thread count.
    fn mean_beside(&self, fills: &BitBuffer2) -> f64 {
        let USize2 { width, height } = self.size;
        let rows: Vec<f64> = par::into_iter(0..height)
            .map(|y| {
                let coeffs = self.row_coeffs(y);
                (0..width)
                    .filter(|x| !fills.get(y * width + x))
                    .map(|x| self.at(&coeffs, x))
                    .sum()
            })
            .collect();
        let count = self.size.pixel_count() - fills.count_ones();
        debug_assert!(count > 0, "a frame of fills alone gives no sample to fit");
        rows.into_iter().sum::<f64>() / count as f64
    }
}

/// Per-axis moments `mean(t^i)` for `i < d1` of the normalized coordinate over an `n`-pixel axis.
fn axis_moments(n: usize, d1: usize) -> [f64; 5] {
    let mut moments = [0.0f64; 5];
    for k in 0..n {
        let t = norm(k as f64, n);
        let mut p = 1.0;
        for moment in &mut moments[..d1] {
            *moment += p;
            p *= t;
        }
    }
    for moment in &mut moments {
        *moment /= n as f64;
    }
    moments
}

#[cfg(test)]
mod tests;
