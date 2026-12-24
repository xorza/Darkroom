//! [`Blot`]: a stack sampled back at the pixels of one of its frames, as DrizzlePac's blot step
//! does, so that a frame is compared with the stack on its own grid, before anything resampled it.

use std::ops::Range;

use arrayvec::ArrayVec;
use common::USize2;
use glam::DVec2;

use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::registration::resample::RowScratch;
use crate::registration::resample::flagged_sources::{FlagScratch, FlaggedSources};
use crate::registration::resample::frame_sampler::{FrameSampler, RowOutput, SampleMethod};
use crate::registration::resample::source_pos::SourcePos;
use crate::registration::resample::warp_config::WarpConfig;
use crate::registration::resample::warp_extent::{WarpExtent, WarpSizes};
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use crate::registration::warp_transform::inverse_warp::InverseWarp;
use crate::scratch_pool::{self, Shapeless};

/// A stack, and where the pixels of one of its frames lie on it. Sampled as a frame is warped by
/// default, so a pixel here is what the stack says the frame's pixel should hold.
#[derive(Debug)]
pub(crate) struct Blot<'a> {
    image: &'a LinearImage,
    flagged: Option<FlaggedSources<'a>>,
    method: SampleMethod,
    map: ToStack,
    extent: WarpExtent,
}

/// Frame pixels to stack pixels.
#[derive(Debug)]
enum ToStack {
    Linear(WarpTransform),
    Sip(InverseWarp),
}

/// The planes a blot prepares beside its stack, kept from one frame to the next.
#[derive(Debug, Default)]
pub(crate) struct BlotScratch(FlagScratch);

impl BlotScratch {
    /// The bytes a blot from a stack of `source` holds here on `workers`.
    pub(crate) const fn heap_bytes(source: USize2, workers: usize) -> usize {
        FlagScratch::heap_bytes(source, workers)
    }
}

/// A run of a frame's rows as [`Blot::sampler`] reads them off the stack.
#[derive(Debug, Default)]
pub(crate) struct BlotRows {
    rows: Range<usize>,
    width: usize,
    channels: ArrayVec<Vec<f32>, 3>,
    coverage: Vec<f32>,
    confidence: Vec<f32>,
    flags: Vec<u8>,
    points: Vec<DVec2>,
    row: RowScratch,
}

impl Shapeless for BlotRows {}

/// [`Blot`] at work.
#[derive(Debug)]
pub(crate) struct BlotSampler<'a> {
    sampler: FrameSampler<'a>,
    map: &'a ToStack,
    extent: &'a WarpExtent,
}

impl<'a> Blot<'a> {
    /// `stack` as the frame of `size` its `warp` takes from it saw it.
    pub(crate) fn new(
        stack: &'a LinearImage,
        warp: &WarpTransform,
        size: USize2,
        scratch: &'a mut BlotScratch,
    ) -> Self {
        let extent = WarpExtent::whole(WarpSizes {
            source: stack.size(),
            output: size,
        });
        // The kernel stretches where the frame's pixels are the larger, which the linear part says.
        let to_stack = Transform::translation(-warp.origin().as_dvec2());
        let linear = WarpTransform::from(to_stack.compose(&warp.linear().inverse()));
        let method = SampleMethod::for_frame(WarpConfig::default(), &linear, &extent);
        Self {
            flagged: stack
                .flags()
                .map(|flags| scratch.0.prepare(flags, method.window_reach())),
            image: stack,
            method,
            map: match warp.sip() {
                Some(_) => ToStack::Sip(warp.inverse()),
                None => ToStack::Linear(linear),
            },
            extent,
        }
    }

    pub(crate) fn sampler(&self) -> BlotSampler<'_> {
        BlotSampler {
            sampler: FrameSampler::new(self.method, self.image, self.flagged.as_ref()),
            map: &self.map,
            extent: &self.extent,
        }
    }
}

