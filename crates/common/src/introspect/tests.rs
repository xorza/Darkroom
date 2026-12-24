use common_derive::{Introspect, IntrospectEnum};

use crate::introspect::{
    FieldKind, FieldSpan, FieldValue, FloatKind, IntegerKind, IntegerValue, Introspect,
    IntrospectEnum, IntrospectError, IntrospectFloat, IntrospectInteger,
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
    assert_eq!(Speed::ALL, [Speed::Fast, Speed::Slow, Speed::VeryFast]);
    assert_eq!(Speed::VARIANTS, ["fast", "slow", "very_fast"]);
    // Labels are the variant's words title-cased unless the variant names its own.
    assert_eq!(Speed::LABELS, ["Fast", "Slow (safe)", "Very Fast"]);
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
    limit: Option<u32>,
}

impl Default for Knobs {
    fn default() -> Self {
        Self {
            tile_size: 128,
            threshold: 2.5,
            mode: Mode::Fast,
            enabled: true,
            limit: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Introspect)]
#[config(type_id = "0c155c3a-ee37-48a8-9ec3-3b27dea7a6c3")]
struct OptionalDefaults {
    #[config(help = "None at first.")]
    default_none: Option<u32>,
    #[config(help = "Some at first.")]
    default_some: Option<u32>,
}

impl Default for OptionalDefaults {
    fn default() -> Self {
        Self {
            default_none: None,
            default_some: Some(11),
        }
    }
}

#[derive(Debug, PartialEq, Introspect)]
#[config(type_id = "782a6afe-249d-4090-907e-5a836aab2e51")]
struct WideDefaults {
    #[config(help = "The least i128.")]
    signed: i128,
    #[config(help = "The greatest u128.")]
    unsigned: u128,
    #[config(help = "The least isize.")]
    pointer_signed: isize,
    #[config(help = "The greatest usize.")]
    pointer_unsigned: usize,
    #[config(help = "The greatest f32.")]
    float: f32,
}

impl Default for WideDefaults {
    fn default() -> Self {
        Self {
            signed: i128::MIN,
            unsigned: u128::MAX,
            pointer_signed: isize::MIN,
            pointer_unsigned: usize::MAX,
            float: f32::MAX,
        }
    }
}

#[derive(Debug, Default, Introspect)]
#[config(type_id = "c0fd3b3b-20e5-44c8-847f-b1f531af635b")]
struct NumericKinds {
    #[config(help = "i8")]
    i8: i8,
    #[config(help = "i16")]
    i16: i16,
    #[config(help = "i32")]
    i32: i32,
    #[config(help = "i64")]
    i64: i64,
    #[config(help = "i128")]
    i128: i128,
    #[config(help = "isize")]
    isize: isize,
    #[config(help = "u8")]
    u8: u8,
    #[config(help = "u16")]
    u16: u16,
    #[config(help = "u32")]
    u32: u32,
    #[config(help = "u64")]
    u64: u64,
    #[config(help = "u128")]
    u128: u128,
    #[config(help = "usize")]
    usize: usize,
    #[config(help = "f32")]
    f32: f32,
    #[config(help = "f64")]
    f64: f64,
}

#[test]
fn fields_carry_labels_help_kinds_spans_required_and_defaults() {
    assert_eq!(
        Knobs::DISPLAY_NAME,
        "KnobSet",
        "the `name` attribute sets it"
    );
    assert_eq!(
        OptionalDefaults::DISPLAY_NAME,
        "Optional Defaults",
        "the type's name in words otherwise"
    );
    assert_eq!(Knobs::TYPE_ID, "ea74f1cf-8e8f-4940-a6b9-1cbf4ed60202");
    assert_eq!(
        OptionalDefaults::TYPE_ID,
        "0c155c3a-ee37-48a8-9ec3-3b27dea7a6c3"
    );
    let fields = Knobs::fields();
    let labels: Vec<&str> = fields.iter().map(|f| f.label).collect();
    assert_eq!(
        labels,
        ["Tile Size", "Custom Label", "Mode", "Enabled", "Limit"]
    );
    assert_eq!(fields[0].name, "tile_size");
    assert_eq!(fields[0].kind, FieldKind::Int(IntegerKind::U32));
    assert_eq!(fields[1].kind, FieldKind::Float(FloatKind::F32));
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
    assert_eq!(
        fields[4].kind,
        FieldKind::Option(&FieldKind::Int(IntegerKind::U32))
    );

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

    assert!(fields[..4].iter().all(|f| f.required));
    assert!(!fields[4].required, "Option field is optional");

    assert_eq!(
        fields[0].default,
        FieldValue::Int(IntegerValue::Unsigned(128))
    );
    assert_eq!(fields[2].default, FieldValue::Enum("fast".to_string()));
    assert_eq!(fields[4].default, FieldValue::Null);
}

#[test]
fn derive_records_every_concrete_numeric_kind() {
    let actual: Vec<FieldKind> = NumericKinds::fields()
        .into_iter()
        .map(|field| field.kind)
        .collect();
    assert_eq!(
        actual,
        [
            FieldKind::Int(IntegerKind::I8),
            FieldKind::Int(IntegerKind::I16),
            FieldKind::Int(IntegerKind::I32),
            FieldKind::Int(IntegerKind::I64),
            FieldKind::Int(IntegerKind::I128),
            FieldKind::Int(IntegerKind::Isize),
            FieldKind::Int(IntegerKind::U8),
            FieldKind::Int(IntegerKind::U16),
            FieldKind::Int(IntegerKind::U32),
            FieldKind::Int(IntegerKind::U64),
            FieldKind::Int(IntegerKind::U128),
            FieldKind::Int(IntegerKind::Usize),
            FieldKind::Float(FloatKind::F32),
            FieldKind::Float(FloatKind::F64),
        ]
    );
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
            FieldValue::Int(IntegerValue::Signed(i128::MIN)),
            FieldValue::Int(IntegerValue::Unsigned(u128::MAX)),
            FieldValue::Int(IntegerValue::Signed(i128::try_from(isize::MIN).unwrap())),
            FieldValue::Int(IntegerValue::Unsigned(u128::try_from(usize::MAX).unwrap())),
            FieldValue::Float(f64::from(f32::MAX)),
        ]
    );
    assert_eq!(
        WideDefaults::from_fields(&values).unwrap(),
        WideDefaults::default()
    );
}

