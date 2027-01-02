//! The worker protocol: how build and cluster workers pair with the control
//! plane, claim jobs, and report what happened.
//!
//! A worker is the control plane's fourth kind of caller, after people,
//! the CLI, and API tokens. It calls with a worker key,
//! `lkw_<prefix>_<secret>`, which works on these operations and nowhere
//! else; no other credential works here.
//!
//! ```text
//! operator: issue_pairing { role, pool, cluster? } → lkp_… (one use, ten minutes)
//! worker:   pair { code, name, capabilities }      → lkw_… (shown once)
//!           claim { wait_seconds }                 → a job and its lease, or nothing
//!           renew { job }                          → a later expiry, and whether to stop
//!           append_log { job, attempt, seq, lines }
//!           begin_image_upload { job, attempt, blobs }        → where each layer goes
//!           complete_image_upload { job, attempt, manifest }  → the image is stored
//!           finish { job, attempt, outcome }       → accepted; the same outcome again is too
//!           report_status { environment, observed, logs }   (cluster workers)
//! ```
//!
//! # Leases
//!
//! A claim holds its job for [`Assignment::lease_seconds`]. `renew` before
//! it runs out; a lease that runs out is the control plane's to decide:
//!
//! - a build is retried by another worker, at most [`BUILD_ATTEMPTS`] times,
//!   and then fails with `builder_unavailable`: a build's only effect is an
//!   image keyed by its digest, so running it again is safe;
//! - a publish fails: it may have reached a store already, so nothing runs it
//!   again;
//! - a release becomes *unknown*: the cluster may or may not run it, so nothing
//!   retries it or calls it failed. An operator reconciles it, or the worker
//!   that held it sends its saved outcome with `finish`, which is still
//!   accepted.
//!
//! A worker writes a pending marker before it starts a job and the outcome
//! before it calls `finish`; a marker without an outcome means it doesn't
//! know what happened, and it must not run the job again.
//!
//! # Payloads
//!
//! Everything a job needs is in its [`JobInput`], and nothing more: a build
//! gets a download address for one archive that expires with the lease's
//! attempt, never a credential for the store, and a shared-pool build
//! worker holds one organisation's job at a time.

use std::borrow::Cow;
use std::collections::BTreeMap;

use leptoskit_cloud_runtime::EnvironmentRef;
use leptoskit_cloud_runtime::LogLine;
use leptoskit_cloud_runtime::Observed;
use leptoskit_cloud_runtime::ReleaseSpec;
use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use crate::archive::Digest;
use crate::deployments::AppFacts;
use crate::deployments::BuildStep;
use crate::deployments::UploadTicket;

/// What every worker key starts with.
pub const WORKER_KEY_PREFIX: &str = "lkw_";

/// What every pairing code starts with.
pub const PAIRING_CODE_PREFIX: &str = "lkp_";

/// How many lower-case hex characters a worker key's lookup part has.
pub const WORKER_LOOKUP_LEN: usize = 12;

/// How many lower-case hex characters a worker key's secret part has: 32
/// random bytes.
pub const WORKER_SECRET_LEN: usize = 64;

/// How many lower-case hex characters follow `lkp_`: 16 random bytes.
pub const PAIRING_CODE_LEN: usize = 32;

/// How long a pairing code works for, in minutes.
pub const PAIRING_MINUTES: i64 = 10;

/// The most workers one pairing code may pair: a sharded notifications hub
/// pairs one worker per shard, and a cluster runs at most 64 of those.
pub const MAX_PAIRING_USES: u32 = 64;

/// The longest a `claim` waits for a job before answering nothing.
pub const MAX_WAIT_SECONDS: u32 = 20;

/// How many times a build runs before its deployment fails with
/// `builder_unavailable`.
pub const BUILD_ATTEMPTS: u32 = 3;

/// The most capabilities a worker may declare.
pub const MAX_CAPABILITIES: usize = 32;

/// The most lines one `append_log` may carry.
pub const MAX_LOG_LINES: usize = 1_000;

/// The most bytes one `append_log` may carry, across its lines.
pub const MAX_LOG_BYTES: usize = 64 * 1024;

/// The longest line a log keeps, in bytes; longer ones are cut, saying so.
pub const MAX_LOG_LINE_BYTES: usize = 4 * 1024;

/// The most runtime log lines one `report_status` may carry.
pub const MAX_STATUS_LOG_LINES: usize = 500;

/// The most environment reports one `report_status_batch` call may carry.
pub const MAX_STATUS_BATCH: usize = 100;

/// Hard ceiling on jobs one cluster worker may hold concurrently.
pub const MAX_CLUSTER_WORKER_CONCURRENCY: u32 = 256;

/// The most chunks one job's log may have, over all its attempts: each is
/// an index row and an object in the store, whatever its bytes.
pub const MAX_BUILD_LOG_CHUNKS: u64 = 4_096;

/// A value from `leptoskit_cloud_runtime` on the wire, unchanged: the
/// runtime's types are plain serde data without schemas, and this describes
/// them to generated clients by name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RuntimeValue<T>(pub T);

/// A runtime type [`RuntimeValue`] can carry, with how the schema names it.
pub trait RuntimeSchema {
	/// The schema's name.
	const NAME: &'static str;
	/// What the value is, and where its fields are documented.
	const DESCRIPTION: &'static str;
}

impl RuntimeSchema for ReleaseSpec {
	const DESCRIPTION: &'static str = "A `leptoskit_cloud_runtime::ReleaseSpec`: the whole \
	                                   desired state of one environment, as the cluster worker \
	                                   applies it.";
	const NAME: &'static str = "ReleaseSpec";
}

impl RuntimeSchema for EnvironmentRef {
	const DESCRIPTION: &'static str = "A `leptoskit_cloud_runtime::EnvironmentRef`: an \
	                                   environment's organisation, project, and environment, by \
	                                   slug and ID.";
	const NAME: &'static str = "EnvironmentRef";
}

impl RuntimeSchema for Observed {
	const DESCRIPTION: &'static str = "A `leptoskit_cloud_runtime::Observed`: what a cluster runs \
	                                   for one environment, process by process.";
	const NAME: &'static str = "Observed";
}

impl RuntimeSchema for LogLine {
	const DESCRIPTION: &'static str =
		"A `leptoskit_cloud_runtime::LogLine`: one line a process wrote, with its pod and time.";
	const NAME: &'static str = "LogLine";
}

impl<T: RuntimeSchema> JsonSchema for RuntimeValue<T> {
	fn schema_name() -> Cow<'static, str> {
		T::NAME.into()
	}

	fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
		schemars::json_schema!({
			"type": "object",
			"description": T::DESCRIPTION,
		})
	}
}

/// What a worker does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, leptoskit_db::Enum)]
pub enum WorkerRole {
	/// Builds server images from source archives.
	#[db(rename = "build")]
	Build,
	/// Applies releases to one cluster and reports what it runs.
	#[db(rename = "cluster")]
	Cluster,
	/// Serves the hosted notifications of every environment on one
	/// cluster: see [`crate::notifications`]. It takes no jobs.
	#[db(rename = "notifications")]
	Notifications,
	/// Collects the crash reports and usage analytics of every environment
	/// on one cluster: see [`crate::analytics`]. It takes no jobs.
	#[db(rename = "analytics")]
	Analytics,
}

/// The kinds of job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, leptoskit_db::Enum)]
pub enum JobKind {
	/// Build a deployment's server image: for build workers.
	#[db(rename = "build_server")]
	BuildServer,
	/// Apply a release to the cluster: for its cluster worker.
	#[db(rename = "release")]
	Release,
	/// Remove an environment from the cluster: for its cluster worker.
	#[db(rename = "destroy_environment")]
	DestroyEnvironment,
	/// Take a backup of an environment's managed database: for its cluster
	/// worker.
	#[db(rename = "backup_database")]
	BackupDatabase,
	/// Put a backup back over an environment's managed database: for its
	/// cluster worker.
	#[db(rename = "restore_database")]
	RestoreDatabase,
	/// Build an app for its stores and upload it: for build workers.
	#[db(rename = "publish")]
	Publish,
	/// Suspend an environment (sleep or hibernate) without deleting data: for
	/// its cluster worker.
	#[db(rename = "suspend_environment")]
	SuspendEnvironment,
}

