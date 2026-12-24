//! [`DataType`]: what a port accepts, a small value of ids into the library's registry.
//!
//! # Decisions
//!
//! - **A type names what it accepts and holds ids alone.** A scalar, a directory, or a reference
//!   into the [`Library`](crate::Library)'s registry: an enum, a custom type or a file kind. As
//!   MaterialX, whose types are `typedef` elements of the library, a port's `type` being a
//!   typedef's name and `filename` one of them
//!   ([specification](https://github.com/AcademySoftwareFoundation/MaterialX/blob/main/documents/Specification/MaterialX.Specification.md)).
//!   Refused: a dialog's mode and extension list inside the type behind an `Arc`, which a
//!   document then serializes, copying the list once per port.
//! - **A file type is a registered file kind and a mode.** The mode decides the kind of value,
//!   one path or several, and the dialog that picks it; the kind decides which files it holds.
//!   The kind is registered, not the whole file type, so "Image" is one entry for the port that
//!   opens one, the port that opens several and the port that saves; a kind with no extensions
//!   is every file. As Apple's type identifiers, each a registered id with its extensions
//!   ([uniform type identifiers](https://developer.apple.com/documentation/uniformtypeidentifiers)).
//! - **Each kind of registered type has its own id type and its own table**, so the variant in a
//!   type and the entry in the registry cannot disagree. Refused: one `TypeId` for all, which
//!   needed an assert at each registration that the two agree.

pub(crate) mod custom_type;
pub(crate) mod enum_type;
pub(crate) mod file_kind;
pub(crate) mod type_ref;

use serde::{Deserialize, Serialize};

use crate::data::const_value::ConstValue;
use crate::data::data_type::custom_type::CustomTypeId;
use crate::data::data_type::enum_type::EnumId;
use crate::data::data_type::file_kind::FileKindId;

/// How a file port takes its value: the kind of value it holds, and the dialog that picks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileMode {
    /// One file that exists.
    Open,
    /// One or more files that exist.
    OpenMany,
    /// One file to write, which may not exist yet.
    Save,
}