impl BlotSampler<'_> {
    /// Rows `rows` of the frame, into `out`.
    pub(crate) fn read(&self, rows: Range<usize>, out: &mut BlotRows) {
        let width = self.extent.sizes.output.width;
        out.fit(rows.clone(), width, self.sampler.channel_count());
        for (at, y) in rows.enumerate() {
            match self.map {
                ToStack::Linear(warp) => out.row.poss.fill(y, warp, self.extent),
                ToStack::Sip(inverse) => out.row.poss.fill_inverse(y, inverse, self.extent.sizes),
            }
            let span = at * width..(at + 1) * width;
            let poss = out.row.poss.poss();
            for (point, pos) in out.points[span.clone()].iter_mut().zip(poss) {
                *point = pos.map_or(DVec2::ZERO, SourcePos::point);
            }
            let mut planes: ArrayVec<&mut [f32], 3> = out
                .channels
                .iter_mut()
                .map(|plane| &mut plane[span.clone()])
                .collect();
            self.sampler.sample_row(
                poss,
                &mut out.row.window,
                RowOutput {
                    channels: &mut planes,
                    coverage: &mut out.coverage[span.clone()],
                    confidence: &mut out.confidence[span.clone()],
                    flags: Some(&mut out.flags[span]),
                },
            );
        }
    }
}

impl BlotRows {
    fn fit(&mut self, rows: Range<usize>, width: usize, channels: usize) {
        let pixels = rows.len() * width;
        self.channels.truncate(channels);
        while self.channels.len() < channels {
            self.channels.push(Vec::new());
        }
        for plane in self
            .channels
            .iter_mut()
            .chain([&mut self.coverage, &mut self.confidence])
        {
            scratch_pool::fit_column(plane, pixels);
        }
        scratch_pool::fit_column(&mut self.flags, pixels);
        scratch_pool::fit_column(&mut self.points, pixels);
        self.rows = rows;
        self.width = width;
    }

    /// The bytes the rows of a `width` wide frame of `channels` take, `rows` of them.
    pub(crate) const fn heap_bytes(rows: usize, width: usize, channels: usize) -> usize {
        rows * width * ((channels + 2) * size_of::<f32>() + size_of::<u8>() + size_of::<DVec2>())
    }

    const fn span(&self, y: usize) -> Range<usize> {
        let start = (y - self.rows.start) * self.width;
        start..start + self.width
    }

    /// What the stack says row `y` of the frame holds in `channel`.
    pub(crate) fn channel(&self, channel: usize, y: usize) -> &[f32] {
        &self.channels[channel][self.span(y)]
    }

    /// How much of each sample of row `y` lies on pixels the stack measured; 0 where it says
    /// nothing.
    pub(crate) fn coverage(&self, y: usize) -> &[f32] {
        &self.coverage[self.span(y)]
    }

    /// The carried flags of the stack's pixels each sample of row `y` gave weight.
    pub(crate) fn flags(&self, y: usize) -> impl Iterator<Item = QualityFlags> + '_ {
        self.flags[self.span(y)]
            .iter()
            .map(|&byte| QualityFlags::from_byte(byte))
    }

    /// Where the pixels of row `y` lie on the stack, for those it covers.
    pub(crate) fn points(&self, y: usize) -> &[DVec2] {
        &self.points[self.span(y)]
    }
}

#[cfg(test)]
mod tests {
    use common::{Buffer2, USize2};
    use glam::{DVec2, IVec2};

    use crate::image::flags::pixel_flags::{DilationScratch, PixelFlags};
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::image::linear_image::LinearImage;
    use crate::internals::images::mono_image;
    use crate::math::lanczos::lanczos_lut::{LANCZOS_LUT_RESOLUTION, LanczosOrder};
    use crate::registration::distortion::sip::SipPolynomial;
    use crate::registration::distortion::sip::sip_order::SipOrder;
    use crate::registration::resample::WarpScratch;
    use crate::registration::resample::blot::{Blot, BlotRows, BlotScratch};
    use crate::registration::resample::warp_extent::WarpSizes;
    use crate::registration::transform::Transform;
    use crate::registration::warp_transform::WarpTransform;

    const SIZE: USize2 = USize2::new(48, 40);

    fn rows(stack: &LinearImage, warp: &WarpTransform) -> BlotRows {
        let mut scratch = BlotScratch::default();
        let blot = Blot::new(stack, warp, SIZE, &mut scratch);
        let mut rows = BlotRows::default();
        blot.sampler().read(0..SIZE.height, &mut rows);
        rows
    }

