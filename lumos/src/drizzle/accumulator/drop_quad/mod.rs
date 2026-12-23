//! [`DropQuad`]: one input pixel's drop as the quadrilateral it maps to, and the area it shares
//! with an output pixel, exactly: the square kernel's polygon clipping, ported from `STScI`'s
//! `cdrizzlebox.c` (`boxer` and `sgarea`).

use glam::DVec2;

#[derive(Debug, Clone, Copy)]
pub(super) struct DropQuad {
    /// The shrunken drop's corners in output coordinates, wound counterclockwise: BL, BR, TR, TL.
    pub(super) corners: [DVec2; 4],
    /// 1 ÷ |signed area of `corners`|, so the drop's shares sum to 1.
    pub(super) density: f64,
}

impl DropQuad {
    pub(super) fn centre(&self) -> DVec2 {
        let [a, b, c, d] = self.corners;
        (a + b + c + d) * 0.25
    }

    /// The area the drop shares with the output pixel whose lower-left corner is `corner`.
    /// Output pixels are integer-centred (pixel `o` spans `[o - 0.5, o + 0.5]`, as at `STScI`), so
    /// a caller passes `o - 0.5`. Port of `boxer()`.
    #[inline]
    pub(super) fn overlap(&self, corner: DVec2) -> f64 {
        let shifted = self.corners.map(|vertex| vertex - corner);
        let mut sum = 0.0;
        for i in 0..4 {
            sum += sgarea(shifted[i], shifted[(i + 1) & 3]);
        }
        sum.abs()
    }
}

const SGAREA_DX_MIN: f64 = 1e-14;

/// The signed area between the segment `from → to` and the x-axis, clipped to the unit square
/// `[0,1]×[0,1]`, by Green's theorem. Port of `STScI` `sgarea()` from cdrizzlebox.c.
///
/// Left-to-right is positive. Summed over the 4 edges of a counterclockwise convex quadrilateral,
/// it gives the overlap area between the quadrilateral and the unit square.
///
/// The body works in components rather than vectors on purpose: Green's theorem integrates along
/// x with y as the integrand, so the axes have different jobs. Only the endpoint difference and
/// the cross product `det` are vectors.
#[inline]
fn sgarea(from: DVec2, to: DVec2) -> f64 {
    let delta = to - from;
    let (dx, dy) = (delta.x, delta.y);

    if dx.abs() < SGAREA_DX_MIN {
        return 0.0;
    }

    let (sgn_dx, xlo, xhi) = if dx < 0.0 {
        (-1.0, to.x, from.x)
    } else {
        (1.0, from.x, to.x)
    };

    if xlo >= 1.0 || xhi <= 0.0 {
        return 0.0;
    }

    let xlo = xlo.max(0.0);
    let xhi = xhi.min(1.0);

    let slope = dy / dx;
    let ylo = from.y + slope * (xlo - from.x);
    let yhi = from.y + slope * (xhi - from.x);

    if ylo <= 0.0 && yhi <= 0.0 {
        return 0.0;
    }

    if ylo >= 1.0 && yhi >= 1.0 {
        return sgn_dx * (xhi - xlo);
    }

    let det = from.perp_dot(to);

    let (xlo, ylo) = if ylo < 0.0 {
        (det / dy, 0.0)
    } else {
        (xlo, ylo)
    };
    let (xhi, yhi) = if yhi < 0.0 {
        (det / dy, 0.0)
    } else {
        (xhi, yhi)
    };

    if ylo <= 1.0 {
        if yhi <= 1.0 {
            return sgn_dx * 0.5 * (xhi - xlo) * (yhi + ylo);
        }
        let xtop = (dx + det) / dy;
        return sgn_dx * (0.5 * (xtop - xlo) * (1.0 + ylo) + xhi - xtop);
    }

    let xtop = (dx + det) / dy;
    sgn_dx * (0.5 * (xhi - xtop) * (1.0 + yhi) + xtop - xlo)
}

#[cfg(test)]
mod tests;