impl JobKind {
	/// Which role takes the job.
	#[must_use]
	pub const fn role(self) -> WorkerRole {
		match self {
			Self::BuildServer | Self::Publish => WorkerRole::Build,
			Self::Release
			| Self::DestroyEnvironment
			| Self::SuspendEnvironment
			| Self::BackupDatabase
			| Self::RestoreDatabase => WorkerRole::Cluster,
		}
	}
}

/// A worker key's value, split into the part that finds it and the part
/// that proves it. Its `Debug` never shows the secret.
#[derive(Clone, PartialEq, Eq)]
pub struct WorkerKeyValue<'a> {
	/// The twelve hex characters after `lkw_`.
	pub lookup: &'a str,
	/// The 64 hex characters after the second underscore.
	pub secret: &'a str,
}

impl<'a> WorkerKeyValue<'a> {
	/// Splits `value`, or `None` when it isn't shaped like a worker key.
	#[must_use]
	pub fn parse(value: &'a str) -> Option<Self> {
		let rest = value.strip_prefix(WORKER_KEY_PREFIX)?;
		let (lookup, secret) = rest.split_once('_')?;
		(is_hex(lookup, WORKER_LOOKUP_LEN) && is_hex(secret, WORKER_SECRET_LEN))
			.then_some(Self { lookup, secret })
	}
}

impl std::fmt::Debug for WorkerKeyValue<'_> {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("WorkerKeyValue")
			.field("lookup", &self.lookup)
			.field("secret", &"[redacted]")
			.finish()
	}
}

/// Whether `value` is shaped like a pairing code: `lkp_` and 32 lower-case
/// hex characters.
#[must_use]
pub fn is_pairing_code(value: &str) -> bool {
	value
		.strip_prefix(PAIRING_CODE_PREFIX)
		.is_some_and(|rest| is_hex(rest, PAIRING_CODE_LEN))
}

fn is_hex(part: &str, len: usize) -> bool {
	part.len() == len
		&& part
			.bytes()
			.all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Checks a worker's capabilities: at most [`MAX_CAPABILITIES`], each 1 to
/// 64 lower-case letters, digits, and `.`, `_`, `:`, `-`, starting with a
/// letter or digit. Returns them sorted and without repeats.
///
/// # Errors
///
/// Which rule they break.
pub fn check_capabilities(capabilities: Vec<String>) -> Result<Vec<String>, String> {
	let mut capabilities = capabilities;
	capabilities.sort_unstable();
	capabilities.dedup();

	if capabilities.len() > MAX_CAPABILITIES {
		return Err(format!("at most {MAX_CAPABILITIES} capabilities"));
	}

	for capability in &capabilities {
		let valid = (1..=64).contains(&capability.len())
			&& capability
				.starts_with(|first: char| first.is_ascii_lowercase() || first.is_ascii_digit())
			&& capability.chars().all(|character| {
				character.is_ascii_lowercase()
					|| character.is_ascii_digit()
					|| matches!(character, '.' | '_' | ':' | '-')
			});

		if !valid {
			return Err(format!(
				"`{capability}` isn't a capability: 1 to 64 lower-case letters, digits, `.`, `_`, \
				 `:` and `-`"
			));
		}
	}

	Ok(capabilities)
}

/// A worker, as operators see it. Never its key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkerSummary {
	pub id: Uuid,
	pub name: String,
	pub role: WorkerRole,
	/// The non-secret part of its key, `lkw_<prefix>_…`.
	pub prefix: String,
	/// The organisation whose jobs it takes, or `None` for the shared pool.
	pub organization: Option<String>,
	/// The cluster it applies releases to, for a cluster worker.
	pub cluster: Option<String>,
	pub capabilities: Vec<String>,
	pub paired_at: Timestamp,
	/// When it last claimed, renewed, finished, or reported.
	pub last_seen_at: Option<Timestamp>,
	pub revoked_at: Option<Timestamp>,
}

/// A newly paired worker and its key: shown this once, and never stored.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PairedWorker {
	pub worker: WorkerSummary,
	/// The whole key, `lkw_<prefix>_<secret>`. Keep it: the cloud can't show
	/// it again.
	pub key: String,
	/// How long a claim holds a job before it must be renewed.
	pub lease_seconds: u32,
}

impl std::fmt::Debug for PairedWorker {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("PairedWorker")
			.field("worker", &self.worker)
			.field("key", &"[redacted]")
			.finish_non_exhaustive()
	}
}

/// A presigned address to download one object from, until it expires. The
/// address is the credential: its `Debug` never shows it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Download {
	pub url: String,
	pub expires_at: Timestamp,
}

impl std::fmt::Debug for Download {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Download")
			.field("url", &"[redacted]")
			.field("expires_at", &self.expires_at)
			.finish()
	}
}

/// Which deployment a job is for, by slug and number.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeploymentRef {
	pub organization: String,
	pub project: String,
	pub environment: String,
	pub number: u64,
}

/// Whose a build or a publish is, by ID. A worker names whatever it keeps
/// from one job to the next by these, never by a slug: a slug can be given
/// up and taken by another organisation, and an ID never changes hands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Tenant {
	pub organization: Uuid,
	pub project: Uuid,
}

/// `build_server`'s input: one archive to build into one image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BuildServerInput {
	pub deployment: DeploymentRef,
	/// Whose build it is: the worker keys its build caches by this. A
	/// control plane older than this field sends none, and a worker then
	/// keys them by `deployment`'s slugs, as it did before.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tenant: Option<Tenant>,
	/// The source archive, to fetch and unpack with
	/// `leptoskit_cloud::archive`.
	pub archive: Download,
	/// Its digest: check the bytes against it before unpacking.
	pub digest: Digest,
	/// Its size in bytes.
	pub size: u64,
	/// The Rust toolchain to build with, such as `stable`.
	pub toolchain: String,
	/// What `lk cloud launch` found to build, such as `server` and `web`.
	pub targets: Vec<String>,
	/// What the image is named, and unless `image_upload` is set, where to
	/// push it: the worker returns its digest, never a tag.
	pub image_repository: String,
	/// The cloud stores the image itself: instead of pushing it, hand it
	/// over with [`begin_image_upload`] and [`complete_image_upload`] before
	/// finishing. Only a worker that says it can is given such a build.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub image_upload: bool,
	/// What the CLI said about the app: its services and database.
	pub app: AppFacts,
}

/// The image a build produced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BuiltImage {
	pub repository: String,
	/// `sha256:` and 64 lower-case hex digits.
	pub digest: Digest,
}

/// How one process of the built image starts, as the build found it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProcessFacts {
	/// `app`, or a service's name.
	pub name: String,
	/// Its own image, when it isn't the app's.
	#[serde(default)]
	pub image: Option<BuiltImage>,
	#[serde(default)]
	pub command: Vec<String>,
	#[serde(default)]
	pub args: Vec<String>,
	pub port: u16,
	/// The path it answers readiness on, such as `/readyz`.
	pub ready_path: String,
	/// The path it answers liveness on, such as `/healthz`.
	pub live_path: String,
}

/// One migration the built server carries: its name and checksum, as
/// `leptoskit_db` records them.
#[derive(
	Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct MigrationFingerprint {
	pub name: String,
	pub checksum: String,
}

/// Content-hashed static web assets staged or uploaded outside the container
/// image for edge/CDN delivery.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OffloadedWebAssets {
	/// Public URL prefix served by the edge (for example `/pkg`).
	pub prefix: String,
	/// SHA-256 digest of the deterministic asset manifest (`sha256:…`).
	pub manifest_digest: String,
	/// Number of static asset files included in the manifest.
	pub file_count: u64,
	/// Combined size of all static asset files, in bytes.
	pub total_bytes: u64,
	/// Optional object-storage prefix or staging path for the manifest.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub location: Option<String>,
}

/// Where a build put the web assets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WebAssets {
	/// Inside the image, served by the app, under `path`.
	InImage { path: String },
	/// Content-hashed static assets staged or uploaded outside the container
	/// image for edge/CDN delivery.
	Offloaded(Box<OffloadedWebAssets>),
}

/// What a successful build made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BuildServerOutput {
	pub image: BuiltImage,
	/// The app first, then each service the image runs.
	pub processes: Vec<ProcessFacts>,
	#[serde(default)]
	pub web_assets: Option<WebAssets>,
	/// The app database's migrations, in the order they apply.
	#[serde(default)]
	pub migrations: Vec<MigrationFingerprint>,
	/// What the build did, in order.
	#[serde(default)]
	pub steps: Vec<BuildStep>,
	/// Signed SLSA provenance and deterministic web-asset root produced by a
	/// verified build worker.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub verification: Option<Box<crate::verify::VerificationBundle>>,
}

