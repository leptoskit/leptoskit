//! Strict operator input. Credentials are references, never configuration
//! values.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::net::IpAddr;

use serde::Deserialize;
use serde::Serialize;

use crate::PlatformError;

/// Tested k3s release: <https://github.com/k3s-io/k3s/releases/tag/v1.35.10%2Bk3s1>
pub const K3S_VERSION: &str = "v1.35.10+k3s1";

/// The most a `control_plane.price_catalogue` may weigh: a Kubernetes
/// `ConfigMap` value may be 1 MiB, and a catalogue of prices is far under.
pub const MAX_PRICE_CATALOGUE_BYTES: usize = 1_048_576;

/// The chart versions this release is tested with, used for every add-on whose
/// version the operator doesn't pin.
pub const CLOUDNATIVE_PG_CHART: &str = "0.29.2";
/// See [`CLOUDNATIVE_PG_CHART`].
pub const KEDA_CHART: &str = "2.21.1";
/// See [`CLOUDNATIVE_PG_CHART`].
pub const KEDA_HTTP_CHART: &str = "0.16.0";
/// See [`CLOUDNATIVE_PG_CHART`].
pub const CERT_MANAGER_CHART: &str = "v1.21.3";
/// See [`CLOUDNATIVE_PG_CHART`].
pub const TRAEFIK_CHART: &str = "42.4.1";
/// See [`CLOUDNATIVE_PG_CHART`].
pub const ZOT_CHART: &str = "0.1.134";

/// Verified point release: <https://gvisor.dev/docs/user_guide/install/#point-release>.
pub const GVISOR_RELEASE: &str = "20261116.0";

/// Official x86-64 tarball digest, verified at
/// <https://storage.googleapis.com/gvisor/releases/release/20261116.0/x86_64/gvisor.tar.zstd.sha512>.
pub const GVISOR_SHA512: &str = "a34261504066142b6c1cc4d1813bb2d092761675416e350edc98c4cc66469b63b6f41acdeed09681b6c717c00e80e437f5f2f9c8d37705b8a9260632867c2b7d";

/// Official origin ranges, verified 2026-11-18 at
/// <https://www.cloudflare.com/ips-v4> and <https://www.cloudflare.com/ips-v6>.
pub const CLOUDFLARE_CIDRS: &[&str] = &[
	"173.245.48.0/20",
	"103.21.244.0/22",
	"103.22.200.0/22",
	"103.31.4.0/22",
	"141.101.64.0/18",
	"108.162.192.0/18",
	"190.93.240.0/20",
	"188.114.96.0/20",
	"197.234.240.0/22",
	"198.41.128.0/17",
	"162.158.0.0/15",
	"104.16.0.0/13",
	"104.24.0.0/14",
	"172.64.0.0/13",
	"131.0.72.0/22",
	"2400:cb00::/32",
	"2606:4700::/32",
	"2803:f800::/32",
	"2405:b500::/32",
	"2405:8100::/32",
	"2a06:98c0::/29",
	"2c0f:f248::/32",
];

/// Every address there is.
pub(crate) const ANYWHERE: [&str; 2] = ["0.0.0.0/0", "::/0"];

/// Complete offline platform declaration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformConfig {
	/// Resource name prefix.
	pub name: String,
	/// HTTPS console/API origin, without a path.
	pub control_origin: String,
	/// Base DNS domain for wildcard application hosts.
	pub apps_domain: String,
	/// Region used for the platform edge.
	pub default_region: String,
	/// Clusters grouped by operator region slug.
	pub regions: BTreeMap<String, Region>,
	/// Tenant runtime and forbidden egress.
	pub isolation: Isolation,
	/// Shared database settings, consumed by the add-on phase.
	pub postgres: Postgres,
	/// Existing S3-compatible buckets and credential references.
	pub object_storage: ObjectStorage,
	/// Cloudflare origin and custom-domain strategy.
	pub edge: Edge,
	/// Registry deployment strategy.
	pub registry: Registry,
	/// Explicit chart pins and add-on settings for the next slice.
	pub addons: Addons,
	/// SSH/API administrators, never an unrestricted default.
	pub admin_cidrs: Vec<String>,
	/// Where SSH is answered instead, for an administrator whose address
	/// changes: `["0.0.0.0/0"]` is anywhere. Nodes only take keys over SSH.
	/// The cluster's API keeps to `admin_cidrs`.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub ssh_cidrs: Vec<String>,
	/// Optional in-cluster `LeptosKit` Cloud control plane deployment
	/// (`50-control-plane` manifests).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub control_plane: Option<ControlPlaneConfig>,
	/// Optional in-cluster cluster and build worker deployments
	/// (`60-workers` manifests).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub workers: Option<WorkersConfig>,
	/// Kubernetes Secret, in each platform namespace, that pulls the
	/// platform's own images. Leave it out for images anyone can pull.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub image_pull_secret: Option<String>,
	/// Lets a release update the cluster's settings and nodes itself
	/// (`70-updates` manifests).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub updates: Option<UpdatesConfig>,
	/// Optional high-density and multi-cluster scaling overrides.
	#[serde(default, skip_serializing_if = "ScalingConfig::is_default")]
	pub scaling: ScalingConfig,
}

/// `[updates]`: what a release's own identity may start in the cluster.
///
/// It may ask for an update to a release, and nothing else: the job that does
/// the work, and the access it has, are the cluster's own.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdatesConfig {
	/// Kubernetes user that rolls out releases.
	#[serde(default = "default_release_user")]
	pub release_user: String,
}

fn default_release_user() -> String {
	"leptoskit-release".into()
}

/// `[control_plane]`: in-cluster `leptoskit-cloud-control` deployment,
/// dedicated CNPG database, migration job, and Ingress.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlPlaneConfig {
	/// Pinned container image reference (prefer `@sha256:…` digest pin).
	pub image: String,
	/// Control plane Deployment replicas (defaults to 1).
	#[serde(default = "default_one")]
	pub replicas: u16,
	/// Dedicated CNPG Postgres instances for control-plane metadata.
	#[serde(default = "default_one")]
	pub db_instances: u16,
	/// Storage size for the control-plane CNPG cluster (e.g. `20Gi`).
	#[serde(default = "default_control_db_size")]
	pub db_storage_size: String,
	/// Optional Kubernetes Secret name containing control-plane keys
	/// (`LEPTOSKIT_CLOUD_AUTH_KEYS`, `LEPTOSKIT_CLOUD_VAULT_KEYS`, etc.).
	#[serde(default = "default_control_secret")]
	pub secret_name: String,
	/// Optional email address made an operator once per database, at the
	/// first start, and never again after a revoke
	/// (`LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub bootstrap_operator_email: Option<String>,
	/// Secret with the key that writes this database's backups, where the
	/// control plane's own key can't. It names its entries as the object
	/// storage's credentials do.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub backup_secret: Option<String>,
	/// Whether S3 checksum headers are sent
	/// (`LEPTOSKIT_CLOUD_S3_CHECKSUM_HEADERS`).
	#[serde(default = "default_true")]
	pub s3_checksum_headers: bool,
	/// Header set by the edge proxy carrying the single client IP (defaults to
	/// `cf-connecting-ip` behind Cloudflare).
	#[serde(default = "default_client_ip_header")]
	pub client_ip_header: String,
	/// The price catalogue the control plane runs on, as JSON. Defaults to the
	/// shipped catalogue; set it to the operator's own prices. The generated
	/// manifests mount it read-only and hand it to the control plane through
	/// `LEPTOSKIT_CLOUD_PRICE_CATALOGUE`, which it refuses to start without.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub price_catalogue: Option<String>,
}

