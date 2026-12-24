//! [`ConfigValue::builder`] turns [`common::Introspect`] fields into node inputs and emits the
//! built config on a typed wire. Astro configs that exceed the field model use flat projections.

use std::fmt;
use std::marker::PhantomData;
use std::mem;
use std::sync::Arc;

use common::{FieldKind, FieldSpan, FieldValue, Introspect};
use scenarium::Invocation;
use scenarium::InvokeError;
use scenarium::async_lambda;
use scenarium::{
    ConstValue, CustomType, CustomTypeId, CustomValue, DataType, DynamicValue, LibraryBuilder,
};
use scenarium::{EnumId, FloatSpan, FuncBuilder, InputDecl, IntSpan, OutputDecl};

use crate::choice;
use crate::node_spec::NodeSpec;

/// A config type's wire type id, parsed once at compile time from its `TYPE_ID`.
const fn wire_type_id<T: Introspect>() -> CustomTypeId {
    const { CustomTypeId::literal(T::TYPE_ID) }
}

/// A built config flowing on a wire.
#[derive(Debug)]
pub(crate) struct ConfigValue<T>(pub(crate) T);

impl<T: Introspect + Clone + fmt::Debug + Send + Sync + 'static> CustomValue for ConfigValue<T> {
    fn custom_type_id(&self) -> CustomTypeId {
        wire_type_id::<T>()
    }
}

impl<T: fmt::Debug> fmt::Display for ConfigValue<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

/// The custom [`DataType`] a `T` config travels on, distinct per `T`.
pub(crate) const fn config_data_type<T: Introspect>() -> DataType {
    DataType::Custom(wire_type_id::<T>())
}

impl<T: Introspect + Clone + fmt::Debug + Send + Sync + 'static> ConfigValue<T> {
    /// Register `T`'s output type for the editor. The caller adds the node under its own category.
    pub(crate) fn builder(library: &mut LibraryBuilder, spec: NodeSpec) -> FuncBuilder {
        library.add_custom_type(wire_type_id::<T>(), CustomType::new(T::DISPLAY_NAME));
        let fields = FieldInputs::<T>::new(library);
        let lambda = async_lambda!(move |Invocation { inputs, outputs, .. }| {
            fields = fields.clone(),
        } => {
            outputs[0] = DynamicValue::from_custom(Self(fields.build(inputs)?));
            Ok(())
        });
        declare_fields::<T>(spec.builder(lambda).pure())
            .output(1, OutputDecl::new("Config", config_data_type::<T>()))
    }
}

/// `T`'s fields as a node's inputs, each starting at its default, and the `T` they hold.
#[derive(Debug)]
pub(crate) struct FieldInputs<T> {
    kinds: Arc<[FieldKind]>,
    config: PhantomData<fn() -> T>,
}

impl<T> Clone for FieldInputs<T> {
    fn clone(&self) -> Self {
        Self {
            kinds: Arc::clone(&self.kinds),
            config: PhantomData,
        }
    }
}

impl<T: Introspect> FieldInputs<T> {
    /// `T`'s fields, with their enum types registered on `library`.
    pub(crate) fn new(library: &mut LibraryBuilder) -> Self {
        let fields = T::fields();
        for field in &fields {
            register_field_enum(library, &field.kind);
        }
        Self {
            kinds: fields.iter().map(|field| field.kind).collect(),
            config: PhantomData,
        }
    }

    /// The `T` that `values`, one per field in declaration order, hold, each taken.
    pub(crate) fn build(&self, values: &mut [DynamicValue]) -> Result<T, InvokeError> {
        debug_assert_eq!(values.len(), self.kinds.len());
        let values: Vec<FieldValue> = self
            .kinds
            .iter()
            .zip(values)
            .map(|(kind, value)| field_value(kind, mem::take(value)))
            .collect();
        T::from_fields(&values).map_err(InvokeError::external)
    }
}

