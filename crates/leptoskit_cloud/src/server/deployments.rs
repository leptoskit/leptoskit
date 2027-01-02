//! The bodies of [`crate::deployments`]'s operations, and what a job's
//! outcome does to its deployment.
//!
//! Every state change goes through [`Changing`](super::lifecycle::Changing),
//! in the transaction that decided it: `deploy`, `cancel_deployment`, and
//! `rollback` here; a worker's `claim` and `finish`; an operator's
//! `reconcile` and `revoke_worker`; and the sweeper.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use leptoskit_auth::Organization;
use leptoskit_cloud_runtime::DatabaseAccess;
use leptoskit_cloud_runtime::EnvironmentRef;
use leptoskit_cloud_runtime::NamedRef;
use leptoskit_cloud_runtime::ProcessKind;
use leptoskit_config::cloud::ResolvedCloud;
use leptoskit_config::cloud::ResolvedEnvironment;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_db::Max;
use leptoskit_db::Tx;
use leptoskit_rpc as rpc;
use sha2::Digest as _;
use uuid::Uuid;

use super::Shipping;
use super::audit;
use super::audit::Actor;
use super::authorize;
use super::delta;
use super::identity::Caller;
use super::identity::client;
use super::jobs;
use super::jobs::Queue;
use super::jobs::StoredInput;
use super::lifecycle;
use super::lifecycle::Changing;
use super::organizations::Org;
use super::primary_email;
use super::projects::environment;
use super::services;
use super::storage::archive_key;
use crate::access::Permission;
use crate::account::Via;
use crate::archive::Digest;
use crate::deployment::Blocker;
use crate::deployment::DeploymentState;
use crate::deployment::Source;
use crate::deployment::Stage;
use crate::deployments::CostEstimate;
use crate::deployments::CostLine;
use crate::deployments::DeployConfig;
use crate::deployments::DeploymentEvent;
use crate::deployments::DeploymentSheet;
use crate::deployments::DeploymentSummary;
use crate::deployments::EventKind;
use crate::deployments::InFlightDeployment;
use crate::deployments::Line;
use crate::deployments::LineKind;
use crate::deployments::MAX_DEPLOYMENTS_PAGE;
use crate::deployments::PreviewCost;
use crate::deployments::ReleasePreview;
use crate::deployments::SignedBy;
use crate::deployments::Signer;
use crate::deployments::Stamp;
use crate::deployments::check_host;
use crate::operator::ClusterFacts;
use crate::operator::JobState;
use crate::pricing::Assumptions;
use crate::pricing::EstimateInput;
use crate::projects::EnvironmentKind;
use crate::release;
use crate::release::APP;
use crate::release::DATABASE_URL;
use crate::release::Plan;
use crate::release::PlannedProcess;
use crate::release::SpecTarget;
use crate::slug::Slug;
use crate::tables::Cluster;
use crate::tables::Deployment;
use crate::tables::Environment;
use crate::tables::EventRecord;
use crate::tables::Job;
use crate::tables::NewDeployment;
use crate::tables::NewPlacement;
use crate::tables::Placement;
use crate::tables::Project;
use crate::tables::SourceArchive;
use crate::workers::BUILD_ATTEMPTS;
use crate::workers::BuildOutcome;
use crate::workers::BuildServerOutput;
use crate::workers::BuiltImage;
use crate::workers::DeploymentRef;
use crate::workers::DestroyEnvironmentInput;
use crate::workers::JobKind;
use crate::workers::MigrationFingerprint;
use crate::workers::MigrationStep;
use crate::workers::ReleaseInput;
use crate::workers::ReleaseOutcome;
use crate::workers::RuntimeValue;
use crate::workers::WebAssets;

/// How many deployments `deployments` lists unless asked.
const DEFAULT_PAGE: u32 = 20;

/// The longest reason a line keeps.
const MAX_DETAIL_LEN: usize = 500;

/// The toolchain builds use until a project can choose one.
const TOOLCHAIN: &str = "stable";

fn number(value: i64) -> u64 {
	u64::try_from(value).unwrap_or_default()
}

/// `text` cut to [`MAX_DETAIL_LEN`] bytes at a character boundary, with
/// what a log line would have redacted replaced: a worker's reason may
/// quote an address with a password in it.
fn detail(text: &str) -> String {
	let text = super::logs::scrub(text.trim());
	let text = text.as_str();

	if text.len() <= MAX_DETAIL_LEN {
		return text.to_owned();
	}

	let mut end = MAX_DETAIL_LEN;

	while !text.is_char_boundary(end) {
		end -= 1;
	}

	format!("{}…", &text[..end])
}

/// A digest as people read it: its first twelve hex digits.
fn short(digest: &str) -> String {
	let hex = digest.strip_prefix("sha256:").unwrap_or(digest);
	format!("sha256:{}", &hex[..hex.len().min(12)])
}

fn short_image(image: &BuiltImage) -> String {
	format!("{}@{}", image.repository, short(image.digest.as_str()))
}

/// `size` bytes as people read them.
fn bytes(size: i64) -> String {
	let size = number(size);

	if size < 1024 {
		return format!("{size} bytes");
	}

	let (unit, scale) = if size < 1024 * 1024 {
		("KiB", 1024)
	} else {
		("MiB", 1024 * 1024)
	};

	let tenths = size * 10 / scale;
	format!("{}.{} {unit}", tenths / 10, tenths % 10)
}

/// The deployment `number` of `environment`, or `NotFound`.
pub(crate) async fn by_number(
	db: &impl leptoskit_db::Read,
	environment: &Environment,
	number: u64,
) -> rpc::Result<Deployment> {
	let not_found = || {
		rpc::Error::not_found(format!(
			"deployment_not_found: `{}` has no deployment #{number}",
			environment.name
		))
	};
	let wanted = i64::try_from(number).map_err(|_| not_found())?;
	let environment_id = environment.id;
	Deployment::query()
		.filter(|row| row.environment_id.eq(environment_id) & row.number.eq(wanted))
		.first(db)
		.await?
		.ok_or_else(not_found)
}

fn summary(row: &Deployment, project: &str, environment: &str) -> DeploymentSummary {
	DeploymentSummary {
		id: row.id.uuid(),
		project: project.to_owned(),
		environment: environment.to_owned(),
		number: number(row.number),
		state: row.state.0,
		source: row.source.0.clone(),
		rollback_of: row.rollback_of.map(number),
		signer: row.signer.0.clone(),
		unknown: row.unknown,
		created_at: row.created_at,
		updated_at: row.updated_at,
	}
}

/// `Conflict` (`deployment_in_flight`) while the cloud still carries out an
/// earlier change to `environment` (a release, a stop or a wake, a backup or
/// a restore) that isn't a deployment [`refuse_in_flight`] can name.
pub(crate) fn still_busy(environment: &Environment) -> rpc::Error {
	rpc::Error::conflict(format!(
		"deployment_in_flight: the cloud is still applying an earlier change to `{}` (a release, \
		 a backup or a restore), which takes a minute or two; try again then",
		environment.name
	))
}

/// `Conflict` (`deployment_in_flight`) while a deployment of `environment`
/// is queued, building, migrating, or rolling out, naming it.
pub(crate) async fn refuse_in_flight(
	db: &impl leptoskit_db::Read,
	environment: &Environment,
) -> rpc::Result<()> {
	let environment_id = environment.id;

	if let Some(row) = Deployment::query()
		.filter(|row| row.in_flight_environment.eq(Some(environment_id)))
		.first(db)
		.await?
	{
		let unknown = if row.unknown {
			", and what its cluster runs is unknown until an operator reconciles it"
		} else {
			""
		};

		// Only a queued or building one can be stopped; `deployments`
		// shows any of them as it goes.
		let then = if matches!(
			row.state.0,
			DeploymentState::Queued | DeploymentState::Building
		) {
			format!(
				"wait for it (`lk cloud deployments` lists it), or stop it with `lk \
				 cloud cancel {}`",
				row.number
			)
		} else {
			"wait for it to finish: `lk cloud deployments` lists it".to_owned()
		};
		return Err(rpc::Error::conflict(format!(
			"deployment_in_flight: deployment #{} of `{}` is {}{unknown}; {then}",
			row.number,
			environment.name,
			row.state.0.name().replace('_', " ")
		)));
	}

	Ok(())
}

/// A deployment under way somewhere in an organisation, named for a
/// refusal: its number, where it ships, and what it is doing.
pub(crate) struct UnderWay {
	/// Its number in its environment.
	pub number: i64,
	/// Its project's slug.
	pub project: String,
	/// Its environment's name.
	pub environment: String,
	/// What it is doing, in words ("building", "rolling out").
	pub doing: String,
}

/// The first deployment of `organization` still under way, if any.
pub(crate) async fn under_way_in(
	db: &impl leptoskit_db::Read,
	organization: Id<Organization>,
) -> leptoskit_db::Result<Option<UnderWay>> {
	let Some(row) = Deployment::query()
		.filter(|row| {
			row.organization_id.eq(organization) & row.in_flight_environment.is_not_null()
		})
		.first(db)
		.await?
	else {
		return Ok(None);
	};
	let (project_id, environment_id) = (row.project_id, row.environment_id);
	let project = Project::query()
		.filter(|project| project.id.eq(project_id))
		.first(db)
		.await?
		.map(|project| project.slug)
		.unwrap_or_default();
	let environment = Environment::query()
		.filter(|environment| environment.id.eq(environment_id))
		.first(db)
		.await?
		.map(|environment| environment.name)
		.unwrap_or_default();
	Ok(Some(UnderWay {
		number: row.number,
		project,
		environment,
		doing: row.state.0.name().replace('_', " "),
	}))
}

/// The next deployment's number in `environment`.
async fn next_number(db: &impl leptoskit_db::Read, environment: &Environment) -> rpc::Result<i64> {
	let environment_id = environment.id;
	let last = Deployment::query()
		.filter(|row| row.environment_id.eq(environment_id))
		.aggregate(|row| Max(row.number), db)
		.await?;
	Ok(last.unwrap_or_default() + 1)
}

/// `Invalid` unless `[cloud]` names this project and organisation, and
/// its region, when it names them.
fn check_config(config: &DeployConfig, organization: &Org, project: &Project) -> rpc::Result<()> {
	let mismatch = |key: &str, written: &str, actual: &str| {
		Err(rpc::Error::invalid(format!(
			"invalid_config: [cloud] {key} is `{written}`, but this deploys to `{actual}`"
		)))
	};

	if let Some(named) = &config.cloud.project
		&& named.as_str() != project.slug
	{
		return mismatch("project", named.as_str(), &project.slug);
	}

	if let Some(named) = &config.cloud.organization
		&& named.as_str() != organization.slug
	{
		return mismatch("organization", named.as_str(), &organization.slug);
	}

	if let Some(region) = &config.cloud.region
		&& region.as_str() != project.region
	{
		return mismatch("region", region.as_str(), &project.region);
	}

	Ok(())
}

/// The environment as `config` resolves it, or `Invalid`.
fn resolve(config: &DeployConfig, environment: &Environment) -> rpc::Result<ResolvedEnvironment> {
	release::resolve(config, &environment.name)
		.map_err(|error| rpc::Error::invalid(error.to_string()))
}

/// The scale the console set, when it differs from `leptoskit.toml`.
fn stored_scale(environment: &Environment) -> Option<&crate::projects::EnvironmentScale> {
	environment.scale_differs.then_some(&environment.scale.0)
}

/// Exact unsigned 128x128 -> 256-bit product `(hi, lo)` so weighted
/// utilization comparisons never overflow or lose precision to floats.
fn mul_u128_wide(a: u128, b: u128) -> (u128, u128) {
	let mask = u128::from(u64::MAX);
	let a_lo = a & mask;
	let a_hi = a >> 64;
	let b_lo = b & mask;
	let b_hi = b >> 64;
	let lo_lo = a_lo * b_lo;
	let lo_hi = a_lo * b_hi;
	let hi_lo = a_hi * b_lo;

	let hi_hi = a_hi * b_hi;
	let mid = (lo_lo >> 64) + (lo_hi & mask) + (hi_lo & mask);
	let lo = (lo_lo & mask) | (mid << 64);
	let hi = hi_hi + (lo_hi >> 64) + (hi_lo >> 64) + (mid >> 64);
	(hi, lo)
}

/// Whether a cluster can accept a new environment placement.
fn cluster_is_eligible(placed: u64, facts: &ClusterFacts) -> bool {
	!facts.draining && facts.max_environments.is_none_or(|cap| placed < cap)
}

/// Returns `true` when `candidate` has strictly lower weighted utilization
/// than `current`. Ties return `false` so the earlier cluster (oldest
/// `created_at`) wins deterministically.
///
/// - When `use_capacity_ratio` is `true` (all eligible clusters declare
///   `max_environments`), compares `placed / (max_environments * weight)` via
///   exact 256-bit cross-multiplication.
/// - Otherwise compares weighted load `placed / weight` via exact `u128`
///   cross-multiplication: `cand_placed * cur_weight < cur_placed *
///   cand_weight`.
fn better_cluster_candidate(
	cand_placed: u64,
	cand_facts: &ClusterFacts,
	cur_placed: u64,
	cur_facts: &ClusterFacts,
	use_capacity_ratio: bool,
) -> bool {
	let cand_weight = u128::from(cand_facts.weight.max(1));
	let cur_weight = u128::from(cur_facts.weight.max(1));

	if use_capacity_ratio
		&& let (Some(cand_cap), Some(cur_cap)) =
			(cand_facts.max_environments, cur_facts.max_environments)
	{
		let cand_denom = u128::from(cand_cap.max(1)) * cand_weight;
		let cur_denom = u128::from(cur_cap.max(1)) * cur_weight;

		return mul_u128_wide(u128::from(cand_placed), cur_denom)
			< mul_u128_wide(u128::from(cur_placed), cand_denom);
	}

	u128::from(cand_placed) * cur_weight < u128::from(cur_placed) * cand_weight
}

/// Maximum cluster IDs per batched `IN (...)` lookup, below SQLite's parameter limit.
const CLUSTER_BATCH: usize = 500;

/// Minimal placement projection for counting active environments per cluster
/// without loading full `Placement` rows.
#[derive(leptoskit_db::Shape)]
#[db(from = Placement)]
struct PlacementCluster {
	cluster_id: Id<Cluster>,
}

/// Counts non-removing placements for each cluster in `cluster_ids` using
/// batched `IN (...)` queries instead of one `COUNT(*)` query per cluster.
pub(crate) async fn cluster_placement_counts(
	db: &impl leptoskit_db::Read,
	cluster_ids: &[Id<Cluster>],
) -> leptoskit_db::Result<HashMap<Id<Cluster>, u64>> {
	if cluster_ids.is_empty() {
		return Ok(HashMap::new());
	}

	let mut ids = cluster_ids.to_vec();
	ids.sort_unstable();
	ids.dedup();
	let mut counts: HashMap<Id<Cluster>, u64> = HashMap::with_capacity(ids.len());

	for batch in ids.chunks(CLUSTER_BATCH) {
		let rows: Vec<PlacementCluster> = Placement::query()
			.filter(|placement| {
				placement.cluster_id.in_list(batch.to_vec()) & placement.removing.eq(false)
			})
			.shape()
			.all(db)
			.await?;

		for row in rows {
			*counts.entry(row.cluster_id).or_insert(0) += 1;
		}
	}

	Ok(counts)
}

