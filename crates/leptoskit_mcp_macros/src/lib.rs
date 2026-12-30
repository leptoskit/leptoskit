//! <!-- {=mcpMacrosSummary|trim|linePrefix:"//! ":true} -->
//!
//! Procedural macros (`#[mcp::tool]`, `#[mcp::hidden]`, `#[mcp::resource]`,
//! `#[mcp::prompt]`, `#[mcp::app]`, `#[mcp::event]`) for publishing typed RPC operations
//! and standalone handlers as MCP capabilities through `leptoskit_mcp` or `leptoskit::mcp`.
//!
//! <!-- {/mcpMacrosSummary} -->
//!
//! Procedural macros for `leptoskit_mcp`.
//!
//! Use these attributes through `leptoskit_mcp` (or `leptoskit::mcp`):
//!
//! - `#[mcp::tool]` — publishes an existing `#[api]` / `#[rpc::*]` operation or
//!   a standalone `async fn` as an MCP tool.
//! - `#[mcp::hidden]` — excludes an `#[api]` operation from automatic MCP
//!   exposure.
//! - `#[mcp::resource]` — publishes a static URI resource or URI template.
//! - `#[mcp::prompt]` — publishes a prompt template with typed arguments.
//! - `#[mcp::app]` — publishes a sandboxed `ui://` MCP App (SEP-1865).
//! - `#[mcp::event]` — marks a typed event struct for opt-in MCP events &
//!   Standard Webhooks.

mod app;
mod event;
mod fixture;
mod parse;
mod prompt;
mod resource;
mod tool;

use proc_macro::TokenStream;

/// Publishes a function as an MCP tool.
///
/// Place `#[mcp::tool(...)]` **above** `#[api(...)]` / `#[rpc::query]` /
/// `#[rpc::mutation]` / `#[rpc::action]` / `#[rpc::job]` to attach MCP metadata
/// to an existing RPC operation, or place it on a standalone `async fn` taking
/// an optional `&mcp::ToolCx` followed by typed JSON arguments.
#[proc_macro_attribute]
pub fn tool(args: TokenStream, item: TokenStream) -> TokenStream {
	tool::expand_tool(args.into(), item.into())
		.unwrap_or_else(syn::Error::into_compile_error)
		.into()
}

/// Opts an `#[api]` / `#[rpc::*]` operation out of automatic MCP exposure
/// (`expose = "scoped"` or `expose = "public"`).
///
/// Place `#[mcp::hidden]` **above** `#[api(...)]` and `#[rpc::*]`.
#[proc_macro_attribute]
pub fn hidden(args: TokenStream, item: TokenStream) -> TokenStream {
	tool::expand_hidden(args.into(), item.into())
		.unwrap_or_else(syn::Error::into_compile_error)
		.into()
}

/// Publishes a static MCP resource or `{param}` URI template.
#[proc_macro_attribute]
pub fn resource(args: TokenStream, item: TokenStream) -> TokenStream {
	resource::expand_resource(args.into(), item.into())
		.unwrap_or_else(syn::Error::into_compile_error)
		.into()
}

/// Publishes an MCP prompt with typed arguments.
#[proc_macro_attribute]
pub fn prompt(args: TokenStream, item: TokenStream) -> TokenStream {
	prompt::expand_prompt(args.into(), item.into())
		.unwrap_or_else(syn::Error::into_compile_error)
		.into()
}

/// Publishes an interactive MCP App (`io.modelcontextprotocol/ui`, SEP-1865)
/// backed by a `ui://` resource.
#[proc_macro_attribute]
pub fn app(args: TokenStream, item: TokenStream) -> TokenStream {
	app::expand_app(args.into(), item.into())
		.unwrap_or_else(syn::Error::into_compile_error)
		.into()
}

/// Marks a serializable struct as an opt-in MCP event (`McpEvent`) for SSE
/// streams and Standard Webhooks.
#[proc_macro_attribute]
pub fn event(args: TokenStream, item: TokenStream) -> TokenStream {
	event::expand_event(args.into(), item.into())
		.unwrap_or_else(syn::Error::into_compile_error)
		.into()
}

