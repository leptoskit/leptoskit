//! The bodies of [`crate::operator`]'s operations. Each one takes an
//! operator: a person in the `operators` table, never a token or a worker.

use std::collections::HashMap;

use leptoskit_auth::Account;
use leptoskit_auth::Organization;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use super::audit;
use super::audit::Actor;
use super::authorize::person_required;
use super::identity::Caller;
use super::identity::caller;
use super::identity::client;
use super::is_operator;
use super::jobs;
use super::organizations::Org;
use super::secret;
use super::services;
use crate::operator::ClusterFacts;
use crate::operator::ClusterSummary;
use crate::operator::IssuedPairing;
use crate::operator::JobState;
use crate::operator::JobSummary;
use crate::operator::Reconciliation;
use crate::slug::Slug;
use crate::tables::Cluster;
use crate::tables::Job;
use crate::tables::NewCluster;
use crate::tables::NewPairing;
use crate::tables::Placement;
use crate::tables::Worker;
use crate::workers::JobKind;
use crate::workers::JobOutcome;
use crate::workers::MAX_PAIRING_USES;
use crate::workers::PAIRING_CODE_LEN;
use crate::workers::PAIRING_CODE_PREFIX;
use crate::workers::PAIRING_MINUTES;
use crate::workers::ReleaseOutcome;
use crate::workers::RestoreOutcome;
use crate::workers::SuspendOutcome;
use crate::workers::WorkerRole;
use crate::workers::WorkerSummary;

/// The most jobs `jobs` lists.
const MAX_JOBS: u64 = 200;

/// The longest region name.
const MAX_REGION_LEN: usize = 32;

/// The operator calling.
///
/// # Errors
///
/// `Unauthorized` for an anonymous caller; `Forbidden` for a worker, a
/// token (`person_required`), or a person who isn't an operator
/// (`operator_required`).
pub(crate) async fn operator(
	db: &impl leptoskit_db::Read,
	context: &leptoskit_db::Context,
) -> rpc::Result<Id<Account>> {
	let account = match caller(context)? {
		Caller::Person { account, .. } => *account,
		Caller::Token(_) => return Err(person_required("run the cloud")),
	};

	if !is_operator(db, account).await? {
		return Err(rpc::Error::forbidden(
			"operator_required: only the people who run the cloud can do this",
		));
	}

	Ok(account)
}

fn build_cluster_summary(cluster: &Cluster, environments: u64) -> ClusterSummary {
	ClusterSummary {
		id: cluster.id.uuid(),
		name: cluster.name.clone(),
		region: cluster.region.clone(),
		facts: cluster.facts.0.clone(),
		capacity_notes: cluster.capacity_notes.clone(),
		environments,
		created_at: cluster.created_at,
	}
}

async fn cluster_summary(
	db: &impl leptoskit_db::Read,
	cluster: &Cluster,
) -> rpc::Result<ClusterSummary> {
	let id = cluster.id;
	let environments = Placement::query()
		.filter(|placement| placement.cluster_id.eq(id) & placement.removing.eq(false))
		.count(db)
		.await?;
	Ok(build_cluster_summary(cluster, environments))
}

pub(crate) async fn clusters(cx: &rpc::QueryCx) -> rpc::Result<Vec<ClusterSummary>> {
	operator(cx.db(), cx.context()).await?;
	let rows = Cluster::query()
		.order_by(|cluster| cluster.created_at.asc())
		.all(cx.db())
		.await?;

	if rows.is_empty() {
		return Ok(Vec::new());
	}

	let ids: Vec<Id<Cluster>> = rows.iter().map(|row| row.id).collect();
	let counts = super::deployments::cluster_placement_counts(cx.db(), &ids).await?;

	Ok(rows
		.iter()
		.map(|row| {
			let environments = counts.get(&row.id).copied().unwrap_or(0);
			build_cluster_summary(row, environments)
		})
		.collect())
}

/// The longest name a Postgres server is reached by.
const MAX_HOST_LEN: usize = 253;

/// `Invalid` (`invalid_facts`) for facts no release spec could be written
/// from.
fn check_facts(facts: &ClusterFacts) -> rpc::Result<()> {
	if let Some(class) = &facts.runtime_class
		&& !crate::release::is_dns_label(class)
	{
		return Err(rpc::Error::invalid(
			"invalid_facts: a runtime class is a DNS label, such as `gvisor`",
		));
	}

	if let Some(hub) = &facts.notifications {
		if !crate::release::is_dns_label(&hub.namespace) {
			return Err(rpc::Error::invalid(
				"invalid_facts: the notifications hub's namespace is a DNS label, such as \
				 `leptoskit-notifications`",
			));
		}

		// The host goes into every release's bridge and into the app's
		// `LEPTOSKIT_SERVICE_NOTIFICATIONS_URL` as it is, and a bridge
		// wants a name of two labels or more.
		if !is_host(&hub.host) || !hub.host.contains('.') {
			return Err(rpc::Error::invalid(
				"invalid_facts: the notifications hub's host is a DNS name in lower case, such as \
				 `hub.leptoskit-notifications.svc.cluster.local`",
			));
		}

		if hub.port == 0 {
			return Err(rpc::Error::invalid(
				"invalid_facts: the notifications hub's port is 1 to 65535",
			));
		}
	}

	if let Some(collector) = &facts.analytics {
		if !crate::release::is_dns_label(&collector.namespace) {
			return Err(rpc::Error::invalid(
				"invalid_facts: the analytics collector's namespace is a DNS label, such as \
				 `leptoskit-analytics`",
			));
		}

		if !is_host(&collector.host) || !collector.host.contains('.') {
			return Err(rpc::Error::invalid(
				"invalid_facts: the analytics collector's host is a DNS name in lower case, such \
				 as `collector.leptoskit-analytics.svc.cluster.local`",
			));
		}

		if collector.port == 0 {
			return Err(rpc::Error::invalid(
				"invalid_facts: the analytics collector's port is 1 to 65535",
			));
		}
	}

	if facts.max_environments == Some(0) {
		return Err(rpc::Error::invalid(
			"invalid_facts: `max_environments` must be at least 1",
		));
	}

	if facts.cpu_capacity_millis == Some(0) {
		return Err(rpc::Error::invalid(
			"invalid_facts: `cpu_capacity_millis` must be at least 1",
		));
	}

	if facts.memory_capacity_mib == Some(0) {
		return Err(rpc::Error::invalid(
			"invalid_facts: `memory_capacity_mib` must be at least 1",
		));
	}

	if !(1..=crate::operator::MAX_CLUSTER_WEIGHT).contains(&facts.weight) {
		return Err(rpc::Error::invalid(format!(
			"invalid_facts: cluster `weight` must be 1 to {}",
			crate::operator::MAX_CLUSTER_WEIGHT
		)));
	}

	if let Some(domain) = &facts.ingress_domain
		&& (!is_host(domain) || !domain.contains('.'))
	{
		return Err(rpc::Error::invalid(
			"invalid_facts: `ingress_domain` is a DNS name in lower case, such as \
			 `eu-1.apps.example.com`",
		));
	}

	let Some(postgres) = &facts.postgres else {
		return Ok(());
	};

	if !crate::release::is_dns_label(&postgres.namespace) {
		return Err(rpc::Error::invalid(
			"invalid_facts: the Postgres server's namespace is a DNS label, such as \
			 `leptoskit-postgres`",
		));
	}

	// The host goes into every `DATABASE_URL` as it is: a DNS name and
	// nothing a URL reads as anything else.
	if !is_host(&postgres.host) {
		return Err(rpc::Error::invalid(
			"invalid_facts: the Postgres server's host is a DNS name in lower case, such as \
			 `postgres-rw.leptoskit-postgres.svc`",
		));
	}

	if postgres.port == 0 {
		return Err(rpc::Error::invalid(
			"invalid_facts: the Postgres server's port is 1 to 65535",
		));
	}

	if let Some(pooler_host) = &postgres.pooler_host
		&& !is_host(pooler_host)
	{
		return Err(rpc::Error::invalid(
			"invalid_facts: the Postgres pooler's host is a DNS name in lower case, such as \
			 `shared-pooler-rw.leptoskit-postgres.svc`",
		));
	}

	if let Some(pooler_port) = postgres.pooler_port {
		if pooler_port == 0 {
			return Err(rpc::Error::invalid(
				"invalid_facts: the Postgres pooler's port is 1 to 65535",
			));
		}

		if postgres.pooler_host.is_none() {
			return Err(rpc::Error::invalid(
				"invalid_facts: `pooler_port` requires `pooler_host`",
			));
		}
	}

	if let Some(storage_class) = &postgres.dedicated_storage_class
		&& !is_host(storage_class)
	{
		return Err(rpc::Error::invalid(
			"invalid_facts: the dedicated Postgres storage class is a DNS name in lower case, \
			 such as `hcloud-volumes`",
		));
	}

	check_postgres_shards(&postgres.shards)
}