/// `builder` with one input per field of `T`, in declaration order, each with the field's help and
/// span, starting at its default. Read once, as a func is declared, so the fields are read again rather than kept.
pub(crate) fn declare_fields<T: Introspect>(builder: FuncBuilder) -> FuncBuilder {
    T::fields().into_iter().fold(builder, |builder, field| {
        let data_type = data_type(&field.kind);
        let input = if field.required {
            InputDecl::required(field.label, data_type)
        } else {
            InputDecl::optional(field.label, data_type)
        };
        let input = input
            .description(field.help)
            .default(const_value(&field.default));
        builder.input(field_number(field.name), spanned(input, field.span))
    })
}

/// `input` held to `span`, where its field states one.
fn spanned(input: InputDecl, span: Option<FieldSpan>) -> InputDecl {
    match span {
        None => input,
        Some(FieldSpan::Int { min, max: None }) => input.int_span(IntSpan::at_least(min)),
        Some(FieldSpan::Int {
            min,
            max: Some(max),
        }) => input.int_span(IntSpan::between(min, max)),
        Some(FieldSpan::Float { min, max: None }) => input.float_span(FloatSpan::at_least(min)),
        Some(FieldSpan::Float {
            min,
            max: Some(max),
        }) => input.float_span(FloatSpan::between(min, max)),
    }
}

/// Hash the Rust field name so adding or moving a field preserves other bindings without
/// hand-assigned IDs. A rename creates a new port, and loading reports the old binding. Func
/// construction rejects collisions and zero.
fn field_number(name: &str) -> u32 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"lens-config-field-port-v1");
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let (bytes, _) = digest
        .as_bytes()
        .split_first_chunk::<4>()
        .expect("a digest is 32 bytes");
    u32::from_le_bytes(*bytes)
}

/// Maps a field kind to a port type; enum metadata is registered by [`register_field_enum`].
fn data_type(kind: &FieldKind) -> DataType {
    match kind {
        FieldKind::Int(_) => DataType::Int,
        FieldKind::Float(_) => DataType::Float,
        FieldKind::Bool => DataType::Bool,
        FieldKind::Str => DataType::String,
        FieldKind::Enum { type_id, .. } => DataType::Enum(EnumId::literal(type_id)),
        // An `Option<T>` port is `T`'s type; optionality is the input's `required` flag.
        FieldKind::Option(inner) => data_type(inner),
    }
}

/// Registers the enum types a `kind` references on `library`. `add_enum` takes an identical
/// registration again and panics on conflicting metadata.
fn register_field_enum(library: &mut LibraryBuilder, kind: &FieldKind) {
    match kind {
        FieldKind::Enum {
            type_id,
            display_name,
            variants,
            labels,
        } => {
            library.add_enum(
                EnumId::literal(type_id),
                choice::enum_type(display_name, variants, labels),
            );
        }
        FieldKind::Option(inner) => register_field_enum(library, inner),
        _ => {}
    }
}

fn const_value(value: &FieldValue) -> ConstValue {
    match value {
        FieldValue::Int(n) => ConstValue::Int(
            i64::try_from(*n)
                .expect("introspected integer defaults must fit Scenarium's i64 value model"),
        ),
        FieldValue::Float(f) => ConstValue::Float(*f),
        FieldValue::Bool(b) => ConstValue::Bool(*b),
        FieldValue::Str(s) => ConstValue::String(s.clone()),
        FieldValue::Enum(v) => ConstValue::Enum(v.clone()),
        FieldValue::Null => ConstValue::Null,
    }
}

fn field_value(kind: &FieldKind, value: DynamicValue) -> FieldValue {
    match kind {
        FieldKind::Int(_) => FieldValue::Int(value.required_i64().into()),
        FieldKind::Float(_) => FieldValue::Float(value.required_f64()),
        FieldKind::Bool => FieldValue::Bool(value.required_bool()),
        // Any other value is a misread, which `required_string` names.
        FieldKind::Str => FieldValue::Str(
            value
                .into_string()
                .unwrap_or_else(|other| other.required_string().to_owned()),
        ),
        FieldKind::Enum { .. } => FieldValue::Enum(value.required_enum().to_string()),
        FieldKind::Option(_) if matches!(value, DynamicValue::Unbound) => FieldValue::Null,
        FieldKind::Option(_) if matches!(value.as_static(), Some(ConstValue::Null)) => {
            FieldValue::Null
        }
        FieldKind::Option(inner) => field_value(inner, value),
    }
}