/// `[workers]`: in-cluster `leptoskit-cloud-worker` Deployments (cluster role
/// and optional rootless `BuildKit` build worker).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkersConfig {
	/// Pinned image reference for the cluster worker
	/// (`leptoskit-cloud-worker`).
	pub cluster_image: String,
	/// Optional pinned image reference for the build worker
	/// (`leptoskit-cloud-builder`). When omitted, no in-cluster build worker
	/// Deployment is emitted.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub build_image: Option<String>,
	/// Persistent cache PVC size for the build worker (e.g. `40Gi`).
	#[serde(default = "default_build_cache_size")]
	pub build_cache_size: String,
	/// Allow scheduling the build worker on shared nodes when no dedicated
	/// `Pool::Build` node exists (useful for single-box launch clusters).
	#[serde(default)]
	pub allow_build_on_shared_node: bool,
	/// Seconds between cluster worker `report_status` scrapes (default 30).
	/// `0` turns them off. Running apps then get a renewed authority of the
	/// shared Postgres server only with their next deployment.
	#[serde(default = "default_status_interval")]
	pub status_interval_seconds: u64,
	/// Optional pinned image reference for the cluster's notifications hub
	/// (`leptoskit-cloud-notifications`). When set, each cluster gets the
	/// `leptoskit-notifications` namespace with `Deployment/hub` and
	/// `Service/hub`, and its cluster worker is told where the hub is.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub notifications_image: Option<String>,
}

const fn default_one() -> u16 {
	1
}

const fn default_true() -> bool {
	true
}

fn default_control_db_size() -> String {
	"20Gi".into()
}

fn default_control_secret() -> String {
	"control-secrets".into()
}

fn default_client_ip_header() -> String {
	"cf-connecting-ip".into()
}

fn default_build_cache_size() -> String {
	"40Gi".into()
}

const fn default_status_interval() -> u64 {
	30
}

/// Region's cluster map.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
	/// Independent Kubernetes clusters.
	pub clusters: BTreeMap<String, Cluster>,
}

/// One IPv4 k3s cluster. IPv6 pod networking is deliberately not implied.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cluster {
	/// Only k3s is supported.
	pub distribution: String,
	/// Exact release supported by this generator.
	#[serde(default = "k3s_version")]
	pub version: String,
	/// Pod network, disjoint from services and node networks.
	pub pod_cidr: String,
	/// `ClusterIP` network.
	pub service_cidr: String,
	/// Optional operator-managed DNS name resolving to reachable servers.
	pub registration_address: Option<String>,
	/// Hetzner private subnet, required when cloud servers exist.
	pub private_cidr: Option<String>,
	/// Hetzner network zone shared by every attached VM.
	pub network_zone: Option<String>,
	/// Node groups; cloud counts expand into stable numbered identities.
	pub nodes: BTreeMap<String, Node>,
}

fn k3s_version() -> String {
	K3S_VERSION.into()
}

/// Control-plane or worker process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
	/// k3s server (embedded etcd for HA).
	Server,
	/// k3s agent.
	Agent,
}

/// Scheduling boundary encoded as labels and taints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pool {
	/// Tenant workloads.
	Tenant,
	/// Platform services.
	Platform,
	/// Untrusted build jobs.
	Build,
	/// Edge ingress.
	Ingress,
}

/// Provider-specific node inputs reject mixed and unknown fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Node {
	/// Ubuntu 24.04 x86-64 VMs created by `OpenTofu`.
	HetznerCloud {
		/// Kubernetes role.
		role: Role,
		/// Scheduling pool.
		pool: Pool,
		/// Hetzner machine size (must support x86-64).
		server_type: String,
		/// Datacenter location in the declared network zone.
		location: String,
		/// Number of identical machines.
		count: u16,
		/// Existing provider SSH key IDs.
		ssh_key_ids: Vec<u64>,
		/// Optional per-group gVisor platform override (defaults to
		/// `isolation.platform`).
		#[serde(default, skip_serializing_if = "Option::is_none")]
		isolation_platform: Option<GvisorPlatform>,
	},
	/// Operator-owned Ubuntu 24.04 x86-64 host; never provisioned.
	Existing {
		/// Kubernetes role.
		role: Role,
		/// Scheduling pool.
		pool: Pool,
		/// Reachable public IPv4 address.
		public_address: std::net::Ipv4Addr,
		/// Existing private IPv4 link; mandatory for multiple servers.
		private_address: Option<std::net::Ipv4Addr>,
		/// Optional per-group gVisor platform override (allows `kvm` on bare
		/// metal while cloud VMs stay on `systrap`).
		#[serde(default, skip_serializing_if = "Option::is_none")]
		isolation_platform: Option<GvisorPlatform>,
	},
}

impl Node {
	/// Kubernetes role.
	pub fn role(&self) -> Role {
		match self {
			Self::HetznerCloud { role, .. } | Self::Existing { role, .. } => *role,
		}
	}

	/// Scheduling pool.
	pub fn pool(&self) -> Pool {
		match self {
			Self::HetznerCloud { pool, .. } | Self::Existing { pool, .. } => *pool,
		}
	}

	/// Number of machines represented by the group.
	pub fn count(&self) -> u16 {
		match self {
			Self::HetznerCloud { count, .. } => *count,
			Self::Existing { .. } => 1,
		}
	}

	/// Whether `OpenTofu` owns this node.
	pub fn cloud(&self) -> bool {
		matches!(self, Self::HetznerCloud { .. })
	}

	/// Effective gVisor platform for this node group.
	pub fn isolation_platform(&self, default: GvisorPlatform) -> GvisorPlatform {
		match self {
			Self::HetznerCloud {
				isolation_platform, ..
			}
			| Self::Existing {
				isolation_platform, ..
			} => isolation_platform.unwrap_or(default),
		}
	}
}

/// gVisor execution platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GvisorPlatform {
	/// Works without nested virtualization.
	Systrap,
	/// Requires operator-provided /dev/kvm.
	Kvm,
}

/// Runtime policy and artifact integrity.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Isolation {
	/// `RuntimeClass` name; currently gvisor only.
	#[serde(default = "runtime_class")]
	pub runtime_class: String,
	/// Kernel isolation backend.
	pub platform: GvisorPlatform,
	/// Immutable gVisor point release (YYYYMMDD.N).
	#[serde(default = "gvisor_release")]
	pub release: String,
	/// Verified official tarball SHA-512 for the supported point release.
	#[serde(default = "gvisor_sha512")]
	pub sha512: String,
	/// Destinations forbidden to tenants by the later add-on policy.
	pub denied_egress_cidrs: Vec<String>,
}

