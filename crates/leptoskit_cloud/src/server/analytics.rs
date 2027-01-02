//! Managed analytics: each environment's tenant on its cluster's shared
//! collector, and the one way a tenant's values leave.
//!
//! It is built as [hosted notifications](super::notifications) are. The
//! control plane decides a tenant's database, its role's password and the
//! token the app and the collector share, and keeps each secret sealed in the
//! vault. A release that uses the service leases them, the collector asks for
//! its cluster's tenants ([`tenants`]), and each answer is recorded in
//! `analytics_leases` before it is sent.
//!
//! Two things differ:
//!
//! - a tenant stays assigned once a release that uses it was applied
//!   ([`released`]), until its environment is deleted ([`removing`]): what it
//!   stored must expire even when the live release dropped the service;
//! - its events are counted on its own row and never in `usage_totals`, so
//!   they reach no price, spend cap or invoice.
//!
//! Anything the collector is given that changes raises the tenant's version,
//! the project's collection policy included ([`policy_changed`]), and the
//! collector reloads it.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use leptoskit_auth::Organization;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use super::authorize;
use super::config::Lessee;
use super::identity::worker;
use super::notifications::Rotated;
use super::organizations::Org;
use super::projects::environment;
use super::secret;
use super::services;
use super::transfers::Rekeying;
use super::vault;
use super::vault::HostedTenant;
use super::vault::TenantPlace;
use super::vault::TenantValue;
use super::vault::Unwrapped;
use super::vault::Vault;
use super::workers::live_worker;
use crate::access::Permission;
use crate::analytics::AnalyticsAssignment;
use crate::analytics::AnalyticsChanges;
use crate::analytics::AnalyticsPolicy;
use crate::analytics::AnalyticsReport;
use crate::analytics::AnalyticsReported;
use crate::analytics::AnalyticsSecrets;
use crate::analytics::AnalyticsState;
use crate::analytics::AnalyticsSummary;
use crate::analytics::AnalyticsUsage;
use crate::analytics::DATABASE_URL_LEASE;
use crate::analytics::Duty;
use crate::analytics::MAX_CURSOR_LEN;
use crate::analytics::MAX_EVENTS;
use crate::analytics::MAX_KNOWN_TENANTS;
use crate::analytics::MAX_REASON_LEN;
use crate::analytics::MAX_REPORTS;
use crate::analytics::MAX_TENANTS_PER_ANSWER;
use crate::analytics::TOKEN_ENV;
use crate::notifications::HubState;
use crate::notifications::KnownTenant;
use crate::notifications::NextSecrets;
use crate::projects::CollectionSettings;
use crate::tables::AnalyticsTenant;
use crate::tables::Cluster;
use crate::tables::Environment;
use crate::tables::Job;
use crate::tables::NewAnalyticsLease;
use crate::tables::NewAnalyticsTenant;
use crate::tables::NewSecretLease;
use crate::tables::Placement;
use crate::tables::Project;
use crate::tables::SecretLease;
use crate::tables::Worker;
use crate::workers::RuntimeValue;
use crate::workers::WorkerRole;

/// How many random bytes a tenant's role's password is made of.
const PASSWORD_BYTES: usize = 24;

/// How many random bytes a tenant's token is made of.
const TOKEN_BYTES: usize = 32;

/// What [`HubState::Serving`] is kept as.
const SERVING: &str = "serving";

/// What [`HubState::Failed`] is kept as.
const FAILED: &str = "failed";

/// The name of `environment`'s tenant's database and of its role, as the
/// cluster's worker derives it too: inside Postgres's 63 characters, and never
/// an app's (`env_…`) or a notifications tenant's (`ntf_…`).
fn name_for(environment: Id<Environment>) -> String {
	format!("ana_{}", environment.uuid().simple())
}

/// `environment`'s tenant, when it has one.
pub(crate) async fn for_environment(
	db: &impl leptoskit_db::Read,
	environment: Id<Environment>,
) -> leptoskit_db::Result<Option<AnalyticsTenant>> {
	AnalyticsTenant::query()
		.filter(|row| row.environment_id.eq(environment))
		.first(db)
		.await
}

/// Whether any environment is a tenant of `cluster`'s collector.
pub(crate) async fn on_cluster(
	db: &impl leptoskit_db::Read,
	cluster: Id<Cluster>,
) -> leptoskit_db::Result<bool> {
	AnalyticsTenant::query()
		.filter(|row| row.cluster_id.eq(cluster))
		.exists(db)
		.await
}

/// How `row` is doing, as people are told.
fn state(row: &AnalyticsTenant) -> AnalyticsState {
	if row.removing {
		return AnalyticsState::Removing;
	}

	if !row.ready {
		return AnalyticsState::Provisioning;
	}

	// The collector's word on another version is stale.
	let said = row
		.hub_state
		.as_deref()
		.filter(|_| row.reported_version == Some(row.version));

	match said {
		Some(FAILED) => AnalyticsState::Failed {
			reason: row.hub_reason.clone().unwrap_or_default(),
		},
		_ if !row.serving => AnalyticsState::Retaining,
		Some(SERVING) => AnalyticsState::Active,
		_ => AnalyticsState::Waiting,
	}
}

