//! `#[derive(JsonSchema)]`: a type's schema as serde's derive reads it.

use proc_macro2::TokenStream;
use quote::quote;
use syn::ext::IdentExt as _;
use syn::{
    Attribute, Data, DeriveInput, Expr, ExprLit, Field, Fields, FieldsNamed, Lit, LitStr, Meta,
    Variant,
};

/// The `impl common::JsonSchema` of `input`: a struct with named fields, or an enum in serde's
/// external tagging.
pub(crate) fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    let ident = &input.ident;
    if let Some(generic) = input.generics.params.first() {
        return Err(syn::Error::new_spanned(
            generic,
            "JsonSchema takes no generic type, whose schema has no one name",
        ));
    }
    let definition = match &input.data {
        Data::Struct(data) => {
            refuse_serde(&input.attrs)?;
            let Fields::Named(fields) = &data.fields else {
                return Err(syn::Error::new_spanned(
                    ident,
                    "JsonSchema requires a struct's fields to be named",
                ));
            };
            object(fields)?
        }
        Data::Enum(data) => {
            let case = Case::of(&input.attrs)?;
            let mut names = Vec::new();
            let mut others = Vec::new();
            for variant in &data.variants {
                match variant_schema(variant, case)? {
                    VariantSchema::Name(name) => names.push(name),
                    VariantSchema::Own(schema) => others.push(schema),
                }
            }
            quote!(::common::json_schema::Schema::variants(
                ::std::vec![ #(#names),* ],
                ::std::vec![ #(#others),* ],
            ))
        }
        Data::Union(_) => {
            return Err(syn::Error::new_spanned(
                ident,
                "JsonSchema is only for structs and enums",
            ));
        }
    };
    let name = LitStr::new(&ident.unraw().to_string(), ident.span());
    let description = description(&input.attrs)?;
    Ok(quote! {
        impl ::common::JsonSchema for #ident {
            fn define(defs: &mut ::common::json_schema::Definitions) -> ::common::json_schema::Schema {
                #definition.described(#description)
            }

            fn schema(defs: &mut ::common::json_schema::Definitions) -> ::common::json_schema::Schema {
                defs.refer::<Self>(#name)
            }
        }
    })
}

/// How serde spells an enum's variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Case {
    AsWritten,
    Snake,
}

impl Case {
    /// The case the container attributes `attrs` give: `rename_all = "snake_case"`, or none.
    fn of(attrs: &[Attribute]) -> syn::Result<Self> {
        let mut case = Self::AsWritten;
        for attr in serde_attrs(attrs) {
            attr.parse_nested_meta(|meta| {
                if !meta.path.is_ident("rename_all") {
                    return Err(meta.error(UNKNOWN));
                }
                let spelled: LitStr = meta.value()?.parse()?;
                if spelled.value() != "snake_case" {
                    return Err(syn::Error::new_spanned(spelled, UNKNOWN));
                }
                case = Self::Snake;
                Ok(())
            })?;
        }
        Ok(case)
    }

    /// `variant` as serde writes it: its `snake_case` puts an underscore before every capital past
    /// the first, an acronym's included, where the persisted names of `IntrospectEnum` keep an
    /// acronym whole.
    fn spell(self, variant: &str) -> String {
        match self {
            Self::AsWritten => variant.to_owned(),
            Self::Snake => {
                let mut out = String::with_capacity(variant.len() + 4);
                for (i, c) in variant.char_indices() {
                    if i > 0 && c.is_uppercase() {
                        out.push('_');
                    }
                    out.push(c.to_ascii_lowercase());
                }
                out
            }
        }
    }
}

/// What a `serde` attribute the derive does not read is refused with.
const UNKNOWN: &str = "JsonSchema does not know this `serde` attribute, so the schema would not be \
                       what is parsed";

/// One variant's part of its enum's schema.
#[derive(Debug)]
enum VariantSchema {
    /// The name alone, of a variant with no data and no doc.
    Name(LitStr),
    /// The tokens of a schema of its own.
    Own(TokenStream),
}

