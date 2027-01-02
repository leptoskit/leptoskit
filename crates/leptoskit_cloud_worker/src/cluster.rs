//! The cluster role: applying an environment's releases to the one
//! cluster the worker was paired for, and removing environments from it.
//!
//! A release goes through a [`Place`], which gives a
//! [`Runtime`](leptoskit_cloud_runtime::Runtime) for each job holding that
//! job's leased secrets, and the environment's managed Postgres database is
//! made sure of first, through [`Databases`]. The control plane never talks
//! to the cluster or to its Postgres server: this worker does, with
//! credentials that are its own.
//!
//! The worker trusts the control plane only so far. A database it is told
//! to make or drop must be the one named for the job's own environment,
//! and a release's policy must keep within the [`Bounds`] its operator set:
//! the runtime class pods run under, the one database server they may
//! reach, and the platform services, such as the cluster's notifications
//! hub, they may be bridged to.
//!
//! An environment whose notifications the cluster's hub serves has a second
//! database on the same server, named [`notifications_database_name`]. The
//! worker makes sure of it with each release, from the password leased as
//! [`DATABASE_URL_LEASE`](leptoskit_cloud::notifications::DATABASE_URL_LEASE),
//! and drops it with the environment. That lease is for the worker alone:
//! it is taken out of what the release's runtime is given, so no process
//! and no Kubernetes object ever holds it.
//!
//! Backups and restores dump and restore environments' managed databases
//! through the configured [`BackupStore`](crate::backups::BackupStore).

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::future::Future;
use std::path::Path;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use leptoskit_cloud::notifications::DATABASE_URL_LEASE;
use leptoskit_cloud::release::DATABASE_URL;
use leptoskit_cloud::workers::Assignment;
use leptoskit_cloud::workers::BackupDatabaseInput;
use leptoskit_cloud::workers::BackupOutcome;
use leptoskit_cloud::workers::BackupTaken;
use leptoskit_cloud::workers::DatabaseStep;
use leptoskit_cloud::workers::DestroyEnvironmentInput;
use leptoskit_cloud::workers::DestroyOutcome;
use leptoskit_cloud::workers::ImagePull;
use leptoskit_cloud::workers::JobInput;
use leptoskit_cloud::workers::JobOutcome;
use leptoskit_cloud::workers::ReleaseInput;
use leptoskit_cloud::workers::ReleaseOutcome;
use leptoskit_cloud::workers::RestoreDatabaseInput;
use leptoskit_cloud::workers::RestoreOutcome;
use leptoskit_cloud::workers::SuspendEnvironmentInput;
use leptoskit_cloud::workers::SuspendMode;
use leptoskit_cloud::workers::SuspendOutcome;
use leptoskit_cloud_runtime::Applied;
use leptoskit_cloud_runtime::ClusterProfile;
use leptoskit_cloud_runtime::DatabaseAccess;
use leptoskit_cloud_runtime::EnvironmentRef;
use leptoskit_cloud_runtime::PlatformService;
use leptoskit_cloud_runtime::Policy;
use leptoskit_cloud_runtime::ReleaseSpec;
use leptoskit_cloud_runtime::Runtime;
use leptoskit_cloud_runtime::RuntimeError;
use leptoskit_cloud_runtime::SecretValues;
use rustls::RootCertStore;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject as _;

use crate::backups::BackupMetadata;
use crate::backups::BackupStore;
use crate::logs::LogSink;

/// A boxed future, so the traits here work as trait objects.
pub type Pending<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The cluster a worker applies releases to.
pub trait Place: Send + Sync {
	/// A runtime for one job, holding `secrets`: the values behind the
	/// spec's `secret_env` that the claim leased to it.
	///
	/// # Errors
	///
	/// When the cluster can't be reached or the worker's credentials for
	/// it can't be read.
	fn runtime(&self, secrets: SecretValues)
	-> Pending<'_, Result<Box<dyn Runtime>, RuntimeError>>;
}

/// The Postgres server environments' managed databases are on.
pub trait Databases: Send + Sync {
	/// Makes sure the role and the database `step` names exist, as
	/// [`DatabaseStep`] sets out, with the role logging in with `password`.
	/// Doing so again changes nothing but the password.
	///
	/// The error is said in words for the deployment's sheet, and never
	/// holds the password.
	fn ensure<'a>(
		&'a self,
		step: &'a DatabaseStep,
		password: &'a str,
	) -> Pending<'a, Result<(), String>>;

	/// Drops the database `name` and its role, both called `name`, if they
	/// are there.
	fn remove<'a>(&'a self, name: &'a str) -> Pending<'a, Result<(), String>>;

	/// Measures on-disk size in bytes for every `env_<32hex>` shared database
	/// on the server in a single query.
	fn measure_all_database_bytes(&self) -> Pending<'_, Result<BTreeMap<String, u64>, String>> {
		Box::pin(async { Ok(BTreeMap::new()) })
	}

	/// Lists `env_<32hex>` shared databases currently configured with
	/// `default_transaction_read_only = on`.
	fn read_only_databases(&self) -> Pending<'_, Result<BTreeSet<String>, String>> {
		Box::pin(async { Ok(BTreeSet::new()) })
	}

	/// Toggles `default_transaction_read_only` on the named shared database.
	fn set_read_only<'a>(
		&'a self,
		_name: &'a str,
		_read_only: bool,
	) -> Pending<'a, Result<(), String>> {
		Box::pin(async { Ok(()) })
	}

	/// Dumps `database` in custom format to `dest`, returning `(bytes, sha256)`
	/// and aborting if `max_bytes` is exceeded.
	fn dump_database<'a>(
		&'a self,
		_database: &'a str,
		_max_bytes: Option<u64>,
		_dest: &'a Path,
	) -> Pending<'a, Result<(u64, String), String>> {
		Box::pin(async { Err("this database backend doesn't support database backups".to_owned()) })
	}

	/// Restores a verified custom-format dump at `dump_path` into `database`
	/// via a staging database and atomic rename swap.
	fn restore_database<'a>(
		&'a self,
		_database: &'a str,
		_dump_path: &'a Path,
	) -> Pending<'a, Result<(), String>> {
		Box::pin(async {
			Err("this database backend doesn't support database restores".to_owned())
		})
	}
}

/// A [`Place`] that is a Kubernetes cluster, reached with the worker's own
/// service account, or with a kubeconfig file while developing.
#[derive(Clone, Debug)]
pub struct Kubernetes {
	profile: ClusterProfile,
	kubeconfig: Option<PathBuf>,
	deadline: Duration,
	egress_metrics_url: Option<String>,
}

impl Kubernetes {
	/// The cluster the worker runs in, as `profile` describes it.
	#[must_use]
	pub fn in_cluster(profile: ClusterProfile, deadline: Duration) -> Self {
		Self {
			profile,
			kubeconfig: None,
			deadline,
			egress_metrics_url: None,
		}
	}

	/// The cluster `kubeconfig` names, for development.
	#[must_use]
	pub fn from_kubeconfig(
		kubeconfig: PathBuf,
		profile: ClusterProfile,
		deadline: Duration,
	) -> Self {
		Self {
			profile,
			kubeconfig: Some(kubeconfig),
			deadline,
			egress_metrics_url: None,
		}
	}

	/// Configures an optional Prometheus/Traefik metrics URL for per-namespace
	/// egress collection.
	#[must_use]
	pub fn with_egress_metrics_url(mut self, url: impl Into<String>) -> Self {
		self.egress_metrics_url = Some(url.into());
		self
	}
}

impl Place for Kubernetes {
	fn runtime(
		&self,
		secrets: SecretValues,
	) -> Pending<'_, Result<Box<dyn Runtime>, RuntimeError>> {
		Box::pin(async move {
			let mut cluster = match &self.kubeconfig {
				Some(path) => {
					leptoskit_cloud_runtime::Cluster::from_kubeconfig(
						path,
						self.profile.clone(),
						secrets,
						self.deadline,
					)
					.await?
				}
				None => leptoskit_cloud_runtime::Cluster::in_cluster(
					self.profile.clone(),
					secrets,
					self.deadline,
				)?,
			};
			if let Some(url) = &self.egress_metrics_url {
				cluster = cluster.with_egress_metrics_url(url.clone());
			}

			Ok(Box::new(cluster) as Box<dyn Runtime>)
		})
	}
}

/// What the operator lets a release's policy be, whatever the control
/// plane sends: a release outside them is refused before anything is
/// applied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bounds {
	/// The `RuntimeClass` every release's pods must run under. None lets a
	/// release keep the cluster's default.
	pub runtime_class: Option<String>,
	/// The one database server a release may open its network to. None
	/// refuses every release that asks for one.
	pub database: Option<DatabaseAccess>,
	/// The cluster's notifications hub, the one platform service a release
	/// may be bridged to, exactly as it is here. None refuses every release
	/// that names a platform service.
	pub notifications: Option<PlatformService>,
}

impl Bounds {
	/// Whether `policy` keeps within these bounds, and if not, why.
	///
	/// # Errors
	///
	/// Why, in words for the deployment's sheet.
	pub fn check(&self, policy: &Policy) -> Result<(), String> {
		if let Some(class) = &self.runtime_class
			&& policy.runtime_class.as_ref() != Some(class)
		{
			return Err(format!(
				"its processes don't run under the `{class}` runtime class this cluster requires"
			));
		}

		match (&policy.database, &self.database) {
			(None, _) => Ok(()),
			(Some(door), Some(allowed))
				if door.namespace == allowed.namespace
					&& door.port == allowed.port
					&& (door.pooler_port.is_none() || door.pooler_port == allowed.pooler_port) =>
			{
				Ok(())
			}
			(Some(_), _) => Err(
				"it opens its network to a database server that isn't this cluster's".to_owned(),
			),
		}
	}

	/// Whether every service in `platform` is one of these bounds', and if
	/// not, why.
	///
	/// # Errors
	///
	/// Why, in words for the deployment's sheet.
	pub fn reaches(&self, platform: &[PlatformService]) -> Result<(), String> {
		match platform
			.iter()
			.find(|service| self.notifications.as_ref() != Some(*service))
		{
			Some(service) => Err(format!(
				"it reaches a platform service, `{}`, that isn't this cluster's",
				service.name
			)),
			None => Ok(()),
		}
	}
}

/// The certificates in `pem`, written anew, and nothing else it may hold, such
/// as a key: they go to every app. None when there is no certificate, or when
/// what is in a certificate's place isn't one.
fn certificates_in(pem: &str) -> Option<String> {
	const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
	const END: &str = "-----END CERTIFICATE-----";
	const LINE: usize = 64;

	let mut roots = RootCertStore::empty();
	let mut certificates = String::new();

	for rest in pem.split(BEGIN).skip(1) {
		let (body, _) = rest.split_once(END)?;
		let block = [BEGIN, body, END].concat();
		let certificate = CertificateDer::from_pem_slice(block.as_bytes()).ok()?;
		let mut encoded = BASE64.encode(&certificate);
		// Base64 says nothing of what it encodes, which may be a key.
		roots.add(certificate).ok()?;

		certificates.extend([BEGIN, "\n"]);

		while !encoded.is_empty() {
			let rest = encoded.split_off(LINE.min(encoded.len()));
			certificates.extend([encoded.as_str(), "\n"]);
			encoded = rest;
		}

		certificates.extend([END, "\n"]);
	}

	(!certificates.is_empty()).then_some(certificates)
}

/// The name of `environment`'s managed database, and of its role, as the
/// control plane makes it: `env_` and the environment's ID in hex.
#[must_use]
pub fn database_name(environment: &EnvironmentRef) -> String {
	format!("env_{}", environment.environment.id.simple())
}

/// The name of `environment`'s hosted notifications database, and of its
/// role, as the control plane makes it: `ntf_` and the environment's ID in
/// hex.
#[must_use]
pub fn notifications_database_name(environment: &EnvironmentRef) -> String {
	format!("ntf_{}", environment.environment.id.simple())
}

/// The collector's private database and login for a verified environment.
#[must_use]
pub fn analytics_database_name(environment: &EnvironmentRef) -> String {
	format!("ana_{}", environment.environment.id.simple())
}