pub(crate) async fn summary(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
	environment_name: &str,
) -> rpc::Result<Option<AnalyticsSummary>> {
	let (_, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	let environment_id = environment(cx.db(), &project, environment_name).await?.id;

	Ok(for_environment(cx.db(), environment_id)
		.await?
		.map(|row| AnalyticsSummary {
			tenant: row.id.uuid(),
			state: state(&row),
			reported_at: row.reported_at,
			events: u64::try_from(row.events).unwrap_or(0),
			rotating: row.next_version.is_some(),
			created_at: row.created_at,
			database: row.database,
		}))
}

/// Makes sure `environment` is a tenant of `cluster`'s collector, for a
/// deployment planned with managed analytics: made now, with a new password
/// and token, when it isn't, and otherwise kept as it is.
///
/// # Errors
///
/// `Conflict` (`vault_busy`) when the organisation's data key is being made
/// by another request; `Server` (`vault_unavailable`) when the vault can't
/// seal; `Conflict` (`analytics_moved`) when the tenant is on another cluster.
pub(crate) async fn ensure(
	tx: &impl leptoskit_db::Connection,
	vault: &Vault,
	organization: &Org,
	project: &Project,
	environment: &Environment,
	cluster: Id<Cluster>,
) -> rpc::Result<()> {
	if let Some(row) = for_environment(tx, environment.id).await? {
		// An environment stays on its cluster, and its tenant with it.
		if row.cluster_id != cluster {
			return Err(rpc::Error::conflict(format!(
				"analytics_moved: the analytics of `{}` are on another cluster than its \
				 deployments; ask the operator",
				environment.name
			)));
		}

		return Ok(());
	}

	let key = vault.data_key_for_writing(tx, organization.id).await?;
	// The row first: its ID is part of what each value is sealed to.
	let mut row = NewAnalyticsTenant {
		environment_id: environment.id,
		organization_id: organization.id,
		project_id: project.id,
		cluster_id: cluster,
		database: name_for(environment.id),
		credential_version: 1,
		sealed_password: Vec::new(),
		sealed_token: Vec::new(),
		next_version: None,
		next_sealed_password: None,
		next_sealed_token: None,
		ready: false,
		serving: false,
		removing: false,
		version: 1,
		hub_state: None,
		hub_reason: None,
		reported_version: None,
		reported_at: None,
		usage_cursor: None,
		events: 0,
	}
	.insert(tx)
	.await?;
	(row.sealed_password, row.sealed_token) = new_values(&key, &place_at(&row, 1))?;
	row.save(tx).await?;
	Ok(())
}

/// A new password and token, sealed to `place`.
fn new_values(key: &Unwrapped, place: &TenantPlace) -> rpc::Result<(Vec<u8>, Vec<u8>)> {
	let password = secret::random_hex(PASSWORD_BYTES).map_err(|_| vault::unavailable())?;
	let token = secret::random_hex(TOKEN_BYTES).map_err(|_| vault::unavailable())?;
	Ok((
		key.seal_tenant(place, TenantValue::Password, &password)?,
		key.seal_tenant(place, TenantValue::Token, &token)?,
	))
}

fn place_at(row: &AnalyticsTenant, version: i64) -> TenantPlace {
	TenantPlace {
		organization: row.organization_id,
		environment: row.environment_id,
		tenant: HostedTenant::Analytics(row.id),
		version,
	}
}

/// A tenant's sealed password and token at one credential version: its
/// current ones, or those replacing them.
struct Sealed<'a> {
	version: i64,
	password: &'a [u8],
	token: &'a [u8],
}

fn current(row: &AnalyticsTenant) -> Sealed<'_> {
	Sealed {
		version: row.credential_version,
		password: &row.sealed_password,
		token: &row.sealed_token,
	}
}

/// The values replacing `row`'s, while they are replaced.
fn next(row: &AnalyticsTenant) -> Option<Sealed<'_>> {
	match (
		row.next_version,
		&row.next_sealed_password,
		&row.next_sealed_token,
	) {
		(Some(version), Some(password), Some(token)) => Some(Sealed {
			version,
			password,
			token,
		}),
		_ => None,
	}
}

/// Every password and token of `row`, those replacing them included, opened.
///
/// # Errors
///
/// `Server` (`vault_unavailable`) when one doesn't open.
fn values(key: &Unwrapped, row: &AnalyticsTenant) -> rpc::Result<Vec<String>> {
	let mut values = Vec::new();

	for sealed in std::iter::once(current(row)).chain(next(row)) {
		let place = place_at(row, sealed.version);
		values.push(key.open_tenant(&place, TenantValue::Password, sealed.password)?);
		values.push(key.open_tenant(&place, TenantValue::Token, sealed.token)?);
	}

	Ok(values)
}