impl BuildServerOutput {
	/// Every image the output names: the app's, then each process's own.
	pub fn images(&self) -> impl Iterator<Item = &BuiltImage> {
		std::iter::once(&self.image).chain(
			self.processes
				.iter()
				.filter_map(|process| process.image.as_ref()),
		)
	}
}

/// The most pieces one image may have: its layers and its configuration.
pub const MAX_IMAGE_BLOBS: usize = 300;

/// The most bytes one layer of an image may have.
pub const MAX_IMAGE_BLOB_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// The most bytes one image may have, compressed.
pub const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024 * 1024;

/// The most bytes an image's manifest may have.
pub const MAX_IMAGE_MANIFEST_BYTES: usize = 256 * 1024;

/// One piece of an image: a layer, or its configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImageBlob {
	pub digest: Digest,
	/// Its size in bytes, as it is stored.
	pub size: u64,
}

/// What `begin_image_upload` says about one piece of an image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ImageUpload {
	/// The project has it already.
	Stored,
	/// Put the bytes where the ticket says.
	Upload { ticket: UploadTicket },
}

/// How a cluster signs in to pull a release's image from this cloud. It
/// opens one project's images and nothing else; its `Debug` never shows the
/// password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImagePull {
	/// The host the image's name starts with.
	pub registry: String,
	pub username: String,
	pub password: String,
}

impl std::fmt::Debug for ImagePull {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("ImagePull")
			.field("registry", &self.registry)
			.field("username", &self.username)
			.field("password", &"[redacted]")
			.finish()
	}
}

/// How a build ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum BuildOutcome {
	/// The image is pushed, or handed over.
	Succeeded(BuildServerOutput),
	/// The build failed: `reason` is its first error, with file and line.
	Failed {
		reason: String,
		#[serde(default)]
		steps: Vec<BuildStep>,
	},
	/// It stopped because `renew` said the deployment was cancelled.
	Stopped,
}

/// The stores a publish job may name, as `lk publish` names them. The
/// macOS download (`macos`) isn't one: it signs with an identity in the
/// keychain of the Mac that builds it, which would be the operator's.
pub const PUBLISH_STORES: [&str; 6] = ["chrome", "edge", "firefox", "app_store", "play", "solana"];

/// The stores whose builds need a Mac: a publish job that names one
/// requires [`MACOS_CAPABILITY`].
pub const APPLE_STORES: [&str; 1] = ["app_store"];

/// The capability a build worker that runs a publish program declares:
/// every publish job requires it.
pub const PUBLISH_CAPABILITY: &str = "publish";

/// The capability a build worker on a Mac declares.
pub const MACOS_CAPABILITY: &str = "macos";

/// The credentials a publish job may carry, by store: the environment
/// variables `lk publish` reads, leased from the environment's secrets of
/// the same names. Nothing else is: no `PATH`, no store address override,
/// and none of the variables that only hold a file's path, since a path
/// names a file on the worker rather than the organisation's own. A
/// keystore goes as its `_BASE64` variable; a credential that may be a
/// path or its contents must be its contents, which the worker asks of
/// `lk publish` with `LEPTOSKIT_PUBLISH_CONTENTS_ONLY`.
pub const PUBLISH_CREDENTIALS: [(&str, &str); 20] = [
	("chrome", "LEPTOSKIT_PUBLISH_CHROME_SERVICE_ACCOUNT"),
	("edge", "LEPTOSKIT_PUBLISH_EDGE_CLIENT_ID"),
	("edge", "LEPTOSKIT_PUBLISH_EDGE_API_KEY"),
	("firefox", "LEPTOSKIT_PUBLISH_FIREFOX_JWT_ISSUER"),
	("firefox", "LEPTOSKIT_PUBLISH_FIREFOX_JWT_SECRET"),
	("app_store", "LEPTOSKIT_PUBLISH_APPLE_ISSUER_ID"),
	("app_store", "LEPTOSKIT_PUBLISH_APPLE_KEY_ID"),
	("app_store", "LEPTOSKIT_PUBLISH_APPLE_KEY"),
	("play", "LEPTOSKIT_PUBLISH_PLAY_SERVICE_ACCOUNT"),
	("play", "LEPTOSKIT_ANDROID_KEYSTORE_BASE64"),
	("play", "LEPTOSKIT_ANDROID_KEYSTORE_PASSWORD"),
	("play", "LEPTOSKIT_ANDROID_KEY_ALIAS"),
	("play", "LEPTOSKIT_ANDROID_KEY_PASSWORD"),
	("solana", "LEPTOSKIT_PUBLISH_SOLANA_API_KEY"),
	("solana", "LEPTOSKIT_PUBLISH_SOLANA_KEYPAIR"),
	("solana", "LEPTOSKIT_SOLANA_KEYSTORE_BASE64"),
	("solana", "LEPTOSKIT_SOLANA_KEYSTORE_PASSWORD"),
	("solana", "LEPTOSKIT_SOLANA_KEY_ALIAS"),
	("solana", "LEPTOSKIT_SOLANA_KEY_PASSWORD"),
	// The dApp Store build checks that its key isn't Google Play's.
	("solana", "LEPTOSKIT_ANDROID_KEYSTORE_BASE64"),
];

/// Whether `name` is a credential some store's publish job may carry.
#[must_use]
pub fn is_publish_credential(name: &str) -> bool {
	PUBLISH_CREDENTIALS
		.iter()
		.any(|(_, credential)| *credential == name)
}

/// The most steps a publish report keeps.
pub const MAX_PUBLISH_STEPS: usize = 200;

/// The most bytes any one text of a publish report keeps.
pub const MAX_PUBLISH_TEXT: usize = 2_000;

/// The longest a publish's failure reason is.
pub const MAX_PUBLISH_REASON: usize = 500;

/// The most steps a build report keeps: every step becomes an event of its
/// deployment's, so past this many the rest are left out, and the last step
/// kept says how many. The platform's own builder reports two.
pub const MAX_BUILD_STEPS: usize = 200;

/// The longest a build's step name is kept, in bytes, an ellipsis and all;
/// a longer one is cut, saying so.
pub const MAX_BUILD_STEP_NAME: usize = 500;

/// The most bytes any one text of a build report keeps: a migration's name
/// and checksum, a process's name, a command word, an argument, a ready or
/// live path, an image repository, a web asset's path. A checksum is 64 hex
/// digits and the rest name things the plan already said, so this keeps any
/// honest one whole.
pub const MAX_BUILD_TEXT: usize = 500;

/// The most migrations a build report keeps: the schema check compares them
/// against the database's history in order, so the first ones are kept and
/// the rest are left out, and a report cut like this fails the check rather
/// than inventing history. The platform's own apps carry a few dozen.
pub const MAX_BUILD_MIGRATIONS: usize = 1_000;

/// The most processes a build report keeps: the app, then each service the
/// plan names. Past this many the rest are left out.
pub const MAX_BUILD_PROCESSES: usize = 32;

/// `name` cut to [`MAX_BUILD_STEP_NAME`] bytes at a character boundary,
/// ending in `…` when it was cut: the ellipsis is part of the bound, so a
/// cut name never runs past the one it documents.
fn cut(name: &str) -> String {
	cut_to(name, MAX_BUILD_STEP_NAME)
}

/// `text` cut to `max` bytes at a character boundary, ending in `…` when it
/// was cut: the ellipsis is part of the bound, so a cut text never runs
/// past the one it documents.
fn cut_to(text: &str, max: usize) -> String {
	if text.len() <= max {
		return text.to_owned();
	}

	let suffix = '…';
	let mut end = max.saturating_sub(suffix.len_utf8());

	while !text.is_char_boundary(end) {
		end -= 1;
	}

	format!("{}…", &text[..end])
}

/// `reason` with its control characters spaced, cut to `max` bytes at a
/// character boundary: the way a publish's failure reason is kept.
fn cut_reason(reason: &str, max: usize) -> String {
	let mut reason: String = reason
		.chars()
		.map(|c| if c.is_control() { ' ' } else { c })
		.collect();
	let mut end = reason.len().min(max);

	while !reason.is_char_boundary(end) {
		end -= 1;
	}

	reason.truncate(end);
	reason
}

