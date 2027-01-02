//! The desired state of one cloud environment, as plain data.
//!
//! [`ReleaseSpec`] is the whole release a runtime applies: which processes
//! run which images at which scale, who reaches them, and the policy they
//! live under. It carries no plans, no prices, and no cluster detail — the
//! control plane builds it, a [`Runtime`](crate::Runtime) applies it.
//! [`ReleaseSpec::validate`] refuses a spec no runtime could honor, with
//! one typed error per reason.
//!
//! Names a customer chose never reach Kubernetes through this module: the
//! namespace comes from [`EnvironmentRef::namespace`], which hashes the
//! three ids. Slugs are labels, never names.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;
use uuid::Uuid;

/// A name in the cloud's address space: the slug people chose, and the id
/// the cloud assigned. Manifests build labels from the slug and names from
/// the id, so a rename moves nothing a runtime applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedRef {
	/// The slug, unique within its parent.
	pub slug: String,
	/// The identifier, a UUID v7 the control plane assigned.
	pub id: Uuid,
}

/// Which environment a release goes to: the organisation, the project, and
/// the environment inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentRef {
	pub organization: NamedRef,
	pub project: NamedRef,
	pub environment: NamedRef,
}

impl EnvironmentRef {
	/// The Kubernetes namespace for this environment: `lk-` followed by the
	/// first twenty lower-case hex characters of SHA-256 over the three ids,
	/// in order. The slugs are never hashed, so a rename moves nothing, and
	/// no two environments can share a namespace.
	#[must_use]
	pub fn namespace(&self) -> String {
		let mut hasher = Sha256::new();
		hasher.update(self.organization.id.as_bytes());
		hasher.update(self.project.id.as_bytes());
		hasher.update(self.environment.id.as_bytes());
		let digest = hasher.finalize();
		// Ten bytes are exactly twenty hex characters, which keeps the
		// namespace a short DNS label.
		let mut name = String::with_capacity(23);
		name.push_str("lk-");

		for byte in &digest[..10] {
			let _ = write!(name, "{byte:02x}");
		}

		name
	}
}

/// What a process is: the app itself, or a service beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProcessKind {
	/// The app's own server. Exactly one per release.
	App,
	/// One of the app's `[services.<name>]`.
	Service,
}

/// The exact image a process runs: a repository and an immutable digest.
/// A tag would drift between two applies of one spec, so it is not
/// representable here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
	pub repository: String,
	/// `sha256:` followed by 64 lower-case hex characters.
	pub digest: String,
}

impl Image {
	/// The reference a container runtime pulls: `repository@sha256:…`.
	#[must_use]
	pub fn reference(&self) -> String {
		format!("{}@{}", self.repository, self.digest)
	}
}

/// The HTTP paths a process answers its health checks on. Both are probed
/// on the process's own port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probes {
	/// The readiness path: traffic reaches the process once it answers.
	pub ready: String,
	/// The liveness path: a process that stops answering is restarted.
	pub live: String,
}

/// CPU and memory a process asks for. Memory's request equals its limit —
/// a process that bursts past its request steals memory its neighbours
/// counted on, so the two are one number here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resources {
	pub cpu_request_millis: u32,
	pub cpu_limit_millis: u32,
	pub memory_mib: u32,
}

/// How many replicas a process runs. `min = 0` with `sleep` means the
/// process sleeps when idle and starts on the first request; a process
/// that holds live connections keeps `min` at least one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scale {
	pub min: u32,
	pub max: u32,
	/// Sleep when idle. Requires `min = 0`, and a cluster that can wake a
	/// sleeping process; the manifests refuse one that cannot.
	pub sleep: bool,
}

/// A named persistent directory a process owns, kept across restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
	/// The volume's name, a DNS label like a process's.
	pub name: String,
	/// The absolute path the directory appears at inside the process.
	pub mount_path: String,
	pub size_gib: u32,
}

/// One process of the release: the app, or a service beside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Process {
	/// A lower-case DNS label, unique in the release: it becomes every
	/// object's name for the process in the namespace.
	pub name: String,
	pub kind: ProcessKind,
	pub image: Image,
	/// The command to run. Empty keeps the image's own.
	pub command: Vec<String>,
	/// The command's arguments.
	pub args: Vec<String>,
	/// The port the process serves on, never zero.
	pub port: u16,
	pub probes: Probes,
	/// Plain environment variables, sorted on the way into a manifest.
	pub env: BTreeMap<String, String>,
	/// Variables read from the release's secrets: the variable's name, then
	/// the secret key that holds its value. The key must have a value when
	/// the manifests are built; the value never appears anywhere but the
	/// Secret's data.
	pub secret_env: BTreeMap<String, String>,
	pub resources: Resources,
	pub scale: Scale,
	/// Named persistent directories. A process with any runs at most one
	/// replica, so two replicas never write to two copies of one claim.
	pub volumes: Vec<Volume>,
}

/// The TLS a route's hostname ends its paths with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tls {
	/// The cluster's wildcard certificate, shared by every default hostname.
	Wildcard,
	/// A certificate cert-manager issues for this one hostname.
	Issued,
}

/// One path on one hostname, served by one process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
	/// A lower-case DNS name with at least two labels.
	pub hostname: String,
	/// The path prefix the route covers, starting with `/`.
	pub path_prefix: String,
	/// The process that serves it. Must name a process of the release.
	pub process: String,
	/// Strip the app's cookies from requests and answers. A plain Ingress
	/// cannot do this, so the manifests refuse a route that asks for it;
	/// only the cloud's own edge strips cookies.
	pub strip_cookies: bool,
	pub tls: Tls,
}

/// Which outside addresses a process may reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Egress {
	/// The internet, except the cluster's own and private ranges.
	Internet,
	/// Nothing outside the namespace but DNS and the database.
	None,
}

/// The most an environment may take from the cluster, over all its
/// processes at full scale plus one surge pod per process without volumes.
/// Processes with volumes use `Recreate` and require no surge capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quota {
	pub cpu_millis: u32,
	pub memory_mib: u32,
	pub pods: u32,
	pub storage_gib: u32,
}

/// CPU request in millicores reserved for each dedicated `PgBouncer` pooler
/// pod.
pub const DEDICATED_POOLER_CPU_REQUEST_MILLIS: u32 = 100;

/// CPU limit in millicores reserved for each dedicated `PgBouncer` pooler pod.
pub const DEDICATED_POOLER_CPU_LIMIT_MILLIS: u32 = 250;

/// Memory request and limit in MiB reserved for each dedicated `PgBouncer`
/// pooler pod.
pub const DEDICATED_POOLER_MEMORY_MIB: u32 = 128;

impl Quota {
	/// Minimum quota for full scale and simultaneous rolling updates.
	/// CPU counts limits, memory counts requests (which equal limits), and
	/// storage counts each claim once. Arithmetic saturates at `u32::MAX`;
	/// validation still rejects totals that exceed the representable quota.
	#[must_use]
	pub fn for_processes(processes: &[Process]) -> Self {
		Self::for_release(processes, None)
	}

	/// Minimum quota for full scale, simultaneous rolling updates, and an
	/// optional dedicated managed Postgres cluster plus its `PgBouncer` pooler
	/// running in the same namespace.
	#[must_use]
	pub fn for_release(processes: &[Process], database: Option<&DedicatedDatabase>) -> Self {
		let [cpu, memory, pods, storage] = quota_totals(processes, database);
		let bounded = |value: u64| u32::try_from(value).unwrap_or(u32::MAX);
		Self {
			cpu_millis: bounded(cpu),
			memory_mib: bounded(memory),
			pods: bounded(pods),
			storage_gib: bounded(storage),
		}
	}
}