fn check_postgres_shards(shards: &[crate::operator::PostgresShard]) -> rpc::Result<()> {
	if shards.len() > crate::operator::MAX_POSTGRES_SHARDS {
		return Err(rpc::Error::invalid(format!(
			"invalid_facts: at most {} additional Postgres shards are supported",
			crate::operator::MAX_POSTGRES_SHARDS
		)));
	}

	let mut seen_shards = std::collections::BTreeSet::new();

	for shard in shards {
		if !crate::release::is_dns_label(&shard.name) || shard.name == "shared" {
			return Err(rpc::Error::invalid(
				"invalid_facts: each Postgres shard name is a lower-case DNS label other than \
				 `shared`, such as `shared-2`",
			));
		}

		if !seen_shards.insert(shard.name.as_str()) {
			return Err(rpc::Error::invalid(format!(
				"invalid_facts: duplicate Postgres shard `{}`",
				shard.name
			)));
		}

		if !is_host(&shard.host) {
			return Err(rpc::Error::invalid(format!(
				"invalid_facts: Postgres shard `{}` host is a DNS name in lower case, such as \
				 `shared-2-rw.database.svc`",
				shard.name
			)));
		}

		if shard.port == 0 {
			return Err(rpc::Error::invalid(format!(
				"invalid_facts: Postgres shard `{}` port is 1 to 65535",
				shard.name
			)));
		}

		if let Some(pooler_host) = &shard.pooler_host
			&& !is_host(pooler_host)
		{
			return Err(rpc::Error::invalid(format!(
				"invalid_facts: Postgres shard `{}` pooler host is a DNS name in lower case, such \
				 as `shared-2-pooler-rw.database.svc`",
				shard.name
			)));
		}

		if let Some(pooler_port) = shard.pooler_port {
			if pooler_port == 0 {
				return Err(rpc::Error::invalid(format!(
					"invalid_facts: Postgres shard `{}` pooler port is 1 to 65535",
					shard.name
				)));
			}

			if shard.pooler_host.is_none() {
				return Err(rpc::Error::invalid(format!(
					"invalid_facts: Postgres shard `{}` `pooler_port` requires `pooler_host`",
					shard.name
				)));
			}
		}
	}

	Ok(())
}

/// Whether `host` is a DNS name in lower case, and nothing a URL reads as
/// anything else.
fn is_host(host: &str) -> bool {
	!host.is_empty()
		&& host.len() <= MAX_HOST_LEN
		&& host.split('.').all(|label| {
			!label.is_empty()
				&& label.len() <= crate::release::MAX_LABEL_LEN
				&& !label.starts_with('-')
				&& !label.ends_with('-')
				&& label.chars().all(|character| {
					character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
				})
		})
}

/// A cluster's facts in a line, for the audit log.
fn described(facts: &ClusterFacts) -> String {
	use std::fmt::Write as _;

	let postgres = facts.postgres.as_ref().map_or_else(
		|| "none".to_owned(),
		|server| {
			let mut summary = format!(
				"{}:{} in {}{}",
				server.host,
				server.port,
				server.namespace,
				if server.tls { ", tls" } else { ", no tls" }
			);

			if let Some(pooler_host) = &server.pooler_host {
				let _ = write!(summary, ", pooler {pooler_host}:{}", server.app_port());
			}

			if server.dedicated_supported {
				summary.push_str(", dedicated");
			}

			if let Some(limit_mib) = server.shared_storage_limit_mib {
				let _ = write!(summary, ", shared limit {limit_mib}MiB");
			}

			if !server.shards.is_empty() {
				let _ = write!(summary, ", +{} shards", server.shards.len());
			}

			summary
		},
	);
	let notifications = facts.notifications.as_ref().map_or_else(
		|| "none".to_owned(),
		|hub| format!("{}:{} in {}", hub.host, hub.port, hub.namespace),
	);
	let mut line = format!(
		"runtime class {}, {}, postgres {postgres}, notifications {notifications}",
		facts.runtime_class.as_deref().unwrap_or("none"),
		if facts.wakes_sleeping {
			"wakes sleeping"
		} else {
			"never sleeps"
		}
	);

	if let Some(collector) = &facts.analytics {
		let _ = write!(
			line,
			", analytics {}:{} in {}",
			collector.host, collector.port, collector.namespace
		);
	}

	if facts.draining {
		line.push_str(", draining");
	}

	if let Some(max) = facts.max_environments {
		let _ = write!(line, ", max_environments {max}");
	}

	if facts.weight != crate::operator::DEFAULT_CLUSTER_WEIGHT {
		let _ = write!(line, ", weight {}", facts.weight);
	}

	if let Some(cpu) = facts.cpu_capacity_millis {
		let _ = write!(line, ", cpu {cpu}m");
	}

	if let Some(memory) = facts.memory_capacity_mib {
		let _ = write!(line, ", memory {memory}MiB");
	}

	if let Some(domain) = &facts.ingress_domain {
		let _ = write!(line, ", ingress {domain}");
	}

	line
}

pub(crate) async fn set_cluster_facts(
	cx: &rpc::MutationCx,
	name: String,
	facts: ClusterFacts,
) -> rpc::Result<ClusterSummary> {
	let account = operator(cx.tx(), cx.context()).await?;
	check_facts(&facts)?;
	let wanted = name.clone();
	let Some(mut cluster) = Cluster::query()
		.filter(|cluster| cluster.name.eq(wanted))
		.first(cx.tx())
		.await?
	else {
		return Err(rpc::Error::not_found(format!(
			"cluster_not_found: no cluster is called `{name}`"
		)));
	};

	if facts.postgres.is_none() && super::databases::on_cluster(cx.tx(), cluster.id).await? {
		return Err(rpc::Error::conflict(format!(
			"cluster_has_databases: environments keep a database on the Postgres server of `{name}`, \
			 so its facts must say where it is"
		)));
	}

	if let Some(postgres) = &facts.postgres {
		for shard in super::databases::in_use_shards_on_cluster(cx.tx(), cluster.id).await? {
			if postgres.resolve_shard(Some(&shard)).is_none() {
				return Err(rpc::Error::conflict(format!(
					"cluster_has_databases: environments keep a database on shard `{shard}` of \
					 the Postgres server of `{name}`, so its facts must keep that shard"
				)));
			}
		}
	}

	if facts.notifications.is_none()
		&& super::notifications::on_cluster(cx.tx(), cluster.id).await?
	{
		return Err(rpc::Error::conflict(format!(
			"cluster_has_notifications: environments on `{name}` are served by its notifications \
			 service, so its facts must say where it is"
		)));
	}

	if facts.postgres.is_none() && super::notifications::on_cluster(cx.tx(), cluster.id).await? {
		return Err(rpc::Error::conflict(format!(
			"cluster_has_databases: environments keep a notifications database on the \
			 Postgres server of `{name}`, so its facts must say where it is"
		)));
	}

	if (facts.analytics.is_none() || facts.postgres.is_none())
		&& super::analytics::on_cluster(cx.tx(), cluster.id).await?
	{
		return Err(rpc::Error::conflict(if facts.analytics.is_none() {
			format!(
				"cluster_has_analytics: environments on `{name}` are served by its analytics \
				 collector, so its facts must say where it is"
			)
		} else {
			format!(
				"cluster_has_databases: environments keep an analytics database on the Postgres \
				 server of `{name}`, so its facts must say where it is"
			)
		}));
	}

	// Where every environment's processes send their database password
	// is worth a full record: none of it is secret.
	// The new facts first: the audit log keeps a target's first 400
	// characters.
	let change: String = format!(
		"{name}: now {}; was {}",
		described(&facts),
		described(&cluster.facts.0)
	)
	.chars()
	.take(400)
	.collect();
	cluster.facts = Json(facts);
	cluster.save(cx.tx()).await?;
	audit::record(
		cx.tx(),
		&Actor::Person(account),
		"cluster.set_facts",
		None,
		None,
		Some(change),
		&client(cx.context()),
	)
	.await?;
	cluster_summary(cx.tx(), &cluster).await
}

pub(crate) async fn register_cluster(
	cx: &rpc::MutationCx,
	name: String,
	region: String,
	facts: ClusterFacts,
	capacity_notes: String,
) -> rpc::Result<ClusterSummary> {
	let account = operator(cx.tx(), cx.context()).await?;
	Slug::parse(&name).map_err(|error| rpc::Error::invalid(format!("invalid_slug: {error}")))?;
	let region = crate::size::Region::parse(&region)
		.map_err(|error| rpc::Error::invalid(format!("invalid_region: {error}")))?;

	if region.as_str().len() > MAX_REGION_LEN {
		return Err(rpc::Error::invalid(format!(
			"invalid_region: a region's name is at most {MAX_REGION_LEN} characters"
		)));
	}

	check_facts(&facts)?;

	let cluster = NewCluster {
		name: name.clone(),
		region: region.as_str().to_owned(),
		facts: Json(facts),
		capacity_notes: capacity_notes.trim().to_owned(),
	}
	.insert(cx.tx())
	.await
	.map_err(|error| {
		if error.is_conflict() {
			rpc::Error::conflict(format!("name_taken: a cluster is called `{name}`"))
		} else {
			error.into()
		}
	})?;
	audit::record(
		cx.tx(),
		&Actor::Person(account),
		"cluster.register",
		None,
		None,
		Some(format!("{name} in {}", region.as_str())),
		&client(cx.context()),
	)
	.await?;
	cluster_summary(cx.tx(), &cluster).await
}