impl BuildOutcome {
	/// The outcome held to its bounds, whatever the worker sent: at most
	/// [`MAX_BUILD_STEPS`] steps, [`MAX_BUILD_MIGRATIONS`] migrations, and
	/// [`MAX_BUILD_PROCESSES`] processes, every name, checksum, command
	/// word, argument, and path cut to [`MAX_BUILD_TEXT`] bytes, and a
	/// failure reason cut the way a publish's is. When steps are left out,
	/// the last one kept says how many; migrations and processes keep the
	/// first ones, in the order they apply and run.
	#[must_use]
	pub fn bounded(self) -> Self {
		fn steps(mut steps: Vec<BuildStep>) -> Vec<BuildStep> {
			let kept = MAX_BUILD_STEPS - 1;

			if steps.len() > MAX_BUILD_STEPS {
				let left_out = steps.len() - kept;
				steps.truncate(kept);
				steps.push(BuildStep {
					name: format!(
						"… {left_out} more steps not kept: a build keeps at most {MAX_BUILD_STEPS}"
					),
					millis: 0,
					cached_percent: None,
				});
			}

			for step in &mut steps {
				step.name = cut(&step.name);
			}

			steps
		}

		fn migrations(mut migrations: Vec<MigrationFingerprint>) -> Vec<MigrationFingerprint> {
			migrations.truncate(MAX_BUILD_MIGRATIONS);

			for migration in &mut migrations {
				migration.name = cut_to(&migration.name, MAX_BUILD_TEXT);
				migration.checksum = cut_to(&migration.checksum, MAX_BUILD_TEXT);
			}

			migrations
		}

		fn processes(mut processes: Vec<ProcessFacts>) -> Vec<ProcessFacts> {
			processes.truncate(MAX_BUILD_PROCESSES);

			for process in &mut processes {
				process.name = cut_to(&process.name, MAX_BUILD_TEXT);
				process.ready_path = cut_to(&process.ready_path, MAX_BUILD_TEXT);
				process.live_path = cut_to(&process.live_path, MAX_BUILD_TEXT);

				for words in [&mut process.command, &mut process.args] {
					for word in words.iter_mut() {
						*word = cut_to(word, MAX_BUILD_TEXT);
					}
				}

				if let Some(image) = &mut process.image {
					image.repository = cut_to(&image.repository, MAX_BUILD_TEXT);
				}
			}

			processes
		}

		fn web_assets(web_assets: Option<WebAssets>) -> Option<WebAssets> {
			web_assets.map(|assets| match assets {
				WebAssets::InImage { path } => WebAssets::InImage {
					path: cut_to(&path, MAX_BUILD_TEXT),
				},
				WebAssets::Offloaded(mut offloaded) => {
					offloaded.prefix = cut_to(&offloaded.prefix, MAX_BUILD_TEXT);
					offloaded.manifest_digest = cut_to(&offloaded.manifest_digest, MAX_BUILD_TEXT);
					offloaded.location = offloaded
						.location
						.take()
						.map(|location| cut_to(&location, MAX_BUILD_TEXT));
					WebAssets::Offloaded(offloaded)
				}
			})
		}

		match self {
			Self::Succeeded(output) => Self::Succeeded(BuildServerOutput {
				image: BuiltImage {
					repository: cut_to(&output.image.repository, MAX_BUILD_TEXT),
					digest: output.image.digest,
				},
				processes: processes(output.processes),
				web_assets: web_assets(output.web_assets),
				migrations: migrations(output.migrations),
				steps: steps(output.steps),
				verification: output.verification.map(|mut bundle| {
					bundle.source_archive_sha256 =
						cut_to(&bundle.source_archive_sha256, MAX_BUILD_TEXT);
					bundle.image_digest = cut_to(&bundle.image_digest, MAX_BUILD_TEXT);
					bundle.web_assets_root_sha256 = bundle
						.web_assets_root_sha256
						.map(|root| cut_to(&root, MAX_BUILD_TEXT));
					bundle.provenance_dsse_json = cut_to(
						&bundle.provenance_dsse_json,
						crate::verify::MAX_PROVENANCE_BYTES,
					);
					bundle.provenance_sha256 = cut_to(&bundle.provenance_sha256, MAX_BUILD_TEXT);
					bundle.witness_key_id = cut_to(&bundle.witness_key_id, MAX_BUILD_TEXT);
					bundle
				}),
			}),
			Self::Failed {
				reason,
				steps: reported,
			} => Self::Failed {
				reason: cut_reason(&reason, MAX_PUBLISH_REASON),
				steps: steps(reported),
			},
			Self::Stopped => Self::Stopped,
		}
	}
}

impl PublishOutcome {
	/// The outcome held to its bounds, about `stores` only: see
	/// [`PublishReport::bounded`].
	#[must_use]
	pub fn bounded(self, stores: &[String]) -> Self {
		match self {
			Self::Published(report) => Self::Published(report.bounded(stores)),
			Self::Failed { reason } => Self::Failed {
				reason: cut_reason(&reason, MAX_PUBLISH_REASON),
			},
			Self::Stopped => Self::Stopped,
		}
	}
}

/// `publish`'s input: one archive to build for, and upload to, app and
/// extension stores.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PublishInput {
	/// The organisation, project, and environment whose secrets are its
	/// credentials.
	pub organization: String,
	pub project: String,
	pub environment: String,
	/// Whose publish it is, by ID. A control plane older than this field
	/// sends none.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tenant: Option<Tenant>,
	/// The source archive, to fetch and unpack with
	/// `leptoskit_cloud::archive`.
	pub archive: Download,
	/// Its digest: check the bytes against it before unpacking.
	pub digest: Digest,
	/// Its size in bytes.
	pub size: u64,
	/// The Rust toolchain to build with, such as `stable`.
	pub toolchain: String,
	/// The stores, from [`PUBLISH_STORES`], in `lk publish`'s order.
	pub stores: Vec<String>,
	/// Also send each upload for review or release, which reaches users.
	pub submit: bool,
}

/// Who can take a step a store still needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StepTaker {
	/// An agent can do it in the store's dashboard.
	Agent,
	/// Only the account holder can.
	Person,
}

/// Text to enter into a store's field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StepField {
	pub label: String,
	pub value: String,
}

/// One step a store still needs that its API can't take.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoreStep {
	pub store: String,
	pub by: StepTaker,
	/// What to do, in one sentence.
	pub what: String,
	/// Where to do it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub url: Option<String>,
	/// What to enter, ready to paste.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub enter: Vec<StepField>,
	/// Why the API can't do it.
	pub why: String,
	/// How leptoskit will know it is done.
	pub done_when: String,
}

/// Where one store stands after a publish, in one line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoreStatus {
	pub store: String,
	pub summary: String,
}

/// `lk publish --json`'s report: each store's status, then the steps left.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PublishReport {
	pub stores: Vec<StoreStatus>,
	#[serde(default)]
	pub steps: Vec<StoreStep>,
}

impl PublishReport {
	/// The report held to [`MAX_PUBLISH_STEPS`] steps and
	/// [`MAX_PUBLISH_TEXT`] bytes a text, with no control characters, and
	/// only the statuses of `stores`: it comes from a program that ran the
	/// organisation's own code.
	#[must_use]
	pub fn bounded(mut self, stores: &[String]) -> Self {
		fn text(value: &mut String) {
			if value.contains(char::is_control) {
				*value = value
					.chars()
					.map(|c| if c.is_control() { ' ' } else { c })
					.collect();
			}

			if value.len() > MAX_PUBLISH_TEXT {
				let mut end = MAX_PUBLISH_TEXT;

				while !value.is_char_boundary(end) {
					end -= 1;
				}

				value.truncate(end);
			}
		}

		let mut seen = std::collections::BTreeSet::new();
		self.stores
			.retain(|status| stores.contains(&status.store) && seen.insert(status.store.clone()));
		self.steps.retain(|step| stores.contains(&step.store));
		self.steps.truncate(MAX_PUBLISH_STEPS);

		for status in &mut self.stores {
			text(&mut status.summary);
		}

		for step in &mut self.steps {
			text(&mut step.what);
			text(&mut step.why);
			text(&mut step.done_when);

			if let Some(url) = &mut step.url {
				text(url);
			}

			step.enter.truncate(20);

			for field in &mut step.enter {
				text(&mut field.label);
				text(&mut field.value);
			}
		}

		self
	}
}