/// Whether `address`, the notifications database's leased URL, logs in as
/// `name`, and its password is in none of `secrets`, the values the
/// release's processes may be given: a control plane that leased it to the
/// app too would hand the tenant the hub's own database.
fn private_lease(
	address: Option<&str>,
	name: &str,
	secrets: &BTreeMap<String, String>,
) -> Result<(), String> {
	let address = address
		.and_then(|address| url::Url::parse(address).ok())
		.ok_or_else(|| "its address wasn't leased with the release".to_owned())?;
	let password = address.password().unwrap_or_default();

	if address.username() != name || password.is_empty() {
		return Err("its address isn't its role's".to_owned());
	}

	if secrets.values().any(|value| value.contains(password)) {
		return Err("its password is among what the app is given".to_owned());
	}

	Ok(())
}

/// What a cluster worker does with each kind of job.
#[derive(Clone)]
pub struct ClusterRole {
	place: Arc<dyn Place>,
	databases: Option<Arc<dyn Databases>>,
	/// Additional named shared Postgres shards (such as `"shared-2"`).
	database_shards: BTreeMap<String, Arc<dyn Databases>>,
	/// The files of the authorities that signed those servers' certificates.
	postgres_cas: Vec<PathBuf>,
	/// The authorities each tracked environment was given with a status report,
	/// and when. A release takes its environment out: it may have read them
	/// before that report, and written them after.
	given_postgres_cas: Arc<std::sync::Mutex<BTreeMap<uuid::Uuid, GivenPostgresCa>>>,
	backups: Option<BackupStore>,
	/// Timestamp of the last periodic expired-backup cleanup pass so status
	/// ticks prune expired dumps without scanning object storage on every tick.
	last_backup_prune: Arc<std::sync::Mutex<Option<std::time::Instant>>>,
	bounds: Bounds,
	/// Default per-database disk storage quota in bytes enforced on shared
	/// Postgres databases (`None` disables quota enforcement).
	storage_limit_bytes: Option<u64>,
	/// Optional per-database storage quota overrides reported via
	/// [`DatabaseStep::storage_limit_bytes`], keyed by database name
	/// (`env_<32hex>`). `Some(None)` marks a database explicitly unlimited.
	per_db_storage_limits: Arc<std::sync::Mutex<BTreeMap<String, Option<u64>>>>,
	/// Cached set of shared databases currently marked read-only so quota
	/// enforcement only issues `ALTER DATABASE` on state transitions.
	read_only_databases: Arc<std::sync::Mutex<BTreeSet<String>>>,
	/// Environments observed on this cluster since the worker started, keyed
	/// by environment ID, so periodic status and runtime-log reports keep
	/// `environment_status`, `runtime_logs`, and compute metering current.
	tracked: Arc<std::sync::Mutex<BTreeMap<uuid::Uuid, EnvironmentRef>>>,
	/// Per-environment log cursor tracking each pod's last accepted timestamp
	/// and exact messages seen at that millisecond so multi-pod scrapes and
	/// same-millisecond bursts are neither dropped nor duplicated.
	log_cursors: Arc<std::sync::Mutex<BTreeMap<uuid::Uuid, EnvLogCursor>>>,
}

/// The authorities an environment was given, and when.
type GivenPostgresCa = (Arc<str>, std::time::Instant);

/// How long an environment is taken to have the authorities it was given.
/// Another worker's release may have written older ones since.
const POSTGRES_CA_KEPT: Duration = Duration::from_hours(1);

#[derive(Clone, Debug, Default)]
struct EnvLogCursor {
	last_scrape: Option<std::time::Instant>,
	by_pod: BTreeMap<String, PodCursor>,
}

#[derive(Clone, Debug)]
struct PodCursor {
	at_millis: i64,
	seen_messages: BTreeSet<String>,
}

impl EnvLogCursor {
	fn since_seconds(&self) -> u64 {
		match self.last_scrape {
			Some(previous) => previous
				.elapsed()
				.as_secs()
				.saturating_add(15)
				.clamp(30, 3600),
			None => 300,
		}
	}

	fn is_unseen(&self, line: &leptoskit_cloud_runtime::LogLine) -> bool {
		let pod_key = pod_cursor_key(line);

		match self.by_pod.get(pod_key) {
			None => true,

			Some(cursor) if line.at_millis > cursor.at_millis => true,

			Some(cursor) if line.at_millis == cursor.at_millis => {
				!cursor.seen_messages.contains(&line.message)
			}

			Some(_) => false,
		}
	}

	fn advance<'a>(
		&mut self,
		accepted: impl IntoIterator<Item = &'a leptoskit_cloud_runtime::LogLine>,
	) {
		self.last_scrape = Some(std::time::Instant::now());

		for line in accepted {
			let pod_key = pod_cursor_key(line).to_owned();

			match self.by_pod.get_mut(&pod_key) {
				Some(cursor) if line.at_millis > cursor.at_millis => {
					cursor.at_millis = line.at_millis;
					cursor.seen_messages.clear();
					cursor.seen_messages.insert(line.message.clone());
				}

				Some(cursor) if line.at_millis == cursor.at_millis => {
					cursor.seen_messages.insert(line.message.clone());
				}

				Some(_) => {}
				None => {
					let mut seen_messages = BTreeSet::new();
					seen_messages.insert(line.message.clone());
					self.by_pod.insert(
						pod_key,
						PodCursor {
							at_millis: line.at_millis,
							seen_messages,
						},
					);
				}
			}
		}
	}
}

fn pod_cursor_key(line: &leptoskit_cloud_runtime::LogLine) -> &str {
	line.pod.as_deref().unwrap_or(line.process.as_str())
}

impl std::fmt::Debug for ClusterRole {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let tracked = self.tracked.lock().map_or(0, |guard| guard.len());
		let shards: Vec<&str> = self.database_shards.keys().map(String::as_str).collect();
		formatter
			.debug_struct("ClusterRole")
			.field("databases", &self.databases.is_some())
			.field("database_shards", &shards)
			.field("backups", &self.backups.is_some())
			.field("bounds", &self.bounds)
			.field("storage_limit_bytes", &self.storage_limit_bytes)
			.field("tracked_environments", &tracked)
			.finish_non_exhaustive()
	}
}

impl ClusterRole {
	/// Applies releases to `place`. Without [`databases`](Self::databases),
	/// a release that needs a managed database fails.
	#[must_use]
	pub fn new(place: Arc<dyn Place>) -> Self {
		Self {
			place,
			databases: None,
			database_shards: BTreeMap::new(),
			postgres_cas: Vec::new(),
			given_postgres_cas: Arc::default(),
			backups: None,
			last_backup_prune: Arc::default(),
			bounds: Bounds::default(),
			storage_limit_bytes: Some(
				crate::postgres::DEFAULT_STORAGE_LIMIT_MIB.saturating_mul(1024 * 1024),
			),
			per_db_storage_limits: Arc::default(),
			read_only_databases: Arc::default(),
			tracked: Arc::default(),
			log_cursors: Arc::default(),
		}
	}

	/// Refuses releases whose policy isn't within `bounds`.
	#[must_use]
	pub fn bounds(mut self, bounds: Bounds) -> Self {
		self.bounds = bounds;
		self
	}

	/// Makes environments' managed databases on `databases`.
	#[must_use]
	pub fn databases(mut self, databases: Arc<dyn Databases>) -> Self {
		self.databases = Some(databases);
		self
	}

	/// Registers an additional shared Postgres shard (such as `"shared-2"`).
	#[must_use]
	pub fn database_shard(
		mut self,
		name: impl Into<String>,
		databases: Arc<dyn Databases>,
	) -> Self {
		self.database_shards.insert(name.into(), databases);
		self
	}

	/// Gives apps the certificates in the PEM file `path`: the authority
	/// behind a shared Postgres server's certificate, for an app to check that
	/// server with. Call it once for each authority.
	#[must_use]
	pub fn postgres_ca(mut self, path: PathBuf) -> Self {
		if !self.postgres_cas.contains(&path) {
			self.postgres_cas.push(path);
		}

		self
	}

	/// The certificates in every file [`postgres_ca`](Self::postgres_ca)
	/// named, read again each time: `CloudNativePG` renews its authority, and
	/// the files follow. None without a file.
	async fn postgres_certificates(&self) -> Result<Option<String>, String> {
		let mut certificates = String::new();

		for path in &self.postgres_cas {
			let pem = tokio::fs::read_to_string(path).await.map_err(|error| {
				format!("the Postgres server's certificate authority couldn't be read: {error}")
			})?;
			// Left out, only the apps on that server would fail, with nothing
			// to say why.
			let found = certificates_in(&pem).ok_or(
				"the Postgres server's certificate authority holds no certificate, or a damaged \
				 one",
			)?;
			certificates.push_str(&found);
		}

		Ok((!certificates.is_empty()).then_some(certificates))
	}

	/// Gives each of `environments` the authorities as they are now, unless it
	/// was given the same within [`POSTGRES_CA_KEPT`]. One that can't be
	/// reached gets them the next time.
	async fn renew_postgres_ca(&self, runtime: &dyn Runtime, environments: &[EnvironmentRef]) {
		let certificates: Arc<str> = match self.postgres_certificates().await {
			Ok(Some(certificates)) => certificates.into(),
			Ok(None) => return,
			Err(error) => {
				eprintln!("leptoskit-cloud-worker: {error}");
				return;
			}
		};

		for environment in environments {
			let id = environment.environment.id;
			// Noted before it is done. A release that ends meanwhile takes the
			// note away, whichever of the two wrote last.
			if let Ok(mut given) = self.given_postgres_cas.lock() {
				if given.get(&id).is_some_and(|(before, at)| {
					*before == certificates && at.elapsed() < POSTGRES_CA_KEPT
				}) {
					continue;
				}

				given.insert(id, (Arc::clone(&certificates), std::time::Instant::now()));
			}

			if let Err(error) = runtime.renew_postgres_ca(environment, &certificates).await {
				self.forget_postgres_ca(id);
				eprintln!(
					"leptoskit-cloud-worker: environment {id} didn't get the Postgres server's \
					 renewed certificate authority: {error}"
				);
			}
		}
	}

	/// Has the next status report give the environment the authorities again.
	fn forget_postgres_ca(&self, environment_id: uuid::Uuid) {
		if let Ok(mut given) = self.given_postgres_cas.lock() {
			given.remove(&environment_id);
		}
	}

	/// Stores and retrieves database backups in `backups`.
	#[must_use]
	pub fn backups(mut self, backups: BackupStore) -> Self {
		self.backups = Some(backups);
		self
	}

	/// Sets the default per-database disk quota in MiB enforced on shared
	/// Postgres databases (`0` disables quota enforcement).
	#[must_use]
	pub fn storage_limit_mib(mut self, limit_mib: u64) -> Self {
		self.storage_limit_bytes = (limit_mib > 0).then(|| limit_mib.saturating_mul(1024 * 1024));
		self
	}

	/// Deletes expired backups from the configured [`BackupStore`], returning
	/// the number of dumps removed (`0` when no backup store is configured).
	///
	/// # Errors
	///
	/// Returns an error if the store cannot be scanned.
	pub async fn prune_expired_backups(&self) -> Result<usize, String> {
		let Some(backups) = &self.backups else {
			return Ok(0);
		};
		backups.prune_expired(chrono::Utc::now()).await
	}

	async fn maybe_prune_expired_backups(&self) {
		const PRUNE_EVERY: Duration = Duration::from_secs(600);

		if self.backups.is_none() {
			return;
		}

		let due = self.last_backup_prune.lock().is_ok_and(|mut guard| {
			let should = guard.is_none_or(|last| last.elapsed() >= PRUNE_EVERY);
			if should {
				*guard = Some(std::time::Instant::now());
			}

			should
		});

		if due && let Err(error) = self.prune_expired_backups().await {
			eprintln!("leptoskit-cloud-worker: expired backup cleanup failed: {error}");
		}
	}

	/// Records `environment` as active on this cluster for periodic status and
	/// log reporting.
	pub fn track(&self, environment: EnvironmentRef) {
		if let Ok(mut guard) = self.tracked.lock() {
			guard.insert(environment.environment.id, environment);
		}
	}

	/// Stops tracking `environment_id` for periodic status and log reporting.
	pub fn untrack(&self, environment_id: uuid::Uuid) {
		if let Ok(mut guard) = self.tracked.lock() {
			guard.remove(&environment_id);
		}

		if let Ok(mut guard) = self.log_cursors.lock() {
			guard.remove(&environment_id);
		}

		self.forget_postgres_ca(environment_id);

		let db_name = format!("env_{}", environment_id.simple());

		if let Ok(mut guard) = self.per_db_storage_limits.lock() {
			guard.remove(&db_name);
		}

		if let Ok(mut guard) = self.read_only_databases.lock() {
			guard.remove(&db_name);
		}
	}

