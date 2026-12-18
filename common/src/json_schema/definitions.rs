//! [`Definitions`]: the named types a schema refers to.

use std::any;
use std::collections::BTreeMap;

use serde::{Serialize, Serializer};

use crate::json_schema::JsonSchema;
use crate::json_schema::schema::{Schema, Shape};

/// The schemas of the named types that others refer to, each once.
#[derive(Debug, Default, PartialEq)]
pub struct Definitions(BTreeMap<&'static str, Definition>);

#[derive(Debug, PartialEq)]
struct Definition {
    /// The type's path, which tells two types of one name apart.
    path: &'static str,
    /// `None` while the type's own schema is being made, which may refer to it.
    schema: Option<Schema>,
}

impl Definitions {
    /// A reference to `T` as `name`, defining it the first time.
    ///
    /// # Panics
    ///
    /// When another type is defined as `name`: the reference would name either.
    pub fn refer<T: JsonSchema>(&mut self, name: &'static str) -> Schema {
        let path = any::type_name::<T>();
        if let Some(definition) = self.0.get(name) {
            assert_eq!(definition.path, path, "two types named {name}");
        } else {
            self.0.insert(name, Definition { path, schema: None });
            let schema = T::define(self);
            self.0.insert(
                name,
                Definition {
                    path,
                    schema: Some(schema),
                },
            );
        }
        Schema::new(Shape::Reference(name))
    }

    /// The schema of the type defined as `name`.
    pub fn get(&self, name: &str) -> Option<&Schema> {
        self.0.get(name)?.schema.as_ref()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for Definitions {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            self.0
                .iter()
                .map(|(name, definition)| (name, &definition.schema)),
        )
    }
}