/// How a publish ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum PublishOutcome {
	/// `lk publish` ran to its end: each store's status, and the steps left.
	Published(PublishReport),
	/// It failed: `reason` is its first error.
	Failed { reason: String },
	/// It stopped because it was cancelled.
	Stopped,
}

/// What happens to the database during a release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MigrationStep {
	/// Nothing: the release changes no schema, or the app has no database.
	None { reason: String },
	/// The new server applies `pending` as it starts, before it answers
	/// `/readyz`: leptoskit servers migrate at startup and refuse a
	/// database with migrations they don't know. `history` is the
	/// fingerprint of every migration once they have applied.
	AtStartup {
		history: String,
		pending: Vec<String>,
	},
}

/// The managed Postgres database a release's processes use.
///
/// Before it applies the spec, the worker makes sure its cluster's Postgres
/// server has a role `role` that logs in with the password in the claim's
/// `DATABASE_URL` secret, and a database `name` that role owns. Doing so
/// again changes nothing but the password.
///
/// Environments of every organisation share the server, so the worker
/// must hold to all of this:
///
/// - the role is `LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION
///   NOBYPASSRLS`, a member of no other role, with a connection limit;
/// - the database is made from `template0`, and `CONNECT` on it is revoked from
///   `PUBLIC`, so only its own role connects;
/// - `CONNECT` is revoked from `PUBLIC` on `template1` and `postgres` once,
///   when the server is set up, so no tenant reaches a database every later one
///   is copied from;
/// - `name` and `role` are quoted as identifiers, never spliced into SQL.
///
/// A tenant can still list the server's database and role names, which
/// are environments' IDs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DatabaseStep {
	pub name: String,
	pub role: String,
	pub size: crate::size::DatabaseSize,
	pub backups: crate::size::Backups,
	/// Optional per-database storage quota in bytes enforced on shared
	/// Postgres databases. When omitted, the worker's own default applies.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub storage_limit_bytes: Option<u64>,
	/// Whether this database runs as a dedicated `CloudNativePG` cluster inside
	/// the environment's own namespace rather than on the shared server.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub dedicated: bool,
	/// Optional shared Postgres shard name (e.g. `shared-2`) when the cluster
	/// runs multiple shared Postgres shards. `None` targets the primary shard.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub shard: Option<String>,
	/// The extensions to create in it as the server's administrator, since
	/// its own role may not.
	#[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
	pub extensions: std::collections::BTreeSet<crate::size::DatabaseExtension>,
}

/// `release`'s input: the spec to apply, and what it does to the database.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseInput {
	pub deployment: DeploymentRef,
	pub spec: RuntimeValue<ReleaseSpec>,
	pub migration: MigrationStep,
	/// The deployment serving now, which keeps serving until the new one is
	/// ready.
	#[serde(default)]
	pub previous: Option<u64>,
	/// The environment's managed Postgres database, to make sure of before
	/// the spec is applied.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub database: Option<DatabaseStep>,
	/// The environment's hosted notifications database, on the same server,
	/// to make sure of before the spec is applied, with the same contract
	/// as [`database`](Self::database). Its role's password is in the
	/// claim's secrets as
	/// [`DATABASE_URL_LEASE`](crate::notifications::DATABASE_URL_LEASE),
	/// which the worker uses for this and puts in no Kubernetes object.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub notifications: Option<DatabaseStep>,
}

/// How a release ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum ReleaseOutcome {
	/// Every process is ready on the new spec.
	Applied,
	/// A process never became ready; the previous release kept serving.
	NotReady { process: String, reason: String },
	/// The new server's startup migrations failed; the previous release
	/// kept serving.
	MigrationsFailed { reason: String },
}

/// `destroy_environment`'s input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DestroyEnvironmentInput {
	pub environment: RuntimeValue<EnvironmentRef>,
	/// The environment's managed Postgres database, by its name and its
	/// role's: both are dropped with the environment, if they exist, and
	/// so is every backup the worker keeps of it. A database named here
	/// may never have been made.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub database: Option<String>,
	/// Optional shared Postgres shard hosting [`database`](Self::database).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub database_shard: Option<String>,
	/// The environment's hosted notifications database, by its name and
	/// its role's: dropped with the environment, if it exists.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub notifications: Option<String>,
	/// The environment's managed analytics database, by its name and its
	/// role's: dropped with the environment, if it exists.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub analytics: Option<String>,
}

/// How removing an environment ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum DestroyOutcome {
	Destroyed,
	Failed { reason: String },
}

/// `backup_database`'s input.
///
/// The worker dumps the database `database` on its cluster's Postgres
/// server, with its own connection to that server, and keeps the dump
/// where only it reads: the control plane never holds a backup's bytes,
/// and no tenant is given an address for one. It answers where the dump is
/// as a `location` only it understands.
///
/// The worker deletes the dump once `expires_at` has passed, and when the
/// environment is removed. A backup whose `finish` is refused (`not_held`)
/// is deleted too: the control plane gave up on it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BackupDatabaseInput {
	pub environment: RuntimeValue<EnvironmentRef>,
	/// The database's name on the server.
	pub database: String,
	/// Optional shared Postgres shard hosting [`database`](Self::database).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub shard: Option<String>,
	/// The backup's ID, which names it in `database_backups`.
	pub backup: Uuid,
	pub expires_at: Timestamp,
	/// The most bytes the dump may be. The worker stops at it, keeps
	/// nothing, and answers `failed`: a dump it says is larger is refused
	/// anyway. `None` from a control plane that didn't say.
	#[serde(default)]
	pub max_bytes: Option<u64>,
}

/// A dump a worker took and keeps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BackupTaken {
	/// Where the worker keeps it, in the worker's own words: at most
	/// [`MAX_BACKUP_LOCATION`] characters, none of them a control
	/// character, and never a credential. It comes back as a restore's
	/// `location`, and goes nowhere else.
	pub location: String,
	pub bytes: u64,
}

/// The longest a [`BackupTaken::location`] may be.
pub const MAX_BACKUP_LOCATION: usize = 512;

/// How a backup ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum BackupOutcome {
	/// The dump is complete and kept.
	Taken(BackupTaken),
	/// No dump was kept.
	Failed { reason: String },
}

/// `restore_database`'s input.
///
/// The worker puts the dump at `location` back as the database `database`,
/// without ever leaving the environment on half of one:
///
/// 1. it takes a dump of the database as it is, to keep as the backup
///    `before_restore` reports;
/// 2. it restores `location` into a new database beside the old one, owned by
///    the same role, with `CONNECT` revoked from `PUBLIC` as a
///    [`DatabaseStep`]'s database has;
/// 3. it stops the environment's processes, swaps the two databases' names, and
///    starts the processes again, which apply any migration the dump is missing
///    as they start;
/// 4. when every process is ready it drops the old database and answers
///    `Restored`. When one isn't, it swaps the names back, starts the processes
///    on the old database, and answers `Failed`.
///
/// So `Failed` always means the database is as it was.
///
/// `location` is what a worker of this cluster once reported, and the
/// control plane can't check it. Before restoring, the worker makes sure
/// the dump there is one taken of `database`, from what it recorded with
/// the dump when it took it, and fails the restore when it isn't: a
/// location alone is never proof of whose data a dump holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RestoreDatabaseInput {
	pub environment: RuntimeValue<EnvironmentRef>,
	/// The database's name on the server.
	pub database: String,
	/// Optional shared Postgres shard hosting [`database`](Self::database).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub shard: Option<String>,
	/// The backup to put back, by its ID and by where its worker said it
	/// keeps it.
	pub backup: Uuid,
	pub location: String,
	/// When the dump taken before the restore may be deleted.
	pub safety_expires_at: Timestamp,
	/// The most bytes the dump of what is replaced may be. Past it the
	/// worker restores nothing and answers `failed`: a restore never goes
	/// ahead without the dump that undoes it.
	#[serde(default)]
	pub max_bytes: Option<u64>,
}

/// How a restore ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum RestoreOutcome {
	/// The environment runs on the backup's data. `before_restore` is the
	/// dump of what it replaced.
	Restored {
		#[serde(default)]
		before_restore: Option<BackupTaken>,
	},
	/// The database is as it was, and the environment runs on it.
	Failed { reason: String },
}

