//! [`EffectiveGain`]: the electrons a unit of a weighted mean stands for.

use arrayvec::ArrayVec;

use crate::combine::combined::{FrameTerms, SlotTerms};

/// The electrons behind one unit of a weighted mean, as SWarp's maximum equivalent gain
/// (`src/coadd.c`): over frames of weight `w`, normalized by `k`, of `e` electrons a unit, the
/// photon noise of a signal `x` is `x·Σ(w²·k/e)/(Σw)²`, that of `(Σw)²/Σ(w²·k/e)` electrons a unit.
/// Sixteen equal frames hold sixteen times one's. A frame's `e` are those of a pixel of the
/// product: what one of its own holds, times how many of them the product's covers.
#[derive(Debug, Default)]
pub(crate) struct EffectiveGain {
    slots: ArrayVec<SlotSums, 3>,
}

#[derive(Debug, Clone, Copy)]
struct SlotSums {
    weight: f64,
    /// `Σ(w²·k/e)`; `None` once a frame states no gain.
    variance: Option<f64>,
}

impl SlotSums {
    const EMPTY: Self = Self {
        weight: 0.0,
        variance: Some(0.0),
    };
}

impl EffectiveGain {
    pub(crate) fn add(&mut self, frame: &FrameTerms) {
        if self.slots.is_empty() {
            self.slots = frame.slots.iter().map(|_| SlotSums::EMPTY).collect();
        }
        debug_assert_eq!(self.slots.len(), frame.slots.len());
        for (sums, slot) in self.slots.iter_mut().zip(&frame.slots) {
            let &SlotTerms {
                norm,
                weight,
                noise,
            } = slot;
            let weight = f64::from(weight);
            sums.weight += weight;
            sums.variance = sums
                .variance
                .zip(noise.electrons_per_unit)
                .map(|(sum, electrons)| {
                    let electrons = f64::from(electrons) * frame.pixel_area;
                    sum + weight * weight * f64::from(norm.gain) / electrons
                });
        }
    }

    /// The least of any channel's, so that none reads quieter than it is; `None` before any frame,
    /// and where one states no gain.
    pub(crate) fn electrons_per_unit(&self) -> Option<f64> {
        let slots: Option<ArrayVec<f64, 3>> = self
            .slots
            .iter()
            .map(|sums| Some(sums.weight * sums.weight / sums.variance?))
            .collect();
        slots?.into_iter().reduce(f64::min)
    }
}

impl<'a> FromIterator<&'a FrameTerms> for EffectiveGain {
    fn from_iter<I: IntoIterator<Item = &'a FrameTerms>>(frames: I) -> Self {
        let mut gain = Self::default();
        for frame in frames {
            gain.add(frame);
        }
        gain
    }
}

#[cfg(test)]
mod tests {
    use crate::combine::combined::FrameTerms;
    use crate::combine::effective_gain::EffectiveGain;

    /// Per frame and slot, the weight, the normalization's gain and the electrons a unit.
    fn effective(frames: &[&[(f32, f32, Option<f32>)]]) -> Option<f64> {
        effective_on(1.0, frames)
    }

    /// [`effective`] on pixels that each cover `pixel_area` of the frames'.
    fn effective_on(pixel_area: f64, frames: &[&[(f32, f32, Option<f32>)]]) -> Option<f64> {
        let terms: Vec<FrameTerms> = frames
            .iter()
            .map(|slots| {
                let mut terms = FrameTerms {
                    pixel_area,
                    ..FrameTerms::alike(slots.len())
                };
                for (term, &(weight, gain, electrons)) in terms.slots.iter_mut().zip(*slots) {
                    term.weight = weight;
                    term.norm.gain = gain;
                    term.noise.electrons_per_unit = electrons;
                }
                terms
            })
            .collect();
        terms.iter().collect::<EffectiveGain>().electrons_per_unit()
    }

    /// Four frames of 2 electrons hold 16/(4/2) = 8, whatever the weight they share. Weights of 1
    /// and 3 at 1 electron hold 16/(1 + 9) = 1.6. A frame scaled by 2 holds half the electrons a
    /// unit of the stack: 4/(1 + 2) = 4/3. On pixels a quarter of the frames' the four hold a
    /// quarter, 2. Of two channels the least is stated, and one frame
    /// without a gain leaves none.
    #[test]
    fn the_effective_gain_grows_with_the_frames() {
        for weight in [1.0, 4.0] {
            let frame: &[_] = &[(weight, 1.0, Some(2.0))];
            assert_eq!(effective(&[frame; 4]), Some(8.0), "{weight}");
            assert_eq!(effective_on(0.25, &[frame; 4]), Some(2.0), "{weight}");
        }
        let uneven: [&[_]; 2] = [&[(1.0, 1.0, Some(1.0))], &[(3.0, 1.0, Some(1.0))]];
        assert_eq!(effective(&uneven), Some(1.6));
        let scaled: [&[_]; 2] = [&[(1.0, 1.0, Some(1.0))], &[(1.0, 2.0, Some(1.0))]];
        assert_eq!(effective(&scaled), Some(4.0 / 3.0));
        let channels: [&[_]; 2] = [
            &[(1.0, 1.0, Some(1.0)), (1.0, 1.0, Some(1.0))],
            &[(1.0, 1.0, Some(1.0)), (3.0, 1.0, Some(1.0))],
        ];
        assert_eq!(effective(&channels), Some(1.6));
        let unstated: [&[_]; 2] = [&[(1.0, 1.0, Some(1.0))], &[(1.0, 1.0, None)]];
        assert_eq!(effective(&unstated), None);
        assert_eq!(effective(&[]), None);
    }
}