/// Registers a typed UAT / seeding fixture callable through LeptosKit Cloud's
/// Test & Seeding MCP (`leptoskit_mcp::TestHarness`).
///
/// By default (`canary = false`), a fixture is only listed and callable in
/// non-production environment kinds (`staging`, `preview`, `development`).
/// Pass `canary = true` to mark a fixture safe for bounded synthetic canary
/// testing in `production`-kind environments (which also requires
/// `[cloud.test_mcp.production] allow_canary = true` and an active Cloud
/// window/canary policy). Optionally pass `environments = ["staging", "uat"]`
/// to further restrict by environment kind or slug.
#[proc_macro_attribute]
pub fn fixture(args: TokenStream, item: TokenStream) -> TokenStream {
	fixture::expand_fixture(args.into(), item.into())
		.unwrap_or_else(syn::Error::into_compile_error)
		.into()
}

#[cfg(test)]
mod tests {
	use quote::quote;

	#[test]
	fn app_and_event_macros_expand_cleanly() {
		let app_out = crate::app::expand_app(
			quote!(uri = "ui://demo/summary", title = "Budget Summary"),
			quote! {
				/// Interactive budget widget.
				pub fn budget_summary_app() -> McpApp {
					unreachable!()
				}
			},
		)
		.expect("app expansion")
		.to_string();
		assert!(app_out.contains("pub fn budget_summary_app"));

		if cfg!(feature = "server") {
			assert!(app_out.contains("AppDescriptor"));
			assert!(app_out.contains("ui://demo/summary"));
		}

		let event_out = crate::event::expand_event(
			quote!(topic = "budget.transaction.created"),
			quote! {
				/// Fired when a new transaction is recorded.
				pub struct TransactionCreated {
					pub id: String,
				}
			},
		)
		.expect("event expansion")
		.to_string();
		assert!(event_out.contains("pub struct TransactionCreated"));

		if cfg!(feature = "server") {
			assert!(event_out.contains("McpEvent"));
			assert!(event_out.contains("budget.transaction.created"));
		}
	}

	#[test]
	fn rpc_decorated_tool_keeps_function_and_emits_overlay_on_server() {
		let expanded = crate::tool::expand_tool(
			quote!(title = "Read notes", destructive = false),
			quote! {
				#[api(tag = "notes", scope = AccessLevel::Read)]
				#[rpc::query]
				pub async fn list_notes(cx: &rpc::QueryCx) -> rpc::Result<Vec<String>> {
					Ok(Vec::new())
				}
			},
		)
		.expect("expansion succeeds")
		.to_string();

		assert!(expanded.contains("pub async fn list_notes"));

		if cfg!(feature = "server") {
			assert!(expanded.contains("RpcToolOverlay"));
			assert!(expanded.contains("list_notes"));
			assert!(expanded.contains("Read notes"));
		}
	}

	#[test]
	fn shared_operations_keep_policy_on_the_rpc_attribute() {
		let item = quote! {
			#[rpc::api(agent, scope = "notes:write")]
			#[rpc::mutation]
			pub async fn remove(cx: &rpc::MutationCx) -> rpc::Result<()> { Ok(()) }
		};
		for option in [
			quote!(scope = "extra"),
			quote!(confirm = "Remove?"),
			quote!(read_only = true),
			quote!(destructive = false),
			quote!(review_class = "read"),
		] {
			let error = crate::tool::expand_tool(option, item.clone()).unwrap_err();
			assert!(error.to_string().contains("direct RPC"));
		}
		assert!(crate::tool::expand_tool(quote!(name = "delete_note"), item).is_ok());
	}

	#[test]
	fn standalone_tool_extracts_arguments_section_and_cx() {
		let expanded = crate::tool::expand_tool(
			quote!(title = "Echo", read_only = true, scope = "notes:read"),
			quote! {
				/// Echo a greeting.
				///
				/// # Arguments
				///
				/// * `message` - Message to repeat.
				pub async fn echo(cx: &ToolCx, message: String, repeat: Option<u8>) -> Result<String, McpError> {
					let _ = (cx, repeat);
					Ok(message)
				}
			},
		)
		.expect("expansion succeeds")
		.to_string();

		assert!(expanded.contains("pub async fn echo"));

		if cfg!(feature = "server") {
			assert!(expanded.contains("StandaloneToolDescriptor"));
			assert!(expanded.contains("__LeptoskitMcpArgs_echo"));
			assert!(expanded.contains("Message to repeat."));
		}
	}

