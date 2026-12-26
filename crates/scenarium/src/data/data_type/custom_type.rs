//! [`CustomType`]: a registered custom value type, its name and its disk codec.

use std::sync::Arc;

use common::Id;

use crate::data::codec::CustomValueCodec;
use crate::data::data_type::enum_type::{self, EnumVariant};

/// The id of a custom value type a [`DataType::Custom`](crate::DataType::Custom) names, and that
/// a [`CustomValue`](crate::CustomValue) reports.
pub type CustomTypeId = Id<CustomType>;

/// A custom value type a library registers: what the editor shows, the constants an input of it
/// takes in place of a wire, and the codec that writes its values to the disk cache, if any. A type
/// with no codec is not cached on disk.
#[derive(Clone, Debug)]
pub struct CustomType {
    name: String,
    /// The first is the default of an input that declares none.
    picks: Vec<EnumVariant>,
    codec: Option<Arc<dyn CustomValueCodec>>,
}

impl CustomType {
    /// A custom type named `name` with no disk codec.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            picks: Vec::new(),
            codec: None,
        }
    }

    /// A custom type named `name` whose values `codec` writes to the disk cache.
    pub fn with_codec(name: impl Into<String>, codec: Arc<dyn CustomValueCodec>) -> Self {
        Self {
            name: name.into(),
            picks: Vec::new(),
            codec: Some(codec),
        }
    }

    /// The constants an input of the type takes in place of a wire, as a config's presets.
    ///
    /// # Panics
    /// On an empty or a repeated name or label, as [`EnumType::new`](crate::EnumType::new).
    #[must_use]
    pub fn picks(mut self, picks: impl IntoIterator<Item = impl Into<EnumVariant>>) -> Self {
        self.picks = picks.into_iter().map(Into::into).collect();
        enum_type::check_variants(&self.picks);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn variants(&self) -> &[EnumVariant] {
        &self.picks
    }

    pub(crate) const fn codec(&self) -> Option<&Arc<dyn CustomValueCodec>> {
        self.codec.as_ref()
    }

    /// Whether `other` declares this same type: the same name, picks and codec instance. No
    /// path registers one type from two instances, as `lens` registers `Image` once. Refused:
    /// identity by the codec's `version()`, which two different codecs share.
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        self.name == other.name
            && self.picks == other.picks
            && match (&self.codec, &other.codec) {
                (None, None) => true,
                (Some(codec), Some(other)) => Arc::ptr_eq(codec, other),
                _ => false,
            }
    }
}
