//! [`OutlierMask`]: the pixels of one frame its drizzle leaves out, found against the registered
//! stack on the frame's own grid.

use arrayvec::ArrayVec;
use common::{Buffer2, USize2};
use glam::{DVec2, USizeVec2};
use rayon::prelude::*;

use crate::bit_buffer2::BitBuffer2;
use crate::combine::combined::FrameTerms;
use crate::drizzle::blot_rejection::BlotBand;
use crate::drizzle::deposit::Deposit;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::stack_rejection::StackRejection;
use crate::frame::frame_norm::PointNorm;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::frame::{Frame, Samples};
use crate::image::linear_image::LinearImage;
use crate::noise::ccd_noise::CcdNoise;
use crate::registration::resample::blot::{Blot, BlotRows, BlotScratch};
use crate::registration::resample::warp_extent::WarpSizes;
use crate::scratch_pool::ScratchPool;

/// Rows a worker reads off the stack at once, with one more above and below for the steps to the
/// neighbours.
const BLOCK_ROWS: usize = 32;

#[derive(Debug)]
pub(crate) struct OutlierMask {
    rejected: BitBuffer2,
}

/// What a mask is made in, kept from one frame to the next.
#[derive(Debug, Default)]
pub(crate) struct MaskScratch {
    blot: BlotScratch,
    rows: ScratchPool<BlotRows>,
}

/// The planes a mask is made of: the pixels past the hit band, those past the neighbour band, and
/// those left out, which start from the ones their flags leave out.
const BIT_PLANES: usize = 3;

impl MaskScratch {
    /// The bytes a mask made over a blot of `sizes`, from a stack of `channels`, holds on
    /// `workers`, the mask with them.
    pub(crate) const fn heap_bytes(sizes: WarpSizes, channels: usize, workers: usize) -> usize {
        let frame = sizes.output;
        BlotScratch::heap_bytes(sizes.source, workers)
            + workers * BlotRows::heap_bytes(BLOCK_ROWS + 2, frame.width, channels)
            + BIT_PLANES * BitBuffer2::heap_bytes(frame)
    }
}

impl OutlierMask {
    /// The pixels of `frame`, taken on `terms`, to leave out of its drizzle; `None` where nothing
    /// is asked of them.
    ///
    /// With a `rejection`, those that lie past its bands from `stack`, and those of the frame's own
    /// trails. And always each that carries a bound (at saturation or the flat's floor) where the
    /// stack pixel under it carries none, as other frames measured that place. One stays: a bound
    /// above the stack beside a pixel the stack only bounds, a clipped star's edge in a long
    /// exposure. A pixel the stack does not cover is kept, and so is one the stack only bounds.
    pub(crate) fn of(
        masked: &MaskedFrame<'_, impl Samples>,
        stack: &LinearImage,
        rejection: Option<&StackRejection>,
        scratch: &mut MaskScratch,
    ) -> Option<Self> {
        let MaskedFrame { frame, .. } = masked;
        let image = &frame.source;
        let bounded = image
            .flags()
            .is_some_and(|flags| flags.contains(QualityFlags::RESAMPLE_CARRIED));
        if rejection.is_none() && !bounded {
            return None;
        }
        let size = image.size();
        let blot = Blot::new(stack, &frame.warp, size, &mut scratch.blot);
        let sampler = blot.sampler();
        let test = PixelTest::new(masked, stack, rejection);
        let mask = || BitBuffer2::new_default(size);
        let (mut hits, mut suspects, mut left_out) = (mask(), mask(), mask());
        hits.par_rows_mut()
            .zip(suspects.par_rows_mut())
            .zip(left_out.par_rows_mut())
            .chunks(BLOCK_ROWS)
            .enumerate()
            .for_each(|(block, rows)| {
                let mut stack_rows = scratch.rows.acquire();
                let start = block * BLOCK_ROWS;
                let read = start.saturating_sub(1)..(start + rows.len() + 1).min(size.height);
                sampler.read(read, &mut stack_rows);
                for (y, ((hits, suspects), left_out)) in (start..).zip(rows) {
                    for (x, verdict) in test.row(y, &stack_rows).enumerate() {
                        let bit = 1 << (x % u64::BITS as usize);
                        let word = x / u64::BITS as usize;
                        match verdict {
                            Verdict::Kept => {}
                            Verdict::LeftOut => left_out[word] |= bit,
                            Verdict::Suspect => suspects[word] |= bit,
                            Verdict::Hit => {
                                hits[word] |= bit;
                                suspects[word] |= bit;
                            }
                        }
                    }
                }
            });
        // The hits, and the suspects among the eight pixels around one.
        let mut rejected = left_out;
        suspects.for_each_set(|at| {
            if hits.any_in_square(at, 1) {
                rejected.set_at(at, true);
            }
        });
        Some(Self { rejected })
    }