/// The cluster a new environment in `region` goes to: among non-draining
/// clusters below their `max_environments` cap, the one with the lowest
/// weighted utilization, ties going to the oldest `created_at`.
async fn choose_cluster(
	db: &impl leptoskit_db::Read,
	region: &str,
) -> rpc::Result<Option<Cluster>> {
	let candidates: Vec<Cluster> = Cluster::query()
		.filter(|cluster| cluster.region.eq(region))
		.order_by(|cluster| cluster.created_at.asc())
		.all(db)
		.await?
		.into_iter()
		.filter(|cluster| !cluster.facts.0.draining)
		.collect();

	if candidates.is_empty() {
		return Ok(None);
	}

	let ids: Vec<Id<Cluster>> = candidates.iter().map(|cluster| cluster.id).collect();
	// One being removed doesn't load its cluster.
	let counts = cluster_placement_counts(db, &ids).await?;
	let mut eligible = Vec::with_capacity(candidates.len());

	for cluster in candidates {
		let placed = counts.get(&cluster.id).copied().unwrap_or(0);

		if cluster_is_eligible(placed, &cluster.facts.0) {
			eligible.push((placed, cluster));
		}
	}

	let use_capacity_ratio = eligible
		.iter()
		.all(|(_, cluster)| cluster.facts.0.max_environments.is_some());
	let mut chosen: Option<(u64, Cluster)> = None;

	for (placed, cluster) in eligible {
		let take = chosen.as_ref().is_none_or(|(best_placed, best_cluster)| {
			better_cluster_candidate(
				placed,
				&cluster.facts.0,
				*best_placed,
				&best_cluster.facts.0,
				use_capacity_ratio,
			)
		});

		if take {
			chosen = Some((placed, cluster));
		}
	}

	Ok(chosen.map(|(_, cluster)| cluster))
}

fn cluster_unavailable(region: &str) -> rpc::Error {
	rpc::Error::retry(format!(
		"cluster_unavailable: no cluster runs environments in `{region}` yet; nothing was \
		 deployed, so try again once one does"
	))
}

/// The hostname `environment` wants. When its cluster advertises a
/// multi-cluster `ingress_domain` (e.g. `eu-2.apps.example.com`), the default
/// hostname is placed beneath that cluster's wildcard domain; otherwise it uses
/// the cloud's global `apps_domain`.
fn wanted_hostname(
	shipping: &Shipping,
	organization: &Org,
	project: &Project,
	environment: &Environment,
	ingress_domain: Option<&str>,
) -> String {
	let label = release::hostname_label(
		&organization.slug,
		&project.slug,
		&environment.name,
		environment.kind == EnvironmentKind::Production,
	);
	let domain = ingress_domain.unwrap_or(&shipping.apps_domain);
	format!("{label}.{domain}")
}

/// Where `environment` runs: its placement, made now for its first
/// deployment on the least-loaded cluster in its project's region.
async fn place(
	tx: &Tx,
	shipping: &Shipping,
	organization: &Org,
	project: &Project,
	environment: &Environment,
) -> rpc::Result<(Cluster, Placement)> {
	let environment_id = environment.id;

	if let Some(placement) = Placement::query()
		.filter(|placement| placement.environment_id.eq(environment_id))
		.first(tx)
		.await?
	{
		let cluster_id = placement.cluster_id;
		let cluster = Cluster::query()
			.filter(|cluster| cluster.id.eq(cluster_id))
			.one(tx)
			.await?;

		return Ok((cluster, placement));
	}

	let cluster = choose_cluster(tx, &project.region)
		.await?
		.ok_or_else(|| cluster_unavailable(&project.region))?;
	let base_domain = cluster
		.facts
		.0
		.ingress_domain
		.as_deref()
		.unwrap_or(&shipping.apps_domain);
	let wanted = wanted_hostname(
		shipping,
		organization,
		project,
		environment,
		cluster.facts.0.ingress_domain.as_deref(),
	);
	let taken = Placement::query()
		.filter(|placement| placement.hostname.eq(wanted.as_str()))
		.exists(tx)
		.await?;
	let hostname = if taken {
		format!(
			"{}.{base_domain}",
			release::fallback_label(&organization.slug, &project.slug, environment_id.uuid()),
		)
	} else {
		wanted
	};

	let placement = NewPlacement {
		environment_id,
		cluster_id: cluster.id,
		hostname,
		removing: false,
		migrations: Json(Vec::new()),
		schema_uncertain: false,
		suspended_reason: None,
	}
	.insert(tx)
	.await?;
	Ok((cluster, placement))
}

/// The verified archive `digest` names in `organization`.
pub(crate) async fn verified_archive(
	tx: &Tx,
	organization: Id<Organization>,
	digest: &Digest,
) -> rpc::Result<SourceArchive> {
	SourceArchive::query()
		.filter(|archive| {
			archive.organization_id.eq(organization)
				& archive.digest.eq(digest.as_str())
				& archive.verified_at.is_not_null()
		})
		.first(tx)
		.await?
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"archive_not_found: there is no uploaded archive {digest}; run `lk cloud deploy` \
				 again, which uploads it"
			))
		})
}

/// Who signed a deployment: the person, or the token and its maker; how
/// they reached the cloud; and, from the CLI or a token, the host they
/// say they deployed from.
///
/// A person's address is their own, so it is read in the caller's
/// transaction: a second connection, on SQLite's one, would wait for
/// that transaction forever.
async fn signer(
	tx: &impl leptoskit_db::Read,
	caller: &Caller,
	host: Option<String>,
) -> rpc::Result<Signer> {
	let via = caller.via();

	let host = match via {
		Via::Web => None,
		Via::Cli | Via::Token => host,
	};

	if let Some(host) = &host {
		check_host(host).map_err(|error| rpc::Error::invalid(format!("invalid_host: {error}")))?;
	}

	let by = match caller {
		Caller::Person { account, .. } => SignedBy::Person {
			account: account.uuid(),
			email: primary_email(tx, *account).await?,
		},
		Caller::Token(token) => SignedBy::Token {
			token: token.id.uuid(),
			name: token.name.clone(),
			prefix: token.prefix.clone(),
			created_by: token.created_by.uuid(),
		},
	};

	Ok(Signer { by, via, host })
}

fn line(kind: LineKind, title: String, detail: String, stamp: Stamp) -> Line {
	Line {
		kind,
		title,
		detail,
		stamp,
		stamped_at: None,
		steps: Vec::new(),
	}
}

/// A process's size and scale, as a line says it.
fn describe(process: &PlannedProcess) -> String {
	let replicas = if process.min == process.max {
		process.max.to_string()
	} else {
		format!("{}–{}", process.min, process.max)
	};
	let sleeps = if process.sleep {
		" · sleeps when idle"
	} else {
		""
	};

	format!("`{}` × {replicas}{sleeps}", process.size)
}

/// A deployment's lines before anything happened: the server, each
/// service, the migrations, and the web assets.
fn initial_lines(plan: &Plan, source: &str) -> Vec<Line> {
	let app = plan
		.processes
		.iter()
		.find(|process| process.kind == ProcessKind::App);
	let mut lines = vec![line(
		LineKind::Server,
		"Server".to_owned(),
		match app {
			Some(app) => format!("{source} · {}", describe(app)),
			None => source.to_owned(),
		},
		Stamp::Pending,
	)];

	for process in plan
		.processes
		.iter()
		.filter(|process| process.kind == ProcessKind::Service)
	{
		lines.push(line(
			LineKind::Service {
				name: process.name.clone(),
			},
			format!("Service `{}`", process.name),
			describe(process),
			Stamp::Pending,
		));
	}

	lines.push(if plan.database {
		line(
			LineKind::Migrations,
			"Migrations".to_owned(),
			"checked against the database once the build says which it carries".to_owned(),
			Stamp::Pending,
		)
	} else {
		line(
			LineKind::Migrations,
			"Migrations".to_owned(),
			"the app has no database".to_owned(),
			Stamp::Skipped,
		)
	});

	lines.push(line(
		LineKind::WebAssets,
		"Web assets".to_owned(),
		"built with the server".to_owned(),
		Stamp::Pending,
	));
	lines
}

/// The lines of a rollback to `target`: nothing is built or migrated.
fn rollback_lines(target: &Deployment) -> Vec<Line> {
	let from = format!("#{}", target.number);
	target
		.lines
		.0
		.iter()
		.map(|old| {
			let detail = match &old.kind {
				LineKind::Migrations => {
					format!("no change: the database has every migration {from} knows")
				}
				_ => format!("from {from}'s image · nothing to build"),
			};

			line(old.kind.clone(), old.title.clone(), detail, Stamp::Skipped)
		})
		.collect()
}

/// The organisation, project, and environment, by slug and ID.
///
/// The organisation is named by its slug now and by the ID of the one the
/// project was made in ([`Project::made_in`]): the cluster's namespace is made
/// from the IDs, and a project keeps its own when it moves to another
/// organisation.
pub(crate) fn environment_ref(
	organization: &Org,
	project: &Project,
	environment: &Environment,
) -> EnvironmentRef {
	EnvironmentRef {
		organization: NamedRef {
			slug: organization.slug.clone(),
			id: project.made_in().uuid(),
		},
		project: NamedRef {
			slug: project.slug.clone(),
			id: project.id.uuid(),
		},
		environment: NamedRef {
			slug: environment.name.clone(),
			id: environment.id.uuid(),
		},
	}
}

/// The secrets a spec's processes start with, by the names they are kept
/// under.
fn secret_names(spec: &leptoskit_cloud_runtime::ReleaseSpec) -> Vec<&String> {
	let mut names: Vec<&String> = spec
		.processes
		.iter()
		.flat_map(|process| process.secret_env.values())
		.collect();
	names.sort_unstable();
	names.dedup();
	names
}

/// Refuses while a deployment of `environment` is in flight, for a change
/// that deployment's release depends on.
///
/// # Errors
///
/// `Conflict` (`deployment_in_flight`).
pub(crate) async fn settled(
	db: &impl leptoskit_db::Read,
	environment: &Environment,
) -> rpc::Result<()> {
	refuse_in_flight(db, environment).await
}

/// The secrets the release `job` carries names, leased to `worker` for this
/// attempt.
///
/// The inner error is why the release can't start, in words for its sheet:
/// the environment no longer has one of them (which `unset_secret` and
/// `rollback` each refuse to let happen), or the vault can't open one. It
/// never holds a value, and nothing was leased.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn release_secrets(
	tx: &Tx,
	services: &super::Services,
	job: &Job,
	worker: Id<crate::tables::Worker>,
) -> rpc::Result<Result<crate::workers::LeasedSecrets, String>> {
	let StoredInput::Release(input) = &job.input.0 else {
		return Ok(Ok(crate::workers::LeasedSecrets::default()));
	};
	// A managed database's address is put together here, not kept as one
	// of the environment's secrets; so are hosted notifications' and managed
	// analytics' tokens and database addresses.
	let managed = input.database.is_some();
	let hosted = input.notifications.is_some();
	let deployment = match job.deployment_id {
		Some(id) => {
			Deployment::query()
				.filter(|row| row.id.eq(id))
				.first(tx)
				.await?
		}
		None => None,
	};
	// The release's job says nothing of its analytics: its plan does.
	let collected = deployment
		.as_ref()
		.is_some_and(|row| row.plan.0.analytics.is_some());
	let names: Vec<String> = secret_names(&input.spec.0)
		.into_iter()
		.filter(|name| !(managed && name.as_str() == DATABASE_URL))
		.filter(|name| !(hosted && name.as_str() == crate::notifications::TOKEN_ENV))
		.filter(|name| !(collected && name.as_str() == crate::analytics::TOKEN_ENV))
		.cloned()
		.collect();

	if names.is_empty() && !managed && !hosted && !collected {
		return Ok(Ok(crate::workers::LeasedSecrets::default()));
	}

	if job.deployment_id.is_none() {
		return Err(rpc::Error::server("a release job has no deployment"));
	}

	// Removed since it was queued: the release fails, and nothing is leased.
	let Some(deployment) = deployment else {
		return Ok(Err("its environment was removed".to_owned()));
	};
	let (organization, project, environment) = owners(tx, &deployment).await?;
	let lessee = super::config::Lessee {
		job,
		worker,
		organization: &organization,
		project: &project,
		environment: &environment,
	};

	let vault = &services.shipping().vault;

	// A release goes to its deployment's cluster and no other.
	if (managed || hosted || collected) && job.cluster_id != Some(deployment.cluster_id) {
		return Ok(Err("this release isn't queued for its deployment's \
		               cluster"
			.to_owned()));
	}

	// Opened before any lease is written: a lease row says a value went.
	let address = if managed {
		match super::databases::address(
			tx,
			vault,
			&organization,
			&environment,
			deployment.cluster_id,
			input.spec.0.policy.database.as_ref(),
			input.spec.0.database.as_ref(),
		)
		.await?
		{
			Ok(address) => Some(address),

			Err(why) => return Ok(Err(why)),
		}
	} else {
		None
	};
	let credentials = if hosted {
		match super::notifications::credentials(
			tx,
			vault,
			&organization,
			&environment,
			deployment.cluster_id,
			&input.spec.0,
		)
		.await?
		{
			Ok(credentials) => Some(credentials),

			Err(why) => return Ok(Err(why)),
		}
	} else {
		None
	};

	let analytics = if collected {
		match super::analytics::credentials(
			tx,
			vault,
			&organization,
			&environment,
			deployment.cluster_id,
		)
		.await?
		{
			Ok(credentials) => Some(credentials),

			Err(why) => return Ok(Err(why)),
		}
	} else {
		None
	};

	match super::config::lease(tx, vault, &lessee, &names).await {
		Ok(mut values) => {
			if let Some(address) = address {
				let dedicated_key = input
					.spec
					.0
					.database
					.as_ref()
					.map(|database| database.secret_key.as_str());
				values.extend(super::databases::leased(tx, &lessee, address, dedicated_key).await?);
			}

			if let Some(credentials) = credentials {
				values.extend(super::notifications::leased(tx, &lessee, credentials).await?);
			}

			if let Some(credentials) = analytics {
				values.extend(super::analytics::leased(tx, &lessee, credentials).await?);
			}

			Ok(Ok(crate::workers::LeasedSecrets::new(values)))
		}
		Err(super::config::LeaseError::Missing(missing)) => Ok(Err(format!(
			"`{}` no longer has {}",
			environment.name,
			missing
				.iter()
				.map(|name| format!("`{name}`"))
				.collect::<Vec<_>>()
				.join(", ")
		))),
		Err(super::config::LeaseError::Unreadable) => {
			Ok(Err("the vault couldn't open a secret this release starts \
			        with; set it again, or ask the operator about the \
			        vault's keys"
				.to_owned()))
		}
		Err(super::config::LeaseError::Failed(error)) => Err(error),
	}
}

/// A release that can't start, because a secret it starts with can't be
/// read: it fails before any worker is given it, and the previous release
/// keeps serving. Nothing reached the cluster.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn release_unstartable(tx: &Tx, job: &Job, why: &str) -> rpc::Result<()> {
	let Some(mut changing) = changing_for(tx, job).await? else {
		return Ok(());
	};

	if changing.state() != DeploymentState::RollingOut {
		return Ok(());
	}

	changing.stamp(
		&LineKind::Server,
		Stamp::Failed,
		Some(detail(&format!("not started: {why}. Nothing was changed"))),
	);
	fail(&mut changing, Stage::RollingOut, Blocker::SecretUnavailable)?;
	changing.save(tx).await?;
	Ok(())
}

/// The rows a deployment belongs to.
async fn owners(
	db: &impl super::organizations::Directory,
	deployment: &Deployment,
) -> rpc::Result<(Org, Project, Environment)> {
	let organization_id = deployment.organization_id;
	let project_id = deployment.project_id;
	let environment_id = deployment.environment_id;
	Ok((
		Org::one(db, organization_id).await?,
		Project::query()
			.filter(|row| row.id.eq(project_id))
			.one(db)
			.await?,
		Environment::query()
			.filter(|row| row.id.eq(environment_id))
			.one(db)
			.await?,
	))
}

/// SHA-256 over every migration's name and checksum, in order.
fn history(migrations: &[MigrationFingerprint]) -> String {
	let mut hasher = sha2::Sha256::new();

	for migration in migrations {
		hasher.update(migration.name.as_bytes());
		hasher.update(b"\0");
		hasher.update(migration.checksum.as_bytes());
		hasher.update(b"\n");
	}

	format!("sha256:{}", hex::encode(hasher.finalize()))
}