	#[test]
	fn hidden_marks_overlay_hidden() {
		let expanded = crate::tool::expand_hidden(
			quote!(),
			quote! {
				#[api(scope = "admin:write")]
				#[rpc::mutation]
				pub async fn purge_all(cx: &rpc::MutationCx) -> rpc::Result<()> {
					Ok(())
				}
			},
		)
		.expect("expansion succeeds")
		.to_string();

		assert!(expanded.contains("pub async fn purge_all"));

		if cfg!(feature = "server") {
			assert!(expanded.contains("hidden : true"));
		}
	}

	#[test]
	fn resource_detects_uri_template_and_prompt_detects_optional_args() {
		let res = crate::resource::expand_resource(
			quote!(uri = "app://notes/{id}", mime_type = "text/markdown"),
			quote! {
				/// Read one note.
				pub async fn note_doc(cx: &ResourceCx, id: String) -> Result<ResourceContent, McpError> {
					let _ = (cx, id);
					unreachable!()
				}
			},
		)
		.expect("resource expansion")
		.to_string();

		if cfg!(feature = "server") {
			assert!(res.contains("is_template : true"));
			assert!(res.contains("parse_uri_param"));
		}

		let prompt = crate::prompt::expand_prompt(
			quote!(name = "review_month"),
			quote! {
				/// Review monthly budget.
				pub async fn review_month(month: Option<String>, focus: String) -> Result<PromptMessages, McpError> {
					let _ = (month, focus);
					unreachable!()
				}
			},
		)
		.expect("prompt expansion")
		.to_string();

		if cfg!(feature = "server") {
			assert!(prompt.contains("parse_optional_prompt_arg"));
			assert!(prompt.contains("parse_required_prompt_arg"));
		}
	}

	#[test]
	fn rejects_sync_standalone_tool_and_invalid_review_class() {
		let sync_err = crate::tool::expand_tool(
			quote!(),
			quote! {
				pub fn not_async() -> String {
					String::new()
				}
			},
		)
		.unwrap_err()
		.to_string();
		assert!(sync_err.contains("async fn"));

		let review_err = crate::tool::expand_tool(
			quote!(review_class = "dangerous"),
			quote! {
				pub async fn bad_class() -> Result<String, McpError> {
					Ok(String::new())
				}
			},
		)
		.unwrap_err()
		.to_string();
		assert!(review_err.contains("sensitive_write"));
	}

	#[test]
	fn fixture_macro_emits_descriptor_and_requires_canary_for_production_env() {
		let expanded = crate::fixture::expand_fixture(
			quote!(
				title = "Seed notes",
				environments = ["staging", "uat"]
			),
			quote! {
				/// Seed historical notes for a synthetic user.
				///
				/// # Arguments
				///
				/// * `days` - Number of past days to backfill.
				pub async fn seed_notes(cx: &FixtureCx, days: u32, tag: Option<String>) -> Result<serde_json::Value, McpError> {
					let _ = (cx, days, tag);
					Ok(serde_json::Value::Null)
				}
			},
		)
		.expect("fixture expansion")
		.to_string();

		assert!(expanded.contains("pub async fn seed_notes"));
		if cfg!(feature = "server") {
			assert!(expanded.contains("FixtureDescriptor"));
			assert!(expanded.contains("canary : false"));
			assert!(expanded.contains("staging"));
			assert!(expanded.contains("uat"));
			assert!(expanded.contains("Number of past days to backfill."));
		}

		let canary_ok = crate::fixture::expand_fixture(
			quote!(canary = true, environments = ["staging", "production"]),
			quote! {
				pub async fn canary_probe(cx: &FixtureCx) -> Result<(), McpError> {
					let _ = cx;
					Ok(())
				}
			},
		)
		.expect("canary fixture expansion")
		.to_string();
		if cfg!(feature = "server") {
			assert!(canary_ok.contains("canary : true"));
		}

		let err = crate::fixture::expand_fixture(
			quote!(environments = ["production"]),
			quote! {
				pub async fn bad_prod(cx: &FixtureCx) -> Result<(), McpError> {
					let _ = cx;
					Ok(())
				}
			},
		)
		.unwrap_err()
		.to_string();
		assert!(err.contains("canary = true"), "{err}");
	}
}