fn runtime_class() -> String {
	"gvisor".into()
}

fn gvisor_release() -> String {
	GVISOR_RELEASE.into()
}
fn gvisor_sha512() -> String {
	GVISOR_SHA512.into()
}

const fn default_max_connections() -> u32 {
	300
}

const fn default_pooler_instances() -> u16 {
	2
}

const fn default_pooler_max_client_conn() -> u32 {
	2000
}

const fn default_pooler_default_pool_size() -> u32 {
	25
}

const fn default_pooler_max_db_connections() -> u32 {
	50
}

const fn default_shared_storage_limit_mib() -> u64 {
	1024
}

const fn default_shards() -> u16 {
	1
}

/// `PgBouncer` pooling mode for shared `CloudNativePG` poolers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PoolMode {
	/// Release backend connections after each transaction (recommended for
	/// multi-tenant pools).
	#[default]
	Transaction,
	/// Pin a backend connection for the duration of a client session.
	Session,
}

impl PoolMode {
	/// `CloudNativePG` `Pooler.spec.pgbouncer.poolMode` string representation.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Transaction => "transaction",
			Self::Session => "session",
		}
	}
}

/// `CloudNativePG` `PgBouncer` pooler settings for the shared Postgres cluster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostgresPooler {
	/// Emit a `CloudNativePG` `Pooler` (`<cluster>-pooler-rw`) in front of each
	/// shared cluster.
	#[serde(default = "default_true")]
	pub enabled: bool,
	/// Number of `PgBouncer` pods per pooler (validated `>= 1`).
	#[serde(default = "default_pooler_instances")]
	pub instances: u16,
	/// `PgBouncer` pooling mode (`transaction` or `session`).
	#[serde(default)]
	pub pool_mode: PoolMode,
	/// Maximum total client connections accepted by `PgBouncer` (validated `>=
	/// 50`).
	#[serde(default = "default_pooler_max_client_conn")]
	pub max_client_conn: u32,
	/// Default backend server connections per `(user, database)` pair
	/// (validated `>= 1`).
	#[serde(default = "default_pooler_default_pool_size")]
	pub default_pool_size: u32,
	/// Hard cap on backend connections per database (validated `>= 1`).
	#[serde(default = "default_pooler_max_db_connections")]
	pub max_db_connections: u32,
}

impl Default for PostgresPooler {
	fn default() -> Self {
		Self {
			enabled: true,
			instances: default_pooler_instances(),
			pool_mode: PoolMode::Transaction,
			max_client_conn: default_pooler_max_client_conn(),
			default_pool_size: default_pooler_default_pool_size(),
			max_db_connections: default_pooler_max_db_connections(),
		}
	}
}

/// `CloudNativePG` shared database inputs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Postgres {
	/// Replica count.
	pub instances: u16,
	/// The image every shared cluster runs, such as
	/// `ghcr.io/cloudnative-pg/postgis:18.7-3.7.0-system-trixie` for a server
	/// with `PostGIS`. Its tag must start with the major version the cluster
	/// runs already. Without it, `CloudNativePG` chooses its own default when
	/// a cluster is made. Changing it on a running cluster restarts Postgres.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub image: Option<String>,
	/// Per-instance PVC size, e.g. 100Gi.
	pub storage_size: String,
	/// Existing `StorageClass`.
	pub storage_class: String,
	/// Existing WAL archive bucket.
	pub wal_bucket: String,
	/// WAL retention days.
	pub retention_days: u16,
	/// Shared Postgres `max_connections` (defaults to 300 so multiple tenant
	/// roles with `CONNECTION LIMIT 20` do not exhaust Postgres' default 100).
	#[serde(default = "default_max_connections")]
	pub max_connections: u32,
	/// `CloudNativePG` `PgBouncer` pooler settings.
	#[serde(default)]
	pub pooler: PostgresPooler,
	/// Per-tenant shared database disk quota in MiB (defaults to 1024 MiB =
	/// 1 GiB; `0` disables enforcement).
	#[serde(default = "default_shared_storage_limit_mib")]
	pub tenant_storage_limit_mib: u64,
	/// Number of shared `CloudNativePG` clusters to emit (`1..=64`; defaults to
	/// `1`). Additional shards are named `shared-2`, …, `shared-N` with
	/// matching `ScheduledBackup` and `Pooler` manifests.
	#[serde(default = "default_shards")]
	pub shards: u16,
}

/// A reference to credentials; secret material is never accepted.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum CredentialRef {
	/// Resolve at application time from the operator environment.
	Environment {
		/// Access key variable name.
		access_key: String,
		/// Secret key variable name.
		secret_key: String,
	},
	/// Existing Kubernetes secret in the consumer namespace.
	KubernetesSecret {
		/// Secret name.
		name: String,
		/// Access key data key.
		access_key: String,
		/// Secret key data key.
		secret_key: String,
	},
}

/// Optional separate S3 endpoint for cold database WAL archives and base
/// backups (for example, Backblaze B2 while hot buckets stay on Cloudflare R2).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColdObjectStorage {
	/// HTTPS S3 endpoint for backups and WAL archives.
	pub endpoint: String,
	/// S3 signing region for backups and WAL archives.
	pub region: String,
	/// Environment or Kubernetes secret reference for backups and WAL archives.
	pub credentials: CredentialRef,
}

/// Existing buckets; generation creates no object-store credentials.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectStorage {
	/// HTTPS S3 endpoint.
	pub endpoint: String,
	/// S3 signing region.
	pub region: String,
	/// Source archive bucket.
	pub sources: String,
	/// Build log bucket.
	pub build_logs: String,
	/// Web assets bucket.
	pub web_assets: String,
	/// OTA bundle bucket.
	pub bundles: String,
	/// Database backup bucket.
	pub backups: String,
	/// Registry blob bucket.
	pub registry: String,
	/// Environment or Kubernetes secret reference.
	pub credentials: CredentialRef,
	/// Optional public HTTPS CDN origin serving offloaded static web assets
	/// from `web_assets` (for example a Cloudflare R2 custom domain such as
	/// `https://assets.example.com`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub web_assets_public_url: Option<String>,
	/// Optional separate cold storage target (endpoint, region, credentials)
	/// for `backups` and Postgres WAL archives.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cold: Option<ColdObjectStorage>,
}

impl ObjectStorage {
	/// Endpoint, region, and credential reference used for database backups
	/// and WAL archives (`cold` when configured, otherwise the primary store).
	#[must_use]
	pub fn backups_store(&self) -> (&str, &str, &CredentialRef) {
		if let Some(cold) = &self.cold {
			(&cold.endpoint, &cold.region, &cold.credentials)
		} else {
			(&self.endpoint, &self.region, &self.credentials)
		}
	}
}