/// What `preview_release` prices: the environment alone, on the
/// organisation's plan, or why it can't be priced.
fn cost(
	shipping: &Shipping,
	organization: &Org,
	environment: &str,
	resolved: ResolvedEnvironment,
) -> PreviewCost {
	let Some(catalogue) = &shipping.catalogue else {
		return PreviewCost::Unpriced {
			reason: "no price catalogue: this control plane wasn't given one, so nothing is priced"
				.to_owned(),
		};
	};
	let Some(plan) = catalogue.plan(&organization.plan) else {
		return PreviewCost::Unpriced {
			reason: format!(
				"the `{}` plan isn't in the price catalogue",
				organization.plan
			),
		};
	};
	let Ok(slug) = Slug::parse(environment) else {
		return PreviewCost::Unpriced {
			reason: format!("`{environment}` isn't a slug"),
		};
	};
	let cloud = ResolvedCloud {
		project: None,
		organization: None,
		region: None,
		url: String::new(),
		storage: BTreeMap::new(),
		environments: BTreeMap::from([(slug, resolved)]),
	};
	PreviewCost::Estimate(estimate(catalogue, plan, &cloud))
}

/// What a month of `cloud` is expected to cost on `plan`, with the
/// assumptions every estimate makes.
pub(crate) fn estimate(
	catalogue: &crate::pricing::Catalogue,
	plan: &crate::pricing::Plan,
	cloud: &ResolvedCloud,
) -> CostEstimate {
	let input = EstimateInput::from_cloud(cloud, &Assumptions::default());
	let estimate = crate::pricing::estimate(catalogue, plan, &input);
	CostEstimate {
		currency: estimate.currency.as_str().to_owned(),
		plan: estimate.plan.as_str().to_owned(),
		plan_name: plan.name.clone(),
		plan_price: estimate.plan_price,
		lines: estimate
			.lines
			.iter()
			.map(|line| CostLine {
				meter: line.meter.to_string(),
				quantity: line.quantity,
				allowance: line.allowance,
				billable: line.billable,
				amount: line.amount,
			})
			.collect(),
		usage: estimate.usage,
		included: estimate.included,
		total: estimate.total,
		assumptions: estimate.assumptions,
	}
}

/// Fine print every release carries, after the plan's.
fn fine_print(plan: &Plan, placement_uncertain: bool) -> Vec<String> {
	let mut fine_print = plan.fine_print.clone();

	if placement_uncertain {
		fine_print.push(
			"A release before this one stopped after its server may have applied migrations, so \
			 the database may have more than the control plane knows; if it does, the new server \
			 refuses to start and the release fails while the previous one keeps serving."
				.to_owned(),
		);
	}

	fine_print
}

/// Decides what a deployment's release needs made for its `plan`: a Postgres
/// app's database, and its role's password sealed, and its tenants on the
/// cluster's notifications hub and analytics collector, each with its own
/// database and the token the app and the service share. The cluster's worker
/// makes the databases when the release reaches it.
async fn ensure_databases(
	tx: &Tx,
	shipping: &Shipping,
	(organization, project, environment, cluster): (&Org, &Project, &Environment, &Cluster),
	plan: &Plan,
) -> rpc::Result<()> {
	if let Some(planned) = plan.postgres.clone() {
		super::databases::ensure(
			tx,
			&shipping.vault,
			organization,
			environment,
			cluster.id,
			cluster.facts.0.postgres.as_ref(),
			planned,
		)
		.await?;
	} else if let Some(row) = super::databases::for_environment(tx, environment.id).await?
		&& row.settings.0.size != crate::size::DatabaseSize::Shared
	{
		// A plan without Postgres says nothing about the dedicated
		// CloudNativePG cluster the environment already runs: it would stay
		// in its namespace, unmetered, until the environment is deleted.
		return Err(rpc::Error::conflict(format!(
			"database_tier_change: `{}` runs a dedicated Postgres instance, and leaving \
			 `[cloud.database]` out would leave it running unmetered; keep it configured, \
			 or ask the operator to migrate the database",
			environment.name
		)));
	}

	if plan.notifications.is_some() {
		super::notifications::ensure(
			tx,
			&shipping.vault,
			organization,
			project,
			environment,
			cluster.id,
		)
		.await?;
	}

	if plan.analytics.is_some() {
		super::analytics::ensure(
			tx,
			&shipping.vault,
			organization,
			project,
			environment,
			cluster.id,
		)
		.await?;
	}

	Ok(())
}

/// The verified archive `source` deploys from.
///
/// # Errors
///
/// `Invalid` (`source_unavailable`) for a source that isn't an upload, with
/// the command that does what was meant; and as for [`verified_archive`].
async fn uploaded(tx: &Tx, organization: &Org, source: &Source) -> rpc::Result<SourceArchive> {
	match source {
		Source::Upload { archive } => verified_archive(tx, organization.id, archive).await,
		Source::Git { .. } | Source::Template { .. } => Err(rpc::Error::invalid(
			"source_unavailable: this cloud doesn't ship from Git or a starter yet; `lk cloud \
			 deploy`, in the app's folder, uploads it",
		)),
		Source::Rollback { .. } => Err(rpc::Error::invalid(
			"source_unavailable: roll back with `lk cloud rollback <number>`, which checks the \
			 database's migrations first",
		)),
	}
}

pub(crate) async fn deploy(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	source: Source,
	config: DeployConfig,
	host: Option<String>,
) -> rpc::Result<DeploymentSummary> {
	let (mut access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::Deploy,
	)
	.await?;
	// A grant past its date decides no limit or cap checked here.
	let services = &super::plans::settle_for_check(cx, &mut access.organization).await?;
	let environment = environment(cx.tx(), &project, environment_name).await?;
	let shipping = services.shipping();
	let organization = access.organization.clone();

	let archive = uploaded(cx.tx(), &organization, &source).await?;

	let signer = signer(cx.tx(), &access.caller, host).await?;
	refuse_in_flight(cx.tx(), &environment).await?;
	super::backups::refuse_restoring(cx.tx(), &environment).await?;
	super::billing::refuse_over_cap(cx.tx(), shipping, &access).await?;
	check_config(&config, &organization, &project)?;
	let resolved = resolve(&config, &environment)?;
	if resolved.test_mcp && environment.kind == EnvironmentKind::Production {
		return Err(rpc::Error::invalid(format!(
			"invalid_config: environment `{}` has kind `production`, so `test_mcp = true` cannot \
			 enable it from `leptoskit.toml`; use `lk cloud test enable --window 60m --reason \
			 <reason>` or `lk cloud test enable --canary --reason <reason>`",
			environment.name
		)));
	}
	let requested = requested_scale(&resolved, stored_scale(&environment));
	super::billing::refuse_scale_above_plan(
		shipping,
		&organization,
		&requested,
		// A saved scale is what the deployment runs at, so it's what to
		// change; otherwise it's `leptoskit.toml`'s.
		if stored_scale(&environment).is_some() {
			super::billing::ScaleFrom::Saved(&environment.name)
		} else {
			super::billing::ScaleFrom::Config(&environment.name)
		},
	)?;
	let (cluster, placement) =
		place(cx.tx(), shipping, &organization, &project, &environment).await?;
	let plan = release::plan(
		&resolved,
		stored_scale(&environment),
		&config.app,
		&cluster.facts.0,
	)
	.map_err(|error| rpc::Error::invalid(error.to_string()))?;

	if resolved.test_mcp && environment.kind != EnvironmentKind::Production {
		super::test_mcp::ensure_enabled_from_deploy(cx.tx(), &environment, access.caller.account())
			.await?;
	}

	let number = next_number(cx.tx(), &environment).await?;
	let source_detail = format!(
		"builds from {} ({})",
		short(&archive.digest),
		bytes(archive.size)
	);
	let row = Box::pin(lifecycle::create(
		cx.tx(),
		NewDeployment {
			organization_id: organization.id,
			project_id: project.id,
			environment_id: environment.id,
			number,
			state: lifecycle::queued(),
			in_flight_environment: None,
			live_environment: None,
			source: Json(source),
			archive_id: Some(archive.id),
			rollback_of: None,
			signer: Json(signer.clone()),
			lines: Json(initial_lines(&plan, &source_detail)),
			fine_print: Json(fine_print(&plan, placement.schema_uncertain)),
			config: Json(config.clone()),
			plan: Json(plan),
			cluster_id: cluster.id,
			hostname: placement.hostname.clone(),
			build: Json(None),
			spec: Json(None),
			unknown: false,
			superseded_by: None,
		},
		vec![EventKind::Created { signer }],
	))
	.await?;

	// After the deployment's row, so of two first deployments at once the
	// second is told one is in flight.
	let place = (&organization, &project, &environment, &cluster);
	ensure_databases(cx.tx(), shipping, place, &row.plan.0).await?;

	// The archive stays while this deployment needs it, and a while after.
	let mut archive = archive;
	archive.expires_at = leptoskit_db::now() + delta(shipping.settings.archive_keep);
	let digest = Digest::parse(&archive.digest)
		.map_err(|_| rpc::Error::server("an archive's digest is malformed"))?;
	let key = archive_key(organization.id.uuid(), archive.id.uuid(), &digest);
	let size = number_of_bytes(archive.size);
	archive.save(cx.tx()).await?;

	jobs::queue(
		cx.tx(),
		Queue {
			organization: organization.id,
			deployment: Some(row.id),
			environment: Some(environment.id),
			cluster: None,
			requirements: Vec::new(),
			max_attempts: BUILD_ATTEMPTS,
			input: StoredInput::BuildServer {
				deployment: DeploymentRef {
					organization: organization.slug.clone(),
					project: project.slug.clone(),
					environment: environment.name.clone(),
					number: self::number(number),
				},
				archive_key: key,
				digest,
				size,
				toolchain: config
					.app
					.toolchain
					.clone()
					.unwrap_or_else(|| TOOLCHAIN.to_owned()),
				targets: project.detected_targets.0.clone(),
				image_repository: shipping.images.repository(&project),
				image_upload: shipping.images.stored_here(),
				app: config.app,
			},
		},
	)
	.await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"deployment.create",
		Some(organization.id),
		Some(project.id),
		Some(format!("{} #{number}", environment.name)),
		&client(cx.context()),
	)
	.await?;
	let waker = services.clone();
	cx.after_commit(async move { jobs::wake(&waker) });
	Ok(summary(&row, &project.slug, &environment.name))
}

fn number_of_bytes(size: i64) -> u64 {
	u64::try_from(size).unwrap_or_default()
}