/// Why an environment is suspended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SuspendReason {
	/// The organisation reached its monthly spend cap or free plan allowance.
	SpendCapReached,
	/// The environment's live scale exceeds its organisation's current plan
	/// limits after a downgrade.
	PlanLimitExceeded,
	/// The environment was hibernated after extended inactivity.
	IdleHibernation,
}

impl SuspendReason {
	/// Stable snake-case code stored on placements and in audit logs.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::SpendCapReached => "spend_cap_reached",
			Self::PlanLimitExceeded => "plan_limit_exceeded",
			Self::IdleHibernation => "idle_hibernation",
		}
	}
}

impl std::fmt::Display for SuspendReason {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str(self.as_str())
	}
}

/// How an environment is suspended on its cluster.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SuspendMode {
	/// Scale workloads to zero and remove autoscalers while preserving PVCs,
	/// secrets, services, and in-namespace databases.
	Sleep,
	/// Delete the namespace so the environment uses zero cluster compute while
	/// keeping control-plane records, shared databases, secrets, and domains.
	Hibernate,
}

/// `suspend_environment`'s input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SuspendEnvironmentInput {
	pub environment: RuntimeValue<EnvironmentRef>,
	pub reason: SuspendReason,
	pub mode: SuspendMode,
}

/// How suspending an environment ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum SuspendOutcome {
	Suspended,
	Failed { reason: String },
}

/// What a job asks of its worker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobInput {
	BuildServer(BuildServerInput),
	Release(Box<ReleaseInput>),
	DestroyEnvironment(DestroyEnvironmentInput),
	SuspendEnvironment(SuspendEnvironmentInput),
	BackupDatabase(BackupDatabaseInput),
	RestoreDatabase(RestoreDatabaseInput),
	Publish(PublishInput),
}

/// How a job ended, as its worker reports it with `finish`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobOutcome {
	BuildServer(BuildOutcome),
	Release(ReleaseOutcome),
	DestroyEnvironment(DestroyOutcome),
	SuspendEnvironment(SuspendOutcome),
	BackupDatabase(BackupOutcome),
	RestoreDatabase(RestoreOutcome),
	Publish(PublishOutcome),
}

impl JobOutcome {
	/// The kind of job this outcome is for.
	#[must_use]
	pub const fn kind(&self) -> JobKind {
		match self {
			Self::BuildServer(_) => JobKind::BuildServer,
			Self::Release(_) => JobKind::Release,
			Self::DestroyEnvironment(_) => JobKind::DestroyEnvironment,
			Self::SuspendEnvironment(_) => JobKind::SuspendEnvironment,
			Self::BackupDatabase(_) => JobKind::BackupDatabase,
			Self::RestoreDatabase(_) => JobKind::RestoreDatabase,
			Self::Publish(_) => JobKind::Publish,
		}
	}
}

/// The values of the secrets a release's spec names in `secret_env`, or of
/// a publish's store credentials, by those names: handed to the one worker
/// that claims the job, in the claim's answer, and nowhere else. `Debug`
/// prints names only.
///
/// A worker puts them in the environment's Kubernetes Secret
/// (`leptoskit_cloud_runtime::SecretValues`) and keeps them nowhere: not in
/// its pending marker, its saved outcome, or a log line.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct LeasedSecrets(BTreeMap<String, String>);

impl LeasedSecrets {
	/// Values by the names a spec's `secret_env` uses.
	#[must_use]
	pub const fn new(values: BTreeMap<String, String>) -> Self {
		Self(values)
	}

	/// Whether there are none.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.0.is_empty()
	}

	/// The names, in order.
	pub fn names(&self) -> impl Iterator<Item = &str> {
		self.0.keys().map(String::as_str)
	}

	/// The values by name, for the one place a Secret is written.
	#[must_use]
	pub fn into_values(self) -> BTreeMap<String, String> {
		self.0
	}
}

impl std::fmt::Debug for LeasedSecrets {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_map()
			.entries(self.0.keys().map(|name| (name, "[redacted]")))
			.finish()
	}
}

/// A job a worker holds, and its lease. The input may carry presigned
/// addresses, and `secrets` a release's secret values, so `claim` is an
/// action: no receipt keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Assignment {
	pub job: Uuid,
	/// Which run of the job this is, from 1: logs and the outcome name it.
	pub attempt: u32,
	pub lease_expires_at: Timestamp,
	pub lease_seconds: u32,
	pub input: JobInput,
	/// For a release whose spec names secrets, or a publish whose
	/// environment has its stores' credentials: their values. Each is
	/// recorded as leased to this job before it is sent.
	#[serde(default, skip_serializing_if = "LeasedSecrets::is_empty")]
	pub secrets: LeasedSecrets,
	/// For a release of an image this cloud stores: how its cluster pulls
	/// it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub image_pull: Option<ImagePull>,
}

/// What `renew` says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Renewed {
	pub lease_expires_at: Timestamp,
	/// Stop: the deployment was cancelled. Finish with `stopped`.
	pub cancelled: bool,
}

/// What `finish` says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Finished {
	pub job: Uuid,
	/// Whether this outcome was already recorded: a repeat of the same
	/// outcome is accepted and changes nothing.
	pub repeated: bool,
}

/// What `report_status` keeps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusReceived {
	pub environment: Uuid,
	pub reported_at: Timestamp,
	/// How many log lines it kept.
	pub log_lines: u32,
}

/// Pairs a worker with a code an operator issued, and returns its key,
/// once. The code is the credential: anyone holding a live one may pair,
/// and it works once.
///
/// It is an action, so the key is never kept, not even as the answer to a
/// repeated request.
///
/// # Arguments
///
/// - `code`: `lkp_…`, from `issue_pairing`.
/// - `name`: what operators call it, such as `builder-eu-1`.
/// - `capabilities`: what it can do, such as `linux-x86_64`; a job runs only on
///   a worker with every capability it requires.
///
/// # Errors
///
/// `NotFound` (`pairing_invalid`) for a code that is unknown, used, or
/// expired, said the same way for each.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::action]
pub async fn pair(
	cx: &rpc::ActionCx,
	code: String,
	name: String,
	#[serde(default)] capabilities: Vec<String>,
) -> rpc::Result<PairedWorker> {
	crate::server::workers::pair(cx, code, name, capabilities).await
}

/// Claims the oldest job this worker may take, with a lease, waiting up to
/// `wait_seconds` (at most 20) for one. `null` when there is none.
///
/// A job matches the worker's role, its pool (the shared pool's, or its
/// organisation's), its cluster for a cluster worker, and its
/// capabilities. Build workers always hold at most one job at a time for
/// tenant isolation; cluster workers may pass `max_in_flight` to hold multiple
/// jobs concurrently across distinct environments (bounded by the server's
/// `max_cluster_worker_concurrency`, while keeping per-environment
/// serialization).
///
/// A build worker that can hand over an image for the cloud to store, with
/// `begin_image_upload`, says so with `image_uploads`. One that doesn't is
/// given only builds that push to a registry.
///
/// # Errors
///
/// `Conflict` (`job_held`) while the worker already holds its allowed limit of
/// jobs.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::action]
pub async fn claim(
	cx: &rpc::ActionCx,
	#[serde(default)] wait_seconds: Option<u32>,
	#[serde(default)] max_in_flight: Option<u32>,
	#[serde(default)] image_uploads: bool,
) -> rpc::Result<Option<Assignment>> {
	Box::pin(crate::server::workers::claim(
		cx,
		wait_seconds,
		max_in_flight,
		image_uploads,
	))
	.await
}

/// Says where to put the layers and the configuration of the image a build
/// made, for a build whose input says `image_upload`: for each, in order,
/// that its project has it already, or a presigned `PUT` bound to its size
/// and SHA-256. Asking again for one that hasn't arrived answers a new
/// address.
///
/// # Arguments
///
/// - `blobs`: at most 300, of 4 GiB each and 8 GiB together.
///
/// # Errors
///
/// `NotFound` (`job_not_held`) for a job it doesn't hold; `Invalid`
/// (`image_unexpected`) for a job that doesn't hand over an image, and
/// (`image_too_large`) past the most the cloud takes; `Conflict`
/// (`image_size_conflict`) for a digest named before with another size.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::action]
pub async fn begin_image_upload(
	cx: &rpc::ActionCx,
	job: Uuid,
	attempt: u32,
	blobs: Vec<ImageBlob>,
) -> rpc::Result<Vec<ImageUpload>> {
	Box::pin(crate::server::images::begin_image_upload(
		cx, job, attempt, blobs,
	))
	.await
}

