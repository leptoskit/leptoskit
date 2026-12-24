//! Per-environment Test & Seeding MCP policies, break-glass windows,
//! bounded production Canary Mode, and environment-bound test token RPCs.
//!
//! All deployed environments start [`TestMcpMode::Disabled`] by default.
//!
//! - Non-production environments (`staging`, `preview`) can be set to
//!   [`TestMcpMode::Enabled`] by owners, admins, or developers (or declared via
//!   `[cloud.environments.<name>] test_mcp = true` in `leptoskit.toml`).
//! - Production environments can never be set to [`TestMcpMode::Enabled`];
//!   they require an owner or admin with a fresh 5-minute sign-in / MFA
//!   step-up to either open a time-boxed [`TestMcpMode::Window`] (up to 4
//!   hours, mandatory reason) or enable bounded [`TestMcpMode::Canary`] mode
//!   (mandatory reason, strict domain allowlist, active synthetic user cap,
//!   TTL cap, and `canary = true` fixtures only).
//!
//! Agents connect via Streamable HTTP MCP `2026-07-28` at [`TEST_MCP_PATH`]
//! using an environment-bound `test_data` (non-prod) or `test_canary`
//! (production) API token or Cloud CLI OAuth bearer token.

use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

use crate::projects::EnvironmentKind;
use crate::tokens::CreatedToken;

/// Streamable HTTP MCP `2026-07-28` endpoint served by the control plane for
/// one project environment.
pub const TEST_MCP_PATH: &str = "/api/{organization}/{project}/{environment}/test-mcp";

/// Maximum duration of a time-boxed break-glass window, in minutes (4 hours).
pub const MAX_WINDOW_MINUTES: u32 = 4 * 60;

/// Default duration of a time-boxed break-glass window, in minutes (1 hour).
pub const DEFAULT_WINDOW_MINUTES: u32 = 60;

/// Hard cap on active synthetic test accounts in production Canary/Window mode.
pub const PRODUCTION_MAX_ACTIVE_USERS: u32 = 25;

/// Default active synthetic test account cap in production.
pub const PRODUCTION_DEFAULT_ACTIVE_USERS: u32 = 10;

/// Hard cap on synthetic test account TTL in production, in minutes (24 hours).
pub const PRODUCTION_MAX_TTL_MINUTES: u32 = 24 * 60;

/// Default synthetic test account TTL in production, in minutes (1 hour).
pub const PRODUCTION_DEFAULT_TTL_MINUTES: u32 = 60;

/// Hard cap on active synthetic test accounts in non-production environments.
pub const NON_PROD_MAX_ACTIVE_USERS: u32 = 1_000;

/// Default active synthetic test account cap in non-production environments.
pub const NON_PROD_DEFAULT_ACTIVE_USERS: u32 = 200;

/// Hard cap on synthetic test account TTL in non-production, in minutes (7 days).
pub const NON_PROD_MAX_TTL_MINUTES: u32 = 7 * 24 * 60;

/// Default synthetic test account TTL in non-production, in minutes (72 hours).
pub const NON_PROD_DEFAULT_TTL_MINUTES: u32 = 72 * 60;

/// Maximum lifetime of an environment-bound `test_data` or `test_canary` API
/// token, in hours (30 days).
pub const MAX_TEST_TOKEN_HOURS: u32 = 30 * 24;

/// Default lifetime of a non-production `test_data` token, in hours (7 days).
pub const DEFAULT_TEST_DATA_TOKEN_HOURS: u32 = 7 * 24;

/// Default lifetime of a production `test_canary` token, in hours (24 hours).
pub const DEFAULT_TEST_CANARY_TOKEN_HOURS: u32 = 24;

/// Operating mode of an environment's Test & Seeding MCP endpoint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, leptoskit_db::Enum)]
pub enum TestMcpMode {
	/// Off: `POST .../test-mcp` returns `403 test_mcp_disabled`.
	#[default]
	#[db(rename = "disabled")]
	Disabled,
	/// Always on for non-production environments (`staging`, `preview`).
	/// Refused on `production`.
	#[db(rename = "enabled")]
	Enabled,
	/// Time-boxed break-glass window (up to 4 hours, mandatory reason,
	/// Owner/Admin + fresh MFA on `production`). Auto-closes on expiry.
	#[db(rename = "window")]
	Window,
	/// Bounded recurring synthetic canary verification (mandatory reason,
	/// Owner/Admin + fresh MFA on `production`, strict caps, `canary = true`
	/// fixtures only, RPC bridge off by default).
	#[db(rename = "canary")]
	Canary,
}