	/// Effective storage quota in bytes for `db_name`, considering any
	/// per-database override first and then the worker's default.
	fn effective_storage_limit(&self, db_name: &str) -> Option<u64> {
		if let Ok(guard) = self.per_db_storage_limits.lock()
			&& let Some(override_limit) = guard.get(db_name)
		{
			return *override_limit;
		}
		self.storage_limit_bytes
	}

	/// Re-hydrates tracked environments from the control plane on startup so
	/// periodic status reporting, runtime logs, and compute metering resume
	/// immediately after a cluster worker pod restarts.
	///
	/// # Errors
	///
	/// Returns [`crate::client::CallError`] if the control plane cannot be
	/// reached or rejects the worker's key.
	pub async fn rehydrate(
		&self,
		control: &crate::client::Control,
	) -> Result<usize, crate::client::CallError> {
		let placed = control.cluster_environments().await?;
		let count = placed.len();

		for entry in placed {
			self.track(entry.environment.0);
		}

		Ok(count)
	}

	/// Snapshot of environments currently tracked for status reporting.
	#[must_use]
	pub fn tracked_environments(&self) -> Vec<EnvironmentRef> {
		self.tracked
			.lock()
			.map(|guard| guard.values().cloned().collect())
			.unwrap_or_default()
	}

	fn databases_for(&self, shard: Option<&str>) -> Result<&Arc<dyn Databases>, String> {
		match shard {
			None => self
				.databases
				.as_ref()
				.ok_or_else(|| "this cluster's worker has no database server".to_owned()),
			Some(name) => self.database_shards.get(name).ok_or_else(|| {
				format!("this cluster's worker has no Postgres shard named `{name}`")
			}),
		}
	}

	/// Measures all shared Postgres databases across the primary server and all
	/// configured shards, enforcing per-database disk storage quotas on each
	/// shard independently (flipping over-quota databases to
	/// `default_transaction_read_only = on` and restoring read-write once back
	/// under limit).
	async fn meter_and_enforce_shared_databases(&self) -> BTreeMap<String, u64> {
		let mut servers: Vec<(&str, &Arc<dyn Databases>)> = Vec::new();

		if let Some(primary) = &self.databases {
			servers.push(("shared", primary));
		}

		for (name, databases) in &self.database_shards {
			servers.push((name.as_str(), databases));
		}

		if servers.is_empty() {
			return BTreeMap::new();
		}

		let cached_read_only = self
			.read_only_databases
			.lock()
			.map(|guard| guard.clone())
			.unwrap_or_default();
		let mut all_sizes = BTreeMap::new();
		let mut merged_read_only = BTreeSet::new();

		for (shard_label, databases) in servers {
			let (db_sizes, shard_read_only) = self
				.meter_and_enforce_shard(shard_label, databases, &cached_read_only)
				.await;
			merged_read_only.extend(shard_read_only);
			all_sizes.extend(db_sizes);
		}

		if let Ok(mut guard) = self.read_only_databases.lock() {
			*guard = merged_read_only;
		}

		all_sizes
	}

	async fn meter_and_enforce_shard(
		&self,
		shard_label: &str,
		databases: &Arc<dyn Databases>,
		cached_read_only: &BTreeSet<String>,
	) -> (BTreeMap<String, u64>, BTreeSet<String>) {
		let db_sizes = match databases.measure_all_database_bytes().await {
			Ok(sizes) => sizes,
			Err(error) => {
				eprintln!(
					"leptoskit-cloud-worker: shared Postgres size scrape failed on \
					 `{shard_label}`: {error}"
				);
				return (BTreeMap::new(), BTreeSet::new());
			}
		};

		let mut current_read_only = match databases.read_only_databases().await {
			Ok(set) => set,
			Err(error) => {
				eprintln!(
					"leptoskit-cloud-worker: shared Postgres read-only check failed on \
					 `{shard_label}`: {error}"
				);
				cached_read_only
					.iter()
					.filter(|name| db_sizes.contains_key(*name))
					.cloned()
					.collect()
			}
		};

		for (db_name, &bytes) in &db_sizes {
			let currently_ro = current_read_only.contains(db_name);
			let should_be_ro = self
				.effective_storage_limit(db_name)
				.filter(|limit| *limit > 0)
				.is_some_and(|limit| bytes > limit);

			if should_be_ro == currently_ro {
				continue;
			}

			match databases.set_read_only(db_name, should_be_ro).await {
				Ok(()) if should_be_ro => {
					current_read_only.insert(db_name.clone());
					eprintln!(
						"leptoskit-cloud-worker: database {db_name} on `{shard_label}` exceeded \
						 storage quota ({bytes} bytes); flipped to read-only"
					);
				}

				Ok(()) => {
					current_read_only.remove(db_name);
					eprintln!(
						"leptoskit-cloud-worker: database {db_name} on `{shard_label}` is within \
						 storage quota ({bytes} bytes); restored read-write"
					);
				}
				Err(error) => {
					eprintln!(
						"leptoskit-cloud-worker: failed to toggle read-only={should_be_ro} on \
						 {db_name} (`{shard_label}`): {error}"
					);
				}
			}
		}

		(db_sizes, current_read_only)
	}

	/// Scrapes `Runtime::status` and recent `Runtime::logs` for every tracked
	/// environment concurrently (bounded to 16 in-flight scrapes) and reports
	/// them to `control` in batches of
	/// [`leptoskit_cloud::workers::MAX_STATUS_BATCH`]
	/// via `report_status_batch` (falling back to per-environment
	/// `report_status` against older control planes that return 404).
	///
	/// Also runs a single batch Postgres size scrape across shared databases
	/// to populate `Observed::database_bytes` and enforce shared DB storage
	/// quotas.
	///
	/// Environments that the control plane reports as unknown or
	/// `environment_not_found` are automatically untracked. Returns
	/// `(environment_id, result)` for every report attempted.
	pub async fn report_all(
		&self,
		control: &crate::client::Control,
	) -> Vec<(
		uuid::Uuid,
		Result<leptoskit_cloud::workers::StatusReceived, crate::client::CallError>,
	)> {
		const SCRAPE_CONCURRENCY: usize = 16;

		self.maybe_prune_expired_backups().await;

		let environments = self.tracked_environments();

		if environments.is_empty() {
			return Vec::new();
		}

		let runtime: Arc<dyn Runtime> = match self.place.runtime(SecretValues::default()).await {
			Ok(runtime) => Arc::from(runtime),
			Err(error) => {
				eprintln!("leptoskit-cloud-worker: status scrape couldn't reach cluster: {error}");
				return Vec::new();
			}
		};

		runtime.begin_scrape_tick();

		self.renew_postgres_ca(runtime.as_ref(), &environments)
			.await;

		let db_sizes = Arc::new(self.meter_and_enforce_shared_databases().await);
		let scraped = self
			.scrape_environments_concurrently(environments, runtime, db_sizes, SCRAPE_CONCURRENCY)
			.await;

		if scraped.is_empty() {
			return Vec::new();
		}

		self.submit_scraped_reports(control, scraped).await
	}

	async fn scrape_environments_concurrently(
		&self,
		environments: Vec<EnvironmentRef>,
		runtime: Arc<dyn Runtime>,
		db_sizes: Arc<BTreeMap<String, u64>>,
		concurrency: usize,
	) -> Vec<(
		uuid::Uuid,
		leptoskit_cloud_runtime::Observed,
		Vec<leptoskit_cloud_runtime::LogLine>,
	)> {
		let limit = u32::try_from(leptoskit_cloud::workers::MAX_STATUS_LOG_LINES).unwrap_or(500);
		let permits = Arc::new(tokio::sync::Semaphore::new(concurrency.max(1)));
		let mut tasks = tokio::task::JoinSet::new();

		for (order, environment) in environments.into_iter().enumerate() {
			let Ok(permit) = Arc::clone(&permits).acquire_owned().await else {
				break;
			};
			let runtime = Arc::clone(&runtime);
			let db_sizes = Arc::clone(&db_sizes);
			let log_cursors = Arc::clone(&self.log_cursors);

			tasks.spawn(async move {
				let _permit = permit;
				let env_id = environment.environment.id;
				let mut observed = match runtime.status(&environment).await {
					Ok(observed) => observed,
					Err(error) => {
						eprintln!(
							"leptoskit-cloud-worker: status scrape for environment {env_id} \
							 failed: {error}"
						);
						return None;
					}
				};

				let db_name = database_name(&environment);
				if let Some(&bytes) = db_sizes.get(&db_name) {
					observed.database_bytes = Some(bytes);
				}

				let cursor = log_cursors
					.lock()
					.ok()
					.and_then(|guard| guard.get(&env_id).cloned())
					.unwrap_or_default();
				let query = leptoskit_cloud_runtime::LogQuery {
					process: None,
					since_seconds: Some(cursor.since_seconds()),
					limit: Some(limit),
				};
				let mut log_lines = match runtime.logs(&environment, &query).await {
					Ok(lines) => lines,
					Err(error) => {
						eprintln!(
							"leptoskit-cloud-worker: runtime log scrape for environment {env_id} \
							 failed: {error}"
						);
						Vec::new()
					}
				};

				// Sort chronologically across pods before deduplicating and
				// capping so oldest lines are dropped first and newer lines
				// stay in order.
				log_lines.sort_by(|left, right| {
					left.at_millis
						.cmp(&right.at_millis)
						.then_with(|| pod_cursor_key(left).cmp(pod_cursor_key(right)))
						.then_with(|| left.process.cmp(&right.process))
				});
				log_lines.retain(|line| cursor.is_unseen(line));
				if log_lines.len() > leptoskit_cloud::workers::MAX_STATUS_LOG_LINES {
					let drop_count =
						log_lines.len() - leptoskit_cloud::workers::MAX_STATUS_LOG_LINES;
					log_lines.drain(..drop_count);
				}

				Some((order, env_id, observed, log_lines))
			});
		}

		let mut ordered = Vec::new();

		while let Some(joined) = tasks.join_next().await {
			if let Ok(Some(item)) = joined {
				ordered.push(item);
			}
		}

		ordered.sort_by_key(|(order, ..)| *order);
		ordered
			.into_iter()
			.map(|(_, env_id, observed, log_lines)| (env_id, observed, log_lines))
			.collect()
	}

	async fn submit_scraped_reports(
		&self,
		control: &crate::client::Control,
		scraped: Vec<(
			uuid::Uuid,
			leptoskit_cloud_runtime::Observed,
			Vec<leptoskit_cloud_runtime::LogLine>,
		)>,
	) -> Vec<(
		uuid::Uuid,
		Result<leptoskit_cloud::workers::StatusReceived, crate::client::CallError>,
	)> {
		let mut results = Vec::with_capacity(scraped.len());
		let mut use_single_fallback = false;
		let mut iter = scraped.into_iter().peekable();

		while iter.peek().is_some() {
			let chunk: Vec<_> = iter
				.by_ref()
				.take(leptoskit_cloud::workers::MAX_STATUS_BATCH)
				.collect();

			if use_single_fallback {
				let revoked = self
					.submit_chunk_individually(control, chunk, &mut results)
					.await;

				if revoked {
					break;
				}

				continue;
			}

			let batch_items: Vec<leptoskit_cloud::workers::StatusBatchItem> = chunk
				.iter()
				.map(
					|(env_id, observed, log_lines)| leptoskit_cloud::workers::StatusBatchItem {
						environment: *env_id,
						observed: leptoskit_cloud::workers::RuntimeValue(observed.clone()),
						logs: log_lines
							.iter()
							.cloned()
							.map(leptoskit_cloud::workers::RuntimeValue)
							.collect(),
					},
				)
				.collect();

			match control.report_status_batch(batch_items).await {
				Ok(report) => self.record_batch_report(chunk, report, &mut results),
				Err(crate::client::CallError::Rejected { status: 404, .. }) => {
					use_single_fallback = true;
					let revoked = self
						.submit_chunk_individually(control, chunk, &mut results)
						.await;
					if revoked {
						break;
					}
				}
				Err(error) => {
					let unauthorized = error.is_unauthorized();
					eprintln!("leptoskit-cloud-worker: report_status_batch failed: {error}");
					for (env_id, ..) in chunk {
						results.push((env_id, Err(error.clone())));
					}
					if unauthorized {
						break;
					}
				}
			}
		}

		results
	}