/// Public origin strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EdgeMode {
	/// Outbound cloudflared connector, no inbound application ports.
	Tunnel,
	/// Port 443 admitted only from an explicit official range snapshot.
	Https,
}

/// Certificate ownership for customer domains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CustomDomains {
	/// Cloudflare for `SaaS`.
	CloudflareSaas,
	/// cert-manager certificates.
	CertManager,
}

/// Edge account, placement and transport.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
	/// Cloudflare account identifier (not a credential).
	pub account_id: String,
	/// Cloudflare zone identifier.
	pub zone_id: String,
	/// Edge transport.
	pub mode: EdgeMode,
	/// Cluster in `default_region` owning public ingress.
	pub cluster: String,
	/// Customer certificate strategy.
	pub custom_domains: CustomDomains,
	/// Operator-supplied official Cloudflare IPv4 and IPv6 snapshot for HTTPS.
	#[serde(default)]
	pub cloudflare_cidrs: Vec<String>,
	/// When `true`, emit Traefik, `cert-manager` certificates, and Cloudflare
	/// tunnel/DNS resources on every cluster rather than only the primary
	/// edge cluster.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub multi_cluster: bool,
}

/// Container / VM sandboxing profile for in-cluster build workers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuildSandboxProfile {
	/// Default rootless `BuildKit` pod (`seccompProfile: Unconfined` for
	/// unprivileged user-namespace creation).
	#[default]
	RootlessBuildkit,
	/// Hardened container pod (`seccompProfile: RuntimeDefault`,
	/// `allowPrivilegeEscalation: false`, all Linux capabilities dropped).
	HardenedContainer,
	/// External microVM runner (such as `Firecracker`, `Kata`, or a `bwrap`
	/// wrapper invoked via `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`).
	///
	/// Not delivered: nothing ships a microVM runner in the build-worker
	/// image, so selecting it fails validation rather than generating build
	/// workers that run tenant builds unsandboxed.
	#[serde(rename = "external-microvm")]
	ExternalMicroVm,
}

impl BuildSandboxProfile {
	#[expect(
		clippy::trivially_copy_pass_by_ref,
		reason = "serde skip_serializing_if passes field values by reference"
	)]
	const fn is_default(&self) -> bool {
		matches!(self, Self::RootlessBuildkit)
	}
}

/// Optional `[scaling]` overrides for high-density and multi-cluster
/// deployments. Every field defaults to the baseline launch/growth behavior
/// so omitting `[scaling]` leaves generated manifests unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScalingConfig {
	/// Gate new signups behind operator invitations
	/// (`LEPTOSKIT_CLOUD_INVITE_ONLY=true`).
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub invite_only: bool,
	/// The plan every new personal organisation is granted as its trial
	/// (`LEPTOSKIT_CLOUD_TRIAL_PLAN`), such as `pro`: one in the price
	/// catalogue, or the control plane refuses to start. Set with
	/// `trial_days`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub trial_plan: Option<String>,
	/// How many days the trial runs (`LEPTOSKIT_CLOUD_TRIAL_DAYS`,
	/// `1..=3650`). Set with `trial_plan`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub trial_days: Option<u32>,
	/// Control-plane database pool connection ceiling
	/// (`LEPTOSKIT_CLOUD_DB_MAX_CONNECTIONS`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub control_plane_db_max_connections: Option<u32>,
	/// Override Traefik `Deployment` replica count (ignored when
	/// `traefik_daemonset` is `true` or `edge.mode == EdgeMode::Https`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub traefik_replicas: Option<u16>,
	/// Deploy Traefik as a `DaemonSet` across ingress/platform nodes even in
	/// tunnel mode.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub traefik_daemonset: bool,
	/// Override `cloudflared` tunnel connector replicas (baseline: 2).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cloudflared_replicas: Option<u16>,
	/// Override `cloudflared` memory limit in MiB (baseline: 256, min: 64).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cloudflared_memory_mib: Option<u32>,
	/// Override `cloudflared` CPU limit in millicores (baseline: 500, min: 50).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cloudflared_cpu_millis: Option<u32>,
	/// Minimum replicas for the KEDA HTTP add-on interceptor.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub keda_interceptor_replicas: Option<u16>,
	/// Maximum replicas for the KEDA HTTP add-on interceptor.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub keda_interceptor_max_replicas: Option<u16>,
	/// Override cluster-worker replica count (baseline: 1; values `> 1` emit a
	/// `StatefulSet` with per-replica state volumes).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cluster_worker_replicas: Option<u16>,
	/// Override cluster-worker concurrent reconcile jobs
	/// (`LEPTOSKIT_CLOUD_WORKER_CONCURRENCY`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cluster_worker_concurrency: Option<u32>,
	/// Override build-worker replica count (baseline: 1; values `> 1` emit a
	/// `StatefulSet` with per-replica state and cache volumes).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub build_worker_replicas: Option<u16>,
	/// Sandboxing profile for in-cluster build workers.
	#[serde(default, skip_serializing_if = "BuildSandboxProfile::is_default")]
	pub build_sandbox_profile: BuildSandboxProfile,
	/// Number of notifications hub shards (`1..=64`; `None` or `Some(1)` emits
	/// the baseline `Deployment/hub`, while `> 1` emits a sharded
	/// `StatefulSet/hub` with a headless `Service`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub notifications_shards: Option<u16>,
	/// Days of inactivity after which sleeping environments are eligible for
	/// archival hibernation (`LEPTOSKIT_CLOUD_HIBERNATION_AFTER_DAYS`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub hibernation_after_days: Option<u32>,
	/// Emit high-connection kernel `sysctl` tuning
	/// (`/etc/sysctl.d/99-leptoskit-scale.conf`) in node bootstrap scripts.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub sysctl_tuning: bool,
}