pub(crate) async fn preview_release(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	config: Option<DeployConfig>,
	rollback_to: Option<u64>,
) -> rpc::Result<ReleasePreview> {
	let (access, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	let environment = environment(cx.db(), &project, environment_name).await?;
	let services = &services(cx.context())?.with_pricing(cx.db()).await?;
	let shipping = services.shipping();
	let mut organization = access.organization.clone();
	// Priced on the plan in force now, not one an ended grant left behind.
	super::plans::current(
		cx.db(),
		services.shipping().starting_plan(),
		[&mut organization],
	)
	.await?;
	let organization = &organization;
	let next = number(next_number(cx.db(), &environment).await?);
	let environment_id = environment.id;
	let placement = Placement::query()
		.filter(|placement| placement.environment_id.eq(environment_id))
		.first(cx.db())
		.await?;

	if let Some(to) = rollback_to {
		let target = by_number(cx.db(), &environment, to).await?;
		rollback_target(&target, &environment.name, placement.as_ref())?;
		let hostname = placement.as_ref().map_or_else(
			|| wanted_hostname(shipping, organization, &project, &environment, None),
			|placement| placement.hostname.clone(),
		);
		let resolved = resolve(&target.config.0, &environment)?;
		let mut fine_print = target.fine_print.0.clone();
		fine_print.push(rollback_note(&target));
		return Ok(ReleasePreview {
			environment: environment.name.clone(),
			number: next,
			lines: rollback_lines(&target),
			cost: cost(shipping, organization, &environment.name, resolved),
			fine_print,
			hostname,
		});
	}

	let config = match config {
		Some(config) => config,
		None => Deployment::query()
			.filter(|row| row.environment_id.eq(environment_id))
			.order_by(|row| row.number.desc())
			.first(cx.db())
			.await?
			.map(|row| row.config.0)
			.ok_or_else(|| {
				rpc::Error::invalid(format!(
					"invalid_config: `{}` has never been deployed: preview with the `config` \
						 the CLI read from `leptoskit.toml`",
					environment.name
				))
			})?,
	};

	check_config(&config, organization, &project)?;
	let resolved = resolve(&config, &environment)?;
	let mut extra = Vec::new();

	let facts = match &placement {
		Some(placement) => {
			let cluster_id = placement.cluster_id;
			Cluster::query()
				.filter(|cluster| cluster.id.eq(cluster_id))
				.one(cx.db())
				.await?
				.facts
				.0
		}
		None => {
			if let Some(cluster) = choose_cluster(cx.db(), &project.region).await? {
				cluster.facts.0
			} else {
				extra.push(format!(
					"No cluster runs environments in `{}` yet, so deploying now fails with \
					 `cluster_unavailable`.",
					project.region
				));
				ClusterFacts::default()
			}
		}
	};

	let hostname = placement.as_ref().map_or_else(
		|| {
			wanted_hostname(
				shipping,
				organization,
				&project,
				&environment,
				facts.ingress_domain.as_deref(),
			)
		},
		|placement| placement.hostname.clone(),
	);
	let plan = release::plan(&resolved, stored_scale(&environment), &config.app, &facts)
		.map_err(|error| rpc::Error::invalid(error.to_string()))?;
	let mut fine_print = fine_print(
		&plan,
		placement
			.as_ref()
			.is_some_and(|placement| placement.schema_uncertain),
	);
	fine_print.extend(extra);
	Ok(ReleasePreview {
		environment: environment.name.clone(),
		number: next,
		lines: initial_lines(&plan, "builds from the archive the CLI uploads"),
		cost: cost(shipping, organization, &environment.name, resolved),
		fine_print,
		hostname,
	})
}

/// `Conflict` (`rollback_unavailable`) unless `target` went live, has its
/// build, and the database has exactly the migrations it knows: said of
/// "deployment #3 of `production`", in the words the list uses for it.
fn rollback_target(
	target: &Deployment,
	environment: &str,
	placement: Option<&Placement>,
) -> rpc::Result<()> {
	let unavailable = |why: String| {
		Err(rpc::Error::conflict(format!(
			"rollback_unavailable: deployment #{} of `{environment}` {why}",
			target.number
		)))
	};

	match target.state.0 {
		DeploymentState::Superseded => {}
		DeploymentState::Live => return unavailable("is what's live already".to_owned()),
		DeploymentState::Failed { .. } | DeploymentState::Cancelled => {
			let what = if matches!(target.state.0, DeploymentState::Cancelled) {
				"was cancelled"
			} else {
				"failed"
			};
			return unavailable(format!(
				"{what}, so it never ran and there's nothing to go back to; `lk cloud deployments` \
				 lists the ones that ran"
			));
		}
		state => {
			return unavailable(format!(
				"is {} and hasn't gone live; wait for it to finish: `lk cloud deployments` lists it",
				state.name().replace('_', " ")
			));
		}
	}

	let (Some(build), Some(placement)) = (target.build.0.as_ref(), placement) else {
		return unavailable("has no build to return to".to_owned());
	};

	// A release that failed after its server started may have applied
	// migrations the control plane never heard about: until that is
	// settled, nothing can say the database is where the target expects.
	if placement.schema_uncertain {
		return unavailable(
			"can't be returned to while the database's migrations are uncertain: a release that \
			 failed may have applied some; deploy a fix forward, which settles them"
				.to_owned(),
		);
	}

	let known = &placement.migrations.0;

	if *known != build.migrations {
		let carried: HashSet<_> = build.migrations.iter().collect();
		let newer: Vec<&str> = known
			.iter()
			.filter(|migration| !carried.contains(migration))
			.map(|migration| migration.name.as_str())
			.collect();
		return unavailable(if newer.is_empty() {
			"carries migrations the database doesn't have".to_owned()
		} else {
			format!(
				"doesn't know migrations the database has applied since ({}), so its server would \
				 refuse to start; deploy a fix forward instead",
				newer.join(", ")
			)
		});
	}

	Ok(())
}

/// `Conflict` (`rollback_unavailable`) unless `target` can be returned to:
/// it passes [`rollback_target`], and it ran the database the environment
/// runs now. A rollback queues the target's recorded spec, so its database
/// must still be the shape the environment runs: a release that changed the
/// engine, or moved managed Postgres between `shared` and a dedicated size,
/// can only be undone by a fix forward.
async fn refuse_rollback(
	tx: &Tx,
	environment: &Environment,
	target: &Deployment,
	placement: Option<&Placement>,
) -> rpc::Result<()> {
	rollback_target(target, &environment.name, placement)?;
	let unavailable = |why: &str| {
		Err(rpc::Error::conflict(format!(
			"rollback_unavailable: deployment #{} of `{}` {why}",
			target.number, environment.name
		)))
	};
	let environment = environment.id;
	let Some(live) = Deployment::query()
		.filter(|row| row.live_environment.eq(Some(environment)))
		.first(tx)
		.await?
	else {
		return unavailable(
			"has no live deployment to compare its database against; deploy a fix forward \
			 instead",
		);
	};

	if target.plan.0.sqlite != live.plan.0.sqlite
		|| target.plan.0.postgres.is_some() != live.plan.0.postgres.is_some()
		|| target
			.plan
			.0
			.postgres
			.as_ref()
			.zip(live.plan.0.postgres.as_ref())
			.is_some_and(|(target_database, live_database)| {
				(target_database.size == crate::size::DatabaseSize::Shared)
					!= (live_database.size == crate::size::DatabaseSize::Shared)
			}) {
		return unavailable(
			"used a different database than what is live now; deploy a fix forward instead",
		);
	}
	Ok(())
}

/// What a rollback to `target` tells the cluster about the environment's
/// managed database, and the door to it where the cluster's server is now:
/// `None` when `target` didn't use one.
///
/// # Errors
///
/// `Conflict` (`rollback_unavailable`) when the database is gone, or the
/// cluster's facts no longer say where its server is.
async fn rollback_database(
	tx: &Tx,
	target: &Deployment,
	environment: &Environment,
	cluster: Id<Cluster>,
) -> rpc::Result<Option<(crate::workers::DatabaseStep, Option<DatabaseAccess>)>> {
	if target.plan.0.postgres.is_none() {
		return Ok(None);
	}

	let unavailable = |why: &str| {
		rpc::Error::conflict(format!(
			"rollback_unavailable: deployment #{} of `{}` uses a Postgres database, and {why}",
			target.number, environment.name
		))
	};
	let server = Cluster::query()
		.filter(|row| row.id.eq(cluster))
		.one(tx)
		.await?
		.facts
		.0
		.postgres;
	let Some(server) = server else {
		return Err(unavailable(
			"its cluster no longer says where its server is",
		));
	};
	let Some(step) = super::databases::step(tx, environment.id, Some(&server)).await? else {
		return Err(unavailable(&format!(
			"`{}` no longer has one",
			environment.name
		)));
	};

	if step.dedicated {
		if !server.dedicated_supported {
			return Err(unavailable(
				"its cluster no longer supports dedicated Postgres databases",
			));
		}

		return Ok(Some((step, None)));
	}

	let Some(resolved) = server.resolve_shard(step.shard.as_deref()) else {
		return Err(unavailable(
			"its cluster no longer says where its Postgres shard is",
		));
	};
	let port = resolved.port;
	let pooler_port = resolved.distinct_pooler_port();
	Ok(Some((
		step,
		Some(DatabaseAccess {
			namespace: server.namespace,
			port,
			pooler_port,
		}),
	)))
}

/// The secrets a release needs and an environment no longer has, as a
/// refusal names them (`` `STRIPE_KEY` ``, "`A` and `B`"), and the command
/// that sets them again.
fn secrets_wanted(missing: &[String]) -> (String, String) {
	let names: Vec<String> = missing.iter().map(|name| format!("`{name}`")).collect();

	match names.as_slice() {
		[one] => (
			one.clone(),
			format!("set it with `lk cloud secret set {}`", missing[0]),
		),
		[rest @ .., last] => (
			format!("{} and {last}", rest.join(", ")),
			"set them with `lk cloud secret set <NAME>`".to_owned(),
		),
		[] => (String::new(), String::new()),
	}
}

/// The secrets a recorded `spec` of `plan` starts with that `environment` no
/// longer has, leaving out the values that aren't kept as its secrets: a
/// managed database's address, and hosted notifications' and managed
/// analytics' tokens.
async fn missing_secrets(
	tx: &Tx,
	environment: Id<Environment>,
	spec: &leptoskit_cloud_runtime::ReleaseSpec,
	plan: &Plan,
) -> rpc::Result<Vec<String>> {
	let managed = plan.postgres.is_some();
	let hosted = plan.notifications.is_some();
	let collected = plan.analytics.is_some();
	let names = secret_names(spec)
		.into_iter()
		.filter(|name| !(managed && name.as_str() == DATABASE_URL))
		.filter(|name| !(hosted && name.as_str() == crate::notifications::TOKEN_ENV))
		.filter(|name| !(collected && name.as_str() == crate::analytics::TOKEN_ENV));
	Ok(super::config::missing(tx, environment, names).await?)
}

/// What a rollback or rescale to `target` needs for its hosted
/// notifications, when it uses them.
async fn rollback_notifications(
	tx: &Tx,
	target: &Deployment,
	environment: &Environment,
	cluster: Id<Cluster>,
) -> rpc::Result<
	Option<(
		crate::workers::DatabaseStep,
		crate::operator::ClusterNotifications,
		Uuid,
	)>,
> {
	if target.plan.0.notifications.is_none() {
		return Ok(None);
	}

	super::notifications::for_rollback(tx, target.number, environment, cluster)
		.await
		.map(Some)
}

/// Refuses a rollback or rescale to `target` when it uses managed analytics
/// its environment or `cluster` no longer has.
async fn check_rollback_analytics(
	tx: &Tx,
	target: &Deployment,
	environment: &Environment,
	cluster: Id<Cluster>,
) -> rpc::Result<()> {
	if target.plan.0.analytics.is_none() {
		return Ok(());
	}

	super::analytics::check_rollback(tx, target.number, environment, cluster).await
}

/// Points a recorded spec's notifications where the hub is now, and gives
/// the release's step for its database.
fn repoint(
	spec: &mut leptoskit_cloud_runtime::ReleaseSpec,
	hosted: Option<(
		crate::workers::DatabaseStep,
		crate::operator::ClusterNotifications,
		Uuid,
	)>,
) -> Option<crate::workers::DatabaseStep> {
	let (step, hub, tenant) = hosted?;
	super::notifications::point(spec, &hub, tenant);
	Some(step)
}

/// Points a recorded spec's database door where the cluster's server is now,
/// and gives the release's step for its database.
fn repoint_database(
	spec: &mut leptoskit_cloud_runtime::ReleaseSpec,
	database: Option<(crate::workers::DatabaseStep, Option<DatabaseAccess>)>,
) -> Option<crate::workers::DatabaseStep> {
	let (step, door) = database?;
	spec.policy.database = door;
	Some(step)
}

fn rollback_note(target: &Deployment) -> String {
	format!(
		"It runs #{}'s image again, built from the same source, and changes no schema. If the \
		 registry no longer keeps that image, the release fails and the live deployment keeps \
		 serving.",
		target.number
	)
}

pub(crate) async fn rollback(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	to: u64,
) -> rpc::Result<DeploymentSummary> {
	let (mut access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::Deploy,
	)
	.await?;
	// A grant past its date decides no limit or cap checked here.
	let services = &super::plans::settle_for_check(cx, &mut access.organization).await?;
	let environment = environment(cx.tx(), &project, environment_name).await?;
	let target = by_number(cx.tx(), &environment, to).await?;
	let environment_id = environment.id;
	let placement = Placement::query()
		.filter(|placement| placement.environment_id.eq(environment_id))
		.first(cx.tx())
		.await?;
	// One under way is said as under way, whichever it is, before what
	// the target is.
	refuse_in_flight(cx.tx(), &environment).await?;
	refuse_rollback(cx.tx(), &environment, &target, placement.as_ref()).await?;
	super::backups::refuse_restoring(cx.tx(), &environment).await?;
	super::billing::refuse_over_cap(cx.tx(), services.shipping(), &access).await?;
	let (Some(placement), Some(build), Some(spec)) =
		(placement, target.build.0.clone(), target.spec.0.clone())
	else {
		return Err(rpc::Error::conflict(format!(
			"rollback_unavailable: deployment #{to} of `{}` has no build to return to",
			environment.name
		)));
	};
	let target_scale = scale_of_plan(&target.plan.0);
	super::billing::refuse_scale_above_plan(
		services.shipping(),
		&access.organization,
		&target_scale,
		super::billing::ScaleFrom::Release,
	)?;
	// A rollback applies the spec as it was recorded, variables included.
	// Its secrets are read when the release is claimed, as they are now, so
	// each must still exist; a database's address and a tenant's token, from
	// their own rows, which must still be there.
	let database = rollback_database(cx.tx(), &target, &environment, placement.cluster_id).await?;
	let hosted =
		rollback_notifications(cx.tx(), &target, &environment, placement.cluster_id).await?;
	check_rollback_analytics(cx.tx(), &target, &environment, placement.cluster_id).await?;
	let missing = missing_secrets(cx.tx(), environment_id, &spec, &target.plan.0).await?;

	if !missing.is_empty() {
		// In the shape of every rollback refusal: the deployment, what it
		// needs, and the command that gives it.
		let (names, set) = secrets_wanted(&missing);
		return Err(rpc::Error::conflict(format!(
			"secret_missing: deployment #{to} of `{environment_name}` starts with {names}, which \
			 `{environment_name}` no longer has; {set}, or deploy instead"
		)));
	}

	let organization = access.organization.clone();
	let number = next_number(cx.tx(), &environment).await?;
	let mut spec = spec;
	spec.deployment = self::number(number);
	// The routes as recorded, less any custom domain the environment no
	// longer holds: it may be someone else's by now.
	let held = super::domains::for_release(cx.tx(), environment_id).await?;
	spec.routes
		.retain(|route| route.hostname == placement.hostname || held.contains(&route.hostname));
	super::domains::routing(cx.tx(), environment_id, &held).await?;

	// Its notifications and its database's door where they are now.
	let notifications = repoint(&mut spec, hosted);
	let database = repoint_database(&mut spec, database);
	spec.validate()
		.map_err(|error| rpc::Error::server(format!("a rollback's spec is invalid: {error}")))?;
	let signer = signer(cx.tx(), &access.caller, None).await?;
	let mut fine_print = fine_print(&target.plan.0, placement.schema_uncertain);
	fine_print.push(rollback_note(&target));
	let row = Box::pin(lifecycle::create(
		cx.tx(),
		NewDeployment {
			organization_id: organization.id,
			project_id: project.id,
			environment_id,
			number,
			state: lifecycle::queued(),
			in_flight_environment: None,
			live_environment: None,
			source: Json(Source::Rollback {
				deployment: target.id.uuid(),
			}),
			archive_id: None,
			rollback_of: Some(target.number),
			signer: Json(signer.clone()),
			config: Json(target.config.0.clone()),
			plan: Json(target.plan.0.clone()),
			lines: Json(rollback_lines(&target)),
			fine_print: Json(fine_print),
			cluster_id: placement.cluster_id,
			hostname: placement.hostname.clone(),
			build: Json(Some(build)),
			spec: Json(Some(spec.clone())),
			unknown: false,
			superseded_by: None,
		},
		vec![EventKind::Created { signer }],
	))
	.await?;
	let mut changing = Changing::new(row);
	// Nothing to build; the schema check is the one above.
	changing.advance(DeploymentState::Migrating)?;
	changing.advance(DeploymentState::RollingOut)?;
	let row = changing.save(cx.tx()).await?;
	let previous = live_number(cx.tx(), environment_id).await?;
	jobs::queue(
		cx.tx(),
		Queue {
			organization: organization.id,
			deployment: Some(row.id),
			environment: Some(environment_id),
			cluster: Some(placement.cluster_id),
			requirements: Vec::new(),
			max_attempts: 1,
			input: StoredInput::Release(Box::new(ReleaseInput {
				deployment: DeploymentRef {
					organization: organization.slug.clone(),
					project: project.slug.clone(),
					environment: environment.name.clone(),
					number: self::number(number),
				},
				spec: RuntimeValue(spec),
				migration: MigrationStep::None {
					reason: format!("a rollback to #{to} changes no schema"),
				},
				previous,
				database,
				notifications,
			})),
		},
	)
	.await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"deployment.rollback",
		Some(organization.id),
		Some(project.id),
		Some(format!("{} #{number} to #{to}", environment.name)),
		&client(cx.context()),
	)
	.await?;
	let waker = services.clone();
	cx.after_commit(async move { jobs::wake(&waker) });
	Ok(summary(&row, &project.slug, &environment.name))
}

/// The scale a deployment requests before cluster capability overrides (such
/// as a cluster without `wakes_sleeping`) adjust sleep or minimum replicas.
fn requested_scale(
	resolved: &ResolvedEnvironment,
	stored: Option<&crate::projects::EnvironmentScale>,
) -> crate::projects::EnvironmentScale {
	let from_resolved =
		|process: leptoskit_config::cloud::ResolvedProcess| crate::projects::ProcessScale {
			size: process.size,
			min: process.scale.min(),
			max: process.scale.max(),
			sleep: process.sleep,
		};
	let app = stored.map_or_else(
		|| from_resolved(resolved.app),
		|override_scale| override_scale.app,
	);
	let services = resolved
		.services
		.iter()
		.map(|(name, service)| {
			let entry = stored
				.and_then(|override_scale| override_scale.services.get(name).copied())
				.unwrap_or_else(|| from_resolved(service.process));
			(name.clone(), entry)
		})
		.collect();
	crate::projects::EnvironmentScale { app, services }
}

/// Converts a planned release's process sizes and replica counts back into an
/// [`crate::projects::EnvironmentScale`].
fn scale_of_plan(plan: &Plan) -> crate::projects::EnvironmentScale {
	let mut scale = crate::projects::EnvironmentScale::sleeping();

	for process in &plan.processes {
		let entry = crate::projects::ProcessScale {
			size: process.size,
			min: process.min,
			max: process.max,

			sleep: if process.sleep {
				crate::size::Sleep::WhenIdle
			} else {
				crate::size::Sleep::Never
			},
		};

		if process.kind == ProcessKind::App {
			scale.app = entry;
		} else {
			scale.services.insert(process.name.clone(), entry);
		}
	}

	scale
}

/// Lines for a live-scale release: process lines start as `Built` so
/// `release_finished` transitions them to `Live`, while migrations stay
/// `Skipped`.
fn scale_lines(live: &Deployment) -> Vec<Line> {
	let from = format!("#{}", live.number);
	live.lines
		.0
		.iter()
		.map(|old| match &old.kind {
			LineKind::Migrations => line(
				old.kind.clone(),
				old.title.clone(),
				format!("no change: scaling {from} changes no schema"),
				Stamp::Skipped,
			),
			_ => line(
				old.kind.clone(),
				old.title.clone(),
				format!("re-applying {from}'s image with updated scale"),
				Stamp::Built,
			),
		})
		.collect()
}

/// Whether `updated` increases compute capacity or awake commitment relative to
/// `previous`. Scaling strictly down or keeping capacity equal is permitted
/// even when an organisation has reached its monthly spend cap.
fn is_scaling_up(
	previous: &[leptoskit_cloud_runtime::Process],
	updated: &[leptoskit_cloud_runtime::Process],
) -> bool {
	updated.iter().any(|next| {
		let Some(prev) = previous
			.iter()
			.find(|candidate| candidate.name == next.name && candidate.kind == next.kind)
		else {
			return true;
		};
		next.resources.cpu_request_millis > prev.resources.cpu_request_millis
			|| next.resources.cpu_limit_millis > prev.resources.cpu_limit_millis
			|| next.resources.memory_mib > prev.resources.memory_mib
			|| next.scale.min > prev.scale.min
			|| next.scale.max > prev.scale.max
			|| (prev.scale.sleep && !next.scale.sleep)
	})
}