/// Gives `row` to another organisation: its password and token, and those
/// replacing them, are opened with the old one's data key and sealed with the
/// new one's. The values stay, so the app goes on as it is; the collector is
/// given the tenant again, under its new owner's policy.
///
/// # Errors
///
/// `Server` (`vault_unavailable`) when the vault can't open them.
pub(crate) fn seal_again(row: &mut AnalyticsTenant, keys: &Rekeying) -> rpc::Result<()> {
	let again = |sealed: &Sealed<'_>| {
		let old = place_at(row, sealed.version);
		let new = TenantPlace {
			organization: keys.into,
			..old
		};
		let value = |which: TenantValue, value: &[u8]| {
			keys.new
				.seal_tenant(&new, which, &keys.old.open_tenant(&old, which, value)?)
		};
		Ok::<_, rpc::Error>((
			value(TenantValue::Password, sealed.password)?,
			value(TenantValue::Token, sealed.token)?,
		))
	};
	let (password, token) = again(&current(row))?;
	let replacing = next(row).as_ref().map(again).transpose()?;

	row.sealed_password = password;
	row.sealed_token = token;

	if let Some((password, token)) = replacing {
		row.next_sealed_password = Some(password);
		row.next_sealed_token = Some(token);
	}

	row.organization_id = keys.into;
	row.version = row.version.saturating_add(1);
	Ok(())
}

/// A worker that was given tenants' values was revoked: every tenant on
/// `cluster` gets a new password and token to move to, replacing any it was
/// already moving to, as the revoked worker may have had those too. The
/// collector takes both until a release that leased the new ones is applied
/// (see [`released`]). A tenant whose organisation's data key can't be had is
/// skipped, so one organisation's vault never keeps a worker from being
/// revoked.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn rotate(
	tx: &impl leptoskit_db::Connection,
	vault: &Vault,
	cluster: Id<Cluster>,
) -> rpc::Result<Vec<Rotated>> {
	let rows = AnalyticsTenant::query()
		.filter(|row| row.cluster_id.eq(cluster) & row.removing.eq(false))
		.order_by(|row| row.id.asc())
		.all(tx)
		.await?;
	let mut rotated = Vec::with_capacity(rows.len());

	for mut row in rows {
		// Never a version anything was sealed to before.
		let version = row
			.next_version
			.unwrap_or(row.credential_version)
			.max(row.credential_version)
			.saturating_add(1);
		let sealed = match vault.data_key_for_writing(tx, row.organization_id).await {
			Ok(key) => new_values(&key, &place_at(&row, version)),
			Err(error) => Err(error),
		};
		let done = sealed.is_ok();

		if let Ok((password, token)) = sealed {
			row.next_sealed_password = Some(password);
			row.next_sealed_token = Some(token);
			row.next_version = Some(version);
			row.version = row.version.saturating_add(1);
			row.save(tx).await?;
		}

		rotated.push(Rotated {
			organization: row.organization_id,
			project: row.project_id,
			tenant: row.id.uuid(),
			done,
		});
	}

	Ok(rotated)
}

/// A release `job` of `environment` was applied. When it `uses` managed
/// analytics the collector serves its tenant, and when it doesn't the
/// collector only removes what expires.
///
/// When the job leased the values the tenant is moving to, the app and its
/// database now have them: they become the tenant's, and the old ones are
/// given to no one again.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn released(
	tx: &impl leptoskit_db::Connection,
	environment: Id<Environment>,
	uses: bool,
	job: &Job,
) -> leptoskit_db::Result<()> {
	let Some(mut row) = for_environment(tx, environment).await? else {
		return Ok(());
	};
	let ready = row.ready || uses;
	let mut changed = row.ready != ready || row.serving != uses;
	row.ready = ready;
	row.serving = uses;

	if let Some(version) = row.next_version
		&& uses
		&& leased_at(tx, job, &row, version).await?
		&& let (Some(password), Some(token)) = (
			row.next_sealed_password.take(),
			row.next_sealed_token.take(),
		) {
		row.credential_version = version;
		row.sealed_password = password;
		row.sealed_token = token;
		row.next_version = None;
		changed = true;
	}

	if changed {
		row.version = row.version.saturating_add(1);
		row.save(tx).await?;
	}

	Ok(())
}

/// A release `job` ended, however it did. When it leased a tenant's new
/// values, its database may now take only the new password: the collector is
/// told to open it again, which tries both.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn release_ended(
	tx: &impl leptoskit_db::Connection,
	job: &Job,
) -> leptoskit_db::Result<()> {
	let job_id = job.id;
	let attempt = job.attempt;
	let leases = SecretLease::query()
		.filter(|lease| {
			lease.job_id.eq(job_id) & lease.attempt.eq(attempt) & lease.name.eq(TOKEN_ENV)
		})
		.all(tx)
		.await?;

	for lease in leases {
		let tenant: Id<AnalyticsTenant> = Id::from_uuid(lease.secret_id.uuid());

		if let Some(mut row) = AnalyticsTenant::query()
			.filter(|row| row.id.eq(tenant))
			.first(tx)
			.await? && row.next_version == Some(lease.version)
		{
			row.version = row.version.saturating_add(1);
			row.save(tx).await?;
		}
	}

	Ok(())
}