/// Stores the image whose pieces `begin_image_upload` asked for, once all of
/// them have arrived, and answers its name. Then `finish` may name it. The
/// same manifest again is accepted.
///
/// # Arguments
///
/// - `manifest`: the image's manifest, byte for byte as the build wrote it: its
///   SHA-256 is the image's digest.
///
/// # Errors
///
/// `NotFound` (`job_not_held`) for a job it doesn't hold, and
/// (`image_upload_missing`) for a piece that didn't arrive; `Invalid`
/// (`image_invalid`) for a manifest that isn't one image's; `Conflict`
/// (`image_upload_mismatch`) for a piece that arrived as something else.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::action]
pub async fn complete_image_upload(
	cx: &rpc::ActionCx,
	job: Uuid,
	attempt: u32,
	manifest: String,
) -> rpc::Result<BuiltImage> {
	Box::pin(crate::server::images::complete_image_upload(
		cx, job, attempt, manifest,
	))
	.await
}

/// Extends the lease on a job this worker holds, and says whether to stop.
///
/// # Errors
///
/// `NotFound` (`job_not_held`) for a job it doesn't hold, including one
/// whose lease ran out.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::mutation]
pub async fn renew(cx: &rpc::MutationCx, job: Uuid) -> rpc::Result<Renewed> {
	crate::server::workers::renew(cx, job).await
}

/// Appends lines to a job's log: chunk `seq` of `attempt`, from 0, in
/// order. Sending a chunk again with the same lines is accepted.
///
/// # Arguments
///
/// - `lines`: at most 1,000 lines and 64 KiB; a line over 4 KiB is cut.
///
/// # Errors
///
/// `NotFound` (`job_not_held`) for a job it doesn't hold; `Invalid`
/// (`log_out_of_order`) for a `seq` that isn't the next; `Conflict`
/// (`log_chunk_conflict`) for a chunk sent again with other lines.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::action]
pub async fn append_log(
	cx: &rpc::ActionCx,
	job: Uuid,
	attempt: u32,
	seq: u32,
	lines: Vec<String>,
) -> rpc::Result<()> {
	crate::server::workers::append_log(cx, job, attempt, seq, lines).await
}

/// Reports how a job ended. The same outcome again is accepted and changes
/// nothing; a different one is refused. A worker whose lease ran out on a
/// release may still send the outcome it saved: the control plane was
/// waiting to learn it.
///
/// A build's outcome is held to its bounds, whatever the worker sent: at
/// most [`MAX_BUILD_STEPS`] steps, [`MAX_BUILD_MIGRATIONS`] migrations, and
/// [`MAX_BUILD_PROCESSES`] processes, every name, checksum, command word,
/// argument, and path cut to [`MAX_BUILD_TEXT`] bytes; the last step kept
/// says when any were left out.
///
/// # Errors
///
/// `NotFound` (`job_not_held`) for a job the worker doesn't hold or held;
/// `Conflict` (`outcome_conflict`) for an outcome other than the one
/// recorded; `Invalid` (`outcome_kind`) for an outcome of another kind of
/// job.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::mutation]
pub async fn finish(
	cx: &rpc::MutationCx,
	job: Uuid,
	attempt: u32,
	outcome: JobOutcome,
) -> rpc::Result<Finished> {
	Box::pin(crate::server::workers::finish(cx, job, attempt, outcome)).await
}

/// A cluster worker's report of what its cluster runs for one environment,
/// with recent log lines (at most 500). `environment_status` shows the
/// newest; `runtime_logs` keeps the lines.
///
/// # Errors
///
/// `Forbidden` (`cluster_worker_required`) for a build worker; `NotFound`
/// (`environment_not_found`) for an environment not placed on its cluster.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::action]
pub async fn report_status(
	cx: &rpc::ActionCx,
	environment: Uuid,
	observed: RuntimeValue<Observed>,
	#[serde(default)] logs: Vec<RuntimeValue<LogLine>>,
) -> rpc::Result<StatusReceived> {
	crate::server::workers::report_status(cx, environment, observed, logs).await
}

/// One environment's observed status and recent log lines inside a
/// [`report_status_batch`] call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StatusBatchItem {
	pub environment: Uuid,
	pub observed: RuntimeValue<Observed>,
	#[serde(default)]
	pub logs: Vec<RuntimeValue<LogLine>>,
}

/// What [`report_status_batch`] kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusBatchReport {
	/// Environments accepted and persisted.
	pub reported: u32,
	/// Environments skipped because they are no longer placed on this cluster
	/// (or are being removed).
	pub skipped: u32,
	/// Per-environment acceptance receipts in order, so the worker can advance
	/// its log cursors accurately when an organisation hits its log cap.
	#[serde(default)]
	pub items: Vec<StatusReceived>,
	/// Environments skipped because they are no longer placed on this cluster,
	/// so the worker can untrack them immediately.
	#[serde(default)]
	pub unknown: Vec<Uuid>,
}

/// A cluster worker's batched report of what its cluster runs for up to
/// [`MAX_STATUS_BATCH`] environments at once, persisting status updates,
/// metering deltas, and runtime log chunks in a single transaction.
///
/// # Errors
///
/// `Forbidden` (`cluster_worker_required`) for a build worker; `Invalid`
/// (`batch_too_large`, `log_too_large`, `environment_mismatch`) for malformed
/// items.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::action]
pub async fn report_status_batch(
	cx: &rpc::ActionCx,
	items: Vec<StatusBatchItem>,
) -> rpc::Result<StatusBatchReport> {
	crate::server::workers::report_status_batch(cx, items).await
}

/// An environment placed on a cluster, returned to that cluster's worker on
/// startup so status reporting, runtime logs, and compute metering resume
/// immediately after a worker restart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClusterEnvironment {
	/// The environment's organisation, project, and environment slugs and IDs.
	pub environment: RuntimeValue<EnvironmentRef>,
}