/// Updates `spec.processes` and `plan.processes` to match `scale`, honoring
/// cluster capabilities (`wakes_sleeping`), routing, and volume constraints.
/// Returns `true` if any process spec changed.
fn rescale_processes(
	spec: &mut leptoskit_cloud_runtime::ReleaseSpec,
	plan: &mut Plan,
	scale: &crate::projects::EnvironmentScale,
	facts: &ClusterFacts,
) -> bool {
	let previous = spec.processes.clone();

	for process in &mut spec.processes {
		let target = if process.kind == ProcessKind::App {
			Some(&scale.app)
		} else {
			scale.services.get(&process.name)
		};

		let Some(target) = target else {
			continue;
		};
		let planned_entry = plan
			.processes
			.iter_mut()
			.find(|candidate| candidate.name == process.name && candidate.kind == process.kind);
		let routed = planned_entry
			.as_ref()
			.map_or(process.kind == ProcessKind::App, |entry| entry.routed);

		let has_volume =
			!process.volumes.is_empty() || planned_entry.as_ref().is_some_and(|entry| entry.sqlite);

		let mut min = target.min;
		let mut max = target.max.max(1);
		let mut sleep = target.sleep == crate::size::Sleep::WhenIdle && min == 0;

		if sleep && (!facts.wakes_sleeping || !routed) {
			sleep = false;
		}

		if !sleep && min == 0 {
			min = 1;
		}

		if has_volume && max > 1 {
			max = 1;
		}

		min = min.min(max);

		process.resources = leptoskit_cloud_runtime::Resources {
			cpu_request_millis: target.size.cpu_request_millicores(),
			cpu_limit_millis: target.size.cpu_limit_millicores(),
			memory_mib: target.size.memory_mib(),
		};
		process.scale = leptoskit_cloud_runtime::Scale { min, max, sleep };

		if let Some(entry) = planned_entry {
			entry.size = target.size;
			entry.min = min;
			entry.max = max;
			entry.sleep = sleep;
		}
	}

	spec.processes != previous
}

/// Applies an updated environment scale immediately to a live deployment by
/// queueing a cluster release job using the live image and new process
/// resources/replicas. When the environment has no live deployment yet (or
/// already has a deployment or restore in flight, or an uncertain schema),
/// this is a no-op and the saved scale will apply on the next deploy.
/// A spend-cap suspension holds against a scale edit: it would queue a
/// release that wakes the environment, and only the sweep's resume and
/// `wake_environment`, which re-check the cap first, may end it. A plan
/// limit ends here once every process fits: `update_environment` held each
/// process it changed to the plan before it saved this scale, and
/// `apply_live_scale` queues nothing while one it left alone is still over,
/// so the release that applies the last fix starts the environment again
/// within the plan, as the refusals say ("change its scale to one the plan
/// allows"); the answer is `true` then. An idle
/// hibernation is one a release may end too. The cap's refusal is the one
/// `wake_environment` gives, and a scale edit takes no other operation's
/// turn.
///
/// # Errors
///
/// That refusal, or when the database fails.
async fn refuse_suspended_scale(
	tx: &Tx,
	shipping: &Shipping,
	access: &authorize::Access,
	placement: &Placement,
	environment: &Environment,
) -> rpc::Result<bool> {
	let lifts = placement.suspended_reason.as_deref() == Some("plan_limit_exceeded");

	match placement.suspended_reason.as_deref() {
		None | Some("idle_hibernation" | "plan_limit_exceeded") => {}
		Some("spend_cap_reached") => {
			return Err(super::billing::stopped_at_cap_for(tx, shipping, access).await?);
		}
		Some(other) => {
			return Err(rpc::Error::conflict(format!(
				"environment_suspended: the cloud stopped this environment for a reason this \
				 version doesn't know (`{other}`), so its scale can't change until that's lifted"
			)));
		}
	}

	if super::billing::environment_has_active_job(tx, environment.id).await? {
		return Err(still_busy(environment));
	}

	Ok(lifts)
}

/// Whether something holds `environment` now, so a release for its scale has
/// to wait: a deployment in flight, or a restore.
async fn is_held(tx: &Tx, environment: &Environment) -> rpc::Result<bool> {
	let id = environment.id;
	let in_flight = Deployment::query()
		.filter(|row| row.in_flight_environment.eq(Some(id)))
		.first(tx)
		.await?;

	Ok(in_flight.is_some()
		|| super::backups::refuse_restoring(tx, environment)
			.await
			.is_err())
}

/// `Conflict` (`secret_missing`) when `spec` starts with secrets that
/// `environment` no longer has, so it can't be started at another scale.
async fn refuse_scale_without_secrets(
	tx: &Tx,
	environment: &Environment,
	spec: &leptoskit_cloud_runtime::ReleaseSpec,
	plan: &Plan,
) -> rpc::Result<()> {
	let missing = missing_secrets(tx, environment.id, spec, plan).await?;

	if !missing.is_empty() {
		return Err(rpc::Error::conflict(format!(
			"secret_missing: scaling `{}` requires {} that it no longer has: {}. Set {} again, or \
			 deploy instead",
			environment.name,
			if missing.len() == 1 {
				"a secret"
			} else {
				"secrets"
			},
			missing.join(", "),
			if missing.len() == 1 { "it" } else { "them" },
		)));
	}

	Ok(())
}

/// `Conflict` (`secret_missing`) when `live` starts with secrets that
/// `environment` no longer has. A resume release replays the live spec, and
/// its secrets are read as they are now: one the environment no longer
/// keeps would wake nothing.
async fn refuse_wake_without_secrets(
	tx: &Tx,
	environment: &Environment,
	live: &Deployment,
) -> rpc::Result<()> {
	if let Some(spec) = live.spec.0.as_ref() {
		let missing = missing_secrets(tx, environment.id, spec, &live.plan.0).await?;

		if !missing.is_empty() {
			// As a rollback says it: what it needs, and the command that
			// gives it.
			let (names, set) = secrets_wanted(&missing);
			return Err(rpc::Error::conflict(format!(
				"secret_missing: waking `{}` needs {names}, which it no longer has; {set}, or \
				 deploy instead",
				environment.name,
			)));
		}
	}

	Ok(())
}

/// Queues the release that applies an environment's saved scale, and
/// answers whether it did: `false` when there's nothing live to restart, an
/// operation holds the environment, or a stop over the plan's limits holds.
pub(crate) async fn apply_live_scale(
	cx: &rpc::MutationCx,
	services: &super::Services,
	access: &authorize::Access,
	project: &Project,
	environment: &Environment,
) -> rpc::Result<bool> {
	let environment_id = environment.id;
	let Some(live) = Deployment::query()
		.filter(|row| row.live_environment.eq(Some(environment_id)))
		.first(cx.tx())
		.await?
	else {
		return Ok(false);
	};

	if is_held(cx.tx(), environment).await? {
		return Ok(false);
	}

	let Some(mut placement) = Placement::query()
		.filter(|row| row.environment_id.eq(environment_id))
		.first(cx.tx())
		.await?
		.filter(|row| !row.schema_uncertain)
	else {
		return Ok(false);
	};
	let lifts = refuse_suspended_scale(
		cx.tx(),
		services.shipping(),
		access,
		&placement,
		environment,
	)
	.await?;
	if let Err(over) = super::billing::refuse_scale_above_plan(
		services.shipping(),
		&access.organization,
		&environment.scale.0,
		super::billing::ScaleFrom::Saved(&environment.name),
	) {
		// Stopped over the plan's limits, a process the edit left alone is
		// still over: the edit is kept, and the stop holds until the edit
		// that brings the last one within them. A running environment
		// takes no release with a process over its plan.
		return if lifts { Ok(false) } else { Err(over) };
	}
	let (Some(build), Some(mut spec)) = (live.build.0.clone(), live.spec.0.clone()) else {
		return Ok(false);
	};

	let cluster_id = placement.cluster_id;
	let cluster = Cluster::query()
		.filter(|row| row.id.eq(cluster_id))
		.one(cx.tx())
		.await?;
	let previous_processes = spec.processes.clone();
	let mut plan = live.plan.0.clone();

	if !rescale_processes(&mut spec, &mut plan, &environment.scale.0, &cluster.facts.0) {
		return Ok(false);
	}

	if is_scaling_up(&previous_processes, &spec.processes) {
		super::billing::refuse_over_cap(cx.tx(), services.shipping(), access).await?;
	}

	let database = rollback_database(cx.tx(), &live, environment, placement.cluster_id).await?;
	let hosted = rollback_notifications(cx.tx(), &live, environment, placement.cluster_id).await?;
	check_rollback_analytics(cx.tx(), &live, environment, placement.cluster_id).await?;
	refuse_scale_without_secrets(cx.tx(), environment, &spec, &live.plan.0).await?;

	let database = repoint_database(&mut spec, database);
	let notifications = repoint(&mut spec, hosted);
	spec.policy.quota =
		leptoskit_cloud_runtime::Quota::for_release(&spec.processes, spec.database.as_ref());

	let number = next_number(cx.tx(), environment).await?;
	spec.deployment = self::number(number);
	let held = super::domains::for_release(cx.tx(), environment_id).await?;
	spec.routes
		.retain(|route| route.hostname == placement.hostname || held.contains(&route.hostname));
	super::domains::routing(cx.tx(), environment_id, &held).await?;
	spec.validate()
		.map_err(|error| rpc::Error::invalid(format!("invalid_scale: {error}")))?;

	let signer = signer(cx.tx(), &access.caller, None).await?;
	let lines = scale_lines(&live);
	let row = Box::pin(lifecycle::create(
		cx.tx(),
		NewDeployment {
			organization_id: access.organization.id,
			project_id: project.id,
			environment_id,
			number,
			state: lifecycle::queued(),
			in_flight_environment: None,
			live_environment: None,
			source: Json(Source::Rollback {
				deployment: live.id.uuid(),
			}),
			archive_id: None,
			rollback_of: Some(live.number),
			signer: Json(signer.clone()),
			config: Json(live.config.0.clone()),
			plan: Json(plan),
			lines: Json(lines),
			fine_print: Json(live.fine_print.0.clone()),
			cluster_id: placement.cluster_id,
			hostname: placement.hostname.clone(),
			build: Json(Some(build)),
			spec: Json(Some(spec.clone())),
			unknown: false,
			superseded_by: None,
		},
		vec![EventKind::Created { signer }],
	))
	.await?;
	let mut changing = Changing::new(row);
	changing.advance(DeploymentState::Migrating)?;
	changing.advance(DeploymentState::RollingOut)?;
	let row = changing.save(cx.tx()).await?;
	jobs::queue(
		cx.tx(),
		Queue {
			organization: access.organization.id,
			deployment: Some(row.id),
			environment: Some(environment_id),
			cluster: Some(placement.cluster_id),
			requirements: Vec::new(),
			max_attempts: 1,
			input: StoredInput::Release(Box::new(ReleaseInput {
				deployment: DeploymentRef {
					organization: access.organization.slug.clone(),
					project: project.slug.clone(),
					environment: environment.name.clone(),
					number: self::number(number),
				},
				spec: RuntimeValue(spec),
				migration: MigrationStep::None {
					reason: format!("scaling live deployment #{} changes no schema", live.number),
				},
				previous: Some(self::number(live.number)),
				database,
				notifications,
			})),
		},
	)
	.await?;
	// Stopped over the plan's limits, the release that applies a scale the
	// plan allows starts it again, as `wake_environment`'s does.
	if lifts {
		placement.suspended_reason = None;
		placement.save(cx.tx()).await?;
	}

	let waker = services.clone();
	cx.after_commit(async move { jobs::wake(&waker) });
	Ok(true)
}

/// The number of the deployment live in `environment`.
async fn live_number(tx: &Tx, environment: Id<Environment>) -> rpc::Result<Option<u64>> {
	Ok(Deployment::query()
		.filter(|row| row.live_environment.eq(Some(environment)))
		.first(tx)
		.await?
		.map(|row| number(row.number)))
}

/// Stops the jobs of a deployment that is being cancelled: a queued job is
/// abandoned, and a leased one is told to stop on its next `renew`.
async fn stop_jobs(tx: &Tx, deployment: Id<Deployment>) -> rpc::Result<()> {
	let jobs = Job::query()
		.filter(|job| {
			job.deployment_id.eq(Some(deployment))
				& (job.state.eq(JobState::Queued) | job.state.eq(JobState::Leased))
		})
		.all(tx)
		.await?;

	for mut job in jobs {
		if job.state == JobState::Queued {
			job.state = JobState::Abandoned;
		} else {
			job.cancel_requested = true;
		}

		job.save(tx).await?;
	}

	Ok(())
}

pub(crate) async fn cancel_deployment(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	number: u64,
) -> rpc::Result<DeploymentSummary> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::Deploy,
	)
	.await?;
	let environment = environment(cx.tx(), &project, environment_name).await?;
	let row = by_number(cx.tx(), &environment, number).await?;

	// Past its build it's changing what runs, and a finished one has
	// nothing left to stop: the list's words for each.
	let name = &environment.name;

	match row.state.0 {
		DeploymentState::Queued | DeploymentState::Building => {}
		DeploymentState::Migrating | DeploymentState::RollingOut => {
			return Err(rpc::Error::conflict(format!(
				"not_cancellable: deployment #{number} of `{name}` is {}, past where it can be \
				 stopped; wait for it to finish: `lk cloud deployments` lists it",
				row.state.0.name().replace('_', " ")
			)));
		}
		DeploymentState::Live
		| DeploymentState::Superseded
		| DeploymentState::Failed { .. }
		| DeploymentState::Cancelled => {
			let state = match row.state.0 {
				DeploymentState::Live => "is live",
				DeploymentState::Superseded => "already ran",
				DeploymentState::Failed { .. } => "already failed",
				_ => "is already cancelled",
			};
			return Err(rpc::Error::conflict(format!(
				"not_cancellable: deployment #{number} of `{name}` {state}, so there's nothing to \
				 stop; only a queued or building deployment can be"
			)));
		}
	}

	stop_jobs(cx.tx(), row.id).await?;
	let mut changing = Changing::new(row);
	changing.record(EventKind::CancelRequested);
	changing.stamp_all(Stamp::Pending, Stamp::Skipped);
	changing.stamp_all(Stamp::Working, Stamp::Skipped);
	changing.advance(DeploymentState::Cancelled)?;
	let row = changing.save(cx.tx()).await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"deployment.cancel",
		Some(access.organization.id),
		Some(project.id),
		Some(format!("{} #{number}", environment.name)),
		&client(cx.context()),
	)
	.await?;
	Ok(summary(&row, &project.slug, &environment.name))
}