fn quota_totals(processes: &[Process], database: Option<&DedicatedDatabase>) -> [u64; 4] {
	let mut totals = [0u64; 4];

	for process in processes {
		let replicas = u64::from(process.scale.max) + u64::from(process.volumes.is_empty());
		totals[0] =
			totals[0].saturating_add(replicas * u64::from(process.resources.cpu_limit_millis));
		totals[1] = totals[1].saturating_add(replicas * u64::from(process.resources.memory_mib));
		totals[2] = totals[2].saturating_add(replicas);

		for volume in &process.volumes {
			totals[3] = totals[3].saturating_add(u64::from(volume.size_gib));
		}
	}

	if let Some(db) = database {
		let db_instances = u64::from(db.instances);
		let pooler_instances = u64::from(db.pooler_instances());
		totals[0] = totals[0]
			.saturating_add(db_instances.saturating_mul(u64::from(db.cpu_millis)))
			.saturating_add(
				pooler_instances.saturating_mul(u64::from(DEDICATED_POOLER_CPU_LIMIT_MILLIS)),
			);
		totals[1] = totals[1]
			.saturating_add(db_instances.saturating_mul(u64::from(db.memory_mib)))
			.saturating_add(
				pooler_instances.saturating_mul(u64::from(DEDICATED_POOLER_MEMORY_MIB)),
			);
		// Reserve one extra pod slot for CNPG's initdb / failover job pod.
		totals[2] = totals[2]
			.saturating_add(db_instances)
			.saturating_add(pooler_instances)
			.saturating_add(1);
		totals[3] =
			totals[3].saturating_add(db_instances.saturating_mul(u64::from(db.storage_gib)));
	}

	totals
}

/// Capacity tier for a dedicated managed Postgres cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DedicatedDatabaseSize {
	S,
	M,
	L,
}

/// A dedicated `CloudNativePG` Postgres cluster provisioned inside the
/// environment's own namespace, fronted by a transaction-mode `PgBouncer`
/// `Pooler`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DedicatedDatabase {
	pub size: DedicatedDatabaseSize,
	/// Database and owner role name, such as `env_<32hex>`.
	pub name: String,
	pub storage_gib: u32,
	pub cpu_millis: u32,
	pub memory_mib: u32,
	pub instances: u16,
	pub max_connections: u32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub storage_class: Option<String>,
	/// Optional S3 WAL/backup destination URL (for example `s3://bucket/path`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub backup_bucket: Option<String>,
	/// Secret key in the release's secret values holding the owner role's
	/// password for the CNPG bootstrap Secret `db-credentials`.
	pub secret_key: String,
}

impl DedicatedDatabase {
	/// Number of `PgBouncer` pooler pods backing this dedicated database.
	#[must_use]
	pub fn pooler_instances(&self) -> u16 {
		self.instances.clamp(1, 2)
	}
}

/// A database the processes may reach: the namespace it runs in and the
/// port to reach it on. The database itself is managed elsewhere; this is
/// only the network door to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseAccess {
	pub namespace: String,
	pub port: u16,
	/// Optional `PgBouncer` pooler port when distinct from `port`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pooler_port: Option<u16>,
}

/// A service the platform runs outside the environment, such as its
/// cluster's shared notifications hub, that the release's routes and
/// processes reach. The environment's namespace gets a bridge to it, named
/// [`name`](Self::name), and its network opens to `namespace` on `port` and
/// to nothing else there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformService {
	/// A lower-case DNS label, unique among the release's processes and
	/// platform services: what a route names, and the bridge's name.
	pub name: String,
	/// The namespace it runs in.
	pub namespace: String,
	/// The name its own Service answers on in the cluster, such as
	/// `hub.leptoskit-notifications.svc.cluster.local`.
	pub host: String,
	/// The port it serves on, never zero.
	pub port: u16,
}

/// Hardware confidential-computing runtime target for a release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConfidentialTee {
	/// AMD SEV-SNP via Confidential Containers / Kata (`kata-cc-snp`).
	AmdSevSnp,
	/// Intel TDX via Confidential Containers / Kata (`kata-cc-tdx`).
	IntelTdx,
	/// Edgeless Systems Contrast confidential Kubernetes (`contrast`).
	Contrast,
}

impl ConfidentialTee {
	/// The Kubernetes `RuntimeClass` name required to schedule pods on this TEE.
	#[must_use]
	pub const fn runtime_class(self) -> &'static str {
		match self {
			Self::AmdSevSnp => "kata-cc-snp",
			Self::IntelTdx => "kata-cc-tdx",
			Self::Contrast => "contrast",
		}
	}

	/// The node selector value for `leptoskit.dev/tee` matching this TEE pool.
	#[must_use]
	pub const fn node_label_value(self) -> &'static str {
		match self {
			Self::AmdSevSnp => "amd-sev-snp",
			Self::IntelTdx => "intel-tdx",
			Self::Contrast => "contrast",
		}
	}
}

/// High-level isolation profile derived from a release [`Policy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RuntimeProfile {
	/// Cluster default container runtime.
	Standard,
	/// User-space kernel sandbox (`gvisor`).
	GVisor,
	/// Hardware-isolated confidential computing enclave with TLS pass-through.
	Confidential { tee: ConfidentialTee },
}

impl RuntimeProfile {
	/// The Kubernetes `RuntimeClass` name implied by this profile, if any.
	#[must_use]
	pub const fn runtime_class(self) -> Option<&'static str> {
		match self {
			Self::Standard => None,
			Self::GVisor => Some("gvisor"),
			Self::Confidential { tee } => Some(tee.runtime_class()),
		}
	}

	/// Whether this profile requires hardware TEE isolation and TLS pass-through.
	#[must_use]
	pub const fn is_confidential(self) -> bool {
		matches!(self, Self::Confidential { .. })
	}
}

/// The policy every process of the release lives under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
	/// The `RuntimeClass` pods run under, such as a sandboxed one. None keeps
	/// the cluster's own default.
	pub runtime_class: Option<String>,
	/// Optional hardware TEE profile. When set, `runtime_class` must match
	/// [`ConfidentialTee::runtime_class`] so pods can never silently downgrade
	/// onto non-confidential nodes, and ingress uses TCP TLS pass-through so
	/// TLS terminates inside the enclave.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub confidential: Option<ConfidentialTee>,
	pub egress: Egress,
	/// Explicit public CIDR allowlist enforced via Kubernetes `NetworkPolicy`
	/// when non-empty, replacing open internet egress with only these prefixes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub egress_allowlist: Vec<String>,
	pub quota: Quota,
	/// The database's door, when the environment has one.
	pub database: Option<DatabaseAccess>,
}

impl Policy {
	/// Returns the effective isolation profile configured by this policy.
	#[must_use]
	pub fn runtime_profile(&self) -> RuntimeProfile {
		if let Some(tee) = self.confidential {
			RuntimeProfile::Confidential { tee }
		} else if self.runtime_class.as_deref() == Some("gvisor") {
			RuntimeProfile::GVisor
		} else {
			RuntimeProfile::Standard
		}
	}
}

