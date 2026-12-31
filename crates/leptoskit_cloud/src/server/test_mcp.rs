//! Control-plane policy management, short-lived environment-bound test tokens,
//! and Streamable HTTP MCP `2026-07-28` proxy for per-environment Test &
//! Seeding MCP ([`crate::test_mcp`]).
//!
//! Every MCP call authenticates through [`CloudIdentify`], enforces strict
//! environment binding for API tokens, checks the environment's
//! [`EnvironmentTestPolicy`] (defaulting to disabled), records every write
//! action in the cloud audit log before forwarding, and mints a single-use
//! 2-minute `lk-platform+jwt` carrying authoritative `env_kind`, `env_name`,
//! `test_policy`, and `reason` claims for the app's `/auth/test/*` and
//! `/_leptoskit/test/*` routes.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use http::HeaderMap;
use http::HeaderValue;
use http::Method;
use http::StatusCode;
use http::header;
use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::CleanupRunResult;
use leptoskit_auth::CreatedTestAccount;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::PLATFORM_TOKEN_TYPE;
use leptoskit_auth::PlatformClaims;
use leptoskit_auth::PlatformOperation;
use leptoskit_auth::PlatformTestPolicy;
use leptoskit_auth::SignedIn;
use leptoskit_auth::TestAccountInfo;
use leptoskit_auth::TestAuthCapabilities;
use leptoskit_auth::TestEnvironmentKind;
use leptoskit_auth::TestSignInResult;
use leptoskit_axum::axum::Json;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::extract::Path;
use leptoskit_axum::axum::extract::Request;
use leptoskit_axum::axum::extract::State;
use leptoskit_axum::axum::response::IntoResponse;
use leptoskit_axum::axum::response::Response;
use leptoskit_axum::axum::routing::post;
use leptoskit_db::Context;
use leptoskit_db::Id;
use leptoskit_db::Json as DbJson;
use leptoskit_db::Timestamp;
use leptoskit_idp::Idp;
use leptoskit_mcp::protocol::HEADER_MISMATCH;
use leptoskit_mcp::protocol::INTERNAL_ERROR;
use leptoskit_mcp::protocol::INVALID_PARAMS;
use leptoskit_mcp::protocol::INVALID_REQUEST;
use leptoskit_mcp::protocol::JsonRpcError;
use leptoskit_mcp::protocol::JsonRpcRequest;
use leptoskit_mcp::protocol::JsonRpcResponse;
use leptoskit_mcp::protocol::METHOD_NOT_FOUND;
use leptoskit_mcp::protocol::PARSE_ERROR;
use leptoskit_mcp::protocol::PROTOCOL_VERSION_LATEST;
use leptoskit_mcp::protocol::is_supported_protocol_version;
use leptoskit_mcp::test_harness::CallTestRpcRequest;
use leptoskit_mcp::test_harness::FixtureInfo;
use leptoskit_mcp::test_harness::RunFixtureRequest;
use leptoskit_mcp::test_harness::TEST_HARNESS_MANIFEST_VERSION;
use leptoskit_mcp::test_harness::TestCleanupResponse;
use leptoskit_mcp::test_harness::TestHarnessManifest;
use leptoskit_rpc as rpc;
use leptoskit_rpc::server::Identify;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;

use super::Services;
use super::audit;
use super::audit::Actor;
use super::authorize;
use super::identity::CloudIdentify;
use super::identity::client;
use super::users::AppAnswer;
use super::users::AppCall;
use super::users::AppDoor;
use super::users::SharedAppRoutes;
use crate::access::Permission;
use crate::access::TokenScope;
use crate::projects::EnvironmentKind;
use crate::tables::Environment;
use crate::tables::EnvironmentTestPolicy;
use crate::tables::NewEnvironmentTestPolicy;
use crate::tables::Placement;
use crate::test_mcp::DEFAULT_TEST_CANARY_TOKEN_HOURS;
use crate::test_mcp::DEFAULT_TEST_DATA_TOKEN_HOURS;
use crate::test_mcp::DEFAULT_WINDOW_MINUTES;
use crate::test_mcp::MAX_TEST_TOKEN_HOURS;
use crate::test_mcp::MAX_WINDOW_MINUTES;
use crate::test_mcp::NON_PROD_DEFAULT_ACTIVE_USERS;
use crate::test_mcp::NON_PROD_DEFAULT_TTL_MINUTES;
use crate::test_mcp::NON_PROD_MAX_ACTIVE_USERS;
use crate::test_mcp::NON_PROD_MAX_TTL_MINUTES;
use crate::test_mcp::PRODUCTION_DEFAULT_ACTIVE_USERS;
use crate::test_mcp::PRODUCTION_DEFAULT_TTL_MINUTES;
use crate::test_mcp::PRODUCTION_MAX_ACTIVE_USERS;
use crate::test_mcp::PRODUCTION_MAX_TTL_MINUTES;
use crate::test_mcp::TEST_MCP_PATH;
use crate::test_mcp::TestMcpConfigInput;
use crate::test_mcp::TestMcpMode;
use crate::test_mcp::TestMcpPolicyView;
use crate::tokens::CreatedToken;

/// How recently someone must have signed in or stepped up with MFA before
/// changing production Test & Seeding MCP policy or minting a production
/// `test_canary` token.
const PROOF_WINDOW: Duration = Duration::from_mins(5);

/// Lifetime of each single-use `lk-platform+jwt` sent to the deployed app.
const PLATFORM_TOKEN_LIFETIME_SECS: i64 = 2 * 60;

/// Maximum incoming MCP JSON-RPC request body size (256 KiB).
const MAX_MCP_BODY_BYTES: usize = 256 * 1024;

/// Maximum actor display name length carried in platform JWTs.
const MAX_ACTOR_NAME_LEN: usize = 100;

/// Maximum audit reason length.
const MAX_REASON_LEN: usize = 200;

/// Maximum allowed synthetic email domains in one environment policy.
const MAX_ALLOWED_DOMAINS: usize = 16;

/// Default synthetic email domain for non-production environments.
const DEFAULT_NON_PROD_DOMAIN: &str = "test.invalid";

/// Default synthetic email domain for production canary/window verification.
const DEFAULT_PROD_DOMAIN: &str = "canary.invalid";

/// MCP protocol header name.
const MCP_PROTOCOL_VERSION_HEADER: &str = "mcp-protocol-version";

/// Builds the Axum router mounting [`TEST_MCP_PATH`].
pub(crate) fn router(mcp: TestMcp) -> Router {
	Router::new()
		.route(
			TEST_MCP_PATH,
			post(handle_mcp)
				.get(method_not_allowed)
				.delete(method_not_allowed),
		)
		.with_state(mcp)
}

async fn method_not_allowed() -> Response {
	let mut response = (
		StatusCode::METHOD_NOT_ALLOWED,
		Json(ErrorResponse {
			error: "method_not_allowed".to_owned(),
			message: "Test & Seeding MCP uses stateless Streamable HTTP POST requests".to_owned(),
			retry_after: None,
		}),
	)
		.into_response();
	response
		.headers_mut()
		.insert(header::ALLOW, HeaderValue::from_static("POST"));
	response
		.headers_mut()
		.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	response
}

/// Shared runtime state for the Control Plane's Test & Seeding MCP HTTP proxy.
#[derive(Clone)]
pub(crate) struct TestMcp {
	inner: Arc<Inner>,
}

struct Inner {
	identify: CloudIdentify,
	services: Services,
	idp: Idp,
	apps: SharedAppRoutes,
}

impl TestMcp {
	pub(crate) fn new(
		identify: CloudIdentify,
		services: Services,
		idp: Idp,
		apps: SharedAppRoutes,
	) -> Self {
		Self {
			inner: Arc::new(Inner {
				identify,
				services,
				idp,
				apps,
			}),
		}
	}
}

/// Requires that the caller is a signed-in person whose sign-in or MFA step-up
/// occurred within the last 5 minutes, consulting `Auth::mfa_status` outside a
/// write transaction so SQLite single-connection pools never contend.
pub(crate) async fn require_fresh_sign_in(context: &Context, what: &str) -> rpc::Result<Timestamp> {
	let me = context
		.get::<SignedIn>()
		.ok_or_else(|| rpc::Error::unauthorized("signed_out: sign in first"))?;

	if me.authenticated_within(PROOF_WINDOW) || me.stepped_up_within(PROOF_WINDOW) {
		return Ok(proved_at(me));
	}

	if let Some(auth) = context.get::<Auth>() {
		let status = auth
			.mfa_status(me.account)
			.await
			.map_err(super::account::auth_error)?;

		if status.totp || status.passkeys > 0 {
			return Err(rpc::Error::forbidden(format!(
				"step_up_required: verify your second factor before you {what}"
			)));
		}
	}

	Err(rpc::Error::forbidden(format!(
		"reauthenticate: sign in again within the last five minutes before you {what}"
	)))
}

/// Pure in-memory re-check of fresh 5-minute proof inside a write transaction.
pub(crate) fn require_fresh_in_memory(context: &Context, what: &str) -> rpc::Result<Timestamp> {
	let me = context
		.get::<SignedIn>()
		.ok_or_else(|| rpc::Error::unauthorized("signed_out: sign in first"))?;

	if me.authenticated_within(PROOF_WINDOW) || me.stepped_up_within(PROOF_WINDOW) {
		return Ok(proved_at(me));
	}

	Err(rpc::Error::forbidden(format!(
		"reauthenticate: sign in again within the last five minutes before you {what}"
	)))
}

fn proved_at(me: &SignedIn) -> Timestamp {
	match me.mfa_at {
		Some(at) if me.stepped_up_within(PROOF_WINDOW) => at.max(me.authenticated_at),
		_ => me.authenticated_at,
	}
}

fn default_domains(kind: EnvironmentKind) -> Vec<String> {
	if kind == EnvironmentKind::Production {
		vec![DEFAULT_PROD_DOMAIN.to_owned()]
	} else {
		vec![DEFAULT_NON_PROD_DOMAIN.to_owned()]
	}
}

const fn default_max_active_users(kind: EnvironmentKind) -> u32 {
	if matches!(kind, EnvironmentKind::Production) {
		PRODUCTION_DEFAULT_ACTIVE_USERS
	} else {
		NON_PROD_DEFAULT_ACTIVE_USERS
	}
}

const fn hard_max_active_users(kind: EnvironmentKind) -> u32 {
	if matches!(kind, EnvironmentKind::Production) {
		PRODUCTION_MAX_ACTIVE_USERS
	} else {
		NON_PROD_MAX_ACTIVE_USERS
	}
}

const fn default_max_ttl_minutes(kind: EnvironmentKind) -> u32 {
	if matches!(kind, EnvironmentKind::Production) {
		PRODUCTION_DEFAULT_TTL_MINUTES
	} else {
		NON_PROD_DEFAULT_TTL_MINUTES
	}
}

const fn hard_max_ttl_minutes(kind: EnvironmentKind) -> u32 {
	if matches!(kind, EnvironmentKind::Production) {
		PRODUCTION_MAX_TTL_MINUTES
	} else {
		NON_PROD_MAX_TTL_MINUTES
	}
}

fn to_auth_env_kind(kind: EnvironmentKind) -> TestEnvironmentKind {
	match kind {
		EnvironmentKind::Production => TestEnvironmentKind::Production,
		EnvironmentKind::Staging => TestEnvironmentKind::Staging,
		EnvironmentKind::Preview => TestEnvironmentKind::Preview,
	}
}

