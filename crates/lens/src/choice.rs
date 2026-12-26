//! [`Choice`]: a node input whose value is one of a set of named picks.

use common::IntrospectEnum;
use imaginarium::{BlendMode, Clamp};
use lumos::Framing;
use scenarium::{
    ConstValue, DataType, DynamicValue, EnumId, EnumType, EnumVariant, InputDecl, LibraryBuilder,
};

/// An enum a node takes as an input of its own, its default the pick a new node has.
pub trait Choice: IntrospectEnum + Default {
    const ID: EnumId = EnumId::literal(Self::TYPE_ID);
    const DATA_TYPE: DataType = DataType::Enum(Self::ID);

    fn register(library: &mut LibraryBuilder) {
        library.add_enum(
            Self::ID,
            enum_type(Self::DISPLAY_NAME, Self::VARIANTS, Self::LABELS),
        );
    }

    /// This pick as an input of the enum holds it.
    fn to_const(&self) -> ConstValue {
        ConstValue::Enum(self.to_variant().to_owned())
    }

    /// The pick a new node starts on.
    fn default_const() -> ConstValue {
        Self::default().to_const()
    }

    /// A required input named as the enum is.
    fn input(description: &str) -> InputDecl {
        InputDecl::required(Self::DISPLAY_NAME, Self::DATA_TYPE)
            .description(description)
            .default(Self::default_const())
    }

    fn of(value: &DynamicValue) -> Self {
        Self::from_variant(value.required_enum())
            .expect("the load and the edit gate admitted the pick among the enum's variants")
    }
}

impl Choice for BlendMode {}
impl Choice for Clamp {}
impl Choice for Framing {}

/// The enum type of a derived enum's name, variant names and labels, both lists in one order.
pub(crate) fn enum_type(name: &str, variants: &[&str], labels: &[&str]) -> EnumType {
    EnumType::new(name, self::variants(variants, labels))
}

/// Each variant name under its label, both lists in one order.
pub(crate) fn variants(names: &[&str], labels: &[&str]) -> impl Iterator<Item = EnumVariant> {
    names
        .iter()
        .zip(labels)
        .map(|(&name, &label)| EnumVariant::from((name, label)))
}