/// Whether `job`'s current attempt leased `row`'s token at `version`.
async fn leased_at(
	db: &impl leptoskit_db::Read,
	job: &Job,
	row: &AnalyticsTenant,
	version: i64,
) -> leptoskit_db::Result<bool> {
	let job_id = job.id;
	let attempt = job.attempt;
	let tenant = Id::from_uuid(row.id.uuid());
	SecretLease::query()
		.filter(|lease| {
			lease.job_id.eq(job_id)
				& lease.attempt.eq(attempt)
				& lease.secret_id.eq(tenant)
				& lease.name.eq(TOKEN_ENV)
				& lease.version.eq(version)
		})
		.exists(db)
		.await
}

/// `environment`'s hostnames changed: the collector reloads its tenant.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn changed(
	tx: &impl leptoskit_db::Connection,
	environment: Id<Environment>,
) -> leptoskit_db::Result<()> {
	reload(tx, for_environment(tx, environment).await?).await
}

/// What `project`'s owner allows to be collected, or for how long, changed:
/// the collector reloads each of its environments' tenants.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn policy_changed(
	tx: &impl leptoskit_db::Connection,
	project: Id<Project>,
) -> leptoskit_db::Result<()> {
	let rows = AnalyticsTenant::query()
		.filter(|row| row.project_id.eq(project))
		.order_by(|row| row.id.asc())
		.all(tx)
		.await?;
	reload(tx, rows).await
}

async fn reload(
	tx: &impl leptoskit_db::Connection,
	rows: impl IntoIterator<Item = AnalyticsTenant>,
) -> leptoskit_db::Result<()> {
	for mut row in rows.into_iter().filter(|row| !row.removing) {
		row.version = row.version.saturating_add(1);
		row.save(tx).await?;
	}

	Ok(())
}

/// `environment` is being deleted: the collector drops its tenant, and the
/// removal drops its database, by the name this gives.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn removing(
	tx: &impl leptoskit_db::Connection,
	environment: Id<Environment>,
) -> leptoskit_db::Result<Option<String>> {
	let Some(mut row) = for_environment(tx, environment).await? else {
		return Ok(None);
	};

	if !row.removing {
		row.removing = true;
		row.serving = false;
		row.version = row.version.saturating_add(1);
		row.save(tx).await?;
	}

	Ok(Some(row.database))
}

/// Refuses a rollback or a rescale to a release that uses managed analytics
/// when they can't be served any more.
///
/// # Errors
///
/// `Conflict` (`rollback_unavailable`) when the environment no longer has its
/// tenant on `cluster`, or the cluster no longer has its collector or Postgres
/// server.
pub(crate) async fn check_rollback(
	db: &impl leptoskit_db::Read,
	number: i64,
	environment: &Environment,
	cluster: Id<Cluster>,
) -> rpc::Result<()> {
	let unavailable = |why: &str| {
		rpc::Error::conflict(format!(
			"rollback_unavailable: deployment #{number} of `{}` uses managed analytics, and {why}",
			environment.name
		))
	};
	let served = for_environment(db, environment.id)
		.await?
		.is_some_and(|row| !row.removing && row.cluster_id == cluster);

	if !served {
		return Err(unavailable("its tenant isn't on this cluster"));
	}

	let facts = Cluster::query()
		.filter(|row| row.id.eq(cluster))
		.one(db)
		.await?
		.facts
		.0;

	if facts.analytics.is_none() || facts.postgres.is_none() {
		return Err(unavailable(
			"its cluster no longer has an analytics service",
		));
	}

	Ok(())
}

/// Why a tenant's values can't be opened, in words for a release's sheet or
/// the collector's report. Never holds a value.
type Unopened = String;

fn unreadable() -> Unopened {
	"the vault couldn't open its analytics credentials; ask the operator about the vault's keys"
		.to_owned()
}

/// `result`, with the vault's own failures as the reason a tenant isn't
/// given, and any other as the error it is.
fn opened<T>(result: rpc::Result<T>) -> rpc::Result<Result<T, Unopened>> {
	match result {
		Ok(value) => Ok(Ok(value)),
		Err(error) if vault::is_unavailable(&error) => Ok(Err(unreadable())),
		Err(error) => Err(error),
	}
}

/// The data key of `organization`, or why it can't be opened.
async fn data_key(
	db: &impl leptoskit_db::Read,
	vault: &Vault,
	organization: Id<Organization>,
) -> rpc::Result<Result<Unwrapped, Unopened>> {
	Ok(opened(vault.data_key(db, organization).await)?.and_then(|key| key.ok_or_else(unreadable)))
}