/// Validates and normalizes allowed synthetic email domains (`*.invalid` or
/// `*.example` only, never real customer domains).
fn validate_domains(domains: Vec<String>) -> rpc::Result<Vec<String>> {
	if domains.is_empty() || domains.len() > MAX_ALLOWED_DOMAINS {
		return Err(rpc::Error::invalid(format!(
			"invalid_domains: provide between 1 and {MAX_ALLOWED_DOMAINS} synthetic email domains"
		)));
	}

	let mut normalized = Vec::with_capacity(domains.len());

	for raw in domains {
		let domain = raw.trim().to_ascii_lowercase();
		let valid_suffix = domain.ends_with(".invalid") || domain.ends_with(".example");
		let valid_chars = !domain.is_empty()
			&& domain.len() <= 128
			&& domain.split('.').all(|label| {
				!label.is_empty()
					&& !label.starts_with('-')
					&& !label.ends_with('-')
					&& label
						.bytes()
						.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
			});

		if !valid_suffix || !valid_chars || domain.split('.').count() < 2 {
			return Err(rpc::Error::invalid(format!(
				"invalid_domains: `{}` must be a reserved synthetic domain ending in `.invalid` \
				 or `.example` (such as `test.invalid` or `canary.invalid`)",
				super::shown(&raw)
			)));
		}

		if !normalized.contains(&domain) {
			normalized.push(domain);
		}
	}

	Ok(normalized)
}

fn validate_reason(raw: Option<String>, required: bool) -> rpc::Result<Option<String>> {
	let trimmed = raw.map(|r| r.trim().to_owned()).filter(|r| !r.is_empty());

	match trimmed {
		Some(reason) if reason.chars().count() > MAX_REASON_LEN => Err(rpc::Error::invalid(
			format!("invalid_reason: reason must be at most {MAX_REASON_LEN} characters"),
		)),
		Some(reason) if reason.chars().any(char::is_control) => Err(rpc::Error::invalid(
			"invalid_reason: reason cannot contain control characters",
		)),
		None if required => Err(rpc::Error::invalid(
			"reason_required: production break-glass windows and Canary Mode require a non-empty \
			 audit reason",
		)),
		other => Ok(other),
	}
}

fn endpoint_path(organization: &str, project: &str, environment: &str) -> String {
	format!("/api/{organization}/{project}/{environment}/test-mcp")
}

fn is_policy_active(row: &EnvironmentTestPolicy, now: Timestamp) -> bool {
	match row.mode {
		TestMcpMode::Disabled => false,
		TestMcpMode::Enabled | TestMcpMode::Canary => true,
		TestMcpMode::Window => row.window_expires_at.is_some_and(|exp| exp > now),
	}
}

fn policy_view(
	origin: &str,
	organization: &str,
	project: &str,
	environment: &Environment,
	row: Option<&EnvironmentTestPolicy>,
	swept_accounts: Option<u32>,
) -> TestMcpPolicyView {
	let now = leptoskit_db::now();
	let path = endpoint_path(organization, project, &environment.name);
	let url = format!("{origin}{path}");

	match row {
		Some(row) => TestMcpPolicyView {
			organization: organization.to_owned(),
			project: project.to_owned(),
			environment: environment.name.clone(),
			environment_kind: environment.kind,
			mode: row.mode,
			active: is_policy_active(row, now),
			endpoint_path: path,
			endpoint_url: url,
			window_expires_at: row.window_expires_at,
			allowed_domains: row.allowed_domains.0.clone(),
			max_active_users: u32::try_from(row.max_active_users).unwrap_or(0),
			max_ttl_minutes: u32::try_from(row.max_ttl_minutes).unwrap_or(0),
			allow_rpc_bridge: row.allow_rpc_bridge,
			reason: row.reason.clone(),
			swept_accounts,
			updated_at: Some(row.updated_at),
		},
		None => TestMcpPolicyView {
			organization: organization.to_owned(),
			project: project.to_owned(),
			environment: environment.name.clone(),
			environment_kind: environment.kind,
			mode: TestMcpMode::Disabled,
			active: false,
			endpoint_path: path,
			endpoint_url: url,
			window_expires_at: None,
			allowed_domains: default_domains(environment.kind),
			max_active_users: default_max_active_users(environment.kind),
			max_ttl_minutes: default_max_ttl_minutes(environment.kind),
			allow_rpc_bridge: environment.kind != EnvironmentKind::Production,
			reason: None,
			swept_accounts,
			updated_at: None,
		},
	}
}

/// Auto-enables a non-production environment's Test MCP when a deployment's
/// `leptoskit.toml` declares `test_mcp = true` and no policy row has been
/// configured yet. Never runs for `EnvironmentKind::Production`.
pub(crate) async fn ensure_enabled_from_deploy(
	tx: &leptoskit_db::Tx,
	environment: &Environment,
	actor: Id<Account>,
) -> rpc::Result<()> {
	if environment.kind == EnvironmentKind::Production {
		return Ok(());
	}

	let env_id = environment.id;
	let existing = EnvironmentTestPolicy::query()
		.filter(|row| row.environment_id.eq(env_id))
		.first(tx)
		.await?;

	if existing.is_some() {
		return Ok(());
	}

	NewEnvironmentTestPolicy {
		environment_id: env_id,
		mode: TestMcpMode::Enabled,
		window_expires_at: None,
		allowed_domains: DbJson(default_domains(environment.kind)),
		max_active_users: i32::try_from(default_max_active_users(environment.kind)).unwrap_or(200),
		max_ttl_minutes: i32::try_from(default_max_ttl_minutes(environment.kind)).unwrap_or(4320),
		allow_rpc_bridge: true,
		reason: Some("enabled via leptoskit.toml".to_owned()),
		updated_by: Some(actor),
	}
	.insert(tx)
	.await?;

	Ok(())
}

/// `test_mcp_policy` query handler.
pub(crate) async fn policy(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
	environment: &str,
) -> rpc::Result<TestMcpPolicyView> {
	let services = super::services(cx.context())?;
	let (_, project_row) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	let env_row = super::projects::environment(cx.db(), &project_row, environment).await?;
	let env_id = env_row.id;
	let row = EnvironmentTestPolicy::query()
		.filter(|policy| policy.environment_id.eq(env_id))
		.first(cx.db())
		.await?;

	Ok(policy_view(
		services.origin(),
		organization,
		project,
		&env_row,
		row.as_ref(),
		None,
	))
}

/// `configure_test_mcp` action handler.
pub(crate) async fn configure(
	cx: &rpc::ActionCx,
	organization: String,
	project: String,
	environment: String,
	input: TestMcpConfigInput,
) -> rpc::Result<TestMcpPolicyView> {
	let services = super::services(cx.context())?;
	let (access, project_row) = authorize::project(
		services.db(),
		cx.context(),
		&organization,
		&project,
		Permission::ManageTestMcp,
	)
	.await?;
	let env_row = super::projects::environment(services.db(), &project_row, &environment).await?;

	if env_row.kind == EnvironmentKind::Production {
		access.require(Permission::ManageProductionTestMcp)?;
		require_fresh_sign_in(cx.context(), "configure Test & Seeding MCP in production").await?;
	}

	let cleanup = input.mode == TestMcpMode::Disabled && input.cleanup;
	let reason_for_sweep = input.reason.clone();
	let mut view = cx
		.mutate(ApplyTestMcpPolicy {
			organization,
			project,
			environment,
			input,
		})
		.await?;

	if cleanup {
		let swept = sweep_active_synthetic_accounts(
			services,
			&access.caller,
			&env_row,
			reason_for_sweep.as_deref(),
		)
		.await;
		view.swept_accounts = Some(swept);
	}

	Ok(view)
}

#[derive(Clone, Serialize, Deserialize)]
struct ApplyTestMcpPolicy {
	organization: String,
	project: String,
	environment: String,
	input: TestMcpConfigInput,
}

impl rpc::Operation for ApplyTestMcpPolicy {
	type Context = rpc::MutationCx;
	type Output = TestMcpPolicyView;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "configure_test_mcp";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<TestMcpPolicyView>> + Send {
		apply_policy(cx, self)
	}
}

async fn apply_policy(
	cx: &rpc::MutationCx,
	args: ApplyTestMcpPolicy,
) -> rpc::Result<TestMcpPolicyView> {
	let services = super::services(cx.context())?;
	let (access, project_row) = authorize::project(
		cx.tx(),
		cx.context(),
		&args.organization,
		&args.project,
		Permission::ManageTestMcp,
	)
	.await?;
	let env_row = super::projects::environment(cx.tx(), &project_row, &args.environment).await?;
	let is_prod = env_row.kind == EnvironmentKind::Production;

	if is_prod {
		access.require(Permission::ManageProductionTestMcp)?;
		require_fresh_in_memory(cx.context(), "configure Test & Seeding MCP in production")?;

		if args.input.mode == TestMcpMode::Enabled {
			return Err(rpc::Error::invalid(
				"production_requires_window_or_canary: production environments cannot be set to \
				 always-on `enabled` mode; use a time-boxed `window` (up to 4 hours) or bounded \
				 `canary` mode with a mandatory audit reason",
			));
		}
	}

	let now = leptoskit_db::now();
	let window_expires_at = if args.input.mode == TestMcpMode::Window {
		let minutes = args.input.window_minutes.unwrap_or(DEFAULT_WINDOW_MINUTES);
		if !(1..=MAX_WINDOW_MINUTES).contains(&minutes) {
			return Err(rpc::Error::invalid(format!(
				"invalid_window: a break-glass window lasts between 1 and {MAX_WINDOW_MINUTES} \
				 minutes (4 hours)"
			)));
		}
		Some(now + chrono::TimeDelta::minutes(i64::from(minutes)))
	} else {
		None
	};

	let reason_required =
		is_prod && matches!(args.input.mode, TestMcpMode::Window | TestMcpMode::Canary);
	let reason = validate_reason(args.input.reason, reason_required)?;

	let domains = match args.input.allowed_domains {
		Some(domains) => validate_domains(domains)?,
		None => default_domains(env_row.kind),
	};

	let hard_users = hard_max_active_users(env_row.kind);
	let max_active_users = args
		.input
		.max_active_users
		.unwrap_or_else(|| default_max_active_users(env_row.kind));
	if max_active_users == 0 || max_active_users > hard_users {
		return Err(rpc::Error::invalid(format!(
			"invalid_bounds: `max_active_users` must be between 1 and {hard_users} for `{}` \
			 environments",
			env_row.kind.as_str()
		)));
	}

	let hard_ttl = hard_max_ttl_minutes(env_row.kind);
	let max_ttl_minutes = args
		.input
		.max_ttl_minutes
		.unwrap_or_else(|| default_max_ttl_minutes(env_row.kind));
	if max_ttl_minutes == 0 || max_ttl_minutes > hard_ttl {
		return Err(rpc::Error::invalid(format!(
			"invalid_bounds: `max_ttl_minutes` must be between 1 and {hard_ttl} for `{}` \
			 environments",
			env_row.kind.as_str()
		)));
	}

	let allow_rpc_bridge = match args.input.allow_rpc_bridge {
		Some(true) if is_prod && args.input.mode == TestMcpMode::Canary => {
			return Err(rpc::Error::invalid(
				"invalid_policy: production Canary Mode does not permit `allow_rpc_bridge`; use \
				 explicit `#[mcp::fixture(canary = true)]` fixtures or a time-boxed `window`",
			));
		}
		Some(explicit) => explicit,
		None => !is_prod,
	};

	let env_id = env_row.id;
	let existing = EnvironmentTestPolicy::query()
		.filter(|row| row.environment_id.eq(env_id))
		.first(cx.tx())
		.await?;

	let max_users_i32 = i32::try_from(max_active_users).unwrap_or(i32::MAX);
	let max_ttl_i32 = i32::try_from(max_ttl_minutes).unwrap_or(i32::MAX);

	let saved = if let Some(mut row) = existing {
		row.mode = args.input.mode;
		row.window_expires_at = window_expires_at;
		row.allowed_domains = DbJson(domains);
		row.max_active_users = max_users_i32;
		row.max_ttl_minutes = max_ttl_i32;
		row.allow_rpc_bridge = allow_rpc_bridge;
		row.reason.clone_from(&reason);
		row.updated_by = Some(access.caller.account());
		row.save(cx.tx()).await?;
		row
	} else {
		NewEnvironmentTestPolicy {
			environment_id: env_id,
			mode: args.input.mode,
			window_expires_at,
			allowed_domains: DbJson(domains),
			max_active_users: max_users_i32,
			max_ttl_minutes: max_ttl_i32,
			allow_rpc_bridge,
			reason: reason.clone(),
			updated_by: Some(access.caller.account()),
		}
		.insert(cx.tx())
		.await?
	};

	let mut target = format!(
		"{} ({}): mode={}",
		env_row.name,
		env_row.kind.as_str(),
		saved.mode.as_str()
	);
	if let Some(exp) = saved.window_expires_at {
		let _ = write!(target, " until {}", exp.to_rfc3339());
	}
	if let Some(reason_text) = &reason {
		target.push_str("; reason: ");
		target.push_str(reason_text);
	}

	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"test_mcp.configure",
		Some(access.organization.id),
		Some(project_row.id),
		Some(truncate_target(target)),
		&client(cx.context()),
	)
	.await?;

	Ok(policy_view(
		services.origin(),
		&args.organization,
		&args.project,
		&env_row,
		Some(&saved),
		None,
	))
}