    #[inline]
    pub(crate) fn rejects(&self, pos: USizeVec2) -> bool {
        self.rejected.get_at(pos)
    }

    /// The number of pixels left out.
    pub(crate) fn count(&self) -> u64 {
        self.rejected.count_ones() as u64
    }
}

/// A frame of a stack to hold to it: which of the stack's it is, and the terms it went in on.
#[derive(Debug)]
pub(crate) struct MaskedFrame<'a, S> {
    pub(crate) frame: &'a DrizzleFrame<Frame<S>>,
    pub(crate) idx: usize,
    pub(crate) terms: &'a FrameTerms,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Kept,
    /// On the frame's trail, or a bound where the stack holds a measurement.
    LeftOut,
    /// Past the neighbour band.
    Suspect,
    /// Past the hit band.
    Hit,
}

/// A frame's pixels held to the stack.
#[derive(Debug)]
struct PixelTest<'a, S> {
    image: &'a Frame<S>,
    idx: usize,
    pixel_weights: Option<&'a [f32]>,
    stack_size: USize2,
    stack_flags: Option<&'a PixelFlags>,
    deposit: Deposit,
    slots: ArrayVec<SlotTest, 3>,
    rejection: Option<&'a StackRejection>,
}

#[derive(Debug)]
struct SlotTest {
    norm: PointNorm,
    noise: CcdNoise,
}

impl<'a, S: Samples> PixelTest<'a, S> {
    fn new(
        masked: &MaskedFrame<'a, S>,
        stack: &'a LinearImage,
        rejection: Option<&'a StackRejection>,
    ) -> Self {
        let &MaskedFrame { frame, idx, terms } = masked;
        let stack_size = stack.size();
        let image = &frame.source;
        let extent = DVec2::new(stack_size.width as f64, stack_size.height as f64);
        Self {
            image,
            idx,
            pixel_weights: frame.pixel_weight_map.as_ref().map(Buffer2::pixels),
            stack_size,
            stack_flags: stack.flags(),
            deposit: Deposit::of(image),
            slots: terms
                .slots
                .iter()
                .map(|slot| SlotTest {
                    norm: slot.norm.over(extent),
                    noise: slot.noise,
                })
                .collect(),
            rejection,
        }
    }