impl ScalingConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}

	fn validate(&self) -> Result<(), PlatformError> {
		require(
			self.trial_plan.is_some() == self.trial_days.is_some(),
			"scaling.trial_plan and scaling.trial_days are set together",
		)?;
		// `external-microvm` promises a sandbox boundary nothing delivers: no
		// runner ships with the build-worker image, so the generated pod would
		// run tenant builds unsandboxed while the operator believes a microVM
		// is in force. Refuse loudly instead of generating that pod.
		require(
			self.build_sandbox_profile != BuildSandboxProfile::ExternalMicroVm,
			"scaling.build_sandbox_profile `external-microvm` is not delivered: no microVM \
			 sandbox runner ships with the build-worker image, so tenant builds would run \
			 unsandboxed; use `hardened-container` (its pod hardening is delivered) or provide \
			 the runner yourself with a manifest overlay that sets \
			 LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER or --build-sandbox",
		)?;
		if let Some(plan) = &self.trial_plan {
			require(
				!plan.trim().is_empty(),
				"scaling.trial_plan must name a plan",
			)?;
		}
		if let Some(days) = self.trial_days {
			require(
				(1..=3_650).contains(&days),
				"scaling.trial_days must be between 1 and 3650",
			)?;
		}
		if let Some(conns) = self.control_plane_db_max_connections {
			require(
				conns >= 1,
				"scaling.control_plane_db_max_connections must be at least 1",
			)?;
		}
		if let Some(replicas) = self.traefik_replicas {
			require(replicas >= 1, "scaling.traefik_replicas must be at least 1")?;
		}
		if let Some(replicas) = self.cloudflared_replicas {
			require(
				replicas >= 1,
				"scaling.cloudflared_replicas must be at least 1",
			)?;
		}
		if let Some(mem) = self.cloudflared_memory_mib {
			require(
				mem >= 64,
				"scaling.cloudflared_memory_mib must be at least 64 MiB",
			)?;
		}
		if let Some(cpu) = self.cloudflared_cpu_millis {
			require(
				cpu >= 50,
				"scaling.cloudflared_cpu_millis must be at least 50m",
			)?;
		}
		if let Some(min) = self.keda_interceptor_replicas {
			require(
				min >= 1,
				"scaling.keda_interceptor_replicas must be at least 1",
			)?;
		}
		if let Some(max) = self.keda_interceptor_max_replicas {
			require(
				max >= 1,
				"scaling.keda_interceptor_max_replicas must be at least 1",
			)?;
			if let Some(min) = self.keda_interceptor_replicas {
				require(
					max >= min,
					"scaling.keda_interceptor_max_replicas must be >= keda_interceptor_replicas",
				)?;
			}
		}
		if let Some(replicas) = self.cluster_worker_replicas {
			require(
				replicas >= 1,
				"scaling.cluster_worker_replicas must be at least 1",
			)?;
		}
		if let Some(concurrency) = self.cluster_worker_concurrency {
			require(
				concurrency >= 1,
				"scaling.cluster_worker_concurrency must be at least 1",
			)?;
		}
		if let Some(replicas) = self.build_worker_replicas {
			require(
				replicas >= 1,
				"scaling.build_worker_replicas must be at least 1",
			)?;
		}
		if let Some(shards) = self.notifications_shards {
			require(
				(1..=64).contains(&shards),
				"scaling.notifications_shards must be between 1 and 64",
			)?;
		}
		if let Some(days) = self.hibernation_after_days {
			require(
				days >= 1,
				"scaling.hibernation_after_days must be at least 1",
			)?;
		}
		Ok(())
	}
}

/// Hard ceiling on nodes per cluster (matching a `/16` private subnet minus
/// 16 reserved gateway/network/broadcast addresses).
pub const MAX_CLUSTER_NODES: u32 = 65_520;

/// Maximum deterministic node addresses that fit in an IPv4 private subnet
/// with `prefix` length (reserving the first 10 and last 6 addresses: `/24` ->
/// 240, `/20` -> 4080, `/16` -> 65520).
#[must_use]
pub fn max_private_nodes(prefix: u8) -> u32 {
	if prefix >= 32 {
		return 0;
	}
	let host_bits = u32::from(32 - prefix);
	let total = 1_u32.checked_shl(host_bits).unwrap_or(u32::MAX);
	total.saturating_sub(16).min(MAX_CLUSTER_NODES)
}

/// Where the images of tenants' apps are kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Registry {
	/// The control plane, in `object_storage.sources`: no registry runs, and
	/// every project can only push and pull its own images.
	Cloud {},
	/// The same, with a Zot backed by `object_storage.registry` beside it for
	/// the images builds pushed there before the control plane kept them. New
	/// builds don't use it.
	Zot {
		/// Existing authentication secret.
		auth_secret: String,
		/// Expose Zot externally at `registry.<apps_domain>` through Ingress.
		/// Defaults to `false` so pulls/pushes use the cluster-local Service
		/// and avoid Cloudflare's 100 MiB upload limit and hairpin loops.
		#[serde(default)]
		expose_ingress: bool,
		/// Leave the Zot that runs as it is, because its logins or its rules
		/// were changed by hand: its chart isn't applied, and what is around
		/// it is.
		#[serde(default)]
		frozen: bool,
	},
	/// Operator-managed registry.
	External {
		/// Registry DNS hostname.
		host: String,
		/// Kubernetes image pull secret.
		pull_secret: String,
	},
}

/// Chart versions and add-on settings.
///
/// Leave a version out to follow the ones each release is tested with, which
/// is what lets a release update them.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Addons {
	/// `CloudNativePG` operator chart.
	#[serde(default = "cloudnative_pg_chart")]
	pub cloudnative_pg: String,
	/// KEDA chart.
	#[serde(default = "keda_chart")]
	pub keda: String,
	/// KEDA HTTP add-on chart.
	#[serde(default = "keda_http_chart")]
	pub keda_http: String,
	/// cert-manager chart.
	#[serde(default = "cert_manager_chart")]
	pub cert_manager: String,
	/// Traefik chart (bundled ingress is disabled).
	#[serde(default = "traefik_chart")]
	pub traefik: String,
	/// Zot chart.
	#[serde(default = "zot_chart")]
	pub zot: String,
	/// ACME account contact supplied by the operator.
	pub acme_email: String,
	/// Existing Cloudflare DNS API secret, which the origin's certificates are
	/// issued with. Leave it out behind a tunnel that ends TLS at the edge:
	/// nothing asks the origin for a certificate then, and none is made.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cloudflare_api_secret: Option<String>,
}

fn cloudnative_pg_chart() -> String {
	CLOUDNATIVE_PG_CHART.into()
}

fn keda_chart() -> String {
	KEDA_CHART.into()
}

fn keda_http_chart() -> String {
	KEDA_HTTP_CHART.into()
}

fn cert_manager_chart() -> String {
	CERT_MANAGER_CHART.into()
}

fn traefik_chart() -> String {
	TRAEFIK_CHART.into()
}

fn zot_chart() -> String {
	ZOT_CHART.into()
}

pub(crate) fn require(ok: bool, message: &str) -> Result<(), PlatformError> {
	if !ok {
		return Err(PlatformError::Invalid(message.into()));
	}
	Ok(())
}

pub(crate) fn slug(value: &str) -> bool {
	!value.is_empty()
		&& value.len() <= 32
		&& value
			.bytes()
			.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
		&& !value.starts_with('-')
		&& !value.ends_with('-')
}

pub(crate) fn cidr(value: &str) -> Result<(IpAddr, u8), PlatformError> {
	let invalid = || PlatformError::Invalid("expected a canonical CIDR".into());
	let (address, prefix) = value.split_once('/').ok_or_else(invalid)?;
	let address: IpAddr = address.parse().map_err(|_| invalid())?;
	let prefix: u8 = prefix.parse().map_err(|_| invalid())?;
	let (bits, raw) = match address {
		IpAddr::V4(a) => (32, u128::from(u32::from(a))),
		IpAddr::V6(a) => (128, u128::from(a)),
	};
	require(
		prefix > 0 && prefix <= bits,
		"CIDR must have a restricted prefix",
	)?;
	let host_mask = (1_u128 << (bits - prefix)) - 1;
	require(raw & host_mask == 0, "CIDR must be canonical")?;
	Ok((address, prefix))
}

