//! App-side UAT & seeding test harness (`#[mcp::fixture]`, [`FixtureCx`],
//! [`TestHarness`]) mounted at `/_leptoskit/test/*`.
//!
//! Together with `leptoskit_auth`'s `/auth/test/*` routes, this gives LeptosKit
//! Cloud's per-environment Test & Seeding MCP a typed, platform-authenticated
//! bridge for creating synthetic test users, seeding historical domain data,
//! invoking app RPCs under row-level security as a synthetic user, and cleaning
//! up runs cleanly.

use leptoskit_auth::Account;
use leptoskit_auth::CleanupRunResult;
use leptoskit_auth::TestAuthCapabilities;
use leptoskit_db::Id;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

/// Wire schema version for [`TestHarnessManifest`].
pub const TEST_HARNESS_MANIFEST_VERSION: u32 = 1;

/// Machine-readable manifest returned by `GET /_leptoskit/test/manifest`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestHarnessManifest {
	/// Manifest format version ([`TEST_HARNESS_MANIFEST_VERSION`]).
	pub version: u32,
	/// Auth capabilities and effective synthetic user bounds.
	pub auth: TestAuthCapabilities,
	/// Fixtures permitted in the current environment kind and slug.
	#[serde(default)]
	pub fixtures: Vec<FixtureInfo>,
	/// Non-job RPC operations callable via `POST /_leptoskit/test/rpc/{operation}`.
	#[serde(default)]
	pub rpc_operations: Vec<TestRpcOperationInfo>,
	/// Whether the app registered a custom `on_cleanup_run` hook.
	#[serde(default)]
	pub has_custom_cleanup: bool,
}

/// Metadata for one `#[mcp::fixture]` eligible in the current environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixtureInfo {
	/// Machine fixture name (exposed by Cloud as `fixture_<name>`).
	pub name: String,
	/// Optional display title.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Human/agent description extracted from doc comments or attribute.
	pub description: String,
	/// Draft 2020-12 JSON Schema for fixture arguments.
	pub input_schema: Value,
	/// Whether the fixture is explicitly marked canary-safe (`canary = true`).
	#[serde(default)]
	pub canary: bool,
	/// Optional environment allowlist (kinds or exact slugs); empty means all
	/// non-production kinds (plus production when `canary = true`).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub environments: Vec<String>,
}

/// Metadata for one app RPC operation callable as a synthetic test user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestRpcOperationInfo {
	/// Operation name as registered on `leptoskit_rpc::server::Server`.
	pub name: String,
	/// Kind (`"query"`, `"mutation"`, or `"action"`).
	pub kind: String,
	/// Docstring description of the RPC operation.
	pub description: String,
	/// JSON Schema for the operation's input object.
	pub input_schema: Value,
}

/// Request body for `POST /_leptoskit/test/fixtures/{name}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunFixtureRequest {
	/// Optional run ID grouping created users and seeded data for cleanup.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub run_id: Option<String>,
	/// Optional audit reason (required on production-kind environments).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<String>,
	/// JSON object matching the fixture's `input_schema`.
	#[serde(default)]
	pub arguments: Value,
}

/// Response body for `POST /_leptoskit/test/fixtures/{name}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunFixtureResponse {
	/// Name of the fixture that ran.
	pub fixture: String,
	/// Effective `run_id` used during execution.
	pub run_id: String,
	/// Serialized JSON output returned by the fixture.
	pub output: Value,
}

/// Request body for `POST /_leptoskit/test/rpc/{operation}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallTestRpcRequest {
	/// Synthetic test account to act as (must exist in `auth.test_accounts`).
	pub account_id: Id<Account>,
	/// JSON object matching the RPC operation's arguments.
	#[serde(default)]
	pub arguments: Value,
	/// Optional audit reason (required on production-kind environments).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<String>,
}

/// Response body for `POST /_leptoskit/test/rpc/{operation}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallTestRpcResponse {
	/// Name of the RPC operation invoked.
	pub operation: String,
	/// Synthetic test account the operation ran as.
	pub account_id: Id<Account>,
	/// JSON result returned by the RPC operation.
	pub output: Value,
}

/// Response body for `POST /_leptoskit/test/cleanup/{run_id}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestCleanupResponse {
	/// Run identifier that was cleaned up.
	pub run_id: String,
	/// Auth synthetic account cleanup results.
	pub auth: CleanupRunResult,
	/// Whether a custom app `on_cleanup_run` hook also ran.
	pub custom_cleanup_ran: bool,
}

#[cfg(feature = "server")]
mod server_impl {
	use std::future::Future;
	use std::pin::Pin;
	use std::sync::Arc;

	use chrono::TimeDelta;
	use leptoskit_auth::TestEnvironmentKind;
	use leptoskit_db::Id;
	use leptoskit_db::Timestamp;
	use serde_json::Value;

	use super::*;
	use crate::error::McpError;
	use crate::error::Result;

	/// Boxed future returned by `#[mcp::fixture]` and [`DynamicFixture`] handlers.
	pub type BoxFixtureFuture = Pin<Box<dyn Future<Output = Result<Value>> + Send>>;

	/// Function pointer emitted by `#[mcp::fixture]`.
	pub type FixtureHandlerFn = fn(FixtureCx, Value) -> BoxFixtureFuture;

