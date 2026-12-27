//! `#[mcp::app(uri = "ui://...", ...)]` proc-macro registering an MCP App
//! (`io.modelcontextprotocol/ui`, SEP-1865) via `inventory`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::Expr;
use syn::ItemFn;
use syn::LitStr;
use syn::ext::IdentExt as _;

use crate::parse::expect_expr;
use crate::parse::expect_str;
use crate::parse::extract_docs;
use crate::parse::parse_crate_path;
use crate::parse::parse_options;
use crate::parse::validate_non_empty;

struct AppArgs {
	name: Option<String>,
	uri: String,
	title: Option<String>,
	scope: Option<Expr>,
	crate_lit: Option<LitStr>,
}

fn parse_app_args(args: TokenStream, fn_span: proc_macro2::Span) -> syn::Result<AppArgs> {
	let options = parse_options(args)?;
	let mut name = None;
	let mut uri = None;
	let mut title = None;
	let mut scope = None;
	let mut crate_lit = None;

	for opt in &options {
		match opt.key.to_string().as_str() {
			"name" => {
				let lit = expect_str(opt)?;
				validate_non_empty(lit.span(), "name", &lit.value())?;
				name = Some(lit.value());
			}
			"uri" => {
				let lit = expect_str(opt)?;
				let val = lit.value();
				if !val.starts_with("ui://") {
					return Err(syn::Error::new(
						lit.span(),
						"`#[mcp::app]` `uri` must start with `ui://`",
					));
				}

				uri = Some(val);
			}
			"title" => title = Some(expect_str(opt)?.value()),
			"scope" => scope = Some(expect_expr(opt)?),
			"crate" => crate_lit = Some(expect_str(opt)?),
			other => {
				return Err(syn::Error::new(
					opt.key.span(),
					format!(
						"unknown `#[mcp::app]` option `{other}`; expected `uri`, `name`, `title`, \
						 `scope`, or `crate`"
					),
				));
			}
		}
	}

	let uri =
		uri.ok_or_else(|| syn::Error::new(fn_span, "`#[mcp::app]` requires `uri = \"ui://...\"`"))?;
	Ok(AppArgs {
		name,
		uri,
		title,
		scope,
		crate_lit,
	})
}

/// Expands `#[mcp::app(uri = "ui://...", title = "...", scope = ...)]` on a
/// zero-argument function returning `leptoskit_mcp::McpApp`.
pub(crate) fn expand_app(args: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
	let func: ItemFn = syn::parse2(item)?;
	let parsed = parse_app_args(args, func.sig.ident.span())?;

	if !func.sig.inputs.is_empty() {
		return Err(syn::Error::new(
			func.sig.ident.span(),
			"`#[mcp::app]` builder functions must take no parameters",
		));
	}

	let fn_ident = &func.sig.ident;
	let wire_name = parsed.name.unwrap_or_else(|| fn_ident.unraw().to_string());
	let title_str = parsed.title.unwrap_or_else(|| wire_name.clone());
	let (description, _) = extract_docs(&func.attrs);
	let mcp_crate = parse_crate_path(parsed.crate_lit.as_ref())?;
	let uri_str = parsed.uri;

	#[cfg(not(feature = "server"))]
	let registration = {
		let _ = (
			&uri_str,
			&wire_name,
			&title_str,
			&description,
			&parsed.scope,
			&mcp_crate,
		);
		quote!()
	};

	#[cfg(feature = "server")]
	let registration = {
		let scope_tokens = match &parsed.scope {
			None => quote!(::core::option::Option::None),
			Some(Expr::Lit(syn::ExprLit {
				lit: syn::Lit::Str(lit),
				..
			})) => quote!(::core::option::Option::Some(#lit)),
			Some(expr) => quote!(::core::option::Option::Some((#expr).as_str())),
		};

		quote! {
			#mcp_crate::__private::inventory::submit! {
				#mcp_crate::AppDescriptor {
					name: #wire_name,
					uri: #uri_str,
					title: #title_str,
					description: #description,
					scope: #scope_tokens,
					build: #fn_ident,
				}
			}
		}
	};

	Ok(quote! {
		#func
		#registration
	})
}