pub(crate) async fn workers(cx: &rpc::QueryCx) -> rpc::Result<Vec<WorkerSummary>> {
	operator(cx.db(), cx.context()).await?;
	let rows = Worker::query()
		.order_by(|worker| worker.created_at.desc())
		.all(cx.db())
		.await?;
	super::workers::summaries(cx.db(), &rows).await
}

pub(crate) async fn jobs(
	cx: &rpc::QueryCx,
	state: Option<JobState>,
) -> rpc::Result<Vec<JobSummary>> {
	operator(cx.db(), cx.context()).await?;
	let rows = Job::query()
		.filter(|job| match state {
			Some(state) => job.state.eq(state),
			None => job.state.ne(JobState::Done) & job.state.ne(JobState::Abandoned),
		})
		.order_by(|job| job.created_at.desc())
		.limit(MAX_JOBS)
		.all(cx.db())
		.await?;
	jobs::summaries(cx.db(), &rows).await
}

pub(crate) async fn issue_pairing(
	cx: &rpc::ActionCx,
	role: WorkerRole,
	organization: Option<String>,
	cluster: Option<String>,
	uses: Option<u32>,
) -> rpc::Result<IssuedPairing> {
	cx.mutate(IssuePairing {
		role,
		organization,
		cluster,
		uses,
	})
	.await
}

/// `issue_pairing`'s writes. Never registered, so the code is never kept
/// as a receipt.
#[derive(Clone, Serialize, Deserialize)]
struct IssuePairing {
	role: WorkerRole,
	organization: Option<String>,
	cluster: Option<String>,
	uses: Option<u32>,
}

impl rpc::Operation for IssuePairing {
	type Context = rpc::MutationCx;
	type Output = IssuedPairing;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "issue_pairing";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<IssuedPairing>> + Send {
		issue(cx, self)
	}
}

async fn issue(cx: &rpc::MutationCx, args: IssuePairing) -> rpc::Result<IssuedPairing> {
	let account = operator(cx.tx(), cx.context()).await?;

	match (args.role, &args.organization, &args.cluster) {
		(WorkerRole::Build, _, None)
		| (
			WorkerRole::Cluster | WorkerRole::Notifications | WorkerRole::Analytics,
			None,
			Some(_),
		) => {}
		(WorkerRole::Build, _, Some(_)) => {
			return Err(rpc::Error::invalid(
				"invalid_pairing: a build worker serves a pool, not a cluster",
			));
		}
		(WorkerRole::Cluster, _, None) => {
			return Err(rpc::Error::invalid(
				"invalid_pairing: a cluster worker needs its `cluster`",
			));
		}
		(WorkerRole::Cluster, Some(_), Some(_)) => {
			return Err(rpc::Error::invalid(
				"invalid_pairing: a cluster worker serves every organisation on its cluster",
			));
		}
		(WorkerRole::Notifications, _, None) => {
			return Err(rpc::Error::invalid(
				"invalid_pairing: a notifications worker needs its `cluster`",
			));
		}
		(WorkerRole::Notifications, Some(_), Some(_)) => {
			return Err(rpc::Error::invalid(
				"invalid_pairing: a notifications worker serves every organisation on its cluster",
			));
		}
		(WorkerRole::Analytics, _, None) => {
			return Err(rpc::Error::invalid(
				"invalid_pairing: an analytics worker needs its `cluster`",
			));
		}
		(WorkerRole::Analytics, Some(_), Some(_)) => {
			return Err(rpc::Error::invalid(
				"invalid_pairing: an analytics worker serves every organisation on its cluster",
			));
		}
	}

	// One worker per code, except a sharded notifications hub's: every shard
	// pairs itself with the cluster's one code, so its operator asks for as
	// many uses as the cluster runs shards.
	let uses = match (args.role, args.uses) {
		(_, None | Some(1)) => 1,
		(WorkerRole::Notifications, Some(uses @ 2..=MAX_PAIRING_USES)) => uses,
		_ => {
			return Err(rpc::Error::invalid(format!(
				"invalid_pairing: `uses` pairs one worker per notifications hub shard, between 1 \
				 and {MAX_PAIRING_USES}"
			)));
		}
	};

	let organization = match &args.organization {
		Some(slug) => Some(Org::by_slug(cx.tx(), slug.as_str()).await?.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"organization_not_found: no organisation has the slug `{}`",
				super::shown(slug)
			))
		})?),
		None => None,
	};

	let cluster = match &args.cluster {
		Some(name) => Some(
			Cluster::query()
				.filter(|row| row.name.eq(name.as_str()))
				.first(cx.tx())
				.await?
				.ok_or_else(|| {
					rpc::Error::not_found(format!(
						"cluster_not_found: there is no cluster `{name}`"
					))
				})?,
		),
		None => None,
	};

	let code = format!(
		"{PAIRING_CODE_PREFIX}{}",
		secret::random_hex(PAIRING_CODE_LEN / 2)
			.map_err(|_| rpc::Error::server("no randomness to make a code with"))?
	);
	let expires_at = leptoskit_db::now() + chrono::TimeDelta::minutes(PAIRING_MINUTES);
	NewPairing {
		code_hash: secret::hash(&code),
		role: args.role,
		organization_id: organization.as_ref().map(|row| row.id),
		cluster_id: cluster.as_ref().map(|row| row.id),
		expires_at,
		used_at: None,
		uses_left: i64::from(uses),
	}
	.insert(cx.tx())
	.await?;
	audit::record(
		cx.tx(),
		&Actor::Person(account),
		"worker.pairing",
		organization.as_ref().map(|row| row.id),
		None,
		Some(format!(
			"{} worker{}{}",
			args.role,
			cluster
				.as_ref()
				.map(|row| format!(" for {}", row.name))
				.unwrap_or_default(),
			if uses == 1 {
				String::new()
			} else {
				format!(", pairing {uses} workers")
			}
		)),
		&client(cx.context()),
	)
	.await?;
	Ok(IssuedPairing {
		code,
		role: args.role,
		organization: args.organization,
		cluster: args.cluster,
		expires_at,
	})
}

pub(crate) async fn revoke_worker(
	cx: &rpc::MutationCx,
	worker: Uuid,
) -> rpc::Result<WorkerSummary> {
	let account = operator(cx.tx(), cx.context()).await?;
	let id = Id::<Worker>::from_uuid(worker);
	let mut row = Worker::query()
		.filter(|row| row.id.eq(id) & row.revoked_at.is_null())
		.first(cx.tx())
		.await?
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"worker_not_found: there is no live worker {worker}"
			))
		})?;
	row.revoked_at = Some(leptoskit_db::now());
	row.save(cx.tx()).await?;

	// A cluster's worker leased its tenants' passwords and tokens to their
	// releases, and its notifications hub was given them: each moves to new
	// ones, which the next deployment finishes.
	if matches!(row.role, WorkerRole::Cluster | WorkerRole::Notifications)
		&& let Some(cluster) = row.cluster_id
	{
		let vault = &services(cx.context())?.shipping().vault;

		// Each tenant's owners are told, whether it moved or couldn't.
		for rotated in super::notifications::rotate(cx.tx(), vault, cluster).await? {
			audit::record(
				cx.tx(),
				&Actor::Person(account),
				if rotated.done {
					"notifications.rotate"
				} else {
					"notifications.rotate_failed"
				},
				Some(rotated.organization),
				Some(rotated.project),
				Some(format!("{} after revoking {}", rotated.tenant, row.name)),
				&client(cx.context()),
			)
			.await?;
		}
	}

	// As does each of its analytics tenants.
	if matches!(row.role, WorkerRole::Cluster | WorkerRole::Analytics)
		&& let Some(cluster) = row.cluster_id
	{
		let vault = &services(cx.context())?.shipping().vault;

		for rotated in super::analytics::rotate(cx.tx(), vault, cluster).await? {
			audit::record(
				cx.tx(),
				&Actor::Person(account),
				if rotated.done {
					"analytics.rotate"
				} else {
					"analytics.rotate_failed"
				},
				Some(rotated.organization),
				Some(rotated.project),
				Some(format!("{} after revoking {}", rotated.tenant, row.name)),
				&client(cx.context()),
			)
			.await?;
		}
	}

	let held = Job::query()
		.filter(|job| job.worker_id.eq(Some(id)) & job.state.eq(JobState::Leased))
		.all(cx.tx())
		.await?;
	let mut requeued = false;

	for job in held {
		requeued |=
			jobs::lapse(cx.tx(), job, "its worker was revoked").await? == jobs::Lapsed::Requeued;
	}

	audit::record(
		cx.tx(),
		&Actor::Person(account),
		"worker.revoke",
		row.organization_id,
		None,
		Some(format!("{} {}", row.id, row.name)),
		&client(cx.context()),
	)
	.await?;

	if requeued {
		let waker = services(cx.context())?.clone();
		cx.after_commit(async move { jobs::wake(&waker) });
	}

	super::workers::summary(cx.tx(), &row).await
}