fn https(value: &str) -> bool {
	url::Url::parse(value).is_ok_and(|u| {
		u.scheme() == "https"
			&& u.host_str().is_some()
			&& u.username().is_empty()
			&& u.password().is_none()
			&& u.query().is_none()
			&& u.fragment().is_none()
			&& u.path() == "/"
	})
}

fn hostname(value: &str) -> bool {
	value.contains('.') && value.split('.').all(slug)
}

/// `CloudNativePG` reads the major version from the tag, so a digest needs one
/// beside it. One on its own reads like an image named `sha256`.
fn postgres_image(value: &str) -> bool {
	let (name, digest) = value
		.split_once('@')
		.map_or((value, None), |(name, digest)| (name, Some(digest)));

	digest.is_none_or(sha256_digest)
		&& !name.contains(char::is_whitespace)
		&& name.rsplit_once(':').is_some_and(|(repository, tag)| {
			!repository.is_empty()
				&& repository != "sha256"
				&& tag.starts_with(|first: char| first.is_ascii_digit())
				&& !tag.contains('/')
		})
}

/// Whether `value` is a whole `sha256:…` digest, as a registry writes it.
fn sha256_digest(value: &str) -> bool {
	value.strip_prefix("sha256:").is_some_and(|hex| {
		hex.len() == 64
			&& hex
				.bytes()
				.all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
	})
}

/// The digests (`sha256:…`) of the images a release is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseImages {
	/// `leptoskit-cloud-control`.
	pub control: String,
	/// `leptoskit-cloud-worker`.
	pub worker: String,
	/// `leptoskit-cloud-builder`.
	pub builder: String,
	/// `leptoskit-cloud-notifications`.
	pub notifications: String,
}

/// `image` at `digest`, in the repository it already names.
pub(crate) fn at_digest(image: &str, digest: &str) -> String {
	let named = image.split('@').next().unwrap_or(image);
	let name = named.rfind('/').map_or(0, |slash| slash + 1);
	let repository = named
		.get(name..)
		.and_then(|last| last.find(':'))
		.and_then(|colon| named.get(..name + colon))
		.unwrap_or(named);

	format!("{repository}@{digest}")
}

impl PlatformConfig {
	/// Parse and validate without retaining TOML error text that may contain
	/// secrets.
	pub fn parse(input: &str) -> Result<Self, PlatformError> {
		let config: Self = toml::from_str(input).map_err(|_| PlatformError::Toml)?;
		config.validate()?;
		Ok(config)
	}

	/// Parses the declaration a cluster keeps, and moves it to this release:
	/// its images, and the k3s and gVisor builds this binary installs, which
	/// are checksums in its code. A cluster whose declaration was written for
	/// an earlier release is brought along instead of refused.
	///
	/// # Errors
	///
	/// [`PlatformError`] for a declaration this release doesn't understand.
	pub fn for_release(input: &str, images: &ReleaseImages) -> Result<Self, PlatformError> {
		let mut config: Self = toml::from_str(input).map_err(|_| PlatformError::Toml)?;
		config.isolation.release = gvisor_release();
		config.isolation.sha512 = gvisor_sha512();

		for cluster in config
			.regions
			.values_mut()
			.flat_map(|region| region.clusters.values_mut())
		{
			cluster.version = k3s_version();
		}

		if let Some(control) = &mut config.control_plane {
			control.image = at_digest(&control.image, &images.control);
		}

		if let Some(workers) = &mut config.workers {
			workers.cluster_image = at_digest(&workers.cluster_image, &images.worker);

			if let Some(image) = &mut workers.build_image {
				*image = at_digest(image, &images.builder);
			}

			if let Some(image) = &mut workers.notifications_image {
				*image = at_digest(image, &images.notifications);
			}
		}

		config.validate()?;
		Ok(config)
	}

	/// Where nodes answer SSH.
	pub(crate) fn ssh_sources(&self) -> &[String] {
		if self.ssh_cidrs.is_empty() {
			&self.admin_cidrs
		} else {
			&self.ssh_cidrs
		}
	}