/// `create_test_mcp_token` action handler.
pub(crate) async fn create_token(
	cx: &rpc::ActionCx,
	organization: String,
	project: String,
	environment: String,
	name: String,
	expires_in_hours: Option<u32>,
) -> rpc::Result<CreatedToken> {
	let services = super::services(cx.context())?;
	let (access, project_row) = authorize::project(
		services.db(),
		cx.context(),
		&organization,
		&project,
		Permission::ManageTestMcp,
	)
	.await?;
	let env_row = super::projects::environment(services.db(), &project_row, &environment).await?;

	if env_row.kind == EnvironmentKind::Production {
		access.require(Permission::ManageProductionTestMcp)?;
		require_fresh_sign_in(cx.context(), "mint a production test_canary token").await?;
	}

	Box::pin(cx.mutate(MintTestMcpToken {
		organization,
		project,
		environment,
		name,
		expires_in_hours,
	}))
	.await
}

#[derive(Clone, Serialize, Deserialize)]
struct MintTestMcpToken {
	organization: String,
	project: String,
	environment: String,
	name: String,
	expires_in_hours: Option<u32>,
}

impl rpc::Operation for MintTestMcpToken {
	type Context = rpc::MutationCx;
	type Output = CreatedToken;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "create_test_mcp_token";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<CreatedToken>> + Send {
		mint_test_mcp_token(cx, self)
	}
}

async fn mint_test_mcp_token(
	cx: &rpc::MutationCx,
	args: MintTestMcpToken,
) -> rpc::Result<CreatedToken> {
	let (access, project_row) = authorize::project(
		cx.tx(),
		cx.context(),
		&args.organization,
		&args.project,
		Permission::ManageTestMcp,
	)
	.await?;
	let env_row = super::projects::environment(cx.tx(), &project_row, &args.environment).await?;

	let (scope, default_hours) = if env_row.kind == EnvironmentKind::Production {
		access.require(Permission::ManageProductionTestMcp)?;
		require_fresh_in_memory(cx.context(), "mint a production test_canary token")?;
		(TokenScope::TestCanary, DEFAULT_TEST_CANARY_TOKEN_HOURS)
	} else {
		(TokenScope::TestData, DEFAULT_TEST_DATA_TOKEN_HOURS)
	};

	let hours = args.expires_in_hours.unwrap_or(default_hours);
	if !(1..=MAX_TEST_TOKEN_HOURS).contains(&hours) {
		return Err(rpc::Error::invalid(format!(
			"invalid_lifetime: a test MCP token lives 1 to {MAX_TEST_TOKEN_HOURS} hours"
		)));
	}

	let expires_at = leptoskit_db::now() + chrono::TimeDelta::hours(i64::from(hours));

	super::tokens::mint_token_row(
		cx,
		&access,
		&args.organization,
		args.name,
		vec![scope],
		Some(project_row.id),
		Some(env_row.id),
		expires_at,
		"test_mcp.token.create",
	)
	.await
}

/// Best-effort sweep of all active synthetic accounts when an environment's
/// Test MCP is disabled with `cleanup = true`.
async fn sweep_active_synthetic_accounts(
	services: &Services,
	caller: &super::identity::Caller,
	environment: &Environment,
	reason: Option<&str>,
) -> u32 {
	let Some((idp, apps)) = services.app_bridge() else {
		return 0;
	};
	let env_id = environment.id;
	let Ok(Some(placement)) = Placement::query()
		.filter(|row| row.environment_id.eq(env_id) & row.removing.eq(false))
		.first(services.db())
		.await
	else {
		return 0;
	};
	let actor_name = actor_display_name(services.db(), caller).await;
	let sweep_reason = reason.map(str::trim).filter(|s| !s.is_empty()).map_or_else(
		|| "test_mcp disabled with cleanup".to_owned(),
		str::to_owned,
	);

	let Ok(list_token) = sign_platform_token(
		idp,
		environment,
		caller.account(),
		&actor_name,
		PlatformOperation::TestRead,
		None,
		Some(sweep_reason.clone()),
	)
	.await
	else {
		return 0;
	};

	let Ok(list_answer) = apps
		.send(AppCall {
			door: AppDoor::Operator,
			method: Method::GET,
			url: format!("https://{}/auth/test/users", placement.hostname),
			token: list_token,
			body: None,
		})
		.await
	else {
		return 0;
	};

	if !(200..300).contains(&list_answer.status) {
		return 0;
	}

	let Ok(accounts) = serde_json::from_slice::<Vec<TestAccountInfo>>(&list_answer.body) else {
		return 0;
	};

	let mut deleted = 0u32;
	let mut runs = BTreeSet::new();
	let mut standalone = Vec::new();

	for acct in accounts {
		if acct.run_id.trim().is_empty() {
			standalone.push(acct.account_id);
		} else {
			runs.insert(acct.run_id);
		}
	}

	for run_id in runs {
		let count = sweep_single_run(
			idp,
			apps.as_ref(),
			environment,
			caller.account(),
			&actor_name,
			&placement.hostname,
			&run_id,
			&sweep_reason,
		)
		.await;
		deleted = deleted.saturating_add(count);
	}

	for account_id in standalone {
		if let Ok(token) = sign_platform_token(
			idp,
			environment,
			caller.account(),
			&actor_name,
			PlatformOperation::TestDeleteUser,
			None,
			Some(sweep_reason.clone()),
		)
		.await && let Ok(ans) = apps
			.send(AppCall {
				door: AppDoor::Operator,
				method: Method::POST,
				url: format!(
					"https://{}/auth/test/users/{account_id}/delete",
					placement.hostname
				),
				token,
				body: Some(b"{}".to_vec()),
			})
			.await && (200..300).contains(&ans.status)
		{
			deleted = deleted.saturating_add(1);
		}
	}

	deleted
}

#[allow(
	clippy::too_many_arguments,
	reason = "internal helper splitting run-level cleanup out of sweep_active_synthetic_accounts"
)]
async fn sweep_single_run(
	idp: &Idp,
	apps: &dyn super::AppRoutes,
	environment: &Environment,
	actor_account: Id<Account>,
	actor_name: &str,
	hostname: &str,
	run_id: &str,
	sweep_reason: &str,
) -> u32 {
	let encoded = percent_encode_segment(run_id);
	if let Ok(token) = sign_platform_token(
		idp,
		environment,
		actor_account,
		actor_name,
		PlatformOperation::TestCleanupRun,
		None,
		Some(sweep_reason.to_owned()),
	)
	.await
	{
		let primary = apps
			.send(AppCall {
				door: AppDoor::Operator,
				method: Method::POST,
				url: format!("https://{hostname}/_leptoskit/test/cleanup/{encoded}"),
				token,
				body: Some(b"{}".to_vec()),
			})
			.await;

		match primary {
			Ok(ans) if (200..300).contains(&ans.status) => {
				return serde_json::from_slice::<TestCleanupResponse>(&ans.body).map_or(0, |p| {
					u32::try_from(p.auth.deleted_accounts.len()).unwrap_or(u32::MAX)
				});
			}
			Ok(ans) if ans.status == 404 => {}
			_ => return 0,
		}
	}

	if let Ok(token) = sign_platform_token(
		idp,
		environment,
		actor_account,
		actor_name,
		PlatformOperation::TestCleanupRun,
		None,
		Some(sweep_reason.to_owned()),
	)
	.await && let Ok(ans) = apps
		.send(AppCall {
			door: AppDoor::Operator,
			method: Method::POST,
			url: format!("https://{hostname}/auth/test/runs/{encoded}/cleanup"),
			token,
			body: Some(b"{}".to_vec()),
		})
		.await && (200..300).contains(&ans.status)
		&& let Ok(parsed) = serde_json::from_slice::<CleanupRunResult>(&ans.body)
	{
		return u32::try_from(parsed.deleted_accounts.len()).unwrap_or(u32::MAX);
	}

	0
}

/// Path extractor for [`TEST_MCP_PATH`].
#[derive(Deserialize)]
struct McpTarget {
	organization: String,
	project: String,
	environment: String,
}

async fn handle_mcp(
	State(mcp): State<TestMcp>,
	Path(target): Path<McpTarget>,
	request: Request,
) -> Response {
	let mut response = mcp
		.handle(target, request)
		.await
		.unwrap_or_else(|refusal| *refusal.0);
	response
		.headers_mut()
		.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	response
}

#[derive(Debug)]
struct Refusal(Box<Response>);

impl From<Response> for Refusal {
	fn from(response: Response) -> Self {
		Self(Box::new(response))
	}
}

struct ActiveContext {
	access: authorize::Access,
	project: crate::tables::Project,
	environment: Environment,
	policy: EnvironmentTestPolicy,
	placement: Placement,
	client_desc: String,
	actor_name: String,
}