/// The whole desired state of one environment: the processes, their routes,
/// and the policy they live under. Immutable once applied — a change is a
/// new deployment number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseSpec {
	/// Immutable asset directory published by this release's build.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub web_assets: Option<WebAssetRoute>,
	pub environment: EnvironmentRef,
	/// The deployment this release is, one number per environment.
	pub deployment: u64,
	pub processes: Vec<Process>,
	pub routes: Vec<Route>,
	pub policy: Policy,
	/// The platform's services the release reaches. A spec written before
	/// they existed has none.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub platform: Vec<PlatformService>,
	/// Optional dedicated managed Postgres cluster provisioned inside this
	/// environment's own namespace.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub database: Option<DedicatedDatabase>,
}

/// Redirects a release's public package path into its immutable CDN directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebAssetRoute {
	pub prefix: String,
	pub directory: String,
}

impl WebAssetRoute {
	fn valid(&self) -> bool {
		let safe = |path: &str| {
			path.len() <= 512
				&& path.split('/').all(|part| {
					!part.is_empty()
						&& part != "." && part != ".."
						&& part
							.bytes()
							.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
				})
		};
		self.prefix.strip_prefix('/').is_some_and(safe) && safe(&self.directory)
	}
}

impl ReleaseSpec {
	/// Refuses a spec no runtime could honor, naming the first reason in a
	/// fixed order: processes, dedicated database, quota, policy, platform
	/// services, then routes.
	///
	/// # Errors
	/// A [`SpecError`] naming the rule the spec breaks.
	pub fn validate(&self) -> Result<(), SpecError> {
		if self
			.web_assets
			.as_ref()
			.is_some_and(|assets| !assets.valid())
		{
			return Err(SpecError::WebAssetPath);
		}
		self.validate_processes()?;
		self.validate_database()?;
		self.validate_quota()?;
		self.validate_policy()?;
		self.validate_platform()?;

		self.validate_routes()?;

		Ok(())
	}

	fn validate_policy(&self) -> Result<(), SpecError> {
		if let Some(tee) = self.policy.confidential {
			let expected = tee.runtime_class();

			if self.policy.runtime_class.as_deref() != Some(expected) {
				return Err(SpecError::ConfidentialRuntimeClassMismatch {
					expected: expected.to_owned(),
					actual: self.policy.runtime_class.clone(),
				});
			}

			if let Some(sleeping) = self.processes.iter().find(|process| process.scale.sleep) {
				return Err(SpecError::ConfidentialSleepUnsupported {
					process: sleeping.name.clone(),
				});
			}
		}

		if self.policy.egress_allowlist.len() > 64 {
			return Err(SpecError::TooManyEgressCidrs {
				count: self.policy.egress_allowlist.len(),
			});
		}

		for cidr in &self.policy.egress_allowlist {
			if !is_public_cidr(cidr) {
				return Err(SpecError::InvalidEgressCidr { cidr: cidr.clone() });
			}
		}

		Ok(())
	}

	/// Whether a route may name `name`: a process, or a platform service.
	fn is_route_target(&self, name: &str) -> bool {
		self.processes.iter().any(|process| process.name == name)
			|| self.platform.iter().any(|service| service.name == name)
	}

	fn validate_platform(&self) -> Result<(), SpecError> {
		for (index, service) in self.platform.iter().enumerate() {
			if !is_dns_label(&service.name) || service.name == INTERCEPTOR {
				return Err(SpecError::PlatformName {
					name: service.name.clone(),
				});
			}

			if self
				.processes
				.iter()
				.any(|process| process.name == service.name)
				|| self.platform[..index]
					.iter()
					.any(|other| other.name == service.name)
			{
				return Err(SpecError::DuplicateProcess {
					name: service.name.clone(),
				});
			}

			if !is_dns_label(&service.namespace) {
				return Err(SpecError::PlatformNamespace {
					name: service.name.clone(),
					namespace: service.namespace.clone(),
				});
			}

			if !is_hostname(&service.host) {
				return Err(SpecError::PlatformHost {
					name: service.name.clone(),
					host: service.host.clone(),
				});
			}

			if service.port == 0 {
				return Err(SpecError::InvalidPort {
					process: service.name.clone(),
				});
			}
		}

		Ok(())
	}

	fn validate_processes(&self) -> Result<(), SpecError> {
		for process in &self.processes {
			if !is_dns_label(&process.name) {
				return Err(SpecError::ProcessName {
					name: process.name.clone(),
				});
			}
		}

		for (index, process) in self.processes.iter().enumerate() {
			if self.processes[..index]
				.iter()
				.any(|other| other.name == process.name)
			{
				return Err(SpecError::DuplicateProcess {
					name: process.name.clone(),
				});
			}
		}

		let mut apps = self.processes.iter().filter(|p| p.kind == ProcessKind::App);

		if apps.next().is_none() {
			return Err(SpecError::NoApp);
		}

		if apps.next().is_some() {
			let names = self
				.processes
				.iter()
				.filter(|p| p.kind == ProcessKind::App)
				.map(|p| p.name.as_str())
				.collect::<Vec<_>>()
				.join(", ");

			return Err(SpecError::TooManyApps { names });
		}

		for process in &self.processes {
			Self::validate_one_process(process)?;
		}

		Ok(())
	}

	fn validate_one_process(process: &Process) -> Result<(), SpecError> {
		let name = &process.name;

		if process.port == 0 {
			return Err(SpecError::InvalidPort {
				process: name.clone(),
			});
		}

		if process.image.repository.is_empty() {
			return Err(SpecError::ImageRepository {
				process: name.clone(),
			});
		}

		if !is_digest(&process.image.digest) {
			return Err(SpecError::InvalidDigest {
				process: name.clone(),
				digest: process.image.digest.clone(),
			});
		}

		for variable in process.env.keys().chain(process.secret_env.keys()) {
			if !is_env_name(variable) {
				return Err(SpecError::InvalidEnvName {
					process: name.clone(),
					variable: variable.clone(),
				});
			}
		}

		for variable in process.env.keys() {
			if process.secret_env.contains_key(variable) {
				return Err(SpecError::EnvNameConflict {
					process: name.clone(),
					variable: variable.clone(),
				});
			}
		}

		for volume in &process.volumes {
			if !is_dns_label(&volume.name) {
				return Err(SpecError::VolumeName {
					process: name.clone(),
					name: volume.name.clone(),
				});
			}
		}

		let scale = &process.scale;

		if scale.min > scale.max {
			return Err(SpecError::ScaleInverted {
				process: name.clone(),
				min: scale.min,
				max: scale.max,
			});
		}

		if scale.sleep && scale.min != 0 {
			return Err(SpecError::SleepNeedsMinZero {
				process: name.clone(),
				min: scale.min,
			});
		}

		if !process.volumes.is_empty() && scale.max != 1 {
			return Err(SpecError::VolumesNeedOneReplica {
				process: name.clone(),
				max: scale.max,
			});
		}

		Ok(())
	}