/// The tenant's database address and token, `sealed` (its current ones or
/// those replacing them), opened with `key`.
async fn open(
	db: &impl leptoskit_db::Read,
	key: &Unwrapped,
	row: &AnalyticsTenant,
	sealed: &Sealed<'_>,
) -> rpc::Result<Result<NextSecrets, Unopened>> {
	let cluster = row.cluster_id;
	let Some(server) = Cluster::query()
		.filter(|row| row.id.eq(cluster))
		.one(db)
		.await?
		.facts
		.0
		.postgres
	else {
		return Ok(Err(
			"its cluster no longer says where its Postgres server is; ask the operator".to_owned(),
		));
	};
	let place = place_at(row, sealed.version);
	let both = key
		.open_tenant(&place, TenantValue::Password, sealed.password)
		.and_then(|password| {
			let token = key.open_tenant(&place, TenantValue::Token, sealed.token)?;
			Ok(NextSecrets {
				database_url: super::databases::url(&server, &row.database, &password),
				token,
			})
		});

	opened(both)
}

/// A tenant's values for a release, opened and not yet recorded as leased.
/// `Debug` prints none: [`NextSecrets`] prints neither.
#[derive(Debug)]
pub(crate) struct Credentials {
	tenant: Id<AnalyticsTenant>,
	/// The credential version they are: the tenant's, or the one it is moving
	/// to.
	version: i64,
	values: NextSecrets,
}

/// The values a release of `environment` on `cluster` starts with for its
/// managed analytics. Nothing is written: [`leased`] records that they went.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn credentials(
	db: &impl leptoskit_db::Read,
	vault: &Vault,
	organization: &Org,
	environment: &Environment,
	cluster: Id<Cluster>,
) -> rpc::Result<Result<Credentials, Unopened>> {
	let Some(row) = for_environment(db, environment.id).await? else {
		return Ok(Err(format!(
			"`{}` no longer has its analytics",
			environment.name
		)));
	};

	// A row whose owners aren't the release's is never opened for it.
	if row.organization_id != organization.id || row.cluster_id != cluster || row.removing {
		return Ok(Err(format!(
			"the analytics of `{}` aren't on this release's cluster",
			environment.name
		)));
	}

	let key = match data_key(db, vault, organization.id).await? {
		Ok(key) => key,
		Err(why) => return Ok(Err(why)),
	};

	// A release takes the values the tenant is moving to, when it is: once
	// applied, the app and its database have them, and the old ones go.
	let sealed = next(&row).unwrap_or_else(|| current(&row));
	let version = sealed.version;
	Ok(open(db, &key, &row, &sealed)
		.await?
		.map(|values| Credentials {
			tenant: row.id,
			version,
			values,
		}))
}

/// Records that `credentials` go to the lessee's worker, in the transaction
/// that leases the job, and gives the values to send, by name.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn leased(
	tx: &impl leptoskit_db::Connection,
	lessee: &Lessee<'_>,
	credentials: Credentials,
) -> leptoskit_db::Result<BTreeMap<String, String>> {
	let Credentials {
		tenant,
		version,
		values: NextSecrets {
			database_url,
			token,
		},
	} = credentials;

	for name in [TOKEN_ENV, DATABASE_URL_LEASE] {
		NewSecretLease {
			job_id: lessee.job.id,
			attempt: lessee.job.attempt,
			worker_id: lessee.worker,
			organization_id: lessee.organization.id,
			environment_id: lessee.environment.id,
			// The lease table's one ID column: the tenant's row.
			secret_id: Id::from_uuid(tenant.uuid()),
			name: name.to_owned(),
			version,
		}
		.insert(tx)
		.await?;
	}

	Ok(BTreeMap::from([
		(TOKEN_ENV.to_owned(), token),
		(DATABASE_URL_LEASE.to_owned(), database_url),
	]))
}

/// The value a lease of a tenant's token or database address gave, for hiding
/// it in what the worker reports: the token, or the role's password. `None`
/// for any other lease, or one that no longer opens.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn leased_value(
	db: &impl leptoskit_db::Read,
	key: &Unwrapped,
	lease: &SecretLease,
) -> leptoskit_db::Result<Option<String>> {
	let which = match lease.name.as_str() {
		TOKEN_ENV => TenantValue::Token,
		DATABASE_URL_LEASE => TenantValue::Password,
		_ => return Ok(None),
	};
	let tenant: Id<AnalyticsTenant> = Id::from_uuid(lease.secret_id.uuid());
	let Some(row) = AnalyticsTenant::query()
		.filter(|row| row.id.eq(tenant))
		.first(db)
		.await?
	else {
		return Ok(None);
	};
	let Some(sealed) = std::iter::once(current(&row))
		.chain(next(&row))
		.find(|sealed| sealed.version == lease.version)
	else {
		return Ok(None);
	};
	let value = if which == TenantValue::Token {
		sealed.token
	} else {
		sealed.password
	};

	Ok(key
		.open_tenant(&place_at(&row, sealed.version), which, value)
		.ok())
}

/// The calling worker, when it is an analytics worker that is still paired,
/// and its cluster.
async fn collector(
	db: &impl leptoskit_db::Read,
	context: &leptoskit_db::Context,
) -> rpc::Result<(Id<Worker>, Option<Id<Cluster>>)> {
	let caller = worker(context)?;

	if caller.role != WorkerRole::Analytics {
		return Err(rpc::Error::forbidden(
			"analytics_worker_required: only a cluster's analytics worker serves its tenants",
		));
	}

	let row = live_worker(db, caller).await?;
	Ok((row.id, caller.cluster))
}