impl TestMcp {
	#[expect(
		clippy::too_many_lines,
		reason = "runs the full Streamable HTTP MCP security pipeline (Origin, version, auth, policy, JSON-RPC dispatch)"
	)]
	async fn handle(&self, target: McpTarget, request: Request) -> Result<Response, Refusal> {
		let (parts, body) = request.into_parts();

		// 1. Validate Origin header against control plane origin (CSRF / DNS rebinding defense).
		check_origin(&parts.headers, self.inner.services.origin())?;

		// 2. Validate MCP-Protocol-Version header if provided.
		let header_version = parts
			.headers
			.get(MCP_PROTOCOL_VERSION_HEADER)
			.and_then(|v| v.to_str().ok())
			.map(str::trim)
			.filter(|v| !v.is_empty())
			.map(str::to_owned);

		if let Some(ref version) = header_version
			&& !is_supported_protocol_version(version)
		{
			return Err(refused(
				StatusCode::BAD_REQUEST,
				"unsupported_protocol_version",
				format!(
					"unsupported MCP-Protocol-Version `{}`; latest supported is `{PROTOCOL_VERSION_LATEST}`",
					super::shown(version)
				),
			)
			.into());
		}

		// 3. Authenticate caller via CloudIdentify (session, CLI OAuth, or API token).
		let identity = self
			.inner
			.identify
			.identify(&parts)
			.await
			.map_err(|error| from_rpc(&error))?;
		let context = identity.context;

		if context.get::<super::identity::Caller>().is_none() {
			return Err(unauthorized_mcp().into());
		}

		// 4. Authorize organization, project, environment, and strict token binding.
		let db = self.inner.services.db();
		let (access, project_row) = self.authorize_env_access(db, &context, &target).await?;
		let env_row = super::projects::environment(db, &project_row, &target.environment)
			.await
			.map_err(|error| from_rpc(&error))?;

		// Environment-bound API tokens MUST match this exact environment ID;
		// mismatch answers 404 so cross-environment probing leaks nothing.
		if let Some(token) = access.caller.token()
			&& token.environment != Some(env_row.id)
		{
			return Err(refused(
				StatusCode::NOT_FOUND,
				"environment_not_found",
				format!(
					"there is no environment `{}` in `{}` that you can see",
					target.environment, target.project
				),
			)
			.into());
		}

		let required_permission = if env_row.kind == EnvironmentKind::Production {
			Permission::UseProductionTestMcp
		} else {
			Permission::UseTestMcp
		};
		access
			.require(required_permission)
			.map_err(|error| from_rpc(&error))?;

		// 5. Enforce environment Test MCP policy (fail closed by default).
		let env_id = env_row.id;
		let policy = EnvironmentTestPolicy::query()
			.filter(|row| row.environment_id.eq(env_id))
			.first(db)
			.await
			.map_err(|error| from_rpc(&error.into()))?;

		let now = leptoskit_db::now();
		let policy = match policy {
			None => {
				return Err(refused(
					StatusCode::FORBIDDEN,
					"test_mcp_disabled",
					disabled_hint(&env_row),
				)
				.into());
			}
			Some(row) if row.mode == TestMcpMode::Disabled => {
				return Err(refused(
					StatusCode::FORBIDDEN,
					"test_mcp_disabled",
					disabled_hint(&env_row),
				)
				.into());
			}
			Some(row)
				if row.mode == TestMcpMode::Window
					&& row.window_expires_at.is_none_or(|exp| exp <= now) =>
			{
				return Err(refused(
					StatusCode::FORBIDDEN,
					"test_mcp_window_expired",
					format!(
						"the break-glass Test & Seeding MCP window for `{}` has expired; open a \
						 new window with `lk cloud test enable --env {} --window 60m --reason \
						 \"...\"`",
						env_row.name, env_row.name
					),
				)
				.into());
			}
			Some(row) => row,
		};

		let placement = Placement::query()
			.filter(|row| row.environment_id.eq(env_id) & row.removing.eq(false))
			.first(db)
			.await
			.map_err(|error| from_rpc(&error.into()))?
			.ok_or_else(|| {
				refused(
					StatusCode::CONFLICT,
					"not_shipped",
					format!(
						"nothing has shipped to `{}` yet, so Test & Seeding MCP has no live app",
						env_row.name
					),
				)
			})?;

		// 6. Read bounded JSON-RPC payload.
		let bytes = leptoskit_axum::axum::body::to_bytes(body, MAX_MCP_BODY_BYTES)
			.await
			.map_err(|_| {
				refused(
					StatusCode::PAYLOAD_TOO_LARGE,
					"payload_too_large",
					"MCP request body exceeds the 256 KiB limit",
				)
			})?;

		let rpc_req: JsonRpcRequest = match serde_json::from_slice(&bytes) {
			Ok(req) => req,
			Err(error) => {
				return Ok(mcp_json_response(
					header_version.as_deref().unwrap_or(PROTOCOL_VERSION_LATEST),
					&JsonRpcResponse::err(
						None,
						JsonRpcError::new(
							PARSE_ERROR,
							format!("invalid JSON-RPC payload: {error}"),
						),
					),
				));
			}
		};

		if rpc_req.jsonrpc != "2.0" {
			return Ok(mcp_json_response(
				header_version.as_deref().unwrap_or(PROTOCOL_VERSION_LATEST),
				&JsonRpcResponse::err(
					rpc_req.id.as_ref(),
					JsonRpcError::new(INVALID_REQUEST, "jsonrpc must be \"2.0\""),
				),
			));
		}

		// JSON-RPC notifications (no `id`) receive 202 Accepted.
		let Some(id) = rpc_req.id.clone() else {
			let mut response = StatusCode::ACCEPTED.into_response();
			let proto = header_version.as_deref().unwrap_or(PROTOCOL_VERSION_LATEST);
			if let Ok(val) = HeaderValue::from_str(proto) {
				response
					.headers_mut()
					.insert(MCP_PROTOCOL_VERSION_HEADER, val);
			}
			return Ok(response);
		};

		let actor_name = actor_display_name(db, &access.caller).await;
		let active = ActiveContext {
			access,
			project: project_row,
			environment: env_row,
			policy,
			placement,
			client_desc: client(&context),
			actor_name,
		};

		let negotiated = header_version.as_deref().unwrap_or(PROTOCOL_VERSION_LATEST);
		let (response_version, reply) = self
			.dispatch(&active, negotiated, header_version.as_deref(), id, &rpc_req)
			.await;

		Ok(mcp_json_response(&response_version, &reply))
	}

	async fn authorize_env_access(
		&self,
		db: &leptoskit_db::Db,
		context: &Context,
		target: &McpTarget,
	) -> Result<(authorize::Access, crate::tables::Project), Refusal> {
		// Use a custom project lookup that does NOT require `ViewProjects`
		// because least-privilege `test_data`/`test_canary` tokens intentionally
		// do NOT have `ViewProjects`.
		let caller = super::identity::caller(context).map_err(|error| from_rpc(&error))?;
		let seen = super::seen::organization(
			db,
			caller.account(),
			&target.organization,
			Some(&target.project),
		)
		.await
		.map_err(|error| from_rpc(&error.into()))?
		.ok_or_else(|| {
			refused(
				StatusCode::NOT_FOUND,
				"organization_not_found",
				format!(
					"there is no organisation `{}` that you can see",
					target.organization
				),
			)
		})?;

		if let Some(token) = caller.token()
			&& token.organization != seen.organization.id
		{
			return Err(refused(
				StatusCode::NOT_FOUND,
				"organization_not_found",
				format!(
					"there is no organisation `{}` that you can see",
					target.organization
				),
			)
			.into());
		}

		let project_role = seen.on_project();
		let project_row = seen
			.project
			.filter(|_| project_role.is_some())
			.ok_or_else(|| {
				refused(
					StatusCode::NOT_FOUND,
					"project_not_found",
					format!(
						"there is no project `{}` in `{}` that you can see",
						target.project, target.organization
					),
				)
			})?;

		if caller
			.token()
			.and_then(|token| token.project)
			.is_some_and(|bound| bound != project_row.id)
		{
			return Err(refused(
				StatusCode::NOT_FOUND,
				"project_not_found",
				format!(
					"there is no project `{}` in `{}` that you can see",
					target.project, target.organization
				),
			)
			.into());
		}

		let access = authorize::Access {
			caller: caller.clone(),
			organization: seen.organization,
			role: seen.role,
			membership: seen.membership,
			project_role,
		};
		Ok((access, project_row))
	}

	#[expect(
		clippy::too_many_lines,
		reason = "handles all MCP 2026-07-28 JSON-RPC methods in one flat match table"
	)]
	async fn dispatch(
		&self,
		ctx: &ActiveContext,
		negotiated: &str,
		header_version: Option<&str>,
		id: leptoskit_mcp::protocol::RequestId,
		req: &JsonRpcRequest,
	) -> (String, JsonRpcResponse) {
		match req.method.as_str() {
			"initialize" => {
				let requested = req
					.params
					.as_ref()
					.and_then(|p| p.get("protocolVersion"))
					.and_then(Value::as_str);

				if let (Some(header_v), Some(body_v)) = (header_version, requested)
					&& header_v != body_v
				{
					return (
						negotiated.to_owned(),
						JsonRpcResponse::err(
							Some(&id),
							JsonRpcError::new(
								HEADER_MISMATCH,
								format!(
									"MCP-Protocol-Version header `{header_v}` does not match \
									 params.protocolVersion `{body_v}`"
								),
							),
						),
					);
				}

				let chosen = requested
					.filter(|v| is_supported_protocol_version(v))
					.unwrap_or(PROTOCOL_VERSION_LATEST)
					.to_owned();
				let instructions = build_guide(ctx, None);
				let result = json!({
					"protocolVersion": chosen,
					"capabilities": {
						"tools": { "listChanged": false },
						"resources": { "subscribe": false, "listChanged": false },
						"prompts": { "listChanged": false }
					},
					"serverInfo": {
						"name": "leptoskit-cloud-test-mcp",
						"title": format!("LeptosKit Cloud Test MCP ({}/{})", ctx.project.slug, ctx.environment.name),
						"version": env!("CARGO_PKG_VERSION")
					},
					"instructions": instructions
				});
				(chosen, JsonRpcResponse::ok(&id, result))
			}
			"ping" => (negotiated.to_owned(), JsonRpcResponse::ok(&id, json!({}))),
			"server/discover" => {
				let manifest = self.probe_manifest(ctx).await;
				let tools = build_tool_list(ctx, manifest.as_ref());
				let resources = list_resources(ctx);
				let prompts = list_prompts();
				let instructions = build_guide(ctx, manifest.as_ref());
				let result = json!({
					"protocolVersion": negotiated,
					"capabilities": {
						"tools": { "listChanged": false },
						"resources": { "subscribe": false, "listChanged": false },
						"prompts": { "listChanged": false }
					},
					"serverInfo": {
						"name": "leptoskit-cloud-test-mcp",
						"title": format!("LeptosKit Cloud Test MCP ({}/{})", ctx.project.slug, ctx.environment.name),
						"version": env!("CARGO_PKG_VERSION")
					},
					"instructions": instructions,
					"tools": tools,
					"resources": resources,
					"prompts": prompts
				});
				(negotiated.to_owned(), JsonRpcResponse::ok(&id, result))
			}
			"tools/list" => {
				let manifest = self.probe_manifest(ctx).await;
				let tools = build_tool_list(ctx, manifest.as_ref());
				(
					negotiated.to_owned(),
					JsonRpcResponse::ok(&id, json!({ "tools": tools })),
				)
			}
			"tools/call" => {
				let res = self.handle_tool_call(ctx, &id, req.params.as_ref()).await;
				(negotiated.to_owned(), res)
			}
			"resources/list" => (
				negotiated.to_owned(),
				JsonRpcResponse::ok(&id, json!({ "resources": list_resources(ctx) })),
			),
			"resources/read" => {
				let uri = req
					.params
					.as_ref()
					.and_then(|p| p.get("uri"))
					.and_then(Value::as_str);
				match uri {
					Some("test://guide") => {
						let manifest = self.probe_manifest(ctx).await;
						let text = build_guide(ctx, manifest.as_ref());
						(
							negotiated.to_owned(),
							JsonRpcResponse::ok(
								&id,
								json!({
									"contents": [{
										"uri": "test://guide",
										"mimeType": "text/markdown",
										"text": text
									}]
								}),
							),
						)
					}
					Some("test://policy") => {
						let manifest = self.probe_manifest(ctx).await;
						let payload = build_policy_json(ctx, manifest.as_ref());
						let text = serde_json::to_string_pretty(&payload)
							.unwrap_or_else(|_| payload.to_string());
						(
							negotiated.to_owned(),
							JsonRpcResponse::ok(
								&id,
								json!({
									"contents": [{
										"uri": "test://policy",
										"mimeType": "application/json",
										"text": text
									}]
								}),
							),
						)
					}
					_ => (
						negotiated.to_owned(),
						JsonRpcResponse::err(
							Some(&id),
							JsonRpcError::new(
								INVALID_PARAMS,
								"unknown resource URI; available resources are `test://guide` and \
								 `test://policy`",
							),
						),
					),
				}
			}
			"prompts/list" => (
				negotiated.to_owned(),
				JsonRpcResponse::ok(&id, json!({ "prompts": list_prompts() })),
			),
			"prompts/get" => {
				let name = req
					.params
					.as_ref()
					.and_then(|p| p.get("name"))
					.and_then(Value::as_str);
				match name {
					Some("uat_reproduce_and_verify") => {
						let scenario = req
							.params
							.as_ref()
							.and_then(|p| p.get("arguments"))
							.and_then(|a| a.get("scenario"))
							.and_then(Value::as_str)
							.unwrap_or("Verify the target feature end-to-end");
						let run_id = req
							.params
							.as_ref()
							.and_then(|p| p.get("arguments"))
							.and_then(|a| a.get("run_id"))
							.and_then(Value::as_str)
							.unwrap_or("uat-run-1");
						let prompt_text = format!(
							"Run a clean, isolated UAT verification on `{}` (kind: `{}`):\n\
							 1. Call `test_policy` to verify allowed synthetic email domains, \
							 available fixtures, and RPC operations.\n\
							 2. Create a synthetic user with `test_create_user` using `run_id: \
							 \"{run_id}\"` and a synthetic email on an allowed domain (e.g. \
							 `uat@{}`).\n\
							 3. Seed any required or historical domain data via `fixture_*` tools \
							 with the same `run_id: \"{run_id}\"`.\n\
							 4. Exercise the scenario ({scenario}) using `test_call_rpc` or a \
							 one-time session from `test_sign_in_user`, and read verification \
							 emails with `test_inbox` if needed.\n\
							 5. Always call `test_cleanup_run` with `run_id: \"{run_id}\"` when \
							 done so no synthetic accounts or seeded records remain.",
							ctx.environment.name,
							ctx.environment.kind.as_str(),
							ctx.policy
								.allowed_domains
								.0
								.first()
								.map_or("test.invalid", String::as_str),
						);
						(
							negotiated.to_owned(),
							JsonRpcResponse::ok(
								&id,
								json!({
									"description": "Step-by-step isolated UAT reproduction and cleanup checklist",
									"messages": [{
										"role": "user",
										"content": { "type": "text", "text": prompt_text }
									}]
								}),
							),
						)
					}
					_ => (
						negotiated.to_owned(),
						JsonRpcResponse::err(
							Some(&id),
							JsonRpcError::new(
								INVALID_PARAMS,
								"unknown prompt; available prompt is `uat_reproduce_and_verify`",
							),
						),
					),
				}
			}
			other => (
				negotiated.to_owned(),
				JsonRpcResponse::err(
					Some(&id),
					JsonRpcError::new(
						METHOD_NOT_FOUND,
						format!("unsupported MCP method `{}`", super::shown(other)),
					),
				),
			),
		}
	}

	async fn probe_manifest(&self, ctx: &ActiveContext) -> Option<TestHarnessManifest> {
		let token = sign_platform_token(
			&self.inner.idp,
			&ctx.environment,
			ctx.access.caller.account(),
			&ctx.actor_name,
			PlatformOperation::TestRead,
			Some(cloud_platform_policy(&ctx.policy)),
			ctx.policy.reason.clone(),
		)
		.await
		.ok()?;

		let primary = self
			.inner
			.apps
			.send(AppCall {
				door: AppDoor::Operator,
				method: Method::GET,
				url: format!(
					"https://{}/_leptoskit/test/manifest",
					ctx.placement.hostname
				),
				token,
				body: None,
			})
			.await;

		if let Ok(answer) = primary {
			if (200..300).contains(&answer.status)
				&& let Ok(manifest) = serde_json::from_slice::<TestHarnessManifest>(&answer.body)
			{
				return Some(manifest);
			}
			if answer.status != 404 {
				return None;
			}
		}

		// Fallback to auth-only capabilities when the app doesn't mount TestHarness.
		let fallback_token = sign_platform_token(
			&self.inner.idp,
			&ctx.environment,
			ctx.access.caller.account(),
			&ctx.actor_name,
			PlatformOperation::TestRead,
			Some(cloud_platform_policy(&ctx.policy)),
			ctx.policy.reason.clone(),
		)
		.await
		.ok()?;

		let answer = self
			.inner
			.apps
			.send(AppCall {
				door: AppDoor::Operator,
				method: Method::GET,
				url: format!("https://{}/auth/test/capabilities", ctx.placement.hostname),
				token: fallback_token,
				body: None,
			})
			.await
			.ok()?;

		if (200..300).contains(&answer.status)
			&& let Ok(auth) = serde_json::from_slice::<TestAuthCapabilities>(&answer.body)
		{
			return Some(TestHarnessManifest {
				version: TEST_HARNESS_MANIFEST_VERSION,
				auth,
				fixtures: Vec::new(),
				rpc_operations: Vec::new(),
				has_custom_cleanup: false,
			});
		}

		None
	}

	#[expect(
		clippy::too_many_lines,
		clippy::cognitive_complexity,
		reason = "dispatches all built-in Test MCP tools, dynamic fixtures, and RPC bridge calls with uniform auditing"
	)]
	async fn handle_tool_call(
		&self,
		ctx: &ActiveContext,
		id: &leptoskit_mcp::protocol::RequestId,
		params: Option<&Value>,
	) -> JsonRpcResponse {
		let Some(params) = params.and_then(Value::as_object) else {
			return JsonRpcResponse::err(
				Some(id),
				JsonRpcError::new(INVALID_PARAMS, "tools/call requires an object params"),
			);
		};
		let Some(tool_name) = params.get("name").and_then(Value::as_str) else {
			return JsonRpcResponse::err(
				Some(id),
				JsonRpcError::new(INVALID_PARAMS, "tools/call requires `name`"),
			);
		};
		let args = params
			.get("arguments")
			.cloned()
			.unwrap_or_else(|| Value::Object(Map::new()));
		let Some(args_obj) = args.as_object() else {
			return JsonRpcResponse::err(
				Some(id),
				JsonRpcError::new(
					INVALID_PARAMS,
					"tools/call `arguments` must be a JSON object",
				),
			);
		};

		let call_reason = args_obj
			.get("reason")
			.and_then(Value::as_str)
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.map(str::to_owned);
		let effective_reason = effective_audit_reason(ctx, call_reason.as_deref());

		match tool_name {
			"test_policy" => {
				let manifest = self.probe_manifest(ctx).await;
				let payload = build_policy_json(ctx, manifest.as_ref());
				tool_ok(id, &payload)
			}
			"test_list_users" => {
				let run_id = args_obj
					.get("run_id")
					.and_then(Value::as_str)
					.map(str::trim)
					.filter(|s| !s.is_empty());
				let query = run_id.map_or_else(String::new, |r| {
					format!("?run_id={}", percent_encode_segment(r))
				});
				self.forward_app_tool(
					ctx,
					id,
					Method::GET,
					format!("/auth/test/users{query}"),
					None,
					PlatformOperation::TestRead,
					None,
					effective_reason,
				)
				.await
			}
			"test_create_user" => {
				let mut payload = args_obj.clone();
				if let Some(sign_in) = payload.get("sign_in").and_then(Value::as_str)
					&& sign_in == "browser_link"
				{
					payload.insert("sign_in".to_owned(), Value::String("link".to_owned()));
				}
				if let Some(ref reason) = effective_reason {
					payload.insert("reason".to_owned(), Value::String(reason.clone()));
				}
				let email_preview = payload
					.get("email")
					.and_then(Value::as_str)
					.unwrap_or("<generated>");
				let run_preview = payload.get("run_id").and_then(Value::as_str).unwrap_or("-");
				let audit_info = (
					"test_mcp.create_user",
					format!("email={email_preview} run_id={run_preview}"),
				);
				let body = match serde_json::to_vec(&Value::Object(payload)) {
					Ok(bytes) => bytes,
					Err(error) => {
						return JsonRpcResponse::err(
							Some(id),
							JsonRpcError::new(INTERNAL_ERROR, error.to_string()),
						);
					}
				};
				let Some(answer) = self
					.forward_raw(
						ctx,
						id,
						Method::POST,
						"/auth/test/users".to_owned(),
						Some(body),
						PlatformOperation::TestCreateUser,
						Some(audit_info),
						effective_reason,
					)
					.await
				else {
					return tool_err(
						id,
						format!("app_unavailable: `{}` did not answer", ctx.environment.name),
					);
				};
				match answer {
					Ok(app_answer) if (200..300).contains(&app_answer.status) => {
						match serde_json::from_slice::<CreatedTestAccount>(&app_answer.body) {
							Ok(mut created) => {
								if let Some(sign_in) = &mut created.sign_in {
									absolutize_sign_in_url(sign_in, &ctx.placement.hostname, None);
								}
								let value = serde_json::to_value(created).unwrap_or(Value::Null);
								tool_ok(id, &value)
							}
							Err(_) => app_answer_to_tool_result(id, &app_answer),
						}
					}
					Ok(app_answer) => app_answer_to_tool_result(id, &app_answer),
					Err(err_resp) => err_resp,
				}
			}
			"test_sign_in_user" => {
				let Some(account_id) = extract_uuid(args_obj, "account_id") else {
					return tool_err(
						id,
						"invalid_arguments: `account_id` must be a valid synthetic account UUID",
					);
				};
				let return_to = args_obj
					.get("return_to")
					.and_then(Value::as_str)
					.map(str::trim)
					.filter(|s| !s.is_empty());
				let mut payload = Map::new();
				if let Some(mode_val) = args_obj.get("mode").and_then(Value::as_str) {
					let normalized = if mode_val == "browser_link" {
						"link"
					} else {
						mode_val
					};
					payload.insert("mode".to_owned(), Value::String(normalized.to_owned()));
				}
				if let Some(ref reason) = effective_reason {
					payload.insert("reason".to_owned(), Value::String(reason.clone()));
				}
				let mode_label = payload
					.get("mode")
					.and_then(Value::as_str)
					.unwrap_or("both")
					.to_owned();
				let body = match serde_json::to_vec(&Value::Object(payload)) {
					Ok(bytes) => bytes,
					Err(error) => {
						return JsonRpcResponse::err(
							Some(id),
							JsonRpcError::new(INTERNAL_ERROR, error.to_string()),
						);
					}
				};
				let Some(answer) = self
					.forward_raw(
						ctx,
						id,
						Method::POST,
						format!("/auth/test/users/{account_id}/sign-in"),
						Some(body),
						PlatformOperation::TestSignInUser,
						Some((
							"test_mcp.sign_in_user",
							format!("account={account_id} mode={mode_label}"),
						)),
						effective_reason,
					)
					.await
				else {
					return tool_err(
						id,
						format!("app_unavailable: `{}` did not answer", ctx.environment.name),
					);
				};

				match answer {
					Ok(app_answer) if (200..300).contains(&app_answer.status) => {
						match serde_json::from_slice::<TestSignInResult>(&app_answer.body) {
							Ok(mut result) => {
								absolutize_sign_in_url(
									&mut result,
									&ctx.placement.hostname,
									return_to,
								);
								let value = serde_json::to_value(result).unwrap_or(Value::Null);
								tool_ok(id, &value)
							}
							Err(_) => app_answer_to_tool_result(id, &app_answer),
						}
					}
					Ok(app_answer) => app_answer_to_tool_result(id, &app_answer),
					Err(err_resp) => err_resp,
				}
			}
			"test_inbox" => {
				let Some(account_id) = extract_uuid(args_obj, "account_id") else {
					return tool_err(
						id,
						"invalid_arguments: `account_id` must be a valid synthetic account UUID",
					);
				};
				self.forward_app_tool(
					ctx,
					id,
					Method::GET,
					format!("/auth/test/users/{account_id}/inbox"),
					None,
					PlatformOperation::TestRead,
					None,
					effective_reason,
				)
				.await
			}
			"test_delete_user" => {
				let Some(account_id) = extract_uuid(args_obj, "account_id") else {
					return tool_err(
						id,
						"invalid_arguments: `account_id` must be a valid synthetic account UUID",
					);
				};
				self.forward_app_tool(
					ctx,
					id,
					Method::POST,
					format!("/auth/test/users/{account_id}/delete"),
					Some(b"{}".to_vec()),
					PlatformOperation::TestDeleteUser,
					Some(("test_mcp.delete_user", format!("account={account_id}"))),
					effective_reason,
				)
				.await
			}
			"test_cleanup_run" => {
				let Some(run_id) = args_obj
					.get("run_id")
					.and_then(Value::as_str)
					.map(str::trim)
					.filter(|s| !s.is_empty() && s.len() <= 64)
				else {
					return tool_err(
						id,
						"invalid_arguments: `run_id` must be a non-empty string (1..=64 chars)",
					);
				};
				let encoded = percent_encode_segment(run_id);
				let audit_info = ("test_mcp.cleanup_run", format!("run_id={run_id}"));
				let primary = self
					.forward_raw(
						ctx,
						id,
						Method::POST,
						format!("/_leptoskit/test/cleanup/{encoded}"),
						Some(b"{}".to_vec()),
						PlatformOperation::TestCleanupRun,
						Some(audit_info),
						effective_reason.clone(),
					)
					.await;

				match primary {
					Some(Ok(ans)) if ans.status == 404 => {
						// Fallback when the app doesn't mount TestHarness (already audited above).
						self.forward_app_tool(
							ctx,
							id,
							Method::POST,
							format!("/auth/test/runs/{encoded}/cleanup"),
							Some(b"{}".to_vec()),
							PlatformOperation::TestCleanupRun,
							None,
							effective_reason,
						)
						.await
					}
					Some(Ok(ans)) => app_answer_to_tool_result(id, &ans),
					Some(Err(err_resp)) => err_resp,
					None => tool_err(
						id,
						format!("app_unavailable: `{}` did not answer", ctx.environment.name),
					),
				}
			}
			"test_call_rpc" => {
				if !ctx.policy.allow_rpc_bridge
					|| (ctx.environment.kind == EnvironmentKind::Production
						&& ctx.policy.mode == TestMcpMode::Canary)
				{
					return tool_err(
						id,
						"rpc_bridge_disabled: `test_call_rpc` is disabled by this environment's \
						 Test MCP policy",
					);
				}

				let Some(account_id) = extract_uuid(args_obj, "account_id") else {
					return tool_err(
						id,
						"invalid_arguments: `account_id` must be a valid synthetic account UUID",
					);
				};
				let Some(operation) = args_obj
					.get("operation")
					.and_then(Value::as_str)
					.map(str::trim)
					.filter(|op| is_valid_segment(op))
				else {
					return tool_err(
						id,
						"invalid_arguments: `operation` must be a valid RPC operation name",
					);
				};
				let rpc_arguments = args_obj
					.get("arguments")
					.cloned()
					.unwrap_or_else(|| Value::Object(Map::new()));
				let req_body = CallTestRpcRequest {
					account_id: Id::from_uuid(account_id),
					arguments: rpc_arguments,
					reason: effective_reason.clone(),
				};
				let body = match serde_json::to_vec(&req_body) {
					Ok(bytes) => bytes,
					Err(error) => {
						return JsonRpcResponse::err(
							Some(id),
							JsonRpcError::new(INTERNAL_ERROR, error.to_string()),
						);
					}
				};
				let encoded = percent_encode_segment(operation);
				self.forward_app_tool(
					ctx,
					id,
					Method::POST,
					format!("/_leptoskit/test/rpc/{encoded}"),
					Some(body),
					PlatformOperation::TestCallRpc,
					Some((
						"test_mcp.call_rpc",
						format!("operation={operation} account={account_id}"),
					)),
					effective_reason,
				)
				.await
			}
			other if other.starts_with("fixture_") => {
				let fixture_name = &other["fixture_".len()..];
				if !is_valid_segment(fixture_name) {
					return tool_err(id, "invalid_fixture: invalid fixture tool name");
				}

				// Defense in depth: verify fixture eligibility against the app's manifest
				// before forwarding so production can never invoke non-canary fixtures.
				let manifest = self.probe_manifest(ctx).await;
				let fixture_info = manifest
					.as_ref()
					.and_then(|m| m.fixtures.iter().find(|f| f.name == fixture_name));

				if ctx.environment.kind == EnvironmentKind::Production {
					match fixture_info {
						Some(info) if info.canary => {}
						_ => {
							return tool_err(
								id,
								format!(
									"fixture_not_allowed_in_production: fixture `{fixture_name}` \
									 is not marked `canary = true` for production use"
								),
							);
						}
					}
				}

				let run_id = args_obj
					.get("run_id")
					.and_then(Value::as_str)
					.map(str::trim)
					.filter(|s| !s.is_empty())
					.map(str::to_owned);

				let fixture_args = unwrap_fixture_arguments(args_obj, fixture_info);
				let req_body = RunFixtureRequest {
					run_id: run_id.clone(),
					reason: effective_reason.clone(),
					arguments: fixture_args,
				};
				let body = match serde_json::to_vec(&req_body) {
					Ok(bytes) => bytes,
					Err(error) => {
						return JsonRpcResponse::err(
							Some(id),
							JsonRpcError::new(INTERNAL_ERROR, error.to_string()),
						);
					}
				};
				let encoded = percent_encode_segment(fixture_name);
				self.forward_app_tool(
					ctx,
					id,
					Method::POST,
					format!("/_leptoskit/test/fixtures/{encoded}"),
					Some(body),
					PlatformOperation::TestRunFixture,
					Some((
						"test_mcp.run_fixture",
						format!(
							"fixture={fixture_name} run_id={}",
							run_id.as_deref().unwrap_or("-")
						),
					)),
					effective_reason,
				)
				.await
			}
			unknown => JsonRpcResponse::err(
				Some(id),
				JsonRpcError::new(
					INVALID_PARAMS,
					format!(
						"unknown tool `{}`; call `tools/list` to inspect available Test MCP tools",
						super::shown(unknown)
					),
				),
			),
		}
	}

	#[allow(clippy::too_many_arguments)]
	async fn forward_raw(
		&self,
		ctx: &ActiveContext,
		id: &leptoskit_mcp::protocol::RequestId,
		method: Method,
		path: String,
		body: Option<Vec<u8>>,
		operation: PlatformOperation,
		audit_entry: Option<(&'static str, String)>,
		reason: Option<String>,
	) -> Option<Result<AppAnswer, JsonRpcResponse>> {
		// Record audit log BEFORE sending any write to the app.
		if let Some((action, detail)) = audit_entry {
			let mut target = format!(
				"{} ({}): {detail}",
				ctx.environment.name,
				ctx.environment.kind.as_str()
			);
			if let Some(ref reason_text) = reason {
				target.push_str("; reason: ");
				target.push_str(reason_text);
			}
			if let Err(error) = audit::record(
				self.inner.services.db(),
				&Actor::from(&ctx.access.caller),
				action,
				Some(ctx.access.organization.id),
				Some(ctx.project.id),
				Some(truncate_target(target)),
				&ctx.client_desc,
			)
			.await
			{
				return Some(Err(JsonRpcResponse::err(
					Some(id),
					JsonRpcError::new(
						INTERNAL_ERROR,
						format!("failed to write audit entry: {error}"),
					),
				)));
			}
		}

		let token = match sign_platform_token(
			&self.inner.idp,
			&ctx.environment,
			ctx.access.caller.account(),
			&ctx.actor_name,
			operation,
			Some(cloud_platform_policy(&ctx.policy)),
			reason,
		)
		.await
		{
			Ok(token) => token,
			Err(error) => {
				return Some(Err(JsonRpcResponse::err(
					Some(id),
					JsonRpcError::new(INTERNAL_ERROR, error),
				)));
			}
		};

		let url = format!("https://{}{path}", ctx.placement.hostname);
		self.inner
			.apps
			.send(AppCall {
				door: AppDoor::Operator,
				method,
				url,
				token,
				body,
			})
			.await
			.ok()
			.map(Ok)
	}

	#[allow(clippy::too_many_arguments)]
	async fn forward_app_tool(
		&self,
		ctx: &ActiveContext,
		id: &leptoskit_mcp::protocol::RequestId,
		method: Method,
		path: String,
		body: Option<Vec<u8>>,
		operation: PlatformOperation,
		audit_entry: Option<(&'static str, String)>,
		reason: Option<String>,
	) -> JsonRpcResponse {
		match self
			.forward_raw(ctx, id, method, path, body, operation, audit_entry, reason)
			.await
		{
			Some(Ok(answer)) => app_answer_to_tool_result(id, &answer),
			Some(Err(err_resp)) => err_resp,
			None => tool_err(
				id,
				format!(
					"app_unavailable: the app at `{}` did not answer",
					ctx.environment.name
				),
			),
		}
	}
}

fn app_answer_to_tool_result(
	id: &leptoskit_mcp::protocol::RequestId,
	answer: &AppAnswer,
) -> JsonRpcResponse {
	if (200..300).contains(&answer.status) {
		if answer.status == 204 || answer.body.is_empty() {
			return tool_ok(id, &json!({ "ok": true }));
		}
		if let Ok(value) = serde_json::from_slice::<Value>(&answer.body) {
			tool_ok(id, &value)
		} else {
			let text = String::from_utf8_lossy(&answer.body).into_owned();
			JsonRpcResponse::ok(
				id,
				json!({
					"content": [{ "type": "text", "text": text }],
					"isError": false
				}),
			)
		}
	} else {
		let message = serde_json::from_slice::<ErrorResponse>(&answer.body).map_or_else(
			|_| {
				let raw = String::from_utf8_lossy(&answer.body);
				if raw.trim().is_empty() {
					format!("app returned HTTP {}", answer.status)
				} else {
					format!(
						"app returned HTTP {}: {}",
						answer.status,
						super::shown(&raw)
					)
				}
			},
			|err| format!("{}: {}", err.error, err.message),
		);
		tool_err(id, message)
	}
}

fn tool_ok(id: &leptoskit_mcp::protocol::RequestId, structured: &Value) -> JsonRpcResponse {
	let text = serde_json::to_string_pretty(structured).unwrap_or_else(|_| structured.to_string());
	JsonRpcResponse::ok(
		id,
		json!({
			"content": [{ "type": "text", "text": text }],
			"structuredContent": structured,
			"isError": false
		}),
	)
}

fn tool_err(
	id: &leptoskit_mcp::protocol::RequestId,
	message: impl Into<String>,
) -> JsonRpcResponse {
	JsonRpcResponse::ok(
		id,
		json!({
			"content": [{ "type": "text", "text": message.into() }],
			"isError": true
		}),
	)
}

fn unwrap_fixture_arguments(
	args_obj: &Map<String, Value>,
	fixture_info: Option<&FixtureInfo>,
) -> Value {
	let schema_props = fixture_info
		.and_then(|f| f.input_schema.get("properties"))
		.and_then(Value::as_object);
	let schema_has_arguments = schema_props.is_some_and(|p| p.contains_key("arguments"));
	let schema_has_run_id = schema_props.is_some_and(|p| p.contains_key("run_id"));
	let schema_has_reason = schema_props.is_some_and(|p| p.contains_key("reason"));

	// If the caller nested parameters inside `arguments: { ... }` and the fixture
	// itself doesn't have an `arguments` parameter, unwrap it smoothly.
	if !schema_has_arguments
		&& let Some(nested) = args_obj.get("arguments").and_then(Value::as_object)
		&& args_obj
			.keys()
			.all(|k| matches!(k.as_str(), "run_id" | "reason" | "arguments"))
	{
		return Value::Object(nested.clone());
	}

	let mut out = Map::new();
	for (key, value) in args_obj {
		if (key == "run_id" && !schema_has_run_id) || (key == "reason" && !schema_has_reason) {
			continue;
		}
		out.insert(key.clone(), value.clone());
	}
	Value::Object(out)
}

fn build_fixture_tool_schema(fixture: &FixtureInfo, is_prod: bool) -> Value {
	let mut schema = fixture.input_schema.clone();
	if !schema.is_object() {
		schema = json!({ "type": "object", "properties": {} });
	}
	if let Some(obj) = schema.as_object_mut() {
		obj.entry("type").or_insert_with(|| json!("object"));
		let props = obj
			.entry("properties")
			.or_insert_with(|| Value::Object(Map::new()));
		if let Some(props_obj) = props.as_object_mut() {
			props_obj.entry("run_id").or_insert_with(|| {
				json!({
					"type": "string",
					"description": "Optional run identifier tagging all created synthetic accounts and seeded data for `test_cleanup_run`."
				})
			});
			props_obj.entry("reason").or_insert_with(|| {
				json!({
					"type": "string",
					"description": if is_prod {
						"Audit reason for this production synthetic fixture call (defaults to the active window/canary policy reason if omitted)."
					} else {
						"Optional audit note recorded with this fixture call."
					}
				})
			});
		}
	}
	schema
}

#[expect(
	clippy::too_many_lines,
	reason = "declares the complete JSON Schema catalog for all built-in Test MCP tools, fixtures, and RPC bridge"
)]
fn build_tool_list(ctx: &ActiveContext, manifest: Option<&TestHarnessManifest>) -> Vec<Value> {
	let is_prod = ctx.environment.kind == EnvironmentKind::Production;
	let domains_desc = ctx.policy.allowed_domains.0.join(", ");
	let reason_desc = if is_prod {
		"Audit reason for this production synthetic action (defaults to the active window/canary policy reason if omitted)."
	} else {
		"Optional audit note."
	};

	let mut tools = vec![json!({
		"name": "test_policy",
		"title": "Inspect Test MCP Policy & Capabilities",
		"description": "Read the effective Cloud + App Test & Seeding MCP policy, allowed synthetic email domains, active user/TTL caps, canary opt-in status, and discovered fixtures/RPC operations.",
		"inputSchema": {
			"type": "object",
			"properties": {},
			"additionalProperties": false
		},
		"annotations": {
			"readOnlyHint": true,
			"destructiveHint": false,
			"idempotentHint": true,
			"openWorldHint": false
		}
	})];

	// On production, only expose synthetic mutation tools when the app itself
	// has opted in with `[cloud.test_mcp.production] allow_canary = true`.
	let app_allows_ops = !is_prod || manifest.is_some_and(|m| m.auth.production_canary_allowed);

	if !app_allows_ops {
		return tools;
	}

	tools.extend([
		json!({
			"name": "test_create_user",
			"title": "Create Synthetic Test User",
			"description": format!(
				"Create an isolated synthetic test account (recorded in `auth.test_accounts`, never real users) on an allowed synthetic domain ({domains_desc}). Tag with `run_id` so `test_cleanup_run` can remove it cleanly."
			),
			"inputSchema": {
				"type": "object",
				"properties": {
					"email": {
						"type": "string",
						"description": format!("Optional synthetic email ending in one of: {domains_desc}. Auto-generated if omitted.")
					},
					"name": { "type": "string", "description": "Optional display name for the synthetic user." },
					"password": { "type": "string", "description": "Optional password (if password auth is enabled on the app)." },
					"roles": {
						"type": "array",
						"items": { "type": "string" },
						"description": "Optional non-operator app roles (requires app `on_test_roles` hook; operator roles are always refused)."
					},
					"run_id": { "type": "string", "description": "Run identifier grouping test accounts and seeded data for `test_cleanup_run`." },
					"tag": { "type": "string", "description": "Optional persona or scenario label (e.g. `checkout-buyer`)." },
					"ttl_minutes": {
						"type": "integer",
						"minimum": 1,
						"maximum": ctx.policy.max_ttl_minutes,
						"description": format!("Account expiry in minutes (max {}).", ctx.policy.max_ttl_minutes)
					},
					"sign_in": {
						"type": "string",
						"enum": ["none", "link", "bearer", "both"],
						"description": "Optionally mint sign-in credentials immediately (`none` default, `link`, `bearer`, or `both`)."
					},
					"reason": { "type": "string", "description": reason_desc }
				},
				"additionalProperties": false
			},
			"annotations": {
				"readOnlyHint": false,
				"destructiveHint": false,
				"idempotentHint": false,
				"openWorldHint": false
			}
		}),
		json!({
			"name": "test_sign_in_user",
			"title": "Sign In As Synthetic Test User",
			"description": "Mint a 1-minute single-use browser sign-in URL (`mode: \"link\"`), a short-lived bearer session token (`mode: \"bearer\"`, max 1h), or both (`mode: \"both\"`, default) for an existing synthetic test account. Refuses real user accounts.",
			"inputSchema": {
				"type": "object",
				"required": ["account_id"],
				"properties": {
					"account_id": { "type": "string", "format": "uuid", "description": "UUID of a synthetic test account created via `test_create_user` or a fixture." },
					"mode": {
						"type": "string",
						"enum": ["link", "bearer", "both"],
						"description": "Sign-in credential to mint: `both` (default), `link`, or `bearer`."
					},
					"return_to": { "type": "string", "description": "Optional relative redirect path on the app after redeeming a browser sign-in link (e.g. `/dashboard`)." },
					"reason": { "type": "string", "description": reason_desc }
				},
				"additionalProperties": false
			},
			"annotations": {
				"readOnlyHint": false,
				"destructiveHint": false,
				"idempotentHint": false,
				"openWorldHint": false
			}
		}),
		json!({
			"name": "test_list_users",
			"title": "List Synthetic Test Users",
			"description": "List currently active synthetic test accounts (optionally filtered by `run_id`). Real user accounts are never returned.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"run_id": { "type": "string", "description": "Optional run identifier filter." }
				},
				"additionalProperties": false
			},
			"annotations": {
				"readOnlyHint": true,
				"destructiveHint": false,
				"idempotentHint": true,
				"openWorldHint": false
			}
		}),
		json!({
			"name": "test_inbox",
			"title": "Read Synthetic User Inbox",
			"description": "Read captured verification emails, OTP codes, or magic links sent to a synthetic test account. Only intercepts mail addressed to active synthetic accounts.",
			"inputSchema": {
				"type": "object",
				"required": ["account_id"],
				"properties": {
					"account_id": { "type": "string", "format": "uuid", "description": "UUID of the synthetic test account." }
				},
				"additionalProperties": false
			},
			"annotations": {
				"readOnlyHint": true,
				"destructiveHint": false,
				"idempotentHint": true,
				"openWorldHint": false
			}
		}),
		json!({
			"name": "test_delete_user",
			"title": "Delete Synthetic Test User",
			"description": "Permanently delete a single synthetic test account and its sessions. Refuses real user accounts.",
			"inputSchema": {
				"type": "object",
				"required": ["account_id"],
				"properties": {
					"account_id": { "type": "string", "format": "uuid", "description": "UUID of the synthetic test account to delete." },
					"reason": { "type": "string", "description": reason_desc }
				},
				"additionalProperties": false
			},
			"annotations": {
				"readOnlyHint": false,
				"destructiveHint": true,
				"idempotentHint": false,
				"openWorldHint": false
			}
		}),
		json!({
			"name": "test_cleanup_run",
			"title": "Clean Up Synthetic Test Run",
			"description": "Delete all synthetic test accounts tagged with `run_id` and run the app's custom `on_cleanup_run` hook if registered. Always call this at the end of a UAT session.",
			"inputSchema": {
				"type": "object",
				"required": ["run_id"],
				"properties": {
					"run_id": { "type": "string", "description": "Run identifier to clean up." },
					"reason": { "type": "string", "description": reason_desc }
				},
				"additionalProperties": false
			},
			"annotations": {
				"readOnlyHint": false,
				"destructiveHint": true,
				"idempotentHint": true,
				"openWorldHint": false
			}
		}),
	]);

	if let Some(manifest) = manifest {
		for fixture in &manifest.fixtures {
			if is_prod && !fixture.canary {
				continue;
			}
			let mut desc = fixture.description.clone();
			if desc.is_empty() {
				desc = format!("Run app test fixture `{}`.", fixture.name);
			}
			if fixture.canary {
				desc.push_str(" (Canary-safe fixture.)");
			}
			desc.push_str(
				" Pass the same `run_id` used in `test_create_user` so `test_cleanup_run` tracks this run.",
			);
			let mut tool = json!({
				"name": format!("fixture_{}", fixture.name),
				"description": desc,
				"inputSchema": build_fixture_tool_schema(fixture, is_prod),
				"annotations": {
					"readOnlyHint": false,
					"destructiveHint": false,
					"idempotentHint": false,
					"openWorldHint": false
				}
			});
			if let Some(title) = &fixture.title {
				tool["title"] = Value::String(title.clone());
			}
			tools.push(tool);
		}

		let allow_rpc = ctx.policy.allow_rpc_bridge
			&& !(is_prod && ctx.policy.mode == TestMcpMode::Canary)
			&& !manifest.rpc_operations.is_empty();

		if allow_rpc {
			let op_names: Vec<Value> = manifest
				.rpc_operations
				.iter()
				.map(|op| Value::String(op.name.clone()))
				.collect();
			let summary = manifest
				.rpc_operations
				.iter()
				.map(|op| format!("`{}` ({})", op.name, op.kind))
				.collect::<Vec<_>>()
				.join(", ");
			tools.push(json!({
				"name": "test_call_rpc",
				"title": "Call App RPC As Synthetic Test User",
				"description": format!(
					"Invoke an application RPC operation under real row-level security as a synthetic test account. Available operations: {summary}. Inspect `test_policy` or `test://policy` for full argument schemas."
				),
				"inputSchema": {
					"type": "object",
					"required": ["account_id", "operation"],
					"properties": {
						"account_id": { "type": "string", "format": "uuid", "description": "UUID of the synthetic test account to act as." },
						"operation": {
							"type": "string",
							"enum": op_names,
							"description": "Name of the app RPC operation to invoke."
						},
						"arguments": {
							"type": "object",
							"description": "JSON arguments object matching the RPC operation's input schema."
						},
						"reason": { "type": "string", "description": reason_desc }
					},
					"additionalProperties": false
				},
				"annotations": {
					"readOnlyHint": false,
					"destructiveHint": false,
					"idempotentHint": false,
					"openWorldHint": false
				}
			}));
		}
	}

	tools
}

