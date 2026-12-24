//! Generic struct introspection.
//!
//! Describe a struct's fields (name, label, help, [`FieldKind`], [`FieldSpan`], default, required)
//! and rebuild it from neutral [`FieldValue`]s, coupled to no GUI toolkit or value model: a consumer maps
//! [`FieldDesc`] to its own widgets and reads edited values back as `FieldValue`s.
//!
//! With Common's `introspect-derive` feature, derive with `#[derive(Introspect)]`. Enum-typed
//! fields implement [`IntrospectEnum`] (variant list and string round-trip), derived with
//! `#[derive(IntrospectEnum)]`; both derives take a stable `#[config(type_id = "…")]` UUID. A
//! field states its `help`, not its doc comment, whose links and code names a person at a node
//! would read as written, and a number may state its closed ends, `min` and `max`. A type
//! describes itself from its own definition and a `Default`, so the crate that owns a config type
//! makes it introspectable, with no mirror type in a consumer to keep in step.
//!
//! ```
//! use common::{FieldSpan, FieldValue, Introspect};
//!
//! #[derive(Debug, Default, Introspect)]
//! #[config(type_id = "93915123-fe82-4a79-9d1e-82311ad263bd")]
//! struct Knobs {
//!     #[config(help = "Side of a tile in pixels.", min = 0)]
//!     tile_size: usize,
//!     #[config(label = "σ", help = "Width of the filter.")]
//!     sigma: f32,
//! }
//!
//! let fields = Knobs::fields();
//! assert_eq!(fields[0].name, "tile_size");
//! assert_eq!(fields[0].span, Some(FieldSpan::Int { min: 0, max: None }));
//! assert_eq!(fields[1].label, "σ");
//! // A checked, typed rebuild from per-field values, here each field's default.
//! let values: Vec<FieldValue> = fields.iter().map(|field| field.default.clone()).collect();
//! let knobs = Knobs::from_fields(&values)?;
//! assert_eq!(knobs.tile_size, 0);
//! # Ok::<(), common::IntrospectError>(())
//! ```

use std::fmt;
use std::fmt::Display;
use std::fmt::Formatter;
use std::num::TryFromIntError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegerKind {
    I8,
    I16,
    I32,
    I64,
    I128,
    Isize,
    U8,
    U16,
    U32,
    U64,
    U128,
    Usize,
}

impl Display for IntegerKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.type_name())
    }
}

impl IntegerKind {
    const fn type_name(self) -> &'static str {
        match self {
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::I128 => "i128",
            Self::Isize => "isize",
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U32 => "u32",
            Self::U64 => "u64",
            Self::U128 => "u128",
            Self::Usize => "usize",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatKind {
    F32,
    F64,
}

impl Display for FloatKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.type_name())
    }
}

impl FloatKind {
    const fn type_name(self) -> &'static str {
        match self {
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegerValue {
    Signed(i128),
    Unsigned(u128),
}

impl Display for IntegerValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Signed(value) => value.fmt(f),
            Self::Unsigned(value) => value.fmt(f),
        }
    }
}

macro_rules! impl_integer_value {
    (signed: $($ty:ty),+ $(,)?) => {
        $(
            impl From<$ty> for IntegerValue {
                fn from(value: $ty) -> Self {
                    Self::Signed(i128::try_from(value).expect("i128 holds every signed primitive"))
                }
            }

            impl TryFrom<IntegerValue> for $ty {
                type Error = TryFromIntError;

                fn try_from(value: IntegerValue) -> Result<Self, Self::Error> {
                    Ok(match value {
                        IntegerValue::Signed(value) => Self::try_from(value)?,
                        IntegerValue::Unsigned(value) => Self::try_from(value)?,
                    })
                }
            }
        )+
    };
    (unsigned: $($ty:ty),+ $(,)?) => {
        $(
            impl From<$ty> for IntegerValue {
                fn from(value: $ty) -> Self {
                    Self::Unsigned(u128::try_from(value).expect("u128 holds every unsigned primitive"))
                }
            }

            impl TryFrom<IntegerValue> for $ty {
                type Error = TryFromIntError;

                fn try_from(value: IntegerValue) -> Result<Self, Self::Error> {
                    Ok(match value {
                        IntegerValue::Signed(value) => Self::try_from(value)?,
                        IntegerValue::Unsigned(value) => Self::try_from(value)?,
                    })
                }
            }
        )+
    };
}

impl_integer_value!(signed: i8, i16, i32, i64, i128, isize);
impl_integer_value!(unsigned: u8, u16, u32, u64, u128, usize);

#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    Int(IntegerValue),
    Float(f64),
    Bool(bool),
    Str(String),
    Enum(String),
    Null,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldKind {
    Int(IntegerKind),
    Float(FloatKind),
    Bool,
    Str,
    Enum {
        /// Stable UUID identity, independent of Rust and display names.
        type_id: &'static str,
        display_name: &'static str,
        variants: &'static [&'static str],
        /// The variants' labels for a person, one per variant.
        labels: &'static [&'static str],
    },
    /// An optional field of the inner kind (not required).
    Option(&'static Self),
}