    /// A stack that is a plane, `10 + 2·x + 3·y`, read at a frame's pixels holds the plane at
    /// their places on the stack: a warp of (+3, −2) from the stack to the frame puts frame pixel
    /// (x, y) at (x − 3, y + 2). The first three columns and the last two rows lie off the stack,
    /// which covers nothing there. A warp with a SIP field reads the plane where its inverse puts
    /// each pixel, within what Lanczos-3 misplaces a ramp by, at most 0.02 px an axis: 0.1 on
    /// these slopes.
    ///
    /// A stack of 30 × 24 whose first pixel is (6, 4) of that plane's grid is read 6 columns and 4
    /// rows on from there, by either warp.
    #[test]
    fn a_blot_reads_the_stack_where_the_frame_lies() {
        let plane = |p: DVec2| 10.0 + 2.0 * p.x + 3.0 * p.y;
        let ramp = Buffer2::from_fn(SIZE, |at| plane(at.as_dvec2()) as f32);
        let stack = mono_image(SIZE, ramp.pixels().to_vec());
        let shift = WarpTransform::from(Transform::translation(DVec2::new(3.0, -2.0)));
        let origin_on_plane = IVec2::new(6, 4);
        let part = USize2::new(30, 24);
        let partial = {
            let ramp = Buffer2::from_fn(part, |at| {
                plane((at.as_ivec2() + origin_on_plane).as_dvec2()) as f32
            });
            mono_image(part, ramp.into_vec())
        };
        let on_part = rows(&partial, &shift.clone().onto(origin_on_plane));
        for y in 0..SIZE.height {
            for x in 0..SIZE.width {
                let covered = (9..39).contains(&x) && (2..26).contains(&y);
                assert_eq!(on_part.coverage(y)[x] > 0.0, covered, "({x}, {y})");
                if covered {
                    let place = DVec2::new(x as f64 - 3.0, y as f64 + 2.0);
                    assert_eq!(on_part.points(y)[x], place - origin_on_plane.as_dvec2());
                    assert_eq!(on_part.channel(0, y)[x], plane(place) as f32, "({x}, {y})");
                }
            }
        }
        let blot = rows(&stack, &shift);
        for y in 0..SIZE.height {
            for x in 0..SIZE.width {
                let covered = x >= 3 && y < SIZE.height - 2;
                assert_eq!(blot.coverage(y)[x] > 0.0, covered, "({x}, {y})");
                if covered {
                    let place = DVec2::new(x as f64 - 3.0, y as f64 + 2.0);
                    assert_eq!(blot.points(y)[x], place);
                    assert_eq!(blot.channel(0, y)[x], plane(place) as f32, "({x}, {y})");
                }
            }
        }

        let origin = DVec2::new(24.0, 20.0);
        let bent = SipPolynomial::of_terms(
            origin,
            SipOrder::Two,
            &[
                ((2, 0), DVec2::new(1e-3, 0.0)),
                ((1, 1), DVec2::new(0.0, -1e-3)),
            ],
        );
        let warp = WarpTransform::with_sip(Transform::identity(), bent);
        let blot = rows(&stack, &warp);
        let inverse = warp.inverse();
        for (x, y) in [(40, 8), (8, 32), (44, 12)] {
            let place = inverse.pos(DVec2::new(x as f64, y as f64)).unwrap();
            let unbent = plane(DVec2::new(x as f64, y as f64));
            assert!((plane(place) - unbent).abs() > 0.9);
            let read = f64::from(blot.channel(0, y)[x]);
            assert!((read - plane(place)).abs() < 0.1001, "({x}, {y}): {read}");
        }
        let blot = rows(&partial, &warp.onto(origin_on_plane));
        for (x, y) in [(28, 8), (12, 24), (30, 12)] {
            let place = inverse.pos(DVec2::new(x as f64, y as f64)).unwrap();
            let read = f64::from(blot.channel(0, y)[x]);
            assert!((read - plane(place)).abs() < 0.1001, "({x}, {y}): {read}");
        }
    }