macro_rules! assert_signed_boundaries {
    ($($ty:ty => $kind:ident),+ $(,)?) => {
        $(
            assert_eq!(<$ty as IntrospectInteger>::KIND, IntegerKind::$kind);
            assert_eq!(
                <$ty as IntrospectInteger>::from_field_value(
                    "value",
                    IntegerValue::Signed(i128::try_from(<$ty>::MIN).unwrap()),
                ),
                Ok(<$ty>::MIN),
            );
            assert_eq!(
                <$ty as IntrospectInteger>::from_field_value(
                    "value",
                    IntegerValue::Signed(i128::try_from(<$ty>::MAX).unwrap()),
                ),
                Ok(<$ty>::MAX),
            );
            assert_eq!(
                <$ty as IntrospectInteger>::from_field_value(
                    "value",
                    IntegerValue::Unsigned(u128::try_from(<$ty>::MAX).unwrap()),
                ),
                Ok(<$ty>::MAX),
            );
        )+
    };
}

macro_rules! assert_unsigned_boundaries {
    ($($ty:ty => $kind:ident),+ $(,)?) => {
        $(
            assert_eq!(<$ty as IntrospectInteger>::KIND, IntegerKind::$kind);
            assert_eq!(
                <$ty as IntrospectInteger>::from_field_value(
                    "value",
                    IntegerValue::Signed(0),
                ),
                Ok(<$ty>::MIN),
            );
            assert_eq!(
                <$ty as IntrospectInteger>::from_field_value(
                    "value",
                    IntegerValue::Unsigned(u128::try_from(<$ty>::MAX).unwrap()),
                ),
                Ok(<$ty>::MAX),
            );
        )+
    };
}

