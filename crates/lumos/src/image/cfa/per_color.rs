//! [`PerColor`]: one value for each color of a sensor's filter.

use std::array;
use std::slice;

use crate::image::cfa::cfa_color::CfaColor;
use crate::image::cfa::cfa_type::CfaType;

/// A value of each color of a sensor's filter: a mono sensor's one, or a mosaic's three, red, green
/// and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerColor<T> {
    Mono(T),
    Mosaic([T; 3]),
}

impl<T> PerColor<T> {
    /// The value `of` gives each color slot of `cfa`, as [`CfaType::slot_at`] numbers them.
    pub(crate) fn from_fn(cfa: &CfaType, mut of: impl FnMut(usize) -> T) -> Self {
        match cfa {
            CfaType::Mono => Self::Mono(of(0)),
            CfaType::Mosaic(_) => Self::Mosaic(array::from_fn(of)),
        }
    }

    pub const fn of(&self, color: CfaColor) -> Option<&T> {
        match self {
            Self::Mono(_) => None,
            Self::Mosaic(colors) => Some(&colors[color.idx()]),
        }
    }

    /// The values by color slot.
    pub const fn as_slice(&self) -> &[T] {
        match self {
            Self::Mono(value) => slice::from_ref(value),
            Self::Mosaic(colors) => colors,
        }
    }

    /// The value in color `slot`.
    pub(crate) const fn slot_mut(&mut self, slot: usize) -> &mut T {
        match self {
            Self::Mono(value) => value,
            Self::Mosaic(colors) => &mut colors[slot],
        }
    }
}

impl PerColor<f32> {
    /// Each color's mean over `values`, all of one filter; `None` for none.
    pub(crate) fn mean(values: &[Self]) -> Option<Self> {
        let mean = |slot: usize| {
            let sum: f64 = values
                .iter()
                .map(|value| f64::from(value.as_slice()[slot]))
                .sum();
            (sum / values.len() as f64) as f32
        };
        Some(match values.first()? {
            Self::Mono(_) => Self::Mono(mean(0)),
            Self::Mosaic(_) => Self::Mosaic(array::from_fn(mean)),
        })
    }
}