/// The collector asks what changed. Only [`tenants`] runs it: it isn't
/// served, so no client calls it, and it never has a receipt.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct AskTenants {
	known: Vec<KnownTenant>,
}

impl rpc::Operation for AskTenants {
	type Context = rpc::MutationCx;
	type Output = AnalyticsChanges;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	/// What the change log records the commit as.
	const NAME: &'static str = "analytics_tenants";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<AnalyticsChanges>> + Send {
		answer(cx, self.known)
	}
}

pub(crate) async fn tenants(
	cx: &rpc::ActionCx,
	known: Vec<KnownTenant>,
) -> rpc::Result<AnalyticsChanges> {
	if known.len() > MAX_KNOWN_TENANTS {
		return Err(rpc::Error::invalid(format!(
			"too_many_tenants: a collector says at most {MAX_KNOWN_TENANTS} tenants it holds"
		)));
	}

	Box::pin(cx.mutate(AskTenants { known })).await
}

async fn answer(cx: &rpc::MutationCx, known: Vec<KnownTenant>) -> rpc::Result<AnalyticsChanges> {
	let tx = cx.tx();
	let (worker_id, cluster) = collector(tx, cx.context()).await?;
	let held: BTreeMap<Uuid, i64> = known
		.iter()
		.map(|tenant| (tenant.tenant, tenant.version))
		.collect();
	let rows = match cluster {
		// Whether or not the live release uses it: what it stored expires.
		Some(cluster) => {
			AnalyticsTenant::query()
				.filter(|row| {
					row.cluster_id.eq(cluster) & row.ready.eq(true) & row.removing.eq(false)
				})
				.order_by(|row| row.id.asc())
				.all(tx)
				.await?
		}
		None => Vec::new(),
	};
	let assigned: BTreeSet<Uuid> = rows.iter().map(|row| row.id.uuid()).collect();
	let mut removed: Vec<Uuid> = held
		.keys()
		.filter(|tenant| !assigned.contains(*tenant))
		.copied()
		.collect();
	let vault = &services(cx.context())?.shipping().vault;
	let mut changed = Vec::new();
	let mut more = false;
	// Tenants whose values were opened this answer, given or not: one that
	// fails counts too, so a cluster of failing tenants can't make each ask
	// open them all.
	let mut tried = 0;

	for mut row in rows {
		if held.get(&row.id.uuid()) == Some(&row.version) {
			continue;
		}

		if tried == MAX_TENANTS_PER_ANSWER {
			more = true;
			break;
		}

		tried += 1;

		match assignment(tx, vault, &row).await? {
			Ok(assignment) => {
				NewAnalyticsLease {
					tenant_id: row.id,
					worker_id,
					organization_id: row.organization_id,
					environment_id: row.environment_id,
					version: row.version,
					names: Json(lease_names(&assignment.secrets)),
				}
				.insert(tx)
				.await?;
				changed.push(assignment);
			}
			// The control plane can't give it, so the collector can't serve
			// it: said on the tenant as the collector would say it. One
			// holding an older version drops it rather than serve what changed
			// since, such as a policy that no longer allows what it did.
			Err(why) => {
				if held.contains_key(&row.id.uuid()) {
					removed.push(row.id.uuid());
				}

				let reason = Some(why);

				if row.hub_state.as_deref() != Some(FAILED)
					|| row.hub_reason != reason
					|| row.reported_version != Some(row.version)
				{
					row.hub_state = Some(FAILED.to_owned());
					row.hub_reason = reason;
					row.reported_version = Some(row.version);
					row.reported_at = Some(leptoskit_db::now());
					row.save(tx).await?;
				}
			}
		}
	}

	Ok(AnalyticsChanges {
		changed,
		removed,
		more,
	})
}

/// What a lease calls the values of `secrets`.
fn lease_names(secrets: &AnalyticsSecrets) -> Vec<String> {
	let names = [DATABASE_URL_LEASE, TOKEN_ENV];
	let mut lease: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();

	if secrets.next.is_some() {
		lease.extend(names.iter().map(|name| format!("{name} (next)")));
	}

	lease
}