	fn record_batch_report(
		&self,
		chunk: Vec<(
			uuid::Uuid,
			leptoskit_cloud_runtime::Observed,
			Vec<leptoskit_cloud_runtime::LogLine>,
		)>,
		report: leptoskit_cloud::workers::StatusBatchReport,
		results: &mut Vec<(
			uuid::Uuid,
			Result<leptoskit_cloud::workers::StatusReceived, crate::client::CallError>,
		)>,
	) {
		let sent_by_env: BTreeMap<uuid::Uuid, Vec<leptoskit_cloud_runtime::LogLine>> = chunk
			.into_iter()
			.map(|(env_id, _, log_lines)| (env_id, log_lines))
			.collect();

		for env_id in report.unknown {
			self.untrack(env_id);
		}

		for received in report.items {
			let env_id = received.environment;

			if let Some(sent) = sent_by_env.get(&env_id) {
				let accepted = usize::try_from(received.log_lines)
					.unwrap_or(sent.len())
					.min(sent.len());

				if let Ok(mut guard) = self.log_cursors.lock() {
					guard.entry(env_id).or_default().advance(&sent[..accepted]);
				}
			}

			results.push((env_id, Ok(received)));
		}
	}

	async fn submit_chunk_individually(
		&self,
		control: &crate::client::Control,
		chunk: Vec<(
			uuid::Uuid,
			leptoskit_cloud_runtime::Observed,
			Vec<leptoskit_cloud_runtime::LogLine>,
		)>,
		results: &mut Vec<(
			uuid::Uuid,
			Result<leptoskit_cloud::workers::StatusReceived, crate::client::CallError>,
		)>,
	) -> bool {
		for (env_id, observed, log_lines) in chunk {
			let sent = log_lines.clone();
			let outcome = control.report_status(env_id, observed, log_lines).await;
			let unauthorized = outcome
				.as_ref()
				.is_err_and(crate::client::CallError::is_unauthorized);

			match &outcome {
				Ok(received) => {
					let accepted = usize::try_from(received.log_lines)
						.unwrap_or(sent.len())
						.min(sent.len());
					if let Ok(mut guard) = self.log_cursors.lock() {
						guard.entry(env_id).or_default().advance(&sent[..accepted]);
					}
				}

				Err(error) if error.is("environment_not_found") => {
					self.untrack(env_id);
				}

				Err(error) => {
					eprintln!(
						"leptoskit-cloud-worker: report_status for environment {env_id} failed: \
						 {error}"
					);
				}
			}

			results.push((env_id, outcome));

			if unauthorized {
				return true;
			}
		}

		false
	}

	/// Runs `assignment`, which isn't a build, to its outcome.
	pub(crate) async fn run(&self, assignment: &Assignment, log: &LogSink) -> JobOutcome {
		match &assignment.input {
			JobInput::Release(input) => {
				let secrets = assignment.secrets.clone().into_values();
				let image_pull = assignment.image_pull.clone();
				JobOutcome::Release(self.release(input, secrets, image_pull, log).await)
			}
			JobInput::DestroyEnvironment(input) => {
				JobOutcome::DestroyEnvironment(self.destroy(input, log).await)
			}
			JobInput::SuspendEnvironment(input) => {
				JobOutcome::SuspendEnvironment(self.suspend(input, log).await)
			}
			JobInput::BackupDatabase(input) => {
				JobOutcome::BackupDatabase(self.backup_database(input, log).await)
			}
			JobInput::RestoreDatabase(input) => {
				JobOutcome::RestoreDatabase(self.restore_database(input, log).await)
			}
			// The control plane gives builds to build workers only.
			JobInput::BuildServer(_) => {
				JobOutcome::BuildServer(leptoskit_cloud::workers::BuildOutcome::Failed {
					reason: "a cluster's worker doesn't build".to_owned(),
					steps: Vec::new(),
				})
			}
			JobInput::Publish(_) => {
				JobOutcome::Publish(leptoskit_cloud::workers::PublishOutcome::Failed {
					reason: "a cluster's worker doesn't publish".to_owned(),
				})
			}
		}
	}

	async fn release(
		&self,
		input: &ReleaseInput,
		mut secrets: BTreeMap<String, String>,
		image_pull: Option<ImagePull>,
		log: &LogSink,
	) -> ReleaseOutcome {
		// The notifications database's password is the worker's alone:
		// whatever the spec says, no process or object is given it.
		let notifications_url = secrets.remove(DATABASE_URL_LEASE);
		let spec = &input.spec.0;
		// A failure before any process is touched is the app's to show.
		let first = spec
			.processes
			.first()
			.map_or_else(|| "app".to_owned(), |process| process.name.clone());
		let not_ready = |reason: String| ReleaseOutcome::NotReady {
			process: first.clone(),
			reason,
		};

		if let Err(reason) = self
			.bounds
			.check(&spec.policy)
			.and_then(|()| self.bounds.reaches(&spec.platform))
		{
			log.line(format!("worker: the release is refused: {reason}"));

			return not_ready(format!("the release is refused: {reason}"));
		}

		// A dedicated database declared in the spec must belong to this
		// environment alone.
		let expected_db_name = database_name(&spec.environment);

		if let Some(dedicated_spec) = &spec.database
			&& dedicated_spec.name != expected_db_name
		{
			let reason = "its database: it isn't this environment's".to_owned();
			log.line(format!("worker: {reason}"));

			return not_ready(reason);
		}

		// Checked before either database is touched: the hub's password must
		// be its role's, and in nothing the release's processes are given.
		if input.notifications.is_some()
			&& let Err(reason) = private_lease(
				notifications_url.as_deref(),
				&notifications_database_name(&spec.environment),
				&secrets,
			) {
			log.line(format!("worker: the notifications database: {reason}"));

			return not_ready(format!("its notifications database: {reason}"));
		}

		if let Some(step) = &input.database {
			if step.dedicated {
				if step.name != expected_db_name || step.role != expected_db_name {
					let reason = "it isn't this environment's".to_owned();
					log.line(format!("worker: the database: {reason}"));

					return not_ready(format!("its database: {reason}"));
				}

				let Some(dedicated_spec) = &spec.database else {
					let reason = "dedicated database step has no dedicated database in the \
					              release spec"
						.to_owned();
					log.line(format!("worker: the database: {reason}"));

					return not_ready(format!("its database: {reason}"));
				};

				if !secrets.contains_key(&dedicated_spec.secret_key) {
					let reason = "its password wasn't leased with the release".to_owned();
					log.line(format!("worker: the database: {reason}"));

					return not_ready(format!("its database: {reason}"));
				}

				log.line(
					"worker: dedicated database is provisioned by CloudNativePG in the \
					 environment's namespace",
				);
			} else {
				if spec.database.is_some() {
					let reason = "shared database step conflicts with a dedicated database in the \
					              release spec"
						.to_owned();
					log.line(format!("worker: the database: {reason}"));

					return not_ready(format!("its database: {reason}"));
				}

				log.line("worker: making sure of the environment's database");
				let password = secrets.get(DATABASE_URL).map(String::as_str);

				let mut effective_step = step.clone();

				if let Ok(mut guard) = self.per_db_storage_limits.lock() {
					match step.storage_limit_bytes {
						Some(0) => {
							guard.insert(expected_db_name.clone(), None);
							effective_step.storage_limit_bytes = None;
						}
						Some(bytes) => {
							guard.insert(expected_db_name.clone(), Some(bytes));
						}
						None => {
							guard.remove(&expected_db_name);
							effective_step.storage_limit_bytes = self.storage_limit_bytes;
						}
					}
				}

				if let Err(reason) = self
					.database(&effective_step, &expected_db_name, password)
					.await
				{
					log.line(format!("worker: the database: {reason}"));

					return not_ready(format!("its database: {reason}"));
				}
			}
		}

		if let Some(step) = &input.notifications {
			log.line("worker: making sure of the environment's notifications database");
			let name = notifications_database_name(&spec.environment);

			if let Err(reason) = self
				.database(step, &name, notifications_url.as_deref())
				.await
			{
				log.line(format!("worker: the notifications database: {reason}"));

				return not_ready(format!("its notifications database: {reason}"));
			}
		}

		log.line(format!("worker: applying deployment #{}", spec.deployment));

		let mut values = SecretValues::new(secrets);

		if let Some(login) = image_pull {
			values = values.with_image_pull(login.registry, login.username, login.password);
		}

		if input.database.as_ref().is_some_and(|step| !step.dedicated) {
			match self.postgres_certificates().await {
				Ok(Some(certificates)) => values = values.with_postgres_ca(certificates),
				Ok(None) => {}
				Err(reason) => {
					log.line(format!("worker: the database: {reason}"));

					return not_ready(format!("its database: {reason}"));
				}
			}
		}

		let gives_authority = values.postgres_ca().is_some();

		let runtime = match self.place.runtime(values).await {
			Ok(runtime) => runtime,
			Err(error) => {
				log.line(format!("worker: the cluster: {error}"));
				return not_ready(format!("the cluster: {error}"));
			}
		};

		let applied = runtime.apply(spec).await;

		// Also after a release that failed: it writes its Secrets first.
		if gives_authority {
			self.forget_postgres_ca(spec.environment.environment.id);
		}

		self.applied(spec, applied, first, log)
	}

	/// What became of a release that was `applied`. A failure that no process
	/// is to blame for goes to the `first` one.
	fn applied(
		&self,
		spec: &ReleaseSpec,
		applied: Result<Applied, RuntimeError>,
		first: String,
		log: &LogSink,
	) -> ReleaseOutcome {
		match applied {
			Ok(applied) => {
				self.track(spec.environment.clone());
				log.line(format!(
					"worker: deployment #{} is ready: {}",
					applied.deployment,
					applied.processes.join(", ")
				));

				for kept in applied.kept {
					log.line(format!("worker: {kept}"));
				}

				ReleaseOutcome::Applied
			}
			Err(RuntimeError::NotReady { process, reason }) => {
				log.line(format!("worker: {process} never became ready: {reason}"));
				ReleaseOutcome::NotReady { process, reason }
			}
			Err(error) => {
				log.line(format!("worker: the cluster: {error}"));
				ReleaseOutcome::NotReady {
					process: first,
					reason: format!("the cluster: {error}"),
				}
			}
		}
	}

	/// Makes sure of `step`'s database, which must be the one called `name`,
	/// with the password in `address`, the URL leased for it.
	async fn database(
		&self,
		step: &DatabaseStep,
		name: &str,
		address: Option<&str>,
	) -> Result<(), String> {
		if step.name != name || step.role != name {
			return Err("it isn't this environment's".to_owned());
		}

		if step.size.instance().is_some() {
			return Err(format!(
				"this cluster's worker doesn't provision dedicated `{}` databases on the shared \
				 server",
				step.size.name()
			));
		}

		let databases = self.databases_for(step.shard.as_deref())?;
		let password = address
			.and_then(|address| url::Url::parse(address).ok())
			.and_then(|address| address.password().map(str::to_owned))
			.ok_or_else(|| "its address wasn't leased with the release".to_owned())?;

		databases.ensure(step, &password).await
	}

	async fn destroy(&self, input: &DestroyEnvironmentInput, log: &LogSink) -> DestroyOutcome {
		let environment = &input.environment.0;

		// Checked before anything is removed, so a destroy that can't
		// finish doesn't start.
		let named = [
			(
				input.database.as_deref(),
				input.database_shard.as_deref(),
				database_name(environment),
				"database",
			),
			(
				input.notifications.as_deref(),
				None,
				notifications_database_name(environment),
				"notifications database",
			),
		];
		let mut dropping = Vec::new();

		for (name, shard, expected, what) in &named {
			let Some(name) = name else {
				continue;
			};

			if name != expected {
				log.line(format!("worker: the {what} named isn't this environment's"));

				return DestroyOutcome::Failed {
					reason: format!("its {what} isn't this environment's"),
				};
			}

			let databases = match self.databases_for(*shard) {
				Ok(databases) => databases,
				Err(reason) => {
					log.line(format!("worker: {reason}"));
					return DestroyOutcome::Failed { reason };
				}
			};

			dropping.push((databases, *name, *what));
		}

		log.line("worker: removing the environment's processes");

		let removed = match self.place.runtime(SecretValues::default()).await {
			Ok(runtime) => runtime.destroy(environment).await,
			Err(error) => Err(error),
		};

		if let Err(error) = removed {
			log.line(format!("worker: the cluster: {error}"));

			return DestroyOutcome::Failed {
				reason: format!("the cluster: {error}"),
			};
		}

		// Each is dropped even when another couldn't be, so one failure
		// leaves no other behind; dropping again is harmless.
		let mut failed = Vec::new();

		for (databases, name, what) in dropping {
			log.line(format!("worker: dropping the environment's {what}"));

			if let Err(reason) = databases.remove(name).await {
				log.line(format!("worker: the {what}: {reason}"));
				failed.push(format!("its {what}: {reason}"));
			} else if let Some(backups) = &self.backups
				&& let Err(reason) = backups.delete_for_database(name).await
			{
				log.line(format!(
					"worker: couldn't remove backups for {name}: {reason}"
				));
				failed.push(format!("its {what} backups: {reason}"));
			}
		}

		if !failed.is_empty() {
			return DestroyOutcome::Failed {
				reason: failed.join("; "),
			};
		}

		self.untrack(environment.environment.id);
		log.line("worker: the environment is removed");
		DestroyOutcome::Destroyed
	}

