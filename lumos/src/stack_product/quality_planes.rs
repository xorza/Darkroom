//! Which ancillary planes a combine is asked to produce.

/// Which ancillary per-pixel planes a combine should produce.
///
/// Each plane is a full image-sized allocation, per channel except coverage: a 60 MP RGB stack
/// costs roughly 240 MB per plane per channel. Callers needing only the image can skip them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QualityPlanes {
    pub coverage: bool,
    pub weight: bool,
    /// Per-channel inverse variance of the linear combine. A median has none whatever this says,
    /// so requesting it is an upper bound.
    pub inverse_variance: bool,
    /// Per-channel scatter of the surviving samples, the variance of their weighted mean as the
    /// frames show it. A mean combine and a drizzle make it, not a median.
    pub dispersion: bool,
}

impl QualityPlanes {
    /// Coverage, weight and inverse variance: the science default.
    pub const STANDARD: Self = Self {
        coverage: true,
        weight: true,
        inverse_variance: true,
        dispersion: false,
    };

    /// Every ancillary plane, including the dispersion that checks the inverse variance.
    pub const ALL: Self = Self {
        dispersion: true,
        ..Self::STANDARD
    };

    pub const IMAGE_ONLY: Self = Self {
        coverage: false,
        weight: false,
        inverse_variance: false,
        dispersion: false,
    };

    /// What tells how far the frames of a stack scatter beyond their noise.
    pub(crate) const SCATTER: Self = Self {
        inverse_variance: true,
        dispersion: true,
        ..Self::IMAGE_ONLY
    };

    /// Every plane either asks for.
    pub(crate) const fn union(self, other: Self) -> Self {
        Self {
            coverage: self.coverage || other.coverage,
            weight: self.weight || other.weight,
            inverse_variance: self.inverse_variance || other.inverse_variance,
            dispersion: self.dispersion || other.dispersion,
        }
    }

    /// Image-sized planes a combine keeps resident per output channel: the combined pixels plus
    /// the weight, inverse variance and dispersion asked for.
    const fn resident_planes_per_channel(self) -> usize {
        1 + self.weight as usize + self.inverse_variance as usize + self.dispersion as usize
    }

    /// The bytes a combine's output holds a pixel: these planes for each of `channels`,
    /// `coverage_planes` coverage planes, and a byte for each of `flag_planes`.
    pub(crate) const fn pixel_bytes(
        self,
        channels: usize,
        coverage_planes: usize,
        flag_planes: usize,
    ) -> usize {
        (channels * self.resident_planes_per_channel() + coverage_planes) * size_of::<f32>()
            + flag_planes
    }
}

impl Default for QualityPlanes {
    fn default() -> Self {
        Self::STANDARD
    }
}