pub(crate) async fn reconcile(
	cx: &rpc::MutationCx,
	job: Uuid,
	found: Reconciliation,
) -> rpc::Result<JobSummary> {
	let account = operator(cx.tx(), cx.context()).await?;
	let mut row = Job::query()
		.filter(|row| row.id.eq(Id::<Job>::from_uuid(job)))
		.first(cx.tx())
		.await?
		.ok_or_else(|| rpc::Error::not_found(format!("job_not_found: there is no job {job}")))?;

	if row.state != JobState::Unknown {
		return Err(rpc::Error::conflict(format!(
			"not_unknown: job {job} is {}, so there is nothing to reconcile",
			row.state
		)));
	}

	row.lease_expires_at = None;
	let mut woke = false;

	match (&row.kind, &found) {
		(JobKind::Release, Reconciliation::Applied) => {
			row.state = JobState::Done;
			row.save(cx.tx()).await?;
			Box::pin(super::deployments::release_finished(
				cx.tx(),
				&row,
				&ReleaseOutcome::Applied,
			))
			.await?;
		}
		(JobKind::Release, Reconciliation::NotApplied { detail }) => {
			row.state = JobState::Done;
			row.save(cx.tx()).await?;
			super::deployments::release_interrupted(cx.tx(), &row, detail).await?;
		}
		(JobKind::DestroyEnvironment, Reconciliation::Applied) => {
			row.state = JobState::Done;
			// What the operator found replaces a failure the worker said.
			row.outcome = Json(None);
			row.save(cx.tx()).await?;

			if let Some(environment) = row.environment_id {
				super::domains::environment_destroyed(cx.tx(), environment).await?;
				super::deployments::placement_destroyed(cx.tx(), environment).await?;
			}
		}
		(JobKind::DestroyEnvironment, Reconciliation::NotApplied { .. }) => {
			// Removing an environment is safe to run again.
			row.state = JobState::Queued;
			row.worker_id = None;
			row.claimed_at = None;
			row.outcome = Json(None);
			row.queued_at = leptoskit_db::now();
			row.save(cx.tx()).await?;
			woke = true;
		}
		(JobKind::SuspendEnvironment, Reconciliation::Applied) => {
			row.state = JobState::Done;
			row.outcome = Json(Some(JobOutcome::SuspendEnvironment(
				SuspendOutcome::Suspended,
			)));
			row.save(cx.tx()).await?;
			woke = true;
		}
		(JobKind::SuspendEnvironment, Reconciliation::NotApplied { .. }) => {
			// Suspending an environment is safe to run again.
			row.state = JobState::Queued;
			row.worker_id = None;
			row.claimed_at = None;
			row.outcome = Json(None);
			row.queued_at = leptoskit_db::now();
			row.save(cx.tx()).await?;
			woke = true;
		}
		(JobKind::RestoreDatabase, Reconciliation::Applied) => {
			// The environment runs on the backup's data. Whether a dump of
			// what it replaced exists, only its worker could have said.
			row.state = JobState::Done;
			row.outcome = Json(Some(JobOutcome::RestoreDatabase(
				RestoreOutcome::Restored {
					before_restore: None,
				},
			)));
			row.save(cx.tx()).await?;
			// Its environment takes jobs again.
			woke = true;
		}
		(JobKind::RestoreDatabase, Reconciliation::NotApplied { detail }) => {
			// The environment runs on the database it had.
			row.state = JobState::Done;
			row.outcome = Json(Some(JobOutcome::RestoreDatabase(RestoreOutcome::Failed {
				reason: super::backups::reason(&format!(
					"an operator found it hadn't been restored: {detail}"
				)),
			})));
			row.save(cx.tx()).await?;
			woke = true;
		}
		(JobKind::BuildServer, _) => {
			return Err(rpc::Error::server("a build is never unknown"));
		}
		(JobKind::BackupDatabase, _) => {
			return Err(rpc::Error::server("a backup is never unknown"));
		}
		(JobKind::Publish, _) => {
			return Err(rpc::Error::server("a publish is never unknown"));
		}
	}

	audit::record(
		cx.tx(),
		&Actor::Person(account),
		"job.reconcile",
		Some(row.organization_id),
		None,
		Some(format!(
			"{} {}: {}",
			row.kind,
			row.id,
			match &found {
				Reconciliation::Applied => "applied".to_owned(),
				Reconciliation::NotApplied { detail } => format!("not applied ({detail})"),
			}
		)),
		&client(cx.context()),
	)
	.await?;

	if woke {
		let waker = services(cx.context())?.clone();
		cx.after_commit(async move { jobs::wake(&waker) });
	}

	jobs::summary(cx.tx(), &row).await
}

fn cloud_invite_summary(row: &crate::tables::CloudInvite) -> crate::operator::CloudInviteSummary {
	crate::operator::CloudInviteSummary {
		id: row.id.uuid(),
		prefix: row.prefix.clone(),
		email: row.email.clone(),
		note: row.note.clone(),
		max_uses: u32::try_from(row.max_uses).unwrap_or(u32::MAX),
		uses: u32::try_from(row.uses).unwrap_or(u32::MAX),
		expires_at: row.expires_at,
		revoked_at: row.revoked_at,
		issued_by: row.issued_by.uuid(),
		created_at: row.created_at,
		plan: row.plan.clone(),
		plan_days: row.plan_days.and_then(|days| u32::try_from(days).ok()),
	}
}

/// `note`, trimmed, when it has at most `max` characters and no control
/// characters.
///
/// # Errors
///
/// `Invalid` (`invalid_note`) otherwise.
pub(crate) fn check_note(note: &str, max: usize) -> rpc::Result<String> {
	let note = note.trim();

	if note.chars().count() > max || note.chars().any(char::is_control) {
		return Err(rpc::Error::invalid(format!(
			"invalid_note: a note has at most {max} characters and no control characters"
		)));
	}

	Ok(note.to_owned())
}

pub(crate) async fn issue_cloud_invite(
	cx: &rpc::ActionCx,
	email: Option<String>,
	note: String,
	max_uses: Option<u32>,
	expires_in_days: Option<u32>,
	plan: Option<String>,
	plan_days: Option<u32>,
) -> rpc::Result<crate::operator::IssuedCloudInvite> {
	cx.mutate(IssueCloudInvite {
		email,
		note,
		max_uses,
		expires_in_days,
		plan,
		plan_days,
	})
	.await
}

/// `issue_cloud_invite`'s writes. Never registered, so the invite code is
/// never stored as an RPC receipt.
#[derive(Clone, Serialize, Deserialize)]
struct IssueCloudInvite {
	email: Option<String>,
	note: String,
	max_uses: Option<u32>,
	expires_in_days: Option<u32>,
	plan: Option<String>,
	plan_days: Option<u32>,
}

impl rpc::Operation for IssueCloudInvite {
	type Context = rpc::MutationCx;
	type Output = crate::operator::IssuedCloudInvite;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "issue_cloud_invite";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<crate::operator::IssuedCloudInvite>> + Send {
		issue_invite(cx, self)
	}
}

async fn issue_invite(
	cx: &rpc::MutationCx,
	args: IssueCloudInvite,
) -> rpc::Result<crate::operator::IssuedCloudInvite> {
	let account = operator(cx.tx(), cx.context()).await?;

	let email = match args.email {
		Some(raw) => {
			let normalized = raw.trim().to_ascii_lowercase();
			leptoskit_db::Email::parse(&normalized)
				.map_err(|_| rpc::Error::invalid("invalid_email: that isn't an email address"))?;
			Some(normalized)
		}
		None => None,
	};

	let note = check_note(&args.note, crate::operator::MAX_INVITE_NOTE_LEN)?;

	let plan = match &args.plan {
		Some(plan) => Some(super::plans::catalogued(
			&services(cx.context())?.with_pricing(cx.tx()).await?,
			plan,
		)?),

		None if args.plan_days.is_some() => {
			return Err(rpc::Error::invalid(
				"invalid_days: a grant's length needs a plan to grant",
			));
		}

		None => None,
	};

	super::plans::check_days(args.plan_days)?;

	let max_uses = args.max_uses.unwrap_or(1);

	if !(1..=crate::operator::MAX_INVITE_USES).contains(&max_uses) {
		return Err(rpc::Error::invalid(format!(
			"invalid_max_uses: an invite is used from 1 to {} times",
			crate::billing::grouped(u64::from(crate::operator::MAX_INVITE_USES))
		)));
	}

	let now = leptoskit_db::now();

	let expires_at = match args.expires_in_days {
		Some(days) => {
			if !(1..=crate::operator::MAX_INVITE_DAYS).contains(&days) {
				return Err(rpc::Error::invalid(format!(
					"invalid_expiry: an invite lasts from 1 to {} days",
					crate::billing::grouped(u64::from(crate::operator::MAX_INVITE_DAYS))
				)));
			}

			Some(now + chrono::TimeDelta::days(i64::from(days)))
		}
		None => None,
	};

	let lookup = secret::random_hex(crate::operator::INVITE_LOOKUP_LEN / 2)
		.map_err(|_| rpc::Error::server("no randomness to make an invite code with"))?;
	let invite_secret = secret::random_hex(crate::operator::INVITE_SECRET_LEN / 2)
		.map_err(|_| rpc::Error::server("no randomness to make an invite code with"))?;
	let row = crate::tables::NewCloudInvite {
		prefix: lookup.clone(),
		code_hash: secret::hash(&invite_secret),
		email,
		note,
		max_uses: i64::from(max_uses),
		uses: 0,
		expires_at,
		revoked_at: None,
		issued_by: account,
		plan,
		plan_days: args.plan_days.map(i64::from),
	}
	.insert(cx.tx())
	.await?;

	let carries = match (&row.plan, row.plan_days) {
		(Some(plan), Some(days)) => format!(" with {plan} for {days} days"),
		(Some(plan), None) => format!(" with {plan} until revoked"),
		(None, _) => String::new(),
	};

	audit::record(
		cx.tx(),
		&Actor::Person(account),
		"cloud_invite.issue",
		None,
		None,
		Some(format!("{} (lki_{}){carries}", row.id, row.prefix)),
		&client(cx.context()),
	)
	.await?;

	Ok(crate::operator::IssuedCloudInvite {
		invite: cloud_invite_summary(&row),
		code: format!(
			"{}{lookup}_{invite_secret}",
			crate::operator::INVITE_CODE_PREFIX
		),
	})
}

