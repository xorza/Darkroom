use common_derive::{Introspect, IntrospectEnum};

use crate::introspect::{
    FieldKind, FieldSpan, FieldValue, Introspect, IntrospectEnum, IntrospectError, IntrospectFloat,
};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Fast,
    Slow,
}

impl IntrospectEnum for Mode {
    const TYPE_ID: &'static str = "8254c974-43ba-4bd4-9521-6dd749aab5ea";
    const DISPLAY_NAME: &'static str = "Mode";

    const ALL: &'static [Self] = &[Self::Fast, Self::Slow];
    const VARIANTS: &'static [&'static str] = &["fast", "slow"];
    const LABELS: &'static [&'static str] = &["Fast", "Slow"];

    fn to_variant(&self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Slow => "slow",
        }
    }

    fn from_variant(name: &str) -> Option<Self> {
        match name {
            "fast" => Some(Self::Fast),
            "slow" => Some(Self::Slow),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, IntrospectEnum)]
#[config(type_id = "3effbd19-d4a8-4a9b-a931-78fd0e4f8adb")]
enum Speed {
    Fast,
    #[config(label = "Slow (safe)")]
    Slow,
    VeryFast,
    HTTPServer,
}

#[derive(Debug, Clone, Copy, PartialEq, IntrospectEnum)]
#[config(type_id = "4b61b4d9-8cca-4d39-8b10-a08cdddab3d7", name = "Pace")]
enum TempoChoice {
    Steady,
}

/// The derive owns the variant strings, so this pins the rendering a consumer persists:
/// `snake_case`, one word break per capital that starts a word. A change here changes what is on
/// disk.
#[test]
fn derived_introspect_enum_renders_and_parses_its_own_variant_names() {
    assert_eq!(Speed::TYPE_ID, "3effbd19-d4a8-4a9b-a931-78fd0e4f8adb");
    assert_eq!(Speed::DISPLAY_NAME, "Speed");
    assert_eq!(TempoChoice::DISPLAY_NAME, "Pace", "`name` sets it");
    assert_eq!(TempoChoice::VARIANTS, ["steady"]);
    assert_eq!(
        Speed::ALL,
        [Speed::Fast, Speed::Slow, Speed::VeryFast, Speed::HTTPServer]
    );
    assert_eq!(
        Speed::VARIANTS,
        ["fast", "slow", "very_fast", "http_server"]
    );
    // Labels are the variant's words as they stand unless the variant names its own.
    assert_eq!(
        Speed::LABELS,
        ["Fast", "Slow (safe)", "Very Fast", "HTTP Server"]
    );
    assert_eq!(Speed::Slow.to_variant(), "slow");
    assert_eq!(Speed::VeryFast.to_variant(), "very_fast");
    // Every rendered name parses back to the variant it came from.
    for (name, &variant) in Speed::VARIANTS.iter().zip(Speed::ALL) {
        assert_eq!(Speed::from_variant(name), Some(variant));
    }
    assert_eq!(
        Speed::from_variant("VeryFast"),
        None,
        "the rendering is the only accepted spelling"
    );
    assert_eq!(Speed::from_variant("nope"), None);
}

#[derive(Debug, Clone, PartialEq, Introspect)]
#[config(type_id = "ea74f1cf-8e8f-4940-a6b9-1cbf4ed60202", name = "KnobSet")]
struct Knobs {
    #[config(help = "Side of a tile.", min = 8)]
    tile_size: u32,
    #[config(
        label = "Custom Label",
        help = "The least kept.",
        min = 0.0,
        max = 10.0
    )]
    threshold: f32,
    #[config(help = "The speed.")]
    mode: Mode,
    #[config(help = "On.")]
    enabled: bool,
    #[config(help = "The most kept.", min = 1, max = 100)]
    limit: u8,
}

impl Default for Knobs {
    fn default() -> Self {
        Self {
            tile_size: 128,
            threshold: 2.5,
            mode: Mode::Fast,
            enabled: true,
            limit: 50,
        }
    }
}

#[derive(Debug, PartialEq, Introspect)]
#[config(type_id = "782a6afe-249d-4090-907e-5a836aab2e51")]
struct WideDefaults {
    #[config(help = "The least i64.")]
    signed: i64,
    #[config(help = "The greatest u32.")]
    unsigned: u32,
    #[config(help = "A name Rust reserves.")]
    r#type: usize,
    #[config(help = "The greatest f32.")]
    float: f32,
}

impl Default for WideDefaults {
    fn default() -> Self {
        Self {
            signed: i64::MIN,
            unsigned: u32::MAX,
            r#type: 7,
            float: f32::MAX,
        }
    }
}