pub(crate) async fn deployment(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	number: u64,
) -> rpc::Result<DeploymentSheet> {
	let (_, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	let environment = environment(cx.db(), &project, environment_name).await?;
	let row = by_number(cx.db(), &environment, number).await?;
	Ok(DeploymentSheet {
		deployment: summary(&row, &project.slug, &environment.name),
		lines: row.lines.0.clone(),
		fine_print: row.fine_print.0.clone(),
		hostname: Some(row.hostname.clone()),
		image: row.build.0.as_ref().map(|build| build.image.clone()),
		spec: row.spec.0.clone().map(RuntimeValue),
		superseded_by: row.superseded_by.map(self::number),
	})
}

pub(crate) async fn deployments(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
	environment_name: Option<String>,
	before: Option<Uuid>,
	limit: Option<u32>,
) -> rpc::Result<Vec<DeploymentSummary>> {
	let (_, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;

	let only = match &environment_name {
		Some(name) => Some(environment(cx.db(), &project, name).await?.id),
		None => None,
	};

	let project_id = project.id;
	let names: BTreeMap<Id<Environment>, String> = Environment::query()
		.filter(|row| row.project_id.eq(project_id))
		.all(cx.db())
		.await?
		.into_iter()
		.map(|row| (row.id, row.name))
		.collect();
	let limit = limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_DEPLOYMENTS_PAGE);
	let rows = Deployment::query()
		.filter(|row| {
			let mut condition = row.project_id.eq(project_id);

			if let Some(environment) = only {
				condition = condition & row.environment_id.eq(environment);
			}

			if let Some(before) = before {
				condition = condition & row.id.lt(Id::<Deployment>::from_uuid(before));
			}

			condition
		})
		.order_by(|row| row.id.desc())
		.limit(u64::from(limit))
		.all(cx.db())
		.await?;
	Ok(rows
		.iter()
		.map(|row| {
			let environment = names.get(&row.environment_id).map_or("", String::as_str);
			summary(row, &project.slug, environment)
		})
		.collect())
}

pub(crate) async fn deployment_events(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	number: u64,
) -> rpc::Result<Vec<DeploymentEvent>> {
	let (_, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	let environment = environment(cx.db(), &project, environment_name).await?;
	let row = by_number(cx.db(), &environment, number).await?;
	let id = row.id;
	let events = EventRecord::query()
		.filter(|event| event.deployment_id.eq(id))
		.order_by(|event| event.seq.asc())
		.all(cx.db())
		.await?;
	Ok(events
		.into_iter()
		.map(|event| DeploymentEvent {
			id: event.id.uuid(),
			seq: u32::try_from(event.seq).unwrap_or(u32::MAX),
			at: event.created_at,
			event: event.event.0,
		})
		.collect())
}

pub(crate) async fn in_flight(
	cx: &rpc::QueryCx,
	organization: &str,
) -> rpc::Result<Vec<InFlightDeployment>> {
	let access = authorize::organization(
		cx.db(),
		cx.context(),
		organization,
		Permission::ViewOrganization,
	)
	.await?;
	let organization_id = access.organization.id;
	let bound = access.caller.token().and_then(|token| token.project);
	let mut rows = Deployment::query()
		.filter(|row| {
			row.organization_id.eq(organization_id) & row.in_flight_environment.is_not_null()
		})
		.order_by(|row| row.created_at.asc())
		.all(cx.db())
		.await?;
	rows.retain(|row| bound.is_none_or(|bound| bound == row.project_id));

	if rows.is_empty() {
		return Ok(Vec::new());
	}

	// Someone sees what ships in the projects they see.
	let projects: BTreeMap<Id<Project>, String> =
		super::seen::projects(cx.db(), organization_id, access.membership, access.role)
			.await?
			.into_iter()
			.map(|(project, _)| (project.id, project.slug))
			.collect();
	let environments: Vec<Id<Environment>> = rows.iter().map(|row| row.environment_id).collect();
	let environments: BTreeMap<Id<Environment>, String> = Environment::query()
		.filter(|row| row.id.in_list(environments))
		.all(cx.db())
		.await?
		.into_iter()
		.map(|row| (row.id, row.name))
		.collect();

	Ok(rows
		.iter()
		.filter_map(|row| {
			Some(InFlightDeployment {
				id: row.id.uuid(),
				project: projects.get(&row.project_id)?.clone(),
				environment: environments
					.get(&row.environment_id)
					.cloned()
					.unwrap_or_default(),
				number: number(row.number),
				state: row.state.0,
				unknown: row.unknown,
				created_at: row.created_at,
			})
		})
		.collect())
}

/// Gives up on `environment`'s resume releases and suspends that no worker
/// has taken, before the environment is removed: a resume nobody has taken
/// points at rows that go away with it, and one left queued would fail its
/// cluster's every claim for good.
///
/// # Errors
///
/// When the database fails.
async fn abandon_queued(tx: &Tx, environment: Id<Environment>) -> rpc::Result<()> {
	let queued = Job::query()
		.filter(|job| {
			job.environment_id.eq(Some(environment))
				& (job.kind.eq(JobKind::Release) | job.kind.eq(JobKind::SuspendEnvironment))
				& job.state.eq(JobState::Queued)
		})
		.all(tx)
		.await?;

	for mut job in queued {
		job.state = JobState::Abandoned;
		job.save(tx).await?;
	}

	Ok(())
}

/// Readies an environment for deletion, in the deleting transaction: a
/// queued or building deployment stops (its build's worker learns it on
/// `renew`); one migrating or rolling out, or whose release is unknown,
/// refuses the deletion; and when the environment was placed, a removal is
/// queued for its cluster's worker, its placement keeping its hostname
/// until the cluster is known to be without the environment.
///
/// # Errors
///
/// `Conflict` (`deployment_in_flight`) while a release is under way.
pub(crate) async fn before_removal(
	tx: &Tx,
	organization: &Org,
	project: &Project,
	environment: &Environment,
) -> rpc::Result<Option<Job>> {
	let environment_id = environment.id;

	if let Some(row) = Deployment::query()
		.filter(|row| row.in_flight_environment.eq(Some(environment_id)))
		.first(tx)
		.await?
	{
		if matches!(
			row.state.0,
			DeploymentState::Queued | DeploymentState::Building
		) {
			stop_jobs(tx, row.id).await?;
		} else {
			return Err(rpc::Error::conflict(format!(
				"deployment_in_flight: deployment #{} of `{}` is {}; wait for it to finish before \
				 deleting the environment (`lk cloud deployments` lists it)",
				row.number,
				environment.name,
				row.state.0.name().replace('_', " ")
			)));
		}
	}

	let unsettled = Job::query()
		.filter(|job| {
			job.environment_id.eq(Some(environment_id))
				& job.kind.ne(JobKind::BuildServer)
				& (job.state.eq(JobState::Leased) | job.state.eq(JobState::Unknown))
		})
		.exists(tx)
		.await?;

	if unsettled {
		return Err(rpc::Error::conflict(format!(
			"deployment_in_flight: the cluster of `{}` is still applying or removing a release, or \
			 backing up or restoring its database, or it is publishing to a store, or an operator \
			 hasn't reconciled one; wait for it before deleting the environment",
			environment.name
		)));
	}

	// A backup, a restore, or a publish nobody has taken isn't worth taking
	// now. Neither is a resume release or a suspend: both would act on rows
	// the removal is about to take away.
	super::backups::abandon_queued(tx, environment_id).await?;
	super::publishing::abandon_queued(tx, environment_id).await?;
	abandon_queued(tx, environment_id).await?;

	let Some(mut placement) = Placement::query()
		.filter(|placement| placement.environment_id.eq(environment_id))
		.first(tx)
		.await?
	else {
		super::domains::environment_removed(tx, environment_id, false).await?;

		return Ok(None);
	};
	// The cluster may still answer at the environment's hostname and on
	// its domains until the removal is done: the placement and they keep
	// their hostnames until then.
	placement.removing = true;
	placement.save(tx).await?;
	super::domains::environment_removed(tx, environment_id, true).await?;
	// Its database goes with it: the row with the environment's, and (for
	// shared Postgres) the database itself when the cluster's worker removes
	// the environment. Dedicated CNPG clusters live inside the tenant's
	// namespace and are removed with the namespace.
	let (database, database_shard) = super::databases::for_environment(tx, environment_id)
		.await?
		.filter(|row| row.settings.0.size == crate::size::DatabaseSize::Shared)
		.map_or((None, None), |row| (Some(row.name), row.settings.0.shard));
	// And its notifications: the hub drops the tenant now, and the
	// cluster's worker its database.
	let notifications = super::notifications::removing(tx, environment_id).await?;
	// And its analytics, the same way.
	let analytics = super::analytics::removing(tx, environment_id).await?;
	let job = jobs::queue(
		tx,
		Queue {
			organization: organization.id,
			deployment: None,
			environment: Some(environment_id),
			cluster: Some(placement.cluster_id),
			requirements: Vec::new(),
			max_attempts: 1,
			input: StoredInput::DestroyEnvironment(DestroyEnvironmentInput {
				environment: RuntimeValue(environment_ref(organization, project, environment)),
				database,
				database_shard,
				notifications,
				analytics,
			}),
		},
	)
	.await?;
	Ok(Some(job))
}

/// The cluster no longer has `environment`: its placement, and its hold on
/// its hostname, go.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn placement_destroyed(
	tx: &impl leptoskit_db::Connection,
	environment: Id<Environment>,
) -> leptoskit_db::Result<()> {
	let rows = Placement::query()
		.filter(|placement| placement.environment_id.eq(environment))
		.all(tx)
		.await?;

	for mut row in rows {
		row.delete(tx).await?;
	}

	Ok(())
}

/// Records `event` on `job`'s deployment, while it exists.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn record(tx: &Tx, job: &Job, event: EventKind) -> rpc::Result<()> {
	if let Some(changing) = changing_for(tx, job).await? {
		lifecycle::record(tx, &changing.row, vec![event]).await?;
	}

	Ok(())
}

/// `job`'s deployment, to change, while it exists.
async fn changing_for(tx: &Tx, job: &Job) -> rpc::Result<Option<Changing>> {
	let Some(id) = job.deployment_id else {
		return Ok(None);
	};
	Ok(Deployment::query()
		.filter(|row| row.id.eq(id))
		.first(tx)
		.await?
		.map(Changing::new))
}

/// Fails a deployment in `stage` for `blocker`: lines nothing reached are
/// skipped.
fn fail(changing: &mut Changing, stage: Stage, blocker: Blocker) -> rpc::Result<()> {
	changing.stamp_all(Stamp::Pending, Stamp::Skipped);
	changing.stamp_all(Stamp::Working, Stamp::Skipped);
	changing.advance(DeploymentState::Failed { stage, blocker })
}

/// A claimed build: its deployment starts building.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn build_claimed(tx: &Tx, job: &Job, attempt: u32) -> rpc::Result<()> {
	let Some(mut changing) = changing_for(tx, job).await? else {
		return Ok(());
	};

	if changing.state() == DeploymentState::Queued {
		changing.advance(DeploymentState::Building)?;
	}

	changing.stamp(
		&LineKind::Server,
		Stamp::Working,
		Some(format!("building, attempt {attempt}")),
	);
	changing.record(EventKind::Claimed {
		job: job.id.uuid(),
		kind: job.kind,
		attempt,
	});
	changing.save(tx).await?;
	Ok(())
}

/// A claimed release or removal.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn release_claimed(tx: &Tx, job: &Job, attempt: u32) -> rpc::Result<()> {
	record(
		tx,
		job,
		EventKind::Claimed {
			job: job.id.uuid(),
			kind: job.kind,
			attempt,
		},
	)
	.await
}

/// Why a finished build may not release: the sweep suspended its placement
/// for a spend cap, or for a plan limit its own scale still passes, while it
/// ran or before. Queueing its release would wake the environment, and only
/// the sweep's resume and `wake_environment`, which re-check the limits
/// first, may end those suspensions. An idle hibernation is the one a
/// release may end; a plan limit ends here too when the new deployment's
/// scale fits the plan as it is now (`deploy` refused it otherwise), as
/// the refusals say ("change its scale to one the plan allows"): its
/// release starts the environment again, as `wake_environment`'s does.
async fn suspended_build_blocker(
	tx: &Tx,
	shipping: &Shipping,
	deployment: &Deployment,
) -> rpc::Result<Option<(String, Blocker)>> {
	let environment_id = deployment.environment_id;
	let mut placement = Placement::query()
		.filter(|placement| placement.environment_id.eq(environment_id))
		.one(tx)
		.await?;

	match placement.suspended_reason.as_deref() {
		Some(reason @ "spend_cap_reached") => {
			Ok(Some((reason.to_owned(), Blocker::SpendCapReached)))
		}
		Some(reason @ "plan_limit_exceeded") => {
			let organization = Org::one(tx, deployment.organization_id).await?;
			let environment = Environment::query()
				.filter(|environment| environment.id.eq(environment_id))
				.one(tx)
				.await?;
			let fits = super::billing::refuse_plan_limits_for_live(
				tx,
				shipping,
				&organization,
				&environment,
				&placement,
				deployment,
			)
			.await
			.is_ok();
			if !fits {
				return Ok(Some((reason.to_owned(), Blocker::QuotaExceeded)));
			}

			placement.suspended_reason = None;
			placement.save(tx).await?;
			Ok(None)
		}
		_ => Ok(None),
	}
}

/// What a build's outcome does to its deployment. A deployment that was
/// cancelled, or isn't building any more, keeps its state.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn build_finished(
	tx: &Tx,
	job: &Job,
	outcome: &BuildOutcome,
	issuer: &str,
	shipping: &Shipping,
) -> rpc::Result<()> {
	let Some(mut changing) = changing_for(tx, job).await? else {
		return Ok(());
	};

	if changing.state() != DeploymentState::Building {
		return Ok(());
	}

	match outcome {
		BuildOutcome::Succeeded(output) => {
			if let Some(stray) = stray_image(job, output) {
				changing.stamp(
					&LineKind::Server,
					Stamp::Failed,
					Some(detail(&format!(
						"the build named the image repository `{stray}`, not the one it was given"
					))),
				);
				fail(&mut changing, Stage::Building, Blocker::BuildFailed)?;
				changing.save(tx).await?;
				return Ok(());
			}

			if let Some(missing) = super::images::unstored(tx, job, output).await? {
				changing.stamp(
					&LineKind::Server,
					Stamp::Failed,
					Some(detail(&format!(
						"the build finished without handing over its image {}",
						short_image(missing)
					))),
				);
				fail(&mut changing, Stage::Building, Blocker::BuildFailed)?;
				changing.save(tx).await?;
				return Ok(());
			}

			// The deployment fails where it stands, with the blocker `deploy`
			// refuses with, instead of queueing a release past the
			// suspension.
			if let Some((reason, blocker)) =
				suspended_build_blocker(tx, shipping, &changing.row).await?
			{
				changing.stamp(
					&LineKind::Server,
					Stamp::Failed,
					Some(detail(&format!(
						"the environment is suspended for `{reason}`; nothing deploys until it \
						 resumes"
					))),
				);
				fail(&mut changing, Stage::Building, blocker)?;
				changing.save(tx).await?;
				return Ok(());
			}

			Box::pin(built(tx, changing, output, issuer)).await
		}
		BuildOutcome::Failed { reason, steps } => {
			changing.steps(&LineKind::Server, steps.clone());
			changing.stamp(&LineKind::Server, Stamp::Failed, Some(detail(reason)));
			fail(&mut changing, Stage::Building, Blocker::BuildFailed)?;
			changing.save(tx).await?;
			Ok(())
		}
		BuildOutcome::Stopped => {
			changing.stamp(
				&LineKind::Server,
				Stamp::Failed,
				Some("the build worker stopped without a result".to_owned()),
			);
			fail(&mut changing, Stage::Building, Blocker::BuildFailed)?;
			changing.save(tx).await?;
			Ok(())
		}
	}
}

/// The first image repository `output` names that isn't the one `job` gave
/// its build, if any: the server's image, or a process's own. A build's
/// images stay in its organisation's and project's repository.
fn stray_image<'o>(job: &Job, output: &'o BuildServerOutput) -> Option<&'o str> {
	let StoredInput::BuildServer {
		image_repository, ..
	} = &job.input.0
	else {
		return Some(output.image.repository.as_str());
	};

	output
		.images()
		.map(|image| image.repository.as_str())
		.find(|repository| *repository != image_repository)
}

/// Stamps what a successful build made: the server, each service, and the
/// web assets.
fn stamp_built(changing: &mut Changing, output: &BuildServerOutput) {
	let image = short_image(&output.image);
	changing.steps(&LineKind::Server, output.steps.clone());
	changing.stamp(
		&LineKind::Server,
		Stamp::Built,
		Some(format!("image {image}")),
	);

	for process in output
		.processes
		.iter()
		.filter(|process| process.name != APP)
	{
		let own = process.image.as_ref().map_or_else(
			|| format!("in the server's image {image}"),
			|own| format!("image {}", short_image(own)),
		);
		changing.stamp(
			&LineKind::Service {
				name: process.name.clone(),
			},
			Stamp::Built,
			Some(own),
		);
	}

	match &output.web_assets {
		Some(WebAssets::InImage { path }) => {
			changing.stamp(
				&LineKind::WebAssets,
				Stamp::Built,
				Some(format!("in the server's image, at `{path}`")),
			);
		}
		Some(WebAssets::Offloaded(offloaded)) => {
			changing.stamp(
				&LineKind::WebAssets,
				Stamp::Built,
				Some(format!(
					"offloaded {} files ({}) under `{}`",
					offloaded.file_count,
					bytes(i64::try_from(offloaded.total_bytes).unwrap_or(i64::MAX)),
					offloaded.prefix,
				)),
			);
		}
		None => {
			changing.stamp(
				&LineKind::WebAssets,
				Stamp::Skipped,
				Some("the server has no web assets".to_owned()),
			);
		}
	}
}