fn list_resources(ctx: &ActiveContext) -> Vec<Value> {
	vec![
		json!({
			"uri": "test://guide",
			"name": "Test & Seeding MCP Guide",
			"description": format!(
				"Environment-tailored workflow guide for `{}` ({}) including synthetic user rules, fixtures, and cleanup.",
				ctx.environment.name,
				ctx.environment.kind.as_str()
			),
			"mimeType": "text/markdown"
		}),
		json!({
			"uri": "test://policy",
			"name": "Effective Test MCP Policy & Capabilities",
			"description": "Effective Cloud + App bounds, allowed synthetic domains, discovered fixtures, and RPC operation schemas.",
			"mimeType": "application/json"
		}),
	]
}

fn list_prompts() -> Vec<Value> {
	vec![json!({
		"name": "uat_reproduce_and_verify",
		"title": "UAT Reproduce, Verify & Clean Up",
		"description": "Step-by-step workflow to create a synthetic user, seed data, reproduce/verify behavior, and clean up the test run.",
		"arguments": [
			{
				"name": "scenario",
				"description": "What user journey or bug fix to verify.",
				"required": true
			},
			{
				"name": "run_id",
				"description": "Optional run ID tagging created accounts and fixtures for cleanup.",
				"required": false
			}
		]
	})]
}

