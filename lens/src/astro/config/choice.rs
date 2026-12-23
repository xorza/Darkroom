//! [`Choice`]: a node input whose value is one of a set of named picks.

use common::IntrospectEnum;
use lumos::Framing;
use scenarium::{
    ConstValue, DataType, DynamicValue, EnumId, EnumType, InputDecl, LibraryBuilder, ValueVariant,
};

/// An enum a node takes as an input of its own, its default the pick a new node has.
pub(crate) trait Choice: IntrospectEnum + Default {
    const ID: EnumId = EnumId::literal(Self::TYPE_ID);

    fn register(library: &mut LibraryBuilder) {
        library.add_enum(
            Self::ID,
            EnumType::new(Self::DISPLAY_NAME, Self::VARIANTS.iter().copied()),
        );
    }

    /// The input, named as the enum is.
    fn input(description: &str) -> InputDecl {
        let variants = Self::VARIANTS
            .iter()
            .zip(Self::LABELS)
            .map(|(&variant, &label)| {
                ValueVariant::new(label, ConstValue::Enum(variant.to_owned()))
            })
            .collect();
        InputDecl::required(Self::DISPLAY_NAME, DataType::Enum(Self::ID))
            .description(description)
            .variants(variants)
            .default(ConstValue::Enum(Self::default().to_variant().to_owned()))
    }

    fn of(value: &DynamicValue) -> Self {
        Self::from_variant(value.required_enum())
            .expect("the load and the edit gate admitted the pick among the enum's variants")
    }
}

impl Choice for Framing {}
