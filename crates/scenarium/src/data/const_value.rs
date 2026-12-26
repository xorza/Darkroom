use std::fmt;
use std::fmt::Display;
use std::fmt::Formatter;
use std::hash::{Hash, Hasher};
use std::{mem, slice};

use serde::{Deserialize, Serialize};

use crate::data::data_type::DataType;

/// A constant an input holds. An input with none holds no constant: no value here spells "not set".
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ConstValue {
    Float(f64),
    Int(i64),
    Bool(bool),
    String(String),
    FsPath(String),
    FsPaths(Vec<String>),
    Enum(String),
}

impl PartialEq for ConstValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Float(left), Self::Float(right)) => left.to_bits() == right.to_bits(),
            (Self::Int(left), Self::Int(right)) => left == right,
            (Self::Bool(left), Self::Bool(right)) => left == right,
            (Self::String(left), Self::String(right)) => left == right,
            (Self::FsPath(left), Self::FsPath(right)) => left == right,
            (Self::FsPaths(left), Self::FsPaths(right)) => left == right,
            (Self::Enum(left), Self::Enum(right)) => left == right,
            _ => false,
        }
    }
}

impl Eq for ConstValue {}

/// A float by its bits, as it compares.
impl Hash for ConstValue {
    fn hash<H: Hasher>(&self, state: &mut H) {
        mem::discriminant(self).hash(state);
        match self {
            Self::Float(value) => value.to_bits().hash(state),
            Self::Int(value) => value.hash(state),
            Self::Bool(value) => value.hash(state),
            Self::String(text) | Self::FsPath(text) | Self::Enum(text) => text.hash(state),
            Self::FsPaths(paths) => paths.hash(state),
        }
    }
}

impl ConstValue {
    /// The scalar coercion class, value side: the three kinds
    /// [`as_f64`](Self::as_f64)/[`as_i64`](Self::as_i64)/[`as_bool`](Self::as_bool) convert
    /// freely between. `DataType::is_numeric_scalar` is the type side.
    pub(crate) const fn is_numeric_scalar(&self) -> bool {
        matches!(self, Self::Float(_) | Self::Int(_) | Self::Bool(_))
    }

    /// This value as a port of `data_type` holds it: a scalar as that scalar kind, by the coercion
    /// a run reads with; anything else, or on a port that is no scalar, as it is. `None` for a
    /// float with no integer on an `Int`.
    pub fn to_kind(&self, data_type: DataType) -> Option<Self> {
        if !self.is_numeric_scalar() {
            return Some(self.clone());
        }
        match data_type {
            DataType::Float => self.as_f64().map(Self::Float),
            DataType::Int => self.as_i64().map(Self::Int),
            DataType::Bool => self.as_bool().map(Self::Bool),
            _ => Some(self.clone()),
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(value) => Some(*value),
            Self::Int(value) => Some(*value as f64),
            Self::Bool(value) => Some(f64::from(u8::from(*value))),
            _ => None,
        }
    }

    /// A float's fraction is cut, 2.7 to 2 and -2.7 to -2; one with no integer, a NaN, an infinity
    /// or one outside `i64`'s range, is `None`.
    pub fn as_i64(&self) -> Option<i64> {
        /// 2⁶³, one past the largest `i64`, exact as a float where `i64::MAX` is not.
        const PAST_MAX: f64 = -(i64::MIN as f64);
        match self {
            Self::Int(value) => Some(*value),
            Self::Float(value) => (-PAST_MAX..PAST_MAX)
                .contains(value)
                .then_some(*value as i64),
            Self::Bool(value) => Some(i64::from(*value)),
            _ => None,
        }
    }

    /// Scalar truthiness: any nonzero value reads as `true`, per the coercion class on
    /// `DataType::compatible_with`.
    ///
    /// The float arm compares against zero exactly: a tolerance would be a second, narrower
    /// definition of zero that reads small-but-real magnitudes (`f64::MIN_POSITIVE`, a converged
    /// residual) as `false`. NaN is not zero, so it reads as `true`.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            Self::Int(value) => Some(*value != 0),
            Self::Float(value) => Some(*value != 0.0),
            _ => None,
        }
    }

    pub fn as_string(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_enum(&self) -> Option<&str> {
        match self {
            Self::Enum(variant) => Some(variant),
            _ => None,
        }
    }

    pub fn as_fs_path(&self) -> Option<&str> {
        match self {
            Self::FsPath(path) => Some(path),
            _ => None,
        }
    }

    /// The paths this value names; a single path answers as a one-element slice.
    pub fn as_fs_paths(&self) -> Option<&[String]> {
        match self {
            Self::FsPath(path) => Some(slice::from_ref(path)),
            Self::FsPaths(paths) => Some(paths),
            _ => None,
        }
    }

    /// [`Self::as_fs_paths`], to rewrite.
    pub fn as_fs_paths_mut(&mut self) -> Option<&mut [String]> {
        match self {
            Self::FsPath(path) => Some(slice::from_mut(path)),
            Self::FsPaths(paths) => Some(paths),
            _ => None,
        }
    }
}