/// Effective policy view returned by [`test_mcp_policy`] and
/// [`configure_test_mcp`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TestMcpPolicyView {
	pub organization: String,
	pub project: String,
	pub environment: String,
	pub environment_kind: EnvironmentKind,
	/// Stored mode (may be `Window` even if expired; inspect `active`).
	pub mode: TestMcpMode,
	/// Whether the MCP endpoint is currently accepting requests (`true` for
	/// `Enabled`, `Canary`, or a non-expired `Window`).
	pub active: bool,
	/// Relative MCP endpoint path (`/api/{org}/{project}/{env}/test-mcp`).
	pub endpoint_path: String,
	/// Absolute MCP endpoint URL (`{origin}/api/{org}/{project}/{env}/test-mcp`).
	pub endpoint_url: String,
	/// When an active break-glass window auto-closes.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub window_expires_at: Option<Timestamp>,
	/// Allowed synthetic email domains enforced by Cloud (intersected with the
	/// app's own `[cloud.test_mcp]` domains).
	pub allowed_domains: Vec<String>,
	/// Maximum active synthetic test accounts permitted by Cloud.
	pub max_active_users: u32,
	/// Maximum synthetic test account TTL in minutes permitted by Cloud.
	pub max_ttl_minutes: u32,
	/// Whether `test_call_rpc` is published by this MCP endpoint.
	pub allow_rpc_bridge: bool,
	/// Reason recorded when this policy was configured.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<String>,
	/// Number of synthetic accounts swept when `cleanup = true` accompanied a
	/// disable call.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub swept_accounts: Option<u32>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub updated_at: Option<Timestamp>,
}

/// Request payload for [`configure_test_mcp`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TestMcpConfigInput {
	/// Target operating mode.
	pub mode: TestMcpMode,
	/// Duration in minutes for [`TestMcpMode::Window`] (1..=240; default 60).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub window_minutes: Option<u32>,
	/// Allowed synthetic email domains (must be `*.invalid` or `*.example`;
	/// defaults to `["test.invalid"]` on non-prod or `["canary.invalid"]` on
	/// production).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub allowed_domains: Option<Vec<String>>,
	/// Maximum active synthetic accounts (clamped to environment hard caps).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_active_users: Option<u32>,
	/// Maximum synthetic account TTL in minutes (clamped to environment hard caps).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_ttl_minutes: Option<u32>,
	/// Whether to expose `test_call_rpc` (defaults to `true` on non-prod,
	/// `false` on production `Canary`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub allow_rpc_bridge: Option<bool>,
	/// Audit reason (mandatory for `Window` and `Canary` on `production`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<String>,
	/// When disabling, also sweep active synthetic accounts in the running app.
	#[serde(default)]
	pub cleanup: bool,
}

/// Reads an environment's current Test & Seeding MCP policy and endpoint URL.
///
/// # Errors
///
/// `NotFound` if the project or environment isn't visible to the caller.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "test_mcp")]
#[rpc::query]
pub async fn test_mcp_policy(
	cx: &rpc::QueryCx,
	organization: String,
	project: String,
	environment: String,
) -> rpc::Result<TestMcpPolicyView> {
	crate::server::test_mcp::policy(cx, &organization, &project, &environment).await
}

/// Enables, disables, opens a break-glass window, or configures bounded Canary
/// Mode for an environment's Test & Seeding MCP.
///
/// On `production`, requires an organisation owner/admin or project admin with
/// a fresh 5-minute sign-in / MFA step-up, rejects `TestMcpMode::Enabled`, and
/// requires a non-empty `reason` for `Window` and `Canary`.
///
/// # Errors
///
/// `Forbidden` for API tokens, insufficient roles, or stale sign-in/MFA on
/// production; `Invalid` for invalid mode/bounds/domains/reason; `NotFound` if
/// the project or environment isn't visible.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "test_mcp")]
#[rpc::action]
pub async fn configure_test_mcp(
	cx: &rpc::ActionCx,
	organization: String,
	project: String,
	environment: String,
	input: TestMcpConfigInput,
) -> rpc::Result<TestMcpPolicyView> {
	Box::pin(crate::server::test_mcp::configure(
		cx,
		organization,
		project,
		environment,
		input,
	))
	.await
}

/// Mints a short-lived, environment-bound API token scoped strictly to one
/// environment's Test & Seeding MCP (`test_data` on non-production environments;
/// `test_canary` on `production`, requiring Owner/Admin + fresh 5-minute MFA).
///
/// # Errors
///
/// `Forbidden` for API tokens, insufficient roles, or stale MFA on production;
/// `Invalid` for invalid name/lifetime; `Conflict` if a live token shares the
/// name; `NotFound` if the project or environment isn't visible.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "test_mcp")]
#[rpc::action]
pub async fn create_test_mcp_token(
	cx: &rpc::ActionCx,
	organization: String,
	project: String,
	environment: String,
	name: String,
	#[serde(default, skip_serializing_if = "Option::is_none")] expires_in_hours: Option<u32>,
) -> rpc::Result<CreatedToken> {
	Box::pin(crate::server::test_mcp::create_token(
		cx,
		organization,
		project,
		environment,
		name,
		expires_in_hours,
	))
	.await
}