fn build_policy_json(ctx: &ActiveContext, manifest: Option<&TestHarnessManifest>) -> Value {
	let is_prod = ctx.environment.kind == EnvironmentKind::Production;
	let fixtures: Vec<Value> = manifest
		.map(|m| {
			m.fixtures
				.iter()
				.filter(|f| !is_prod || f.canary)
				.map(|f| {
					json!({
						"tool": format!("fixture_{}", f.name),
						"name": f.name,
						"title": f.title,
						"description": f.description,
						"canary": f.canary,
						"environments": f.environments,
						"input_schema": f.input_schema
					})
				})
				.collect()
		})
		.unwrap_or_default();
	let rpc_operations =
		if ctx.policy.allow_rpc_bridge && !(is_prod && ctx.policy.mode == TestMcpMode::Canary) {
			manifest.map_or_else(
				|| json!([]),
				|m| serde_json::to_value(&m.rpc_operations).unwrap_or_else(|_| json!([])),
			)
		} else {
			json!([])
		};

	json!({
		"organization": ctx.access.organization.slug,
		"project": ctx.project.slug,
		"environment": ctx.environment.name,
		"environment_kind": ctx.environment.kind.as_str(),
		"mode": ctx.policy.mode.as_str(),
		"window_expires_at": ctx.policy.window_expires_at,
		"allowed_domains": ctx.policy.allowed_domains.0,
		"max_active_users": ctx.policy.max_active_users,
		"max_ttl_minutes": ctx.policy.max_ttl_minutes,
		"allow_rpc_bridge": ctx.policy.allow_rpc_bridge && !(is_prod && ctx.policy.mode == TestMcpMode::Canary),
		"policy_reason": ctx.policy.reason,
		"app_test_harness_connected": manifest.is_some(),
		"app_allow_canary": manifest.map(|m| m.auth.production_canary_allowed),
		"app_active_test_accounts": manifest.map(|m| m.auth.active_test_users),
		"has_custom_cleanup": manifest.map(|m| m.has_custom_cleanup),
		"fixtures": fixtures,
		"rpc_operations": rpc_operations
	})
}