impl FileMode {
    /// Whether a value of this mode is a list of paths rather than one.
    pub const fn holds_many(self) -> bool {
        matches!(self, Self::OpenMany)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum DataType {
    Any,
    Float,
    Int,
    Bool,
    String,
    /// A directory.
    Dir,
    /// A file of a registered kind, taken as `mode` says.
    File {
        kind: FileKindId,
        mode: FileMode,
    },
    Custom(CustomTypeId),
    Enum(EnumId),
}

impl DataType {
    /// The zero of a scalar or a path type: the half of
    /// [`Library::type_default`](crate::Library::type_default) a type answers alone.
    pub(crate) const fn default_value(self) -> Option<ConstValue> {
        Some(match self {
            Self::Float => ConstValue::Float(0.0),
            Self::Int => ConstValue::Int(0),
            Self::Bool => ConstValue::Bool(false),
            Self::String => ConstValue::String(String::new()),
            Self::File { mode, .. } if mode.holds_many() => ConstValue::FsPaths(Vec::new()),
            Self::Dir | Self::File { .. } => ConstValue::FsPath(String::new()),
            Self::Any | Self::Custom(_) | Self::Enum(_) => return None,
        })
    }

    /// Whether a value of this type is one path or several.
    pub(crate) const fn is_path(self) -> bool {
        matches!(self, Self::Dir | Self::File { .. })
    }

    /// Whether this type references a registry entry under the nil id, which names nothing.
    pub(crate) const fn has_nil_id(self) -> bool {
        match self {
            Self::File { kind, .. } => kind.is_nil(),
            Self::Custom(type_id) => type_id.is_nil(),
            Self::Enum(enum_id) => enum_id.is_nil(),
            Self::Any | Self::Float | Self::Int | Self::Bool | Self::String | Self::Dir => false,
        }
    }

    /// Whether a value of type `source` may feed a port of type `self`: the **wire** half of the
    /// compile-boundary gate (the **literal** half is `accepts_const`). Looser than equality: an
    /// `Any` input accepts everything, the three scalar kinds form one coercion class, and a file
    /// feeds a file input of the same kind of value whose kind holds every file the source's does.
    ///
    /// Only a [`Library`](crate::Library) knows what a file kind holds, so the caller answers
    /// `within(source_kind, input_kind)`.
    pub(crate) fn compatible_with(
        self,
        source: Self,
        within: impl FnOnce(FileKindId, FileKindId) -> bool,
    ) -> bool {
        match (self, source) {
            (Self::Any, _) => true,
            (input, source) if input.is_numeric_scalar() && source.is_numeric_scalar() => true,
            (
                Self::File { kind, mode },
                Self::File {
                    kind: source_kind,
                    mode: source_mode,
                },
            ) => mode.holds_many() == source_mode.holds_many() && within(source_kind, kind),
            (input, source) => input == source,
        }
    }

    /// The scalar coercion class: `Float`/`Int`/`Bool` are one kind to a runtime read, since
    /// [`as_f64`](ConstValue::as_f64), [`as_i64`](ConstValue::as_i64) and
    /// [`as_bool`](ConstValue::as_bool) convert freely. [`ConstValue::is_numeric_scalar`] is the
    /// value side.
    const fn is_numeric_scalar(self) -> bool {
        matches!(self, Self::Float | Self::Int | Self::Bool)
    }

    /// Whether `value` is a well-formed literal for a port declared `self`: the table both const
    /// gates read, which differ in two arms:
    ///
    /// - **Scalars.** [`Strictness::Authored`] takes the whole coercion class, as permissive as
    ///   the runtime read: every scalar but a float with no integer on an `Int` port.
    ///   [`Strictness::Declared`] demands the exact kind, so a `Bool` default on an `Int` port is
    ///   caught at registration.
    /// - **Enums.** A literal is a variant *name*; only a [`Library`](crate::Library) knows
    ///   whether it is registered, so the caller supplies `enum_variant`. Declaration time has no
    ///   registry yet and passes `|_, _| true`; `LibraryBuilder::build` checks defaults later.
    ///
    /// A path is checked for its kind of value alone (one or several), not its extension, which
    /// varies in case and may be absent. A `Custom` port has no literal form; `Any` takes
    /// anything.
    pub(crate) fn accepts_const(
        self,
        value: &ConstValue,
        strictness: Strictness,
        enum_variant: impl FnOnce(EnumId, &str) -> bool,
    ) -> bool {
        match self {
            Self::Any => true,
            Self::Float | Self::Int | Self::Bool => match strictness {
                Strictness::Authored if self == Self::Int => value.as_i64().is_some(),
                Strictness::Authored => value.is_numeric_scalar(),
                Strictness::Declared => matches!(
                    (self, value),
                    (Self::Float, ConstValue::Float(_))
                        | (Self::Int, ConstValue::Int(_))
                        | (Self::Bool, ConstValue::Bool(_))
                ),
            },
            Self::String => matches!(value, ConstValue::String(_)),
            Self::File { mode, .. } if mode.holds_many() => {
                matches!(value, ConstValue::FsPaths(_))
            }
            Self::Dir | Self::File { .. } => matches!(value, ConstValue::FsPath(_)),
            Self::Enum(enum_id) => {
                matches!(value, ConstValue::Enum(name) if enum_variant(enum_id, name))
            }
            Self::Custom(_) => false,
        }
    }
}

/// Which const gate is asking [`DataType::accepts_const`]: a programmer's *declaration* before any
/// document exists, or a user's authored *literal* against the library a run will use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Strictness {
    /// A declared default, at registration: a func's, or an interface's.
    Declared,
    /// A document's authored `Const`, at compile.
    Authored,
}

#[cfg(test)]
mod tests;