pub(crate) async fn cloud_invites(
	cx: &rpc::QueryCx,
) -> rpc::Result<Vec<crate::operator::CloudInviteSummary>> {
	operator(cx.db(), cx.context()).await?;
	let rows = crate::tables::CloudInvite::query()
		.order_by(|row| row.created_at.desc())
		.all(cx.db())
		.await?;
	Ok(rows.iter().map(cloud_invite_summary).collect())
}

pub(crate) async fn revoke_cloud_invite(
	cx: &rpc::MutationCx,
	invite: Uuid,
) -> rpc::Result<crate::operator::CloudInviteSummary> {
	let account = operator(cx.tx(), cx.context()).await?;
	let id = Id::<crate::tables::CloudInvite>::from_uuid(invite);
	let mut row = crate::tables::CloudInvite::query()
		.filter(|row| row.id.eq(id) & row.revoked_at.is_null())
		.first(cx.tx())
		.await?
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"invite_not_found: there is no live cloud invite {invite}"
			))
		})?;
	row.revoked_at = Some(leptoskit_db::now());
	row.save(cx.tx()).await?;
	audit::record(
		cx.tx(),
		&Actor::Person(account),
		"cloud_invite.revoke",
		None,
		None,
		Some(format!("{} (lki_{})", row.id, row.prefix)),
		&client(cx.context()),
	)
	.await?;
	Ok(cloud_invite_summary(&row))
}

/// `payment_events.kind` recorded for confirmed Solana `TransferSubscription`
/// pulls.
const SOLANA_COLLECTION_EVENT_KIND: &str = "solana.collection";

/// Keep organization lookups below SQLite's bind-parameter limit.
const SOLANA_ORG_BATCH: usize = 500;

