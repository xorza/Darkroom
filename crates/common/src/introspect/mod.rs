//! Generic struct introspection.
//!
//! Describe a struct's fields (name, label, help, [`FieldKind`], [`FieldSpan`], default) and
//! rebuild it from neutral [`FieldValue`]s, coupled to no GUI toolkit or value model: a consumer
//! maps [`FieldDesc`] to its own widgets and reads edited values back as `FieldValue`s. A field is
//! a number, a `bool` or an enum.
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

#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    Enum(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Int,
    Float,
    Bool,
    Enum {
        /// Stable UUID identity, independent of Rust and display names.
        type_id: &'static str,
        display_name: &'static str,
        variants: &'static [&'static str],
        /// The variants' labels for a person, one per variant.
        labels: &'static [&'static str],
    },
}

/// The closed ends a number of a field lies between; no `max` leaves the upper end open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldSpan {
    Int { min: i64, max: Option<i64> },
    Float { min: f64, max: Option<f64> },
}

/// A numeric field value that cannot be represented by its declared Rust type, `target`.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum IntrospectError {
    #[error("field `{field}` value {value} cannot be represented as {target}")]
    Integer {
        field: &'static str,
        value: i64,
        target: &'static str,
    },
    #[error("field `{field}` value {value} cannot be represented as {target}")]
    Float {
        field: &'static str,
        value: f64,
        target: &'static str,
    },
}

#[doc(hidden)]
pub trait IntrospectFloat: Copy {
    fn into_field_value(self) -> f64;
    fn from_field_value(field: &'static str, value: f64) -> Result<Self, IntrospectError>;
}

impl IntrospectFloat for f32 {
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
                target: "f32",
            })
        }
    }
}

impl IntrospectFloat for f64 {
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
}

/// Derive `Introspect` with a stable `#[config(type_id = "…")]` UUID. Saved documents and wire data
/// depend on [`Self::TYPE_ID`]. An optional `name` overrides the display name inferred from the
/// type (`LocalContrast` → `Local Contrast`).
pub trait Introspect: Default {
    const TYPE_ID: &'static str;
    const DISPLAY_NAME: &'static str;

    fn fields() -> Vec<FieldDesc>;
    /// Rebuild from per-field values in declaration order. A number outside its field's type is an
    /// error; every other value a caller hands over is one its input admitted.
    ///
    /// # Panics
    /// Unless `values` holds one value of its kind for each field, in field order.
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
