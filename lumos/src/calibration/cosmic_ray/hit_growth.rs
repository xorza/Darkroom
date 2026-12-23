//! [`HitGrowth`]: a hit's mask grown onto its fainter wings.

use glam::USizeVec2;

use crate::calibration::cosmic_ray::lattice::Lattice;

/// The two rings astroscrappy grows a hit by: the 3×3 box about it, where the significance passes
/// `inner`, then the box about each of those, where it passes `outer`. The growth takes no contrast
/// test, as a hit's wings carry its light and not a star's.
#[derive(Debug, Clone, Copy)]
pub(super) struct HitGrowth {
    pub(super) lattice: Lattice,
    pub(super) inner: f32,
    pub(super) outer: f32,
}

impl HitGrowth {
    /// Every pixel `hit` grows into, itself among them, to `visit`, one that several reach more
    /// than once. `significance` is `None` at a pixel no growth may take.
    pub(super) fn of(
        self,
        hit: USizeVec2,
        mut significance: impl FnMut(USizeVec2) -> Option<f32>,
        mut visit: impl FnMut(USizeVec2),
    ) {
        let mut passes =
            |at: USizeVec2, bound: f32| significance(at).is_some_and(|value| value > bound);
        for inner in self.lattice.box_about(hit, 1) {
            if !passes(inner, self.inner) {
                continue;
            }
            for outer in self.lattice.box_about(inner, 1) {
                if passes(outer, self.outer) {
                    visit(outer);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use common::USize2;
    use glam::USizeVec2;

    use crate::calibration::cosmic_ray::hit_growth::HitGrowth;
    use crate::calibration::cosmic_ray::lattice::Lattice;

    /// Row 1 of an 8 × 3 plane holds the hit P at x = 2, S' 10, A at x = 3 of 6, and B and C at x = 4
    /// and 5 of 2 each; E at x = 0 has 6 and D, below P, 2. Under bounds of 5 and 1.5 A is in P's box
    /// and joins the first ring; B is in A's box and D in P's, and join the second; C is in the box
    /// of no first-ring pixel, and E beside none. A pixel kept out joins neither ring and carries
    /// none on: without A, B is out of reach. On a mosaic's grid the same figures two pixels apart
    /// grow the same, and those beside the hit, of another color, do not.
    #[test]
    fn a_hit_grows_in_astroscrappys_two_rings() {
        let figures = [
            ((2, 1), 10.0),
            ((3, 1), 6.0),
            ((4, 1), 2.0),
            ((5, 1), 2.0),
            ((0, 1), 6.0),
            ((2, 2), 2.0),
        ];
        let grown = |step: usize, kept_out: Option<(usize, usize)>| {
            let growth = HitGrowth {
                lattice: Lattice {
                    size: USize2::new(8 * step, 3 * step),
                    step,
                },
                inner: 5.0,
                outer: 1.5,
            };
            let mut taken = Vec::new();
            growth.of(
                USizeVec2::new(2 * step, step),
                |at| {
                    assert_eq!((at.x % step, at.y % step), (0, 0), "of the hit's color");
                    let at = (at.x / step, at.y / step);
                    let figure = figures.iter().find(|&&(pos, _)| pos == at);
                    (Some(at) != kept_out).then_some(figure.map_or(0.0, |&(_, value)| value))
                },
                |at| taken.push((at.y / step, at.x / step)),
            );
            taken.sort_unstable();
            taken.dedup();
            taken
        };
        for step in [1, 2] {
            assert_eq!(grown(step, None), [(1, 2), (1, 3), (1, 4), (2, 2)]);
            assert_eq!(grown(step, Some((3, 1))), [(1, 2), (2, 2)]);
        }
    }
}
