//! End-to-end LeptosKit MCP reference example (`mcp-budget`).
//!
//! Demonstrates:
//! - Hierarchical access levels via [`leptoskit_mcp::levels!`] with `default_cap`
//! - A single-source-of-truth [`Guide`] served as server instructions, prompt,
//!   resource, MCP Skill, and generated provider docs
//! - Standalone `#[mcp::tool]`, `#[mcp::resource]`, `#[mcp::prompt]`,
//!   `#[mcp::app]` (`io.modelcontextprotocol/ui`), and `#[mcp::event]`
//! - Stateless MRTR confirmations (`confirm = "..."`) and async MCP Tasks
//! - Cross-platform builder-style AI connection and downgradeable consent UI

use std::time::Duration;

use leptoskit::auth_ui::Consent;
use leptoskit::mcp_ui::ConnectAi;
use leptoskit::mcp_ui::ConnectedAiApps;
use leptoskit::mcp_ui::PersonalAccessTokens;
use leptoskit::mcp_ui::ProviderCard;
use leptoskit::mcp_ui::consent_access_levels;
use leptoskit::prelude::*;
use leptoskit_config::LeptoskitConfig;
use leptoskit_mcp::CallToolResult;
use leptoskit_mcp::Guide;
use leptoskit_mcp::McpApp;
use leptoskit_mcp::McpAppCsp;
use leptoskit_mcp::PromptCx;
use leptoskit_mcp::PromptMessages;
use leptoskit_mcp::ResourceContent;
use leptoskit_mcp::ResourceCx;
use leptoskit_mcp::Server;
use leptoskit_mcp::ToolCx;
use serde::Deserialize;
use serde::Serialize;
use serde_json::json;

leptoskit_mcp::levels! {
	#[default_cap = Propose]
	/// Cumulative access tiers granted to AI assistants on OAuth consent and PAT creation.
	pub enum BudgetLevel {
		/// Inspect envelopes, balances, and monthly summaries without changing data.
		#[title = "Read only"]
		Read = "budget:read",
		/// Inspect data and stage budget allocations for human review.
		#[title = "Suggest changes"]
		Propose = "budget:propose",
		/// Directly clear envelopes, apply allocations, and import statements.
		#[title = "Full control"]
		Write = "budget:write",
	}
}

/// Typed event published whenever an envelope changes.
#[leptoskit_mcp::event(topic = "budget.envelope.updated")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeUpdated {
	/// Envelope name (e.g. `"Groceries"`).
	pub envelope: String,
	/// Updated balance in minor units (cents).
	pub balance_cents: i64,
}

/// Interactive MCP App (`io.modelcontextprotocol/ui`) showing the monthly overview.
#[leptoskit_mcp::app(
	uri = "ui://mcp-budget/overview",
	title = "Budget Overview",
	scope = BudgetLevel::Read
)]
/// Interactive budget envelope card rendered in hosts supporting MCP Apps.
#[must_use]
pub fn budget_overview_app() -> McpApp {
	McpApp::sandboxed_widget(
		"budget-overview",
		"ui://mcp-budget/overview",
		"Budget Overview",
		"# Monthly Envelopes\n- Groceries: $320.00 remaining\n- Utilities: $140.00 remaining",
	)
	.description("Interactive envelope balance overview card.")
	.csp(McpAppCsp::new().connect_domain("https://budget.example.com"))
}

/// Single-source-of-truth domain guide published to every AI provider.
#[must_use]
pub fn budget_guide() -> Guide {
	Guide::new("budget-guide")
		.title("MCP Budget Guide")
		.description("Domain rules and safe operating guidance for MCP Budget assistants.")
		.expose_as_resource("budget://guide/rules", "Budget Rules")
		.expose_as_prompt(
			"budget_onboarding",
			"Explain how to inspect and update envelopes safely.",
		)
		.static_rules(
			"- Always inspect current envelope balances with `list_envelopes` before proposing changes.\n\
			 - Pass currency amounts as integer cents (`amount_cents`) to avoid rounding errors.",
		)
		.level_instructions(|level: BudgetLevel| match level {
			BudgetLevel::Read => {
				"You have read-only access: inspect envelopes and answer questions without modifying data."
			}
			BudgetLevel::Propose => {
				"Prefer `propose_allocation` so the account owner can review transfers before applying."
			}
			BudgetLevel::Write => {
				"Destructive resets such as `clear_envelope` require explicit user confirmation."
			}
		})
}

/// Lists all monthly envelopes with remaining balances.
#[leptoskit_mcp::tool(
	read_only = true,
	scope = BudgetLevel::Read,
	ui = "ui://mcp-budget/overview"
)]
pub async fn list_envelopes(_cx: &ToolCx) -> leptoskit_mcp::Result<CallToolResult> {
	Ok(CallToolResult::structured_with_text(
		"Groceries: $320.00 remaining; Utilities: $140.00 remaining",
		json!({
			"envelopes": [
				{ "name": "Groceries", "remainingCents": 32_000 },
				{ "name": "Utilities", "remainingCents": 14_000 }
			]
		}),
	))
}

