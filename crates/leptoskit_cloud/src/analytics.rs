//! Managed analytics: crash reports and usage analytics, collected for every
//! environment on a cluster by that cluster's shared collector.
//!
//! An environment whose release uses managed analytics is a **tenant** of its
//! cluster's collector: a database of its own on the cluster's Postgres
//! server, and a token the app and the collector share. What may be collected
//! is the project owner's decision
//! ([`CollectionSettings`](crate::projects::CollectionSettings)), and goes to
//! the collector with each tenant.
//!
//! The collector is a worker of the role `analytics`. It asks
//! [`analytics_tenants`] what changed among its cluster's tenants, is answered
//! each changed tenant's values (leased, and recorded as such), and says how
//! each is doing and how many events each has counted with
//! [`report_analytics`].
//!
//! A tenant outlives the releases that use it. One whose live release dropped
//! the service is still assigned, as [`Duty::Retain`], so what it stored
//! expires on time. Counted events are shown and never charged for.

use leptoskit_cloud_runtime::EnvironmentRef;
use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use crate::notifications::HubState;
use crate::notifications::KnownTenant;
use crate::notifications::NextSecrets;
use crate::projects::CollectionSettings;
use crate::workers::RuntimeValue;

/// The service's name, as `[services]` keys it and its paths name it.
pub const SERVICE: &str = "analytics";

/// The registry crate an app's `[services.analytics]` names.
pub const CRATE: &str = "leptoskit_analytics";

/// The token the app's server signs its calls to the collector with. A
/// secret.
pub const TOKEN_ENV: &str = "LEPTOSKIT_SERVICE_ANALYTICS_TOKEN";

/// What a release leases the tenant's database address to its cluster's
/// worker as, so the worker can make the role with that password. It is never
/// the app's.
pub const DATABASE_URL_LEASE: &str = "LEPTOSKIT_ANALYTICS_DATABASE_URL";

/// The most changed tenants one answer of [`analytics_tenants`] holds. The
/// collector asks again while [`AnalyticsChanges::more`] says so.
pub const MAX_TENANTS_PER_ANSWER: usize = 50;

/// The most tenants a collector may say it holds in one ask.
pub const MAX_KNOWN_TENANTS: usize = 10_000;

/// The most tenant reports, and usage reports, in one [`report_analytics`].
pub const MAX_REPORTS: usize = 500;

/// The longest reason a collector gives for a tenant it can't serve, in
/// characters.
pub const MAX_REASON_LEN: usize = 500;

/// The longest usage cursor, in characters.
pub const MAX_CURSOR_LEN: usize = 128;

/// The highest event count one tenant may reach: what the control plane's
/// databases hold.
pub const MAX_EVENTS: u64 = i64::MAX.unsigned_abs();

/// How an environment's tenant is doing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AnalyticsState {
	/// No release that uses it has been applied yet, so its database may not
	/// exist.
	Provisioning,
	/// The collector hasn't said it took this version of it yet: it does
	/// within a minute or so.
	Waiting,
	/// The collector serves it. What it takes is the owner's decision.
	Active,
	/// The live release doesn't use it. The collector takes nothing for it,
	/// and removes what it stored as that expires.
	Retaining,
	/// The collector can't serve it, or can't remove what expired, and says
	/// why.
	Failed { reason: String },
	/// Its environment is being deleted.
	Removing,
}

/// An environment's managed analytics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnalyticsSummary {
	/// The tenant's ID, which names it in the collector's logs and paths.
	pub tenant: Uuid,
	/// Its database's name on the cluster's Postgres server.
	pub database: String,
	#[serde(flatten)]
	pub state: AnalyticsState,
	/// When the collector last said how it is doing.
	pub reported_at: Option<Timestamp>,
	/// Every event it has counted, those since expired included. Nothing is
	/// charged for them.
	pub events: u64,
	/// Its token and its database's password are being replaced, because a
	/// worker that was given them was revoked: the next deployment finishes
	/// it.
	pub rotating: bool,
	pub created_at: Timestamp,
}

/// An environment's managed analytics, or `None` when it has none: its app
/// hasn't been deployed with them.
///
/// # Errors
///
/// `NotFound` for an environment the caller can't see.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "analytics")]
#[rpc::query]
pub async fn analytics(
	cx: &rpc::QueryCx,
	organization: String,
	project: String,
	environment: String,
) -> rpc::Result<Option<AnalyticsSummary>> {
	crate::server::analytics::summary(cx, &organization, &project, &environment).await
}

/// A tenant's values: what only the collector is given. `Debug` prints none.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnalyticsSecrets {
	/// The tenant's database's address, with its role's password.
	pub database_url: String,
	/// The token the app signs its calls with.
	pub token: String,
	/// The values replacing these, while they are replaced: the collector
	/// takes either token and reaches the database with either password until
	/// a release with the new ones is applied.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub next: Option<NextSecrets>,
}

impl std::fmt::Debug for AnalyticsSecrets {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("AnalyticsSecrets")
			.field("database_url", &"[redacted]")
			.field("token", &"[redacted]")
			.field("next", &self.next)
			.finish()
	}
}

/// What the collector does for a tenant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Duty {
	/// Take what the policy allows, and remove what expires.
	Collect,
	/// Take nothing, and remove what expires: the live release doesn't use
	/// the service, and its database still holds what was stored.
	Retain,
}

