//! Expansion of `#[mcp::resource]`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::Expr;
use syn::ItemFn;
use syn::LitStr;
use syn::ext::IdentExt;
use syn::spanned::Spanned;

use crate::parse::MacroOption;
use crate::parse::expect_expr;
use crate::parse::expect_str;
use crate::parse::expect_u64;
use crate::parse::extract_docs;
use crate::parse::is_context_arg;
use crate::parse::opt_str_tokens;
use crate::parse::opt_u64_tokens;
use crate::parse::parse_crate_path;
use crate::parse::parse_options;
use crate::parse::parse_typed_arg;
use crate::parse::scope_slice_tokens;
use crate::parse::validate_non_empty;

#[derive(Default)]
struct ResourceOptions {
	uri: Option<LitStr>,
	name: Option<LitStr>,
	title: Option<LitStr>,
	description: Option<LitStr>,
	mime_type: Option<LitStr>,
	scopes: Vec<Expr>,
	cache_secs: Option<u64>,
	crate_path: Option<LitStr>,
}

fn parse_resource_options(args: TokenStream) -> syn::Result<ResourceOptions> {
	let mut opts = ResourceOptions::default();

	for option in parse_options(args)? {
		apply_resource_option(&mut opts, &option)?;
	}

	Ok(opts)
}

fn apply_resource_option(opts: &mut ResourceOptions, option: &MacroOption) -> syn::Result<()> {
	match option.key.to_string().as_str() {
		"uri" => {
			let lit = expect_str(option)?;
			validate_non_empty(lit.span(), "uri", &lit.value())?;
			opts.uri = Some(lit);
		}
		"name" => opts.name = Some(expect_str(option)?),
		"title" => opts.title = Some(expect_str(option)?),
		"description" => opts.description = Some(expect_str(option)?),
		"mime_type" => opts.mime_type = Some(expect_str(option)?),
		"scope" => opts.scopes.push(expect_expr(option)?),
		"cache_secs" => opts.cache_secs = Some(expect_u64(option)?),
		"crate" => opts.crate_path = Some(expect_str(option)?),
		other => {
			return Err(syn::Error::new(
				option.key.span(),
				format!("unknown `#[mcp::resource]` option `{other}`"),
			));
		}
	}

	Ok(())
}

pub(crate) fn expand_resource(args: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
	let opts = parse_resource_options(args)?;
	let func: ItemFn = syn::parse2(item)?;
	let Some(uri_lit) = &opts.uri else {
		return Err(syn::Error::new(
			func.sig.ident.span(),
			"`#[mcp::resource]` requires `uri = \"...\"`",
		));
	};

	if func.sig.asyncness.is_none() {
		return Err(syn::Error::new(
			func.sig.fn_token.span(),
			"`#[mcp::resource]` functions must be `async fn`",
		));
	}

	if !cfg!(feature = "server") {
		return Ok(quote!(#func));
	}

	let crate_path = parse_crate_path(opts.crate_path.as_ref())?;
	let uri = uri_lit.value();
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
		.is_some_and(|arg| is_context_arg(arg, "ResourceCx"));

	if first_is_cx {
		let _ = inputs.next();
	}

	let mut bindings = Vec::new();
	let mut call_args = Vec::new();

	for arg in inputs {
		let (ident, wire, ty, _) = parse_typed_arg(arg, &arg_docs)?;
		bindings.push(quote! {
			let #ident: #ty = #crate_path::__private::parse_uri_param(&params, #wire)?;
		});
		call_args.push(quote!(#ident));
	}

	let call_expr = if first_is_cx {
		quote!(#fn_ident(&cx, #(#call_args),*).await)
	} else {
		quote!(#fn_ident(#(#call_args),*).await)
	};

	let title = opt_str_tokens(opts.title.as_ref().map(LitStr::value).as_deref());
	let mime_type = opt_str_tokens(opts.mime_type.as_ref().map(LitStr::value).as_deref());
	let scopes = scope_slice_tokens(&opts.scopes);
	let cache_ttl_ms = opt_u64_tokens(opts.cache_secs.map(|secs| secs.saturating_mul(1000)));
	let is_template = uri.contains('{') && uri.contains('}');

	Ok(quote! {
		#[allow(clippy::unused_async)]
		#func

		#crate_path::__private::inventory::submit! {
			#crate_path::__private::ResourceDescriptor {
				uri: #uri,
				is_template: #is_template,
				name: #name,
				title: #title,
				description: #description,
				mime_type: #mime_type,
				scopes: #scopes,
				cache_ttl_ms: #cache_ttl_ms,
				handler: |cx, params| ::std::boxed::Box::pin(async move {
					#(#bindings)*
					let content = #call_expr?;
					::core::result::Result::Ok(content)
				}),
			}
		}
	})
}
