//! [`ConfigValue::builder`] turns [`common::Introspect`] fields into node inputs and emits the
//! built config on a typed wire. Astro configs that exceed the field model use flat projections.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use common::{FieldKind, FieldSpan, FieldValue, Introspect, IntrospectError};
use scenarium::Invocation;
use scenarium::async_lambda;
use scenarium::{
    ConstValue, CustomType, CustomTypeId, CustomValue, DataType, DynamicValue, LibraryBuilder,
};
use scenarium::{EnumId, FloatSpan, FuncBuilder, InputDecl, IntSpan, OutputDecl};
use scenarium::{InvokeError, InvokeResult, RefusedValue};

use crate::choice;
use crate::inputs;
use crate::node_listing::NodeListing;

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
    /// Register `T`'s output type as `custom_type`. The caller adds the node under its own
    /// category.
    pub(crate) fn builder(
        library: &mut LibraryBuilder,
        spec: NodeListing,
        custom_type: CustomType,
    ) -> FuncBuilder {
        library.add_custom_type(wire_type_id::<T>(), custom_type);
        let fields = FieldInputs::<T>::new(library);
        let lambda = async_lambda!(move |Invocation { inputs, outputs, .. }| {
            fields = fields.clone(),
        } => {
            outputs[0] = DynamicValue::from_custom(Self(fields.build(inputs, 0)?));
            Ok(())
        });
        declare_fields::<T>(spec.builder(lambda).pure())
            .output(1, OutputDecl::new("Config", config_data_type::<T>()))
    }
}

/// One field as an input reads it.
#[derive(Clone, Copy, Debug)]
struct FieldPort {
    name: &'static str,
    kind: FieldKind,
}

/// `T`'s fields as a node's inputs, each starting at its default, and the `T` they hold.
#[derive(Debug)]
pub(crate) struct FieldInputs<T> {
    fields: Arc<[FieldPort]>,
    config: PhantomData<fn() -> T>,
}

impl<T> Clone for FieldInputs<T> {
    fn clone(&self) -> Self {
        Self {
            fields: Arc::clone(&self.fields),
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
            fields: fields
                .iter()
                .map(|field| FieldPort {
                    name: field.name,
                    kind: field.kind,
                })
                .collect(),
            config: PhantomData,
        }
    }

    /// The `T` that a node's inputs, `held`, from `first_idx` on, one per field in declaration
    /// order, hold. A value its field's type does not hold is refused as the input it came by.
    pub(crate) fn build(&self, held: &[DynamicValue], first_idx: usize) -> InvokeResult<T> {
        let values: Vec<FieldValue> = self
            .fields
            .iter()
            .zip(&held[first_idx..])
            .map(|(field, value)| field_value(&field.kind, value))
            .collect();
        T::from_fields(&values).map_err(|error| {
            let (field, expected, actual) = match error {
                IntrospectError::Integer {
                    field,
                    value,
                    target,
                } => {
                    let expected = if target == "usize" {
                        "a whole number of at least 0"
                    } else {
                        "a whole number the field holds"
                    };
                    (field, expected, RefusedValue::from(value))
                }
                IntrospectError::Float { field, value, .. } => {
                    (field, inputs::FINITE_F32, RefusedValue::from(value))
                }
            };
            let position = self
                .fields
                .iter()
                .position(|port| port.name == field)
                .expect("an error names one of the type's own fields");
            InvokeError::invalid_input(first_idx + position, expected, actual)
        })
    }
}

/// `builder` with one input per field of `T`, in declaration order, each with the field's help and
/// span, starting at its default. Read once, as a func is declared, so the fields are read again rather than kept.
pub(crate) fn declare_fields<T: Introspect>(builder: FuncBuilder) -> FuncBuilder {
    T::fields().into_iter().fold(builder, |builder, field| {
        let data_type = data_type(&field.kind);
        let input = InputDecl::required(field.label, data_type)
            .description(field.help)
            .default(const_value(field.default));
        builder.input(field_number(field.name), spanned(input, field.span))
    })
}

/// `input` held to `span`, where its field states one.
const fn spanned(input: InputDecl, span: Option<FieldSpan>) -> InputDecl {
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
const fn data_type(kind: &FieldKind) -> DataType {
    match kind {
        FieldKind::Int => DataType::Int,
        FieldKind::Float => DataType::Float,
        FieldKind::Bool => DataType::Bool,
        FieldKind::Enum { type_id, .. } => DataType::Enum(EnumId::literal(type_id)),
    }
}

/// Registers the enum type a `kind` names on `library`. `add_enum` takes an identical
/// registration again and panics on conflicting metadata.
fn register_field_enum(library: &mut LibraryBuilder, kind: &FieldKind) {
    if let FieldKind::Enum {
        type_id,
        display_name,
        variants,
        labels,
    } = kind
    {
        library.add_enum(
            EnumId::literal(type_id),
            choice::enum_type(display_name, variants, labels),
        );
    }
}

fn const_value(value: FieldValue) -> ConstValue {
    match value {
        FieldValue::Int(value) => ConstValue::Int(value),
        FieldValue::Float(value) => ConstValue::Float(value),
        FieldValue::Bool(value) => ConstValue::Bool(value),
        FieldValue::Enum(variant) => ConstValue::Enum(variant),
    }
}

fn field_value(kind: &FieldKind, value: &DynamicValue) -> FieldValue {
    match kind {
        FieldKind::Int => FieldValue::Int(value.required_i64()),
        FieldKind::Float => FieldValue::Float(value.required_f64()),
        FieldKind::Bool => FieldValue::Bool(value.required_bool()),
        FieldKind::Enum { .. } => FieldValue::Enum(value.required_enum().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use common::{FieldKind, FieldValue};
    use scenarium::{ConstValue, DataType, DynamicValue, EnumId, EnumVariant, LibraryBuilder};

    use crate::config_node::{data_type, field_number, field_value, register_field_enum};

    #[test]
    fn maps_field_kinds_to_port_types() {
        const TYPE_ID: &str = "fc62ecf4-d470-4731-a7a0-9a0bf944f782";
        assert_eq!(data_type(&FieldKind::Int), DataType::Int);
        assert_eq!(data_type(&FieldKind::Float), DataType::Float);
        assert_eq!(data_type(&FieldKind::Bool), DataType::Bool);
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
        let read = |kind, value| field_value(&kind, &DynamicValue::Static(value));
        assert_eq!(read(FieldKind::Int, ConstValue::Int(5)), FieldValue::Int(5));
        assert_eq!(
            read(FieldKind::Float, ConstValue::Float(0.5)),
            FieldValue::Float(0.5)
        );
        assert_eq!(
            read(FieldKind::Bool, ConstValue::Bool(true)),
            FieldValue::Bool(true)
        );
    }

    #[test]
    #[should_panic(expected = "a required input holds Unbound, not a number")]
    fn rejects_incompatible_required_values() {
        field_value(&FieldKind::Float, &DynamicValue::Unbound);
    }
}