    /// The verdict on each pixel of row `y`, `stack` holding that row and the ones beside it.
    fn row(&self, y: usize, stack: &BlotRows) -> impl Iterator<Item = Verdict> {
        let start = y * self.image.size().width;
        let coverage = stack.coverage(y);
        stack.flags(y).enumerate().map(move |(x, around)| {
            if coverage[x] <= 0.0 {
                return Verdict::Kept;
            }
            let flags = self
                .image
                .flags()
                .map_or_else(QualityFlags::default, |flags| flags.at(start + x));
            // It deposits nothing, and what is under it says nothing of the pixels around it.
            if flags.intersects(QualityFlags::RESAMPLE_EXCLUDED)
                || self
                    .pixel_weights
                    .is_some_and(|weights| weights[start + x] == 0.0)
            {
                return Verdict::Kept;
            }
            let at = USizeVec2::new(x, y);
            let on_stack = nearest(stack.points(y)[x], self.stack_size);
            if self
                .rejection
                .is_some_and(|rejection| rejection.on_trail(self.idx, on_stack))
            {
                return Verdict::LeftOut;
            }
            let on_stack = self.stack_size.idx_of(on_stack);
            let under = self
                .stack_flags
                .map_or_else(QualityFlags::default, |flags| flags.at(on_stack));
            let bounds = flags.intersection(QualityFlags::RESAMPLE_CARRIED);
            if bounds != QualityFlags::default() {
                let missing = bounds.without(under);
                let is_measured = missing.without(around) != QualityFlags::default()
                    || (missing != QualityFlags::default() && self.at_or_below(at, stack));
                return if is_measured {
                    Verdict::LeftOut
                } else {
                    Verdict::Kept
                };
            }
            if under.intersects(QualityFlags::RESAMPLE_CARRIED) {
                return Verdict::Kept;
            }
            self.rejection.map_or(Verdict::Kept, |rejection| {
                self.compare(rejection, at, on_stack, stack)
            })
        })
    }

    /// Whether the samples of the pixel at `at`, on the stack's scale, sum to no more than what the
    /// stack says they hold.
    fn at_or_below(&self, at: USizeVec2, stack: &BlotRows) -> bool {
        let idx = self.image.size().idx_of(at);
        let above = |channel: usize, slot: usize| {
            let norm = &self.slots[slot].norm;
            let point = stack.points(at.y)[at.x];
            let value = self.image.channel(channel)[idx] * norm.gain + norm.bg(point);
            value - stack.channel(slot, at.y)[at.x]
        };
        let above = match self.deposit {
            Deposit::Mosaic(mosaic) => above(0, mosaic.slot_at(at)),
            Deposit::Channels(layout) => (0..layout.count())
                .map(|channel| above(channel, channel))
                .sum(),
        };
        above <= 0.0
    }

    /// The pixel at `at`, which lies on the stack's pixel `on_stack`, against the stack, past a
    /// band when any of its samples is.
    fn compare(
        &self,
        rejection: &StackRejection,
        at: USizeVec2,
        on_stack: usize,
        stack: &BlotRows,
    ) -> Verdict {
        let idx = self.image.size().idx_of(at);
        let miss = |channel: usize, slot: usize| {
            let sample = self.image.channel(channel)[idx];
            let scatter = rejection.scatter_at(slot, on_stack);
            self.miss(
                Sample {
                    value: sample,
                    slot,
                    scatter,
                },
                at,
                stack,
            )
        };
        let past = |band: BlotBand| match self.deposit {
            Deposit::Mosaic(mosaic) => miss(0, mosaic.slot_at(at)).past(band),
            Deposit::Channels(layout) => {
                (0..layout.count()).any(|channel| miss(channel, channel).past(band))
            }
        };
        if past(rejection.bands.hit) {
            Verdict::Hit
        } else if past(rejection.bands.neighbour) {
            Verdict::Suspect
        } else {
            Verdict::Kept
        }
    }

    /// How far `sample`, at `at` of the frame, lies from the stack, in the stack's units.
    fn miss(&self, sample: Sample, at: USizeVec2, stack: &BlotRows) -> Miss {
        let Sample {
            value,
            slot,
            scatter,
        } = sample;
        let SlotTest { norm, noise } = &self.slots[slot];
        let size = self.image.size();
        let USizeVec2 { x, y } = at;
        let row = stack.channel(slot, y);
        let level = row[x];
        let bg = norm.bg(stack.points(y)[x]);
        let flat_gain = self
            .image
            .flat_gain()
            .map_or(1.0, |gain| gain.at(slot, x as f32, y as f32));
        // The noise is the frame's, at the level the stack gives in the frame's units.
        let variance = noise.at(flat_gain).variance((level - bg) / norm.gain);
        let step = |x: usize, y: usize| {
            if stack.coverage(y)[x] > 0.0 {
                (stack.channel(slot, y)[x] - level).abs()
            } else {
                0.0
            }
        };
        let mut gradient = 0.0f32;
        if x > 0 {
            gradient = gradient.max(step(x - 1, y));
        }
        if x + 1 < size.width {
            gradient = gradient.max(step(x + 1, y));
        }
        if y > 0 {
            gradient = gradient.max(step(x, y - 1));
        }
        if y + 1 < size.height {
            gradient = gradient.max(step(x, y + 1));
        }
        Miss {
            distance: (value * norm.gain + bg - level).abs(),
            sigma: (variance * scatter).sqrt() * norm.gain,
            gradient,
        }
    }
}