/// Everything the collector is given for `row`.
async fn assignment(
	tx: &(impl leptoskit_db::Connection + super::organizations::Directory),
	vault: &Vault,
	row: &AnalyticsTenant,
) -> rpc::Result<Result<AnalyticsAssignment, Unopened>> {
	let environment_id = row.environment_id;
	let Some(environment) = Environment::query()
		.filter(|environment| environment.id.eq(environment_id))
		.first(tx)
		.await?
	else {
		return Ok(Err("its environment is gone".to_owned()));
	};
	let project_id = environment.project_id;
	let project = Project::query()
		.filter(|project| project.id.eq(project_id))
		.one(tx)
		.await?;
	let organization = Org::one(tx, row.organization_id).await?;

	if project.organization_id != organization.id {
		return Ok(Err("its environment isn't its organisation's".to_owned()));
	}

	let Some(placement) = Placement::query()
		.filter(|placement| placement.environment_id.eq(environment_id))
		.first(tx)
		.await?
	else {
		return Ok(Err("its environment has no hostname".to_owned()));
	};

	if placement.cluster_id != row.cluster_id {
		return Ok(Err("its environment runs on another cluster".to_owned()));
	}

	let key = match data_key(tx, vault, organization.id).await? {
		Ok(key) => key,
		Err(why) => return Ok(Err(why)),
	};
	let NextSecrets {
		database_url,
		token,
	} = match open(tx, &key, row, &current(row)).await? {
		Ok(opened) => opened,
		Err(why) => return Ok(Err(why)),
	};
	let next = match next(row) {
		Some(sealed) => match open(tx, &key, row, &sealed).await? {
			Ok(opened) => Some(opened),
			Err(why) => return Ok(Err(why)),
		},
		None => None,
	};
	let allowed = super::projects::collection(&project)?;
	let (duty, collection, hostnames) = if row.serving {
		let domains = super::domains::for_release(tx, environment_id).await?;
		let hostnames: Vec<String> = std::iter::once(placement.hostname).chain(domains).collect();
		(Duty::Collect, allowed, hostnames)
	} else {
		let nothing = CollectionSettings {
			analytics: false,
			crashes: false,
			..allowed
		};
		(Duty::Retain, nothing, Vec::new())
	};

	Ok(Ok(AnalyticsAssignment {
		tenant: row.id.uuid(),
		version: row.version,
		environment: RuntimeValue(super::deployments::environment_ref(
			&organization,
			&project,
			&environment,
		)),
		database: row.database.clone(),
		duty,
		policy: AnalyticsPolicy {
			project: project.id.uuid(),
			owner: organization.id.uuid(),
			collection,
		},
		origin: match hostnames.as_slice() {
			[only] => Some(format!("https://{only}")),
			_ => None,
		},
		hostnames,
		usage_cursor: row.usage_cursor.clone(),
		secrets: AnalyticsSecrets {
			database_url,
			token,
			next,
		},
	}))
}

/// The collector's reports. Only [`report`] runs it.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Report {
	tenants: Vec<AnalyticsReport>,
	usage: Vec<AnalyticsUsage>,
}

impl rpc::Operation for Report {
	type Context = rpc::MutationCx;
	type Output = AnalyticsReported;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	/// What the change log records the commit as.
	const NAME: &'static str = "report_analytics";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<AnalyticsReported>> + Send {
		reported(cx, self)
	}
}

/// Checks a report is no bigger than any real one.
fn check_report(tenants: &[AnalyticsReport], usage: &[AnalyticsUsage]) -> rpc::Result<()> {
	if tenants.len() > MAX_REPORTS || usage.len() > MAX_REPORTS {
		return Err(rpc::Error::invalid(format!(
			"too_many_reports: a report holds at most {MAX_REPORTS} tenants and {MAX_REPORTS} \
			 usage counts"
		)));
	}

	let too_long = |report: &AnalyticsReport| match &report.state {
		HubState::Failed { reason } => reason.chars().count() > MAX_REASON_LEN,
		HubState::Serving => false,
	};

	if tenants.iter().any(too_long) {
		return Err(rpc::Error::invalid(format!(
			"reason_too_long: a reason is at most {MAX_REASON_LEN} characters"
		)));
	}

	for count in usage {
		let malformed = |cursor: &str| cursor.is_empty() || cursor.chars().count() > MAX_CURSOR_LEN;

		if malformed(&count.until) || count.after.as_deref().is_some_and(malformed) {
			return Err(rpc::Error::invalid(format!(
				"invalid_cursor: a cursor has 1 to {MAX_CURSOR_LEN} characters"
			)));
		}

		if count.after.as_deref() == Some(count.until.as_str()) {
			return Err(rpc::Error::invalid(
				"invalid_cursor: a count ends somewhere other than where it starts",
			));
		}

		if count.events > MAX_EVENTS {
			return Err(rpc::Error::invalid(format!(
				"too_many_events: a tenant counts at most {MAX_EVENTS} events"
			)));
		}
	}

	Ok(())
}

pub(crate) async fn report(
	cx: &rpc::ActionCx,
	tenants: Vec<AnalyticsReport>,
	usage: Vec<AnalyticsUsage>,
) -> rpc::Result<AnalyticsReported> {
	check_report(&tenants, &usage)?;
	cx.mutate(Report { tenants, usage }).await
}