	fn validate_database(&self) -> Result<(), SpecError> {
		let Some(db) = &self.database else {
			return Ok(());
		};

		if !is_database_name(&db.name) {
			return Err(SpecError::DatabaseName {
				name: db.name.clone(),
			});
		}

		if db.storage_gib == 0 {
			return Err(SpecError::DatabaseStorageZero);
		}

		if db.instances == 0 {
			return Err(SpecError::DatabaseInstancesZero);
		}

		if db.cpu_millis == 0 {
			return Err(SpecError::DatabaseCpuZero);
		}

		if db.memory_mib == 0 {
			return Err(SpecError::DatabaseMemoryZero);
		}

		if db.max_connections < 20 {
			return Err(SpecError::DatabaseMaxConnectionsTooLow {
				max_connections: db.max_connections,
			});
		}

		if let Some(storage_class) = &db.storage_class
			&& !is_dns_label(storage_class)
		{
			return Err(SpecError::DatabaseStorageClass {
				storage_class: storage_class.clone(),
			});
		}

		if let Some(backup_bucket) = &db.backup_bucket
			&& (!backup_bucket.starts_with("s3://")
				|| backup_bucket.len() <= "s3://".len()
				|| backup_bucket
					.chars()
					.any(|c| c.is_control() || c.is_whitespace()))
		{
			return Err(SpecError::DatabaseBackupBucket {
				backup_bucket: backup_bucket.clone(),
			});
		}

		if db.secret_key.is_empty() {
			return Err(SpecError::DatabaseSecretKeyEmpty);
		}

		Ok(())
	}

	/// The totals are what the environment may take at full scale: every
	/// process at its maximum replica count plus its rolling surge, plus any
	/// dedicated Postgres cluster and its `PgBouncer` pooler. Storage counts
	/// each claim once, not per app replica — a claim is shared, and a
	/// process with volumes cannot scale past one replica anyway.
	fn validate_quota(&self) -> Result<(), SpecError> {
		let [cpu_millis, memory_mib, pods, storage_gib] =
			quota_totals(&self.processes, self.database.as_ref());

		let quota = &self.policy.quota;

		if cpu_millis > u64::from(quota.cpu_millis) {
			return Err(SpecError::QuotaCpu {
				used: cpu_millis,
				allowed: u64::from(quota.cpu_millis),
			});
		}

		if memory_mib > u64::from(quota.memory_mib) {
			return Err(SpecError::QuotaMemory {
				used: memory_mib,
				allowed: u64::from(quota.memory_mib),
			});
		}

		if pods > u64::from(quota.pods) {
			return Err(SpecError::QuotaPods {
				used: pods,
				allowed: u64::from(quota.pods),
			});
		}

		if storage_gib > u64::from(quota.storage_gib) {
			return Err(SpecError::QuotaStorage {
				used: storage_gib,
				allowed: u64::from(quota.storage_gib),
			});
		}

		Ok(())
	}

	fn validate_routes(&self) -> Result<(), SpecError> {
		for route in &self.routes {
			if !is_hostname(&route.hostname) {
				return Err(SpecError::Hostname {
					hostname: route.hostname.clone(),
				});
			}

			if !route.path_prefix.starts_with('/') {
				return Err(SpecError::PathPrefix {
					process: route.process.clone(),
					prefix: route.path_prefix.clone(),
				});
			}

			if !self.is_route_target(&route.process) {
				return Err(SpecError::UnknownRouteProcess {
					process: route.process.clone(),
				});
			}
		}

		Ok(())
	}
}

/// Why a [`ReleaseSpec`] cannot be applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SpecError {
	#[error("invalid public web asset prefix or storage directory")]
	WebAssetPath,
	#[error(
		"process names must be lower-case DNS labels: a letter first, then letters, digits and \
		 hyphens, ending in a letter or digit, at most 63 characters — not {name:?}"
	)]
	ProcessName { name: String },
	#[error("two processes are named {name:?}")]
	DuplicateProcess { name: String },
	#[error("exactly one process of kind `app` is required; this spec has none")]
	NoApp,
	#[error("exactly one process of kind `app` is allowed; this spec names several: {names}")]
	TooManyApps { names: String },
	#[error("process {process:?} listens on port 0, but 0 is not a port")]
	InvalidPort { process: String },
	#[error("process {process:?} has no image repository")]
	ImageRepository { process: String },
	#[error(
		"process {process:?} has image digest {digest:?}: a digest is `sha256:` followed by 64 \
		 lower-case hex characters, never a tag"
	)]
	InvalidDigest { process: String, digest: String },
	#[error(
		"process {process:?} sets the environment variable {variable:?}: names are C identifiers, \
		 a letter or underscore first, then letters, digits and underscores"
	)]
	InvalidEnvName { process: String, variable: String },
	#[error(
		"process {process:?} sets {variable:?} both as a plain and as a secret environment \
		 variable"
	)]
	EnvNameConflict { process: String, variable: String },
	#[error(
		"process {process:?} has a volume named {name:?}: volume names follow the same rules as \
		 process names"
	)]
	VolumeName { process: String, name: String },
	#[error("process {process:?} scales from {min} to {max} replicas: min must not exceed max")]
	ScaleInverted { process: String, min: u32, max: u32 },
	#[error("process {process:?} sleeps when idle, so its minimum must be 0, not {min}")]
	SleepNeedsMinZero { process: String, min: u32 },
	#[error(
		"process {process:?} has volumes, so every replica would write to its own copy of the \
		 same claim; its maximum must be 1, not {max}"
	)]
	VolumesNeedOneReplica { process: String, max: u32 },
	#[error(
		"at full scale the environment wants {used} millicores of CPU, more than the quota's \
		 {allowed}"
	)]
	QuotaCpu { used: u64, allowed: u64 },
	#[error(
		"at full scale the environment wants {used} MiB of memory, more than the quota's {allowed}"
	)]
	QuotaMemory { used: u64, allowed: u64 },
	#[error("at full scale the environment runs {used} pods, more than the quota's {allowed}")]
	QuotaPods { used: u64, allowed: u64 },
	#[error("the environment's volumes hold {used} GiB, more than the quota's {allowed}")]
	QuotaStorage { used: u64, allowed: u64 },
	#[error(
		"{hostname:?} is not a usable host name: a lower-case name of letters, digits and hyphens \
		 in labels separated by dots, at least two labels, at most 253 characters"
	)]
	Hostname { hostname: String },
	#[error("the route to {process:?} has the path prefix {prefix:?}: it must start with `/`")]
	PathPrefix { process: String, prefix: String },
	#[error(
		"a route names the process {process:?}, but no process or platform service with that name \
		 exists"
	)]
	UnknownRouteProcess { process: String },
	#[error(
		"platform service names follow the same rules as process names, and `http-interceptor` is \
		 the cluster's own: not {name:?}"
	)]
	PlatformName { name: String },
	#[error("platform service {name:?} runs in {namespace:?}, which isn't a namespace's name")]
	PlatformNamespace { name: String, namespace: String },
	#[error("platform service {name:?} answers on {host:?}, which isn't a host name")]
	PlatformHost { name: String, host: String },
	#[error(
		"dedicated database name {name:?} must be a lower-case Postgres identifier: a letter \
		 first, then letters, digits, and underscores, at most 63 characters"
	)]
	DatabaseName { name: String },
	#[error("dedicated database storage_gib must be greater than zero")]
	DatabaseStorageZero,
	#[error("dedicated database instances must be at least 1")]
	DatabaseInstancesZero,
	#[error("dedicated database cpu_millis must be greater than zero")]
	DatabaseCpuZero,
	#[error("dedicated database memory_mib must be greater than zero")]
	DatabaseMemoryZero,
	#[error("dedicated database max_connections must be at least 20, not {max_connections}")]
	DatabaseMaxConnectionsTooLow { max_connections: u32 },
	#[error("dedicated database storage_class {storage_class:?} must be a lower-case DNS label")]
	DatabaseStorageClass { storage_class: String },
	#[error(
		"dedicated database backup_bucket {backup_bucket:?} must be a non-empty `s3://` URL \
		 without whitespace or control characters"
	)]
	DatabaseBackupBucket { backup_bucket: String },
	#[error("dedicated database secret_key must not be empty")]
	DatabaseSecretKeyEmpty,
	#[error(
		"policy egress_allowlist entry {cidr:?} must be a public routable CIDR (never private, \
		 link-local, loopback, or reserved)"
	)]
	InvalidEgressCidr { cidr: String },
	#[error("policy egress_allowlist has {count} entries, exceeding the maximum of 64")]
	TooManyEgressCidrs { count: usize },
	#[error("confidential release requires policy.runtime_class == {expected:?}, not {actual:?}")]
	ConfidentialRuntimeClassMismatch {
		expected: String,
		actual: Option<String>,
	},
	#[error(
		"confidential process {process:?} cannot enable scale.sleep because an HTTP wake \
		 interceptor would terminate TLS outside the enclave"
	)]
	ConfidentialSleepUnsupported { process: String },
}

