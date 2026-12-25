//! `#[derive(Reflect)]` for `engine-core`.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::ext::IdentExt;
use syn::{
    parse_macro_input, Data, DeriveInput, Error, Fields, GenericArgument, Ident, PathArguments,
    PathSegment, Type,
};

/// Implements `engine_core::Reflect` for a struct whose fields are `f64`,
/// `i64`, `bool`, `String` or `Option<Entity>`. Schema defaults come from the struct's `Default`.
#[proc_macro_derive(Reflect)]
pub fn derive_reflect(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    if !input.generics.params.is_empty() {
        return Err(Error::new_spanned(
            &input.generics,
            "Reflect does not support generic structs",
        ));
    }
    let fields = match &input.data {
        Data::Struct(s) if !matches!(s.fields, Fields::Unnamed(_)) => &s.fields,
        _ => {
            return Err(Error::new_spanned(
                &input.ident,
                "Reflect requires a struct with named fields",
            ))
        }
    };

    let mut defs = Vec::new();
    let mut gets = Vec::new();
    let mut sets = Vec::new();
    for field in fields {
        let ident = field.ident.as_ref().expect("fields are named");
        let name = ident.unraw().to_string();
        let variant = value_variant(&field.ty)?;
        defs.push(quote! {
            ::engine_core::FieldDef {
                name: ::std::string::String::from(#name),
                default: ::engine_core::Value::#variant(
                    ::core::clone::Clone::clone(&default.#ident)
                ),
            }
        });
        gets.push(quote! {
            #name => ::core::option::Option::Some(
                ::engine_core::Value::#variant(::core::clone::Clone::clone(&self.#ident))
            ),
        });
        sets.push(quote! {
            #name => match v {
                ::engine_core::Value::#variant(v) => {
                    self.#ident = v;
                    ::core::result::Result::Ok(())
                }
                _ => ::core::result::Result::Err(::engine_core::EcsError::TypeMismatch),
            },
        });
    }

    let ident = &input.ident;
    let name = ident.unraw().to_string();
    Ok(quote! {
        #[automatically_derived]
        #[allow(unused_variables, clippy::match_single_binding)]
        impl ::engine_core::Reflect for #ident {
            fn schema() -> ::engine_core::Schema {
                let default = <Self as ::core::default::Default>::default();
                ::engine_core::Schema {
                    name: ::std::string::String::from(#name),
                    fields: ::std::vec![#(#defs),*],
                }
            }

            fn get(&self, field: &str) -> ::core::option::Option<::engine_core::Value> {
                match field {
                    #(#gets)*
                    _ => ::core::option::Option::None,
                }
            }

            fn set(
                &mut self,
                field: &str,
                v: ::engine_core::Value,
            ) -> ::core::result::Result<(), ::engine_core::EcsError> {
                match field {
                    #(#sets)*
                    _ => ::core::result::Result::Err(::engine_core::EcsError::UnknownField),
                }
            }
        }
    })
}

/// The `Value` variant that holds a field of type `ty`.
fn value_variant(ty: &Type) -> syn::Result<Ident> {
    // A type passed through a `macro_rules!` `$t:ty` arrives in an invisible group.
    if let Type::Group(group) = ty {
        return value_variant(&group.elem);
    }
    if let Type::Path(path) = ty {
        if let Some(last) = path.path.segments.last() {
            let variant = match last.ident.to_string().as_str() {
                "f64" => Some("Float"),
                "i64" => Some("Int"),
                "bool" => Some("Bool"),
                "String" => Some("Str"),
                "Option" if holds_entity(last) => Some("Entity"),
                _ => None,
            };
            if let Some(variant) = variant {
                return Ok(format_ident!("{variant}"));
            }
        }
    }
    Err(Error::new_spanned(
        ty,
        "Reflect supports only f64, i64, bool, String and Option<Entity> fields",
    ))
}

/// Whether the only type argument of `option` is `Entity`.
fn holds_entity(option: &PathSegment) -> bool {
    let PathArguments::AngleBracketed(args) = &option.arguments else {
        return false;
    };
    let mut args = args.args.iter();
    let (Some(GenericArgument::Type(arg)), None) = (args.next(), args.next()) else {
        return false;
    };
    let mut ty = arg;
    while let Type::Group(group) = ty {
        ty = &group.elem;
    }
    let Type::Path(path) = ty else {
        return false;
    };
    path.path
        .segments
        .last()
        .is_some_and(|s| s.ident == "Entity")
}