async fn reported(cx: &rpc::MutationCx, report: Report) -> rpc::Result<AnalyticsReported> {
	let Report { tenants, usage } = report;
	let tx = cx.tx();
	let services = services(cx.context())?;
	let (_, cluster) = collector(tx, cx.context()).await?;
	let mut out = AnalyticsReported {
		tenants: 0,
		cursors: BTreeMap::new(),
	};
	let Some(cluster) = cluster else {
		return Ok(out);
	};
	let named: BTreeSet<Uuid> = tenants
		.iter()
		.map(|report| report.tenant)
		.chain(usage.iter().map(|count| count.tenant))
		.collect();
	// Read once and changed in place, so two reports of one tenant in a call
	// see each other.
	let mut rows: BTreeMap<Uuid, AnalyticsTenant> = BTreeMap::new();

	for tenant in named {
		let id: Id<AnalyticsTenant> = Id::from_uuid(tenant);

		if let Some(row) = AnalyticsTenant::query()
			.filter(|row| row.id.eq(id) & row.cluster_id.eq(cluster))
			.first(tx)
			.await?
		{
			rows.insert(tenant, row);
		}
	}

	let now = leptoskit_db::now();
	let mut dirty = BTreeSet::new();

	for report in tenants {
		// Only about the version it is now: an older one's word is stale.
		let Some(row) = rows
			.get_mut(&report.tenant)
			.filter(|row| row.version == report.version)
		else {
			continue;
		};
		let (state, reason) = match report.state {
			HubState::Serving => (SERVING, None),
			HubState::Failed { reason } => {
				(FAILED, Some(scrubbed(tx, services, row, &reason).await?))
			}
		};

		row.hub_state = Some(state.to_owned());
		row.hub_reason = reason;
		row.reported_version = Some(report.version);
		row.reported_at = Some(now);
		dirty.insert(report.tenant);
		out.tenants += 1;
	}

	for count in usage {
		let Some(row) = rows.get_mut(&count.tenant) else {
			continue;
		};
		let events = i64::try_from(count.events).unwrap_or(i64::MAX);

		// Kept once: only from where the last one kept ended, and never to
		// less than was counted before.
		if row.usage_cursor == count.after && events >= row.events {
			row.events = events;
			row.usage_cursor = Some(count.until);
			dirty.insert(count.tenant);
		}

		out.cursors.insert(count.tenant, row.usage_cursor.clone());
	}

	for tenant in dirty {
		if let Some(mut row) = rows.remove(&tenant) {
			row.save(tx).await?;
		}
	}

	Ok(out)
}

/// The values a process of `environment` may print that aren't among its
/// secrets: its tenant's tokens and passwords, for hiding in its logs.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn printable(
	db: &impl leptoskit_db::Read,
	key: &Unwrapped,
	environment: Id<Environment>,
) -> rpc::Result<Vec<String>> {
	match for_environment(db, environment).await? {
		Some(row) => values(key, &row),
		None => Ok(Vec::new()),
	}
}

/// The collector's reason for failing `row`, as anyone who can view its
/// project reads it: its words can quote an address, so every one of the
/// tenant's values, and every configured redaction, is hidden, and control
/// characters are written out. When its values can't be opened to look for
/// them, the reason isn't kept.
async fn scrubbed(
	db: &impl leptoskit_db::Read,
	services: &super::Services,
	row: &AnalyticsTenant,
	reason: &str,
) -> rpc::Result<String> {
	let opened = data_key(db, &services.shipping().vault, row.organization_id)
		.await?
		.ok()
		.and_then(|key| values(&key, row).ok());
	let Some(values) = opened else {
		return Ok(
			"the analytics service reported a problem, and its words couldn't be checked for \
			 secrets"
				.to_owned(),
		);
	};
	let mut secrets = services.shipping().redactions.to_vec();
	secrets.extend(values);
	let text = super::logs::redact_lines(&[reason], &secrets).remove(0);
	Ok(text.chars().take(MAX_REASON_LEN).collect())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_tenants_name_is_its_environments_alone() {
		let environment = Id::from_uuid(Uuid::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef));
		assert_eq!(
			name_for(environment),
			"ana_0123456789abcdef0123456789abcdef"
		);
	}

	#[test]
	fn a_report_is_bounded() {
		let tenant = Uuid::from_u128(1);
		let count = |after: Option<&str>, until: &str, events: u64| AnalyticsUsage {
			tenant,
			after: after.map(str::to_owned),
			until: until.to_owned(),
			events,
		};
		let failed = |length: usize| AnalyticsReport {
			tenant,
			version: 1,
			state: HubState::Failed {
				reason: "x".repeat(length),
			},
		};
		let long = "a".repeat(MAX_CURSOR_LEN);

		assert!(check_report(&[], &[count(None, &long, MAX_EVENTS)]).is_ok());
		assert!(check_report(&[failed(MAX_REASON_LEN)], &[]).is_ok());

		for refused in [
			count(Some("a"), "a", 3),
			count(None, "", 3),
			count(Some(""), "a", 3),
			count(None, &format!("{long}a"), 3),
			count(None, "a", MAX_EVENTS + 1),
		] {
			assert!(check_report(&[], &[refused]).is_err());
		}

		assert!(check_report(&[failed(MAX_REASON_LEN + 1)], &[]).is_err());
		assert!(check_report(&vec![failed(1); MAX_REPORTS + 1], &[]).is_err());
		assert!(check_report(&[], &vec![count(None, "a", 1); MAX_REPORTS + 1]).is_err());
	}
}
