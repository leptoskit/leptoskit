//! Expansion of `#[mcp::tool]` and `#[mcp::hidden]`.

use proc_macro2::TokenStream;
use quote::format_ident;
use quote::quote;
use syn::Attribute;
use syn::Expr;
use syn::ExprLit;
use syn::ItemFn;
use syn::Lit;
use syn::LitStr;
use syn::Meta;
use syn::Path;
use syn::Token;
use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;

use crate::parse::MacroOption;
use crate::parse::expect_bool;
use crate::parse::expect_expr;
use crate::parse::expect_str;
use crate::parse::expect_u64;
use crate::parse::extract_docs;
use crate::parse::has_deprecated;
use crate::parse::is_context_arg;
use crate::parse::opt_bool_tokens;
use crate::parse::opt_str_tokens;
use crate::parse::opt_u64_tokens;
use crate::parse::parse_crate_path;
use crate::parse::parse_options;
use crate::parse::parse_typed_arg;
use crate::parse::scope_slice_tokens;
use crate::parse::validate_non_empty;

#[derive(Default)]
struct ToolOptions {
	name: Option<LitStr>,
	title: Option<LitStr>,
	description: Option<LitStr>,
	read_only: Option<bool>,
	destructive: Option<bool>,
	idempotent: Option<bool>,
	open_world: Option<bool>,
	confirm: Option<LitStr>,
	ui: Option<LitStr>,
	task: bool,
	scopes: Vec<Expr>,
	cache_secs: Option<u64>,
	review_class: Option<LitStr>,
	crate_path: Option<LitStr>,
}

fn parse_tool_options(args: TokenStream) -> syn::Result<ToolOptions> {
	let mut opts = ToolOptions::default();

	for option in parse_options(args)? {
		apply_tool_option(&mut opts, &option)?;
	}

	Ok(opts)
}

fn apply_tool_option(opts: &mut ToolOptions, option: &MacroOption) -> syn::Result<()> {
	let key = option.key.to_string();

	match key.as_str() {
		"name" => {
			let lit = expect_str(option)?;
			validate_non_empty(lit.span(), "name", &lit.value())?;
			opts.name = Some(lit);
		}
		"title" => opts.title = Some(expect_str(option)?),
		"description" => opts.description = Some(expect_str(option)?),
		"read_only" => opts.read_only = Some(expect_bool(option)?),
		"destructive" => opts.destructive = Some(expect_bool(option)?),
		"idempotent" => opts.idempotent = Some(expect_bool(option)?),
		"open_world" => opts.open_world = Some(expect_bool(option)?),
		"confirm" => opts.confirm = Some(expect_str(option)?),
		"ui" => opts.ui = Some(expect_str(option)?),
		"task" => opts.task = expect_bool(option)?,
		"scope" => opts.scopes.push(expect_expr(option)?),
		"cache_secs" => opts.cache_secs = Some(expect_u64(option)?),
		"review_class" => {
			let lit = expect_str(option)?;
			if !matches!(lit.value().as_str(), "read" | "write" | "sensitive_write") {
				return Err(syn::Error::new(
					lit.span(),
					"`review_class` must be \"read\", \"write\", or \"sensitive_write\"",
				));
			}

			opts.review_class = Some(lit);
		}
		"crate" => opts.crate_path = Some(expect_str(option)?),
		other => {
			return Err(syn::Error::new(
				option.key.span(),
				format!("unknown `#[mcp::tool]` option `{other}`"),
			));
		}
	}

	Ok(())
}

pub(crate) fn expand_tool(args: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
	let opts = parse_tool_options(args)?;
	let func: ItemFn = syn::parse2(item)?;
	let crate_path = parse_crate_path(opts.crate_path.as_ref())?;

	if is_rpc_decorated(&func.attrs) {
		if (opts.confirm.is_some()
			|| !opts.scopes.is_empty()
			|| opts.destructive.is_some()
			|| opts.read_only.is_some()
			|| opts.review_class.is_some())
			&& let Some(api) = func.attrs.iter().find(|attr| {
				attr.path()
					.segments
					.last()
					.is_some_and(|s| s.ident == "api")
					&& attr
						.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
						.is_ok_and(|args| args.iter().any(|arg| arg.path().is_ident("agent")))
			}) {
			return Err(syn::Error::new_spanned(
				api,
				"put shared scopes, effects and confirmation on #[api(agent, ...)] so direct RPC enforces them too",
			));
		}

		return Ok(expand_rpc_overlay(&func, &opts, &crate_path, false));
	}

	expand_standalone_tool(&func, &opts, &crate_path)
}

pub(crate) fn expand_hidden(args: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
	let mut crate_lit = None;

	for option in parse_options(args)? {
		if option.key == "crate" {
			crate_lit = Some(expect_str(&option)?);
		} else {
			return Err(syn::Error::new(
				option.key.span(),
				format!("unknown `#[mcp::hidden]` option `{}`", option.key),
			));
		}
	}

	let func: ItemFn = syn::parse2(item)?;
	let crate_path = parse_crate_path(crate_lit.as_ref())?;
	Ok(expand_rpc_overlay(
		&func,
		&ToolOptions::default(),
		&crate_path,
		true,
	))
}

fn is_rpc_decorated(attrs: &[Attribute]) -> bool {
	attrs.iter().any(|attr| {
		attr.path().segments.last().is_some_and(|seg| {
			matches!(
				seg.ident.to_string().as_str(),
				"api" | "query" | "mutation" | "action" | "job" | "server"
			)
		})
	})
}