	async fn suspend(&self, input: &SuspendEnvironmentInput, log: &LogSink) -> SuspendOutcome {
		let environment = &input.environment.0;
		let hibernate = input.mode == SuspendMode::Hibernate;
		log.line(format!(
			"worker: suspending the environment ({}, hibernate={hibernate})",
			input.reason
		));

		// Suspension never drops databases or backups.
		let suspended = match self.place.runtime(SecretValues::default()).await {
			Ok(runtime) => runtime.suspend(environment, hibernate).await,
			Err(error) => Err(error),
		};

		match suspended {
			Ok(()) => {
				if hibernate {
					self.untrack(environment.environment.id);
				}

				log.line("worker: the environment is suspended");
				SuspendOutcome::Suspended
			}
			Err(error) => {
				log.line(format!("worker: the cluster: {error}"));
				SuspendOutcome::Failed {
					reason: format!("the cluster: {error}"),
				}
			}
		}
	}

	/// Takes a custom-format Postgres backup of `input.database`, enforcing
	/// ownership and `max_bytes`, and persists dump + sidecar ownership
	/// metadata to the configured [`BackupStore`].
	pub async fn backup_database(
		&self,
		input: &BackupDatabaseInput,
		log: &LogSink,
	) -> BackupOutcome {
		let environment = &input.environment.0;

		if !is_environment_database(environment, &input.database) {
			let reason = "the database named isn't this environment's".to_owned();
			log.line(format!("worker: backup refused: {reason}"));

			return BackupOutcome::Failed { reason };
		}

		log.line(format!("worker: backing up database `{}`", input.database));

		match self
			.take_backup_inner(
				environment,
				&input.database,
				input.shard.as_deref(),
				input.backup,
				input.expires_at,
				input.max_bytes,
			)
			.await
		{
			Ok(taken) => {
				log.line(format!("worker: backup complete ({} bytes)", taken.bytes));
				BackupOutcome::Taken(taken)
			}
			Err(reason) => {
				log.line(format!("worker: backup failed: {reason}"));
				BackupOutcome::Failed { reason }
			}
		}
	}

	/// Restores a verified backup dump into `input.database`:
	///
	/// 1. Validates `input.location`, sidecar ownership metadata, and dump
	///    SHA-256 integrity before touching the live database.
	/// 2. Takes a safety backup of the current live database respecting
	///    `input.max_bytes` and `input.safety_expires_at`.
	/// 3. Restores into a fresh staging database (`<db>_restore_<short_id>`)
	///    owned by the same role with `PUBLIC` revoked, then terminates active
	///    connections and atomically swaps database names (rolling back on any
	///    failure so `Failed` always leaves the original database intact).
	/// 4. Drops the replaced old database and returns `before_restore`.
	pub async fn restore_database(
		&self,
		input: &RestoreDatabaseInput,
		log: &LogSink,
	) -> RestoreOutcome {
		let environment = &input.environment.0;

		if !is_environment_database(environment, &input.database) {
			let reason = "the database named isn't this environment's".to_owned();
			log.line(format!("worker: restore refused: {reason}"));

			return RestoreOutcome::Failed { reason };
		}

		let databases = match self.databases_for(input.shard.as_deref()) {
			Ok(databases) => databases,
			Err(reason) => {
				log.line(format!("worker: {reason}"));
				return RestoreOutcome::Failed { reason };
			}
		};

		let Some(backups) = &self.backups else {
			let reason = "this cluster's worker has no backup storage configured".to_owned();
			log.line(format!("worker: {reason}"));

			return RestoreOutcome::Failed { reason };
		};

		let staged = match tempfile::Builder::new()
			.prefix("lk-pg-restore-")
			.suffix(".dump")
			.tempfile()
		{
			Ok(file) => file,
			Err(error) => {
				let reason = format!("couldn't create restore staging file: {error}");
				log.line(format!("worker: {reason}"));
				return RestoreOutcome::Failed { reason };
			}
		};

		log.line(format!(
			"worker: verifying backup ownership and integrity for `{}`",
			input.database
		));

		if let Err(reason) = backups
			.load_verified(
				&input.location,
				&input.database,
				environment.environment.id,
				staged.path(),
			)
			.await
		{
			log.line(format!("worker: restore refused: {reason}"));

			return RestoreOutcome::Failed { reason };
		}

		log.line(format!(
			"worker: taking safety backup of `{}` before restore",
			input.database
		));

		let safety_backup = match self
			.take_backup_inner(
				environment,
				&input.database,
				input.shard.as_deref(),
				uuid::Uuid::new_v4(),
				input.safety_expires_at,
				input.max_bytes,
			)
			.await
		{
			Ok(taken) => taken,
			Err(reason) => {
				let reason = format!("safety backup failed: {reason}");
				log.line(format!("worker: restore aborted: {reason}"));
				return RestoreOutcome::Failed { reason };
			}
		};

		log.line(format!(
			"worker: restoring `{}` into staging database and swapping",
			input.database
		));

		if let Err(reason) = databases
			.restore_database(&input.database, staged.path())
			.await
		{
			log.line(format!("worker: restore failed: {reason}"));

			return RestoreOutcome::Failed { reason };
		}

		log.line(format!(
			"worker: restored `{}` (safety backup {} bytes)",
			input.database, safety_backup.bytes
		));
		RestoreOutcome::Restored {
			before_restore: Some(safety_backup),
		}
	}

	async fn take_backup_inner(
		&self,
		environment: &EnvironmentRef,
		database: &str,
		shard: Option<&str>,
		backup_id: uuid::Uuid,
		expires_at: chrono::DateTime<chrono::Utc>,
		max_bytes: Option<u64>,
	) -> Result<BackupTaken, String> {
		let databases = self.databases_for(shard)?;
		let Some(backups) = &self.backups else {
			return Err("this cluster's worker has no backup storage configured".to_owned());
		};

		let temp = tempfile::Builder::new()
			.prefix("lk-pg-dump-")
			.suffix(".dump")
			.tempfile()
			.map_err(|error| format!("couldn't create temporary backup file: {error}"))?;
		let (bytes, sha256) = databases
			.dump_database(database, max_bytes, temp.path())
			.await?;

		if let Some(limit) = max_bytes
			&& bytes > limit
		{
			return Err(format!(
				"database backup exceeded maximum allowed size of {limit} bytes"
			));
		}

		let metadata = BackupMetadata {
			backup_id,
			environment_id: environment.environment.id,
			database: database.to_owned(),
			expires_at,
			sha256,
			bytes,
		};
		let location = backups.store_from_file(temp.path(), &metadata).await?;
		Ok(BackupTaken { location, bytes })
	}
}

fn is_environment_database(environment: &EnvironmentRef, database: &str) -> bool {
	database == database_name(environment) || database == notifications_database_name(environment)
}

#[cfg(test)]
mod tests {
	use leptoskit_cloud_runtime::Egress;
	use leptoskit_cloud_runtime::NamedRef;
	use leptoskit_cloud_runtime::Quota;
	use uuid::Uuid;

	use super::*;

	fn policy(runtime_class: Option<&str>, database: Option<(&str, u16)>) -> Policy {
		Policy {
			runtime_class: runtime_class.map(str::to_owned),
			confidential: None,
			egress: Egress::Internet,
			egress_allowlist: Vec::new(),
			quota: Quota {
				cpu_millis: 1000,
				memory_mib: 256,
				pods: 2,
				storage_gib: 1,
			},
			database: database.map(|(namespace, port)| DatabaseAccess {
				namespace: namespace.to_owned(),
				port,
				pooler_port: None,
			}),
		}
	}

	#[test]
	fn a_policy_must_keep_within_the_bounds() {
		let bounds = Bounds {
			runtime_class: Some("gvisor".to_owned()),
			database: Some(DatabaseAccess {
				namespace: "postgres".to_owned(),
				port: 5432,
				pooler_port: Some(6432),
			}),
			notifications: None,
		};
		assert_eq!(bounds.check(&policy(Some("gvisor"), None)), Ok(()));
		assert_eq!(
			bounds.check(&policy(Some("gvisor"), Some(("postgres", 5432)))),
			Ok(())
		);
		let mut pooled = policy(Some("gvisor"), Some(("postgres", 5432)));
		pooled.database.as_mut().unwrap().pooler_port = Some(6432);
		assert_eq!(bounds.check(&pooled), Ok(()));
		let mut wrong_pooler = policy(Some("gvisor"), Some(("postgres", 5432)));
		wrong_pooler.database.as_mut().unwrap().pooler_port = Some(7432);

		assert!(bounds.check(&wrong_pooler).is_err());
		assert!(bounds.check(&policy(None, None)).is_err());
		assert!(bounds.check(&policy(Some("runc"), None)).is_err());
		assert!(
			bounds
				.check(&policy(Some("gvisor"), Some(("leptoskit-cloud", 5432))))
				.is_err()
		);
		assert!(
			bounds
				.check(&policy(Some("gvisor"), Some(("postgres", 6432))))
				.is_err()
		);

		// Without a database server, no release may reach one.
		let none = Bounds::default();
		assert_eq!(none.check(&policy(None, None)), Ok(()));
		assert!(none.check(&policy(None, Some(("postgres", 5432)))).is_err());
	}

	fn hub() -> PlatformService {
		PlatformService {
			name: "notifications".to_owned(),
			namespace: "leptoskit-notifications".to_owned(),
			host: "hub.leptoskit-notifications.svc.cluster.local".to_owned(),
			port: 8080,
		}
	}

	#[test]
	fn a_release_reaches_only_the_clusters_hub() {
		let bounds = Bounds {
			notifications: Some(hub()),
			..Bounds::default()
		};
		assert_eq!(bounds.reaches(&[]), Ok(()));
		assert_eq!(bounds.reaches(&[hub()]), Ok(()));

		let elsewhere = PlatformService {
			namespace: "kube-system".to_owned(),
			..hub()
		};
		let other_port = PlatformService {
			port: 6443,
			..hub()
		};
		let other_name = PlatformService {
			name: "mailer".to_owned(),
			..hub()
		};

		for service in [elsewhere, other_port, other_name] {
			assert!(
				bounds.reaches(&[hub(), service.clone()]).is_err(),
				"{service:?}"
			);
		}

		// Without a hub, no release may reach a platform service.
		assert!(Bounds::default().reaches(&[hub()]).is_err());
	}

	#[test]
	fn a_database_is_named_for_its_environment() {
		let id = Uuid::parse_str("0193a5b0-7c1d-7e2f-8a9b-0c1d2e3f4a5b").expect("an ID");
		let named = |id| NamedRef {
			slug: "x".to_owned(),
			id,
		};
		let environment = EnvironmentRef {
			organization: named(Uuid::nil()),
			project: named(Uuid::nil()),
			environment: named(id),
		};
		assert_eq!(
			database_name(&environment),
			"env_0193a5b07c1d7e2f8a9b0c1d2e3f4a5b"
		);
		assert_eq!(
			notifications_database_name(&environment),
			"ntf_0193a5b07c1d7e2f8a9b0c1d2e3f4a5b"
		);
		let analytics = analytics_database_name(&environment);
		assert_eq!(analytics, "ana_0193a5b07c1d7e2f8a9b0c1d2e3f4a5b");
		assert!(!is_environment_database(&environment, &analytics));
	}

	/// What the fakes below were asked to do.
	#[derive(Clone, Debug, PartialEq, Eq)]
	enum Asked {
		Ensure {
			name: String,
			password: String,
		},
		Remove {
			name: String,
		},
		SetReadOnly {
			name: String,
			read_only: bool,
		},
		/// A runtime, and whether it held the app's and the notifications
		/// database's addresses.
		Runtime {
			database_url: bool,
			notifications: bool,
		},
	}