fn build_guide(ctx: &ActiveContext, manifest: Option<&TestHarnessManifest>) -> String {
	let env_name = &ctx.environment.name;
	let env_kind = ctx.environment.kind.as_str();
	let mode = ctx.policy.mode.as_str();
	let domains = ctx.policy.allowed_domains.0.join(", ");
	let mut out = format!(
		"# LeptosKit Cloud Test & Seeding MCP — `{env_name}` (`{env_kind}`)\n\n\
		 - **Mode:** `{mode}`\n\
		 - **Allowed synthetic email domains:** `{domains}`\n\
		 - **Caps:** max `{}` active synthetic accounts, max `{}` min TTL\n",
		ctx.policy.max_active_users, ctx.policy.max_ttl_minutes
	);

	if let Some(exp) = ctx.policy.window_expires_at {
		let _ = writeln!(out, "- **Window expires at:** `{}`", exp.to_rfc3339());
	}

	if ctx.environment.kind == EnvironmentKind::Production {
		out.push_str(
			"\n## Production Safety Rules\n\
			 - Real customer accounts are strictly isolated and unreachable by every tool.\n\
			 - Only synthetic accounts created in `auth.test_accounts` on the allowed domains can be read, signed into, or deleted.\n\
			 - Only fixtures explicitly marked `canary = true` are exposed.\n\
			 - Every write call is logged in both the Cloud audit trail and the app's auth event log.\n",
		);
		if let Some(m) = manifest
			&& !m.auth.production_canary_allowed
		{
			out.push_str(
				"- **Notice:** The deployed app currently has `[cloud.test_mcp.production] allow_canary = false`, so synthetic mutation tools are unavailable until the app opts in.\n",
			);
		}
	}

	let rpc_bridge_available = ctx.policy.allow_rpc_bridge
		&& !(ctx.environment.kind == EnvironmentKind::Production
			&& ctx.policy.mode == TestMcpMode::Canary);

	out.push_str(
		"\n## Recommended UAT Workflow\n\
		 1. Choose a unique `run_id` (e.g. `uat-issue-42`) and pass it to `test_create_user` and every `fixture_*` call.\n\
		 2. Call `test_create_user` to create a synthetic user (returns `account.account_id` and `account.email`).\n\
		 3. Call `fixture_*` tools to seed domain or backdated historical data for that `account_id`.\n",
	);
	if rpc_bridge_available {
		out.push_str(
			"4. Exercise app behavior via `test_call_rpc` (runs under real RLS as the synthetic user) or `test_sign_in_user` (`link`, `bearer`, or `both`), and read verification emails/OTPs via `test_inbox`.\n",
		);
	} else {
		out.push_str(
			"4. Exercise app behavior via `test_sign_in_user` (`link`, `bearer`, or `both`) and read verification emails/OTPs via `test_inbox` (`test_call_rpc` is disabled in this environment policy).\n",
		);
	}
	out.push_str(
		"5. Always call `test_cleanup_run` with your `run_id` when finished so zero synthetic accounts or fixtures are left behind.\n",
	);

	if let Some(m) = manifest {
		let is_prod = ctx.environment.kind == EnvironmentKind::Production;
		let visible: Vec<&FixtureInfo> =
			m.fixtures.iter().filter(|f| !is_prod || f.canary).collect();
		if !visible.is_empty() {
			out.push_str("\n## Available App Fixtures\n");
			for fixture in visible {
				let _ = writeln!(out, "- `fixture_{}`: {}", fixture.name, fixture.description);
			}
		}
		if ctx.policy.allow_rpc_bridge
			&& !(is_prod && ctx.policy.mode == TestMcpMode::Canary)
			&& !m.rpc_operations.is_empty()
		{
			out.push_str("\n## Callable App RPC Operations (`test_call_rpc`)\n");
			for op in &m.rpc_operations {
				let _ = writeln!(out, "- `{}` ({}): {}", op.name, op.kind, op.description);
			}
		}
	}

	out
}

