//! `#[mcp::event(topic = "...")]` proc-macro implementing `leptoskit_mcp::McpEvent`
//! on a serializable event struct.

use proc_macro2::TokenStream;
use quote::quote;
use syn::ItemStruct;
use syn::LitStr;
use syn::ext::IdentExt as _;

use crate::parse::expect_str;
use crate::parse::extract_docs;
use crate::parse::parse_crate_path;
use crate::parse::parse_options;
use crate::parse::validate_non_empty;

/// Expands `#[mcp::event(topic = "...")]` on a `Serialize` struct.
pub(crate) fn expand_event(args: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
	let options = parse_options(args)?;
	let item_struct: ItemStruct = syn::parse2(item)?;

	let mut topic: Option<String> = None;
	let mut crate_lit: Option<LitStr> = None;

	for opt in &options {
		match opt.key.to_string().as_str() {
			"topic" | "name" => {
				let lit = expect_str(opt)?;
				validate_non_empty(lit.span(), "topic", &lit.value())?;
				topic = Some(lit.value());
			}
			"crate" => {
				crate_lit = Some(expect_str(opt)?);
			}
			other => {
				return Err(syn::Error::new(
					opt.key.span(),
					format!(
						"unknown `#[mcp::event]` option `{other}`; expected `topic` or `crate`"
					),
				));
			}
		}
	}

	let ident = &item_struct.ident;
	let topic_str = topic.unwrap_or_else(|| to_snake_case(&ident.unraw().to_string()));
	let (description, _) = extract_docs(&item_struct.attrs);
	let mcp_crate = parse_crate_path(crate_lit.as_ref())?;

	#[cfg(not(feature = "server"))]
	let impl_tokens = {
		let _ = (&topic_str, &description, &mcp_crate);
		quote!()
	};

	#[cfg(feature = "server")]
	let impl_tokens = {
		let (impl_generics, ty_generics, where_clause) = item_struct.generics.split_for_impl();
		quote! {
			impl #impl_generics #mcp_crate::McpEvent for #ident #ty_generics #where_clause {
				const TOPIC: &'static str = #topic_str;
				const DESCRIPTION: &'static str = #description;
			}
		}
	};

	Ok(quote! {
		#item_struct
		#impl_tokens
	})
}

fn to_snake_case(input: &str) -> String {
	let mut out = String::with_capacity(input.len() + 4);

	for (idx, ch) in input.chars().enumerate() {
		if ch.is_ascii_uppercase() {
			if idx > 0 {
				out.push('.');
			}

			out.push(ch.to_ascii_lowercase());
		} else {
			out.push(ch);
		}
	}

	out
}
