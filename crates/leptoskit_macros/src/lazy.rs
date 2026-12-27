//! `#[lazy]`: unified Wasm code-splitting attribute targeting
//! `wasm_split_helpers`.
//!
//! Works identically for browser WebAssembly chunks and native `CodePush` Wasm
//! guests, with **`fallible` enabled by default** so chunk load failures return
//! `Result<T, SplitLoaderError>` instead of panicking and aborting the module.
//!
//! ```ignore
//! #[leptoskit::lazy]
//! fn heavy_panel(input: String) -> Result<String, leptoskit::split::SplitLoaderError> {
//!     Ok(format!("loaded: {input}"))
//! }
//!
//! // Opt into infallible splitting when appropriate:
//! #[leptoskit::lazy(details, infallible)]
//! fn sync_details(id: u32) -> String { format!("item {id}") }
//! ```

use proc_macro2::TokenStream;
use quote::quote;
use syn::Ident;
use syn::ItemFn;
use syn::Path;
use syn::Token;
use syn::parse::Parse;
use syn::parse::ParseStream;

struct LazyArgs {
	chunk_name: Option<Ident>,
	fallible: bool,
	preload: Option<Ident>,
	krate: Option<Path>,
}

impl Parse for LazyArgs {
	fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
		let mut chunk_name: Option<Ident> = None;
		let mut fallible = true;
		let mut saw_fallible_flag = false;
		let mut preload: Option<Ident> = None;
		let mut krate: Option<Path> = None;

		while !input.is_empty() {
			let ident: Ident = input.parse()?;

			if ident == "fallible" {
				if saw_fallible_flag && !fallible {
					return Err(syn::Error::new(
						ident.span(),
						"cannot specify both `fallible` and `infallible`",
					));
				}

				fallible = true;
				saw_fallible_flag = true;
			} else if ident == "infallible" {
				if saw_fallible_flag && fallible {
					return Err(syn::Error::new(
						ident.span(),
						"cannot specify both `fallible` and `infallible`",
					));
				}

				fallible = false;
				saw_fallible_flag = true;
			} else if ident == "preload" {
				let _: Token![=] = input.parse()?;
				preload = Some(input.parse()?);
			} else if ident == "crate" {
				let _: Token![=] = input.parse()?;
				let lit: syn::LitStr = input.parse()?;
				krate = Some(lit.parse()?);
			} else if ident == "name" && input.peek(Token![=]) {
				let _: Token![=] = input.parse()?;
				chunk_name = Some(input.parse()?);
			} else if chunk_name.is_none() {
				chunk_name = Some(ident);
			} else {
				return Err(syn::Error::new(
					ident.span(),
					"unknown `#[lazy]` option; expected chunk name, `fallible`, `infallible`, \
					 `preload = <ident>`, or `crate = \"…\"`",
				));
			}

			if !input.is_empty() {
				let _: Token![,] = input.parse()?;
			}
		}

		Ok(Self {
			chunk_name,
			fallible,
			preload,
			krate,
		})
	}
}

/// Expands `#[lazy(...)]` on a function into `wasm_split_helpers::wasm_split`.
pub fn expand(attribute: &TokenStream, item: TokenStream) -> TokenStream {
	let args = match syn::parse2::<LazyArgs>(attribute.clone()) {
		Ok(args) => args,
		Err(err) => return err.to_compile_error(),
	};

	let function = match syn::parse2::<ItemFn>(item) {
		Ok(function) => function,
		Err(err) => return err.to_compile_error(),
	};

	let chunk = args
		.chunk_name
		.unwrap_or_else(|| function.sig.ident.clone());
	let wasm_split_path = args
		.krate
		.unwrap_or_else(|| syn::parse_quote!(::leptoskit::__private::wasm_split));

	let mut split_args = vec![quote!(#chunk), quote!(wasm_split_path = #wasm_split_path)];

	if args.fallible {
		split_args.push(quote!(fallible));
	}

	if let Some(preload_name) = args.preload {
		split_args.push(quote!(preload(#preload_name)));
	}

	quote! {
		#[#wasm_split_path::wasm_split(#(#split_args),*)]
		#function
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn lazy_defaults_to_fn_name_and_fallible() {
		let out = expand(
			&TokenStream::new(),
			quote! {
				fn mount_console() -> Result<(), SplitLoaderError> {
					Ok(())
				}
			},
		)
		.to_string();
		assert!(out.contains("wasm_split (mount_console"), "{out}");
		assert!(out.contains("fallible"), "{out}");
		assert!(
			out.contains("wasm_split_path = :: leptoskit :: __private :: wasm_split"),
			"{out}"
		);
	}

	#[test]
	fn lazy_supports_custom_chunk_infallible_and_preload() {
		let out = expand(
			&quote!(details, infallible, preload = preload_details),
			quote! {
				fn load_details() -> String {
					String::new()
				}
			},
		)
		.to_string();
		assert!(out.contains("wasm_split (details"), "{out}");
		assert!(!out.contains("fallible"), "{out}");
		assert!(out.contains("preload (preload_details)"), "{out}");
	}
}