/// What may be collected for a tenant: its project's settings, and whose they
/// are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnalyticsPolicy {
	pub project: Uuid,
	/// The organisation that owns the project now. The tenant's
	/// [`environment`](AnalyticsAssignment::environment) names the one it was
	/// made in, which differs once the project has moved.
	pub owner: Uuid,
	/// The owner's choices, and their revision. Neither stream is on while
	/// they are `pending`, or for a tenant to [`Duty::Retain`].
	#[serde(flatten)]
	pub collection: CollectionSettings,
}

/// One tenant as the collector serves it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnalyticsAssignment {
	pub tenant: Uuid,
	/// Goes up whenever anything here but the usage changes.
	pub version: i64,
	pub environment: RuntimeValue<EnvironmentRef>,
	/// The name of its database, and of the role that owns it.
	pub database: String,
	pub duty: Duty,
	pub policy: AnalyticsPolicy,
	/// The hostnames whose `/_leptoskit/services/analytics/` is this tenant's:
	/// the environment's own, then its verified custom domains. None for a
	/// tenant to [`Duty::Retain`].
	pub hostnames: Vec<String>,
	/// The one origin a browser's live connection may come from, or `None`
	/// when several do, or none may.
	pub origin: Option<String>,
	/// Where the next usage report starts, or `None` from the beginning.
	pub usage_cursor: Option<String>,
	pub secrets: AnalyticsSecrets,
}

/// What [`analytics_tenants`] answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnalyticsChanges {
	/// Tenants the collector doesn't hold, or holds at another version.
	pub changed: Vec<AnalyticsAssignment>,
	/// Tenants the collector holds that it should drop.
	pub removed: Vec<Uuid>,
	/// More changed tenants are waiting: ask again.
	pub more: bool,
}

/// What changed among the tenants of the calling collector's cluster, given
/// what it holds now: each tenant it doesn't hold at its current version, with
/// its values, and each it holds that it should drop. A tenant is assigned
/// once a release that uses it has been applied, and until its environment is
/// deleted, whether or not the live release still uses it.
///
/// Every value in the answer is recorded as leased to the collector before it
/// is sent, so this is an action: no receipt keeps it.
///
/// # Errors
///
/// `Forbidden` (`analytics_worker_required`) for any other worker; `Invalid`
/// (`too_many_tenants`) for more than [`MAX_KNOWN_TENANTS`].
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::action]
pub async fn analytics_tenants(
	cx: &rpc::ActionCx,
	#[serde(default)] known: Vec<KnownTenant>,
) -> rpc::Result<AnalyticsChanges> {
	crate::server::analytics::tenants(cx, known).await
}

/// The collector's word on one tenant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnalyticsReport {
	pub tenant: Uuid,
	/// The version it serves, or failed to.
	pub version: i64,
	#[serde(flatten)]
	pub state: HubState,
}

/// How many events a tenant's database has counted since it was made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnalyticsUsage {
	pub tenant: Uuid,
	/// The cursor the control plane holds, which
	/// [`AnalyticsAssignment::usage_cursor`] says. A report from anywhere else
	/// is not kept.
	pub after: Option<String>,
	/// The cursor to hold once this is kept, opaque to the control plane: the
	/// next report starts here.
	pub until: String,
	/// The whole count, as `leptoskit_analytics`'s `service::managed::usage`
	/// reads it, and not what was added since the last report.
	pub events: u64,
}

/// What [`report_analytics`] kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnalyticsReported {
	/// Tenant reports kept: ones for a tenant of another cluster, or for a
	/// version that isn't the tenant's now, are dropped.
	pub tenants: u32,
	/// For each usage report, the cursor the control plane holds after it: its
	/// `until` when it was kept, and otherwise what to report from.
	pub cursors: std::collections::BTreeMap<Uuid, Option<String>>,
}

/// The collector says how each of its tenants is doing, and how many events
/// each has counted. A usage report is kept only when it starts where the last
/// one kept for that tenant ended and its count hasn't gone down, so a
/// repeated or a late report changes nothing.
///
/// # Errors
///
/// `Forbidden` (`analytics_worker_required`) for any other worker; `Invalid`
/// for more than [`MAX_REPORTS`] of either, a reason or cursor longer than
/// allowed, or more than [`MAX_EVENTS`].
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::action]
pub async fn report_analytics(
	cx: &rpc::ActionCx,
	#[serde(default)] tenants: Vec<AnalyticsReport>,
	#[serde(default)] usage: Vec<AnalyticsUsage>,
) -> rpc::Result<AnalyticsReported> {
	crate::server::analytics::report(cx, tenants, usage).await
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_tenants_secrets_print_no_value() {
		let secrets = AnalyticsSecrets {
			database_url: "postgres://ana_a:c0ffee@db/ana_a".to_owned(),
			token: "hunter2".to_owned(),
			next: Some(NextSecrets {
				database_url: "postgres://ana_a:d00d1e@db/ana_a".to_owned(),
				token: "swordfish".to_owned(),
			}),
		};
		let printed = format!("{secrets:?}");

		for value in ["c0ffee", "hunter2", "d00d1e", "swordfish"] {
			assert!(!printed.contains(value), "{printed}");
		}
	}
}