    /// A frame turned a quarter against its stack: the warp takes reference (x, y) to frame
    /// (40 − y, x), so frame (x, y) lies at reference (y, 40 − x), and on a stack of 30 × 24 whose
    /// first pixel is reference (6, 4) at (y − 6, 36 − x): covered for y in 6..36 and x in 13..=36.
    /// Taking the stack's origin off before the turn is undone would give (y − 4, 46 − x).
    #[test]
    fn a_turned_blot_starts_at_the_stacks_own_origin() {
        let origin = IVec2::new(6, 4);
        let plane = |p: DVec2| 10.0 + 2.0 * p.x + 3.0 * p.y;
        let part = USize2::new(30, 24);
        let ramp = Buffer2::from_fn(part, |at| plane((at.as_ivec2() + origin).as_dvec2()) as f32);
        let quarter = Transform::affine([0.0, -1.0, 40.0, 1.0, 0.0, 0.0]);
        let blot = rows(
            &mono_image(part, ramp.into_vec()),
            &WarpTransform::from(quarter).onto(origin),
        );
        for y in 0..SIZE.height {
            for x in 0..SIZE.width {
                let covered = (13..=36).contains(&x) && (6..36).contains(&y);
                assert_eq!(blot.coverage(y)[x] > 0.0, covered, "({x}, {y})");
                if covered {
                    let place = DVec2::new(y as f64, 40.0 - x as f64);
                    assert_eq!(blot.points(y)[x], place - origin.as_dvec2(), "({x}, {y})");
                    assert_eq!(blot.channel(0, y)[x], plane(place) as f32, "({x}, {y})");
                }
            }
        }
    }

    /// A frame whose pixels are twice a stack's reads it through a kernel stretched by 2, so a
    /// stack whose columns run 2, 0, 2, 0 reads the 1.0029 that
    /// `a_halved_nyquist_grating_does_not_alias` derives, where an unstretched one reads 2.
    #[test]
    fn a_blot_of_larger_pixels_does_not_alias() {
        let stack = USize2::new(96, 80);
        let grating = Buffer2::from_fn(stack, |at| if at.x % 2 == 0 { 2.0 } else { 0.0 });
        let halving = WarpTransform::from(Transform::similarity(DVec2::ZERO, 0.0, 0.5));
        let blot = rows(&mono_image(stack, grating.into_vec()), &halving);
        let lut = LanczosOrder::Three.lut();
        let entry = |distance: f32| f64::from(lut.at(distance * LANCZOS_LUT_RESOLUTION as f32));
        let (alternating, total) = (-5i32..=5).fold((0.0, 0.0), |(alternating, total), t| {
            let weight = entry(t.unsigned_abs() as f32 / 2.0);
            let sign = if t % 2 == 0 { 1.0 } else { -1.0 };
            (alternating + sign * weight, total + weight)
        });
        let expected = 1.0 + alternating / total;
        let tolerance = 121.0 * f64::from(f32::EPSILON) * 2.0 * 2.0;
        // The frame's pixels whose window, ±5 of the stack's about `2x`, lies in it.
        for y in 3..=37 {
            for x in 3..=45 {
                let value = f64::from(blot.channel(0, y)[x]);
                assert!(
                    (value - expected).abs() <= tolerance,
                    "({x}, {y}): {value} against {expected}"
                );
            }
        }
    }

    /// A blot is priced for what it holds beside its rows: a byte a pixel of the stack for the flags
    /// grown by the kernel's window, and that growth's own scratch. A warp of the same source holds
    /// a byte a pixel of its output beside them, for the flags it makes.
    #[test]
    fn a_blot_holds_no_plane_of_the_frame() {
        let (stack, frame) = (USize2::new(300, 200), USize2::new(64, 32));
        let grown = 300 * 200 + DilationScratch::heap_bytes(stack, 4);
        assert_eq!(BlotScratch::heap_bytes(stack, 4), grown);
        let sizes = WarpSizes {
            source: stack,
            output: frame,
        };
        assert_eq!(WarpScratch::heap_bytes(sizes, 4), grown + 64 * 32);
    }

    /// The stack's flags come along: a pixel it measured nothing at covers nothing where the
    /// frame's pixel lies on it alone, and a saturated one flags the frame pixel over it.
    #[test]
    fn a_blot_carries_the_flags_of_the_stack() {
        let mut stack = mono_image(SIZE, vec![5.0; SIZE.pixel_count()]);
        let (null, clipped) = (20 * SIZE.width + 10, 20 * SIZE.width + 30);
        stack.set_flags(PixelFlags::from_fn(SIZE, |idx| match idx {
            _ if idx == null => QualityFlags::NO_DATA,
            _ if idx == clipped => QualityFlags::SATURATED,
            _ => QualityFlags::default(),
        }));
        let blot = rows(&stack, &WarpTransform::from(Transform::identity()));
        let flags: Vec<QualityFlags> = blot.flags(20).collect();
        assert_eq!(blot.coverage(20)[10], 0.0);
        assert_eq!(blot.coverage(20)[11], 1.0);
        assert_eq!(flags[30], QualityFlags::SATURATED);
        assert_eq!(flags[31], QualityFlags::default());
    }
}
