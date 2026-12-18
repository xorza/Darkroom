//! The JSON Schema of a type as `serde` reads it from JSON, for a tool that tells its caller what
//! to write.
//!
//! With Common's `json-schema-derive` feature, derive with `#[derive(JsonSchema)]` beside
//! `Deserialize`. The derive reads the `serde` attributes and the doc comments the type already
//! carries, and refuses a `serde` attribute it does not know, so a schema never differs from what
//! is parsed without a compile error.
//!
//! ```
//! use common::JsonSchema;
//! use common::json_schema::{RootSchema, Shape};
//!
//! #[derive(Debug, serde::Deserialize, JsonSchema)]
//! struct Find {
//!     /// The text to find.
//!     text: String,
//!     limit: Option<u32>,
//! }
//!
//! let RootSchema { schema, .. } = RootSchema::of::<Find>();
//! let Shape::Object(object) = schema.shape else { panic!("a struct is an object") };
//! assert_eq!(object.properties[0].schema.description, Some("The text to find."));
//! assert!(object.properties[0].required && !object.properties[1].required);
//! ```

mod definitions;
mod root_schema;
mod schema;

use std::num::NonZeroU32;
use std::path::PathBuf;

pub use crate::json_schema::definitions::Definitions;
pub use crate::json_schema::root_schema::RootSchema;
pub use crate::json_schema::schema::{ObjectShape, Property, Schema, Shape};

/// A type with a JSON Schema.
pub trait JsonSchema {
    /// Whether a struct's field of this type may be absent, as `serde` lets an `Option`'s be.
    const OPTIONAL: bool = false;

    /// The type's own schema, the named types it holds added to `defs`.
    fn define(defs: &mut Definitions) -> Schema;

    /// The schema where another type holds this one: its own here, a reference for a derived type.
    fn schema(defs: &mut Definitions) -> Schema {
        Self::define(defs)
    }
}

impl JsonSchema for String {
    fn define(_defs: &mut Definitions) -> Schema {
        Schema::new(Shape::String)
    }
}

impl JsonSchema for PathBuf {
    fn define(_defs: &mut Definitions) -> Schema {
        Schema::new(Shape::String)
    }
}

impl JsonSchema for bool {
    fn define(_defs: &mut Definitions) -> Schema {
        Schema::new(Shape::Boolean)
    }
}

impl JsonSchema for u32 {
    fn define(_defs: &mut Definitions) -> Schema {
        Schema::new(Shape::Integer {
            format: "uint32",
            minimum: 0,
        })
    }
}

impl JsonSchema for NonZeroU32 {
    fn define(_defs: &mut Definitions) -> Schema {
        Schema::new(Shape::Integer {
            format: "uint32",
            minimum: 1,
        })
    }
}

impl JsonSchema for usize {
    fn define(_defs: &mut Definitions) -> Schema {
        Schema::new(Shape::Integer {
            format: "uint",
            minimum: 0,
        })
    }
}

impl JsonSchema for f32 {
    fn define(_defs: &mut Definitions) -> Schema {
        Schema::new(Shape::Number { format: "float" })
    }
}

impl<T: JsonSchema> JsonSchema for Option<T> {
    const OPTIONAL: bool = true;

    fn define(defs: &mut Definitions) -> Schema {
        Schema::new(Shape::Nullable(Box::new(T::schema(defs))))
    }
}

impl<T: JsonSchema> JsonSchema for Box<T> {
    const OPTIONAL: bool = T::OPTIONAL;

    fn define(defs: &mut Definitions) -> Schema {
        T::schema(defs)
    }
}

impl<T: JsonSchema> JsonSchema for Vec<T> {
    fn define(defs: &mut Definitions) -> Schema {
        Schema::new(Shape::Array {
            items: Box::new(T::schema(defs)),
            len: None,
        })
    }
}

impl<T: JsonSchema, const N: usize> JsonSchema for [T; N] {
    fn define(defs: &mut Definitions) -> Schema {
        Schema::new(Shape::Array {
            items: Box::new(T::schema(defs)),
            len: Some(N),
        })
    }
}

#[cfg(test)]
mod tests;