#[test]
fn integer_conversions_accept_every_exact_minimum_and_maximum() {
    assert_signed_boundaries!(
        i8 => I8,
        i16 => I16,
        i32 => I32,
        i64 => I64,
        i128 => I128,
        isize => Isize,
    );
    assert_unsigned_boundaries!(
        u8 => U8,
        u16 => U16,
        u32 => U32,
        u64 => U64,
        u128 => U128,
        usize => Usize,
    );
}

#[test]
fn integer_conversions_reject_values_outside_the_target_domain() {
    for error in [
        <u8 as IntrospectInteger>::from_field_value("value", IntegerValue::Signed(-1)).unwrap_err(),
        <usize as IntrospectInteger>::from_field_value("value", IntegerValue::Signed(-1))
            .unwrap_err(),
        <i8 as IntrospectInteger>::from_field_value("value", IntegerValue::Signed(-129))
            .unwrap_err(),
        <i8 as IntrospectInteger>::from_field_value("value", IntegerValue::Unsigned(128))
            .unwrap_err(),
        <u8 as IntrospectInteger>::from_field_value("value", IntegerValue::Unsigned(256))
            .unwrap_err(),
        <i128 as IntrospectInteger>::from_field_value(
            "value",
            IntegerValue::Unsigned(u128::try_from(i128::MAX).unwrap() + 1),
        )
        .unwrap_err(),
    ] {
        assert!(error.to_string().starts_with("field `value` value "));
    }
    assert_eq!(
        <u8 as IntrospectInteger>::from_field_value("value", IntegerValue::Signed(-1)),
        Err(IntrospectError::Integer {
            field: "value",
            value: IntegerValue::Signed(-1),
            target: IntegerKind::U8,
        })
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
                target: FloatKind::F32,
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

#[test]
fn rebuilds_with_overrides_fallbacks_and_checked_numeric_errors() {
    let values = [
        FieldValue::Int(IntegerValue::Signed(64)),
        FieldValue::Float(9.0),
        FieldValue::Enum("slow".to_string()),
        FieldValue::Bool(false),
        FieldValue::Int(IntegerValue::Signed(7)),
    ];
    let knobs = Knobs::from_fields(&values).unwrap();
    assert_eq!(knobs.tile_size, 64);
    assert_eq!(knobs.threshold, 9.0);
    assert_eq!(knobs.mode, Mode::Slow);
    assert!(!knobs.enabled);
    assert_eq!(knobs.limit, Some(7));

    assert_eq!(
        Knobs::from_fields(&[FieldValue::Bool(true)]).unwrap(),
        Knobs::default()
    );
    assert_eq!(
        OptionalDefaults::from_fields(&[]).unwrap(),
        OptionalDefaults::default()
    );
    assert_eq!(
        OptionalDefaults::from_fields(&[FieldValue::Null, FieldValue::Null]).unwrap(),
        OptionalDefaults {
            default_none: None,
            default_some: None,
        }
    );
    assert_eq!(
        OptionalDefaults::from_fields(&[
            FieldValue::Int(IntegerValue::Signed(7)),
            FieldValue::Int(IntegerValue::Unsigned(13)),
        ])
        .unwrap(),
        OptionalDefaults {
            default_none: Some(7),
            default_some: Some(13),
        }
    );
    assert_eq!(
        OptionalDefaults::from_fields(&[
            FieldValue::Bool(false),
            FieldValue::Str("wrong".to_string()),
        ])
        .unwrap(),
        OptionalDefaults::default()
    );

    let error = Knobs::from_fields(&[FieldValue::Int(IntegerValue::Signed(-1))]).unwrap_err();
    assert_eq!(
        error.to_string(),
        "field `tile_size` value -1 cannot be represented as u32"
    );
    let error = Knobs::from_fields(&[
        FieldValue::Int(IntegerValue::Unsigned(128)),
        FieldValue::Float(f64::INFINITY),
    ])
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "field `threshold` value inf cannot be represented as f32"
    );
}