	#[derive(Clone, Default)]
	struct Recording {
		asked: Arc<std::sync::Mutex<Vec<Asked>>>,
		fake: Arc<leptoskit_cloud_runtime::testing::Fake>,
		sizes: Arc<std::sync::Mutex<BTreeMap<String, u64>>>,
		read_only: Arc<std::sync::Mutex<BTreeSet<String>>>,
		/// Every authority an environment was given again.
		renewed: Arc<std::sync::Mutex<Vec<String>>>,
		/// The environment that can't be given one.
		unreachable: Arc<std::sync::Mutex<Option<Uuid>>>,
		/// Held, it keeps every renewal from ending.
		gate: Arc<tokio::sync::Mutex<()>>,
		/// The authority each release was given.
		released: Arc<std::sync::Mutex<Vec<Option<String>>>>,
	}

	impl Recording {
		fn asked(&self) -> Vec<Asked> {
			self.asked.lock().expect("not poisoned").clone()
		}

		fn push(&self, asked: Asked) {
			self.asked.lock().expect("not poisoned").push(asked);
		}
	}

	impl Databases for Recording {
		fn ensure<'a>(
			&'a self,
			step: &'a DatabaseStep,
			password: &'a str,
		) -> Pending<'a, Result<(), String>> {
			self.push(Asked::Ensure {
				name: step.name.clone(),
				password: password.to_owned(),
			});
			Box::pin(async { Ok(()) })
		}

		fn remove<'a>(&'a self, name: &'a str) -> Pending<'a, Result<(), String>> {
			self.push(Asked::Remove {
				name: name.to_owned(),
			});
			Box::pin(async { Ok(()) })
		}

		fn measure_all_database_bytes(&self) -> Pending<'_, Result<BTreeMap<String, u64>, String>> {
			let sizes = self.sizes.lock().expect("not poisoned").clone();
			Box::pin(async move { Ok(sizes) })
		}

		fn read_only_databases(&self) -> Pending<'_, Result<BTreeSet<String>, String>> {
			let read_only = self.read_only.lock().expect("not poisoned").clone();
			Box::pin(async move { Ok(read_only) })
		}

		fn set_read_only<'a>(
			&'a self,
			name: &'a str,
			read_only: bool,
		) -> Pending<'a, Result<(), String>> {
			self.push(Asked::SetReadOnly {
				name: name.to_owned(),
				read_only,
			});
			let mut guard = self.read_only.lock().expect("not poisoned");

			if read_only {
				guard.insert(name.to_owned());
			} else {
				guard.remove(name);
			}

			Box::pin(async { Ok(()) })
		}
	}

	impl Place for Recording {
		fn runtime(
			&self,
			secrets: SecretValues,
		) -> Pending<'_, Result<Box<dyn Runtime>, RuntimeError>> {
			self.push(Asked::Runtime {
				database_url: secrets.get(DATABASE_URL).is_some(),
				notifications: secrets.get(DATABASE_URL_LEASE).is_some(),
			});
			self.released
				.lock()
				.expect("not poisoned")
				.push(secrets.postgres_ca().map(str::to_owned));
			let runtime = ArcRuntime(Arc::clone(&self.fake), self.clone());
			Box::pin(async move { Ok(Box::new(runtime) as Box<dyn Runtime>) })
		}
	}

	/// A shared fake, as a boxed runtime, and what notes the renewals.
	struct ArcRuntime(Arc<leptoskit_cloud_runtime::testing::Fake>, Recording);

	impl Runtime for ArcRuntime {
		fn apply(
			&self,
			spec: &ReleaseSpec,
		) -> leptoskit_cloud_runtime::RuntimeFuture<'_, Result<Applied, RuntimeError>> {
			self.0.apply(spec)
		}

		fn status(
			&self,
			environment: &EnvironmentRef,
		) -> leptoskit_cloud_runtime::RuntimeFuture<
			'_,
			Result<leptoskit_cloud_runtime::Observed, RuntimeError>,
		> {
			self.0.status(environment)
		}

		fn logs(
			&self,
			environment: &EnvironmentRef,
			query: &leptoskit_cloud_runtime::LogQuery,
		) -> leptoskit_cloud_runtime::RuntimeFuture<
			'_,
			Result<Vec<leptoskit_cloud_runtime::LogLine>, RuntimeError>,
		> {
			self.0.logs(environment, query)
		}

		fn destroy(
			&self,
			environment: &EnvironmentRef,
		) -> leptoskit_cloud_runtime::RuntimeFuture<'_, Result<(), RuntimeError>> {
			self.0.destroy(environment)
		}

		fn suspend(
			&self,
			environment: &EnvironmentRef,
			hibernate: bool,
		) -> leptoskit_cloud_runtime::RuntimeFuture<'_, Result<(), RuntimeError>> {
			self.0.suspend(environment, hibernate)
		}

		fn renew_postgres_ca(
			&self,
			environment: &EnvironmentRef,
			certificates: &str,
		) -> leptoskit_cloud_runtime::RuntimeFuture<'_, Result<(), RuntimeError>> {
			let unreachable = *self.1.unreachable.lock().expect("not poisoned");

			if unreachable == Some(environment.environment.id) {
				return Box::pin(async { Err(RuntimeError::Unavailable) });
			}

			self.1
				.renewed
				.lock()
				.expect("not poisoned")
				.push(certificates.to_owned());
			Box::pin(async {
				drop(self.1.gate.lock().await);
				Ok(())
			})
		}
	}

	fn environment() -> EnvironmentRef {
		let named = |slug: &str, id| NamedRef {
			slug: slug.to_owned(),
			id: Uuid::from_u128(id),
		};
		EnvironmentRef {
			organization: named("acme", 1),
			project: named("notes", 2),
			environment: named("production", 3),
		}
	}

	fn another_environment() -> EnvironmentRef {
		let mut another = environment();
		another.environment.id = Uuid::from_u128(4);
		another
	}

	fn step(name: String) -> DatabaseStep {
		DatabaseStep {
			role: name.clone(),
			name,
			size: leptoskit_cloud::size::DatabaseSize::Shared,
			backups: leptoskit_cloud::size::Backups::Daily,
			storage_limit_bytes: None,
			dedicated: false,
			shard: None,
			extensions: BTreeSet::new(),
		}
	}

	/// A release of one process, reaching `platform`, with the app's and
	/// the notifications hub's databases.
	fn release(platform: Vec<PlatformService>) -> ReleaseInput {
		let environment = environment();
		let spec = ReleaseSpec {
			web_assets: None,
			platform,
			deployment: 7,
			processes: vec![leptoskit_cloud_runtime::Process {
				name: "app".to_owned(),
				kind: leptoskit_cloud_runtime::ProcessKind::App,
				image: leptoskit_cloud_runtime::Image {
					repository: "registry.example/acme/notes".to_owned(),
					digest: format!("sha256:{}", "a".repeat(64)),
				},
				command: Vec::new(),
				args: Vec::new(),
				port: 8080,
				probes: leptoskit_cloud_runtime::Probes {
					ready: "/readyz".to_owned(),
					live: "/healthz".to_owned(),
				},
				env: BTreeMap::new(),
				secret_env: BTreeMap::from([(DATABASE_URL.to_owned(), DATABASE_URL.to_owned())]),
				resources: leptoskit_cloud_runtime::Resources {
					cpu_request_millis: 100,
					cpu_limit_millis: 500,
					memory_mib: 128,
				},
				scale: leptoskit_cloud_runtime::Scale {
					min: 1,
					max: 1,
					sleep: false,
				},
				volumes: Vec::new(),
			}],
			routes: Vec::new(),
			database: None,
			policy: policy(None, Some(("postgres", 5432))),
			environment: environment.clone(),
		};
		ReleaseInput {
			deployment: leptoskit_cloud::workers::DeploymentRef {
				organization: "acme".to_owned(),
				project: "notes".to_owned(),
				environment: "production".to_owned(),
				number: 7,
			},
			spec: leptoskit_cloud::workers::RuntimeValue(spec),
			migration: leptoskit_cloud::workers::MigrationStep::None {
				reason: "none".to_owned(),
			},
			previous: None,
			database: Some(step(database_name(&environment))),
			notifications: Some(step(notifications_database_name(&environment))),
		}
	}

	fn leased() -> BTreeMap<String, String> {
		let hex = environment().environment.id.simple().to_string();
		BTreeMap::from([
			(
				DATABASE_URL.to_owned(),
				format!("postgres://env_{hex}:app-password@db/env_{hex}"),
			),
			(
				DATABASE_URL_LEASE.to_owned(),
				format!("postgres://ntf_{hex}:hub-password@db/ntf_{hex}"),
			),
		])
	}

	fn role(recording: &Recording, notifications: Option<PlatformService>) -> ClusterRole {
		ClusterRole::new(Arc::new(recording.clone()))
			.bounds(Bounds {
				runtime_class: None,
				database: Some(DatabaseAccess {
					namespace: "postgres".to_owned(),
					port: 5432,
					pooler_port: None,
				}),
				notifications,
			})
			.databases(Arc::new(recording.clone()))
	}

	#[tokio::test]
	async fn dedicated_database_release_skips_shared_postgres_provisioning() {
		let recording = Recording::default();
		let (log, _lines) = LogSink::collecting();
		let environment = environment();
		let db_name = database_name(&environment);
		let mut input = release(Vec::new());
		input.notifications = None;
		input.spec.0.policy.database = None;
		let dedicated = leptoskit_cloud_runtime::DedicatedDatabase {
			size: leptoskit_cloud_runtime::DedicatedDatabaseSize::S,
			name: db_name.clone(),
			storage_gib: 20,
			cpu_millis: 1_000,
			memory_mib: 1_024,
			instances: 1,
			max_connections: 200,
			storage_class: Some("local-path".to_owned()),
			backup_bucket: None,
			secret_key: leptoskit_cloud::release::DEDICATED_DATABASE_PASSWORD_SECRET.to_owned(),
		};

		input.spec.0.policy.quota = Quota::for_release(&input.spec.0.processes, Some(&dedicated));
		input.spec.0.database = Some(dedicated);
		input.database = Some(DatabaseStep {
			name: db_name.clone(),
			role: db_name.clone(),
			size: leptoskit_cloud::size::DatabaseSize::S,
			backups: leptoskit_cloud::size::Backups::Daily,
			storage_limit_bytes: None,
			dedicated: true,
			shard: None,
			extensions: BTreeSet::new(),
		});

		let mut secrets = BTreeMap::from([
			(
				DATABASE_URL.to_owned(),
				format!("postgres://{db_name}:ded-pw@db-pooler:5432/{db_name}?sslmode=require"),
			),
			(
				leptoskit_cloud::release::DEDICATED_DATABASE_PASSWORD_SECRET.to_owned(),
				"ded-pw".to_owned(),
			),
		]);
		let outcome = role(&recording, None)
			.release(&input, secrets.clone(), None, &log)
			.await;
		assert_eq!(outcome, ReleaseOutcome::Applied);
		// Shared Postgres ensure() is NEVER called for dedicated databases.
		assert_eq!(
			recording.asked(),
			vec![Asked::Runtime {
				database_url: true,
				notifications: false,
			}]
		);

		// Missing dedicated password secret is refused before touching the
		// cluster.
		let recording = Recording::default();
		secrets.remove(leptoskit_cloud::release::DEDICATED_DATABASE_PASSWORD_SECRET);
		let outcome = role(&recording, None)
			.release(&input, secrets, None, &log)
			.await;
		assert!(matches!(outcome, ReleaseOutcome::NotReady { .. }));
		assert_eq!(recording.asked(), Vec::new());
	}

	/// Two authorities. Their keys are gone.
	const ONE: &str = "\
-----BEGIN CERTIFICATE-----
MIIBhjCCAS2gAwIBAgIUMfrQwWJdosjMJqJOc+daQ8vWiz0wCgYIKoZIzj0EAwIw
GDEWMBQGA1UEAwwNc2hhcmVkLWNhLW9uZTAgFw0yNjEyMjcxOTEzNDFaGA8yMTI2
MTIwMzE5MTM0MVowGDEWMBQGA1UEAwwNc2hhcmVkLWNhLW9uZTBZMBMGByqGSM49
AgEGCCqGSM49AwEHA0IABP0B9dMv2PvV4Mu3eoIExTSdlFTfNY9aY13nKy82vhey
CF/G7ngRnvCXgQau009TPCfmBzYPhO+UaEnnifMxJSqjUzBRMB0GA1UdDgQWBBQe
1m+imDNcdQnmxNdPiyMCc9kXdDAfBgNVHSMEGDAWgBQe1m+imDNcdQnmxNdPiyMC
c9kXdDAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0cAMEQCIG4EiR8pclj/
5ZjkPHV5+7/qufGtzXCRWfxHR7SPv0AVAiB+76MedKx7d2e0sRYzli6Q1HlcveqO
AO31vP/pNQfi0g==
-----END CERTIFICATE-----
";
	const TWO: &str = "\
-----BEGIN CERTIFICATE-----
MIIBhzCCAS2gAwIBAgIUaMAg02/7wh3QbkHyWFyJlOu6CXkwCgYIKoZIzj0EAwIw
GDEWMBQGA1UEAwwNc2hhcmVkLWNhLXR3bzAgFw0yNjEyMjcxOTEzNDFaGA8yMTI2
MTIwMzE5MTM0MVowGDEWMBQGA1UEAwwNc2hhcmVkLWNhLXR3bzBZMBMGByqGSM49
AgEGCCqGSM49AwEHA0IABEhDj/NLwPVP8WfBjHcONEsprNlNtBD+LqKVNIU+svJa
B21RK8vOlhS3LuqBe9r6INDSZDdI27CRQZAq1Ss2ls6jUzBRMB0GA1UdDgQWBBQJ
qATU0lRepQRVMTdRoDk+pzuA5zAfBgNVHSMEGDAWgBQJqATU0lRepQRVMTdRoDk+
pzuA5zAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0gAMEUCIHkD4VTDEfld
on+sIoYDioimiyeucDJrhtsd/AlwFL7jAiEA8z5rbmzhcOnDea1t2IUdhUvy6Vlp
YWUKoMZOuxwmHeU=
-----END CERTIFICATE-----
";

	#[test]
	fn only_the_certificates_of_a_file_are_given_to_apps() {
		let key = "-----BEGIN PRIVATE KEY-----\nCCCC\n-----END PRIVATE KEY-----\n";
		assert_eq!(
			certificates_in(&format!("shared-ca\n{ONE}{key}{TWO}")),
			Some(format!("{ONE}{TWO}"))
		);
		assert_eq!(certificates_in(key), None);

		// They are written the same way, however the file had them.
		assert_eq!(
			certificates_in(&ONE.replace('\n', "\r\n")),
			Some(ONE.to_owned())
		);

		// What stands in a certificate's place and isn't one may be anything,
		// and the others in its file say nothing about it.
		let armored =
			|body: &str| format!("-----BEGIN CERTIFICATE-----\n{body}-----END CERTIFICATE-----\n");
		let (half, _) = ONE.split_at(ONE.len() / 2);
		let body: String = ONE
			.lines()
			.skip(1)
			.take(8)
			.map(|line| line.to_owned() + "\n")
			.collect();
		// An Ed25519 key of nothing but zeros, as PKCS #8 has it.
		let bare_key = BASE64.encode(
			[
				&b"\x30\x2e\x02\x01\x00\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20"[..],
				&[0; 32],
			]
			.concat(),
		) + "\n";

		for damaged in [
			half.to_owned(),
			armored(""),
			armored("AAAA\n"),
			armored(&body),
			armored(&format!("{body}{key}")),
			armored(&bare_key),
		] {
			assert_eq!(certificates_in(&damaged), None, "{damaged}");
			assert_eq!(
				certificates_in(&format!("{ONE}{damaged}")),
				None,
				"{damaged}"
			);
			assert_eq!(
				certificates_in(&format!("{damaged}{ONE}")),
				None,
				"{damaged}"
			);
		}
	}

	#[tokio::test]
	async fn a_release_on_the_shared_server_is_given_every_servers_authority() {
		let directory = tempfile::tempdir().expect("a directory");
		let [first, second] = ["first", "second"].map(|name| directory.path().join(name));
		std::fs::write(&first, ONE).expect("written");
		std::fs::write(&second, TWO).expect("written");

		let recording = Recording::default();
		let (log, _lines) = LogSink::collecting();
		let cluster = role(&recording, None)
			.postgres_ca(first.clone())
			.postgres_ca(second)
			.postgres_ca(first.clone());
		let mut input = release(Vec::new());
		input.notifications = None;
		let mut secrets = leased();
		secrets.remove(DATABASE_URL_LEASE);

		let outcome = cluster.release(&input, secrets.clone(), None, &log).await;
		assert_eq!(outcome, ReleaseOutcome::Applied);

		// A release without a database isn't told of one.
		input.database = None;
		let outcome = cluster.release(&input, secrets.clone(), None, &log).await;
		assert_eq!(outcome, ReleaseOutcome::Applied);
		let both = format!("{ONE}{TWO}");
		assert_eq!(*recording.released.lock().unwrap(), [Some(both), None]);

		// An authority that is empty or can't be read stops the release: its
		// app would only fail to connect. The other server's doesn't make up
		// for it.
		input.database = release(Vec::new()).database;
		std::fs::write(&first, "").expect("written");
		let empty = cluster.release(&input, secrets.clone(), None, &log).await;
		std::fs::remove_file(first).expect("removed");
		let gone = cluster.release(&input, secrets, None, &log).await;

		for (outcome, why) in [
			(empty, "certificate authority holds no certificate"),
			(gone, "certificate authority couldn't be read"),
		] {
			assert!(
				matches!(&outcome, ReleaseOutcome::NotReady { reason, .. } if reason.contains(why)),
				"{outcome:?}"
			);
		}

		assert_eq!(recording.released.lock().unwrap().len(), 2);
	}

	#[tokio::test]
	async fn a_renewed_authority_reaches_every_environment_once() {
		let directory = tempfile::tempdir().expect("a directory");
		let file = directory.path().join("ca.crt");
		std::fs::write(&file, ONE).expect("written");
		let recording = Recording::default();
		let cluster = role(&recording, None).postgres_ca(file.clone());
		let runtime = recording
			.runtime(SecretValues::default())
			.await
			.expect("a runtime");
		let environments = [environment(), another_environment()];
		let renewed = || recording.renewed.lock().unwrap().clone();

		// The worker can't know what was given before it started.
		cluster
			.renew_postgres_ca(runtime.as_ref(), &environments)
			.await;
		assert_eq!(renewed(), [ONE, ONE]);

		cluster
			.renew_postgres_ca(runtime.as_ref(), &environments)
			.await;
		assert_eq!(renewed().len(), 2);

		std::fs::write(&file, TWO).expect("written");
		cluster
			.renew_postgres_ca(runtime.as_ref(), &environments)
			.await;
		assert_eq!(renewed()[2..], [TWO, TWO]);

		// Half-written, it is left as it was.
		std::fs::write(&file, "").expect("written");
		cluster
			.renew_postgres_ca(runtime.as_ref(), &environments)
			.await;
		assert_eq!(renewed().len(), 4);

		// One that couldn't be reached is all that is left to do, also when
		// the file goes back to what it was.
		let second = environments[1].environment.id;
		*recording.unreachable.lock().unwrap() = Some(second);
		std::fs::write(&file, ONE).expect("written");
		cluster
			.renew_postgres_ca(runtime.as_ref(), &environments)
			.await;
		assert_eq!(renewed()[4..], [ONE]);
		*recording.unreachable.lock().unwrap() = None;
		cluster
			.renew_postgres_ca(runtime.as_ref(), &environments)
			.await;
		assert_eq!(renewed()[5..], [ONE]);

		*recording.unreachable.lock().unwrap() = Some(second);
		std::fs::write(&file, TWO).expect("written");
		cluster
			.renew_postgres_ca(runtime.as_ref(), &environments)
			.await;
		*recording.unreachable.lock().unwrap() = None;
		std::fs::write(&file, ONE).expect("written");
		cluster
			.renew_postgres_ca(runtime.as_ref(), &environments)
			.await;
		assert_eq!(renewed()[6..], [TWO, ONE, ONE]);
	}

	#[tokio::test]
	async fn a_release_that_undoes_a_renewal_is_put_right() {
		let directory = tempfile::tempdir().expect("a directory");
		let file = directory.path().join("ca.crt");
		std::fs::write(&file, ONE).expect("written");
		let recording = Recording::default();
		let cluster = role(&recording, None).postgres_ca(file);
		let runtime = recording
			.runtime(SecretValues::default())
			.await
			.expect("a runtime");
		let environments = [environment(), another_environment()];
		let renew = || cluster.renew_postgres_ca(runtime.as_ref(), &environments);

		let renewed = || recording.renewed.lock().unwrap().len();

		renew().await;
		renew().await;
		assert_eq!(renewed(), 2);

		// The release may have read the authority before that renewal, and
		// written it after. Its environment alone gets it again.
		let (log, _lines) = LogSink::collecting();
		let mut input = release(Vec::new());
		input.notifications = None;
		assert_eq!(input.spec.0.environment, environments[0]);
		let mut secrets = leased();
		secrets.remove(DATABASE_URL_LEASE);
		let outcome = cluster.release(&input, secrets.clone(), None, &log).await;
		assert_eq!(outcome, ReleaseOutcome::Applied);

		renew().await;
		renew().await;
		assert_eq!(renewed(), 3);

		// One that ends while its environment is given the authority counts as
		// well: the renewal waits here until it has ended.
		cluster.forget_postgres_ca(environments[0].environment.id);
		let gate = Arc::clone(&recording.gate);
		let held = gate.lock().await;
		tokio::join!(renew(), async {
			while renewed() < 4 {
				tokio::task::yield_now().await;
			}

			let outcome = cluster.release(&input, secrets.clone(), None, &log).await;
			assert_eq!(outcome, ReleaseOutcome::Applied);
			drop(held);
		});
		renew().await;
		renew().await;
		assert_eq!(renewed(), 5);

		// One that gives none out changes nothing.
		input.database = None;
		let outcome = cluster.release(&input, secrets, None, &log).await;
		assert_eq!(outcome, ReleaseOutcome::Applied);
		renew().await;
		assert_eq!(renewed(), 5);

		// Of another worker's releases it isn't told, so it doesn't rely on
		// what it gave for long.
		if let Some((_, at)) = cluster
			.given_postgres_cas
			.lock()
			.unwrap()
			.get_mut(&environments[1].environment.id)
		{
			*at = at.checked_sub(POSTGRES_CA_KEPT).expect("a time");
		}

		renew().await;
		renew().await;
		assert_eq!(renewed(), 6);
	}

	#[tokio::test]
	async fn meter_and_enforce_shared_databases_toggles_and_restores_read_only() {
		let recording = Recording::default();
		let db_name = database_name(&environment());
		let role = role(&recording, None).storage_limit_mib(1); // 1 MiB = 1_048_576 bytes

		// Under quota -> no ALTER DATABASE issued.
		recording
			.sizes
			.lock()
			.unwrap()
			.insert(db_name.clone(), 500_000);
		let sizes = role.meter_and_enforce_shared_databases().await;
		assert_eq!(sizes.get(&db_name), Some(&500_000));
		assert_eq!(recording.asked(), Vec::new());

		// Over quota -> flipped read-only once.
		recording
			.sizes
			.lock()
			.unwrap()
			.insert(db_name.clone(), 2_000_000);
		let sizes = role.meter_and_enforce_shared_databases().await;
		assert_eq!(sizes.get(&db_name), Some(&2_000_000));
		assert_eq!(
			recording.asked(),
			vec![Asked::SetReadOnly {
				name: db_name.clone(),
				read_only: true,
			}]
		);

		// Still over quota on next tick -> idempotent, no duplicate ALTER
		// DATABASE.
		let _ = role.meter_and_enforce_shared_databases().await;
		assert_eq!(recording.asked().len(), 1);

		// Back under quota -> restored to read-write.
		recording
			.sizes
			.lock()
			.unwrap()
			.insert(db_name.clone(), 1_000_000);
		let _ = role.meter_and_enforce_shared_databases().await;
		assert_eq!(
			recording.asked(),
			vec![
				Asked::SetReadOnly {
					name: db_name.clone(),
					read_only: true,
				},
				Asked::SetReadOnly {
					name: db_name,
					read_only: false,
				},
			]
		);
	}

	#[tokio::test]
	async fn a_release_makes_its_notifications_database_and_keeps_its_password() {
		let recording = Recording::default();
		let (log, _lines) = LogSink::collecting();
		let outcome = role(&recording, Some(hub()))
			.release(&release(vec![hub()]), leased(), None, &log)
			.await;

		assert_eq!(outcome, ReleaseOutcome::Applied);
		let hex = environment().environment.id.simple().to_string();
		assert_eq!(
			recording.asked(),
			vec![
				Asked::Ensure {
					name: format!("env_{hex}"),
					password: "app-password".to_owned(),
				},
				Asked::Ensure {
					name: format!("ntf_{hex}"),
					password: "hub-password".to_owned(),
				},
				// The app's address goes to the runtime, the hub's never.
				Asked::Runtime {
					database_url: true,
					notifications: false,
				},
			]
		);
	}

	#[tokio::test]
	async fn a_release_names_only_its_own_notifications_database() {
		let recording = Recording::default();
		let (log, _lines) = LogSink::collecting();
		let mut input = release(vec![hub()]);
		input.notifications = Some(step(format!("ntf_{}", Uuid::from_u128(9).simple())));
		let outcome = role(&recording, Some(hub()))
			.release(&input, leased(), None, &log)
			.await;

		assert_eq!(
			outcome,
			ReleaseOutcome::NotReady {
				process: "app".to_owned(),
				reason: "its notifications database: it isn't this environment's".to_owned(),
			}
		);
		assert!(
			!recording
				.asked()
				.iter()
				.any(|asked| matches!(asked, Asked::Runtime { .. }))
		);

		// Nor when its password is the app's too, or its role another's.
		for secrets in [
			{
				let mut secrets = leased();
				let hub = secrets[DATABASE_URL_LEASE].clone();
				secrets.insert("SHARED".to_owned(), hub);
				secrets
			},
			{
				let mut secrets = leased();
				secrets.insert(
					DATABASE_URL_LEASE.to_owned(),
					"postgres://admin:hub-password@db/postgres".to_owned(),
				);
				secrets
			},
		] {
			let recording = Recording::default();
			let outcome = role(&recording, Some(hub()))
				.release(&release(vec![hub()]), secrets, None, &log)
				.await;
			assert!(
				matches!(&outcome, ReleaseOutcome::NotReady { reason, .. } if reason.starts_with("its notifications database: its")),
				"{outcome:?}"
			);
			assert_eq!(recording.asked(), Vec::new());
		}

		// Nor is it made without its password.
		let recording = Recording::default();
		let mut secrets = leased();
		secrets.remove(DATABASE_URL_LEASE);
		let outcome = role(&recording, Some(hub()))
			.release(&release(vec![hub()]), secrets, None, &log)
			.await;
		assert_eq!(
			outcome,
			ReleaseOutcome::NotReady {
				process: "app".to_owned(),
				reason: "its notifications database: its address wasn't leased with the release"
					.to_owned(),
			}
		);
	}

	#[tokio::test]
	async fn a_release_bridged_to_another_hub_is_refused() {
		let recording = Recording::default();
		let (log, _lines) = LogSink::collecting();
		let elsewhere = PlatformService {
			host: "kubernetes.default.svc".to_owned(),
			..hub()
		};
		let outcome = role(&recording, Some(hub()))
			.release(&release(vec![elsewhere]), leased(), None, &log)
			.await;

		assert_eq!(
			outcome,
			ReleaseOutcome::NotReady {
				process: "app".to_owned(),
				reason: "the release is refused: it reaches a platform service, `notifications`, \
				         that isn't this cluster's"
					.to_owned(),
			}
		);
		assert_eq!(recording.asked(), Vec::new());
	}

	#[tokio::test]
	async fn a_destroy_drops_both_databases() {
		let recording = Recording::default();
		let (log, _lines) = LogSink::collecting();
		let environment = environment();
		let input = DestroyEnvironmentInput {
			environment: leptoskit_cloud::workers::RuntimeValue(environment.clone()),
			database: Some(database_name(&environment)),
			database_shard: None,
			notifications: Some(notifications_database_name(&environment)),
			analytics: None,
		};
		let outcome = role(&recording, None).destroy(&input, &log).await;

		assert_eq!(outcome, DestroyOutcome::Destroyed);
		let removed: Vec<Asked> = recording
			.asked()
			.into_iter()
			.filter(|asked| matches!(asked, Asked::Remove { .. }))
			.collect();
		assert_eq!(
			removed,
			vec![
				Asked::Remove {
					name: database_name(&environment),
				},
				Asked::Remove {
					name: notifications_database_name(&environment),
				},
			]
		);

		// Another environment's is never dropped, and nothing is removed.
		let recording = Recording::default();
		let input = DestroyEnvironmentInput {
			notifications: Some(format!("ntf_{}", Uuid::from_u128(9).simple())),
			..input
		};
		let outcome = role(&recording, None).destroy(&input, &log).await;
		assert_eq!(
			outcome,
			DestroyOutcome::Failed {
				reason: "its notifications database isn't this environment's".to_owned(),
			}
		);
		assert_eq!(recording.asked(), Vec::new());
	}

	#[test]
	fn env_log_cursor_deduplicates_per_pod_and_preserves_same_ms_bursts() {
		let line = |at_millis: i64, pod: &str, message: &str| leptoskit_cloud_runtime::LogLine {
			at_millis,
			process: "app".to_owned(),
			pod: Some(pod.to_owned()),
			message: message.to_owned(),
		};
		let mut cursor = EnvLogCursor::default();
		assert_eq!(cursor.since_seconds(), 300);

		let first_a = line(1_000, "app-0", "listening");
		let second_a = line(1_000, "app-0", "ready");
		let first_b = line(950, "app-1", "booting");

		assert!(cursor.is_unseen(&first_a));
		assert!(cursor.is_unseen(&second_a));
		assert!(cursor.is_unseen(&first_b));

		// Simulate only the first line from app-0 being accepted in a batch.
		cursor.advance([&first_a]);

		assert!(!cursor.is_unseen(&first_a));
		// Same-millisecond burst from the same pod is still unseen.
		assert!(cursor.is_unseen(&second_a));
		// Earlier timestamp from a second pod is NOT masked by app-0's cursor.
		assert!(cursor.is_unseen(&first_b));

		cursor.advance([&second_a, &first_b]);
		assert!(!cursor.is_unseen(&second_a));
		assert!(!cursor.is_unseen(&first_b));
		assert!(cursor.is_unseen(&line(1_001, "app-0", "request")));
		assert!((30..=3600).contains(&cursor.since_seconds()));
	}

	#[tokio::test]
	async fn suspend_sleeps_and_hibernates_without_dropping_databases() {
		let recording = Recording::default();
		let (log, _lines) = LogSink::collecting();
		let environment = environment();
		let env_id = environment.environment.id;
		let cluster = role(&recording, None);
		let is_tracked = || {
			cluster
				.tracked
				.lock()
				.expect("tracked")
				.contains_key(&env_id)
		};

		// First apply a release so the environment is tracked and running.
		let outcome = cluster
			.release(&release(Vec::new()), leased(), None, &log)
			.await;
		assert!(matches!(outcome, ReleaseOutcome::Applied));
		assert!(is_tracked());

		// Sleep scales pods down, keeps environment tracked, and never touches
		// databases.
		let sleep_input = SuspendEnvironmentInput {
			environment: leptoskit_cloud::workers::RuntimeValue(environment.clone()),
			reason: leptoskit_cloud::workers::SuspendReason::SpendCapReached,
			mode: SuspendMode::Sleep,
		};
		let sleep_outcome = cluster.suspend(&sleep_input, &log).await;
		assert_eq!(sleep_outcome, SuspendOutcome::Suspended);
		assert!(is_tracked());
		assert!(recording.fake.calls().iter().any(|call| {
			matches!(
				call,
				leptoskit_cloud_runtime::testing::Call::Suspend {
					environment: env,
					hibernate: false,
				} if env == &environment
			)
		}));

		// Hibernate deletes runtime workloads and untracks the environment,
		// still without dropping any managed database.
		let hibernate_input = SuspendEnvironmentInput {
			environment: leptoskit_cloud::workers::RuntimeValue(environment.clone()),
			reason: leptoskit_cloud::workers::SuspendReason::IdleHibernation,
			mode: SuspendMode::Hibernate,
		};
		let hibernate_outcome = cluster.suspend(&hibernate_input, &log).await;
		assert_eq!(hibernate_outcome, SuspendOutcome::Suspended);
		assert!(!is_tracked());
		assert!(recording.fake.calls().iter().any(|call| {
			matches!(
				call,
				leptoskit_cloud_runtime::testing::Call::Suspend {
					environment: env,
					hibernate: true,
				} if env == &environment
			)
		}));

		let removed: Vec<Asked> = recording
			.asked()
			.into_iter()
			.filter(|asked| matches!(asked, Asked::Remove { .. }))
			.collect();
		assert_eq!(removed, Vec::new());
	}

	#[tokio::test]
	async fn postgres_shards_route_ensure_destroy_and_quota_metering() {
		let primary = Recording::default();
		let shard2 = Recording::default();
		let (log, _lines) = LogSink::collecting();
		let environment = environment();
		let db_name = database_name(&environment);

		let cluster = role(&primary, None)
			.database_shard("shared-2", Arc::new(shard2.clone()))
			.storage_limit_mib(1);

		// 1. Release targeting `shared-2` provisions the app database on shard2
		// and keeps notifications on the primary server.
		let mut input = release(Vec::new());
		input.database.as_mut().unwrap().shard = Some("shared-2".to_owned());
		let outcome = cluster.release(&input, leased(), None, &log).await;
		assert_eq!(outcome, ReleaseOutcome::Applied);

		assert!(shard2.asked().iter().any(|asked| {
			matches!(asked, Asked::Ensure { name, password } if name == &db_name && password == "app-password")
		}));
		assert!(
			!primary
				.asked()
				.iter()
				.any(|asked| { matches!(asked, Asked::Ensure { name, .. } if name == &db_name) })
		);
		assert!(primary.asked().iter().any(|asked| {
			matches!(asked, Asked::Ensure { name, .. } if name == &notifications_database_name(&environment))
		}));

		// 2. Unknown shard is refused before touching the cluster runtime.
		let mut bad = release(Vec::new());
		bad.database.as_mut().unwrap().shard = Some("shared-9".to_owned());
		let outcome = cluster.release(&bad, leased(), None, &log).await;
		assert!(matches!(
			outcome,
			ReleaseOutcome::NotReady { reason, .. } if reason.contains("shared-9")
		));

		// 3. Storage metering merges sizes across primary and shards and
		// enforces read-only on the owning shard.
		let other_db = format!("env_{}", Uuid::from_u128(42).simple());
		primary
			.sizes
			.lock()
			.expect("lock")
			.insert(other_db.clone(), 256 * 1024);
		shard2
			.sizes
			.lock()
			.expect("lock")
			.insert(db_name.clone(), 2 * 1024 * 1024);
		let sizes = cluster.meter_and_enforce_shared_databases().await;
		assert_eq!(sizes.get(&other_db), Some(&(256 * 1024)));
		assert_eq!(sizes.get(&db_name), Some(&(2 * 1024 * 1024)));
		assert!(shard2.asked().iter().any(|asked| {
			matches!(asked, Asked::SetReadOnly { name, read_only: true } if name == &db_name)
		}));
		assert!(
			!primary.asked().iter().any(|asked| {
				matches!(asked, Asked::SetReadOnly { name, .. } if name == &db_name)
			})
		);

		// 4. Destroy drops the app DB on shard2 and notifications on primary.
		let destroy_input = DestroyEnvironmentInput {
			environment: leptoskit_cloud::workers::RuntimeValue(environment.clone()),
			database: Some(db_name.clone()),
			database_shard: Some("shared-2".to_owned()),
			notifications: Some(notifications_database_name(&environment)),
			analytics: None,
		};
		let outcome = cluster.destroy(&destroy_input, &log).await;
		assert_eq!(outcome, DestroyOutcome::Destroyed);
		assert!(
			shard2
				.asked()
				.iter()
				.any(|asked| { matches!(asked, Asked::Remove { name } if name == &db_name) })
		);
		assert!(
			!primary
				.asked()
				.iter()
				.any(|asked| { matches!(asked, Asked::Remove { name } if name == &db_name) })
		);
		assert!(primary.asked().iter().any(|asked| {
			matches!(asked, Asked::Remove { name } if name == &notifications_database_name(&environment))
		}));
	}
}