/// The literal's canonical text: unquoted and full-precision, the form an editor shows and parses
/// back, so no rounding shows a nonzero value as zero.
impl Display for ConstValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Float(value) => write!(f, "{value}"),
            Self::Int(value) => write!(f, "{value}"),
            Self::Bool(value) => write!(f, "{value}"),
            Self::String(value) | Self::FsPath(value) | Self::Enum(value) => f.write_str(value),
            Self::FsPaths(paths) => {
                if let Some((first, rest)) = paths.split_first() {
                    f.write_str(first)?;
                    for path in rest {
                        write!(f, "\n{path}")?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl From<i64> for ConstValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<i32> for ConstValue {
    fn from(value: i32) -> Self {
        Self::Int(i64::from(value))
    }
}

impl From<f32> for ConstValue {
    fn from(value: f32) -> Self {
        Self::Float(f64::from(value))
    }
}

impl From<f64> for ConstValue {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<&str> for ConstValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_string())
    }
}

impl From<String> for ConstValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<bool> for ConstValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coercions_cover_numeric_and_named_values() {
        assert_eq!(ConstValue::Int(3).as_f64(), Some(3.0));
        assert_eq!(ConstValue::Bool(true).as_f64(), Some(1.0));
        let min = i64::MIN as f64;
        for (value, integer) in [
            (2.7, Some(2)),
            (-2.7, Some(-2)),
            (min, Some(i64::MIN)),
            // The largest float under 2⁶³, 1024 below it.
            (-min.next_up(), Some(9_223_372_036_854_774_784)),
            (-min, None),
            (min.next_down(), None),
            (-1e300, None),
            (f64::NAN, None),
            (f64::INFINITY, None),
            (f64::NEG_INFINITY, None),
        ] {
            assert_eq!(ConstValue::Float(value).as_i64(), integer, "{value:?}");
        }
        assert_eq!(ConstValue::Float(0.0).as_bool(), Some(false));
        assert_eq!(ConstValue::Float(-0.0).as_bool(), Some(false));
        assert_eq!(ConstValue::Float(0.5).as_bool(), Some(true));
        // Any nonzero reads as true, however small.
        for tiny in [f64::MIN_POSITIVE, f64::EPSILON, -f64::EPSILON, 1e-300] {
            assert_eq!(
                ConstValue::Float(tiny).as_bool(),
                Some(true),
                "nonzero float {tiny:e} must read as true",
            );
        }
        assert_eq!(ConstValue::Float(f64::NAN).as_bool(), Some(true));
        assert_eq!(ConstValue::String("x".into()).as_f64(), None);
        assert_eq!(ConstValue::String("hi".into()).as_string(), Some("hi"));
        assert_eq!(ConstValue::Enum("Add".into()).as_enum(), Some("Add"));
        // `as_fs_paths` spans both variants; `as_fs_path` stays exact about which it was handed.
        let one_path = ConstValue::FsPath("x".into());
        assert_eq!(one_path.as_fs_path(), Some("x"));
        assert_eq!(
            one_path.as_fs_paths(),
            Some(["x".to_string()].as_slice()),
            "a single path answers as a one-element selection"
        );
        let paths = ConstValue::FsPaths(vec!["x".into(), "y".into()]);
        assert_eq!(paths.as_fs_path(), None);
        assert_eq!(
            paths.as_fs_paths(),
            Some(["x".to_string(), "y".to_string()].as_slice())
        );
        assert_eq!(ConstValue::Int(7).as_fs_paths(), None);
    }

    /// A scalar takes the kind of a scalar port as a run reads it; nothing else changes.
    #[test]
    fn a_scalar_takes_the_kind_of_its_port() {
        use ConstValue::{Bool, Float, Int};

        let text = ConstValue::from("a");
        for (value, data_type, expected) in [
            (Int(3), DataType::Float, Some(Float(3.0))),
            (Bool(true), DataType::Float, Some(Float(1.0))),
            (Bool(true), DataType::Int, Some(Int(1))),
            (Float(3.0), DataType::Int, Some(Int(3))),
            (Float(2.7), DataType::Int, Some(Int(2))),
            (Float(f64::NAN), DataType::Int, None),
            (Int(2), DataType::Bool, Some(Bool(true))),
            (Float(2.0), DataType::Float, Some(Float(2.0))),
            (Int(3), DataType::Any, Some(Int(3))),
            (Int(3), DataType::String, Some(Int(3))),
            (text.clone(), DataType::String, Some(text.clone())),
            (text.clone(), DataType::Float, Some(text)),
        ] {
            assert_eq!(
                value.to_kind(data_type),
                expected,
                "{value:?} on {data_type:?}"
            );
        }
    }

    #[test]
    fn a_file_spells_no_unset_constant() {
        assert_eq!(
            ron::from_str::<ConstValue>("Int(1)").unwrap(),
            ConstValue::Int(1)
        );
        assert!(ron::from_str::<ConstValue>("Null").is_err());
    }

    #[test]
    fn a_literal_prints_its_canonical_text() {
        for (value, text) in [
            (ConstValue::Float(1.5), "1.5"),
            (ConstValue::Int(-7), "-7"),
            (ConstValue::Bool(true), "true"),
            (ConstValue::String("hi".into()), "hi"),
            (ConstValue::Enum("linear".into()), "linear"),
            (ConstValue::FsPath("a.fit".into()), "a.fit"),
            (
                ConstValue::FsPaths(vec!["a.fit".into(), "b.fit".into()]),
                "a.fit\nb.fit",
            ),
            (ConstValue::FsPaths(Vec::new()), ""),
        ] {
            assert_eq!(value.to_string(), text, "{value:?}");
        }
    }
}
