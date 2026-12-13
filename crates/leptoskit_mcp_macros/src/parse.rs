//! Shared parsing helpers for `leptoskit_mcp_macros`.

use std::collections::HashMap;

use proc_macro2::Span;
use proc_macro2::TokenStream;
use quote::quote;
use syn::Attribute;
use syn::Expr;
use syn::ExprLit;
use syn::FnArg;
use syn::GenericArgument;
use syn::Ident;
use syn::Lit;
use syn::LitBool;
use syn::LitInt;
use syn::LitStr;
use syn::Meta;
use syn::Pat;
use syn::Path;
use syn::PathArguments;
use syn::Token;
use syn::Type;
use syn::ext::IdentExt;
use syn::parse::Parse;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;

/// One `key = value` or bare flag entry inside `#[mcp::*(...)]`.
pub(crate) struct MacroOption {
	pub key: Ident,
	pub value: Option<Expr>,
}

impl Parse for MacroOption {
	fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
		let key = Ident::parse_any(input)?;
		let value = if input.peek(Token![=]) {
			input.parse::<Token![=]>()?;
			Some(input.parse::<Expr>()?)
		} else {
			None
		};

		Ok(Self { key, value })
	}
}

/// Parses a comma-separated option list `key = value, flag, ...`.
pub(crate) fn parse_options(args: TokenStream) -> syn::Result<Vec<MacroOption>> {
	if args.is_empty() {
		return Ok(Vec::new());
	}

	let parsed =
		syn::parse::Parser::parse2(Punctuated::<MacroOption, Token![,]>::parse_terminated, args)?;
	Ok(parsed.into_iter().collect())
}

pub(crate) fn expect_str(option: &MacroOption) -> syn::Result<LitStr> {
	let Some(expr) = &option.value else {
		return Err(syn::Error::new(
			option.key.span(),
			format!(
				"`{}` expects a string literal, e.g. `{} = \"...\"`",
				option.key, option.key
			),
		));
	};

	match expr {
		Expr::Lit(ExprLit {
			lit: Lit::Str(lit), ..
		}) => Ok(lit.clone()),
		_ => Err(syn::Error::new(
			expr.span(),
			format!("`{}` must be a string literal", option.key),
		)),
	}
}

pub(crate) fn expect_bool(option: &MacroOption) -> syn::Result<bool> {
	let Some(expr) = &option.value else {
		return Ok(true);
	};

	match expr {
		Expr::Lit(ExprLit {
			lit: Lit::Bool(LitBool { value, .. }),
			..
		}) => Ok(*value),
		_ => Err(syn::Error::new(
			expr.span(),
			format!("`{}` must be `true` or `false`", option.key),
		)),
	}
}

pub(crate) fn expect_u64(option: &MacroOption) -> syn::Result<u64> {
	let Some(expr) = &option.value else {
		return Err(syn::Error::new(
			option.key.span(),
			format!("`{}` expects an integer literal", option.key),
		));
	};

	match expr {
		Expr::Lit(ExprLit {
			lit: Lit::Int(LitInt { .. }),
			..
		}) => {
			if let Expr::Lit(ExprLit {
				lit: Lit::Int(int), ..
			}) = expr
			{
				int.base10_parse::<u64>()
			} else {
				unreachable!()
			}
		}
		_ => Err(syn::Error::new(
			expr.span(),
			format!("`{}` must be an unsigned integer literal", option.key),
		)),
	}
}

pub(crate) fn expect_expr(option: &MacroOption) -> syn::Result<Expr> {
	option.value.clone().ok_or_else(|| {
		syn::Error::new(
			option.key.span(),
			format!(
				"`{}` expects a value, e.g. `{} = ...`",
				option.key, option.key
			),
		)
	})
}

pub(crate) fn parse_crate_path(explicit: Option<&LitStr>) -> syn::Result<Path> {
	match explicit {
		Some(lit) => syn::parse_str::<Path>(&lit.value())
			.map_err(|error| syn::Error::new(lit.span(), format!("invalid `crate` path: {error}"))),
		None => Ok(syn::parse_quote!(::leptoskit_mcp)),
	}
}

/// Extracts `///` doc comments into a summary description and per-argument docs
/// parsed from an optional `# Arguments` markdown section.
pub(crate) fn extract_docs(attrs: &[Attribute]) -> (String, HashMap<String, String>) {
	let mut lines = Vec::new();

	for attr in attrs {
		if !attr.path().is_ident("doc") {
			continue;
		}

		if let Meta::NameValue(nv) = &attr.meta
			&& let Expr::Lit(ExprLit {
				lit: Lit::Str(lit), ..
			}) = &nv.value
		{
			let line = lit.value();
			lines.push(line.strip_prefix(' ').unwrap_or(&line).to_owned());
		}
	}

	split_arguments_section(&lines)
}

