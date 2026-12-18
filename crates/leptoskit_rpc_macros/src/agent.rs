//! Shared policy on an existing RPC operation.

use convert_case::Case;
use convert_case::Converter;
use proc_macro2::TokenStream;
use quote::quote;
use syn::Expr;
use syn::ItemFn;
use syn::Lit;
use syn::LitStr;
use syn::Meta;
use syn::Path;

use crate::ApiArgs;
use crate::OperationKind;

#[derive(Default)]
pub(super) struct Options {
	enabled: bool,
	cli: Option<bool>,
	mcp: Option<bool>,
	group: Option<LitStr>,
	verb: Option<LitStr>,
	destructive: bool,
	confirm: Option<LitStr>,
}

impl Options {
	pub(super) fn parse(&mut self, meta: &Meta) -> syn::Result<bool> {
		let Some(key) = meta.path().get_ident() else {
			return Ok(false);
		};
		match (key.to_string().as_str(), meta) {
			("agent", Meta::Path(_)) if !self.enabled => self.enabled = true,
			("destructive", Meta::Path(_)) if !self.destructive => self.destructive = true,
			(name @ ("cli" | "mcp"), Meta::NameValue(pair)) => {
				let slot = if name == "cli" {
					&mut self.cli
				} else {
					&mut self.mcp
				};
				if let Expr::Lit(lit) = &pair.value
					&& let Lit::Bool(value) = &lit.lit
					&& slot.replace(value.value).is_none()
				{
					return Ok(true);
				}
				return Err(syn::Error::new_spanned(
					pair,
					"expected one true or false value",
				));
			}
			(name @ ("group" | "verb" | "confirm"), Meta::NameValue(pair)) => {
				let slot = match name {
					"group" => &mut self.group,
					"verb" => &mut self.verb,
					_ => &mut self.confirm,
				};
				let value = crate::string_value(&pair.value, name)?;
				if value.value().trim().is_empty() || slot.replace(value).is_some() {
					return Err(syn::Error::new_spanned(
						pair,
						"expected one nonempty string",
					));
				}
			}
			_ => return Ok(false),
		}
		Ok(true)
	}

	pub(super) fn validate(&self, args: &ApiArgs, item: &TokenStream) -> syn::Result<()> {
		let err = |message| syn::Error::new_spanned(item, message);
		if !self.enabled {
			if self.cli.is_some()
				|| self.mcp.is_some()
				|| self.group.is_some()
				|| self.verb.is_some()
				|| self.destructive
				|| self.confirm.is_some()
			{
				return Err(err("agent options require #[api(agent, ...)]"));
			}
			return Ok(());
		}
		let function = syn::parse2::<ItemFn>(item.clone()).ok();
		let kind = function
			.as_ref()
			.and_then(|f| f.attrs.iter().find_map(crate::operation_attribute));
		if !matches!(
			kind,
			Some(OperationKind::Query | OperationKind::Mutation | OperationKind::Action)
		) || args.internal
		{
			return Err(err("agent requires a public RPC query, mutation or action"));
		}
		if args.scopes.is_empty() {
			return Err(err("agent requires at least one explicit scope"));
		}
		if let Some(f) = function
			&& crate::strip_arguments_section(&crate::docs_of(&f.attrs))
				.trim()
				.is_empty()
		{
			return Err(err("document the agent operation with a doc comment"));
		}
		if self.destructive && self.confirm.is_none() {
			return Err(err("destructive operations require a confirm prompt"));
		}
		if self.confirm.is_some() && (kind == Some(OperationKind::Query) || self.cli == Some(true))
		{
			return Err(err(
				"confirmation requires an MCP-only write; direct RPC cannot collect approval",
			));
		}
		if !self.cli_enabled() && self.mcp == Some(false) {
			return Err(err("agent must enable at least one surface"));
		}
		Ok(())
	}

	fn cli_enabled(&self) -> bool {
		self.cli.unwrap_or(self.confirm.is_none())
	}

	pub(super) fn descriptor(
		&self,
		kind: OperationKind,
		name: &LitStr,
		krate: &Path,
	) -> TokenStream {
		if !self.enabled {
			return quote!(::core::option::Option::None);
		}
		let cli = self.cli_enabled();
		let mcp = self.mcp.unwrap_or(true);
		let verb = self.verb.clone().unwrap_or_else(|| {
			let value = Converter::new()
				.to_case(Case::Kebab)
				.convert(name.value().replace('.', "-"));
			LitStr::new(&value, name.span())
		});
		let optional = |value: &Option<LitStr>| {
			value.as_ref().map_or_else(
				|| quote!(::core::option::Option::None),
				|s| quote!(::core::option::Option::Some(#s)),
			)
		};
		let group = optional(&self.group);
		let confirm = optional(&self.confirm);
		let effect = if self.destructive {
			quote!(Destructive)
		} else if kind == OperationKind::Query {
			quote!(Read)
		} else {
			quote!(Write)
		};
		quote!(::core::option::Option::Some(#krate::spec::AgentOperation {
			cli: #cli, mcp: #mcp, group: #group, verb: #verb,
			effect: #krate::spec::AgentEffect::#effect, confirm: #confirm,
		}))
	}
}