	/// Enforce supported topology, safe rendering and explicit operational
	/// inputs.
	pub fn validate(&self) -> Result<(), PlatformError> {
		// A release and digest move together: accepting an overridden release
		// with the default checksum would produce a document that cannot boot.
		require(
			self.isolation.release == GVISOR_RELEASE
				&& self.isolation.sha512.eq_ignore_ascii_case(GVISOR_SHA512),
			"gVisor release and checksum must match the supported verified artifact",
		)?;
		require(
			[&self.admin_cidrs[..], self.ssh_sources()]
				.iter()
				.all(|cidrs| cidrs.iter().any(|cidr| !cidr.contains(':'))),
			"IPv4-only node addressing requires at least one IPv4 admin and SSH CIDR",
		)?;
		require(
			self.addons.cloudflare_api_secret.is_some()
				|| (self.edge.mode == EdgeMode::Tunnel
					&& self.edge.custom_domains == CustomDomains::CloudflareSaas
					&& !matches!(
						self.registry,
						Registry::Zot {
							expose_ingress: true,
							..
						}
					)),
			"addons.cloudflare_api_secret may only be left out where nothing uses a certificate of \
			 the origin's: behind a tunnel, with Cloudflare's custom domains and no public registry",
		)?;
		validate_strings(&serde_json::to_value(self)?)?;
		require(
			[&self.edge.account_id, &self.edge.zone_id]
				.iter()
				.all(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())),
			"Cloudflare account and zone IDs must be 32 hex digits",
		)?;
		for pin in [
			&self.addons.cloudnative_pg,
			&self.addons.keda,
			&self.addons.keda_http,
			&self.addons.cert_manager,
			&self.addons.traefik,
			&self.addons.zot,
		] {
			let parts: Vec<_> = pin.trim_start_matches('v').split('.').collect();
			require(
				parts.len() == 3
					&& parts
						.iter()
						.all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())),
				"add-on charts require exact release versions",
			)?;
		}
		require(
			self.postgres
				.storage_size
				.strip_suffix("Gi")
				.is_some_and(|s| s.parse::<u32>().is_ok_and(|n| n > 0))
				&& slug(&self.postgres.storage_class),
			"postgres requires a positive Gi storage size and StorageClass slug",
		)?;
		for bucket in [
			&self.object_storage.sources,
			&self.object_storage.build_logs,
			&self.object_storage.web_assets,
			&self.object_storage.bundles,
			&self.object_storage.backups,
			&self.object_storage.registry,
		] {
			require(slug(bucket), "object storage bucket names must be slugs")?;
		}
		validate_credentials(&self.object_storage.credentials)?;
		if let Some(public_url) = &self.object_storage.web_assets_public_url {
			require(
				https(public_url),
				"object_storage.web_assets_public_url must be an HTTPS origin without credentials \
				 or path",
			)?;
		}
		if let Some(cold) = &self.object_storage.cold {
			require(
				https(&cold.endpoint),
				"cold object storage requires an HTTPS origin",
			)?;
			validate_credentials(&cold.credentials)?;
		}
		require(slug(&self.name), "name must be a lowercase slug")?;
		require(
			https(&self.control_origin),
			"control_origin must be an HTTPS origin without credentials or path",
		)?;
		require(
			hostname(&self.apps_domain),
			"apps_domain must be a DNS name",
		)?;
		require(
			!self.admin_cidrs.is_empty(),
			"admin_cidrs must not be empty",
		)?;
		for value in self.admin_cidrs.iter().chain(&self.edge.cloudflare_cidrs) {
			cidr(value)?;
		}
		for value in &self.ssh_cidrs {
			if !ANYWHERE.contains(&value.as_str()) {
				cidr(value)?;
			}
		}
		self.validate_isolation()?;
		require(
			https(&self.object_storage.endpoint),
			"object storage requires an HTTPS origin",
		)?;
		self.validate_postgres()?;
		require(
			self.regions
				.get(&self.default_region)
				.is_some_and(|r| r.clusters.contains_key(&self.edge.cluster)),
			"edge cluster must exist in default_region",
		)?;
		if self.edge.mode == EdgeMode::Https {
			let provided: BTreeSet<_> = self
				.edge
				.cloudflare_cidrs
				.iter()
				.map(String::as_str)
				.collect();
			require(
				provided == CLOUDFLARE_CIDRS.iter().copied().collect(),
				"HTTPS Cloudflare ranges must match the pinned official snapshot",
			)?;
			require(
				self.edge.cloudflare_cidrs.iter().any(|s| s.contains(':'))
					&& self.edge.cloudflare_cidrs.iter().any(|s| !s.contains(':')),
				"HTTPS requires an official dual-stack Cloudflare range snapshot",
			)?;
		}
		for (region, config) in &self.regions {
			require(
				slug(region) && !config.clusters.is_empty(),
				"regions require slug names and clusters",
			)?;
			for (name, cluster) in &config.clusters {
				require(
					self.name.len() + region.len() + name.len() + 2 <= 53,
					"combined platform, region and cluster names must fit provider resource \
					 labels (53 characters)",
				)?;
				require(slug(name), "cluster name must be a slug")?;
				cluster.validate(self.isolation.platform)?;
			}
		}
		self.scaling.validate()?;
		self.validate_workloads()?;
		self.validate_updates()
	}

	fn validate_updates(&self) -> Result<(), PlatformError> {
		if let Some(secret) = &self.image_pull_secret {
			require(
				slug(secret),
				"image_pull_secret must be a valid Kubernetes secret slug",
			)?;
		}

		if let Some(updates) = &self.updates {
			require(
				self.workers.is_some() && self.control_plane.is_some(),
				"updates needs [control_plane] and [workers]: the cluster worker's image does the \
				 work",
			)?;
			// The name goes into an admission rule and a role binding.
			require(
				slug(&updates.release_user),
				"updates.release_user must be a lowercase slug",
			)?;
		}

		Ok(())
	}

	fn validate_workloads(&self) -> Result<(), PlatformError> {
		if let Some(cp) = &self.control_plane {
			require(
				!cp.image.trim().is_empty() && !cp.image.ends_with(":latest"),
				"control_plane.image must be a pinned image reference (not :latest)",
			)?;
			require(
				cp.replicas > 0 && cp.db_instances > 0,
				"control_plane replicas and db_instances must be positive",
			)?;
			require(
				slug(&cp.secret_name),
				"control_plane.secret_name must be a valid Kubernetes secret slug",
			)?;
			require(
				cp.backup_secret.as_deref().is_none_or(slug),
				"control_plane.backup_secret must be a valid Kubernetes secret slug",
			)?;
			require(
				!cp.client_ip_header.eq_ignore_ascii_case("x-forwarded-for")
					&& !cp.client_ip_header.eq_ignore_ascii_case("forwarded"),
				"control_plane.client_ip_header must name a single-IP proxy header, never \
				 x-forwarded-for or forwarded",
			)?;
			if let Some(catalogue) = &cp.price_catalogue {
				require(
					catalogue.len() <= MAX_PRICE_CATALOGUE_BYTES,
					"control_plane.price_catalogue must fit a Kubernetes ConfigMap value \
					 (1 MiB)",
				)?;
				let catalogue: serde_json::Value =
					serde_json::from_str(catalogue).map_err(|_| {
						PlatformError::Invalid(
							"control_plane.price_catalogue must be price catalogue JSON".into(),
						)
					})?;
				require(
					catalogue["currency"].is_string(),
					"control_plane.price_catalogue must name a currency",
				)?;
				require(
					catalogue["plans"]
						.as_array()
						.is_some_and(|plans| plans.iter().all(|plan| plan["id"].is_string())),
					"control_plane.price_catalogue must offer plans, each with an id",
				)?;
			}
		}
		if let Some(workers) = &self.workers {
			require(
				!workers.cluster_image.trim().is_empty()
					&& !workers.cluster_image.ends_with(":latest"),
				"workers.cluster_image must be a pinned image reference (not :latest)",
			)?;
			if let Some(build_image) = &workers.build_image {
				require(
					!build_image.trim().is_empty() && !build_image.ends_with(":latest"),
					"workers.build_image must be a pinned image reference (not :latest)",
				)?;
			}
			if let Some(notifications_image) = &workers.notifications_image {
				require(
					!notifications_image.trim().is_empty()
						&& !notifications_image.ends_with(":latest"),
					"workers.notifications_image must be a pinned image reference (not :latest)",
				)?;
			}
		}
		Ok(())
	}

	fn validate_postgres(&self) -> Result<(), PlatformError> {
		require(
			self.postgres.instances > 0
				&& self.postgres.retention_days > 0
				&& self.postgres.max_connections >= 100,
			"postgres instances, retention, and max_connections (>= 100) must be positive",
		)?;
		if let Some(image) = &self.postgres.image {
			require(
				postgres_image(image),
				"postgres.image must be an image reference whose tag starts with the Postgres \
				 version, such as ghcr.io/cloudnative-pg/postgis:18.7-3.7.0-system-trixie, with \
				 a whole sha256 digest if it has one",
			)?;
		}
		require(
			(1..=64).contains(&self.postgres.shards),
			"postgres shards must be between 1 and 64",
		)?;
		require(
			self.postgres.pooler.instances >= 1
				&& self.postgres.pooler.max_client_conn >= 50
				&& self.postgres.pooler.default_pool_size >= 1
				&& self.postgres.pooler.max_db_connections >= 1,
			"postgres pooler requires instances >= 1, max_client_conn >= 50, default_pool_size >= \
			 1, and max_db_connections >= 1",
		)?;
		require(
			self.postgres.wal_bucket == self.object_storage.backups,
			"postgres WAL bucket must match the backups bucket",
		)
	}

	fn validate_isolation(&self) -> Result<(), PlatformError> {
		for value in &self.isolation.denied_egress_cidrs {
			let parsed = cidr(value)?;
			require(
				parsed.0.is_ipv4(),
				"isolation.denied_egress_cidrs must be IPv4 CIDRs",
			)?;
		}
		require(
			self.isolation.runtime_class == "gvisor",
			"only the gvisor runtime class is supported",
		)?;
		require(
			self.isolation.sha512.len() == 128
				&& self.isolation.sha512.bytes().all(|b| b.is_ascii_hexdigit()),
			"isolation.sha512 must be the official tarball SHA-512 (128 hex digits)",
		)?;
		let (date, point) =
			self.isolation.release.split_once('.').ok_or_else(|| {
				PlatformError::Invalid("gVisor release must be YYYYMMDD.N".into())
			})?;
		require(
			date.len() == 8
				&& date.bytes().all(|b| b.is_ascii_digit())
				&& !point.is_empty()
				&& point.bytes().all(|b| b.is_ascii_digit()),
			"gVisor release must be YYYYMMDD.N",
		)?;
		Ok(())
	}
}