#[cfg(test)]
mod tests {
    use common::{FieldKind, FieldValue, FloatKind, IntegerKind, IntegerValue};
    use scenarium::{ConstValue, DataType, DynamicValue, EnumId, EnumVariant, LibraryBuilder};

    use crate::config_node::{data_type, field_number, field_value, register_field_enum};

    #[test]
    fn maps_field_kinds_to_port_types() {
        const TYPE_ID: &str = "fc62ecf4-d470-4731-a7a0-9a0bf944f782";
        assert!(matches!(
            data_type(&FieldKind::Int(IntegerKind::Usize)),
            DataType::Int
        ));
        assert!(matches!(data_type(&FieldKind::Bool), DataType::Bool));
        assert!(matches!(
            data_type(&FieldKind::Option(&FieldKind::Float(FloatKind::F32))),
            DataType::Float
        ));
        let kind = FieldKind::Enum {
            type_id: TYPE_ID,
            display_name: "Mode",
            variants: &["a", "b"],
            labels: &["A", "Label B"],
        };
        let expected_id = EnumId::literal(TYPE_ID);
        assert_eq!(data_type(&kind), DataType::Enum(expected_id));
        let renamed = FieldKind::Enum {
            type_id: TYPE_ID,
            display_name: "Renamed Mode",
            variants: &["a", "b"],
            labels: &["A", "Label B"],
        };
        assert_eq!(data_type(&renamed), DataType::Enum(expected_id));

        let mut builder = LibraryBuilder::default();
        register_field_enum(&mut builder, &kind);
        register_field_enum(&mut builder, &kind);
        let library = builder.build();
        let entry = library.enum_type(expected_id).unwrap();
        assert_eq!(entry.name(), "Mode");
        assert_eq!(
            entry.variants(),
            [("a", "A"), ("b", "Label B")].map(EnumVariant::from)
        );
    }

    #[test]
    #[should_panic(expected = "conflicting registration of type")]
    fn rejects_disagreeing_metadata_for_one_enum_identity() {
        const TYPE_ID: &str = "5a779f56-4959-4321-86ef-0e98a6cbdd84";
        let first = FieldKind::Enum {
            type_id: TYPE_ID,
            display_name: "Mode",
            variants: &["a"],
            labels: &["A"],
        };
        let conflicting = FieldKind::Enum {
            type_id: TYPE_ID,
            display_name: "Mode",
            variants: &["b"],
            labels: &["B"],
        };
        let mut library = LibraryBuilder::default();
        register_field_enum(&mut library, &first);
        register_field_enum(&mut library, &conflicting);
    }

    /// A field's port number is a pinned hash of its Rust name: the same on every build and
    /// different for two names.
    #[test]
    fn a_fields_port_number_is_a_pinned_hash_of_its_name() {
        assert_eq!(field_number("strength"), 985_205_765);
        assert_ne!(field_number("strength"), field_number("scales"));
    }

    #[test]
    fn reads_dynamic_values_by_kind() {
        assert_eq!(
            field_value(
                &FieldKind::Int(IntegerKind::Usize),
                DynamicValue::Static(ConstValue::Int(5))
            ),
            FieldValue::Int(IntegerValue::Signed(5))
        );
        assert_eq!(
            field_value(
                &FieldKind::Option(&FieldKind::Int(IntegerKind::U32)),
                DynamicValue::Static(ConstValue::Int(7))
            ),
            FieldValue::Int(IntegerValue::Signed(7))
        );
        assert_eq!(
            field_value(
                &FieldKind::Option(&FieldKind::Float(FloatKind::F64)),
                DynamicValue::Unbound
            ),
            FieldValue::Null
        );
    }

    #[test]
    #[should_panic(expected = "a required input holds Unbound, not a number")]
    fn rejects_incompatible_required_values() {
        field_value(&FieldKind::Float(FloatKind::F64), DynamicValue::Unbound);
    }
}