/// Proposes moving funds into a target envelope for user approval.
///
/// # Arguments
///
/// * `envelope` - Target envelope name (for example `"Groceries"`).
/// * `amount_cents` - Amount in cents to propose allocating.
#[leptoskit_mcp::tool(scope = BudgetLevel::Propose)]
pub async fn propose_allocation(
	_cx: &ToolCx,
	envelope: String,
	amount_cents: i64,
) -> leptoskit_mcp::Result<CallToolResult> {
	Ok(CallToolResult::structured(json!({
		"status": "proposed",
		"envelope": envelope,
		"amountCents": amount_cents,
	})))
}

/// Clears all budgeted funds from an envelope after explicit confirmation.
///
/// # Arguments
///
/// * `envelope` - Envelope name to zero out.
#[leptoskit_mcp::tool(
	destructive = true,
	scope = BudgetLevel::Write,
	confirm = "Clear all budgeted funds from {envelope}?"
)]
pub async fn clear_envelope(
	_cx: &ToolCx,
	envelope: String,
) -> leptoskit_mcp::Result<CallToolResult> {
	Ok(CallToolResult::structured(json!({
		"cleared": envelope,
		"balanceCents": 0,
	})))
}

/// Asynchronously imports a bank CSV statement as an MCP Task.
///
/// # Arguments
///
/// * `rows` - Number of statement rows to import.
#[leptoskit_mcp::tool(task = true, scope = BudgetLevel::Write)]
pub async fn import_statement(_cx: &ToolCx, rows: u32) -> leptoskit_mcp::Result<CallToolResult> {
	tokio::time::sleep(Duration::from_millis(15)).await;
	Ok(CallToolResult::structured(json!({
		"importedRows": rows,
	})))
}

/// Reads the live summary markdown for one envelope by name.
#[leptoskit_mcp::resource(
	uri = "budget://envelopes/{name}",
	title = "Envelope Summary",
	mime_type = "text/markdown",
	scope = BudgetLevel::Read
)]
pub async fn read_envelope(
	_cx: &ResourceCx,
	name: String,
) -> leptoskit_mcp::Result<ResourceContent> {
	Ok(ResourceContent::markdown(format!(
		"# Envelope: {name}\n\nStatus: Active\n"
	)))
}

/// Guided monthly review workflow prompt for assistants.
///
/// # Arguments
///
/// * `month` - Optional `YYYY-MM` month label to review.
#[leptoskit_mcp::prompt(name = "monthly_review", scope = BudgetLevel::Read)]
pub async fn monthly_review(
	_cx: &PromptCx,
	month: Option<String>,
) -> leptoskit_mcp::Result<PromptMessages> {
	let target = month.unwrap_or_else(|| "this month".to_owned());
	Ok(PromptMessages::user(format!(
		"Inspect all envelopes with `list_envelopes`, summarize spending for {target}, and propose balanced adjustments."
	)))
}

/// Builds the complete [`Server`] configured from `leptoskit.toml`.
///
/// # Errors
///
/// Returns [`leptoskit_mcp::McpError::Config`] if `[mcp]` settings are invalid.
pub fn build_mcp_server(config: &LeptoskitConfig) -> leptoskit_mcp::Result<Server> {
	Server::builder()
		.from_config(config)?
		.levels::<BudgetLevel>()
		.guide(budget_guide())
		.build()
}

/// Loads `examples/mcp_budget/leptoskit.toml` compiled into the example crate.
///
/// # Errors
///
/// Returns a config error if the TOML fails validation.
pub fn load_example_config() -> Result<LeptoskitConfig, leptoskit_config::ConfigError> {
	LeptoskitConfig::from_toml(
		include_str!("../leptoskit.toml"),
		std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
	)
}

/// Cross-platform builder-style AI connection and OAuth consent screens.
pub mod ui {
	use super::*;

	/// Settings screen combining one-click AI connection instructions,
	/// unified OAuth + PAT connected apps, and scoped Personal Access Tokens.
	#[component]
	pub fn AiSettingsScreen() -> Element {
		View()
			.class(
				"w-full max-w-[880px] self-center flex-col gap-4 px-3 py-5 md:gap-6 md:p-8 \
				 text-slate-900 dark:text-slate-100",
			)
			.child(
				View()
					.class("flex-col gap-1")
					.child(
						Text("MCP Budget")
							.class("text-sm font-semibold text-emerald-800 dark:text-emerald-300"),
					)
					.child(Heading(1, "AI connections").class("text-3xl font-bold tracking-tight")),
			)
			.child(
				ConnectAi::new()
					.customize_providers(|registry| {
						registry.add(
							ProviderCard::new(
								"acme",
								"Acme Assistant",
								"Custom internal assistant configured via [mcp.plugins.custom.acme].",
							)
							.badge("Custom")
							.step("Copy the MCP endpoint URL above.")
							.step("Paste it into Acme Assistant → Connectors."),
						);
					})
					.into_view(),
			)
			.child(ConnectedAiApps::new().into_view())
			.child(PersonalAccessTokens::new().into_view())
	}

	/// OAuth 2.1 consent screen with downgradeable [`BudgetLevel`] radio options
	/// preselected at `BudgetLevel::Propose` (`#[default_cap]`).
	#[component]
	pub fn BudgetConsentScreen(request: Option<String>) -> Element {
		Consent::new(request.as_deref())
			.access_levels(consent_access_levels::<BudgetLevel>())
			.into_view()
	}
}