fn find_rpc_operation_name(func: &ItemFn) -> String {
	for attr in &func.attrs {
		let Some(last) = attr.path().segments.last() else {
			continue;
		};
		if !matches!(
			last.ident.to_string().as_str(),
			"api" | "query" | "mutation" | "action" | "job"
		) {
			continue;
		}

		if let Meta::List(list) = &attr.meta
			&& let Ok(parsed) = syn::parse::Parser::parse2(
				Punctuated::<MacroOption, Token![,]>::parse_terminated,
				list.tokens.clone(),
			) {
			for opt in parsed {
				if opt.key == "name"
					&& let Some(Expr::Lit(ExprLit {
						lit: Lit::Str(lit), ..
					})) = opt.value
				{
					return lit.value();
				}
			}
		}
	}

	func.sig.ident.unraw().to_string()
}

fn expand_rpc_overlay(
	func: &ItemFn,
	opts: &ToolOptions,
	crate_path: &Path,
	hidden: bool,
) -> TokenStream {
	if !cfg!(feature = "server") {
		return quote!(#func);
	}

	let rpc_name = find_rpc_operation_name(func);
	let tool_name = opt_str_tokens(opts.name.as_ref().map(LitStr::value).as_deref());
	let title = opt_str_tokens(opts.title.as_ref().map(LitStr::value).as_deref());
	let description = opt_str_tokens(opts.description.as_ref().map(LitStr::value).as_deref());
	let read_only = opt_bool_tokens(opts.read_only);
	let destructive = opt_bool_tokens(opts.destructive);
	let idempotent = opt_bool_tokens(opts.idempotent);
	let open_world = opt_bool_tokens(opts.open_world);
	let confirm = opt_str_tokens(opts.confirm.as_ref().map(LitStr::value).as_deref());
	let ui = opt_str_tokens(opts.ui.as_ref().map(LitStr::value).as_deref());
	let task = opts.task;
	let scopes = scope_slice_tokens(&opts.scopes);
	let cache_ttl_ms = opt_u64_tokens(opts.cache_secs.map(|secs| secs.saturating_mul(1000)));
	let review_class = opt_str_tokens(opts.review_class.as_ref().map(LitStr::value).as_deref());
	let deprecated = has_deprecated(&func.attrs);

	quote! {
		#func

		#crate_path::__private::inventory::submit! {
			#crate_path::__private::RpcToolOverlay {
				rpc_name: #rpc_name,
				module_path: ::core::module_path!(),
				hidden: #hidden,
				tool_name: #tool_name,
				title: #title,
				description: #description,
				read_only: #read_only,
				destructive: #destructive,
				idempotent: #idempotent,
				open_world: #open_world,
				confirm: #confirm,
				ui: #ui,
				task: #task,
				scopes: #scopes,
				cache_ttl_ms: #cache_ttl_ms,
				review_class: #review_class,
				deprecated: #deprecated,
			}
		}
	}
}

fn expand_standalone_tool(
	func: &ItemFn,
	opts: &ToolOptions,
	crate_path: &Path,
) -> syn::Result<TokenStream> {
	if func.sig.asyncness.is_none() {
		return Err(syn::Error::new(
			func.sig.fn_token.span(),
			"standalone `#[mcp::tool]` functions must be `async fn`",
		));
	}

	if !func.sig.generics.params.is_empty() {
		return Err(syn::Error::new(
			func.sig.generics.span(),
			"standalone `#[mcp::tool]` functions cannot take generic parameters",
		));
	}

	if !cfg!(feature = "server") {
		return Ok(quote!(#func));
	}

	let fn_ident = &func.sig.ident;
	let tool_name = opts
		.name
		.as_ref()
		.map_or_else(|| fn_ident.unraw().to_string(), LitStr::value);
	let (doc_summary, arg_docs) = extract_docs(&func.attrs);
	let description = opts.description.as_ref().map_or(doc_summary, LitStr::value);

	let mut inputs = func.sig.inputs.iter();
	let first_is_cx = inputs
		.clone()
		.next()
		.is_some_and(|arg| is_context_arg(arg, "ToolCx"));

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

	let args_struct = format_ident!("__LeptoskitMcpArgs_{}", fn_ident.unraw());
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
	let read_only = opt_bool_tokens(opts.read_only);
	let destructive = opt_bool_tokens(opts.destructive);
	let idempotent = opt_bool_tokens(opts.idempotent);
	let open_world = opt_bool_tokens(opts.open_world);
	let confirm = opt_str_tokens(opts.confirm.as_ref().map(LitStr::value).as_deref());
	let ui = opt_str_tokens(opts.ui.as_ref().map(LitStr::value).as_deref());
	let task = opts.task;
	let scopes = scope_slice_tokens(&opts.scopes);
	let cache_ttl_ms = opt_u64_tokens(opts.cache_secs.map(|secs| secs.saturating_mul(1000)));
	let review_class = opt_str_tokens(opts.review_class.as_ref().map(LitStr::value).as_deref());
	let deprecated = has_deprecated(&func.attrs);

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
			#crate_path::__private::StandaloneToolDescriptor {
				name: #tool_name,
				module_path: ::core::module_path!(),
				title: #title,
				description: #description,
				input_schema: #crate_path::__private::schema_for::<#args_struct>,
				read_only: #read_only,
				destructive: #destructive,
				idempotent: #idempotent,
				open_world: #open_world,
				confirm: #confirm,
				ui: #ui,
				task: #task,
				scopes: #scopes,
				cache_ttl_ms: #cache_ttl_ms,
				review_class: #review_class,
				deprecated: #deprecated,
				handler: |cx, raw| ::std::boxed::Box::pin(async move {
					let args: #args_struct = #crate_path::__private::decode_args(raw)?;
					let out = #call_expr?;
					::core::result::Result::Ok(#crate_path::IntoToolResult::into_tool_result(out))
				}),
			}
		}
	})
}
