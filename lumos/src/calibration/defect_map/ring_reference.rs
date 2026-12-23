//! [`RingReference`]: the level a defect candidate is held to, from the photosites of its color
//! around it.

use common::Buffer2;

use crate::image::cfa::cfa_type::CfaType;
use crate::math::plane_moments::{Plane, PlaneMoments};
use crate::math::statistics;
use crate::math::statistics::median_mad::MedianMad;
use common::USize2;
use glam::{DVec2, IVec2, USizeVec2};

/// The ring's inner reach, in pixels: a same-color cluster up to this many pixels across keeps
/// most of itself out of its members' rings, and the clip takes out what it leaves in.
const RING_INNER: usize = 6;
/// The ring's outer reach, in pixels: close enough that smooth structure is a plane across it to
/// well under the noise; glow curving by `f''` departs from its tangent plane by `f''·8²/2`.
const RING_OUTER: usize = 8;
/// The fewest photosites a ring needs for a plane and a clip; a smaller frame keeps the mesh's
/// verdict.
const MIN_RING_SAMPLES: usize = 12;
/// The clip, in σ of the residuals about the current fit.
const CLIP_SIGMAS: f64 = 3.0;

/// The level at a pixel from a robust plane through the photosites of its color 6 to 8 pixels
/// around it, in the Chebyshev metric.
///
/// The broad tile mesh is the screen, and this the confirmation: a pixel the mesh calls hot or dead
/// is one only if it also stands off this plane. Smooth structure the mesh cannot follow (amp glow
/// or vignetting curving faster than its tiles, or rising past the outer tile centres) is a plane
/// at the ring's scale, which the fit takes in, also at a frame edge where the ring is one-sided
/// and a median would read the level beside the pixel instead of at it. A defect is a point, a few
/// columns or a compact cluster, which the ring passes over. The ring's median level clips the
/// samples first, then a least-squares plane through those it keeps clips them again, and the plane
/// through what is left is the level: hot pixels in the ring, a third of it on one side, do not
/// tilt it.
#[derive(Debug, Default)]
pub(crate) struct RingReference {
    samples: Vec<RingSample>,
    /// The light's samples of [`Self::paired`], in the order of `samples`, which hold the dark's.
    light: Vec<RingSample>,
    residuals: Vec<f64>,
}

/// The frame a ring is read from: its size, and its sample at each flat index.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RingFrame<F> {
    pub(crate) size: USize2,
    pub(crate) value: F,
}

impl RingFrame<()> {
    pub(crate) fn of(data: &Buffer2<f32>) -> RingFrame<impl Fn(usize) -> f64 + Copy + '_> {
        RingFrame {
            size: data.size(),
            value: |idx: usize| f64::from(data[idx]),
        }
    }
}

/// A dark's value and a light's at one photosite, or their levels at one pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DarkLight {
    pub(crate) dark: f64,
    pub(crate) light: f64,
}

/// One photosite of the ring: its offset from the pixel, and its value.
#[derive(Debug, Clone, Copy)]
struct RingSample {
    offset: IVec2,
    value: f64,
}

/// Visit the flat index and the offset of each photosite of the ring around `point` that a frame of
/// `size` holds and that is of its color under `cfa`.
fn for_each_site(
    size: USize2,
    cfa: &CfaType,
    point: USizeVec2,
    mut visit: impl FnMut(usize, IVec2),
) {
    let color = cfa.slot_at(point);
    let reach = RING_OUTER as isize;
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            if dx.unsigned_abs().max(dy.unsigned_abs()) < RING_INNER {
                continue;
            }
            let (Some(x), Some(y)) = (
                point.x.checked_add_signed(dx),
                point.y.checked_add_signed(dy),
            ) else {
                continue;
            };
            let at = USizeVec2::new(x, y);
            if x < size.width && y < size.height && cfa.slot_at(at) == color {
                let offset = IVec2::from_array(
                    [dx, dy].map(|d| i32::try_from(d).expect("a ring offset is small")),
                );
                visit(size.idx_of(at), offset);
            }
        }
    }
}

