//! Procedural macros for Lovelacer.

use proc_macro::TokenStream;
use quote::quote;
use syn::{ItemFn, LitStr, parse_macro_input};

/// Register a function as a named Lovelacer heal unit.
///
/// The function must be callable as `fn() -> Result<(), String>`.
///
/// ```ignore
/// #[lovelacer::unit]
/// fn my_worker() -> Result<(), String> {
///     Ok(())
/// }
///
/// #[lovelacer::unit(name = "custom_name")]
/// fn other() -> Result<(), String> {
///     Ok(())
/// }
/// ```
#[proc_macro_attribute]
pub fn unit(attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    let fn_name = &input.sig.ident;

    let unit_name = if attr.is_empty() {
        fn_name.to_string()
    } else if let Ok(lit) = syn::parse::<LitStr>(attr.clone()) {
        lit.value()
    } else if let Ok(nv) = syn::parse::<NameValue>(attr.clone()) {
        nv.value
    } else {
        return syn::Error::new_spanned(
            proc_macro2::TokenStream::from(attr),
            "expected #[unit], #[unit(\"name\")], or #[unit(name = \"name\")]",
        )
        .to_compile_error()
        .into();
    };

    let expanded = quote! {
        #input

        ::lovelacer::inventory::submit! {
            ::lovelacer::RegisteredUnit {
                name: #unit_name,
                rust_fn: Some(#fn_name),
            }
        }
    };

    expanded.into()
}

struct NameValue {
    value: String,
}

impl syn::parse::Parse for NameValue {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let ident: syn::Ident = input.parse()?;
        if ident != "name" {
            return Err(syn::Error::new(ident.span(), "expected `name = \"...\"`"));
        }
        input.parse::<syn::Token![=]>()?;
        let lit: LitStr = input.parse()?;
        Ok(Self { value: lit.value() })
    }
}
