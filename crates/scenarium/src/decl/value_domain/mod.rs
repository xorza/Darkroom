//! [`ValueDomain`]: the constants an input admits, past what its type holds.
//!
//! - **The domain holds a span alone, and the names a constant may be are its type's**: an enum's
//!   variants, a custom type's picks. A port exposed on an interface copies its declaration into a
//!   document, so a list of picks in the domain went stale there once the func's changed, and
//!   admitted a pick the func no longer had. The const gate
//!   ([`InputDecl::accepts_const`](crate::InputDecl::accepts_const)) holds both, a span to the
//!   number a func reads off the constant. As Blender's properties carry their limits
//!   ([bpy.props](https://docs.blender.org/api/current/bpy.props.html)). Refused: the range in a
//!   port's description, which no gate read; a span the editor alone knows, which let a file hold
//!   what the field could not show; soft limits beside hard ones, a step and a unit, until a func
//!   needs one.
//! - **A wire delivers any number.** The domain holds a constant; a func copes with a computed
//!   value as it did, as Blender's limits bound the field and not the socket.

pub(crate) mod float_span;
pub(crate) mod int_span;
pub(crate) mod span_error;

use serde::{Deserialize, Serialize};

use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::decl::value_domain::float_span::FloatSpan;
use crate::decl::value_domain::int_span::IntSpan;

/// The constants an input admits, past what its type holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueDomain {
    /// Whatever the type holds.
    #[default]
    Any,
    /// An integer inside a span.
    Int(IntSpan),
    Float(FloatSpan),
}

impl ValueDomain {
    /// The constant an input of this domain starts with where its declaration states none: `zero`,
    /// its type's own, for `Any`, and the number of a span nearest to 0.
    pub(crate) fn start(&self, zero: Option<ConstValue>) -> Option<ConstValue> {
        match self {
            Self::Any => zero,
            Self::Int(span) => Some(ConstValue::Int(span.clamp(0))),
            Self::Float(span) => Some(ConstValue::Float(span.clamp(0.0))),
        }
    }

    /// Whether the domain admits `value`: a span a number it holds, read as a func reads it, and
    /// any value that is no number, which the type judges.
    pub(crate) fn admits(&self, value: &ConstValue) -> bool {
        match self {
            Self::Any => true,
            Self::Int(span) => value.as_i64().is_none_or(|number| span.contains(number)),
            Self::Float(span) => value.as_f64().is_none_or(|number| span.contains(number)),
        }
    }

    /// Whether the domain can sit on an input of `data_type`: a span on the number type of its
    /// kind, `Any` on every type.
    pub(crate) const fn fits(&self, data_type: DataType) -> bool {
        match self {
            Self::Any => true,
            Self::Int(_) => matches!(data_type, DataType::Int),
            Self::Float(_) => matches!(data_type, DataType::Float),
        }
    }
}

#[cfg(test)]
mod tests;