	/// Descriptor submitted at compile time by `#[mcp::fixture]`.
	pub struct FixtureDescriptor {
		/// Wire fixture name.
		pub name: &'static str,
		/// `module_path!()` at the declaration site.
		pub module_path: &'static str,
		/// Optional display title.
		pub title: Option<&'static str>,
		/// Fixture description.
		pub description: &'static str,
		/// Generates the fixture's JSON Schema input object.
		pub input_schema: fn() -> Value,
		/// Whether this fixture is opted in for bounded production canary use.
		pub canary: bool,
		/// Optional environment allowlist (kinds or slugs).
		pub environments: &'static [&'static str],
		/// Async fixture handler.
		pub handler: FixtureHandlerFn,
	}

	inventory::collect!(FixtureDescriptor);

	/// Programmatic (runtime-registered) fixture for [`TestHarnessBuilder::fixture`].
	#[derive(Clone)]
	#[cfg_attr(not(any(feature = "postgres", feature = "sqlite")), allow(dead_code))]
	pub struct DynamicFixture {
		pub(crate) name: String,
		pub(crate) title: Option<String>,
		pub(crate) description: String,
		pub(crate) input_schema: Value,
		pub(crate) canary: bool,
		pub(crate) environments: Vec<String>,
		pub(crate) handler: Arc<dyn Fn(FixtureCx, Value) -> BoxFixtureFuture + Send + Sync>,
	}

	impl DynamicFixture {
		/// Creates a programmatic fixture taking a JSON object argument and
		/// returning a JSON value.
		pub fn new<F, Fut>(
			name: impl Into<String>,
			description: impl Into<String>,
			handler: F,
		) -> Self
		where
			F: Fn(FixtureCx, Value) -> Fut + Send + Sync + 'static,
			Fut: Future<Output = Result<Value>> + Send + 'static,
		{
			Self {
				name: name.into(),
				title: None,
				description: description.into(),
				input_schema: serde_json::json!({
					"type": "object",
					"properties": {},
					"additionalProperties": true
				}),
				canary: false,
				environments: Vec::new(),
				handler: Arc::new(move |cx, args| Box::pin(handler(cx, args))),
			}
		}

		/// Sets a display title.
		#[must_use]
		pub fn title(mut self, title: impl Into<String>) -> Self {
			self.title = Some(title.into());
			self
		}

		/// Sets the JSON Schema for this fixture's input object.
		#[must_use]
		pub fn input_schema(mut self, schema: Value) -> Self {
			self.input_schema = schema;
			self
		}

		/// Marks this fixture safe for bounded canary testing in `production`-kind
		/// environments (default `false`).
		#[must_use]
		pub const fn canary(mut self, canary: bool) -> Self {
			self.canary = canary;
			self
		}

		/// Restricts this fixture to specific environment kinds or exact slugs.
		#[must_use]
		pub fn environments<I, S>(mut self, environments: I) -> Self
		where
			I: IntoIterator<Item = S>,
			S: Into<String>,
		{
			self.environments = environments
				.into_iter()
				.map(|s| s.into().trim().to_ascii_lowercase())
				.filter(|s| !s.is_empty())
				.collect();
			self
		}
	}

	/// Serializes a fixture's return value into JSON for `#[mcp::fixture]`.
	#[doc(hidden)]
	pub fn encode_fixture_output<T: Serialize>(output: T) -> Result<Value> {
		serde_json::to_value(output).map_err(|error| McpError::internal(error.to_string()))
	}

	/// Execution context handed to `#[mcp::fixture]` and cleanup hooks.
	#[derive(Clone)]
	pub struct FixtureCx {
		pub(crate) environment_kind: TestEnvironmentKind,
		pub(crate) environment_name: Option<String>,
		pub(crate) run_id: String,
		pub(crate) actor_name: String,
		pub(crate) reason: Option<String>,
		#[cfg(any(feature = "postgres", feature = "sqlite"))]
		pub(crate) auth: leptoskit_auth::Auth,
		#[cfg(any(feature = "postgres", feature = "sqlite"))]
		pub(crate) cloud_policy: Option<leptoskit_auth::PlatformTestPolicy>,
		#[cfg(any(feature = "postgres", feature = "sqlite"))]
		pub(crate) request: leptoskit_auth::RequestInfo,
	}

	impl FixtureCx {
		/// Authoritative environment kind of this deployment (`Production`,
		/// `Staging`, `Preview`, or `Development`).
		#[must_use]
		pub const fn environment_kind(&self) -> TestEnvironmentKind {
			self.environment_kind
		}

		/// Environment slug of this deployment when known (e.g. `"staging"`, `"uat"`).
		#[must_use]
		pub fn environment_name(&self) -> Option<&str> {
			self.environment_name.as_deref()
		}

		/// Test run identifier grouping accounts and seeded rows for cleanup.
		#[must_use]
		pub fn run_id(&self) -> &str {
			&self.run_id
		}

		/// Authenticated operator or token actor that invoked this fixture.
		#[must_use]
		pub fn actor_name(&self) -> &str {
			&self.actor_name
		}

		/// Audit reason accompanying this fixture invocation, if provided.
		#[must_use]
		pub fn reason(&self) -> Option<&str> {
			self.reason.as_deref()
		}

		/// Computes a historical timestamp `days` ago from now.
		#[must_use]
		pub fn backdate_days(&self, days: i64) -> Timestamp {
			leptoskit_db::now() - TimeDelta::days(days)
		}

		/// Computes a historical timestamp `hours` ago from now.
		#[must_use]
		pub fn backdate_hours(&self, hours: i64) -> Timestamp {
			leptoskit_db::now() - TimeDelta::hours(hours)
		}

		/// Generates a time-ordered UUIDv7 [`Id`] stamped at `timestamp`, for
		/// seeding historical records that sort naturally with keyset pagination.
		#[must_use]
		pub fn id_at<T>(&self, timestamp: Timestamp) -> Id<T> {
			Id::<T>::at(timestamp)
		}
	}

	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	impl FixtureCx {
		/// Underlying [`Auth`](leptoskit_auth::Auth) service.
		#[must_use]
		pub const fn auth(&self) -> &leptoskit_auth::Auth {
			&self.auth
		}

		/// Asserts that `account` is an active synthetic test account (and not an
		/// operator), returning its `auth.test_accounts` metadata. Always call
		/// this before seeding data for an caller-supplied account ID.
		///
		/// # Errors
		///
		/// Returns [`McpError::Auth`] if the account does not exist, is a real
		/// user, is expired, or is an operator.
		pub async fn require_synthetic(
			&self,
			account: Id<Account>,
		) -> Result<leptoskit_auth::TestAccount> {
			Ok(self.auth.require_synthetic_account(account).await?)
		}

		/// Opens a row-level-security-enforced [`Db`](leptoskit_db::Db) acting as
		/// the verified synthetic test account `account`. Refuses real accounts.
		///
		/// # Errors
		///
		/// Returns [`McpError::Auth`] if `account` is not an active synthetic test
		/// account.
		pub async fn db_as(&self, account: Id<Account>) -> Result<leptoskit_db::Db> {
			let (db, _) = self.auth.db_as_test_account(account).await?;
			Ok(db)
		}

		/// Opens an audited system-privileged [`Db`](leptoskit_db::Db) for
		/// backdated historical seeding inside a fixture. Call
		/// [`Self::require_synthetic`] on any user-owned target account first.
		#[must_use]
		pub fn system_db(&self) -> leptoskit_db::Db {
			self.auth.test_system_db("mcp: test fixture seeding")
		}

		/// Creates a new synthetic test user attached to this fixture's `run_id`,
		/// inheriting `reason` and enforcing all app + Cloud domain, role, cap,
		/// and TTL bounds.
		///
		/// # Errors
		///
		/// Returns [`McpError::Auth`] if bounds or hooks refuse the account.
		pub async fn create_user(
			&self,
			mut req: leptoskit_auth::CreateTestAccountRequest,
		) -> Result<leptoskit_auth::CreatedTestAccount> {
			if req.run_id.as_deref().is_none_or(|s| s.trim().is_empty()) {
				req.run_id = Some(self.run_id.clone());
			}
			if req.reason.as_deref().is_none_or(|s| s.trim().is_empty()) {
				req.reason.clone_from(&self.reason);
			}
			Ok(self
				.auth
				.create_test_account(
					req,
					&self.actor_name,
					self.cloud_policy.as_ref(),
					&self.request,
				)
				.await?)
		}

		/// Inserts a complete table row `row` (including explicit historical
		/// [`Id::at`] and `created_at` / `updated_at` timestamps) into the
		/// database using the fixture's system handle.
		///
		/// # Errors
		///
		/// Returns [`McpError::Db`] on constraint or database errors.
		pub async fn insert_row<T: leptoskit_db::Table + Send + Sync>(&self, row: T) -> Result<T> {
			let db = self.system_db();
			Ok(leptoskit_db::insert_row(&db, row).await?)
		}

		/// Inserts a batch of complete table rows with explicit historical IDs
		/// and timestamps.
		///
		/// # Errors
		///
		/// Returns [`McpError::Db`] on constraint or database errors.
		pub async fn insert_rows<T: leptoskit_db::Table + Send + Sync>(
			&self,
			rows: Vec<T>,
		) -> Result<Vec<T>> {
			let db = self.system_db();
			Ok(leptoskit_db::insert_rows(&db, rows).await?)
		}
	}

	/// Evaluates whether a fixture is permitted in the deployment's current
	/// environment kind, slug, and production canary opt-in.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub(crate) fn fixture_allowed_here(
		canary: bool,
		environments: &[String],
		env_kind: TestEnvironmentKind,
		env_name: Option<&str>,
		production_canary_allowed: bool,
	) -> bool {
		if env_kind.is_production() && (!canary || !production_canary_allowed) {
			return false;
		}
		if environments.is_empty() {
			return true;
		}
		let kind_str = env_kind.as_str();
		environments.iter().any(|allowed| {
			allowed.eq_ignore_ascii_case(kind_str)
				|| env_name.is_some_and(|slug| allowed.eq_ignore_ascii_case(slug))
		})
	}
}