fn absolutize_sign_in_url(result: &mut TestSignInResult, hostname: &str, return_to: Option<&str>) {
	if let Some(url) = &mut result.sign_in_url {
		if url.starts_with('/') {
			*url = format!("https://{hostname}{url}");
		}
		if let Some(path) = return_to
			&& path.starts_with('/')
			&& !path.starts_with("//")
			&& !url.contains("return_to=")
		{
			let sep = if url.contains('?') { '&' } else { '?' };
			url.push(sep);
			url.push_str("return_to=");
			url.push_str(&percent_encode_segment(path));
		}
	}
}

fn effective_audit_reason(ctx: &ActiveContext, call_reason: Option<&str>) -> Option<String> {
	match (call_reason, ctx.policy.reason.as_deref()) {
		(Some(call), Some(policy)) if call != policy => {
			Some(truncate_reason(format!("{call} (policy: {policy})")))
		}
		(Some(call), _) => Some(truncate_reason(call.to_owned())),
		(None, Some(policy)) => Some(truncate_reason(policy.to_owned())),
		(None, None) if ctx.environment.kind == EnvironmentKind::Production => {
			Some("production synthetic verification".to_owned())
		}
		(None, None) => None,
	}
}

fn cloud_platform_policy(policy: &EnvironmentTestPolicy) -> PlatformTestPolicy {
	PlatformTestPolicy {
		allowed_domains: policy.allowed_domains.0.clone(),
		max_active_users: u32::try_from(policy.max_active_users).ok(),
		max_ttl_minutes: u32::try_from(policy.max_ttl_minutes).ok(),
		allow_rpc_bridge: Some(policy.allow_rpc_bridge),
	}
}

pub(super) async fn actor_display_name(
	db: &leptoskit_db::Db,
	caller: &super::identity::Caller,
) -> String {
	let person = super::primary_email(db, caller.account())
		.await
		.ok()
		.flatten()
		.unwrap_or_else(|| format!("account {}", caller.account()));

	match caller.token() {
		Some(token) => format!("API token {} of {person}", token.name),
		None => person,
	}
	.chars()
	.take(MAX_ACTOR_NAME_LEN)
	.collect()
}

pub(super) async fn sign_platform_token(
	idp: &Idp,
	environment: &Environment,
	account: Id<Account>,
	actor_name: &str,
	operation: PlatformOperation,
	test_policy: Option<PlatformTestPolicy>,
	reason: Option<String>,
) -> Result<String, String> {
	let now = leptoskit_db::now().timestamp();
	let jti =
		super::secret::random_hex(16).map_err(|_| "no randomness for platform JWT".to_owned())?;
	let claims = PlatformClaims {
		iss: idp.issuer().to_owned(),
		aud: environment.id.to_string(),
		sub: account.to_string(),
		name: actor_name.to_owned(),
		iat: now,
		exp: now + PLATFORM_TOKEN_LIFETIME_SECS,
		auth_time: now,
		jti,
		operation,
		reason,
		env_kind: Some(to_auth_env_kind(environment.kind)),
		env_name: Some(environment.name.clone()),
		test_policy,
	};
	let value = serde_json::to_value(&claims).map_err(|e| e.to_string())?;
	idp.sign_jwt(PLATFORM_TOKEN_TYPE, &value)
		.await
		.map_err(|e| e.to_string())
}

fn check_origin(headers: &HeaderMap, expected_origin: &str) -> Result<(), Refusal> {
	let Some(origin) = headers.get(header::ORIGIN) else {
		return Ok(());
	};
	let Ok(origin) = origin.to_str() else {
		return Err(refused(
			StatusCode::FORBIDDEN,
			"invalid_origin",
			"malformed Origin header",
		)
		.into());
	};
	let normalized = origin.trim().trim_end_matches('/');
	let expected = expected_origin.trim().trim_end_matches('/');
	if !normalized.eq_ignore_ascii_case(expected) {
		return Err(refused(
			StatusCode::FORBIDDEN,
			"invalid_origin",
			"cross-origin browser requests to Test & Seeding MCP are not permitted",
		)
		.into());
	}
	Ok(())
}

fn disabled_hint(environment: &Environment) -> String {
	if environment.kind == EnvironmentKind::Production {
		format!(
			"Test & Seeding MCP is disabled for production environment `{}`. An owner or admin \
			 with a fresh sign-in / MFA step-up can open a time-boxed break-glass window (`lk \
			 cloud test enable --env {} --window 60m --reason \"...\"`) or enable bounded Canary \
			 Mode (`lk cloud test enable --env {} --canary --reason \"...\"`).",
			environment.name, environment.name, environment.name
		)
	} else {
		format!(
			"Test & Seeding MCP is disabled for `{}`. Enable it with `lk cloud test enable \
			 --env {}` or set `[cloud.environments.{}] test_mcp = true` in `leptoskit.toml`.",
			environment.name, environment.name, environment.name
		)
	}
}

fn extract_uuid(obj: &Map<String, Value>, key: &str) -> Option<Uuid> {
	obj.get(key)
		.and_then(Value::as_str)
		.and_then(|s| s.trim().parse::<Uuid>().ok())
}

fn percent_encode_segment(input: &str) -> String {
	const HEX: &[u8; 16] = b"0123456789ABCDEF";
	let mut out = String::with_capacity(input.len());
	for byte in input.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
			out.push(char::from(byte));
		} else {
			out.push('%');
			out.push(char::from(HEX[usize::from(byte >> 4)]));
			out.push(char::from(HEX[usize::from(byte & 0x0f)]));
		}
	}
	out
}

fn is_valid_segment(s: &str) -> bool {
	!s.is_empty()
		&& s.len() <= 128
		&& s.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
		&& !s.contains("..")
}

fn truncate_target(mut text: String) -> String {
	const MAX_TARGET_LEN: usize = 400;
	if text.len() > MAX_TARGET_LEN {
		let mut end = MAX_TARGET_LEN;
		while !text.is_char_boundary(end) {
			end -= 1;
		}
		text.truncate(end);
	}
	text
}

fn truncate_reason(mut text: String) -> String {
	if text.chars().count() > MAX_REASON_LEN {
		text = text.chars().take(MAX_REASON_LEN).collect();
	}
	text
}

fn mcp_json_response(protocol_version: &str, body: &JsonRpcResponse) -> Response {
	let mut response = (StatusCode::OK, Json(body)).into_response();
	if let Ok(value) = HeaderValue::from_str(protocol_version) {
		response
			.headers_mut()
			.insert(MCP_PROTOCOL_VERSION_HEADER, value);
	}
	response
}

fn unauthorized_mcp() -> Response {
	let mut response = refused(
		StatusCode::UNAUTHORIZED,
		"unauthorized",
		"authenticate with a LeptosKit Cloud test token (`lk cloud test token create <name>`) or CLI \
		 session",
	);
	response.headers_mut().insert(
		header::WWW_AUTHENTICATE,
		HeaderValue::from_static("Bearer realm=\"leptoskit-cloud-test-mcp\""),
	);
	response
}

fn refused(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
	(
		status,
		Json(ErrorResponse {
			error: code.to_owned(),
			message: message.into(),
			retry_after: None,
		}),
	)
		.into_response()
}

fn from_rpc(error: &rpc::Error) -> Response {
	let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
	if status.is_server_error() {
		return refused(
			StatusCode::INTERNAL_SERVER_ERROR,
			"server",
			"something went wrong; try again",
		);
	}
	let message = error.message();
	let fallback = match status {
		StatusCode::UNAUTHORIZED => "unauthorized",
		StatusCode::FORBIDDEN => "forbidden",
		StatusCode::NOT_FOUND => "not_found",
		StatusCode::CONFLICT => "conflict",
		StatusCode::TOO_MANY_REQUESTS => rpc::RATE_LIMITED,
		_ => "invalid",
	};
	let (code, rest) = match message.split_once(": ") {
		Some((code, rest))
			if !code.is_empty()
				&& code
					.bytes()
					.all(|byte| byte.is_ascii_lowercase() || byte == b'_') =>
		{
			(code, rest)
		}
		_ => (error.code().unwrap_or(fallback), message),
	};
	refused(status, code, rest)
}