fn split_arguments_section(lines: &[String]) -> (String, HashMap<String, String>) {
	let mut summary = Vec::new();
	let mut arg_docs: HashMap<String, String> = HashMap::new();
	let mut in_args = false;
	let mut current_arg: Option<String> = None;

	for line in lines {
		let trimmed = line.trim();

		if trimmed.eq_ignore_ascii_case("# arguments")
			|| trimmed.eq_ignore_ascii_case("## arguments")
		{
			in_args = true;
			current_arg = None;
			continue;
		}

		if in_args && trimmed.starts_with('#') {
			in_args = false;
			current_arg = None;
		}

		if !in_args {
			summary.push(line.as_str());
			continue;
		}

		if let Some((name, desc)) = parse_arg_bullet(trimmed) {
			arg_docs.insert(name.clone(), desc);
			current_arg = Some(name);
		} else if !trimmed.is_empty()
			&& let Some(arg) = &current_arg
			&& let Some(entry) = arg_docs.get_mut(arg)
		{
			if !entry.is_empty() {
				entry.push(' ');
			}

			entry.push_str(trimmed);
		}
	}

	(summary.join("\n").trim().to_owned(), arg_docs)
}

fn parse_arg_bullet(trimmed: &str) -> Option<(String, String)> {
	let rest = trimmed
		.strip_prefix("* ")
		.or_else(|| trimmed.strip_prefix("- "))?;
	let rest = rest.strip_prefix('`')?;
	let (name, after) = rest.split_once('`')?;
	let desc = after
		.trim_start()
		.trim_start_matches(['-', ':'])
		.trim()
		.to_owned();
	Some((name.trim().to_owned(), desc))
}

/// Checks whether a function argument is a context reference like `cx: &ToolCx`.
pub(crate) fn is_context_arg(arg: &FnArg, expected_ident: &str) -> bool {
	let FnArg::Typed(pat_type) = arg else {
		return false;
	};
	let Type::Reference(reference) = pat_type.ty.as_ref() else {
		return false;
	};
	let Type::Path(type_path) = reference.elem.as_ref() else {
		return false;
	};
	type_path
		.path
		.segments
		.last()
		.is_some_and(|seg| seg.ident == expected_ident)
}

/// Extracts `(ident, unraw_name, type, field_doc)` from a typed function param.
pub(crate) fn parse_typed_arg(
	arg: &FnArg,
	fallback_docs: &HashMap<String, String>,
) -> syn::Result<(Ident, String, Type, String)> {
	let FnArg::Typed(pat_type) = arg else {
		return Err(syn::Error::new(
			arg.span(),
			"MCP handlers must be free functions, not methods taking `self`",
		));
	};
	let Pat::Ident(pat_ident) = pat_type.pat.as_ref() else {
		return Err(syn::Error::new(
			pat_type.pat.span(),
			"MCP handler arguments must be plain identifiers",
		));
	};
	let ident = pat_ident.ident.clone();
	let wire_name = ident.unraw().to_string();
	let (direct_doc, _) = extract_docs(&pat_type.attrs);
	let doc = if direct_doc.is_empty() {
		fallback_docs.get(&wire_name).cloned().unwrap_or_default()
	} else {
		direct_doc
	};

	Ok((ident, wire_name, (*pat_type.ty).clone(), doc))
}

/// Returns the inner type `T` if `ty` is `Option<T>`.
pub(crate) fn option_inner(ty: &Type) -> Option<&Type> {
	let Type::Path(type_path) = ty else {
		return None;
	};
	let last = type_path.path.segments.last()?;

	if last.ident != "Option" {
		return None;
	}

	let PathArguments::AngleBracketed(args) = &last.arguments else {
		return None;
	};

	match args.args.first()? {
		GenericArgument::Type(inner) => Some(inner),
		_ => None,
	}
}

/// Returns `true` if the attribute list contains `#[deprecated]`.
pub(crate) fn has_deprecated(attrs: &[Attribute]) -> bool {
	attrs.iter().any(|attr| attr.path().is_ident("deprecated"))
}

/// Converts scope expressions into a `const`-compatible `&'static [&'static str]`
/// slice supporting both `"scope"` string literals and typed `scopes!`/`levels!`
/// enum variants with `const fn as_str(self) -> &'static str`.
pub(crate) fn scope_slice_tokens(scopes: &[Expr]) -> TokenStream {
	if scopes.is_empty() {
		return quote!(&[]);
	}
	let items = scopes.iter().map(|expr| match expr {
		Expr::Lit(ExprLit {
			lit: Lit::Str(lit), ..
		}) => quote!(#lit),
		other => quote!((#other).as_str()),
	});

	quote!(&[#(#items),*])
}

/// Produces a `const fn` option expression `Option<&'static str>`.
pub(crate) fn opt_str_tokens(value: Option<&str>) -> TokenStream {
	value.map_or_else(
		|| quote!(::core::option::Option::None),
		|text| quote!(::core::option::Option::Some(#text)),
	)
}

/// Produces an `Option<bool>` token expression.
pub(crate) fn opt_bool_tokens(value: Option<bool>) -> TokenStream {
	value.map_or_else(
		|| quote!(::core::option::Option::None),
		|flag| quote!(::core::option::Option::Some(#flag)),
	)
}

/// Produces an `Option<u64>` token expression.
pub(crate) fn opt_u64_tokens(value: Option<u64>) -> TokenStream {
	value.map_or_else(
		|| quote!(::core::option::Option::None),
		|num| quote!(::core::option::Option::Some(#num)),
	)
}

/// Validates that an identifier-like MCP name is non-empty and safe on the wire.
pub(crate) fn validate_non_empty(span: Span, field: &str, value: &str) -> syn::Result<()> {
	if value.trim().is_empty() {
		return Err(syn::Error::new(
			span,
			format!("`{field}` must not be empty"),
		));
	}

	Ok(())
}