/// The pixel of a stack of `size` under `point`, which lies on it.
#[expect(
    clippy::cast_sign_loss,
    reason = "a point on the stack lies half a pixel before its first centre at most, and the cast saturates"
)]
fn nearest(point: DVec2, size: USize2) -> USizeVec2 {
    let x = (point.x + 0.5) as usize;
    let y = (point.y + 0.5) as usize;
    USizeVec2::new(x.min(size.width - 1), y.min(size.height - 1))
}

/// One sample of a pixel, and how the stack's frames scatter under it.
#[derive(Debug, Clone, Copy)]
struct Sample {
    value: f32,
    slot: usize,
    scatter: f32,
}

#[derive(Debug, Clone, Copy)]
struct Miss {
    distance: f32,
    sigma: f32,
    gradient: f32,
}

impl Miss {
    fn past(self, band: BlotBand) -> bool {
        self.distance > band.noise_sigmas * self.sigma + band.gradient * self.gradient
    }
}

#[cfg(test)]
mod tests {
    use common::{Buffer2, USize2};
    use glam::{DVec2, IVec2, USizeVec2};

    use crate::combine::combined::FrameTerms;
    use crate::combine::measured_set::trail_masks::TrailMasks;
    use crate::drizzle::blot_rejection::{BlotBand, BlotRejection};
    use crate::drizzle::drizzle_frame::DrizzleFrame;
    use crate::drizzle::outlier_mask::{MaskScratch, MaskedFrame, OutlierMask};
    use crate::drizzle::stack_rejection::StackRejection;
    use crate::frame::frame_norm::{BgMatch, SlotNorm};
    use crate::image::cfa::bayer_pattern::BayerPattern;
    use crate::image::cfa::cfa_type::CfaType;
    use crate::image::cfa::mosaic::Mosaic;
    use crate::image::flags::pixel_flags::PixelFlags;
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::image::frame::{Frame, Samples};
    use crate::image::linear_image::LinearImage;
    use crate::image::quality_map::QualityMap;
    use crate::internals::cfa::make_cfa;
    use crate::internals::images::{mono_image, rgb_image};
    use crate::registration::transform::Transform;
    use crate::registration::warp_transform::WarpTransform;
    use crate::stack_product::StackProduct;
    use crate::stack_product::run_report::RunReport;

    /// Wider than a word of the mask, and two blocks of rows high.
    const SIZE: USize2 = USize2::new(70, 40);
    const REJECTION: Option<BlotRejection> = Some(BlotRejection {
        hit: BlotBand {
            noise_sigmas: 3.5,
            gradient: 1.0,
        },
        neighbour: BlotBand {
            noise_sigmas: 3.0,
            gradient: 0.5,
        },
    });

    type Pixels<'a, T> = &'a [((usize, usize), T)];

    fn plane(level: f32, pixels: Pixels<'_, f32>) -> Vec<f32> {
        let mut plane = Buffer2::new_filled(SIZE, level);
        for &(at, value) in pixels {
            plane[at] = value;
        }
        plane.into_vec()
    }

    fn flagged<S: Samples>(mut image: Frame<S>, pixels: Pixels<'_, QualityFlags>) -> Frame<S> {
        let mut flags = Buffer2::new_filled(SIZE, 0);
        for &(at, flag) in pixels {
            flags[at] = flag.byte();
        }
        image.set_flags(PixelFlags::from_bytes(flags));
        image
    }