fn variant_schema(variant: &Variant, case: Case) -> syn::Result<VariantSchema> {
    refuse_serde(&variant.attrs)?;
    let name = LitStr::new(
        &case.spell(&variant.ident.unraw().to_string()),
        variant.ident.span(),
    );
    let doc = doc(&variant.attrs)?;
    let schema = match &variant.fields {
        Fields::Unit if doc.is_none() => return Ok(VariantSchema::Name(name)),
        Fields::Unit => quote!(::common::json_schema::Schema::new(
            ::common::json_schema::Shape::Name(#name)
        )),
        Fields::Unnamed(fields) if fields.unnamed.len() == 1 => {
            let field = &fields.unnamed[0];
            refuse_serde(&field.attrs)?;
            let ty = &field.ty;
            quote!(::common::json_schema::Schema::tagged(
                #name,
                <#ty as ::common::JsonSchema>::schema(defs),
            ))
        }
        Fields::Unnamed(fields) => {
            return Err(syn::Error::new_spanned(
                fields,
                "JsonSchema takes one unnamed field; name several",
            ));
        }
        Fields::Named(fields) => {
            let data = object(fields)?;
            quote!(::common::json_schema::Schema::tagged(#name, #data))
        }
    };
    let description = description(&variant.attrs)?;
    Ok(VariantSchema::Own(quote!(#schema.described(#description))))
}

/// The schema of an object of `fields`, which takes other properties, as serde does.
fn object(fields: &FieldsNamed) -> syn::Result<TokenStream> {
    let properties = fields
        .named
        .iter()
        .map(property)
        .collect::<syn::Result<Vec<_>>>()?;
    Ok(quote!(::common::json_schema::Schema::new(
        ::common::json_schema::Shape::Object(::common::json_schema::ObjectShape {
            properties: ::std::vec![ #(#properties),* ],
            closed: false,
        })
    )))
}

fn property(field: &Field) -> syn::Result<TokenStream> {
    let ident = field.ident.as_ref().expect("named field");
    let name = LitStr::new(&ident.unraw().to_string(), ident.span());
    let ty = &field.ty;
    let required = if has_default(&field.attrs)? {
        quote!(false)
    } else {
        quote!(!<#ty as ::common::JsonSchema>::OPTIONAL)
    };
    let description = description(&field.attrs)?;
    Ok(quote!(::common::json_schema::Property {
        name: #name,
        schema: <#ty as ::common::JsonSchema>::schema(defs).described(#description),
        required: #required,
    }))
}

/// Whether a field's attributes hold `#[serde(default)]`, the one `serde` attribute a field takes.
fn has_default(attrs: &[Attribute]) -> syn::Result<bool> {
    let mut default = false;
    for attr in serde_attrs(attrs) {
        attr.parse_nested_meta(|meta| {
            if !meta.path.is_ident("default") || meta.input.peek(syn::Token![=]) {
                return Err(meta.error(UNKNOWN));
            }
            default = true;
            Ok(())
        })?;
    }
    Ok(default)
}

/// An error for any `serde` attribute among `attrs`.
fn refuse_serde(attrs: &[Attribute]) -> syn::Result<()> {
    match serde_attrs(attrs).next() {
        Some(attr) => Err(syn::Error::new_spanned(attr, UNKNOWN)),
        None => Ok(()),
    }
}

fn serde_attrs(attrs: &[Attribute]) -> impl Iterator<Item = &Attribute> {
    attrs.iter().filter(|attr| attr.path().is_ident("serde"))
}

/// The tokens of the `Option<&'static str>` the doc comment among `attrs` is.
fn description(attrs: &[Attribute]) -> syn::Result<TokenStream> {
    Ok(doc(attrs)?.map_or_else(
        || quote!(::core::option::Option::None),
        |doc| quote!(::core::option::Option::Some(#doc)),
    ))
}

/// The doc comment among `attrs`, each line trimmed.
fn doc(attrs: &[Attribute]) -> syn::Result<Option<String>> {
    let mut lines = Vec::new();
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("doc")) {
        // `#[doc(hidden)]` and its like are no text.
        let Meta::NameValue(meta) = &attr.meta else {
            continue;
        };
        let Expr::Lit(ExprLit {
            lit: Lit::Str(line),
            ..
        }) = &meta.value
        else {
            return Err(syn::Error::new_spanned(
                &meta.value,
                "JsonSchema reads a doc comment that is plain text",
            ));
        };
        lines.push(line.value().trim().to_owned());
    }
    let doc = lines.join("\n").trim().to_owned();
    Ok((!doc.is_empty()).then_some(doc))
}

#[cfg(test)]
mod tests {
    use syn::{DeriveInput, parse_quote};

    use crate::json_schema::{Case, UNKNOWN, expand};

    /// serde's `snake_case` splits before every capital past the first; with no `rename_all` a
    /// variant keeps its own spelling.
    #[test]
    fn variants_are_spelled_as_serde_spells_them() {
        for (variant, snake) in [
            ("Hover", "hover"),
            ("LoseDevice", "lose_device"),
            ("OpenURL", "open_u_r_l"),
        ] {
            assert_eq!(Case::Snake.spell(variant), snake);
            assert_eq!(Case::AsWritten.spell(variant), variant);
        }
    }

    /// Each attribute and shape whose schema would not be what serde parses is a compile error.
    #[test]
    fn what_the_schema_cannot_state_is_refused() {
        let cases: [(DeriveInput, &str); 11] = [
            (
                parse_quote! { #[serde(deny_unknown_fields)] struct A { a: u32 } },
                UNKNOWN,
            ),
            (
                parse_quote! { #[serde(rename_all = "snake_case")] struct A { a: u32 } },
                UNKNOWN,
            ),
            (
                parse_quote! { struct A { #[serde(rename = "b")] a: u32 } },
                UNKNOWN,
            ),
            (
                parse_quote! { struct A { #[serde(default = "one")] a: u32 } },
                UNKNOWN,
            ),
            (
                parse_quote! { #[serde(tag = "kind")] enum A { B } },
                UNKNOWN,
            ),
            (
                parse_quote! { #[serde(rename_all = "kebab-case")] enum A { B } },
                UNKNOWN,
            ),
            (parse_quote! { enum A { #[serde(skip)] B } }, UNKNOWN),
            (
                parse_quote! { struct A(u32); },
                "JsonSchema requires a struct's fields to be named",
            ),
            (
                parse_quote! { enum A { B(u32, u32) } },
                "JsonSchema takes one unnamed field; name several",
            ),
            (
                parse_quote! { struct A<T> { a: T } },
                "JsonSchema takes no generic type, whose schema has no one name",
            ),
            (
                parse_quote! { union A { a: u32 } },
                "JsonSchema is only for structs and enums",
            ),
        ];
        for (input, message) in cases {
            assert_eq!(expand(&input).unwrap_err().to_string(), message);
        }
        let taken: DeriveInput = parse_quote! {
            #[serde(rename_all = "snake_case")]
            enum A { B { #[serde(default)] c: u32 }, D }
        };
        assert!(expand(&taken).is_ok());
    }
}
