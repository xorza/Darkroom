//! [`Schema`]: what a value may be, and its JSON form.

use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};

/// What a value may be, and what it is for.
#[derive(Debug, Clone, PartialEq)]
pub struct Schema {
    pub shape: Shape,
    /// The doc comment, its lines kept.
    pub description: Option<&'static str>,
}

/// The values a [`Schema`] takes.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    String,
    Boolean,
    /// A whole number from `minimum`, of the width `format` names.
    Integer {
        format: &'static str,
        minimum: u64,
    },
    Number {
        format: &'static str,
    },
    /// An array of `len` items, or of any number.
    Array {
        items: Box<Schema>,
        len: Option<usize>,
    },
    Object(ObjectShape),
    /// One string of a fixed set.
    Names(Vec<&'static str>),
    /// One string alone.
    Name(&'static str),
    OneOf(Vec<Schema>),
    /// `null`, or a value of the schema.
    Nullable(Box<Schema>),
    /// A type of the document's [`Definitions`](crate::json_schema::Definitions).
    Reference(&'static str),
}

/// An object of named properties.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectShape {
    pub properties: Vec<Property>,
    /// Whether a property that is not listed is refused; `serde` skips one unless told.
    pub closed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Property {
    pub name: &'static str,
    pub schema: Schema,
    pub required: bool,
}

impl Schema {
    pub const fn new(shape: Shape) -> Self {
        Self {
            shape,
            description: None,
        }
    }

    /// This schema with `description`, or with the one it has for `None`.
    #[must_use]
    pub fn described(self, description: Option<&'static str>) -> Self {
        Self {
            description: description.or(self.description),
            ..self
        }
    }

    /// An enum in serde's external tagging: a variant with no data and no doc is one of `names`,
    /// and each of `others` a schema of its own.
    pub fn variants(names: Vec<&'static str>, others: Vec<Self>) -> Self {
        if others.is_empty() {
            return Self::new(Shape::Names(names));
        }
        let named = (!names.is_empty()).then(|| Self::new(Shape::Names(names)));
        Self::new(Shape::OneOf(named.into_iter().chain(others).collect()))
    }

    /// A variant `name` that holds `data`: an object of that one property.
    pub fn tagged(name: &'static str, data: Self) -> Self {
        Self::new(Shape::Object(ObjectShape {
            properties: vec![Property {
                name,
                schema: data,
                required: true,
            }],
            closed: true,
        }))
    }

    /// Write this schema's keywords into `map`.
    pub(crate) fn serialize_keywords<M: SerializeMap>(&self, map: &mut M) -> Result<(), M::Error> {
        if let Some(description) = self.description {
            map.serialize_entry("description", description)?;
        }
        if let Some(kind) = self.shape.type_name() {
            map.serialize_entry("type", kind)?;
        }
        self.shape.serialize_constraints(map)
    }
}

impl Shape {
    /// The `type` keyword's word, for a shape that is of one JSON type.
    const fn type_name(&self) -> Option<&'static str> {
        match self {
            Self::String | Self::Names(_) | Self::Name(_) => Some("string"),
            Self::Boolean => Some("boolean"),
            Self::Integer { .. } => Some("integer"),
            Self::Number { .. } => Some("number"),
            Self::Array { .. } => Some("array"),
            Self::Object(_) => Some("object"),
            Self::OneOf(_) | Self::Nullable(_) | Self::Reference(_) => None,
        }
    }

    /// Whether `null` joins this shape in its `type` keyword alone: no other keyword of it bears
    /// on a `null`.
    const fn takes_null_in_type(&self) -> bool {
        match self {
            Self::String
            | Self::Boolean
            | Self::Integer { .. }
            | Self::Number { .. }
            | Self::Array { .. }
            | Self::Object(_) => true,
            Self::Names(_)
            | Self::Name(_)
            | Self::OneOf(_)
            | Self::Nullable(_)
            | Self::Reference(_) => false,
        }
    }

    /// Write the keywords past `type` into `map`.
    fn serialize_constraints<M: SerializeMap>(&self, map: &mut M) -> Result<(), M::Error> {
        match self {
            Self::String | Self::Boolean => {}
            Self::Integer { format, minimum } => {
                map.serialize_entry("format", format)?;
                map.serialize_entry("minimum", minimum)?;
            }
            Self::Number { format } => map.serialize_entry("format", format)?,
            Self::Array { items, len } => {
                map.serialize_entry("items", items)?;
                if let Some(len) = len {
                    map.serialize_entry("minItems", len)?;
                    map.serialize_entry("maxItems", len)?;
                }
            }
            Self::Object(object) => object.serialize_constraints(map)?,
            Self::Names(names) => map.serialize_entry("enum", names)?,
            Self::Name(name) => map.serialize_entry("const", name)?,
            Self::OneOf(schemas) => map.serialize_entry("oneOf", schemas)?,
            Self::Nullable(inner) if inner.shape.takes_null_in_type() => {
                map.serialize_entry("type", &[inner.shape.type_name(), Some("null")])?;
                inner.shape.serialize_constraints(map)?;
            }
            Self::Nullable(inner) => map.serialize_entry("anyOf", &(inner, Null))?,
            Self::Reference(name) => {
                map.serialize_entry("$ref", &format_args!("#/$defs/{name}"))?;
            }
        }
        Ok(())
    }
}

impl ObjectShape {
    fn serialize_constraints<M: SerializeMap>(&self, map: &mut M) -> Result<(), M::Error> {
        map.serialize_entry("properties", &Properties(&self.properties))?;
        let required: Vec<&str> = self
            .properties
            .iter()
            .filter(|property| property.required)
            .map(|property| property.name)
            .collect();
        if !required.is_empty() {
            map.serialize_entry("required", &required)?;
        }
        if self.closed {
            map.serialize_entry("additionalProperties", &false)?;
        }
        Ok(())
    }
}

impl Serialize for Schema {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        self.serialize_keywords(&mut map)?;
        map.end()
    }
}

/// Properties as the object they are in JSON.
struct Properties<'a>(&'a [Property]);

impl Serialize for Properties<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            self.0
                .iter()
                .map(|property| (property.name, &property.schema)),
        )
    }
}

/// The schema of `null`.
struct Null;

impl Serialize for Null {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map([("type", "null")])
    }
}
