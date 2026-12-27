//! Expansion of `#[mcp::fixture]`.

use proc_macro2::TokenStream;
use quote::format_ident;
use quote::quote;
use syn::Expr;
use syn::ExprArray;
use syn::ExprLit;
use syn::ItemFn;
use syn::Lit;
use syn::LitStr;
use syn::Path;
use syn::ext::IdentExt;
use syn::spanned::Spanned;

use crate::parse::MacroOption;
use crate::parse::expect_bool;
use crate::parse::expect_str;
use crate::parse::extract_docs;
use crate::parse::is_context_arg;
use crate::parse::opt_str_tokens;
use crate::parse::parse_crate_path;
use crate::parse::parse_options;
use crate::parse::parse_typed_arg;
use crate::parse::validate_non_empty;

#[derive(Default)]
struct FixtureOptions {
	name: Option<LitStr>,
	title: Option<LitStr>,
	description: Option<LitStr>,
	canary: bool,
	environments: Vec<LitStr>,
	crate_path: Option<LitStr>,
}

fn parse_fixture_options(args: TokenStream) -> syn::Result<FixtureOptions> {
	let mut opts = FixtureOptions::default();

	for option in parse_options(args)? {
		apply_fixture_option(&mut opts, &option)?;
	}

	if !opts.canary
		&& let Some(prod_lit) = opts
			.environments
			.iter()
			.find(|lit| lit.value().eq_ignore_ascii_case("production"))
	{
		return Err(syn::Error::new(
			prod_lit.span(),
			"listing `\"production\"` in `environments` also requires `canary = true` so \
			 production canary exposure is explicit",
		));
	}

	Ok(opts)
}

fn apply_fixture_option(opts: &mut FixtureOptions, option: &MacroOption) -> syn::Result<()> {
	let key = option.key.to_string();

	match key.as_str() {
		"name" => {
			let lit = expect_str(option)?;
			validate_non_empty(lit.span(), "name", &lit.value())?;
			opts.name = Some(lit);
		}
		"title" => opts.title = Some(expect_str(option)?),
		"description" => opts.description = Some(expect_str(option)?),
		"canary" => opts.canary = expect_bool(option)?,
		"environments" => {
			let Some(expr) = &option.value else {
				return Err(syn::Error::new(
					option.key.span(),
					"`environments` expects an array of strings, e.g. `environments = [\"staging\", \"preview\"]`",
				));
			};
			let Expr::Array(ExprArray { elems, .. }) = expr else {
				return Err(syn::Error::new(
					expr.span(),
					"`environments` must be an array of string literals, e.g. `[\"staging\", \"preview\"]`",
				));
			};
			for elem in elems {
				match elem {
					Expr::Lit(ExprLit {
						lit: Lit::Str(lit), ..
					}) => {
						let value = lit.value();
						let trimmed = value.trim();
						if trimmed.is_empty()
							|| !trimmed.bytes().all(|byte| {
								byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
							}) {
							return Err(syn::Error::new(
								lit.span(),
								"`environments` entries must be non-empty ASCII environment kinds \
								 or slugs (letters, digits, `-`, `_`)",
							));
						}
						opts.environments.push(lit.clone());
					}
					other => {
						return Err(syn::Error::new(
							other.span(),
							"`environments` entries must be string literals",
						));
					}
				}
			}
		}
		"crate" => opts.crate_path = Some(expect_str(option)?),
		other => {
			return Err(syn::Error::new(
				option.key.span(),
				format!("unknown `#[mcp::fixture]` option `{other}`"),
			));
		}
	}

	Ok(())
}

pub(crate) fn expand_fixture(args: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
	let opts = parse_fixture_options(args)?;
	let func: ItemFn = syn::parse2(item)?;
	let crate_path = parse_crate_path(opts.crate_path.as_ref())?;

	if func.sig.asyncness.is_none() {
		return Err(syn::Error::new(
			func.sig.fn_token.span(),
			"`#[mcp::fixture]` functions must be `async fn`",
		));
	}

	if !func.sig.generics.params.is_empty() {
		return Err(syn::Error::new(
			func.sig.generics.span(),
			"`#[mcp::fixture]` functions cannot take generic parameters",
		));
	}

	if !cfg!(feature = "server") {
		return Ok(quote!(#func));
	}

	expand_server_fixture(&func, &opts, &crate_path)
}

fn expand_server_fixture(
	func: &ItemFn,
	opts: &FixtureOptions,
	crate_path: &Path,
) -> syn::Result<TokenStream> {
	let fn_ident = &func.sig.ident;
	let fixture_name = opts
		.name
		.as_ref()
		.map_or_else(|| fn_ident.unraw().to_string(), LitStr::value);
	let (doc_summary, arg_docs) = extract_docs(&func.attrs);
	let description = opts.description.as_ref().map_or(doc_summary, LitStr::value);

	let mut inputs = func.sig.inputs.iter();
	let first_is_cx = inputs
		.clone()
		.next()
		.is_some_and(|arg| is_context_arg(arg, "FixtureCx"));

	if first_is_cx {
		let _ = inputs.next();
	}

	let mut fields = Vec::new();
	let mut call_args = Vec::new();

	for arg in inputs {
		let (ident, _wire, ty, doc) = parse_typed_arg(arg, &arg_docs)?;
		let doc_attr = (!doc.is_empty()).then(|| quote!(#[doc = #doc]));
		let default_attr = crate::parse::option_inner(&ty).map(|_| quote!(#[serde(default)]));
		fields.push(quote! {
			#doc_attr
			#default_attr
			#ident: #ty
		});
		call_args.push(quote!(args.#ident));
	}

	let args_struct = format_ident!("__LeptoskitMcpFixtureArgs_{}", fn_ident.unraw());
	let call_expr = if first_is_cx {
		quote!(#fn_ident(&cx, #(#call_args),*).await)
	} else {
		quote!(#fn_ident(#(#call_args),*).await)
	};

	let crate_str = opts
		.crate_path
		.as_ref()
		.map_or_else(|| "::leptoskit_mcp".to_owned(), LitStr::value);
	let serde_crate = format!("{crate_str}::__private::serde");
	let schemars_crate = format!("{crate_str}::__private::schemars");

	let title = opt_str_tokens(opts.title.as_ref().map(LitStr::value).as_deref());
	let canary = opts.canary;
	let env_lits: Vec<String> = opts
		.environments
		.iter()
		.map(|lit| lit.value().trim().to_ascii_lowercase())
		.collect();

	Ok(quote! {
		#[allow(clippy::unused_async)]
		#func

		#[doc(hidden)]
		#[allow(non_camel_case_types)]
		#[derive(#crate_path::__private::serde::Deserialize, #crate_path::__private::schemars::JsonSchema)]
		#[serde(crate = #serde_crate)]
		#[schemars(crate = #schemars_crate)]
		struct #args_struct {
			#(#fields,)*
		}

		#crate_path::__private::inventory::submit! {
			#crate_path::__private::FixtureDescriptor {
				name: #fixture_name,
				module_path: ::core::module_path!(),
				title: #title,
				description: #description,
				input_schema: #crate_path::__private::schema_for::<#args_struct>,
				canary: #canary,
				environments: &[#(#env_lits),*],
				handler: |cx, raw| ::std::boxed::Box::pin(async move {
					let args: #args_struct = #crate_path::__private::decode_args(raw)?;
					let out = (#call_expr).map_err(::core::convert::Into::<#crate_path::McpError>::into)?;
					#crate_path::__private::encode_fixture_output(out)
				}),
			}
		}
	})
}
