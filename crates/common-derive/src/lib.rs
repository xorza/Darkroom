//! The derives of `common`: `Introspect` and `IntrospectEnum`, below, and `JsonSchema`, in
//! `json_schema`.
//!
//! `#[derive(Introspect)]` generates `impl common::Introspect` (see `common::introspect`): the
//! `TYPE_ID` and `DISPLAY_NAME` the type-level `#[config(type_id = "…", name = "…")]` gives,
//! `fields()` (a `common::FieldDesc` per struct field) and `from_fields()`, which rebuilds `Self`
//! from one `common::FieldValue` per field, checking numeric conversions.
//!
//! Field types map to a `common::FieldKind`: integers → `Int`, floats → `Float`, `bool` → `Bool`,
//! anything else → an enum (the type must impl `common::IntrospectEnum`), but for an `Option` and a
//! `String`, which are refused. `#[config(label = "…")]` on a field or an enum variant overrides the
//! auto label, its name in words. A field states what a person reads of it,
//! `#[config(help = "…")]`, and a number the closed ends it lies between, `min = …, max = …`, the
//! `max` left out where nothing bounds it. A type's display name is its own name in words
//! (`BlendMode` → `Blend Mode`), which `name` overrides on either derive. The enum derive requires
//! a stable `#[config(type_id = "…")]` UUID and owns the variant strings itself, with no
//! `Display`/`FromStr` and no derive crate beyond this one, so any crate that depends on `common`
//! can describe its own config types.

mod field_config;
mod json_schema;
mod kind;
mod type_identity;
mod words;

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::ext::IdentExt as _;
use syn::{Attribute, Data, DeriveInput, Fields, Ident, LitStr, parse_macro_input};

use crate::field_config::FieldConfig;
use crate::kind::Kind;
use crate::type_identity::{Derive, TypeIdentity};

#[proc_macro_derive(Introspect, attributes(config))]
pub fn derive_introspect(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand(&input).unwrap_or_else(|err| err.to_compile_error().into())
}

fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    let ident = &input.ident;
    let TypeIdentity {
        type_id,
        name: display_name,
    } = TypeIdentity::parse(input, Derive::Introspect)?;
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            ident,
            "Introspect is only for structs",
        ));
    };
    let Fields::Named(named) = &data.fields else {
        return Err(syn::Error::new_spanned(
            ident,
            "Introspect requires named fields",
        ));
    };

    let mut descs = Vec::new();
    let mut held = Vec::new();
    let mut builders = Vec::new();
    for (idx, field) in named.named.iter().enumerate() {
        let ident = field.ident.as_ref().expect("named field");
        let name = LitStr::new(&ident.unraw().to_string(), ident.span());
        let kind = Kind::of(&field.ty)?;
        let config = FieldConfig::parse(field, &kind)?;
        descs.push(desc(ident, &name, &config, &kind));
        let value = format_ident!("v{idx}");
        let read = kind.read(&name, &value);
        builders.push(quote!(#ident: #read));
        held.push(value);
    }
    let count = held.len();

    Ok(quote! {
        impl ::common::Introspect for #ident {
            const TYPE_ID: &'static str = #type_id;
            const DISPLAY_NAME: &'static str = #display_name;

            fn fields() -> ::std::vec::Vec<::common::FieldDesc> {
                let d = <Self as ::core::default::Default>::default();
                ::std::vec![ #(#descs),* ]
            }

            fn from_fields(
                values: &[::common::FieldValue],
            ) -> ::core::result::Result<Self, ::common::IntrospectError> {
                let [ #(#held),* ] = values else {
                    ::core::panic!(
                        "`{}` has {} fields, given {}",
                        ::core::stringify!(#ident),
                        #count,
                        values.len(),
                    );
                };
                ::core::result::Result::Ok(Self { #(#builders),* })
            }
        }
    }
    .into())
}

/// `#[derive(JsonSchema)]`: the schema `common::json_schema` describes, from `serde` attributes
/// and doc comments.
#[proc_macro_derive(JsonSchema)]
pub fn derive_json_schema(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    json_schema::expand(&input)
        .unwrap_or_else(|err| err.to_compile_error())
        .into()
}

/// Derives `IntrospectEnum` for fieldless enums. Saved documents use `snake_case` variant names,
/// independent of `Display` and other derives. Renaming a variant changes its persisted value.
#[proc_macro_derive(IntrospectEnum, attributes(config))]
pub fn derive_introspect_enum(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand_enum(&input).unwrap_or_else(|err| err.to_compile_error().into())
}

fn expand_enum(input: &DeriveInput) -> syn::Result<TokenStream> {
    let ident = &input.ident;
    let TypeIdentity {
        type_id,
        name: display_name,
    } = TypeIdentity::parse(input, Derive::IntrospectEnum)?;
    let Data::Enum(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            ident,
            "IntrospectEnum is only for enums",
        ));
    };
    let mut variants = Vec::new();
    let mut names = Vec::new();
    let mut labels = Vec::new();
    for variant in &data.variants {
        if !matches!(variant.fields, Fields::Unit) {
            return Err(syn::Error::new_spanned(
                &variant.ident,
                "IntrospectEnum requires fieldless (unit) variants",
            ));
        }
        let ident = variant.ident.unraw().to_string();
        let name = words::snake_case(&ident);
        let label = variant_label(&variant.attrs)?.unwrap_or_else(|| words::title_case(&ident));
        variants.push(&variant.ident);
        names.push(LitStr::new(&name, variant.ident.span()));
        labels.push(LitStr::new(&label, variant.ident.span()));
    }

    Ok(quote! {
        impl ::common::IntrospectEnum for #ident {
            const TYPE_ID: &'static str = #type_id;
            const DISPLAY_NAME: &'static str = #display_name;
            const ALL: &'static [Self] = &[ #(Self::#variants),* ];
            const VARIANTS: &'static [&'static str] = &[ #(#names),* ];
            const LABELS: &'static [&'static str] = &[ #(#labels),* ];

            fn to_variant(&self) -> &'static str {
                match self {
                    #( Self::#variants => #names ),*
                }
            }

            fn from_variant(name: &str) -> ::std::option::Option<Self> {
                match name {
                    #( #names => ::core::option::Option::Some(Self::#variants), )*
                    _ => ::core::option::Option::None,
                }
            }
        }
    }
    .into())
}

