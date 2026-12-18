//! [`RootSchema`]: a schema that stands on its own.

use serde::ser::SerializeMap as _;
use serde::{Serialize, Serializer};

use crate::json_schema::JsonSchema;
use crate::json_schema::definitions::Definitions;
use crate::json_schema::schema::Schema;

/// The dialect of every schema here.
const DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// A type's schema with every type it refers to, as one JSON document.
#[derive(Debug, PartialEq)]
pub struct RootSchema {
    pub schema: Schema,
    pub defs: Definitions,
}

impl RootSchema {
    pub fn of<T: JsonSchema>() -> Self {
        let mut defs = Definitions::default();
        let schema = T::define(&mut defs);
        Self { schema, defs }
    }
}

impl Serialize for RootSchema {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("$schema", DIALECT)?;
        self.schema.serialize_keywords(&mut map)?;
        if !self.defs.is_empty() {
            map.serialize_entry("$defs", &self.defs)?;
        }
        map.end()
    }
}