impl RingReference {
    /// The plane's level at `point` of `frame`, of its color under `cfa`; `None` when the frame
    /// gives the ring too few photosites, or they fix no plane.
    pub(crate) fn at(
        &mut self,
        frame: RingFrame<impl Fn(usize) -> f64>,
        cfa: &CfaType,
        point: USizeVec2,
    ) -> Option<f32> {
        let RingFrame { size, value } = frame;
        self.samples.clear();
        for_each_site(size, cfa, point, |idx, offset| {
            self.samples.push(RingSample {
                offset,
                value: value(idx),
            });
        });
        let fit = RobustPlane::of(&self.samples, &mut self.residuals)?;
        Some(fit.plane.level as f32)
    }

    /// The levels of a dark and of a light at `point`, each the plane of the same photosites: those
    /// `frame` gives a value, that both the dark's clip and then the light's keep. `None` as
    /// [`Self::at`].
    ///
    /// The two levels are of one set of photosites because a warm pixel stands clear of a dark's
    /// noise and inside a light's, several times wider: clipped each on its own, it would raise the
    /// light's level alone.
    pub(crate) fn paired(
        &mut self,
        frame: RingFrame<impl Fn(usize) -> Option<DarkLight>>,
        cfa: &CfaType,
        point: USizeVec2,
    ) -> Option<DarkLight> {
        let RingFrame { size, value } = frame;
        self.samples.clear();
        self.light.clear();
        for_each_site(size, cfa, point, |idx, offset| {
            if let Some(DarkLight { dark, light }) = value(idx) {
                self.samples.push(RingSample {
                    offset,
                    value: dark,
                });
                self.light.push(RingSample {
                    offset,
                    value: light,
                });
            }
        });
        let dark = RobustPlane::of(&self.samples, &mut self.residuals)?;
        let mut kept = 0;
        for i in 0..self.samples.len() {
            let sample = self.samples[i];
            if dark.keeps(sample) {
                self.samples[kept] = sample;
                self.light[kept] = self.light[i];
                kept += 1;
            }
        }
        self.samples.truncate(kept);
        self.light.truncate(kept);
        let light = RobustPlane::of(&self.light, &mut self.residuals)?;
        let mut moments = PlaneMoments::default();
        for (&dark, &sample) in self.samples.iter().zip(&self.light) {
            if light.keeps(sample) {
                moments.add(dark.offset, dark.value);
            }
        }
        Some(DarkLight {
            dark: moments.plane()?.level,
            light: light.plane.level,
        })
    }
}

/// The robust plane through a ring's samples, and the clip that chose the samples it is fitted on.
#[derive(Debug, Clone, Copy)]
struct RobustPlane {
    plane: Plane,
    /// The plane the clip took its residuals from.
    about: Plane,
    clip: Clip,
}

impl RobustPlane {
    /// `None` for fewer than [`MIN_RING_SAMPLES`], or when those kept fix no plane.
    fn of(samples: &[RingSample], residuals: &mut Vec<f64>) -> Option<Self> {
        if samples.len() < MIN_RING_SAMPLES {
            return None;
        }
        // Robust from the start: the ring's median level clips what a third of the ring could tilt
        // a least-squares plane toward, and the plane through what is left clips again.
        residuals.clear();
        residuals.extend(samples.iter().map(|sample| sample.value));
        let level = Plane {
            level: statistics::median_mut(residuals),
            slope: DVec2::ZERO,
        };
        let first = Self::refitted(level, samples, residuals)?;
        Self::refitted(first.plane, samples, residuals)
    }

    /// The least-squares plane through the `samples` that a clip about the plane `about` keeps.
    fn refitted(about: Plane, samples: &[RingSample], residuals: &mut Vec<f64>) -> Option<Self> {
        residuals.clear();
        residuals.extend(
            samples
                .iter()
                .map(|sample| sample.value - about.at(sample.offset)),
        );
        let residual = MedianMad::of_mut(residuals);
        let mut fit = Self {
            plane: about,
            about,
            clip: Clip {
                centre: residual.median,
                reach: CLIP_SIGMAS * residual.sigma(),
            },
        };
        let mut moments = PlaneMoments::default();
        for &sample in samples {
            if fit.keeps(sample) {
                moments.add(sample.offset, sample.value);
            }
        }
        fit.plane = moments.plane()?;
        Some(fit)
    }

    fn keeps(&self, sample: RingSample) -> bool {
        (sample.value - self.about.at(sample.offset) - self.clip.centre).abs() <= self.clip.reach
    }
}

/// Which residuals a clip keeps: those within `reach` of `centre`.
#[derive(Debug, Clone, Copy)]
struct Clip {
    centre: f64,
    reach: f64,
}