#[cfg(feature = "server")]
pub use server_impl::*;

#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod runtime {
	use std::collections::BTreeMap;
	use std::future::Future;
	use std::pin::Pin;
	use std::sync::Arc;

	use axum::Json;
	use axum::Router;
	use axum::extract::Path;
	use axum::extract::Query;
	use axum::extract::State;
	use axum::http::HeaderMap;
	use axum::http::StatusCode;
	use axum::response::IntoResponse;
	use axum::response::Response;
	use axum::routing::get;
	use axum::routing::post;
	use leptoskit_auth::Account;
	use leptoskit_auth::Auth;
	use leptoskit_auth::AuthError;
	use leptoskit_auth::CreateTestAccountRequest;
	use leptoskit_auth::ListTestAccountsQuery;
	use leptoskit_auth::PLATFORM_HEADER;
	use leptoskit_auth::PlatformOperation;
	use leptoskit_auth::PlatformTestPolicy;
	use leptoskit_auth::RequestInfo;
	use leptoskit_auth::SignInTestAccountRequest;
	use leptoskit_db::Id;
	use leptoskit_rpc::spec::ApiFnDescriptor;
	use serde_json::Value;
	use serde_json::json;

	use super::*;
	use crate::error::McpError;
	use crate::error::Result;
	use crate::registry::build_rpc_input_schema;

	type CleanupRunHook = Arc<
		dyn Fn(FixtureCx, String) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync,
	>;

	#[derive(Clone)]
	struct RegisteredFixture {
		name: String,
		title: Option<String>,
		description: String,
		input_schema: Value,
		canary: bool,
		environments: Vec<String>,
		handler: Arc<dyn Fn(FixtureCx, Value) -> BoxFixtureFuture + Send + Sync>,
	}

	struct TestHarnessInner {
		auth: Auth,
		rpc: Option<leptoskit_rpc::server::Server>,
		fixtures: BTreeMap<String, RegisteredFixture>,
		cleanup_hook: Option<CleanupRunHook>,
		dev_local: bool,
	}

	/// App-side UAT & seeding harness serving `/_leptoskit/test/*` for
	/// LeptosKit Cloud's per-environment Test & Seeding MCP.
	#[derive(Clone)]
	pub struct TestHarness {
		inner: Arc<TestHarnessInner>,
	}

	/// Builder for [`TestHarness`].
	#[must_use]
	pub struct TestHarnessBuilder {
		auth: Auth,
		rpc: Option<leptoskit_rpc::server::Server>,
		collect_inventory: bool,
		fixtures: Vec<DynamicFixture>,
		cleanup_hook: Option<CleanupRunHook>,
		dev_local: bool,
	}

	impl TestHarness {
		/// Starts configuring a [`TestHarness`] backed by `auth`.
		pub fn builder(auth: Auth) -> TestHarnessBuilder {
			TestHarnessBuilder {
				auth,
				rpc: None,
				collect_inventory: true,
				fixtures: Vec::new(),
				cleanup_hook: None,
				dev_local: false,
			}
		}

		/// Builds the live [`TestHarnessManifest`] filtered for this deployment's
		/// authoritative environment kind, slug, and production canary opt-in.
		///
		/// # Errors
		///
		/// Returns [`McpError::Auth`] if reading auth capabilities fails.
		pub async fn manifest(&self) -> Result<TestHarnessManifest> {
			let caps = self.inner.auth.test_capabilities().await?;
			let env_kind = caps.environment_kind;
			let env_name = caps.environment_name.as_deref();
			let prod_allowed = caps.production_canary_allowed;

			let fixtures = self
				.inner
				.fixtures
				.values()
				.filter(|fixture| {
					fixture_allowed_here(
						fixture.canary,
						&fixture.environments,
						env_kind,
						env_name,
						prod_allowed,
					)
				})
				.map(|fixture| FixtureInfo {
					name: fixture.name.clone(),
					title: fixture.title.clone(),
					description: fixture.description.clone(),
					input_schema: fixture.input_schema.clone(),
					canary: fixture.canary,
					environments: fixture.environments.clone(),
				})
				.collect();

			let rpc_operations = self.collect_rpc_operations();

			Ok(TestHarnessManifest {
				version: TEST_HARNESS_MANIFEST_VERSION,
				auth: caps,
				fixtures,
				rpc_operations,
				has_custom_cleanup: self.inner.cleanup_hook.is_some(),
			})
		}

		fn collect_rpc_operations(&self) -> Vec<TestRpcOperationInfo> {
			let Some(rpc) = &self.inner.rpc else {
				return Vec::new();
			};
			let service = rpc.service_name();
			let descriptors: BTreeMap<(&str, &str), &ApiFnDescriptor> =
				inventory::iter::<ApiFnDescriptor>()
					.filter(|desc| desc.rpc_operation && desc.service == service)
					.map(|desc| ((desc.module_path, desc.name), desc))
					.collect();
			let Ok(registrations) = leptoskit_rpc::server::registrations_in(service) else {
				return Vec::new();
			};

			let mut ops = Vec::new();
			for reg in registrations {
				if reg.name.starts_with("rpc.") {
					continue;
				}
				let kind = match reg.kind {
					leptoskit_rpc::Kind::Query => "query",
					leptoskit_rpc::Kind::Mutation => "mutation",
					leptoskit_rpc::Kind::Action => "action",
					_ => continue,
				};
				let desc = descriptors.get(&(reg.module_path, reg.name)).copied();
				if desc.is_some_and(|d| d.internal) {
					continue;
				}
				let (description, input_schema) = match desc {
					Some(d) => (d.docs.to_owned(), build_rpc_input_schema(d)),
					None => (
						String::new(),
						json!({
							"type": "object",
							"properties": {},
							"additionalProperties": true
						}),
					),
				};
				ops.push(TestRpcOperationInfo {
					name: reg.name.to_owned(),
					kind: kind.to_owned(),
					description,
					input_schema,
				});
			}
			ops.sort_by(|a, b| a.name.cmp(&b.name));
			ops
		}

		/// Executes a registered fixture after checking environment kind,
		/// `canary` opt-in, `environments` allowlist, and production `reason`.
		///
		/// # Errors
		///
		/// Returns [`McpError::InvalidParams`] if unknown, [`McpError::Auth`] if
		/// refused by environment/canary policy, or any error from the fixture.
		pub async fn run_fixture(
			&self,
			name: &str,
			req: RunFixtureRequest,
			actor_name: &str,
			cloud_policy: Option<PlatformTestPolicy>,
			request: RequestInfo,
		) -> Result<RunFixtureResponse> {
			let fixture =
				self.inner.fixtures.get(name).ok_or_else(|| {
					McpError::InvalidParams(format!("unknown test fixture `{name}`"))
				})?;
			let env_kind = self.inner.auth.effective_environment_kind();
			let env_name = self.inner.auth.effective_environment_name();
			let prod_allowed = self
				.inner
				.auth
				.test_account_options()
				.production
				.allow_canary;

			if !fixture_allowed_here(
				fixture.canary,
				&fixture.environments,
				env_kind,
				env_name.as_deref(),
				prod_allowed,
			) {
				let detail = if env_kind.is_production() && !fixture.canary {
					format!(
						"fixture `{name}` is not marked `canary = true` and cannot run on a \
						 production-kind environment"
					)
				} else if env_kind.is_production() && !prod_allowed {
					"production synthetic canary testing is disabled in this app; opt in with \
					 `[cloud.test_mcp.production] allow_canary = true`"
						.to_owned()
				} else {
					format!(
						"fixture `{name}` is not permitted on environment kind `{}` (name: {})",
						env_kind.as_str(),
						env_name.as_deref().unwrap_or("<unnamed>")
					)
				};
				return Err(McpError::Auth(AuthError::TestRefused(detail.into())));
			}

			let reason = req
				.reason
				.as_deref()
				.map(str::trim)
				.filter(|s| !s.is_empty())
				.map(str::to_owned);
			if env_kind.is_production() && reason.is_none() {
				return Err(McpError::Auth(AuthError::TestRefused(
					"a non-empty reason is required to run fixtures on a protected environment"
						.into(),
				)));
			}

			let run_id = match req
				.run_id
				.as_deref()
				.map(str::trim)
				.filter(|s| !s.is_empty())
			{
				Some(id) => id.to_owned(),
				None => format!("run-{}", random_hex_id()),
			};
			let cx = FixtureCx {
				environment_kind: env_kind,
				environment_name: env_name,
				run_id: run_id.clone(),
				actor_name: actor_name.to_owned(),
				reason,
				auth: self.inner.auth.clone(),
				cloud_policy,
				request,
			};
			let args = match req.arguments {
				Value::Null => Value::Object(serde_json::Map::new()),
				other => other,
			};
			let output = (fixture.handler)(cx, args).await?;
			Ok(RunFixtureResponse {
				fixture: fixture.name.clone(),
				run_id,
				output,
			})
		}

		/// Invokes a registered app RPC operation authenticated as a verified
		/// synthetic test account, honoring 100% of RPC validation, guards, and
		/// database row-level security. Refuses real accounts and operators.
		///
		/// # Errors
		///
		/// Returns [`McpError::Config`] if no RPC server was wired,
		/// [`McpError::Auth`] if `account_id` is not an active synthetic test
		/// account, or [`McpError::Rpc`] if the operation fails.
		pub async fn call_rpc(
			&self,
			operation: &str,
			req: CallTestRpcRequest,
		) -> Result<CallTestRpcResponse> {
			let rpc = self.inner.rpc.as_ref().ok_or_else(|| {
				McpError::Config("no RPC server is attached to TestHarness; add `.rpc(rpc)`".into())
			})?;
			let env_kind = self.inner.auth.effective_environment_kind();
			if env_kind.is_production() {
				if !self
					.inner
					.auth
					.test_account_options()
					.production
					.allow_canary
				{
					return Err(McpError::Auth(AuthError::TestRefused(
						"production synthetic canary testing is disabled in this app".into(),
					)));
				}
				if req
					.reason
					.as_deref()
					.is_none_or(|reason| reason.trim().is_empty())
				{
					return Err(McpError::Auth(AuthError::TestRefused(
						"a non-empty reason is required to call RPCs on a protected environment"
							.into(),
					)));
				}
			}

			// Verify synthetic membership & build policy-scoped Context.
			let (_db, signed_in) = self.inner.auth.db_as_test_account(req.account_id).await?;
			let context = self
				.inner
				.auth
				.request_context(Some(signed_in.clone()))
				.await?
				.with(leptoskit_db::Actor::of(signed_in.account));
			let identity = leptoskit_rpc::Identity::new(context)
				.with_app_session(signed_in.account.to_string())
				.with_caller(format!("test-rpc:{}", signed_in.account));

			let output = rpc
				.dispatch_json_with_identity(
					identity,
					None,
					operation,
					req.arguments,
					None,
					leptoskit_rpc::server::Via::Http,
				)
				.await?;
			Ok(CallTestRpcResponse {
				operation: operation.to_owned(),
				account_id: req.account_id,
				output,
			})
		}

		/// Runs the optional app `on_cleanup_run` hook followed by
		/// `auth.cleanup_test_run(&run_id)`.
		///
		/// # Errors
		///
		/// Returns any error from the cleanup hook or `auth.cleanup_test_run`.
		pub async fn cleanup_run(
			&self,
			run_id: &str,
			actor_name: &str,
			reason: Option<&str>,
			cloud_policy: Option<PlatformTestPolicy>,
			request: RequestInfo,
		) -> Result<TestCleanupResponse> {
			let mut custom_cleanup_ran = false;
			if let Some(hook) = &self.inner.cleanup_hook {
				let cx = FixtureCx {
					environment_kind: self.inner.auth.effective_environment_kind(),
					environment_name: self.inner.auth.effective_environment_name(),
					run_id: run_id.to_owned(),
					actor_name: actor_name.to_owned(),
					reason: reason.map(str::to_owned),
					auth: self.inner.auth.clone(),
					cloud_policy,
					request: request.clone(),
				};
				hook(cx, run_id.to_owned()).await?;
				custom_cleanup_ran = true;
			}
			let auth = self
				.inner
				.auth
				.cleanup_test_run(run_id, actor_name, reason, &request)
				.await?;
			Ok(TestCleanupResponse {
				run_id: run_id.to_owned(),
				auth,
				custom_cleanup_ran,
			})
		}

		/// Axum router mounting `/_leptoskit/test/*`:
		///
		/// - `GET  /_leptoskit/test/manifest`
		/// - `POST /_leptoskit/test/fixtures/{name}`
		/// - `POST /_leptoskit/test/rpc/{operation}`
		/// - `POST /_leptoskit/test/cleanup/{run_id}`
		///
		/// When configured with `.dev_local()` in debug builds, also exposes
		/// loopback-friendly user routes under `/_leptoskit/test/users*` so local
		/// harnesses can operate without a Cloud platform JWKS.
		pub fn router<S>(&self) -> Router<S>
		where
			S: Clone + Send + Sync + 'static,
		{
			let mut router = Router::new()
				.route("/_leptoskit/test/manifest", get(http_manifest))
				.route("/_leptoskit/test/fixtures/{name}", post(http_run_fixture))
				.route("/_leptoskit/test/rpc/{operation}", post(http_call_rpc))
				.route("/_leptoskit/test/cleanup/{run_id}", post(http_cleanup_run));

			if cfg!(debug_assertions) && self.inner.dev_local {
				router = router
					.route(
						"/_leptoskit/test/users",
						get(http_dev_list_users).post(http_dev_create_user),
					)
					.route(
						"/_leptoskit/test/users/{id}/sign-in",
						post(http_dev_sign_in_user),
					)
					.route(
						"/_leptoskit/test/users/{id}/inbox",
						get(http_dev_user_inbox),
					)
					.route(
						"/_leptoskit/test/users/{id}/delete",
						post(http_dev_delete_user),
					);
			}

			router.with_state(self.clone())
		}
	}

	impl TestHarnessBuilder {
		/// Attaches the app's `leptoskit_rpc::server::Server` so `test_call_rpc`
		/// can invoke registered app RPC operations as synthetic test users.
		pub fn rpc(mut self, rpc: leptoskit_rpc::server::Server) -> Self {
			self.rpc = Some(rpc);
			self
		}

		/// Controls whether `#[mcp::fixture]` items submitted via `inventory` are
		/// collected automatically (default `true`).
		pub const fn collect_inventory(mut self, collect: bool) -> Self {
			self.collect_inventory = collect;
			self
		}

		/// Registers a programmatic [`DynamicFixture`].
		pub fn fixture(mut self, fixture: DynamicFixture) -> Self {
			self.fixtures.push(fixture);
			self
		}

		/// Registers an optional app cleanup callback invoked during
		/// `test_cleanup_run` before `auth.cleanup_test_run` deletes the run's
		/// synthetic accounts (for non-cascading tables tagged with `run_id`).
		pub fn on_cleanup_run<F, Fut>(mut self, hook: F) -> Self
		where
			F: Fn(FixtureCx, String) -> Fut + Send + Sync + 'static,
			Fut: Future<Output = Result<()>> + Send + 'static,
		{
			self.cleanup_hook = Some(Arc::new(move |cx, run_id| Box::pin(hook(cx, run_id))));
			self
		}

		/// Enables local development mode without a Cloud platform JWKS.
		///
		/// **Debug builds only:** calling [`Self::build`] with `dev_local` in a
		/// release build or a `Production`-kind environment returns
		/// [`McpError::Config`].
		pub const fn dev_local(mut self) -> Self {
			self.dev_local = true;
			self
		}

		/// Builds the [`TestHarness`].
		///
		/// # Errors
		///
		/// Returns [`McpError::Config`] if `dev_local` is requested in a release
		/// build or on a `Production`-kind environment, or if duplicate fixture
		/// names are registered.
		pub fn build(self) -> Result<TestHarness> {
			if self.dev_local {
				if !cfg!(debug_assertions) {
					return Err(McpError::Config(
						"TestHarnessBuilder::dev_local() is only allowed in debug builds".into(),
					));
				}
				if self.auth.effective_environment_kind().is_production() {
					return Err(McpError::Config(
						"TestHarnessBuilder::dev_local() cannot be used in a production environment"
							.into(),
					));
				}
			}

			let mut fixtures = BTreeMap::new();
			if self.collect_inventory {
				for desc in inventory::iter::<FixtureDescriptor>() {
					let registered = RegisteredFixture {
						name: desc.name.to_owned(),
						title: desc.title.map(str::to_owned),
						description: desc.description.to_owned(),
						input_schema: (desc.input_schema)(),
						canary: desc.canary,
						environments: desc
							.environments
							.iter()
							.map(|env| (*env).to_owned())
							.collect(),
						handler: Arc::new(desc.handler),
					};
					if fixtures
						.insert(registered.name.clone(), registered)
						.is_some()
					{
						return Err(McpError::Config(format!(
							"duplicate `#[mcp::fixture]` name `{}`",
							desc.name
						)));
					}
				}
			}

			for dyn_fixture in self.fixtures {
				let name = dyn_fixture.name.clone();
				let registered = RegisteredFixture {
					name: dyn_fixture.name,
					title: dyn_fixture.title,
					description: dyn_fixture.description,
					input_schema: dyn_fixture.input_schema,
					canary: dyn_fixture.canary,
					environments: dyn_fixture.environments,
					handler: dyn_fixture.handler,
				};
				fixtures.insert(name, registered);
			}

			Ok(TestHarness {
				inner: Arc::new(TestHarnessInner {
					auth: self.auth,
					rpc: self.rpc,
					fixtures,
					cleanup_hook: self.cleanup_hook,
					dev_local: self.dev_local,
				}),
			})
		}
	}

	struct VerifiedCaller {
		actor_name: String,
		reason: Option<String>,
		cloud_policy: Option<PlatformTestPolicy>,
	}

	async fn verify_probe(harness: &TestHarness, headers: &HeaderMap) -> Result<VerifiedCaller> {
		if cfg!(debug_assertions) && harness.inner.dev_local && !harness.inner.auth.has_platform() {
			return Ok(VerifiedCaller {
				actor_name: "local-dev".to_owned(),
				reason: None,
				cloud_policy: None,
			});
		}
		let token = extract_platform_token(headers)?;
		let actor = harness.inner.auth.verify_test_probe_token(token).await?;
		Ok(VerifiedCaller {
			actor_name: actor.name,
			reason: actor.reason,
			cloud_policy: actor.test_policy,
		})
	}

	async fn verify_op(
		harness: &TestHarness,
		headers: &HeaderMap,
		operation: PlatformOperation,
	) -> Result<VerifiedCaller> {
		if cfg!(debug_assertions) && harness.inner.dev_local && !harness.inner.auth.has_platform() {
			return Ok(VerifiedCaller {
				actor_name: "local-dev".to_owned(),
				reason: None,
				cloud_policy: None,
			});
		}
		let token = extract_platform_token(headers)?;
		let actor = harness
			.inner
			.auth
			.verify_test_platform_token(token, operation)
			.await?;
		Ok(VerifiedCaller {
			actor_name: actor.name,
			reason: actor.reason,
			cloud_policy: actor.test_policy,
		})
	}

	fn extract_platform_token(headers: &HeaderMap) -> Result<&str> {
		let value = headers
			.get(PLATFORM_HEADER)
			.ok_or_else(|| McpError::Auth(AuthError::PlatformToken("missing platform token")))?;
		let text = value
			.to_str()
			.map_err(|_| {
				McpError::Auth(AuthError::PlatformToken(
					"the platform's token isn't one it signed",
				))
			})?
			.trim();
		if text.is_empty() {
			return Err(McpError::Auth(AuthError::PlatformToken(
				"missing platform token",
			)));
		}
		Ok(text)
	}

	fn harness_error_response(error: McpError) -> Response {
		match error {
			McpError::Auth(auth_err) => auth_err.into_response(),
			McpError::InvalidParams(msg) => (
				StatusCode::BAD_REQUEST,
				Json(json!({ "error": "invalid_params", "message": msg })),
			)
				.into_response(),
			McpError::Unauthorized(msg) => (
				StatusCode::UNAUTHORIZED,
				Json(json!({ "error": "unauthorized", "message": msg })),
			)
				.into_response(),
			McpError::Config(msg) => (
				StatusCode::NOT_IMPLEMENTED,
				Json(json!({ "error": "not_configured", "message": msg })),
			)
				.into_response(),
			McpError::Rpc(rpc_err) => {
				let (status, code) = match &rpc_err {
					leptoskit_rpc::Error::Invalid(_) => (StatusCode::BAD_REQUEST, "rpc_invalid"),
					leptoskit_rpc::Error::Unauthorized(_) => {
						(StatusCode::UNAUTHORIZED, "rpc_unauthorized")
					}
					leptoskit_rpc::Error::Forbidden(_) => (StatusCode::FORBIDDEN, "rpc_forbidden"),
					leptoskit_rpc::Error::NotFound(_) => (StatusCode::NOT_FOUND, "rpc_not_found"),
					leptoskit_rpc::Error::RateLimited { .. } => {
						(StatusCode::TOO_MANY_REQUESTS, "rpc_rate_limited")
					}
					_ => (StatusCode::INTERNAL_SERVER_ERROR, "rpc_error"),
				};
				(
					status,
					Json(json!({ "error": code, "message": rpc_err.to_string() })),
				)
					.into_response()
			}
			other => (
				StatusCode::INTERNAL_SERVER_ERROR,
				Json(json!({ "error": "internal", "message": other.to_string() })),
			)
				.into_response(),
		}
	}

	async fn http_manifest(State(harness): State<TestHarness>, headers: HeaderMap) -> Response {
		if let Err(err) = verify_probe(&harness, &headers).await {
			return harness_error_response(err);
		}
		match harness.manifest().await {
			Ok(manifest) => Json(manifest).into_response(),
			Err(err) => harness_error_response(err),
		}
	}

	async fn http_run_fixture(
		State(harness): State<TestHarness>,
		headers: HeaderMap,
		Path(name): Path<String>,
		request: RequestInfo,
		Json(mut body): Json<RunFixtureRequest>,
	) -> Response {
		let caller = match verify_op(&harness, &headers, PlatformOperation::TestRunFixture).await {
			Ok(caller) => caller,
			Err(err) => return harness_error_response(err),
		};
		if body.reason.as_deref().is_none_or(|s| s.trim().is_empty()) {
			body.reason = caller.reason;
		}
		match harness
			.run_fixture(
				&name,
				body,
				&caller.actor_name,
				caller.cloud_policy,
				request,
			)
			.await
		{
			Ok(resp) => Json(resp).into_response(),
			Err(err) => harness_error_response(err),
		}
	}

	async fn http_call_rpc(
		State(harness): State<TestHarness>,
		headers: HeaderMap,
		Path(operation): Path<String>,
		Json(mut body): Json<CallTestRpcRequest>,
	) -> Response {
		let caller = match verify_op(&harness, &headers, PlatformOperation::TestCallRpc).await {
			Ok(caller) => caller,
			Err(err) => return harness_error_response(err),
		};
		if body.reason.as_deref().is_none_or(|s| s.trim().is_empty()) {
			body.reason = caller.reason;
		}
		match harness.call_rpc(&operation, body).await {
			Ok(resp) => Json(resp).into_response(),
			Err(err) => harness_error_response(err),
		}
	}

	async fn http_cleanup_run(
		State(harness): State<TestHarness>,
		headers: HeaderMap,
		Path(run_id): Path<String>,
		request: RequestInfo,
	) -> Response {
		let caller = match verify_op(&harness, &headers, PlatformOperation::TestCleanupRun).await {
			Ok(caller) => caller,
			Err(err) => return harness_error_response(err),
		};
		match harness
			.cleanup_run(
				&run_id,
				&caller.actor_name,
				caller.reason.as_deref(),
				caller.cloud_policy,
				request,
			)
			.await
		{
			Ok(resp) => Json(resp).into_response(),
			Err(err) => harness_error_response(err),
		}
	}

	async fn http_dev_list_users(
		State(harness): State<TestHarness>,
		Query(query): Query<ListTestAccountsQuery>,
	) -> Response {
		match harness
			.inner
			.auth
			.list_test_accounts(query.run_id.as_deref())
			.await
		{
			Ok(users) => Json(users).into_response(),
			Err(err) => err.into_response(),
		}
	}

	async fn http_dev_create_user(
		State(harness): State<TestHarness>,
		request: RequestInfo,
		Json(body): Json<CreateTestAccountRequest>,
	) -> Response {
		match harness
			.inner
			.auth
			.create_test_account(body, "local-dev", None, &request)
			.await
		{
			Ok(created) => (StatusCode::CREATED, Json(created)).into_response(),
			Err(err) => err.into_response(),
		}
	}

	async fn http_dev_sign_in_user(
		State(harness): State<TestHarness>,
		Path(account): Path<Id<Account>>,
		request: RequestInfo,
		Json(body): Json<SignInTestAccountRequest>,
	) -> Response {
		match harness
			.inner
			.auth
			.sign_in_test_account(account, body, "local-dev", &request)
			.await
		{
			Ok(signed) => Json(signed).into_response(),
			Err(err) => err.into_response(),
		}
	}

	async fn http_dev_user_inbox(
		State(harness): State<TestHarness>,
		Path(account): Path<Id<Account>>,
	) -> Response {
		match harness.inner.auth.read_test_inbox(account).await {
			Ok(messages) => Json(messages).into_response(),
			Err(err) => err.into_response(),
		}
	}

	async fn http_dev_delete_user(
		State(harness): State<TestHarness>,
		Path(account): Path<Id<Account>>,
		request: RequestInfo,
	) -> Response {
		match harness
			.inner
			.auth
			.delete_test_account(account, "local-dev", None, &request)
			.await
		{
			Ok(()) => StatusCode::NO_CONTENT.into_response(),
			Err(err) => err.into_response(),
		}
	}

	fn random_hex_id() -> String {
		let mut buf = [0_u8; 6];
		let _ = getrandom::fill(&mut buf);
		hex::encode(buf)
	}
}

#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use runtime::*;
