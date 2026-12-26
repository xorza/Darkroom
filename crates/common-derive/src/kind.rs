//! [`Kind`]: what an introspected field is, and the tokens each derive emits for it.

use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::{Ident, LitStr, Type};

const REFUSED: &str = "an introspected field is an integer, a float, a `bool` or an enum that \
                       implements `IntrospectEnum`";

/// What a field holds, with the type a number or an enum is read back as.
#[derive(Debug)]
pub(super) enum Kind {
    Int(Type),
    Float(Type),
    Bool,
    Enum(Type),
}

impl Kind {
    /// The kind of `ty`, read from its last path segment: anything not a number or a `bool` is an
    /// enum, but for an `Option` and a `String`, which are refused by name.
    pub(super) fn of(ty: &Type) -> syn::Result<Self> {
        let refused = || syn::Error::new_spanned(ty, REFUSED);
        let Type::Path(path) = ty else {
            return Err(refused());
        };
        let segment = path.path.segments.last().ok_or_else(refused)?;
        Ok(match segment.ident.to_string().as_str() {
            "usize" | "u8" | "u16" | "u32" | "u64" | "u128" | "isize" | "i8" | "i16" | "i32"
            | "i64" | "i128" => Self::Int(ty.clone()),
            "f32" | "f64" => Self::Float(ty.clone()),
            "bool" => Self::Bool,
            "Option" | "String" => return Err(refused()),
            _ => Self::Enum(ty.clone()),
        })
    }

    /// The `FieldSpan` case the ends of this field are of, for a number.
    pub(super) fn span_case(&self) -> Option<TokenStream2> {
        match self {
            Self::Int(_) => Some(quote!(Int)),
            Self::Float(_) => Some(quote!(Float)),
            Self::Bool | Self::Enum(_) => None,
        }
    }

    pub(super) fn tokens(&self) -> TokenStream2 {
        match self {
            Self::Int(_) => quote!(::common::FieldKind::Int),
            Self::Float(_) => quote!(::common::FieldKind::Float),
            Self::Bool => quote!(::common::FieldKind::Bool),
            Self::Enum(ty) => {
                quote! {
                    ::common::FieldKind::Enum {
                        type_id: <#ty as ::common::IntrospectEnum>::TYPE_ID,
                        display_name: <#ty as ::common::IntrospectEnum>::DISPLAY_NAME,
                        variants: <#ty as ::common::IntrospectEnum>::VARIANTS,
                        labels: <#ty as ::common::IntrospectEnum>::LABELS,
                    }
                }
            }
        }
    }

    /// The default `FieldValue` of field `ident`, read from `d`, the `Default` instance in scope.
    pub(super) fn default_value(&self, ident: &Ident) -> TokenStream2 {
        match self {
            Self::Int(_) => quote! {
                ::common::FieldValue::Int(
                    <i64 as ::core::convert::TryFrom<_>>::try_from(d.#ident)
                        .expect("an integer field's default fits an i64")
                )
            },
            Self::Float(ty) => quote! {
                ::common::FieldValue::Float(
                    <#ty as ::common::IntrospectFloat>::into_field_value(d.#ident)
                )
            },
            Self::Bool => quote!(::common::FieldValue::Bool(d.#ident)),
            Self::Enum(_) => {
                quote!(::common::FieldValue::Enum(::std::string::ToString::to_string(
                    ::common::IntrospectEnum::to_variant(&d.#ident)
                )))
            }
        }
    }

    /// The field named `name`, read back from the `FieldValue` bound as `value`.
    pub(super) fn read(&self, name: &LitStr, value: &Ident) -> TokenStream2 {
        let (case, held, article) = match self {
            Self::Int(ty) => (
                "Int",
                quote! {
                    <#ty as ::core::convert::TryFrom<i64>>::try_from(*held).map_err(|_| {
                        ::common::IntrospectError::Integer {
                            field: #name,
                            value: *held,
                            target: ::core::stringify!(#ty),
                        }
                    })?
                },
                "an integer",
            ),
            Self::Float(ty) => (
                "Float",
                quote!(<#ty as ::common::IntrospectFloat>::from_field_value(#name, *held)?),
                "a float",
            ),
            Self::Bool => ("Bool", quote!(*held), "a bool"),
            Self::Enum(ty) => (
                "Enum",
                quote! {
                    match <#ty as ::common::IntrospectEnum>::from_variant(held) {
                        ::core::option::Option::Some(variant) => variant,
                        ::core::option::Option::None => ::core::panic!(
                            "field `{}` holds {held:?}, no variant of {}",
                            #name,
                            ::core::stringify!(#ty),
                        ),
                    }
                },
                "a variant",
            ),
        };
        let case = format_ident!("{case}");
        quote! {
            match #value {
                ::common::FieldValue::#case(held) => #held,
                other => ::core::panic!("field `{}` holds {other:?}, not {}", #name, #article),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use syn::{Type, parse_quote};

    use crate::kind::{Kind, REFUSED};

    /// Each field type classifies by its last path segment; a type the derive cannot reflect is
    /// refused with the types it takes.
    #[test]
    fn of_classifies_each_field_type() {
        let kind = |ty: Type| Kind::of(&ty).expect("the type is reflected");
        assert!(matches!(
            kind(parse_quote!(u32)),
            Kind::Int(ty) if ty == parse_quote!(u32)
        ));
        assert!(matches!(
            kind(parse_quote!(::core::primitive::f64)),
            Kind::Float(ty) if ty == parse_quote!(::core::primitive::f64)
        ));
        assert!(matches!(kind(parse_quote!(bool)), Kind::Bool));
        assert!(matches!(
            kind(parse_quote!(crate::Mode)),
            Kind::Enum(ty) if ty == parse_quote!(crate::Mode)
        ));

        let refusals: [Type; 5] = [
            parse_quote!(&str),
            parse_quote!([u8; 4]),
            parse_quote!(String),
            parse_quote!(Option<u8>),
            parse_quote!(std::option::Option<Mode>),
        ];
        for ty in refusals {
            let error = Kind::of(&ty).expect_err("the type is refused");
            assert_eq!(error.to_string(), REFUSED);
        }
    }
}