/// A build that succeeded: its spec is made, the schema checked, and its
/// release queued. The release trusts `issuer`, the cloud's, on its
/// `/auth/operator` routes.
#[expect(
	clippy::too_many_lines,
	reason = "stamps build output, resolves release spec and environment kind, and enqueues rollout atomically"
)]
async fn built(
	tx: &Tx,
	mut changing: Changing,
	output: &BuildServerOutput,
	issuer: &str,
) -> rpc::Result<()> {
	stamp_built(&mut changing, output);
	let (organization, project, environment) = owners(tx, &changing.row).await?;
	let cluster_id = changing.row.cluster_id;
	let cluster = Cluster::query()
		.filter(|cluster| cluster.id.eq(cluster_id))
		.one(tx)
		.await?;
	let hostname = changing.row.hostname.clone();
	// The environment's variables and secret names as they are now, when
	// the build ends: what was set while it built is in.
	let (variables, secrets) = super::config::for_release(tx, environment.id).await?;
	// And its verified domains: the hostnames that are its to route.
	let domains = super::domains::for_release(tx, environment.id).await?;
	let tenant = super::notifications::for_environment(tx, environment.id)
		.await?
		.filter(|_| changing.row.plan.0.notifications.is_some())
		.map(|row| row.id.uuid());
	let database_shard = if changing.row.plan.0.postgres.is_some() {
		super::databases::for_environment(tx, environment.id)
			.await?
			.and_then(|row| row.settings.0.shard)
	} else {
		None
	};

	let target = SpecTarget {
		environment: environment_ref(&organization, &project, &environment),
		environment_kind: environment.kind,
		deployment: number(changing.row.number),
		hostname: &hostname,
		cluster: &cluster.facts.0,
		database_shard: database_shard.as_deref(),
		variables: &variables,
		secrets: &secrets,
		domains: &domains,
		notifications: tenant,
		platform: Some(issuer),
	};

	let spec = match release::spec(&changing.row.plan.0, output, &target) {
		Ok(spec) => spec,
		Err(error) => {
			changing.stamp(
				&LineKind::Server,
				Stamp::Failed,
				Some(detail(&error.to_string())),
			);
			fail(&mut changing, Stage::Building, Blocker::BuildFailed)?;
			changing.save(tx).await?;
			return Ok(());
		}
	};

	changing.row.build = Json(Some(output.clone()));
	changing.row.spec = Json(Some(spec.clone()));
	// From here the cluster may be asked to route them.
	super::domains::routing(tx, environment.id, &domains).await?;
	changing.advance(DeploymentState::Migrating)?;

	// The schema check: the database's migrations must be where this
	// build's history starts.
	let environment_id = environment.id;
	let placement = Placement::query()
		.filter(|placement| placement.environment_id.eq(environment_id))
		.one(tx)
		.await?;
	let known = &placement.migrations.0;
	let carried = &output.migrations;

	if carried.len() < known.len() || carried[..known.len()] != known[..] {
		let applied: HashSet<_> = carried.iter().collect();
		let missing: Vec<&str> = known
			.iter()
			.filter(|migration| !applied.contains(migration))
			.map(|migration| migration.name.as_str())
			.collect();
		let why = if missing.is_empty() {
			"this build's migrations don't start with the ones the database has applied".to_owned()
		} else {
			detail(&format!(
				"the database has migrations this build doesn't know ({}); its server would \
				 refuse to start",
				missing.join(", ")
			))
		};

		changing.stamp(&LineKind::Migrations, Stamp::Failed, Some(why));
		fail(&mut changing, Stage::Migrating, Blocker::SchemaIncompatible)?;
		changing.save(tx).await?;

		return Ok(());
	}

	let pending: Vec<String> = carried[known.len()..]
		.iter()
		.map(|migration| migration.name.clone())
		.collect();
	let migration = if !changing.row.plan.0.database {
		MigrationStep::None {
			reason: "the app has no database".to_owned(),
		}
	} else if pending.is_empty() {
		changing.stamp(
			&LineKind::Migrations,
			Stamp::Skipped,
			Some("no new migrations: the database has every one this build carries".to_owned()),
		);
		MigrationStep::None {
			reason: "no new migrations".to_owned(),
		}
	} else {
		changing.stamp(
			&LineKind::Migrations,
			Stamp::Working,
			Some(detail(&format!(
				"the new server applies {} as it starts, before it answers `/readyz`: {}",
				plural(pending.len(), "migration"),
				pending.join(", ")
			))),
		);
		MigrationStep::AtStartup {
			history: history(carried),
			pending,
		}
	};

	let (database, notifications) = database_steps(
		tx,
		&changing.row.plan.0,
		environment_id,
		cluster.facts.0.postgres.as_ref(),
	)
	.await?;
	changing.advance(DeploymentState::RollingOut)?;
	let previous = live_number(tx, environment_id).await?;
	let deployment_number = number(changing.row.number);
	let deployment_id = changing.row.id;
	changing.save(tx).await?;
	jobs::queue(
		tx,
		Queue {
			organization: organization.id,
			deployment: Some(deployment_id),
			environment: Some(environment_id),
			cluster: Some(cluster.id),
			requirements: Vec::new(),
			max_attempts: 1,
			input: StoredInput::Release(Box::new(ReleaseInput {
				deployment: DeploymentRef {
					organization: organization.slug,
					project: project.slug,
					environment: environment.name,
					number: deployment_number,
				},
				spec: RuntimeValue(spec),
				migration,
				previous,
				database,
				notifications,
			})),
		},
	)
	.await?;
	Ok(())
}

/// What a release of `plan` tells its cluster's worker to make sure of:
/// the app's managed database, and its hosted notifications' database.
async fn database_steps(
	tx: &Tx,
	plan: &Plan,
	environment: Id<Environment>,
	server: Option<&crate::operator::ClusterPostgres>,
) -> rpc::Result<(
	Option<crate::workers::DatabaseStep>,
	Option<crate::workers::DatabaseStep>,
)> {
	let database = if plan.postgres.is_some() {
		let Some(step) = super::databases::step(tx, environment, server).await? else {
			return Err(rpc::Error::server(
				"a deployment planned with Postgres has no database",
			));
		};
		Some(step)
	} else {
		None
	};
	let notifications = if plan.notifications.is_some() {
		let Some(step) = super::notifications::step(tx, environment).await? else {
			return Err(rpc::Error::server(
				"a deployment planned with hosted notifications has no tenant",
			));
		};
		Some(step)
	} else {
		None
	};

	Ok((database, notifications))
}

/// Why [`queue_resume_release`] replays a suspended environment's release.
pub(crate) const RESUMING: &str = "resuming a suspended environment";

/// Queues a `Release` job that re-applies `live`'s saved [`ReleaseSpec`], for
/// `reason`: a suspended environment wakes back up, or one a failed release
/// left changed is put back, with its database, notifications, routes, and
/// leased secrets intact. Returns `false` if `live` has no saved spec to
/// replay, or a secret the spec names is no longer kept, so the caller
/// leaves a suspension recorded rather than waking nothing.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn queue_resume_release(
	tx: &Tx,
	organization: &Org,
	project: &Project,
	environment: &Environment,
	placement: &Placement,
	live: &Deployment,
	reason: &str,
) -> rpc::Result<bool> {
	let Some(mut spec) = live.spec.0.clone() else {
		return Ok(false);
	};
	let cluster_id = placement.cluster_id;
	let cluster = Cluster::query()
		.filter(|row| row.id.eq(cluster_id))
		.one(tx)
		.await?;
	let (database, notifications) = database_steps(
		tx,
		&live.plan.0,
		environment.id,
		cluster.facts.0.postgres.as_ref(),
	)
	.await?;
	// The spec's secrets are read as they are now, when the release is
	// claimed: a name the environment no longer keeps would wake nothing.
	let missing = missing_secrets(tx, environment.id, &spec, &live.plan.0).await?;

	if !missing.is_empty() {
		return Ok(false);
	}

	// The routes as recorded, less any custom domain the environment no
	// longer holds: it may be someone else's by now.
	let held = super::domains::for_release(tx, environment.id).await?;
	spec.routes
		.retain(|route| route.hostname == placement.hostname || held.contains(&route.hostname));
	super::domains::routing(tx, environment.id, &held).await?;
	let deployment_number = number(live.number);
	jobs::queue(
		tx,
		Queue {
			organization: organization.id,
			deployment: Some(live.id),
			environment: Some(environment.id),
			cluster: Some(placement.cluster_id),
			requirements: Vec::new(),
			max_attempts: 1,
			input: StoredInput::Release(Box::new(ReleaseInput {
				deployment: DeploymentRef {
					organization: organization.slug.clone(),
					project: project.slug.clone(),
					environment: environment.name.clone(),
					number: deployment_number,
				},
				spec: RuntimeValue(spec),
				migration: MigrationStep::None {
					reason: format!("{reason} changes no schema"),
				},
				previous: Some(deployment_number),
				database,
				notifications,
			})),
		},
	)
	.await?;
	Ok(true)
}

/// Wakes an idle-hibernated environment by queueing a resume `Release` job
/// that replays its live deployment's saved `ReleaseSpec`.
///
/// # Errors
///
/// `NotFound` when the project or environment doesn't exist; `Conflict` when
/// the environment isn't deployed, is stopped at the spend cap or with a
/// process still over its plan's limits, exceeds current billing/plan
/// limits, or has a deployment or cluster job already in flight. Stopped
/// over the limits with every process fitting now, it applies the saved
/// scale (`apply_live_scale`), which ends the stop.
pub(crate) async fn wake_environment(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	environment_name: &str,
) -> rpc::Result<crate::deployments::WakeResult> {
	let (mut access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::Deploy,
	)
	.await?;
	// A grant past its date decides no limit or cap checked here.
	let services = &super::plans::settle_for_check(cx, &mut access.organization).await?;
	let environment = environment(cx.tx(), &project, environment_name).await?;
	let environment_id = environment.id;
	let Some(mut placement) = Placement::query()
		.filter(|row| row.environment_id.eq(environment_id) & row.removing.eq(false))
		.first(cx.tx())
		.await?
	else {
		return Err(rpc::Error::conflict(format!(
			"not_deployed: nothing has shipped to `{environment_name}` yet, so there's nothing to \
			 wake: `lk cloud deploy`, in the app's folder, ships it"
		)));
	};

	match placement.suspended_reason.as_deref() {
		None => {
			return Ok(crate::deployments::WakeResult {
				queued: false,
				environment: environment.name,
			});
		}
		Some("spend_cap_reached") => {
			return Err(
				super::billing::stopped_at_cap_for(cx.tx(), services.shipping(), &access).await?,
			);
		}
		Some("plan_limit_exceeded") => {
			// A process still over the plan keeps the stop: its refusal names
			// the change that fits.
			if super::billing::refuse_scale_above_plan(
				services.shipping(),
				&access.organization,
				&environment.scale.0,
				super::billing::ScaleFrom::Release,
			)
			.is_err()
			{
				return Err(super::billing::stopped_over_limits(
					services.shipping(),
					&access.organization,
					&environment,
				));
			}
			// Every process fits now, but the edit that brought the last one
			// within the plan couldn't start it (a deployment or a restore
			// held the environment then): waking applies the saved scale, as
			// that edit would have, and ends the stop. When the live release
			// already runs this scale, the plan changed under it instead, and
			// the resume below replays it.
			refuse_in_flight(cx.tx(), &environment).await?;
			super::backups::refuse_restoring(cx.tx(), &environment).await?;
			if super::billing::environment_has_active_job(cx.tx(), environment_id).await? {
				return Err(still_busy(&environment));
			}

			super::billing::refuse_over_cap(cx.tx(), services.shipping(), &access).await?;
			if Box::pin(apply_live_scale(
				cx,
				services,
				&access,
				&project,
				&environment,
			))
			.await?
			{
				audit::record(
					cx.tx(),
					&Actor::from(&access.caller),
					"environment.wake",
					Some(access.organization.id),
					Some(project.id),
					Some(environment.name.clone()),
					&client(cx.context()),
				)
				.await?;
				return Ok(crate::deployments::WakeResult {
					queued: true,
					environment: environment.name,
				});
			}
		}
		Some("idle_hibernation") => {}
		Some(other) => {
			return Err(rpc::Error::conflict(format!(
				"environment_suspended: the cloud stopped this environment for a reason this \
				 version doesn't know (`{other}`), so a wake can't start it"
			)));
		}
	}

	super::billing::refuse_over_cap(cx.tx(), services.shipping(), &access).await?;
	let Some(live) = Deployment::query()
		.filter(|row| row.live_environment.eq(Some(environment_id)))
		.first(cx.tx())
		.await?
	else {
		return Err(rpc::Error::conflict(
			"wake_unavailable: this environment has no live deployment to wake",
		));
	};
	super::billing::refuse_plan_limits_for_live(
		cx.tx(),
		services.shipping(),
		&access.organization,
		&environment,
		&placement,
		&live,
	)
	.await?;
	refuse_wake_without_secrets(cx.tx(), &environment, &live).await?;
	refuse_in_flight(cx.tx(), &environment).await?;

	if super::billing::environment_has_active_job(cx.tx(), environment_id).await? {
		return Err(still_busy(&environment));
	}

	if !queue_resume_release(
		cx.tx(),
		&access.organization,
		&project,
		&environment,
		&placement,
		&live,
		RESUMING,
	)
	.await?
	{
		return Err(rpc::Error::conflict(
			"wake_unavailable: the live deployment has no saved release spec; deploy again",
		));
	}

	placement.suspended_reason = None;
	placement.save(cx.tx()).await?;

	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"environment.wake",
		Some(access.organization.id),
		Some(project.id),
		Some(environment.name.clone()),
		&client(cx.context()),
	)
	.await?;

	let waker = services.clone();
	cx.after_commit(async move { jobs::wake(&waker) });

	Ok(crate::deployments::WakeResult {
		queued: true,
		environment: environment.name,
	})
}

fn plural(count: usize, noun: &str) -> String {
	if count == 1 {
		format!("1 {noun}")
	} else {
		format!("{count} {noun}s")
	}
}

/// A build given up on: its deployment fails with `builder_unavailable`
/// where it stands.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn build_abandoned(tx: &Tx, job: &Job, reason: &str) -> rpc::Result<()> {
	let Some(mut changing) = changing_for(tx, job).await? else {
		return Ok(());
	};

	let stage = match changing.state() {
		DeploymentState::Queued => Stage::Queued,
		DeploymentState::Building => Stage::Building,
		_ => return Ok(()),
	};

	changing.stamp(&LineKind::Server, Stamp::Failed, Some(detail(reason)));
	fail(&mut changing, stage, Blocker::BuilderUnavailable)?;
	changing.save(tx).await?;
	Ok(())
}

/// The line a process's name stands for.
fn process_line(process: &str) -> LineKind {
	if process == APP {
		LineKind::Server
	} else {
		LineKind::Service {
			name: process.to_owned(),
		}
	}
}

/// Lines left unknown by a lapsed release, settled now its outcome is
/// known: migrations stay as the caller stamps them, the rest are built.
fn settle_unknown(changing: &mut Changing) {
	let kinds: Vec<LineKind> = changing
		.row
		.lines
		.0
		.iter()
		.filter(|line| line.stamp == Stamp::Unknown && line.kind != LineKind::Migrations)
		.map(|line| line.kind.clone())
		.collect();

	for kind in kinds {
		changing.stamp(&kind, Stamp::Built, None);
	}
}

/// Whether the release may have applied migrations: its line says the
/// server applies them, or that it is unknown whether it did.
fn migrations_pending(changing: &Changing) -> bool {
	changing.row.lines.0.iter().any(|line| {
		line.kind == LineKind::Migrations && matches!(line.stamp, Stamp::Working | Stamp::Unknown)
	})
}

/// Clears a placement's suspension only when it was an idle hibernation.
/// Spend-cap and plan-limit suspensions belong to the sweep's resume and
/// `wake_environment`, which re-check the limits before queueing a resume;
/// a plan limit ends too when a scale edit or a build that fits the plan
/// queues its release (`apply_live_scale`, `suspended_build_blocker`).
fn wake_if_idle_hibernation(placement: &mut Placement) {
	if placement
		.suspended_reason
		.as_deref()
		.is_none_or(|reason| reason == "idle_hibernation")
	{
		placement.suspended_reason = None;
	}
}

