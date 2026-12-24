//! [`FieldConfig`]: the `#[config]` of a field of a struct that derives `Introspect`.

use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::meta::ParseNestedMeta;
use syn::parse::Parse;
use syn::{Expr, Field, LitStr};

use crate::kind::Kind;

/// A field's `#[config(label = "…", help = "…", min = …, max = …)]`.
#[derive(Debug)]
pub(super) struct FieldConfig {
    pub(super) label: Option<LitStr>,
    pub(super) help: LitStr,
    pub(super) span: Option<Span>,
}

/// The closed ends a number is held between; no `max` leaves the upper end open.
#[derive(Debug)]
pub(super) struct Span {
    /// `Int` or `Float`, as the field.
    case: TokenStream2,
    min: Expr,
    max: Option<Expr>,
}

impl FieldConfig {
    /// The `#[config]` of `field`, a field of `kind`: a `help` every field states, and the ends
    /// only a number has.
    pub(super) fn parse(field: &Field, kind: &Kind) -> syn::Result<Self> {
        let (mut label, mut help, mut min, mut max) = (None, None::<LitStr>, None, None::<Expr>);
        for attr in &field.attrs {
            if !attr.path().is_ident("config") {
                continue;
            }
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("label") {
                    set(&mut label, &meta, "label")
                } else if meta.path.is_ident("help") {
                    set(&mut help, &meta, "help")
                } else if meta.path.is_ident("min") {
                    set(&mut min, &meta, "min")
                } else if meta.path.is_ident("max") {
                    set(&mut max, &meta, "max")
                } else {
                    Err(meta.error("expected `label`, `help`, `min` or `max`"))
                }
            })?;
        }
        let Some(help) = help.filter(|help| !help.value().is_empty()) else {
            return Err(syn::Error::new_spanned(
                field,
                "a field needs `#[config(help = \"…\")]`, the text a person reads of it",
            ));
        };
        let span = match (min, max) {
            (None, None) => None,
            (None, Some(max)) => {
                return Err(syn::Error::new_spanned(max, "a `max` needs a `min`"));
            }
            (Some(min), max) => {
                let Some(case) = kind.span_case() else {
                    return Err(syn::Error::new_spanned(
                        min,
                        "only a number has a `min` and a `max`",
                    ));
                };
                Some(Span { case, min, max })
            }
        };
        Ok(Self { label, help, span })
    }
}

/// Reads the value of `meta`, the key `key`, into `slot`, which holds one alone.
fn set<T: Parse>(slot: &mut Option<T>, meta: &ParseNestedMeta<'_>, key: &str) -> syn::Result<()> {
    if slot.is_some() {
        return Err(meta.error(format!("duplicate `{key}`")));
    }
    *slot = Some(meta.value()?.parse()?);
    Ok(())
}

impl Span {
    pub(super) fn tokens(&self) -> TokenStream2 {
        let Self { case, min, max } = self;
        let max = max.as_ref().map_or_else(
            || quote!(::core::option::Option::None),
            |max| quote!(::core::option::Option::Some(#max)),
        );
        quote!(::common::FieldSpan::#case { min: #min, max: #max })
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;
    use syn::{Field, parse_quote};

    use crate::field_config::FieldConfig;
    use crate::kind::Kind;

    fn parse(field: &Field) -> syn::Result<FieldConfig> {
        FieldConfig::parse(field, &Kind::of(&field.ty).unwrap())
    }

    /// A field states its help, and its label and span where it has them.
    #[test]
    fn a_field_reads_its_label_help_and_span() {
        let config = parse(&parse_quote! {
            #[config(label = "Share", help = "How much.", min = -1.0, max = 1.0)]
            share: f32
        })
        .unwrap();
        assert_eq!(config.label.unwrap().value(), "Share");
        assert_eq!(config.help.value(), "How much.");
        assert_eq!(
            config.span.unwrap().tokens().to_string(),
            quote!(::common::FieldSpan::Float {
                min: -1.0,
                max: ::core::option::Option::Some(1.0)
            })
            .to_string()
        );

        let floored = parse(&parse_quote!(#[config(help = "A count.", min = 1)] count: Option<u8>));
        let floored = floored.unwrap();
        assert!(floored.label.is_none());
        assert_eq!(
            floored.span.unwrap().tokens().to_string(),
            quote!(::common::FieldSpan::Int {
                min: 1,
                max: ::core::option::Option::None
            })
            .to_string()
        );
        let plain = parse(&parse_quote!(#[config(help = "On.")] on: bool)).unwrap();
        assert!(plain.span.is_none());
    }

    #[test]
    fn a_field_that_breaks_a_rule_is_refused_by_it() {
        let no_help = "a field needs `#[config(help = \"…\")]`, the text a person reads of it";
        let rows: [(Field, &str); 7] = [
            (parse_quote!(plain: u8), no_help),
            (parse_quote!(#[config(help = "")] empty: u8), no_help),
            (
                parse_quote!(#[config(help = "x", min = 0)] flag: bool),
                "only a number has a `min` and a `max`",
            ),
            (
                parse_quote!(#[config(help = "x", max = 9)] open: u8),
                "a `max` needs a `min`",
            ),
            (
                parse_quote!(#[config(help = "x", help = "y")] twice: u8),
                "duplicate `help`",
            ),
            (
                parse_quote!(#[config(help = "x", min = 0, min = 1)] twice: u8),
                "duplicate `min`",
            ),
            (
                parse_quote!(#[config(help = "x", step = 1)] other: u8),
                "expected `label`, `help`, `min` or `max`",
            ),
        ];
        for (field, message) in rows {
            let error = parse(&field).expect_err(message);
            assert_eq!(error.to_string(), message);
        }
    }
}