#[test]
fn fields_carry_labels_help_kinds_spans_required_and_defaults() {
    assert_eq!(
        Knobs::DISPLAY_NAME,
        "KnobSet",
        "the `name` attribute sets it"
    );
    assert_eq!(
        WideDefaults::DISPLAY_NAME,
        "Wide Defaults",
        "the type's name in words otherwise"
    );
    assert_eq!(Knobs::TYPE_ID, "ea74f1cf-8e8f-4940-a6b9-1cbf4ed60202");
    assert_eq!(
        WideDefaults::TYPE_ID,
        "782a6afe-249d-4090-907e-5a836aab2e51"
    );
    let fields = Knobs::fields();
    let labels: Vec<&str> = fields.iter().map(|f| f.label).collect();
    assert_eq!(
        labels,
        ["Tile Size", "Custom Label", "Mode", "Enabled", "Limit"]
    );
    assert_eq!(fields[0].name, "tile_size");
    assert_eq!(fields[0].kind, FieldKind::Int);
    assert_eq!(fields[1].kind, FieldKind::Float);
    assert_eq!(
        fields[2].kind,
        FieldKind::Enum {
            type_id: Mode::TYPE_ID,
            display_name: "Mode",
            variants: &["fast", "slow"],
            labels: &["Fast", "Slow"],
        }
    );
    assert_eq!(fields[3].kind, FieldKind::Bool);
    assert_eq!(fields[4].kind, FieldKind::Int);

    let help: Vec<&str> = fields.iter().map(|f| f.help).collect();
    assert_eq!(
        help,
        [
            "Side of a tile.",
            "The least kept.",
            "The speed.",
            "On.",
            "The most kept."
        ]
    );
    let spans: Vec<Option<FieldSpan>> = fields.iter().map(|f| f.span).collect();
    assert_eq!(
        spans,
        [
            Some(FieldSpan::Int { min: 8, max: None }),
            Some(FieldSpan::Float {
                min: 0.0,
                max: Some(10.0)
            }),
            None,
            None,
            Some(FieldSpan::Int {
                min: 1,
                max: Some(100)
            }),
        ]
    );

    let defaults: Vec<FieldValue> = fields.into_iter().map(|f| f.default).collect();
    assert_eq!(
        defaults,
        [
            FieldValue::Int(128),
            FieldValue::Float(2.5),
            FieldValue::Enum("fast".to_owned()),
            FieldValue::Bool(true),
            FieldValue::Int(50),
        ]
    );
}

/// A field under a name Rust reserves reads without its `r#`.
#[test]
fn a_raw_name_loses_its_prefix() {
    let fields = WideDefaults::fields();
    assert_eq!((fields[2].name, fields[2].label), ("type", "Type"));
}

#[test]
fn lossless_defaults_round_trip_at_wide_boundaries() {
    let values: Vec<FieldValue> = WideDefaults::fields()
        .into_iter()
        .map(|field| field.default)
        .collect();
    assert_eq!(
        values,
        [
            FieldValue::Int(i64::MIN),
            FieldValue::Int(4_294_967_295),
            FieldValue::Int(7),
            FieldValue::Float(f64::from(f32::MAX)),
        ]
    );
    assert_eq!(
        WideDefaults::from_fields(&values).unwrap(),
        WideDefaults::default()
    );
}

#[test]
fn float_conversions_check_f32_finite_range_and_preserve_f64() {
    assert_eq!(
        <f32 as IntrospectFloat>::from_field_value("value", f64::from(f32::MIN)),
        Ok(f32::MIN)
    );
    assert_eq!(
        <f32 as IntrospectFloat>::from_field_value("value", f64::from(f32::MAX)),
        Ok(f32::MAX)
    );
    for value in [
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NAN,
        f64::from(f32::MIN) * 2.0,
        f64::from(f32::MAX) * 2.0,
    ] {
        assert!(matches!(
            <f32 as IntrospectFloat>::from_field_value("value", value),
            Err(IntrospectError::Float {
                field: "value",
                value: refused,
                target: "f32",
            }) if refused.to_bits() == value.to_bits()
        ));
    }
    assert_eq!(
        <f64 as IntrospectFloat>::from_field_value("value", f64::MIN),
        Ok(f64::MIN)
    );
    assert_eq!(
        <f64 as IntrospectFloat>::from_field_value("value", f64::MAX),
        Ok(f64::MAX)
    );
}

/// One value for each field of [`Knobs`], none of them its default.
fn knob_values() -> [FieldValue; 5] {
    [
        FieldValue::Int(64),
        FieldValue::Float(9.0),
        FieldValue::Enum("slow".to_owned()),
        FieldValue::Bool(false),
        FieldValue::Int(7),
    ]
}

/// `knob_values` with `value` for the field at `idx`.
fn knobs_with(idx: usize, value: FieldValue) -> Result<Knobs, IntrospectError> {
    let mut values = knob_values();
    values[idx] = value;
    Knobs::from_fields(&values)
}

/// Each value lands in its field, and a number its type cannot hold is refused by name: a `u8`
/// ends at 255.
#[test]
fn rebuilds_from_one_value_a_field_with_checked_numbers() {
    assert_eq!(
        Knobs::from_fields(&knob_values()).unwrap(),
        Knobs {
            tile_size: 64,
            threshold: 9.0,
            mode: Mode::Slow,
            enabled: false,
            limit: 7,
        }
    );
    for (value, limit) in [(0, Some(0)), (255, Some(255)), (256, None), (-1, None)] {
        assert_eq!(
            knobs_with(4, FieldValue::Int(value)).map(|knobs| knobs.limit),
            limit.ok_or(IntrospectError::Integer {
                field: "limit",
                value,
                target: "u8",
            })
        );
    }
    let error = knobs_with(0, FieldValue::Int(-1)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "field `tile_size` value -1 cannot be represented as u32"
    );
    let error = knobs_with(1, FieldValue::Float(f64::INFINITY)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "field `threshold` value inf cannot be represented as f32"
    );
}

#[test]
#[should_panic(expected = "`Knobs` has 5 fields, given 0")]
fn a_wrong_count_of_values_panics() {
    let _ = Knobs::from_fields(&[]);
}

#[test]
#[should_panic(expected = "field `tile_size` holds Bool(true), not an integer")]
fn a_value_of_another_kind_panics() {
    let _ = knobs_with(0, FieldValue::Bool(true));
}

#[test]
#[should_panic(expected = "field `mode` holds \"nope\", no variant of Mode")]
fn a_variant_the_enum_lacks_panics() {
    let _ = knobs_with(2, FieldValue::Enum("nope".to_owned()));
}