/// Whose Solana subscriptions to load.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum Collectible {
	/// Every organisation's.
	All,
	/// The organisation an operator named by its slug.
	Slug(String),
	/// The organisation a collection was quoted for, by ID. Once a quote is
	/// made nothing about its collection looks the slug up again, so a slug
	/// that changes hands never moves a payment to another organisation.
	Id(Uuid),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LoadCollectibleCandidates {
	organization: Collectible,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LoadedCollectibleCandidate {
	settled: Option<crate::operator::ReservedSolanaCollection>,
	previous_receipt: Option<Uuid>,
	organization_id: Uuid,
	organization_slug: String,
	plan_slug: String,
	subscriber: String,
	plan_pda: String,
	billing_period: String,
	overage_amount_minor: u64,
	spend_cap_minor: Option<u64>,
	last_pulled_at: Option<leptoskit_db::Timestamp>,
}

impl rpc::Operation for LoadCollectibleCandidates {
	type Context = rpc::QueryCx;
	type Output = Vec<LoadedCollectibleCandidate>;

	const KIND: rpc::Kind = rpc::Kind::Query;
	const NAME: &'static str = "solana_collectible_subscriptions";

	fn run(
		self,
		cx: &rpc::QueryCx,
	) -> impl Future<Output = rpc::Result<Vec<LoadedCollectibleCandidate>>> + Send {
		load_collectible_candidates(cx, self)
	}
}

async fn load_collectible_candidates(
	cx: &rpc::QueryCx,
	args: LoadCollectibleCandidates,
) -> rpc::Result<Vec<LoadedCollectibleCandidate>> {
	operator(cx.db(), cx.context()).await?;
	let services = &services(cx.context())?.with_pricing(cx.db()).await?;

	let filter_org = match &args.organization {
		Collectible::All => None,
		Collectible::Slug(slug) => {
			let org = Org::by_slug(cx.db(), slug.as_str()).await?.ok_or_else(|| {
				rpc::Error::not_found(format!(
					"organization_not_found: no organisation has the slug `{}`",
					super::shown(slug)
				))
			})?;
			Some(org)
		}
		Collectible::Id(id) => {
			let id = Id::<Organization>::from_uuid(*id);
			let org = Org::find(cx.db(), id).await?.ok_or_else(|| {
				rpc::Error::not_found("organization_not_found: no organisation has that id")
			})?;
			Some(org)
		}
	};

	if services.shipping().solana_payments.is_none() {
		return Ok(Vec::new());
	}

	let org_id = filter_org.as_ref().map(|org| org.id);
	let billing_accounts = crate::tables::BillingAccount::query()
		.filter(|row| {
			let eligible = row
				.provider
				.eq(crate::billing::BillingProvider::Solana.code())
				& row.solana.is_not_null()
				& (row
					.status
					.eq(crate::billing::SubscriptionStatus::Trialing.code())
					| row
						.status
						.eq(crate::billing::SubscriptionStatus::Active.code())
					| row
						.status
						.eq(crate::billing::SubscriptionStatus::PastDue.code()));
			match org_id {
				Some(id) => eligible & row.organization_id.eq(id),
				None => eligible,
			}
		})
		.order_by(|row| row.id.asc())
		.all(cx.db())
		.await?;

	if billing_accounts.is_empty() {
		return Ok(Vec::new());
	}

	let orgs = load_candidate_orgs(cx.db(), filter_org, &billing_accounts).await?;
	let configured_mint = services
		.shipping()
		.solana_payments
		.as_ref()
		.map(|config| config.mint.to_string());
	let mut eligible = Vec::with_capacity(billing_accounts.len());

	for account in &billing_accounts {
		let Some(solana) = account.solana.as_ref().map(|row| &row.0) else {
			continue;
		};

		if configured_mint
			.as_deref()
			.is_some_and(|mint| solana.mint != mint)
		{
			continue;
		}
		let Some(org) = orgs.get(&account.organization_id) else {
			continue;
		};
		// The subscription pays for the plan it was started on, whatever a
		// grant gives the organisation meanwhile.
		let Some(plan_slug) = account.subscribed_plan.as_deref() else {
			continue;
		};
		eligible.push((org, account, solana, plan_slug));
	}

	if eligible.is_empty() {
		return Ok(Vec::new());
	}

	let billing_period = super::metering::period(leptoskit_db::now());
	let overage_inputs: Vec<(&Org, &crate::tables::BillingAccount)> = eligible
		.iter()
		.map(|&(org, account, _, _)| (org, account))
		.collect();
	let overages = super::billing::pending_solana_overages(
		cx.db(),
		services.shipping(),
		&overage_inputs,
		&billing_period,
	)
	.await?;
	let org_ids: Vec<Id<Organization>> = eligible.iter().map(|&(org, _, _, _)| org.id).collect();
	let last_receipts = latest_solana_receipts(cx.db(), &org_ids).await?;
	let mut out = Vec::with_capacity(eligible.len());

	for (org, _, solana, plan_slug) in eligible {
		let (overage_amount_minor, spend_cap_minor) =
			overages.get(&org.id).copied().unwrap_or((0, None));
		let last_receipt = last_receipts.get(&org.id);

		out.push(LoadedCollectibleCandidate {
			settled: last_receipt
				.and_then(|r| r.collection_terms.as_ref())
				.map(|j| j.0.clone()),
			previous_receipt: last_receipt.map(|row| row.id.uuid()),
			organization_id: org.id.uuid(),
			organization_slug: org.slug.clone(),
			plan_slug: plan_slug.to_owned(),
			subscriber: solana.subscriber.clone(),
			plan_pda: solana.plan_pda.clone(),
			billing_period: billing_period.clone(),
			overage_amount_minor,
			spend_cap_minor,
			last_pulled_at: last_receipt.map(|row| row.created_at),
		});
	}

	Ok(out)
}

async fn load_candidate_orgs(
	db: &impl super::organizations::Directory,
	filter_org: Option<Org>,
	billing_accounts: &[crate::tables::BillingAccount],
) -> leptoskit_db::Result<HashMap<Id<Organization>, Org>> {
	if let Some(org) = filter_org {
		return Ok(HashMap::from([(org.id, org)]));
	}

	let mut organizations = HashMap::with_capacity(billing_accounts.len());

	for batch in billing_accounts.chunks(SOLANA_ORG_BATCH) {
		let ids: Vec<_> = batch.iter().map(|row| row.organization_id).collect();
		let rows = Org::all_of(db, ids).await?;
		organizations.extend(rows.into_iter().map(|org| (org.id, org)));
	}

	Ok(organizations)
}

/// The most recent Solana collection receipt for each organisation in
/// `organizations`, read together in batches.
async fn latest_solana_receipts(
	db: &impl leptoskit_db::Read,
	organizations: &[Id<Organization>],
) -> leptoskit_db::Result<HashMap<Id<Organization>, crate::tables::PaymentEvent>> {
	if organizations.is_empty() {
		return Ok(HashMap::new());
	}

	let mut ids = organizations.to_vec();
	ids.sort_unstable();
	ids.dedup();
	let mut latest: HashMap<Id<Organization>, crate::tables::PaymentEvent> =
		HashMap::with_capacity(ids.len());

	for batch in ids.chunks(SOLANA_ORG_BATCH) {
		for row in crate::tables::PaymentEvent::query()
			.filter(|row| {
				row.organization_id.in_list(batch.to_vec())
					& row.kind.eq(SOLANA_COLLECTION_EVENT_KIND)
			})
			.order_by(|row| row.created_at.desc())
			.all(db)
			.await?
		{
			if let Some(org_id) = row.organization_id {
				latest.entry(org_id).or_insert(row);
			}
		}
	}

	Ok(latest)
}

pub(crate) async fn solana_collectible_subscriptions(
	cx: &rpc::ActionCx,
	organization: Collectible,
) -> rpc::Result<Vec<crate::operator::CollectibleSolanaSubscription>> {
	let services = services(cx.context())?;
	let services = &services.with_pricing(services.db()).await?;
	let loaded = cx.query(LoadCollectibleCandidates { organization }).await?;

	if loaded.is_empty() {
		return Ok(Vec::new());
	}

	let Some(config) = &services.shipping().solana_payments else {
		return Ok(Vec::new());
	};

	let Some(catalogue) = &services.shipping().catalogue else {
		return Ok(Vec::new());
	};
	let Some(rate) = &config.collection_rate else {
		return Ok(Vec::new());
	};

	if &rate.currency != catalogue.currency() || rate.mint != config.mint {
		return Ok(Vec::new());
	}

	let mut candidates = Vec::with_capacity(loaded.len());

	for row in loaded {
		let Some(monthly_minor) = catalogue
			.plan(&row.plan_slug)
			.and_then(|plan| plan.monthly)
			.filter(|amount| *amount > 0)
		else {
			continue;
		};
		let (Ok(subscriber), Ok(plan_pda)) = (
			crate::solana::SolanaAddress::parse(&row.subscriber),
			crate::solana::SolanaAddress::parse(&row.plan_pda),
		) else {
			continue;
		};

		candidates.push(super::solana_payments::SolanaCollectibleCandidate {
			settled: row.settled,
			currency: rate.currency.as_str().to_owned(),
			monthly_minor,
			previous_receipt: row.previous_receipt,
			organization_id: row.organization_id,
			organization_slug: row.organization_slug,
			plan_slug: row.plan_slug,
			subscriber,
			plan_pda,
			billing_period: row.billing_period,
			overage_amount_minor: row.overage_amount_minor,
			spend_cap_minor: row.spend_cap_minor,
			last_pulled_at: row.last_pulled_at,
		});
	}

	super::solana_payments::inspect_collectible_subscriptions(
		config,
		&candidates,
		leptoskit_db::now(),
	)
	.await
	.map_err(super::subscriptions::map_solana_error)
}

pub(crate) async fn reserve_collection(
	cx: &rpc::ActionCx,
	organization: Uuid,
	attempt: crate::operator::SolanaCollectionAttempt,
	quote_fingerprint: String,
) -> rpc::Result<()> {
	let services = services(cx.context())?;
	operator(services.db(), cx.context()).await?;
	let rows = solana_collectible_subscriptions(cx, Collectible::Id(organization)).await?;
	let quote = rows
		.first()
		.ok_or_else(|| rpc::Error::conflict("nothing_collectible"))?;
	let previous_receipt = quote.previous_receipt;

	if quote.organization_id != organization
		|| quote
			.fingerprint()
			.map_err(|_| rpc::Error::server("cannot serialize quote"))?
			!= quote_fingerprint
		|| quote.billing_period != attempt.billing_period
		|| attempt.amount_atomic == 0
		|| quote.allocate(attempt.amount_atomic) != (attempt.amount_atomic, attempt.overage_minor)
		|| leptoskit_db::base58::decode_exact::<32>(&attempt.blockhash).is_none()
	{
		return Err(rpc::Error::conflict("stale_collection_quote"));
	}
	super::subscriptions::validate_tx_signature(Some(attempt.tx_signature.clone()))?;
	let config = services
		.shipping()
		.solana_payments
		.as_ref()
		.ok_or_else(|| rpc::Error::conflict("payments_unavailable"))?;
	let rpc_error = |e| {
		super::subscriptions::map_solana_error(super::solana_payments::SolanaBillingError::Rpc(e))
	};
	let (valid, slot) = config
		.rpc
		.finalized_blockhash(&attempt.blockhash, 0)
		.await
		.map_err(rpc_error)?;

	if !valid {
		return Err(rpc::Error::conflict("collection_blockhash_expired"));
	}

	if config
		.rpc
		.get_finalized_transaction(&attempt.tx_signature)
		.await
		.map_err(rpc_error)?
		.is_some()
	{
		return Err(rpc::Error::conflict("collection_already_finalized"));
	}
	let observed_slot =
		i64::try_from(slot).map_err(|_| rpc::Error::invalid("invalid Solana slot"))?;
	let org_id = Id::<Organization>::from_uuid(quote.organization_id);
	let reserved = crate::operator::ReservedSolanaCollection {
		intent: attempt,
		quote: Box::new(quote.clone()),
	};
	jobs::serializable(services.db(), move |tx| {
		let reserved = reserved.clone();
		Box::pin(async move {
			let last = crate::tables::PaymentEvent::query()
				.filter(|row| {
					row.organization_id.eq(Some(org_id)) & row.kind.eq(SOLANA_COLLECTION_EVENT_KIND)
				})
				.order_by(|row| row.created_at.desc())
				.first(tx)
				.await?;
			if last.map(|r| r.id.uuid()) != previous_receipt {
				return Err(rpc::Error::conflict("stale_collection_quote"));
			}

			// No overage is charged for a month in which the organisation
			// held a grant at any moment. One put since the quote was made,
			// while the chain was being asked above (the delegation lapsed,
			// a sync recorded it, and an operator granted a plan), makes the
			// quote's overage wrong, so it is stale.
			let period = &reserved.intent.billing_period;
			if reserved.intent.overage_minor > 0
				&& super::plans::held_grant(tx, &[org_id], period)
					.await?
					.contains(&org_id)
			{
				return Err(rpc::Error::conflict("stale_collection_quote"));
			}
			if let Some(existing) = crate::tables::CollectionAttempt::query()
				.filter(|row| row.organization_id.eq(org_id))
				.first(tx)
				.await?
			{
				return if existing.attempt.0.intent == reserved.intent {
					Ok(())
				} else {
					Err(rpc::Error::conflict(format!(
						"collection_in_flight: {}",
						existing.attempt.0.intent.tx_signature
					)))
				};
			}
			crate::tables::NewCollectionAttempt {
				organization_id: org_id,
				attempt: Json(reserved),
				observed_slot,
			}
			.insert(tx)
			.await?;
			Ok(())
		})
	})
	.await
}

fn reservation_rpc(
	config: Option<&super::SolanaPaymentsConfig>,
	quote: &crate::operator::CollectibleSolanaSubscription,
) -> rpc::Result<super::SharedSolanaRpc> {
	if let Some(config) =
		config.filter(|c| c.cluster == quote.cluster && c.rpc_url_public == quote.rpc_url)
	{
		return Ok(config.rpc.clone());
	}
	// Only the server-configured, sanitized endpoint is persisted in the quote.
	let transport = super::HttpSolanaRpc::new(&quote.rpc_url)
		.map_err(|_| rpc::Error::conflict("reserved_cluster_unavailable"))?;
	Ok(std::sync::Arc::new(transport))
}

/// Check pending signatures even when the chain already shows no remaining
/// allowance. A successful transfer may have landed after its CLI disconnected.
pub(crate) async fn reconcile_collections(
	cx: &rpc::ActionCx,
	organization: Option<String>,
) -> rpc::Result<()> {
	let services = services(cx.context())?;
	let db = services.db();
	operator(db, cx.context()).await?;
	let config = services.shipping().solana_payments.as_ref();
	let mut query = crate::tables::CollectionAttempt::query();

	if let Some(slug) = organization {
		let org = Organization::query()
			.filter(|r| r.slug.eq(slug.as_str()))
			.first(db)
			.await?
			.ok_or_else(|| {
				rpc::Error::not_found(format!(
					"organization_not_found: no organisation has the slug `{}`",
					super::shown(&slug)
				))
			})?;
		query = query.filter(|r| r.organization_id.eq(org.id));
	}

	let attempts = query.order_by(|r| r.created_at.asc()).all(db).await?;

	for row in attempts {
		let attempt = &row.attempt.0.intent;
		let rpc = reservation_rpc(config, &row.attempt.0.quote)?;
		let slot = u64::try_from(row.observed_slot)
			.map_err(|_| rpc::Error::server("invalid stored Solana slot"))?;
		let rpc_error = |e| {
			super::subscriptions::map_solana_error(super::solana_payments::SolanaBillingError::Rpc(
				e,
			))
		};
		// Check expiry first. Only a later finalized bank can prove the signed
		// transfer can no longer land. Keep the reservation on RPC errors or
		// if historical coverage no longer includes its creation.
		let (valid, checked_slot) = rpc
			.finalized_blockhash(&attempt.blockhash, slot)
			.await
			.map_err(rpc_error)?;

		match rpc
			.get_finalized_transaction(&attempt.tx_signature)
			.await
			.map_err(rpc_error)?
		{
			Some(transaction) if transaction.meta.err.is_null() => {
				record_solana_collection(
					cx,
					row.organization_id.uuid(),
					attempt.billing_period.clone(),
					attempt.tx_signature.clone(),
					attempt.amount_atomic,
					attempt.overage_minor,
				)
				.await?;
			}

			None if valid
				|| !rpc
					.signature_absent_since(&attempt.tx_signature, slot, checked_slot)
					.await
					.map_err(rpc_error)? => {}
			_ => {
				row.destroy(db).await?;
			}
		}
	}

	Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RecordSolanaCollectionTx {
	verified_mint: String,
	verified_delegation: String,
	verified_subscriber: String,
	verified_plan: String,
	/// The organisation the collection was reserved for, by ID.
	organization: Uuid,
	billing_period: String,
	tx_signature: String,
	amount_atomic: u64,
	overage_amount_minor: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RecordSolanaCollectionOutcome {
	receipt: crate::operator::RecordedSolanaCollection,
	subscriber: Option<String>,
	plan_pda: Option<String>,
}

impl rpc::Operation for RecordSolanaCollectionTx {
	type Context = rpc::MutationCx;
	type Output = RecordSolanaCollectionOutcome;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "record_solana_collection";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<RecordSolanaCollectionOutcome>> + Send {
		record_solana_collection_tx(cx, self)
	}
}

async fn increment_collected_overage(
	tx: &leptoskit_db::Tx,
	org_id: Id<Organization>,
	period: &str,
	delta: u64,
) -> rpc::Result<()> {
	use leptoskit_db::Connection as _;
	use leptoskit_db::Dialect;
	use leptoskit_db::Statement;
	use leptoskit_db::Value;

	let placeholders = match tx.dialect() {
		Dialect::Postgres => "$1,$2,$3,$4,$5,$6,$6",
		Dialect::Sqlite => "?1,?2,?3,?4,?5,?6,?6",
	};

	tx.execute(Statement {
		sql: format!(
			"INSERT INTO meter_exports \
			 (id,organization_id,period,meter,exported_quantity,created_at,updated_at) VALUES \
			 ({placeholders}) ON CONFLICT (organization_id,period,meter) DO UPDATE SET \
			 exported_quantity = meter_exports.exported_quantity + excluded.exported_quantity, \
			 updated_at = excluded.updated_at"
		),
		args: vec![
			Value::Uuid(Uuid::now_v7()),
			Value::Uuid(org_id.uuid()),
			Value::Text(period.to_owned()),
			Value::Text(super::billing::SOLANA_OVERAGE_METER.into()),
			Value::Int(
				i64::try_from(delta)
					.map_err(|_| rpc::Error::invalid("metered amount exceeds ledger range"))?,
			),
			Value::Timestamp(leptoskit_db::now()),
		],
	})
	.await?;
	Ok(())
}

async fn settle_new_collection_event(
	tx: &leptoskit_db::Tx,
	org_id: Id<Organization>,
	event_key: String,
	args: &RecordSolanaCollectionTx,
) -> rpc::Result<leptoskit_db::Timestamp> {
	i64::try_from(args.amount_atomic).map_err(|_| {
		rpc::Error::invalid("invalid_amount: transfer quantity exceeds ledger range")
	})?;
	i64::try_from(args.overage_amount_minor)
		.map_err(|_| rpc::Error::invalid("invalid_amount: metered amount exceeds ledger range"))?;
	let pending = crate::tables::CollectionAttempt::query()
		.filter(|r| r.organization_id.eq(org_id))
		.first(tx)
		.await?
		.ok_or_else(|| rpc::Error::conflict("collection_not_reserved"))?;
	let intent = &pending.attempt.0.intent;

	if intent.tx_signature != args.tx_signature
		|| intent.amount_atomic != args.amount_atomic
		|| intent.overage_minor != args.overage_amount_minor
		|| intent.billing_period != args.billing_period
	{
		return Err(rpc::Error::conflict("collection_allocation_changed"));
	}
	let inserted = match (crate::tables::NewPaymentEvent {
		event: event_key,
		kind: SOLANA_COLLECTION_EVENT_KIND.into(),
		organization_id: Some(org_id),
		collection_terms: Some(pending.attempt.clone()),
	})
	.insert(tx)
	.await
	{
		Ok(row) => row,
		Err(leptoskit_db::DbError::Conflict { .. }) => {
			return Err(rpc::Error::conflict(
				"collection_already_recorded: signature has a different allocation",
			));
		}

		Err(err) => return Err(err.into()),
	};

	pending.destroy(tx).await?;

	if args.overage_amount_minor > 0 {
		increment_collected_overage(tx, org_id, &args.billing_period, args.overage_amount_minor)
			.await?;
	}

	Ok(inserted.created_at)
}

async fn record_solana_collection_tx(
	cx: &rpc::MutationCx,
	args: RecordSolanaCollectionTx,
) -> rpc::Result<RecordSolanaCollectionOutcome> {
	let account = operator(cx.tx(), cx.context()).await?;

	if !super::metering::is_period(&args.billing_period) {
		return Err(rpc::Error::invalid(format!(
			"invalid_period: `{}` isn't a month; write one as `2026-11`",
			super::shown(&args.billing_period)
		)));
	}

	let tx_signature = super::subscriptions::validate_tx_signature(Some(
		args.tx_signature.clone(),
	))?
	.ok_or_else(|| {
		rpc::Error::invalid(
			"invalid_tx_signature: transaction signature must be a valid base58 64-byte signature",
		)
	})?;

	if args.amount_atomic == 0 {
		return Err(rpc::Error::invalid(
			"invalid_amount: expected a positive transfer",
		));
	}

	let org_id = Id::<Organization>::from_uuid(args.organization);
	let org = Org::find(cx.tx(), org_id).await?.ok_or_else(|| {
		rpc::Error::not_found("organization_not_found: no organisation has that id")
	})?;
	// Serialize allocations against this billing account before comparing
	// outstanding usage. On SQLite the mutation already owns the write
	// transaction.
	use leptoskit_db::Dialect;
	use leptoskit_db::Read as _;
	use leptoskit_db::Statement;
	use leptoskit_db::Value;
	let tx = cx.tx();

	if tx.dialect() == Dialect::Postgres {
		tx.fetch(Statement {
			sql: "SELECT id FROM billing_accounts WHERE organization_id = $1 FOR UPDATE".into(),
			args: vec![Value::Uuid(org_id.uuid())],
		})
		.await?;
	}

	let mut billing_account = crate::tables::BillingAccount::query()
		.filter(|row| row.organization_id.eq(org_id))
		.first(tx)
		.await?
		.filter(|row| {
			row.provider.as_deref() == Some(crate::billing::BillingProvider::Solana.code())
				&& super::subscriptions::solana_delegation_pda(row)
					== Some(args.verified_delegation.as_str())
				&& row.solana.as_ref().is_some_and(|solana| {
					solana.0.subscriber == args.verified_subscriber
						&& solana.0.plan_pda == args.verified_plan
						&& solana.0.mint == args.verified_mint
				})
		});
	let event_key = format!("solana_collect:{}", args.tx_signature);
	let (recorded, collected_at) = if let Some(event) = crate::tables::PaymentEvent::query()
		.filter(|row| row.event.eq(event_key.as_str()))
		.first(tx)
		.await?
	{
		let matches_allocation = event.organization_id == Some(org_id)
			&& event.collection_terms.as_ref().is_some_and(|terms| {
				let intent = &terms.0.intent;
				intent.billing_period == args.billing_period
					&& intent.amount_atomic == args.amount_atomic
					&& intent.overage_minor == args.overage_amount_minor
			});

		if !matches_allocation {
			return Err(rpc::Error::conflict(
				"collection_already_recorded: signature has a different allocation",
			));
		}

		(false, event.created_at)
	} else {
		let collected_at = settle_new_collection_event(tx, org_id, event_key, &args).await?;

		if let Some(account) = billing_account.as_mut()
			&& let Some(solana) = account.solana.as_mut()
		{
			solana.0.tx_signature = Some(tx_signature.clone());
			account.save(tx).await?;
		}
		audit::record(
			tx,
			&Actor::Person(account),
			"billing.solana_collect",
			Some(org_id),
			None,
			Some(format!(
				"{} {} atomic (metered {} minor) {tx_signature}",
				args.billing_period, args.amount_atomic, args.overage_amount_minor
			)),
			&client(cx.context()),
		)
		.await?;
		(true, collected_at)
	};

	let (subscriber, plan_pda) = billing_account
		.and_then(|a| a.solana)
		.map_or((None, None), |s| (Some(s.0.subscriber), Some(s.0.plan_pda)));
	Ok(RecordSolanaCollectionOutcome {
		receipt: crate::operator::RecordedSolanaCollection {
			organization_id: org_id.uuid(),
			organization_slug: org.slug,
			billing_period: args.billing_period,
			tx_signature,
			amount_atomic: args.amount_atomic,
			overage_amount_minor: args.overage_amount_minor,
			recorded,
			collected_at,
			synced: false,
		},
		subscriber,
		plan_pda,
	})
}

pub(crate) async fn record_solana_collection(
	cx: &rpc::ActionCx,
	organization: Uuid,
	billing_period: String,
	tx_signature: String,
	amount_atomic: u64,
	overage_amount_minor: u64,
) -> rpc::Result<crate::operator::RecordedSolanaCollection> {
	let services = services(cx.context())?;
	operator(services.db(), cx.context()).await?;
	let invalid = || rpc::Error::invalid("invalid_collection: invalid subscription address");
	let signature =
		super::subscriptions::validate_tx_signature(Some(tx_signature))?.ok_or_else(invalid)?;
	let org_id = Id::<Organization>::from_uuid(organization);
	let org = Org::find(services.db(), org_id).await?.ok_or_else(|| {
		rpc::Error::not_found("organization_not_found: no organisation has that id")
	})?;
	let pending = crate::tables::CollectionAttempt::query()
		.filter(|r| r.organization_id.eq(org.id))
		.first(services.db())
		.await?;
	let event_key = format!("solana_collect:{signature}");

	if let Some(event) = crate::tables::PaymentEvent::query()
		.filter(|r| r.event.eq(event_key.as_str()))
		.first(services.db())
		.await?
	{
		if event.organization_id != Some(org.id) {
			return Err(rpc::Error::conflict("collection_already_recorded"));
		}

		let matches_allocation = event.collection_terms.as_ref().is_some_and(|terms| {
			let intent = &terms.0.intent;
			intent.billing_period == billing_period
				&& intent.amount_atomic == amount_atomic
				&& intent.overage_minor == overage_amount_minor
		});

		if !matches_allocation {
			return Err(rpc::Error::conflict(
				"collection_already_recorded: signature has a different allocation",
			));
		}
		return Ok(crate::operator::RecordedSolanaCollection {
			organization_id: org.id.uuid(),
			organization_slug: org.slug,
			billing_period,
			tx_signature: signature,
			amount_atomic,
			overage_amount_minor,
			recorded: false,
			collected_at: event.created_at,
			synced: false,
		});
	}
	let pending = pending.ok_or_else(|| rpc::Error::conflict("collection_not_reserved"))?;
	let reserved = &pending.attempt.0;

	if reserved.intent.tx_signature != signature
		|| reserved.intent.billing_period != billing_period
		|| reserved.intent.amount_atomic != amount_atomic
		|| reserved.intent.overage_minor != overage_amount_minor
	{
		return Err(rpc::Error::conflict("collection_allocation_changed"));
	}
	let transport = reservation_rpc(
		services.shipping().solana_payments.as_ref(),
		&reserved.quote,
	)?;
	let observed_slot = u64::try_from(pending.observed_slot)
		.map_err(|_| rpc::Error::server("invalid stored Solana slot"))?;
	super::solana_payments::verify_collection(&transport, reserved, observed_slot).await?;
	let tx_signature = signature;
	let mut outcome = Box::pin(cx.mutate(RecordSolanaCollectionTx {
		verified_mint: reserved.quote.mint.clone(),
		verified_delegation: reserved.quote.delegation_pda.clone(),
		verified_subscriber: reserved.quote.subscriber.clone(),
		verified_plan: reserved.quote.plan_pda.clone(),
		organization,
		billing_period,
		tx_signature,
		amount_atomic,
		overage_amount_minor,
	}))
	.await?;

	if let Some(config) = &services.shipping().solana_payments
		&& config.cluster == reserved.quote.cluster
		&& config.mint.to_string() == reserved.quote.mint
		&& config.program_id.to_string() == reserved.quote.program_id
		&& config
			.plan_spec(&reserved.quote.plan_slug)
			.is_some_and(|spec| spec.plan_pda.to_string() == reserved.quote.plan_pda)
		&& let (Some(sub_text), Some(plan_text)) =
			(outcome.subscriber.as_deref(), outcome.plan_pda.as_deref())
		&& let (Ok(subscriber), Ok(plan_pda)) = (
			crate::solana::SolanaAddress::parse(sub_text),
			crate::solana::SolanaAddress::parse(plan_text),
		) {
		match super::solana_payments::sync_subscriptions_batch(
			config,
			&[(outcome.receipt.organization_id, subscriber, plan_pda)],
			leptoskit_db::now(),
		)
		.await
		{
			Ok(items) => {
				let services = &services.with_pricing(services.db()).await?;
				let mut woke = false;
				for item in items {
					if super::subscriptions::apply_synced_solana(services, config, item).await? {
						woke = true;
					}
				}
				if woke {
					jobs::wake(services);
				}

				outcome.receipt.synced = true;
			}
			Err(error) => {
				eprintln!(
					"leptoskit-cloud: post-collection Solana sync skipped for {}: {error}",
					outcome.receipt.organization_slug
				);
			}
		}
	}

	Ok(outcome.receipt)
}

#[cfg(test)]
mod tests {
	use chrono::TimeDelta;

	use super::*;
	use crate::tables::NewPaymentEvent;
	use crate::tables::PaymentEvent;

	#[tokio::test]
	async fn latest_solana_receipts_handles_empty_and_picks_newest_per_org() {
		let db = leptoskit_db::testing::sqlite_migrated(crate::MIGRATIONS).await;
		let system = db.system("test: latest solana receipts");

		let empty = latest_solana_receipts(&system, &[]).await.expect("empty");
		assert!(empty.is_empty());

		let first_org: Id<Organization> = Id::new();
		let second_org: Id<Organization> = Id::new();
		let missing_org: Id<Organization> = Id::new();
		let now = leptoskit_db::now();

		let older = NewPaymentEvent {
			event: "solana:old".to_owned(),
			kind: SOLANA_COLLECTION_EVENT_KIND.to_owned(),
			organization_id: Some(first_org),
			collection_terms: None,
		}
		.insert(&system)
		.await
		.expect("insert older");
		PaymentEvent::update()
			.filter(|row| row.id.eq(older.id))
			.set(|row| row.created_at, now - TimeDelta::hours(2))
			.run(&system)
			.await
			.expect("backdate older");

		let newer = NewPaymentEvent {
			event: "solana:new".to_owned(),
			kind: SOLANA_COLLECTION_EVENT_KIND.to_owned(),
			organization_id: Some(first_org),
			collection_terms: None,
		}
		.insert(&system)
		.await
		.expect("insert newer");
		PaymentEvent::update()
			.filter(|row| row.id.eq(newer.id))
			.set(|row| row.created_at, now - TimeDelta::hours(1))
			.run(&system)
			.await
			.expect("backdate newer");

		// A newer event of a different kind must not shadow the Solana receipt.
		NewPaymentEvent {
			event: "stripe:other".to_owned(),
			kind: "invoice.paid".to_owned(),
			organization_id: Some(first_org),
			collection_terms: None,
		}
		.insert(&system)
		.await
		.expect("insert non-solana");

		let second_receipt = NewPaymentEvent {
			event: "solana:second".to_owned(),
			kind: SOLANA_COLLECTION_EVENT_KIND.to_owned(),
			organization_id: Some(second_org),
			collection_terms: None,
		}
		.insert(&system)
		.await
		.expect("insert second");

		// Unattributed event must be ignored.
		NewPaymentEvent {
			event: "solana:none".to_owned(),
			kind: SOLANA_COLLECTION_EVENT_KIND.to_owned(),
			organization_id: None,
			collection_terms: None,
		}
		.insert(&system)
		.await
		.expect("insert none");

		let receipts =
			latest_solana_receipts(&system, &[first_org, first_org, second_org, missing_org])
				.await
				.expect("batched receipts");

		assert_eq!(receipts.len(), 2);
		assert_eq!(receipts.get(&first_org).map(|row| row.id), Some(newer.id));
		assert_eq!(
			receipts.get(&second_org).map(|row| row.id),
			Some(second_receipt.id)
		);
		assert!(!receipts.contains_key(&missing_org));
	}
}