/// The `#[config(label = "…")]` among a variant's attributes, if it has one.
fn variant_label(attrs: &[Attribute]) -> syn::Result<Option<String>> {
    let mut label = None;
    for attr in attrs {
        if !attr.path().is_ident("config") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if !meta.path.is_ident("label") {
                return Err(meta.error("expected `label`"));
            }
            if label.is_some() {
                return Err(meta.error("duplicate `label`"));
            }
            label = Some(meta.value()?.parse::<LitStr>()?.value());
            Ok(())
        })?;
    }
    Ok(label)
}

/// The field's `FieldDesc`; `d`, the `Default` instance, is in scope at the call site.
fn desc(ident: &Ident, name: &LitStr, config: &FieldConfig, kind: &Kind) -> TokenStream2 {
    let label = config
        .label
        .as_ref()
        .map_or_else(|| prettify(&name.value()), LitStr::value);
    let help = &config.help;
    let span = config.span.as_ref().map_or_else(
        || quote!(::core::option::Option::None),
        |span| {
            let span = span.tokens();
            quote!(::core::option::Option::Some(#span))
        },
    );
    let field_kind = kind.tokens();
    let default = kind.default_value(ident);
    quote! {
        ::common::FieldDesc {
            name: #name,
            label: #label,
            help: #help,
            kind: #field_kind,
            span: #span,
            default: #default,
        }
    }
}

/// A field's name title-cased, its label.
fn prettify(name: &str) -> String {
    name.split('_')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            let first = chars.next().unwrap_or_default().to_uppercase();
            format!("{first}{}", chars.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use syn::{DeriveInput, parse_quote};

    use crate::{prettify, variant_label};

    /// A variant names its label once, with `label` and nothing else.
    #[test]
    fn variant_label_reads_one_label() {
        let variant = |input: DeriveInput| match input.data {
            syn::Data::Enum(data) => data.variants.into_iter().next().unwrap(),
            _ => unreachable!("the fixtures are enums"),
        };
        let labelled =
            variant(parse_quote! { enum Mode { #[config(label = "Auto STF")] AutoStf } });
        assert_eq!(
            variant_label(&labelled.attrs).unwrap().as_deref(),
            Some("Auto STF")
        );
        let plain = variant(parse_quote! { enum Mode { AutoStf } });
        assert_eq!(variant_label(&plain.attrs).unwrap(), None);
        for (input, message) in [
            (
                parse_quote! { enum Mode { #[config(name = "x")] A } },
                "expected `label`",
            ),
            (
                parse_quote! { enum Mode { #[config(label = "x", label = "y")] A } },
                "duplicate `label`",
            ),
        ] {
            let error = variant_label(&variant(input).attrs).unwrap_err();
            assert_eq!(error.to_string(), message);
        }
    }

    #[test]
    fn prettify_title_cases_each_word() {
        assert_eq!(prettify("tile_size"), "Tile Size");
        assert_eq!(prettify("limit"), "Limit");
        assert_eq!(prettify("a__b_"), "A B");
        assert_eq!(prettify(""), "");
    }
}