impl Cluster {
	fn validate(&self, platform: GvisorPlatform) -> Result<(), PlatformError> {
		require(
			self.distribution == "k3s" && self.version == K3S_VERSION,
			"distribution/version must match the pinned k3s release",
		)?;
		let pod = cidr(&self.pod_cidr)?;
		let service = cidr(&self.service_cidr)?;
		require(
			pod.0.is_ipv4() && service.0.is_ipv4() && !overlaps(pod, service),
			"pod/service CIDRs must be disjoint IPv4 networks",
		)?;
		let servers: Vec<_> = self
			.nodes
			.values()
			.filter(|n| n.role() == Role::Server)
			.collect();
		let count: u32 = servers.iter().map(|n| u32::from(n.count())).sum();
		require(
			count == 1 || (count >= 3 && count % 2 == 1),
			"use one server or an odd number of at least three servers; two servers cannot \
			 maintain etcd quorum",
		)?;
		require(
			servers.iter().all(|n| n.cloud() == servers[0].cloud()),
			"k3s embedded etcd is not supported across the multicloud overlay: servers must share \
			 one provider and private network",
		)?;
		if count > 1 {
			require(
				servers.iter().all(|n| {
					!matches!(
						n,
						Node::Existing {
							private_address: None,
							..
						}
					)
				}),
				"k3s embedded etcd is not supported across the multicloud overlay: existing \
				 servers require an operator-built private network and private_address",
			)?;
		}
		let mut max_nodes = MAX_CLUSTER_NODES;
		if servers[0].cloud() {
			let private = cidr(self.private_cidr.as_deref().ok_or_else(|| {
				PlatformError::Invalid("cloud servers require private_cidr".into())
			})?)?;
			require(
				matches!(private.0,IpAddr::V4(ip) if ip.is_private()),
				"private_cidr must be an RFC1918 network",
			)?;
			require(
				private.0.is_ipv4()
					&& private.1 <= 24
					&& !overlaps(private, pod)
					&& !overlaps(private, service),
				"private_cidr must be IPv4 /24 or larger and disjoint from pod/services",
			)?;
			require(
				self.network_zone.as_deref().is_some_and(slug),
				"cloud servers require network_zone",
			)?;
			max_nodes = max_private_nodes(private.1);
		}
		let total: u32 = self.nodes.values().map(|n| u32::from(n.count())).sum();
		require(
			total <= max_nodes,
			"cluster node count exceeds private_cidr deterministic address capacity (use a larger \
			 subnet such as /20 or /16 for more than 240 nodes)",
		)?;
		if let Some(address) = &self.registration_address {
			require(
				hostname(address),
				"registration_address must be an operator-managed DNS name",
			)?;
		}
		let mut addresses = BTreeSet::new();
		for (name, node) in &self.nodes {
			let group_cap = if node.role() == Role::Server {
				100_u32
			} else {
				max_nodes
			};
			require(
				slug(name) && node.count() > 0 && u32::from(node.count()) <= group_cap,
				"node names must be slugs; server group counts must be 1..=100 and agent group \
				 counts must fit within cluster capacity",
			)?;
			match node {
				Node::HetznerCloud {
					server_type,
					location,
					ssh_key_ids,
					..
				} => {
					require(
						node.isolation_platform(platform) != GvisorPlatform::Kvm,
						"gVisor kvm is allowed only on existing nodes: cloud VMs do not guarantee \
						 nested virtualization",
					)?;
					require(
						slug(server_type)
							&& slug(location) && !ssh_key_ids.is_empty()
							&& ssh_key_ids.iter().all(|id| *id > 0),
						"cloud nodes require server_type, location and SSH key IDs",
					)?;
				}
				Node::Existing {
					public_address,
					private_address,
					..
				} => {
					require(
						!public_address.is_unspecified()
							&& !public_address.is_loopback()
							&& !public_address.is_private()
							&& addresses.insert(*public_address),
						"existing public addresses must be unique, public IPv4 addresses",
					)?;
					if let Some(private) = private_address {
						require(
							private.is_private() && addresses.insert(*private),
							"private addresses must be unique RFC1918 addresses",
						)?;
					}
				}
			}
		}
		Ok(())
	}
}

fn overlaps(a: (IpAddr, u8), b: (IpAddr, u8)) -> bool {
	match (a.0, b.0) {
		(IpAddr::V4(a_ip), IpAddr::V4(b_ip)) => {
			u32::from(a_ip) >> (32 - a.1.min(b.1)) == u32::from(b_ip) >> (32 - a.1.min(b.1))
		}
		_ => true,
	}
}

fn validate_strings(value: &serde_json::Value) -> Result<(), PlatformError> {
	match value {
		serde_json::Value::String(s) => require(
			!s.is_empty()
				&& s.len() <= 256
				&& !s.chars().any(char::is_control)
				&& !s.contains("${")
				&& !s.contains("%{"),
			"configuration strings must be nonempty, bounded literals without control \
				 characters or template expressions",
		),
		serde_json::Value::Object(map) => {
			for (key, value) in map {
				// A price catalogue is JSON, not one bounded literal: it is
				// checked for being a catalogue, with its own bound, where
				// `control_plane` is validated.
				if key == "price_catalogue" {
					continue;
				}
				validate_strings(value)?;
			}
			Ok(())
		}
		serde_json::Value::Array(values) => {
			for value in values {
				validate_strings(value)?;
			}
			Ok(())
		}
		_ => Ok(()),
	}
}

fn validate_credentials(reference: &CredentialRef) -> Result<(), PlatformError> {
	match reference {
		CredentialRef::Environment {
			access_key,
			secret_key,
		} => require(
			[access_key, secret_key].iter().all(|s| {
				s.bytes()
					.all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit())
					&& !s.starts_with(|c: char| c.is_ascii_digit())
			}),
			"credentials must name environment variables, never values",
		),
		CredentialRef::KubernetesSecret {
			name,
			access_key,
			secret_key,
		} => require(
			slug(name)
				&& [access_key, secret_key].iter().all(|s| {
					s.bytes()
						.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
				}),
			"credentials must reference a Kubernetes secret and data keys",
		),
	}
}