/// A resume settles the routes, notifications and analytics of the spec it
/// actually applied. Only billing suspensions remain recorded until application.
async fn resume_applied(
	tx: &Tx,
	job: &Job,
	live: &Deployment,
	input: &ReleaseInput,
) -> leptoskit_db::Result<()> {
	Placement::update()
		.filter(|row| {
			row.environment_id.eq(live.environment_id)
				& row.cluster_id.eq(live.cluster_id)
				& row.removing.eq(false)
				& (row.suspended_reason.eq("spend_cap_reached")
					| row.suspended_reason.eq("plan_limit_exceeded"))
		})
		.set(|row| row.suspended_reason, None)
		.run(tx)
		.await?;
	let routed = input
		.spec
		.0
		.routes
		.iter()
		.map(|route| route.hostname.as_str())
		.collect();
	super::domains::released(tx, live.environment_id, &routed).await?;
	tenants_released(tx, live, job).await
}

/// `deployment`'s release `job` was applied: its environment's tenants on the
/// cluster's shared services are served as its plan says.
async fn tenants_released(tx: &Tx, deployment: &Deployment, job: &Job) -> leptoskit_db::Result<()> {
	let environment = deployment.environment_id;
	let plan = &deployment.plan.0;
	super::notifications::released(tx, environment, plan.notifications.is_some(), job).await?;
	super::analytics::released(tx, environment, plan.analytics.is_some(), job).await
}

/// A release `job` ended. Whatever happened, a tenant's database may have the
/// password the release leased now: its shared service opens it again.
async fn tenants_release_ended(tx: &Tx, job: &Job) -> leptoskit_db::Result<()> {
	super::notifications::release_ended(tx, job).await?;
	super::analytics::release_ended(tx, job).await
}

/// What a release's outcome does to its deployment and the environment:
/// live, superseding the deployment before it, or failed while the
/// previous one keeps serving. It settles an unknown release too.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn release_finished(
	tx: &Tx,
	job: &Job,
	outcome: &ReleaseOutcome,
) -> rpc::Result<()> {
	tenants_release_ended(tx, job).await?;

	let Some(mut changing) = changing_for(tx, job).await? else {
		return Ok(());
	};

	let environment_id = changing.row.environment_id;

	// A resume release re-applies the spec its deployment already went live
	// with. Only its application ends a billing suspension. Until then the
	// job holds the environment's turn and a failure leaves it eligible
	// for the next sweep, without changing the live deployment.
	if changing.state() == DeploymentState::Live {
		if let (ReleaseOutcome::Applied, StoredInput::Release(input)) = (outcome, &job.input.0) {
			resume_applied(tx, job, &changing.row, input).await?;
		}

		return Ok(());
	}

	if changing.state() != DeploymentState::RollingOut {
		return Ok(());
	}

	let mut placement = Placement::query()
		.filter(|placement| placement.environment_id.eq(environment_id))
		.one(tx)
		.await?;

	if changing.row.unknown {
		changing.row.unknown = false;
		changing.record(EventKind::Reconciled {
			job: job.id.uuid(),
			outcome: match outcome {
				ReleaseOutcome::Applied => "applied",
				ReleaseOutcome::NotReady { .. } => "not_ready",
				ReleaseOutcome::MigrationsFailed { .. } => "migrations_failed",
			}
			.to_owned(),
		});
	}

	let pending = migrations_pending(&changing);

	match outcome {
		ReleaseOutcome::Applied => {
			if let Some(previous) = Deployment::query()
				.filter(|row| row.live_environment.eq(Some(environment_id)))
				.first(tx)
				.await?
			{
				let mut previous = Changing::new(previous);
				previous.advance(DeploymentState::Superseded)?;
				previous.row.superseded_by = Some(changing.row.number);
				previous.save(tx).await?;
			}

			if pending {
				changing.stamp(
					&LineKind::Migrations,
					Stamp::Migrated,
					Some("applied as the new server started".to_owned()),
				);
			}

			changing.stamp_all(Stamp::Built, Stamp::Live);
			changing.stamp_all(Stamp::Unknown, Stamp::Live);
			changing.advance(DeploymentState::Live)?;

			// Domains detached while a deployment still served them go
			// now, if this one doesn't.
			let routed: std::collections::BTreeSet<&str> = changing
				.row
				.spec
				.0
				.as_ref()
				.map(|spec| {
					spec.routes
						.iter()
						.map(|route| route.hostname.as_str())
						.collect()
				})
				.unwrap_or_default();
			super::domains::released(tx, environment_id, &routed).await?;

			if changing.row.plan.0.postgres.is_some() {
				super::databases::applied(tx, environment_id).await?;
			}

			tenants_released(tx, &changing.row, job).await?;

			wake_if_idle_hibernation(&mut placement);

			if changing.row.rollback_of.is_none() {
				if let Some(build) = changing.row.build.0.as_ref() {
					placement.migrations = Json(build.migrations.clone());
				}

				placement.schema_uncertain = false;

				sync_scale(tx, environment_id, scale_of_plan(&changing.row.plan.0)).await?;
			}
		}
		ReleaseOutcome::NotReady { process, reason } => {
			settle_unknown(&mut changing);

			if pending {
				changing.stamp(
					&LineKind::Migrations,
					Stamp::Unknown,
					Some("the new server may have applied them before it stopped".to_owned()),
				);
				placement.schema_uncertain = true;
			}

			changing.stamp(
				&process_line(process),
				Stamp::Failed,
				Some(detail(&format!("never became ready: {reason}"))),
			);
			fail(&mut changing, Stage::RollingOut, Blocker::NotReady)?;
		}
		ReleaseOutcome::MigrationsFailed { reason } => {
			settle_unknown(&mut changing);
			changing.stamp(&LineKind::Migrations, Stamp::Failed, Some(detail(reason)));
			placement.schema_uncertain = true;
			fail(&mut changing, Stage::RollingOut, Blocker::MigrationFailed)?;
		}
	}

	placement.save(tx).await?;
	changing.save(tx).await?;

	if !matches!(outcome, ReleaseOutcome::Applied) {
		restore_live(tx, &placement).await?;
	}

	Ok(())
}

/// Once a forward deployment goes live, the environment's stored scale
/// becomes the `deployed` one and `scale_differs` is cleared, so future
/// `leptoskit.toml` edits take effect again without losing a console
/// override if a deploy fails before going live.
async fn sync_scale(
	tx: &Tx,
	environment_id: Id<Environment>,
	deployed: crate::projects::EnvironmentScale,
) -> rpc::Result<()> {
	if let Some(mut row) = Environment::query()
		.filter(|row| row.id.eq(environment_id))
		.first(tx)
		.await?
		&& (row.scale_differs || row.scale.0 != deployed)
	{
		row.scale = Json(deployed);
		row.scale_differs = false;
		row.save(tx).await?;
	}

	Ok(())
}

/// Puts back the release that was live before one that failed. The failed
/// one is still what the cluster was last told to run: pods already serving
/// carry on, but one that is evicted, or an app that sleeps and wakes, would
/// come back as the version that never became ready, and a process that keeps
/// a volume was stopped to make way for it.
///
/// It is a job of its own, first in the environment's queue, so a deployment
/// that fixes the failure follows it. Its failure changes nothing and isn't
/// tried again. A first deployment has nothing to go back to, and a
/// suspended environment is put back when it wakes.
async fn restore_live(tx: &Tx, placement: &Placement) -> rpc::Result<()> {
	if placement.removing || placement.suspended_reason.is_some() {
		return Ok(());
	}

	let environment_id = placement.environment_id;
	let Some(live) = Deployment::query()
		.filter(|row| row.live_environment.eq(Some(environment_id)))
		.first(tx)
		.await?
	else {
		return Ok(());
	};
	let environment = Environment::query()
		.filter(|row| row.id.eq(environment_id))
		.one(tx)
		.await?;
	let project_id = environment.project_id;
	let project = Project::query()
		.filter(|row| row.id.eq(project_id))
		.one(tx)
		.await?;
	let organization_id = project.organization_id;

	let organization = Org::one(tx, organization_id).await?;

	if queue_resume_release(
		tx,
		&organization,
		&project,
		&environment,
		placement,
		&live,
		"putting the live release back after a failed one",
	)
	.await?
	{
		audit::record_organization_system(
			tx,
			"environment.restore",
			organization_id,
			Some(project_id),
			Some(format!("{} (to #{})", environment.name, live.number)),
		)
		.await?;
	}

	Ok(())
}

/// A release whose worker went quiet: what its cluster runs is unknown,
/// and the environment stays in flight until it is reconciled.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn release_unknown(tx: &Tx, job: &Job, reason: &str) -> rpc::Result<()> {
	let Some(mut changing) = changing_for(tx, job).await? else {
		return Ok(());
	};

	if changing.state() != DeploymentState::RollingOut {
		return Ok(());
	}

	changing.row.unknown = true;
	changing.stamp_all(Stamp::Built, Stamp::Unknown);
	changing.stamp_all(Stamp::Working, Stamp::Unknown);
	changing.record(EventKind::Reconciling {
		job: job.id.uuid(),
		reason: format!("{reason}; an operator reconciles it, or its worker reports its outcome"),
	});
	changing.save(tx).await?;
	Ok(())
}

/// An unknown release an operator found not applied: it fails as
/// interrupted, and the previous release keeps serving.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn release_interrupted(tx: &Tx, job: &Job, found: &str) -> rpc::Result<()> {
	let Some(mut changing) = changing_for(tx, job).await? else {
		return Ok(());
	};

	if changing.state() != DeploymentState::RollingOut {
		return Ok(());
	}

	let environment_id = changing.row.environment_id;
	let pending = migrations_pending(&changing);
	changing.row.unknown = false;
	changing.record(EventKind::Reconciled {
		job: job.id.uuid(),
		outcome: "not_applied".to_owned(),
	});
	settle_unknown(&mut changing);
	changing.stamp(
		&LineKind::Server,
		Stamp::Failed,
		Some(detail(&format!("interrupted: {found}"))),
	);

	if pending {
		let mut placement = Placement::query()
			.filter(|placement| placement.environment_id.eq(environment_id))
			.one(tx)
			.await?;
		placement.schema_uncertain = true;
		placement.save(tx).await?;
		changing.stamp(
			&LineKind::Migrations,
			Stamp::Unknown,
			Some("the new server may have applied them before it was interrupted".to_owned()),
		);
	}

	fail(&mut changing, Stage::RollingOut, Blocker::Interrupted)?;
	changing.save(tx).await?;
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn sizes_and_digests_read_plainly() {
		assert_eq!(bytes(12), "12 bytes");
		assert_eq!(bytes(1536), "1.5 KiB");
		assert_eq!(bytes(5 * 1024 * 1024), "5.0 MiB");
		assert_eq!(
			short(&format!("sha256:{}", "ab".repeat(32))),
			"sha256:abababababab"
		);
		assert_eq!(
			detail(&"x".repeat(600)).len(),
			MAX_DETAIL_LEN + '…'.len_utf8()
		);
	}

	#[test]
	fn a_migration_history_is_ordered_and_exact() {
		let one = MigrationFingerprint {
			name: "0001_init".to_owned(),
			checksum: "a".to_owned(),
		};
		let two = MigrationFingerprint {
			name: "0002_more".to_owned(),
			checksum: "b".to_owned(),
		};
		assert_eq!(
			history(&[one.clone(), two.clone()]),
			history(&[one.clone(), two.clone()])
		);
		assert_ne!(history(&[one.clone(), two.clone()]), history(&[two, one]));
	}

	#[test]
	fn cluster_eligibility_respects_draining_and_max_environments() {
		let open = ClusterFacts::default();
		assert!(cluster_is_eligible(0, &open));
		assert!(cluster_is_eligible(1_000_000, &open));

		let draining = ClusterFacts {
			draining: true,
			..ClusterFacts::default()
		};
		assert!(!cluster_is_eligible(0, &draining));

		let capped = ClusterFacts {
			max_environments: Some(500),
			..ClusterFacts::default()
		};
		assert!(cluster_is_eligible(499, &capped));
		assert!(!cluster_is_eligible(500, &capped));
		assert!(!cluster_is_eligible(501, &capped));
	}

	#[test]
	fn weighted_cluster_placement_is_exact_and_breaks_ties_for_oldest() {
		let small = ClusterFacts {
			weight: 100,
			..ClusterFacts::default()
		};
		let large = ClusterFacts {
			weight: 300,
			..ClusterFacts::default()
		};

		// Ties always keep current (oldest created_at).
		assert!(!better_cluster_candidate(0, &large, 0, &small, false));
		assert!(!better_cluster_candidate(3, &large, 1, &small, false));

		// Simulate 8 sequential placements: weight 100 vs 300 splits 2:6.
		let (mut on_small, mut on_large) = (0_u64, 0_u64);

		for _ in 0..8 {
			if better_cluster_candidate(on_large, &large, on_small, &small, false) {
				on_large += 1;
			} else {
				on_small += 1;
			}
		}

		assert_eq!((on_small, on_large), (2, 6));

		// Capped utilization ratio handles huge caps without overflow.
		let huge_a = ClusterFacts {
			max_environments: Some(u64::MAX),
			weight: 100,
			..ClusterFacts::default()
		};
		let huge_b = ClusterFacts {
			max_environments: Some(u64::MAX),
			weight: 200,
			..ClusterFacts::default()
		};
		assert!(better_cluster_candidate(
			1_000_000, &huge_b, 1_000_000, &huge_a, true
		));
		assert!(!better_cluster_candidate(
			2_000_000, &huge_b, 1_000_000, &huge_a, true
		));
	}

	#[tokio::test]
	async fn cluster_placement_counts_and_choose_cluster_handle_empty_and_removing() {
		let db = leptoskit_db::testing::sqlite_migrated(crate::MIGRATIONS).await;
		let system = db.system("test: cluster placement counts");

		assert!(
			cluster_placement_counts(&system, &[])
				.await
				.expect("empty counts")
				.is_empty()
		);
		assert!(
			choose_cluster(&system, "eu-central")
				.await
				.expect("empty region")
				.is_none()
		);

		let busy = crate::tables::NewCluster {
			name: "eu-busy".to_owned(),
			region: "eu-central".to_owned(),
			facts: Json(ClusterFacts::default()),
			capacity_notes: String::new(),
		}
		.insert(&system)
		.await
		.expect("busy cluster");
		let quiet = crate::tables::NewCluster {
			name: "eu-quiet".to_owned(),
			region: "eu-central".to_owned(),
			facts: Json(ClusterFacts::default()),
			capacity_notes: String::new(),
		}
		.insert(&system)
		.await
		.expect("quiet cluster");
		let draining = crate::tables::NewCluster {
			name: "eu-draining".to_owned(),
			region: "eu-central".to_owned(),
			facts: Json(ClusterFacts {
				draining: true,
				..ClusterFacts::default()
			}),
			capacity_notes: String::new(),
		}
		.insert(&system)
		.await
		.expect("draining cluster");

		for index in 0..2 {
			NewPlacement {
				environment_id: Id::new(),
				cluster_id: busy.id,
				hostname: format!("busy-{index}.apps.example.test"),
				removing: false,
				migrations: Json(Vec::new()),
				schema_uncertain: false,
				suspended_reason: None,
			}
			.insert(&system)
			.await
			.expect("busy placement");
		}
		// Removing placements must not count toward cluster load.
		NewPlacement {
			environment_id: Id::new(),
			cluster_id: quiet.id,
			hostname: "quiet-removing.apps.example.test".to_owned(),
			removing: true,
			migrations: Json(Vec::new()),
			schema_uncertain: false,
			suspended_reason: None,
		}
		.insert(&system)
		.await
		.expect("removing placement");
		NewPlacement {
			environment_id: Id::new(),
			cluster_id: quiet.id,
			hostname: "quiet-live.apps.example.test".to_owned(),
			removing: false,
			migrations: Json(Vec::new()),
			schema_uncertain: false,
			suspended_reason: None,
		}
		.insert(&system)
		.await
		.expect("live placement");

		let counts = cluster_placement_counts(&system, &[busy.id, quiet.id, draining.id])
			.await
			.expect("counts");
		assert_eq!(counts.get(&busy.id).copied(), Some(2));
		assert_eq!(counts.get(&quiet.id).copied(), Some(1));
		assert_eq!(counts.get(&draining.id).copied(), None);

		let chosen = choose_cluster(&system, "eu-central")
			.await
			.expect("choose")
			.expect("cluster chosen");
		assert_eq!(chosen.id, quiet.id);
	}
}