    /// `image` on the grid of its stack.
    fn in_place<S: Samples>(image: Frame<S>) -> DrizzleFrame<Frame<S>> {
        DrizzleFrame::new(image, WarpTransform::from(Transform::identity()))
    }

    fn masked(
        frame: &DrizzleFrame<Frame<impl Samples>>,
        stack: &LinearImage,
        terms: &FrameTerms,
        bands: Option<BlotRejection>,
    ) -> Option<Vec<(usize, usize)>> {
        let rejection = bands.map(StackRejection::alike);
        rejected(
            &MaskedFrame {
                frame,
                idx: 0,
                terms,
            },
            stack,
            rejection.as_ref(),
        )
    }

    fn rejected(
        masked: &MaskedFrame<'_, impl Samples>,
        stack: &LinearImage,
        rejection: Option<&StackRejection>,
    ) -> Option<Vec<(usize, usize)>> {
        let mask = OutlierMask::of(masked, stack, rejection, &mut MaskScratch::default())?;
        let rejected: Vec<_> = (0..SIZE.pixel_count())
            .map(|idx| SIZE.point_of(idx))
            .filter(|&at| mask.rejects(at))
            .map(|at| (at.x, at.y))
            .collect();
        assert_eq!(mask.count(), rejected.len() as u64);
        Some(rejected)
    }

    /// A σ of 1 about a flat stack of 10: a pixel is a hit past 3.5 either way, and one past 3 is
    /// left out among the eight around a hit alone, across a word and a block of rows too.
    #[test]
    fn a_hit_takes_the_suspects_around_it() {
        let stack = mono_image(SIZE, plane(10.0, &[]));
        let past = |value: f32| f32::from_bits(value.to_bits() + 1);
        let frame = in_place(mono_image(
            SIZE,
            plane(
                10.0,
                &[
                    // On the band, and just past it.
                    ((5, 5), 13.5),
                    ((9, 5), past(13.5)),
                    ((13, 5), 6.4),
                    // Around the hit at (63, 31): the corner past it in the next word and block,
                    // a suspect beside it, one on the neighbour band, and one two pixels off.
                    ((63, 31), 20.0),
                    ((64, 32), past(13.0)),
                    ((62, 31), 6.9),
                    ((63, 30), 13.0),
                    ((61, 31), 13.4),
                    // A suspect of no hit.
                    ((30, 20), 13.4),
                ],
            ),
        ));
        let terms = FrameTerms::alike(1);
        assert_eq!(
            masked(&frame, &stack, &terms, REJECTION),
            Some(vec![(9, 5), (13, 5), (62, 31), (63, 31), (64, 32)])
        );
        assert_eq!(masked(&frame, &stack, &terms, None), None);
    }

    /// The largest step from a stack pixel to one of its four neighbours widens the bands: across
    /// an edge from 10 to 14 a hit lies past 3.5 + 4 = 7.5 and a suspect past 3 + 2 = 5, along a
    /// row and down a column; one column further from the edge the bands are the flat ones.
    #[test]
    fn a_step_in_the_stack_widens_the_bands() {
        for (is_along, [kept, hit, suspect, below, flat]) in [
            (true, [(19, 4), (19, 8), (19, 9), (19, 14), (18, 25)]),
            (false, [(4, 19), (8, 19), (9, 19), (14, 19), (25, 18)]),
        ] {
            let levels = |at: USizeVec2| {
                let across = if is_along { at.x } else { at.y };
                if across < 20 { 10.0 } else { 14.0 }
            };
            let stack = mono_image(SIZE, Buffer2::from_fn(SIZE, levels).into_vec());
            let mut pixels = Buffer2::from_fn(SIZE, levels);
            for (at, value) in [
                (kept, 17.4),
                (hit, 17.6),
                (suspect, 15.1),
                (below, 14.9),
                (flat, 13.6),
            ] {
                pixels[at] = value;
            }
            let frame = in_place(mono_image(SIZE, pixels.into_vec()));
            let mut expected = vec![hit, suspect, flat];
            expected.sort_by_key(|&(x, y)| (y, x));
            assert_eq!(
                masked(&frame, &stack, &FrameTerms::alike(1), REJECTION),
                Some(expected)
            );
        }
    }

