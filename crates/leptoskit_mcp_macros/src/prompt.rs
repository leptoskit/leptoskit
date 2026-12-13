//! Expansion of `#[mcp::prompt]`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::Expr;
use syn::ItemFn;
use syn::LitStr;
use syn::ext::IdentExt;
use syn::spanned::Spanned;

use crate::parse::expect_expr;
use crate::parse::expect_str;
use crate::parse::extract_docs;
use crate::parse::is_context_arg;
use crate::parse::opt_str_tokens;
use crate::parse::option_inner;
use crate::parse::parse_crate_path;
use crate::parse::parse_options;
use crate::parse::parse_typed_arg;
use crate::parse::scope_slice_tokens;
use crate::parse::validate_non_empty;

#[derive(Default)]
struct PromptOptions {
	name: Option<LitStr>,
	title: Option<LitStr>,
	description: Option<LitStr>,
	scopes: Vec<Expr>,
	crate_path: Option<LitStr>,
}

fn parse_prompt_options(args: TokenStream) -> syn::Result<PromptOptions> {
	let mut opts = PromptOptions::default();

	for option in parse_options(args)? {
		match option.key.to_string().as_str() {
			"name" => {
				let lit = expect_str(&option)?;
				validate_non_empty(lit.span(), "name", &lit.value())?;
				opts.name = Some(lit);
			}
			"title" => opts.title = Some(expect_str(&option)?),
			"description" => opts.description = Some(expect_str(&option)?),
			"scope" => opts.scopes.push(expect_expr(&option)?),
			"crate" => opts.crate_path = Some(expect_str(&option)?),
			other => {
				return Err(syn::Error::new(
					option.key.span(),
					format!("unknown `#[mcp::prompt]` option `{other}`"),
				));
			}
		}
	}

	Ok(opts)
}

pub(crate) fn expand_prompt(args: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
	let opts = parse_prompt_options(args)?;
	let func: ItemFn = syn::parse2(item)?;

	if func.sig.asyncness.is_none() {
		return Err(syn::Error::new(
			func.sig.fn_token.span(),
			"`#[mcp::prompt]` functions must be `async fn`",
		));
	}

	if !cfg!(feature = "server") {
		return Ok(quote!(#func));
	}

	let crate_path = parse_crate_path(opts.crate_path.as_ref())?;
	let fn_ident = &func.sig.ident;
	let name = opts
		.name
		.as_ref()
		.map_or_else(|| fn_ident.unraw().to_string(), LitStr::value);
	let (doc_summary, arg_docs) = extract_docs(&func.attrs);
	let description = opts.description.as_ref().map_or(doc_summary, LitStr::value);

	let mut inputs = func.sig.inputs.iter();
	let first_is_cx = inputs
		.clone()
		.next()
		.is_some_and(|arg| is_context_arg(arg, "PromptCx"));

	if first_is_cx {
		let _ = inputs.next();
	}

	let mut arg_descriptors = Vec::new();
	let mut bindings = Vec::new();
	let mut call_args = Vec::new();

	for arg in inputs {
		let (ident, wire, ty, doc) = parse_typed_arg(arg, &arg_docs)?;
		let required = option_inner(&ty).is_none();
		arg_descriptors.push(quote! {
			#crate_path::__private::PromptArgDescriptor {
				name: #wire,
				description: #doc,
				required: #required,
			}
		});

		if let Some(inner_ty) = option_inner(&ty) {
			bindings.push(quote! {
				let #ident: ::core::option::Option<#inner_ty> =
					#crate_path::__private::parse_optional_prompt_arg(&args, #wire)?;
			});
		} else {
			bindings.push(quote! {
				let #ident: #ty = #crate_path::__private::parse_required_prompt_arg(&args, #wire)?;
			});
		}

		call_args.push(quote!(#ident));
	}

	let call_expr = if first_is_cx {
		quote!(#fn_ident(&cx, #(#call_args),*).await)
	} else {
		quote!(#fn_ident(#(#call_args),*).await)
	};

	let title = opt_str_tokens(opts.title.as_ref().map(LitStr::value).as_deref());
	let scopes = scope_slice_tokens(&opts.scopes);

	Ok(quote! {
		#[allow(clippy::unused_async)]
		#func

		#crate_path::__private::inventory::submit! {
			#crate_path::__private::PromptDescriptor {
				name: #name,
				title: #title,
				description: #description,
				arguments: &[#(#arg_descriptors),*],
				scopes: #scopes,
				handler: |cx, args| ::std::boxed::Box::pin(async move {
					#(#bindings)*
					let result = #call_expr?;
					::core::result::Result::Ok(result)
				}),
			}
		}
	})
}
