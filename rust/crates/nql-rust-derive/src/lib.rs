//! `#[derive(Nql)]`, used through `nql_rust::Nql`.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use syn::ext::IdentExt;
use syn::{parse_macro_input, Attribute, Data, DeriveInput, Error, Fields, LitStr, Result};

/// For a struct with named fields, or an enum whose variants hold nothing.
/// `#[nql(rename = "…")]` names a field or variant in NQL; `#[nql(skip)]` leaves
/// a field out, and gives it its `Default` when read.
#[proc_macro_derive(Nql, attributes(nql))]
pub fn derive(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

struct Attributes {
    name: String,
    skip: bool,
}

fn attributes(attributes: &[Attribute], name: &syn::Ident) -> Result<Attributes> {
    let mut found = Attributes {
        name: name.unraw().to_string(),
        skip: false,
    };
    for attribute in attributes.iter().filter(|a| a.path().is_ident("nql")) {
        attribute.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename") {
                found.name = meta.value()?.parse::<LitStr>()?.value();
            } else if meta.path.is_ident("skip") {
                found.skip = true;
            } else {
                return Err(meta.error("expected 'rename = \"…\"' or 'skip'"));
            }
            Ok(())
        })?;
    }
    Ok(found)
}

fn expand(input: DeriveInput) -> Result<Tokens> {
    let ident = &input.ident;
    if !input.generics.params.is_empty() {
        return Err(Error::new_spanned(
            &input.generics,
            "derive(Nql) takes no generic type",
        ));
    }
    let body = match &input.data {
        Data::Struct(data) => match &data.fields {
            Fields::Named(fields) => structure(ident, fields)?,
            _ => {
                return Err(Error::new_spanned(
                    ident,
                    "derive(Nql) takes a struct with named fields",
                ))
            }
        },
        Data::Enum(data) => enumeration(ident, data)?,
        Data::Union(_) => return Err(Error::new_spanned(ident, "derive(Nql) takes no union")),
    };
    Ok(quote! {
        #[automatically_derived]
        impl ::nql_rust::Nql for #ident {
            #body
        }
    })
}

fn structure(ident: &syn::Ident, fields: &syn::FieldsNamed) -> Result<Tokens> {
    let name = ident.unraw().to_string();
    let (mut types, mut values, mut plans, mut reads) = (vec![], vec![], vec![], vec![]);
    for (i, field) in fields.named.iter().enumerate() {
        let member = field.ident.as_ref().expect("a named field");
        let ty = &field.ty;
        let found = attributes(&field.attrs, member)?;
        if found.skip {
            reads.push(quote!(#member: ::core::default::Default::default()));
            continue;
        }
        let field_name = found.name;
        let plan = format_ident!("plan_{i}");
        let index = format_ident!("index_{i}");
        types.push(quote!((#field_name, <#ty as ::nql_rust::Nql>::nql_type())));
        values.push(quote!(::nql_rust::Nql::to_value(&self.#member)));
        plans.push(quote!(let (#index, #plan) = row.field::<#ty>(#field_name)?;));
        reads.push(quote!(#member: #plan.read(::nql_rust::__private::take(&mut values, #index))?));
    }
    Ok(quote! {
        fn nql_type() -> ::nql_rust::NqlType {
            ::nql_rust::__private::structure(::std::vec![#(#types),*])
        }

        fn to_value(&self) -> ::nql_rust::Value {
            ::nql_rust::Value::Struct(::std::vec![#(#values),*])
        }

        fn plan(
            ty: &::nql_rust::NqlType,
            at: &::nql_rust::At,
        ) -> ::nql_rust::Checked<::nql_rust::Plan<Self>> {
            let row = ::nql_rust::__private::Row::of(ty, at, #name)?;
            #(#plans)*
            let at = at.clone();
            ::core::result::Result::Ok(::nql_rust::Plan::new(move |value| {
                #[allow(unused_mut, unused_variables)]
                let mut values = ::nql_rust::__private::values(value, &at)?;
                ::core::result::Result::Ok(Self { #(#reads),* })
            }))
        }
    })
}

fn enumeration(ident: &syn::Ident, data: &syn::DataEnum) -> Result<Tokens> {
    let name = ident.unraw().to_string();
    let (mut names, mut members) = (vec![], vec![]);
    for variant in &data.variants {
        if !matches!(variant.fields, Fields::Unit) {
            return Err(Error::new_spanned(
                variant,
                "derive(Nql) takes variants that hold nothing",
            ));
        }
        let found = attributes(&variant.attrs, &variant.ident)?;
        if found.skip {
            return Err(Error::new_spanned(variant, "a variant cannot be skipped"));
        }
        names.push(found.name);
        members.push(&variant.ident);
    }
    if members.is_empty() {
        return Err(Error::new_spanned(ident, "an enum with no variant"));
    }
    Ok(quote! {
        fn nql_type() -> ::nql_rust::NqlType {
            ::nql_rust::__private::enumeration(#name, &[#(#names),*])
        }

        fn to_value(&self) -> ::nql_rust::Value {
            ::nql_rust::Value::Text(match self {
                #(Self::#members => #names),*
            }.into())
        }

        fn plan(
            ty: &::nql_rust::NqlType,
            at: &::nql_rust::At,
        ) -> ::nql_rust::Checked<::nql_rust::Plan<Self>> {
            ::nql_rust::__private::text(ty, at, #name, &Self::nql_type(), |text| match text {
                #(#names => ::core::option::Option::Some(Self::#members),)*
                _ => ::core::option::Option::None,
            })
        }
    })
}