/// The closed ends a number of a field lies between; no `max` leaves the upper end open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldSpan {
    Int { min: i64, max: Option<i64> },
    Float { min: f64, max: Option<f64> },
}

/// A numeric field value that cannot be represented by its declared Rust type.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum IntrospectError {
    #[error("field `{field}` value {value} cannot be represented as {target}")]
    Integer {
        field: &'static str,
        value: IntegerValue,
        target: IntegerKind,
    },
    #[error("field `{field}` value {value} cannot be represented as {target}")]
    Float {
        field: &'static str,
        value: f64,
        target: FloatKind,
    },
}

#[doc(hidden)]
pub trait IntrospectInteger:
    Copy + Into<IntegerValue> + TryFrom<IntegerValue, Error = TryFromIntError>
{
    const KIND: IntegerKind;

    fn from_field_value(field: &'static str, value: IntegerValue) -> Result<Self, IntrospectError> {
        Self::try_from(value).map_err(|_| IntrospectError::Integer {
            field,
            value,
            target: Self::KIND,
        })
    }
}

macro_rules! impl_introspect_integer {
    ($($ty:ty => $kind:ident),+ $(,)?) => {
        $(
            impl IntrospectInteger for $ty {
                const KIND: IntegerKind = IntegerKind::$kind;
            }
        )+
    };
}

impl_introspect_integer!(
    i8 => I8,
    i16 => I16,
    i32 => I32,
    i64 => I64,
    i128 => I128,
    isize => Isize,
    u8 => U8,
    u16 => U16,
    u32 => U32,
    u64 => U64,
    u128 => U128,
    usize => Usize,
);

#[doc(hidden)]
pub trait IntrospectFloat: Copy {
    const KIND: FloatKind;

    fn into_field_value(self) -> f64;
    fn from_field_value(field: &'static str, value: f64) -> Result<Self, IntrospectError>;
}

impl IntrospectFloat for f32 {
    const KIND: FloatKind = FloatKind::F32;

    fn into_field_value(self) -> f64 {
        f64::from(self)
    }

    fn from_field_value(field: &'static str, value: f64) -> Result<Self, IntrospectError> {
        if value.is_finite() && value >= f64::from(Self::MIN) && value <= f64::from(Self::MAX) {
            Ok(value as Self)
        } else {
            Err(IntrospectError::Float {
                field,
                value,
                target: Self::KIND,
            })
        }
    }
}

impl IntrospectFloat for f64 {
    const KIND: FloatKind = FloatKind::F64;

    fn into_field_value(self) -> f64 {
        self
    }

    fn from_field_value(_field: &'static str, value: f64) -> Result<Self, IntrospectError> {
        Ok(value)
    }
}

#[derive(Clone, Debug)]
pub struct FieldDesc {
    pub name: &'static str,
    /// Human label (`#[config(label = "...")]` or the name title-cased).
    pub label: &'static str,
    /// What the field does, for the person who sets it.
    pub help: &'static str,
    pub kind: FieldKind,
    /// The ends of a number the type alone does not state.
    pub span: Option<FieldSpan>,
    pub default: FieldValue,
    pub required: bool,
}

/// Derive `Introspect` with a stable `#[config(type_id = "…")]` UUID. Saved documents and wire data
/// depend on [`Self::TYPE_ID`]. An optional `name` overrides the display name inferred from the
/// type (`LocalContrast` → `Local Contrast`).
pub trait Introspect: Default {
    const TYPE_ID: &'static str;
    const DISPLAY_NAME: &'static str;

    fn fields() -> Vec<FieldDesc>;
    /// Rebuild from per-field values in declaration order. A missing or mismatched value falls
    /// back to the field's `Default`; a numeric value outside its field type is an error.
    fn from_fields(values: &[FieldValue]) -> Result<Self, IntrospectError>;
}

/// Derive `IntrospectEnum` for fieldless enums with `#[config(type_id = "…")]` and an optional
/// display `name`. The derive supplies `snake_case` variant strings. Both the strings and
/// [`Self::TYPE_ID`] must stay stable on disk and on the wire.
pub trait IntrospectEnum: Sized + 'static {
    const TYPE_ID: &'static str;
    const DISPLAY_NAME: &'static str;
    /// Every variant, in declaration order.
    const ALL: &'static [Self];
    /// Every variant's string, in declaration order.
    const VARIANTS: &'static [&'static str];
    /// Every variant's label for a person, in declaration order: display only, never stored.
    const LABELS: &'static [&'static str];

    fn to_variant(&self) -> &'static str;
    fn from_variant(name: &str) -> Option<Self>;
}

#[cfg(test)]
mod tests;