/// Non-public IPv4 CIDR ranges refused in tenant egress allowlists and
/// blocked by `ClusterProfile::platform_defaults`: unspecified,
/// RFC 1918 private, RFC 6598 CGNAT/mesh, loopback, link-local/IMDS,
/// multicast, and reserved ranges.
pub(crate) const BLOCKED_V4_CIDRS: &[(std::net::Ipv4Addr, u8)] = &[
	(std::net::Ipv4Addr::UNSPECIFIED, 8),
	(std::net::Ipv4Addr::new(10, 0, 0, 0), 8),
	(std::net::Ipv4Addr::new(100, 64, 0, 0), 10),
	(std::net::Ipv4Addr::new(127, 0, 0, 0), 8),
	(std::net::Ipv4Addr::new(169, 254, 0, 0), 16),
	(std::net::Ipv4Addr::new(172, 16, 0, 0), 12),
	(std::net::Ipv4Addr::new(192, 168, 0, 0), 16),
	(std::net::Ipv4Addr::new(224, 0, 0, 0), 4),
	(std::net::Ipv4Addr::new(240, 0, 0, 0), 4),
];

pub(crate) fn is_public_cidr(cidr: &str) -> bool {
	use std::net::IpAddr;
	use std::net::Ipv6Addr;

	let Some((addr_str, prefix_str)) = cidr.split_once('/') else {
		return false;
	};
	let Ok(addr) = addr_str.parse::<IpAddr>() else {
		return false;
	};
	let Ok(prefix) = prefix_str.parse::<u8>() else {
		return false;
	};

	match addr {
		IpAddr::V4(ip) => {
			if prefix == 0 || prefix > 32 {
				return false;
			}

			!BLOCKED_V4_CIDRS.iter().any(|&(blocked, blocked_prefix)| {
				let min_prefix = prefix.min(blocked_prefix);
				let mask = u32::MAX << (32 - min_prefix);
				(u32::from(ip) & mask) == (u32::from(blocked) & mask)
			})
		}
		IpAddr::V6(ip) => {
			if prefix == 0 || prefix > 128 {
				return false;
			}

			const BLOCKED_V6: &[(Ipv6Addr, u8)] = &[
				(Ipv6Addr::UNSPECIFIED, 128),
				(Ipv6Addr::LOCALHOST, 128),
				(Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7),
				(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0), 10),
				(Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 0), 8),
			];
			!BLOCKED_V6.iter().any(|&(blocked, blocked_prefix)| {
				let min_prefix = prefix.min(blocked_prefix);
				let mask = u128::MAX << (128 - min_prefix);
				(u128::from(ip) & mask) == (u128::from(blocked) & mask)
			})
		}
	}
}

/// The bridge to the KEDA HTTP add-on's interceptor that a release with a
/// sleeping process gets: no platform service may take its name.
pub(crate) const INTERCEPTOR: &str = "http-interceptor";