    /// The frame is compared on the stack's scale, by its own noise there. At a gain of 2 and a
    /// background of 1, a frame level of 4.5 lies on a stack of 10, and 1 unit of the frame's σ is
    /// 2 of the stack's: the hit band is 3.5 frame units, from 1 to 8. A gain of 0.5 electrons a
    /// unit over a sky of 2.5 adds `(4.5 − 2.5)/0.5 = 4` to the variance: σ = √5 = 2.236, a band of
    /// 7.826.
    #[test]
    fn a_frame_is_held_to_the_stack_on_its_own_terms() {
        let stack = mono_image(SIZE, plane(10.0, &[]));
        let frame = in_place(mono_image(
            SIZE,
            plane(
                4.5,
                &[
                    ((5, 5), 7.9),
                    ((9, 5), 8.1),
                    ((13, 5), 0.9),
                    ((17, 5), 12.3),
                    ((21, 5), 12.4),
                ],
            ),
        ));
        let mut terms = FrameTerms::alike(1);
        terms.slots[0].norm = SlotNorm {
            gain: 2.0,
            bg: BgMatch::Constant(1.0),
        };
        assert_eq!(
            masked(&frame, &stack, &terms, REJECTION),
            Some(vec![(9, 5), (13, 5), (17, 5), (21, 5)])
        );
        terms.slots[0].noise.sky = 2.5;
        terms.slots[0].noise.electrons_per_unit = Some(0.5);
        assert_eq!(
            masked(&frame, &stack, &terms, REJECTION),
            Some(vec![(21, 5)])
        );
    }

