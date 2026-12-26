//! [`RefusedValue`]: what an input held that its func refuses.

use std::fmt;

/// What an input held that its func refuses, as a person reads it. No struct converts into it, so
/// its Rust form reaches no message.
#[derive(Clone, Debug, PartialEq)]
pub enum RefusedValue {
    Float(f64),
    Int(i64),
    Text(String),
}

impl From<f64> for RefusedValue {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<i64> for RefusedValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<String> for RefusedValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

/// A float in its `Debug` form, the shorter one for a value of many digits: `1e300`, and `0.0`.
impl fmt::Display for RefusedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Float(value) => write!(f, "{value:?}"),
            Self::Int(value) => write!(f, "{value}"),
            Self::Text(value) => f.write_str(value),
        }
    }
}
