//! Radial lens distortion for SIP tests: a grid of reference points, and where a lens with barrel
//! (`k > 0`) or pincushion (`k < 0`) distortion and a linear transform puts each of them.

use glam::DVec2;

use crate::registration::transform::Transform;

/// `p ↦ T(p + d·k·|d|² + d·k4·|d|⁴)` with `d = p − centre`. An order-3 SIP holds the `k` term
/// exactly; the `k4` term needs order 5.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RadialField {
    pub(crate) centre: DVec2,
    pub(crate) k: f64,
    pub(crate) k4: f64,
    pub(crate) transform: Transform,
}

/// The reference points a test samples a [`RadialField`] at: `start, start + step, …, extent` on
/// each axis.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Grid {
    pub(crate) start: usize,
    pub(crate) step: usize,
    pub(crate) extent: usize,
}

impl Grid {
    /// Every 100 px over `[0, 1000]²`.
    pub(crate) const DEFAULT: Self = Self {
        start: 0,
        step: 100,
        extent: 1000,
    };
}

/// A field's reference grid and the targets it maps them to, paired by index.
#[derive(Debug, Clone)]
pub(crate) struct RadialPairs {
    pub(crate) reference: Vec<DVec2>,
    pub(crate) target: Vec<DVec2>,
}

impl RadialField {
    /// The cubic field `d·k·|d|²` about `centre` alone.
    pub(crate) const fn new(centre: DVec2, k: f64) -> Self {
        Self {
            centre,
            k,
            k4: 0.0,
            transform: Transform::identity(),
        }
    }

    pub(crate) fn displacement(&self, p: DVec2) -> DVec2 {
        let d = p - self.centre;
        let r2 = d.length_squared();
        d * (self.k * r2 + self.k4 * r2 * r2)
    }

    pub(crate) fn image(&self, p: DVec2) -> DVec2 {
        self.transform.apply(p + self.displacement(p))
    }

    pub(crate) fn pairs(&self, grid: Grid) -> RadialPairs {
        let mut reference = Vec::new();
        for y in (grid.start..=grid.extent).step_by(grid.step) {
            for x in (grid.start..=grid.extent).step_by(grid.step) {
                reference.push(DVec2::new(x as f64, y as f64));
            }
        }
        let target = reference.iter().map(|&p| self.image(p)).collect();
        RadialPairs { reference, target }
    }
}

#[cfg(test)]
mod test_internals {
    use glam::DVec2;

    use crate::internals::synthetic::distortion::RadialField;
    use crate::registration::distortion::sip::SipPolynomial;
    use crate::registration::distortion::sip::sip_order::SipOrder;

    impl RadialField {
        /// The cubic field as the correction it is, `k·u·(u² + v²)` and `k·v·(u² + v²)`.
        pub(crate) fn correction(&self) -> SipPolynomial {
            assert_eq!(self.k4, 0.0, "order 3 holds the cubic term alone");
            let (along_x, along_y) = (DVec2::new(self.k, 0.0), DVec2::new(0.0, self.k));
            SipPolynomial::of_terms(
                self.centre,
                SipOrder::Three,
                &[
                    ((3, 0), along_x),
                    ((1, 2), along_x),
                    ((2, 1), along_y),
                    ((0, 3), along_y),
                ],
            )
        }
    }
}
