//! [`Frexp`]: a mantissa and an exponent, split from each lane.

/// A lane's two parts, the exponent as a float of the lane's type.
#[derive(Debug, Clone, Copy)]
pub struct Frexp<V> {
    pub mantissa: V,
    pub exponent: V,
}