    /// Where the stack's frames scatter four times the variance of their noise, as over a star the
    /// seeing changes, the bands are twice as wide: a hit lies past 7 there, and the stack pixel
    /// that counts is the one under the frame's.
    #[test]
    fn a_band_widens_with_the_frames_scatter() {
        let shared = |pixels: Pixels<'_, f32>, level: f32| {
            QualityMap::Shared(Buffer2::new(SIZE, plane(level, pixels)))
        };
        // 0.5·8 = 4, what a NaN leaves is 1, and less than the noise is 1 too.
        let dispersion = shared(
            &[
                ((10, 5), 0.5),
                ((20, 5), 0.5),
                ((30, 5), f32::NAN),
                ((40, 5), 0.01),
            ],
            0.125,
        );
        let product = StackProduct {
            image: mono_image(SIZE, plane(10.0, &[])),
            coverage: None,
            weight: None,
            inverse_variance: Some(shared(&[], 8.0)),
            dispersion: None,
            cfa_type: None,
            report: RunReport::default(),
        };
        let rejection =
            StackRejection::against(REJECTION.unwrap(), &product, Some(dispersion), None);
        let frame = DrizzleFrame::new(
            mono_image(
                SIZE,
                plane(
                    10.0,
                    &[
                        ((13, 5), 16.9),
                        ((23, 5), 17.1),
                        ((33, 5), 13.6),
                        ((43, 5), 13.6),
                        ((53, 5), 13.4),
                        ((10, 5), 13.6),
                    ],
                ),
            ),
            WarpTransform::from(Transform::translation(DVec2::new(3.2, 0.0))),
        );
        let mask = OutlierMask::of(
            &MaskedFrame {
                frame: &frame,
                idx: 0,
                terms: &FrameTerms::alike(1),
            },
            &product.image,
            Some(&rejection),
            &mut MaskScratch::default(),
        )
        .unwrap();
        let rejected = |x: usize| mask.rejects(USizeVec2::new(x, 5));
        assert_eq!(
            [13, 23, 33, 43, 53, 10].map(rejected),
            [false, true, true, true, false, true]
        );
        assert_eq!(mask.count(), 4);
    }

    /// A pixel with nothing to say, by its flags or its weight, and one the stack says nothing at
    /// are kept and make no suspect of a neighbour. A bound leaves the frame where the stack holds
    /// a measurement, whether or not outliers do, and is compared with nothing where it holds
    /// one too.
    #[test]
    fn a_pixel_that_measured_nothing_is_not_compared() {
        let stack = flagged(
            mono_image(SIZE, plane(10.0, &[])),
            &[
                ((30, 5), QualityFlags::NO_DATA),
                ((40, 5), QualityFlags::SATURATED),
                ((50, 5), QualityFlags::SATURATED),
            ],
        );
        let far = 100.0;
        let suspect = 13.4;
        let mut frame = in_place(flagged(
            mono_image(
                SIZE,
                plane(
                    10.0,
                    &[
                        ((10, 5), far),
                        ((11, 5), suspect),
                        ((20, 5), far),
                        ((21, 5), suspect),
                        ((30, 5), far),
                        ((40, 5), far),
                        ((50, 5), far),
                        ((60, 5), 10.0),
                        ((10, 15), 10.0),
                        ((20, 15), far),
                    ],
                ),
            ),
            &[
                ((10, 5), QualityFlags::NO_DATA),
                ((40, 5), QualityFlags::SATURATED),
                ((60, 5), QualityFlags::SATURATED),
                ((10, 15), QualityFlags::FLAT_FLOOR),
            ],
        ));
        let mut weights = Buffer2::new_filled(SIZE, 1.0);
        weights[(20, 5)] = 0.0;
        frame.pixel_weight_map = Some(weights);
        let terms = FrameTerms::alike(1);
        assert_eq!(
            masked(&frame, &stack, &terms, REJECTION),
            Some(vec![(60, 5), (10, 15), (20, 15)])
        );
        assert_eq!(
            masked(&frame, &stack, &terms, None),
            Some(vec![(60, 5), (10, 15)])
        );
    }

    /// Beside a saturated star of the stack, at (40, 5), the blot of a frame half a pixel off reads
    /// the star's bound for the pixels its kernel reaches. A frame pixel there is held by the stack
    /// pixel under it, (43, 5), which measured: a bound below its 10 is left out and one above
    /// stays, as the stack is no better than it there, and a pixel of no bound is compared.
    #[test]
    fn a_pixel_beside_a_saturated_star_is_held_to_the_one_under_it() {
        let stack = flagged(
            mono_image(SIZE, plane(10.0, &[])),
            &[((40, 5), QualityFlags::SATURATED)],
        );
        let saturated: Pixels<'_, QualityFlags> = &[((43, 5), QualityFlags::SATURATED)];
        for (level, flags, expected) in [
            (1.0, saturated, vec![(43, 5)]),
            (100.0, &[], vec![(43, 5)]),
            (100.0, saturated, vec![]),
        ] {
            let frame = DrizzleFrame::new(
                flagged(mono_image(SIZE, plane(10.0, &[((43, 5), level)])), flags),
                WarpTransform::from(Transform::translation(DVec2::new(0.5, 0.0))),
            );
            assert_eq!(
                masked(&frame, &stack, &FrameTerms::alike(1), REJECTION),
                Some(expected),
                "{level} {flags:?}"
            );
        }
    }

    /// The samples a trail's growth left out of the stack are left out of their own frame's
    /// drizzle, whatever they hold, and of no other's: 40 pixels of frame 1 along row 12.
    #[test]
    fn a_grown_trail_leaves_its_own_frame() {
        let stack = mono_image(SIZE, plane(10.0, &[]));
        let trail: Vec<USizeVec2> = (20..60).map(|x| USizeVec2::new(x, 12)).collect();
        let mut rejection = StackRejection::alike(REJECTION.unwrap());
        rejection.trails = Some(TrailMasks::of_marks(SIZE, &[&[][..], &trail]));
        let frame = in_place(mono_image(SIZE, plane(10.0, &[])));
        for (idx, expected) in [(0, vec![]), (1, (20..60).map(|x| (x, 12)).collect())] {
            let masked = MaskedFrame {
                frame: &frame,
                idx,
                terms: &FrameTerms::alike(1),
            };
            assert_eq!(rejected(&masked, &stack, Some(&rejection)), Some(expected));
        }
    }

    /// A photosite is held to the stack's plane of its color, and an RGB pixel is left out whole
    /// when any of its samples is a hit.
    #[test]
    fn each_sample_is_held_to_its_own_plane() {
        let levels = [10.0, 20.0, 30.0];
        let stack = rgb_image(SIZE, levels.map(|level| plane(level, &[])));
        let terms = FrameTerms::alike(3);

        let mosaic = Mosaic::Bayer(BayerPattern::Rggb);
        let mut pixels = Buffer2::from_fn(SIZE, |at| levels[mosaic.slot_at(at)]);
        // A green photosite of the red plane's level, and a blue one just inside its band.
        pixels[(11, 10)] = 10.0;
        pixels[(21, 21)] = 33.4;
        let frame = in_place(make_cfa(SIZE, pixels.into_vec(), CfaType::Mosaic(mosaic)));
        assert_eq!(
            masked(&frame, &stack, &terms, REJECTION),
            Some(vec![(11, 10)])
        );

        let hits: [Pixels<'_, f32>; 3] = [&[((3, 3), 14.0)], &[((7, 3), 24.0)], &[((11, 3), 34.0)]];
        let mut channels = levels.iter().zip(hits);
        let planes = [(); 3].map(|()| {
            let (&level, pixels) = channels.next().unwrap();
            plane(level, pixels)
        });
        assert_eq!(
            masked(
                &in_place(rgb_image(SIZE, planes)),
                &stack,
                &terms,
                REJECTION
            ),
            Some(vec![(3, 3), (7, 3), (11, 3)])
        );
    }

    /// The stack is read where the frame's pixel lies on it: a hit on the stack's pixel (20, 12) of
    /// a frame shifted by (3, −2) lies on its own (23, 10), and the pixels off the stack are kept.
    /// A stack of 24 × 16 whose first pixel is (5, 4) of the other's finds the same one.
    #[test]
    fn a_shifted_frame_is_held_to_where_it_lies() {
        let ramp = |x: f32, y: f32| 100.0 * x + 1000.0 * y;
        let at_stack = Buffer2::from_fn(SIZE, |at| ramp(at.x as f32, at.y as f32));
        let mut at_frame = Buffer2::from_fn(SIZE, |at| ramp(at.x as f32 - 3.0, at.y as f32 + 2.0));
        // Past 3.5σ and the ramp's step of 1000.
        at_frame[(23, 10)] += 1010.0;
        at_frame[(40, 10)] += 1000.0;
        at_frame[(1, 10)] += 5000.0;
        let frame = DrizzleFrame::new(
            mono_image(SIZE, at_frame.into_vec()),
            WarpTransform::from(Transform::translation(DVec2::new(3.0, -2.0))),
        );
        let stack = mono_image(SIZE, at_stack.into_vec());
        assert_eq!(
            masked(&frame, &stack, &FrameTerms::alike(1), REJECTION),
            Some(vec![(23, 10)])
        );
        let part = USize2::new(24, 16);
        let on_part = Buffer2::from_fn(part, |at| ramp(at.x as f32 + 5.0, at.y as f32 + 4.0));
        let frame = DrizzleFrame {
            warp: frame.warp.clone().onto(IVec2::new(5, 4)),
            ..frame
        };
        assert_eq!(
            masked(
                &frame,
                &mono_image(part, on_part.into_vec()),
                &FrameTerms::alike(1),
                REJECTION
            ),
            Some(vec![(23, 10)])
        );
    }
}
