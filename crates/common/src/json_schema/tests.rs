use std::num::NonZeroU32;
use std::path::PathBuf;

use common::JsonSchema;
use common::json_schema::RootSchema;
use serde::Deserialize;
use serde_json::{Value, json};

/// A shape of every kind.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[expect(dead_code, reason = "parsed and described, never read")]
struct Every {
    /// Two lines
    ///   of text.
    text: String,
    path: Option<PathBuf>,
    #[serde(default)]
    flag: bool,
    count: u32,
    index: Option<usize>,
    steps: NonZeroU32,
    ratio: f32,
    tags: Vec<Plain>,
    point: [f32; 2],
    /// The place.
    place: Place,
    other: Option<Place>,
}

#[derive(Debug, Deserialize, JsonSchema)]
enum Plain {
    Left,
    Right,
}

/// A place.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[expect(dead_code, reason = "parsed and described, never read")]
enum Place {
    /// By name.
    Named(String),
    Nowhere,
    /// Moved.
    MovedBy {
        of: Box<Self>,
        #[serde(default)]
        by: u32,
    },
    /// The last one.
    Last,
}

/// Every shape in the JSON Schema of its own, by hand. The type itself is the document's root, a
/// type it holds is defined once and referred to, one that holds itself included. An `Option` and
/// a defaulted field are not required; a nullable value joins `null` in `type`, or beside a
/// reference. A variant with neither data nor doc is one of a set of names, before the others.
#[test]
fn a_type_is_described_as_serde_reads_it() {
    let schema = serde_json::to_value(RootSchema::of::<Every>()).unwrap();
    let expected = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "description": "A shape of every kind.",
        "type": "object",
        "properties": {
            "text": { "type": "string", "description": "Two lines\nof text." },
            "path": { "type": ["string", "null"] },
            "flag": { "type": "boolean" },
            "count": { "type": "integer", "format": "uint32", "minimum": 0 },
            "index": { "type": ["integer", "null"], "format": "uint", "minimum": 0 },
            "steps": { "type": "integer", "format": "uint32", "minimum": 1 },
            "ratio": { "type": "number", "format": "float" },
            "tags": { "type": "array", "items": { "$ref": "#/$defs/Plain" } },
            "point": {
                "type": "array",
                "items": { "type": "number", "format": "float" },
                "minItems": 2,
                "maxItems": 2,
            },
            "place": { "$ref": "#/$defs/Place", "description": "The place." },
            "other": { "anyOf": [{ "$ref": "#/$defs/Place" }, { "type": "null" }] },
        },
        "required": ["text", "count", "steps", "ratio", "tags", "point", "place"],
        "additionalProperties": false,
        "$defs": {
            "Plain": { "type": "string", "enum": ["Left", "Right"] },
            "Place": {
                "description": "A place.",
                "oneOf": [
                    { "type": "string", "enum": ["nowhere"] },
                    {
                        "description": "By name.",
                        "type": "object",
                        "properties": { "named": { "type": "string" } },
                        "required": ["named"],
                        "additionalProperties": false,
                    },
                    {
                        "description": "Moved.",
                        "type": "object",
                        "properties": {
                            "moved_by": {
                                "type": "object",
                                "properties": {
                                    "of": { "$ref": "#/$defs/Place" },
                                    "by": { "type": "integer", "format": "uint32", "minimum": 0 },
                                },
                                "required": ["of"],
                                "additionalProperties": false,
                            },
                        },
                        "required": ["moved_by"],
                        "additionalProperties": false,
                    },
                    { "description": "The last one.", "type": "string", "const": "last" },
                ],
            },
        },
    });
    assert_eq!(schema, expected);
    assert!(RootSchema::of::<Plain>().defs.is_empty());
}

/// A value the schema describes with only its required fields parses, and one without a required
/// field does not: `required` is what serde asks for.
#[test]
fn the_required_fields_are_the_ones_serde_asks_for() {
    let whole = json!({
        "text": "a", "count": 1, "steps": 2, "ratio": 0.5, "tags": ["Left"], "point": [1.0, 2.0],
        "place": { "moved_by": { "of": "nowhere" } },
    });
    assert!(serde_json::from_value::<Every>(whole.clone()).is_ok());
    let schema = serde_json::to_value(RootSchema::of::<Every>()).unwrap();
    let required = schema["required"].as_array().unwrap();
    assert_eq!(required.len(), whole.as_object().unwrap().len());
    for name in required {
        let Value::Object(mut fields) = whole.clone() else {
            unreachable!("the fixture is an object")
        };
        assert!(fields.remove(name.as_str().unwrap()).is_some());
        assert!(
            serde_json::from_value::<Every>(Value::Object(fields)).is_err(),
            "{name}"
        );
    }
}

mod twin {
    use common::JsonSchema;
    use serde::Deserialize;

    #[derive(Debug, Deserialize, JsonSchema)]
    pub(super) enum Plain {
        Up,
        Down,
    }
}

/// Two types of one name have no reference that tells them apart.
#[test]
#[should_panic(expected = "two types named Plain")]
fn two_types_of_one_name_are_refused() {
    #[derive(Debug, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    #[expect(dead_code, reason = "described, never read")]
    struct Both {
        one: Plain,
        other: twin::Plain,
    }
    RootSchema::of::<Both>();
}