/// A lower-case Postgres database / role identifier: a lower-case ASCII letter
/// first, then lower-case ASCII letters, digits, and underscores, at most 63
/// characters.
fn is_database_name(name: &str) -> bool {
	let bytes = name.as_bytes();
	!bytes.is_empty()
		&& bytes.len() <= 63
		&& bytes[0].is_ascii_lowercase()
		&& bytes
			.iter()
			.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

/// An RFC 1035 label, the shape every name this crate builds needs: a
/// lower-case letter first, then letters, digits and hyphens, ending in a
/// letter or digit, at most 63 characters.
fn is_dns_label(name: &str) -> bool {
	let bytes = name.as_bytes();

	if bytes.is_empty() || bytes.len() > 63 || !bytes[0].is_ascii_lowercase() {
		return false;
	}

	if !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
		return false;
	}

	bytes
		.iter()
		.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// One label of a host name. Unlike a process name it may start with a
/// digit: `9notes.example.com` is a legal host.
fn is_hostname_label(label: &str) -> bool {
	let bytes = label.as_bytes();

	if bytes.is_empty() || bytes.len() > 63 {
		return false;
	}

	if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
		return false;
	}

	bytes
		.iter()
		.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// A usable public host name: lower-case labels separated by dots, at
/// least two of them, at most 253 characters in all.
fn is_hostname(name: &str) -> bool {
	if name.is_empty() || name.len() > 253 {
		return false;
	}

	let labels: Vec<&str> = name.split('.').collect();
	labels.len() >= 2 && labels.iter().all(|label| is_hostname_label(label))
}

/// An environment variable name, as a C identifier: a letter or underscore
/// first, then letters, digits and underscores.
fn is_env_name(name: &str) -> bool {
	let mut chars = name.chars();
	let Some(first) = chars.next() else {
		return false;
	};
	(first.is_ascii_alphabetic() || first == '_')
		&& chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// An image digest: `sha256:` followed by 64 lower-case hex characters.
fn is_digest(digest: &str) -> bool {
	let Some(hex) = digest.strip_prefix("sha256:") else {
		return false;
	};
	hex.len() == 64
		&& hex
			.bytes()
			.all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn named(slug: &str, suffix: u8) -> NamedRef {
		NamedRef {
			slug: slug.to_owned(),
			id: Uuid::from_u128(u128::from_be_bytes([
				0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, suffix,
			])),
		}
	}

	fn environment() -> EnvironmentRef {
		EnvironmentRef {
			organization: named("acme", 1),
			project: named("notes", 2),
			environment: named("production", 3),
		}
	}

	/// The digest of the word `test`, in the form a release names.
	fn digest() -> String {
		"sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08".to_owned()
	}

	fn base_spec() -> ReleaseSpec {
		ReleaseSpec {
			web_assets: None,
			platform: Vec::new(),
			database: None,
			environment: environment(),
			deployment: 1,
			processes: vec![Process {
				name: "app".to_owned(),
				kind: ProcessKind::App,
				image: Image {
					repository: "ghcr.io/acme/notes".to_owned(),
					digest: digest(),
				},
				command: vec!["/app/server".to_owned()],
				args: vec![],
				port: 8080,
				probes: Probes {
					ready: "/readyz".to_owned(),
					live: "/healthz".to_owned(),
				},
				env: BTreeMap::new(),
				secret_env: BTreeMap::new(),
				resources: Resources {
					cpu_request_millis: 100,
					cpu_limit_millis: 500,
					memory_mib: 128,
				},
				scale: Scale {
					min: 0,
					max: 1,
					sleep: true,
				},
				volumes: vec![],
			}],
			routes: vec![Route {
				hostname: "notes.leptoskit.app".to_owned(),
				path_prefix: "/".to_owned(),
				process: "app".to_owned(),
				strip_cookies: false,
				tls: Tls::Wildcard,
			}],
			policy: Policy {
				runtime_class: Some("gvisor".to_owned()),
				confidential: None,
				egress: Egress::Internet,
				egress_allowlist: Vec::new(),
				quota: Quota {
					cpu_millis: 1000,
					memory_mib: 256,
					pods: 2,
					storage_gib: 1,
				},
				database: None,
			},
		}
	}

	fn assert_fails(spec: &ReleaseSpec, which: &str) -> SpecError {
		spec.validate().expect_err(which)
	}

	fn assert_passes(spec: &ReleaseSpec, which: &str) {
		assert_eq!(spec.validate(), Ok(()), "{which}");
	}

	#[test]
	fn the_namespace_is_built_from_the_ids_alone() {
		let first = environment();
		assert_eq!(first.namespace(), "lk-6211248c257b072bf4f6");
		let mut renamed = first.clone();
		renamed.project.slug = "renamed".to_owned();
		assert_eq!(
			renamed.namespace(),
			first.namespace(),
			"a slug rename moves nothing"
		);
		let mut different = first;
		different.environment.id = named("staging", 4).id;
		assert_ne!(different.namespace(), "lk-6211248c257b072bf4f6");

		assert!(different.namespace().starts_with("lk-"));
		assert_eq!(different.namespace().len(), 23);
	}

	#[test]
	fn a_valid_spec_passes() {
		assert_passes(&base_spec(), "the base spec");
	}

	#[test]
	fn minimum_quota_includes_surge_but_not_for_recreate() {
		let mut spec = base_spec();
		spec.processes[0].scale.min = 1;
		spec.processes[0].scale.sleep = false;
		spec.policy.quota = Quota::for_processes(&spec.processes);
		assert_eq!(
			spec.policy.quota,
			Quota {
				cpu_millis: 1000,
				memory_mib: 256,
				pods: 2,
				storage_gib: 0,
			}
		);
		assert_passes(&spec, "one xs plus its surge pod");
		spec.policy.quota.pods -= 1;
		assert!(matches!(spec.validate(), Err(SpecError::QuotaPods { .. })));

		spec.processes[0].volumes.push(Volume {
			name: "data".to_owned(),
			mount_path: "/data".to_owned(),
			size_gib: 1,
		});
		spec.policy.quota = Quota::for_processes(&spec.processes);
		assert_eq!(spec.policy.quota.pods, 1);
		assert_eq!(spec.policy.quota.cpu_millis, 500);
		assert_passes(&spec, "recreate does not surge");
	}

	#[test]
	fn process_names_must_be_dns_labels() {
		let mut spec = base_spec();
		spec.processes[0].name = "App".to_owned();
		assert!(matches!(
			assert_fails(&spec, "uppercase"),
			SpecError::ProcessName { .. }
		));

		let mut spec = base_spec();
		spec.processes[0].name = "-app".to_owned();
		assert!(matches!(
			assert_fails(&spec, "leading hyphen"),
			SpecError::ProcessName { .. }
		));

		let mut spec = base_spec();
		spec.processes[0].name = "1app".to_owned();
		assert!(matches!(
			assert_fails(&spec, "leading digit"),
			SpecError::ProcessName { .. }
		));

		let mut spec = base_spec();
		spec.processes[0].name = "a".repeat(64);
		assert!(matches!(
			assert_fails(&spec, "too long"),
			SpecError::ProcessName { .. }
		));

		let mut spec = base_spec();
		spec.processes[0].name = "app-1".to_owned();
		spec.routes[0].process = "app-1".to_owned();
		assert_passes(&spec, "digits and hyphens inside a name");
	}

	#[test]
	fn process_names_must_be_unique() {
		let mut spec = base_spec();
		let mut second = spec.processes[0].clone();
		second.kind = ProcessKind::Service;
		spec.processes.push(second);
		assert!(matches!(
			assert_fails(&spec, "duplicate"),
			SpecError::DuplicateProcess { .. }
		));
	}

	#[test]
	fn exactly_one_app_process() {
		let mut spec = base_spec();
		spec.processes.clear();
		assert!(matches!(assert_fails(&spec, "no app"), SpecError::NoApp));

		let mut spec = base_spec();
		let mut second = spec.processes[0].clone();
		second.name = "twin".to_owned();
		spec.processes.push(second);
		assert!(matches!(
			assert_fails(&spec, "two apps"),
			SpecError::TooManyApps { .. }
		));
	}

	#[test]
	fn routes_must_name_a_process() {
		let mut spec = base_spec();
		spec.routes[0].process = "search".to_owned();
		assert!(matches!(
			assert_fails(&spec, "unknown"),
			SpecError::UnknownRouteProcess { .. }
		));
	}

	#[test]
	fn scale_needs_min_at_most_max() {
		let mut spec = base_spec();
		spec.processes[0].scale = Scale {
			min: 2,
			max: 1,
			sleep: false,
		};
		assert!(matches!(
			assert_fails(&spec, "inverted"),
			SpecError::ScaleInverted { .. }
		));

		let mut spec = base_spec();
		spec.processes[0].scale = Scale {
			min: 2,
			max: 5,
			sleep: false,
		};
		spec.policy.quota = Quota {
			cpu_millis: 3000,
			memory_mib: 768,
			pods: 6,
			storage_gib: 1,
		};
		assert_passes(&spec, "min below max");
	}

	#[test]
	fn sleep_needs_min_zero() {
		let mut spec = base_spec();
		spec.processes[0].scale = Scale {
			min: 1,
			max: 1,
			sleep: true,
		};
		assert!(matches!(
			assert_fails(&spec, "sleeping at one"),
			SpecError::SleepNeedsMinZero { .. }
		));
	}

	#[test]
	fn volumes_need_one_replica() {
		let mut spec = base_spec();
		spec.processes[0].volumes = vec![Volume {
			name: "data".to_owned(),
			mount_path: "/data".to_owned(),
			size_gib: 1,
		}];
		spec.processes[0].scale = Scale {
			min: 1,
			max: 2,
			sleep: false,
		};
		assert!(matches!(
			assert_fails(&spec, "scaling a volume"),
			SpecError::VolumesNeedOneReplica { .. }
		));

		let mut spec = base_spec();
		spec.processes[0].volumes = vec![Volume {
			name: "data".to_owned(),
			mount_path: "/data".to_owned(),
			size_gib: 1,
		}];
		spec.processes[0].scale = Scale {
			min: 1,
			max: 1,
			sleep: false,
		};
		assert_passes(&spec, "one replica with a volume");
	}

	#[test]
	fn the_quota_holds_the_full_scale() {
		// The checks run in a fixed order — CPU, memory, pods, storage — so
		// each case fits everything before the resource it names.
		let mut spec = base_spec();
		spec.processes[0].scale = Scale {
			min: 1,
			max: 2,
			sleep: false,
		};
		spec.policy.quota.cpu_millis = 999;
		assert!(matches!(
			assert_fails(&spec, "cpu"),
			SpecError::QuotaCpu {
				used: 1500,
				allowed: 999
			}
		));

		let mut spec = base_spec();
		spec.processes[0].scale = Scale {
			min: 1,
			max: 2,
			sleep: false,
		};
		spec.policy.quota.cpu_millis = 1500;
		spec.policy.quota.memory_mib = 255;
		assert!(matches!(
			assert_fails(&spec, "memory"),
			SpecError::QuotaMemory {
				used: 384,
				allowed: 255
			}
		));

		let mut spec = base_spec();
		spec.processes[0].scale = Scale {
			min: 1,
			max: 2,
			sleep: false,
		};
		spec.policy.quota.cpu_millis = 1500;
		spec.policy.quota.memory_mib = 384;
		spec.policy.quota.pods = 1;
		assert!(matches!(
			assert_fails(&spec, "pods"),
			SpecError::QuotaPods {
				used: 3,
				allowed: 1
			}
		));

		let mut spec = base_spec();
		spec.processes[0].volumes = vec![Volume {
			name: "data".to_owned(),
			mount_path: "/data".to_owned(),
			size_gib: 2,
		}];
		spec.processes[0].scale = Scale {
			min: 1,
			max: 1,
			sleep: false,
		};
		spec.policy.quota.storage_gib = 1;
		assert!(matches!(
			assert_fails(&spec, "storage"),
			SpecError::QuotaStorage {
				used: 2,
				allowed: 1
			}
		));

		let mut spec = base_spec();
		spec.processes[0].scale = Scale {
			min: 1,
			max: 2,
			sleep: false,
		};
		spec.policy.quota = Quota {
			cpu_millis: 1500,
			memory_mib: 384,
			pods: 3,
			storage_gib: 0,
		};
		assert_passes(&spec, "an exact fit");
	}

	#[test]
	fn hostnames_must_be_valid() {
		for hostname in [
			"notes",
			"Notes.example.com",
			"notes..com",
			"-notes.example.com",
			"notes.exa mple.com",
		] {
			let mut spec = base_spec();
			spec.routes[0].hostname = hostname.to_owned();
			assert!(matches!(
				assert_fails(&spec, hostname),
				SpecError::Hostname { .. }
			));
		}

		let mut spec = base_spec();
		spec.routes[0].hostname = "9notes.example.com".to_owned();
		assert_passes(&spec, "a leading digit is a legal host label");
	}

	#[test]
	fn path_prefixes_must_start_with_a_slash() {
		let mut spec = base_spec();
		spec.routes[0].path_prefix = "notes".to_owned();
		assert!(matches!(
			assert_fails(&spec, "no slash"),
			SpecError::PathPrefix { .. }
		));
	}

	#[test]
	fn environment_names_must_be_identifiers() {
		let mut spec = base_spec();
		spec.processes[0]
			.env
			.insert("9LOG".to_owned(), "info".to_owned());
		assert!(matches!(
			assert_fails(&spec, "digit first"),
			SpecError::InvalidEnvName { .. }
		));

		let mut spec = base_spec();
		spec.processes[0]
			.secret_env
			.insert("LOG-LEVEL".to_owned(), "log-level".to_owned());
		assert!(matches!(
			assert_fails(&spec, "hyphen"),
			SpecError::InvalidEnvName { .. }
		));

		let mut spec = base_spec();
		spec.processes[0]
			.secret_env
			.insert("_PRIVATE".to_owned(), "private".to_owned());
		assert_passes(&spec, "underscore-prefixed secret variable");
	}

	#[test]
	fn a_variable_cannot_be_plain_and_secret() {
		let mut spec = base_spec();
		spec.processes[0]
			.env
			.insert("TOKEN".to_owned(), "plain".to_owned());
		spec.processes[0]
			.secret_env
			.insert("TOKEN".to_owned(), "token".to_owned());
		assert!(matches!(
			assert_fails(&spec, "conflict"),
			SpecError::EnvNameConflict { .. }
		));
	}

	#[test]
	fn ports_must_be_nonzero() {
		let mut spec = base_spec();
		spec.processes[0].port = 0;
		assert!(matches!(
			assert_fails(&spec, "zero port"),
			SpecError::InvalidPort { .. }
		));
	}

	#[test]
	fn digests_must_be_well_formed() {
		let mut spec = base_spec();
		spec.processes[0].image.digest = "v1.2.3".to_owned();
		assert!(matches!(
			assert_fails(&spec, "a tag"),
			SpecError::InvalidDigest { .. }
		));

		let mut spec = base_spec();
		spec.processes[0].image.digest = format!("sha256:{}", "a".repeat(63));
		assert!(matches!(
			assert_fails(&spec, "short hex"),
			SpecError::InvalidDigest { .. }
		));

		let mut spec = base_spec();
		spec.processes[0].image.digest = format!("sha256:{}", "A".repeat(64));
		assert!(matches!(
			assert_fails(&spec, "uppercase"),
			SpecError::InvalidDigest { .. }
		));

		let mut spec = base_spec();
		spec.processes[0].image.digest = format!("sha512:{}", "a".repeat(64));
		assert!(matches!(
			assert_fails(&spec, "wrong algorithm"),
			SpecError::InvalidDigest { .. }
		));
	}

	#[test]
	fn volumes_need_dns_label_names() {
		let mut spec = base_spec();
		spec.processes[0].volumes = vec![Volume {
			name: "data/data".to_owned(),
			mount_path: "/data".to_owned(),
			size_gib: 1,
		}];
		spec.processes[0].scale = Scale {
			min: 1,
			max: 1,
			sleep: false,
		};
		assert!(matches!(
			assert_fails(&spec, "slash in name"),
			SpecError::VolumeName { .. }
		));
	}

	#[test]
	fn the_name_helpers_match_the_rules_they_document() {
		assert!(is_dns_label("app-1"));
		assert!(!is_dns_label(""));
		assert!(!is_dns_label("App"));
		assert!(!is_dns_label("app-"));
		assert!(!is_dns_label(&"a".repeat(64)));

		assert!(is_hostname("notes.example.com"));
		assert!(!is_hostname("localhost"));
		assert!(!is_hostname("notes.example.com-"));
		assert!(!is_hostname(&format!("{}.com", "a".repeat(253))));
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
	fn a_route_may_name_a_platform_service() {
		let mut spec = base_spec();
		spec.routes.push(Route {
			hostname: "notes-acme.leptoskit.app".to_owned(),
			path_prefix: "/_leptoskit/services/notifications/".to_owned(),
			process: "notifications".to_owned(),
			strip_cookies: false,
			tls: Tls::Wildcard,
		});
		assert_eq!(
			spec.validate(),
			Err(SpecError::UnknownRouteProcess {
				process: "notifications".to_owned()
			})
		);

		spec.platform.push(hub());
		assert_eq!(spec.validate(), Ok(()));
	}

	#[test]
	fn a_platform_service_is_refused_by_name() {
		let mut spec = base_spec();
		let process = spec.processes[0].name.clone();

		for (change, error) in [
			(
				Box::new(|service: &mut PlatformService| "Hub".clone_into(&mut service.name))
					as Box<dyn Fn(&mut PlatformService)>,
				SpecError::PlatformName {
					name: "Hub".to_owned(),
				},
			),
			(
				Box::new(|service: &mut PlatformService| {
					"http-interceptor".clone_into(&mut service.name);
				}),
				SpecError::PlatformName {
					name: "http-interceptor".to_owned(),
				},
			),
			(
				Box::new(move |service: &mut PlatformService| {
					process.clone_into(&mut service.name);
				}),
				SpecError::DuplicateProcess {
					name: "app".to_owned(),
				},
			),
			(
				Box::new(|service: &mut PlatformService| {
					"Not A Namespace".clone_into(&mut service.namespace);
				}),
				SpecError::PlatformNamespace {
					name: "notifications".to_owned(),
					namespace: "Not A Namespace".to_owned(),
				},
			),
			(
				Box::new(|service: &mut PlatformService| "hub".clone_into(&mut service.host)),
				SpecError::PlatformHost {
					name: "notifications".to_owned(),
					host: "hub".to_owned(),
				},
			),
			(
				Box::new(|service: &mut PlatformService| service.port = 0),
				SpecError::InvalidPort {
					process: "notifications".to_owned(),
				},
			),
		] {
			let mut service = hub();
			change(&mut service);
			spec.platform = vec![service];
			assert_eq!(spec.validate(), Err(error));
		}

		spec.platform = vec![hub(), hub()];
		assert_eq!(
			spec.validate(),
			Err(SpecError::DuplicateProcess {
				name: "notifications".to_owned()
			})
		);
	}

	#[test]
	fn dedicated_database_is_validated_and_counted_in_quota() {
		let valid_db = || DedicatedDatabase {
			size: DedicatedDatabaseSize::M,
			name: "env_0123456789abcdef0123456789abcdef".to_owned(),
			storage_gib: 50,
			cpu_millis: 2000,
			memory_mib: 4096,
			instances: 2,
			max_connections: 400,
			storage_class: Some("local-path".to_owned()),
			backup_bucket: Some("s3://backups/env".to_owned()),
			secret_key: "LEPTOSKIT_DB_PASSWORD".to_owned(),
		};

		let mut spec = base_spec();
		let db = valid_db();
		spec.policy.quota = Quota::for_release(&spec.processes, Some(&db));
		spec.database = Some(db);
		assert_passes(&spec, "valid dedicated database");

		// Round-trip preserves None omission when absent and includes database
		// when set.
		let none_json = serde_json::to_value(base_spec()).expect("json");
		assert!(none_json.get("database").is_none());
		let set_json = serde_json::to_value(&spec).expect("json");
		assert_eq!(set_json["database"]["size"], "m");
		assert_eq!(
			serde_json::from_value::<ReleaseSpec>(set_json).expect("roundtrip"),
			spec
		);

		type MutateDb = fn(&mut DedicatedDatabase);
		let bad_cases: [(MutateDb, SpecError); 10] = [
			(
				|d| d.name = String::new(),
				SpecError::DatabaseName {
					name: String::new(),
				},
			),
			(
				|d| d.name = "Bad-Name".to_owned(),
				SpecError::DatabaseName {
					name: "Bad-Name".to_owned(),
				},
			),
			(|d| d.storage_gib = 0, SpecError::DatabaseStorageZero),
			(|d| d.instances = 0, SpecError::DatabaseInstancesZero),
			(|d| d.cpu_millis = 0, SpecError::DatabaseCpuZero),
			(|d| d.memory_mib = 0, SpecError::DatabaseMemoryZero),
			(
				|d| d.max_connections = 19,
				SpecError::DatabaseMaxConnectionsTooLow {
					max_connections: 19,
				},
			),
			(
				|d| d.storage_class = Some("Bad Class".to_owned()),
				SpecError::DatabaseStorageClass {
					storage_class: "Bad Class".to_owned(),
				},
			),
			(
				|d| d.backup_bucket = Some("http://insecure".to_owned()),
				SpecError::DatabaseBackupBucket {
					backup_bucket: "http://insecure".to_owned(),
				},
			),
			(
				|d| d.secret_key = String::new(),
				SpecError::DatabaseSecretKeyEmpty,
			),
		];

		for (mutate, expected) in bad_cases {
			let mut invalid = spec.clone();
			mutate(invalid.database.as_mut().unwrap());
			assert_eq!(assert_fails(&invalid, "invalid dedicated db"), expected);
		}

		// Insufficient storage quota rejects the dedicated DB.
		let mut tight = spec.clone();
		tight.policy.quota.storage_gib = 50; // needs 2 * 50 = 100 GiB
		assert!(matches!(
			assert_fails(&tight, "tight storage quota"),
			SpecError::QuotaStorage {
				used: 100,
				allowed: 50
			}
		));
	}

	#[test]
	fn observed_telemetry_fields_are_backwards_compatible() {
		let legacy = serde_json::json!({
			"environment": environment(),
			"processes": []
		});
		let parsed: crate::runtime::Observed =
			serde_json::from_value(legacy.clone()).expect("legacy Observed parses");
		assert_eq!(parsed.database_bytes, None);
		assert_eq!(parsed.egress_bytes, None);
		// None fields are omitted to preserve exact legacy JSON representation.
		assert_eq!(serde_json::to_value(&parsed).expect("serialize"), legacy);

		let populated = crate::runtime::Observed {
			environment: environment(),
			processes: Vec::new(),
			database_bytes: Some(12_345_678),
			egress_bytes: Some(98_765),
		};
		let value = serde_json::to_value(&populated).expect("serialize");
		assert_eq!(value["database_bytes"], 12_345_678);
		assert_eq!(value["egress_bytes"], 98_765);
		assert_eq!(
			serde_json::from_value::<crate::runtime::Observed>(value).expect("roundtrip"),
			populated
		);
	}

	#[test]
	fn policy_egress_allowlist_rejects_non_public_and_excessive_cidrs() {
		let mut spec = base_spec();
		spec.policy.egress_allowlist =
			vec!["203.0.113.0/24".to_owned(), "2001:db8::/32".to_owned()];
		assert_passes(&spec, "valid public CIDRs");

		for bad in [
			"not-a-cidr",
			"203.0.113.0/0",
			"169.254.169.254/32",
			"10.0.0.0/8",
			"172.16.0.0/12",
			"192.168.0.0/16",
			"127.0.0.1/32",
			"fe80::/10",
			"::1/128",
		] {
			let mut invalid = base_spec();
			invalid.policy.egress_allowlist = vec![bad.to_owned()];
			assert_eq!(
				assert_fails(&invalid, bad),
				SpecError::InvalidEgressCidr {
					cidr: bad.to_owned()
				}
			);
		}

		let mut too_many = base_spec();
		too_many.policy.egress_allowlist = (0..65).map(|i| format!("203.0.113.{i}/32")).collect();
		assert_eq!(
			assert_fails(&too_many, "too many cidrs"),
			SpecError::TooManyEgressCidrs { count: 65 }
		);
	}

	#[test]
	fn confidential_policy_enforces_runtime_class_and_forbids_sleep() {
		let mut spec = base_spec();
		assert_eq!(spec.policy.runtime_profile(), RuntimeProfile::GVisor);
		assert!(!spec.policy.runtime_profile().is_confidential());

		spec.policy.confidential = Some(ConfidentialTee::AmdSevSnp);
		assert_eq!(
			assert_fails(&spec, "mismatched gvisor runtime class"),
			SpecError::ConfidentialRuntimeClassMismatch {
				expected: "kata-cc-snp".to_owned(),
				actual: Some("gvisor".to_owned()),
			}
		);

		spec.policy.runtime_class = Some("kata-cc-snp".to_owned());
		assert_eq!(
			assert_fails(&spec, "sleep unsupported in confidential mode"),
			SpecError::ConfidentialSleepUnsupported {
				process: "app".to_owned(),
			}
		);

		spec.processes[0].scale = Scale {
			min: 1,
			max: 1,
			sleep: false,
		};
		assert_passes(&spec, "valid AMD SEV-SNP confidential spec");
		assert_eq!(
			spec.policy.runtime_profile(),
			RuntimeProfile::Confidential {
				tee: ConfidentialTee::AmdSevSnp,
			}
		);
		assert_eq!(
			spec.policy.runtime_profile().runtime_class(),
			Some("kata-cc-snp")
		);
		assert!(spec.policy.runtime_profile().is_confidential());
	}
}
