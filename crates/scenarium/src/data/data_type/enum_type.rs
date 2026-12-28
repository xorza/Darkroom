//! [`EnumType`]: a registered enum, its name and its variants.

use std::sync::Arc;

use common::Id;

/// The id of an enum a [`DataType::Enum`](crate::DataType::Enum) names.
pub type EnumId = Id<EnumType>;

/// An enum a library registers: the name and labels the editor shows, and the variant names a
/// literal of it may hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumType {
    name: String,
    variants: Vec<EnumVariant>,
}

/// One variant of an [`EnumType`], or one pick of a [`CustomType`](crate::CustomType). The label
/// sits here and not on a port, as every port of the type shows the same one and a document that
/// exposes a port would keep it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumVariant {
    /// What a literal, and so a file, holds. Shared, so a widget keeps the pick it stands for
    /// without a copy in each frame.
    pub name: Arc<str>,
    /// What the editor shows.
    pub label: String,
}

/// A variant labelled by its name.
impl From<&str> for EnumVariant {
    fn from(name: &str) -> Self {
        Self::from((name, name))
    }
}

/// A variant labelled by its name.
impl From<String> for EnumVariant {
    fn from(name: String) -> Self {
        Self {
            name: Arc::from(name.as_str()),
            label: name,
        }
    }
}

/// `(name, label)`.
impl From<(&str, &str)> for EnumVariant {
    fn from((name, label): (&str, &str)) -> Self {
        Self {
            name: Arc::from(name),
            label: label.to_owned(),
        }
    }
}

impl EnumType {
    /// An enum named `name` of the variants `variants`, in order.
    ///
    /// # Panics
    /// On an empty or a repeated name or label, as [`FileKind::new`](crate::FileKind::new) on an
    /// extension: a literal names a variant by its name alone, and a person picks one by its label.
    pub fn new(
        name: impl Into<String>,
        variants: impl IntoIterator<Item = impl Into<EnumVariant>>,
    ) -> Self {
        Self::named(name.into(), variants.into_iter().map(Into::into).collect())
    }

    fn named(name: String, variants: Vec<EnumVariant>) -> Self {
        check_variants(&variants);
        Self { name, variants }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn variants(&self) -> &[EnumVariant] {
        &self.variants
    }
}

/// Hold `variants`, an enum's or a custom type's picks, to the rule of a literal, which names one
/// by its name alone, and of a person, who picks one by its label.
///
/// # Panics
/// On an empty or a repeated name or label.
pub(super) fn check_variants(variants: &[EnumVariant]) {
    for (idx, EnumVariant { name, label }) in variants.iter().enumerate() {
        let before = &variants[..idx];
        assert!(!name.is_empty(), "a variant's name is not empty");
        assert!(!label.is_empty(), "a variant's label is not empty");
        assert!(
            before.iter().all(|other| other.name != *name),
            "the variant {name:?} is listed twice"
        );
        assert!(
            before.iter().all(|other| other.label != *label),
            "two variants are labelled {label:?}"
        );
    }
}

#[cfg(test)]
mod tests {
    use std::panic;

    use crate::data::data_type::custom_type::CustomType;
    use crate::data::data_type::enum_type::EnumType;

    /// An enum keeps its variants in order, each under its label, a bare name's its own; an empty
    /// or a repeated name or label is refused, a custom type's picks' too.
    #[test]
    fn an_enum_refuses_an_empty_or_a_repeated_variant() {
        let pairs = |modes: &EnumType| -> Vec<(String, String)> {
            let variants = modes.variants().iter().cloned();
            variants.map(|v| (v.name.to_string(), v.label)).collect()
        };
        let pair = |name: &str, label: &str| (name.to_owned(), label.to_owned());
        assert_eq!(
            pairs(&EnumType::new("Mode", ["Fast", "Exact"])),
            [pair("Fast", "Fast"), pair("Exact", "Exact")]
        );
        assert_eq!(
            pairs(&EnumType::new("Mode", ["Fast".to_owned()])),
            [pair("Fast", "Fast")]
        );
        let labelled = EnumType::new("Mode", [("fast", "Fast"), ("exact", "To the Bit")]);
        assert_eq!(
            pairs(&labelled),
            [pair("fast", "Fast"), pair("exact", "To the Bit")]
        );

        for variants in [
            &[("a", "A"), ("", "B")][..],
            &[("a", "A"), ("b", "")],
            &[("a", "A"), ("b", "B"), ("a", "C")],
            &[("a", "A"), ("b", "B"), ("c", "A")],
        ] {
            let refused =
                |make: &dyn Fn()| panic::catch_unwind(panic::AssertUnwindSafe(make)).is_err();
            let variants = || variants.iter().copied();
            assert!(refused(&|| drop(EnumType::new("Mode", variants()))));
            assert!(refused(&|| drop(
                CustomType::new("Config").picks(variants())
            )));
        }
    }
}