/// Environments currently placed on the calling cluster worker's cluster,
/// ordered by environment ID. Pass `after` (the last returned environment ID)
/// and `limit` (clamped to `1..=5_000`) to paginate; omit both to return every
/// placed, non-removing environment in batched queries.
///
/// # Errors
///
/// `Forbidden` (`cluster_worker_required`) for a build worker.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "workers")]
#[rpc::query]
pub async fn cluster_environments(
	cx: &rpc::QueryCx,
	#[serde(default)] after: Option<Uuid>,
	#[serde(default)] limit: Option<u32>,
) -> rpc::Result<Vec<ClusterEnvironment>> {
	crate::server::workers::cluster_environments(cx, after, limit).await
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_long_step_name_is_cut_within_the_bound_it_names() {
		let ellipsis = '…';

		// ASCII: 600 bytes become 497 and the 3-byte ellipsis, exactly the
		// bound and never a byte past it.
		let ascii = cut(&"x".repeat(MAX_BUILD_STEP_NAME + 100));
		assert_eq!(ascii.len(), MAX_BUILD_STEP_NAME);
		assert_eq!(
			ascii,
			format!("{}…", "x".repeat(MAX_BUILD_STEP_NAME - ellipsis.len_utf8()))
		);

		// A name at or inside the bound is kept whole.
		for length in [MAX_BUILD_STEP_NAME - 1, MAX_BUILD_STEP_NAME] {
			let name = "y".repeat(length);
			assert_eq!(cut(&name), name);
		}

		// Three bytes a character: the boundary retreats to a character, and
		// the ellipsis still fits inside the bound.
		let wide = cut(&"日".repeat(300));
		assert_eq!(
			wide,
			format!(
				"{}…",
				"日".repeat((MAX_BUILD_STEP_NAME - ellipsis.len_utf8()) / 3)
			)
		);
		assert!(wide.len() <= MAX_BUILD_STEP_NAME, "{}", wide.len());

		// Two bytes a character, an odd bound: the same, one byte further in.
		let accented = cut(&"é".repeat(400));
		assert_eq!(
			accented,
			format!(
				"{}…",
				"é".repeat((MAX_BUILD_STEP_NAME - ellipsis.len_utf8()) / 2)
			)
		);
		assert!(accented.len() <= MAX_BUILD_STEP_NAME, "{}", accented.len());
	}

	#[test]
	fn a_build_outcome_keeps_its_steps_inside_their_bounds() {
		let steps: Vec<BuildStep> = (0..=MAX_BUILD_STEPS)
			.map(|n| BuildStep {
				name: format!("{n}{}", "z".repeat(MAX_BUILD_STEP_NAME)),
				millis: 0,
				cached_percent: None,
			})
			.collect();
		let BuildOutcome::Failed { steps, .. } = BuildOutcome::Failed {
			reason: "boom".to_owned(),
			steps,
		}
		.bounded() else {
			panic!("a failed build stays failed");
		};

		assert_eq!(steps.len(), MAX_BUILD_STEPS);
		assert!(
			steps
				.iter()
				.all(|step| step.name.len() <= MAX_BUILD_STEP_NAME)
		);
		assert!(
			steps
				.last()
				.expect("a last step")
				.name
				.contains("more steps not kept")
		);
	}

	#[test]
	fn a_build_outcome_within_its_bounds_is_kept_exactly() {
		let digest = || Digest::parse(&format!("sha256:{}", "3a".repeat(32))).expect("a digest");
		let outcome = BuildOutcome::Succeeded(BuildServerOutput {
			image: BuiltImage {
				repository: "registry.example.test/notes/server".to_owned(),
				digest: digest(),
			},
			processes: vec![ProcessFacts {
				name: "app".to_owned(),
				image: None,
				command: vec!["/app/server".to_owned()],
				args: vec!["--listen".to_owned()],
				port: 8080,
				ready_path: "/readyz".to_owned(),
				live_path: "/healthz".to_owned(),
			}],
			web_assets: Some(WebAssets::Offloaded(Box::new(OffloadedWebAssets {
				prefix: "/pkg".to_owned(),
				manifest_digest: format!("sha256:{}", "3a".repeat(32)),
				file_count: 3,
				total_bytes: 900,
				location: Some("s3://assets/notes".to_owned()),
			}))),
			migrations: vec![MigrationFingerprint {
				name: "0001_notes".to_owned(),
				checksum: "cafe".to_owned(),
			}],
			steps: vec![BuildStep {
				name: "cargo build".to_owned(),
				millis: 1_200,
				cached_percent: Some(80),
			}],
			verification: None,
		});

		assert_eq!(outcome.clone().bounded(), outcome);
	}

	#[test]
	fn a_build_outcome_keeps_its_whole_report_inside_its_bounds() {
		let long = "x".repeat(MAX_BUILD_TEXT * 2);
		let migrations: Vec<MigrationFingerprint> = (0..=MAX_BUILD_MIGRATIONS)
			.map(|n| MigrationFingerprint {
				name: format!("{n:06}_{long}"),
				checksum: format!("{n:064}{long}"),
			})
			.collect();
		let processes: Vec<ProcessFacts> = (0..=MAX_BUILD_PROCESSES)
			.map(|n| ProcessFacts {
				name: format!("{n}_{long}"),
				image: Some(BuiltImage {
					repository: format!("{n}_{long}"),
					digest: Digest::parse(&format!("sha256:{}", "3a".repeat(32)))
						.expect("a digest"),
				}),
				command: vec![format!("/app/{n}/{long}")],
				args: vec![format!("--listen={long}")],
				port: 8080,
				ready_path: format!("/ready{n}/{long}"),
				live_path: format!("/live{n}/{long}"),
			})
			.collect();
		let steps: Vec<BuildStep> = (0..=MAX_BUILD_STEPS)
			.map(|n| BuildStep {
				name: format!("{n}_{long}"),
				millis: 0,
				cached_percent: None,
			})
			.collect();

		let BuildOutcome::Succeeded(output) = BuildOutcome::Succeeded(BuildServerOutput {
			image: BuiltImage {
				repository: format!("registry/{long}"),
				digest: Digest::parse(&format!("sha256:{}", "3a".repeat(32))).expect("a digest"),
			},
			processes,
			web_assets: Some(WebAssets::InImage {
				path: format!("/pkg/{long}"),
			}),
			migrations,
			steps,
			verification: None,
		})
		.bounded() else {
			panic!("a succeeded build stays succeeded");
		};

		// The first migrations, in the order they apply: the schema check
		// reads the report's start against the database's history, and each
		// name and checksum is cut, not dropped.
		assert_eq!(output.migrations.len(), MAX_BUILD_MIGRATIONS);
		assert_eq!(
			output.migrations[0],
			MigrationFingerprint {
				name: cut_to(&format!("000000_{long}"), MAX_BUILD_TEXT),
				checksum: cut_to(&format!("{}{long}", "0".repeat(64)), MAX_BUILD_TEXT),
			}
		);
		assert!(
			output
				.migrations
				.iter()
				.all(|migration| migration.name.len() <= MAX_BUILD_TEXT
					&& migration.checksum.len() <= MAX_BUILD_TEXT)
		);

		// The first processes, with every text cut and every number kept.
		assert_eq!(output.processes.len(), MAX_BUILD_PROCESSES);
		assert!(
			output
				.processes
				.iter()
				.enumerate()
				.all(
					|(n, process)| process.name == cut_to(&format!("{n}_{long}"), MAX_BUILD_TEXT)
						&& process.command
							== vec![cut_to(&format!("/app/{n}/{long}"), MAX_BUILD_TEXT)]
						&& process.args
							== vec![cut_to(&format!("--listen={long}"), MAX_BUILD_TEXT)]
						&& process.port == 8080
						&& process.image.as_ref().expect("an image").repository.len()
							<= MAX_BUILD_TEXT
				)
		);

		assert!(output.image.repository.len() <= MAX_BUILD_TEXT);
		assert!(matches!(
			&output.web_assets,
			Some(WebAssets::InImage { path }) if path.len() <= MAX_BUILD_TEXT
		));

		// The steps keep their own bounds, as before.
		assert_eq!(output.steps.len(), MAX_BUILD_STEPS);
	}

	#[test]
	fn a_failed_build_keeps_its_reason_inside_the_bound() {
		let BuildOutcome::Failed { reason, steps } = BuildOutcome::Failed {
			reason: format!(
				"boom {}\n\n{}",
				"x".repeat(MAX_PUBLISH_REASON),
				"y".repeat(500)
			),
			steps: Vec::new(),
		}
		.bounded() else {
			panic!("a failed build stays failed");
		};

		assert!(reason.len() <= MAX_PUBLISH_REASON, "{}", reason.len());
		assert!(reason.starts_with("boom "), "{reason}");
		assert!(!reason.contains('\n'), "{reason}");
		assert!(steps.is_empty());
	}

	#[test]
	fn only_a_well_formed_key_parses() {
		let lookup = "0123456789ab";
		let secret = "e".repeat(WORKER_SECRET_LEN);
		let value = format!("lkw_{lookup}_{secret}");
		let parsed = WorkerKeyValue::parse(&value).expect("a key");
		assert_eq!(parsed.lookup, lookup);
		assert!(!format!("{parsed:?}").contains(&secret));

		for bad in [
			format!("lkc_{lookup}_{secret}"),
			format!("lkw_{lookup}{secret}"),
			format!("lkw_{}_{secret}", "0123456789AB"),
			format!("lkw_{lookup}_{secret}0"),
		] {
			assert!(WorkerKeyValue::parse(&bad).is_none(), "{bad}");
		}

		assert!(is_pairing_code(&format!("lkp_{}", "a".repeat(32))));
		assert!(!is_pairing_code(&format!("lkp_{}", "a".repeat(31))));
		assert!(!is_pairing_code(&format!("lkw_{}", "a".repeat(32))));
	}

	#[test]
	fn capabilities_are_checked_sorted_and_deduplicated() {
		assert_eq!(
			check_capabilities(vec![
				"linux-x86_64".into(),
				"docker".into(),
				"docker".into()
			]),
			Ok(vec!["docker".into(), "linux-x86_64".into()])
		);
		assert!(check_capabilities(vec!["Linux".into()]).is_err());
		assert!(check_capabilities(vec![String::new()]).is_err());
		assert!(check_capabilities((0..40).map(|n| format!("c{n}")).collect()).is_err());
	}

	#[test]
	fn outcomes_name_their_job_kind() {
		let outcome = JobOutcome::Release(ReleaseOutcome::Applied);
		assert_eq!(outcome.kind(), JobKind::Release);
		assert_eq!(
			serde_json::to_value(&outcome).unwrap(),
			serde_json::json!({ "kind": "release", "result": "applied" })
		);
	}
}
