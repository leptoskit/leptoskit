//! Hosted over-the-air updates on LeptosKit Cloud:
//!
//! 1. **`CodePush` Wasm bundles** (iOS, Android, macOS, Linux, Windows) served
//!    under `/_leptoskit/codepush/<org>/<project>/<env>` with streaming `200 OK`
//!    responses (zero redirects) and compact `LKD2` binary deltas.
//! 2. **Full native desktop auto-updates** (macOS, Windows, Linux) served under
//!    `/_leptoskit/updates/<org>/<project>/<env>` with signed manifests,
//!    Electron-style `/check/{target}/{current_version}` endpoints, per-OS
//!    signature enforcement (macOS and Windows signed by default; Linux
//!    optional), `LKD2` binary deltas, and `307` redirects to presigned object
//!    storage URLs for direct HTTP `Range` resume.
//! 3. **Automatic version retention & cleanup** per environment, sweeping
//!    expired uncommitted uploads and superseded release artifacts.

use std::collections::BTreeMap;

use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use crate::archive::Digest;
use crate::deployments::UploadTicket;

/// Public route prefix for LeptosKit Cloud-hosted `CodePush` channels.
pub const CODEPUSH_PATH_PREFIX: &str = "/_leptoskit/codepush";

/// Public route prefix for LeptosKit Cloud-hosted native desktop auto-updates.
pub const NATIVE_UPDATES_PATH_PREFIX: &str = "/_leptoskit/updates";

/// Maximum `CodePush` `.lkb` or delta upload accepted by the control plane (128 MiB).
pub const MAX_CODEPUSH_UPLOAD_BYTES: u64 = 128 * 1024 * 1024;

/// Maximum native desktop installer/archive or binary delta upload (512 MiB).
pub const MAX_NATIVE_UPLOAD_BYTES: u64 = 512 * 1024 * 1024;

/// Default number of previous releases retained per channel before cleanup.
pub const DEFAULT_KEEP_PREVIOUS: u32 = 2;

/// Canonical `CodePush` registry base URL for an environment on `origin`.
#[must_use]
pub fn codepush_base_url(origin: &str, org: &str, project: &str, env: &str) -> String {
	format!(
		"{}{CODEPUSH_PATH_PREFIX}/{org}/{project}/{env}",
		origin.trim_end_matches('/')
	)
}

/// Canonical native auto-updater feed base URL for an environment on `origin`.
#[must_use]
pub fn native_updates_base_url(origin: &str, org: &str, project: &str, env: &str) -> String {
	format!(
		"{}{NATIVE_UPDATES_PATH_PREFIX}/{org}/{project}/{env}",
		origin.trim_end_matches('/')
	)
}

/// Canonical download URL for a native release artifact on `origin`.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn native_artifact_url(
	origin: &str,
	org: &str,
	project: &str,
	env: &str,
	channel: &str,
	version: &str,
	target: &str,
	filename: &str,
) -> String {
	format!(
		"{}/{channel}/{version}/artifacts/{target}/{filename}",
		native_updates_base_url(origin, org, project, env)
	)
}

/// Canonical download URL for a native release `LKD2` binary delta on `origin`.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn native_delta_url(
	origin: &str,
	org: &str,
	project: &str,
	env: &str,
	channel: &str,
	version: &str,
	target: &str,
	filename: &str,
) -> String {
	format!(
		"{}/{channel}/{version}/deltas/{target}/{filename}",
		native_updates_base_url(origin, org, project, env)
	)
}

/// What kind of update object a presigned upload carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateUploadKind {
	/// A packed `.lkb` `CodePush` bundle container.
	CodepushBundle,
	/// A `.lkdelta` or `.jsondelta` `CodePush` patch file.
	CodepushDelta,
	/// A full native desktop release artifact (`.tar.gz`, `.zip`, `.dmg`, `.exe`, `.msi`, `AppImage`, etc.).
	NativeArtifact,
	/// A compact `LKD2` binary delta patching an older native desktop artifact.
	NativeDelta,
}

impl UpdateUploadKind {
	/// Stable lowercase wire identifier stored in the database.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::CodepushBundle => "codepush-bundle",
			Self::CodepushDelta => "codepush-delta",
			Self::NativeArtifact => "native-artifact",
			Self::NativeDelta => "native-delta",
		}
	}

	/// Maximum allowed byte size for this upload kind.
	#[must_use]
	pub const fn max_bytes(self) -> u64 {
		match self {
			Self::CodepushBundle | Self::CodepushDelta => MAX_CODEPUSH_UPLOAD_BYTES,
			Self::NativeArtifact | Self::NativeDelta => MAX_NATIVE_UPLOAD_BYTES,
		}
	}
}

/// A presigned upload slot returned by [`begin_update_upload`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BeganUpdateUpload {
	/// Server-assigned upload ID referenced when publishing the release.
	pub upload_id: Uuid,
	/// Presigned `PUT` request bound to the object's size and SHA-256.
	pub ticket: UploadTicket,
}

/// A pre-uploaded delta attached to a `CodePush` release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CodepushDeltaInput {
	/// Filename under `deltas/`, e.g. `<base_sha256>.lkdelta` or `<base_sha256>.jsondelta`.
	pub filename: String,
	/// Upload ID returned by [`begin_update_upload`] with [`UpdateUploadKind::CodepushDelta`].
	pub upload_id: Uuid,
}

/// Summary of a hosted `CodePush` release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CodepushReleaseSummary {
	pub id: Uuid,
	pub environment: String,
	pub app: String,
	pub channel: String,
	pub version: String,
	pub build: u64,
	pub release_dir: String,
	pub bundle_hash: String,
	pub bundle_size: u64,
	pub mandatory: bool,
	pub delta_count: u32,
	pub active: bool,
	/// Base URL to put in `[codepush] server` in `leptoskit.toml`.
	pub server_url: String,
	/// Direct URL to this channel's `index.json`.
	pub index_url: String,
	pub created_at: Timestamp,
}

/// Whether a native release object is a full artifact or a binary delta.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NativeObjectKind {
	Artifact,
	Delta,
}

/// A pre-uploaded or externally hosted (e.g. GitHub Releases) artifact or
/// binary delta attached to a native desktop release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NativeReleaseObjectInput {
	pub kind: NativeObjectKind,
	/// Target triple key (e.g. `macos-aarch64`, `windows-x86_64`, `linux-x86_64`).
	pub target: String,
	/// Safe filename served under `/artifacts/{target}/{filename}` or `/deltas/{target}/{filename}`.
	pub filename: String,
	/// Upload ID returned by [`begin_update_upload`] when stored in LeptosKit
	/// Cloud object storage. Mutually exclusive with `external_url`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub upload_id: Option<Uuid>,
	/// External download URL (for example a GitHub Releases asset URL) that
	/// LeptosKit Cloud forwards desktop clients to via `307 Temporary Redirect`
	/// with zero Cloud storage or egress usage. Mutually exclusive with
	/// `upload_id`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub external_url: Option<String>,
}

/// Summary of a hosted native desktop release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NativeReleaseSummary {
	pub id: Uuid,
	pub environment: String,
	pub channel: String,
	pub version: String,
	pub notes: String,
	pub mandatory: bool,
	pub minimum_version: Option<String>,
	pub rollout_percent: u8,
	pub signed: bool,
	pub targets: Vec<String>,
	pub active: bool,
	/// Base feed URL served by LeptosKit Cloud (`/_leptoskit/updates/{org}/{project}/{env}`).
	pub feed_url: String,
	/// Direct URL to the channel's signed `manifest.json`.
	pub manifest_url: String,
	pub created_at: Timestamp,
}

/// Automatic retention policy governing old update cleanup for an environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpdateRetentionSummary {
	pub environment: String,
	/// Previous `CodePush` releases retained per `(app, channel)` beyond the active one.
	pub codepush_keep_previous: u32,
	/// Previous native desktop releases retained per channel beyond the active one.
	pub native_keep_previous: u32,
	pub updated_at: Timestamp,
}

/// Result of pruning old `CodePush` or native desktop releases.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpdatePruneSummary {
	pub removed_releases: u32,
	pub removed_objects: u32,
	pub bytes_reclaimed: u64,
}

/// Reserves a presigned object-storage `PUT` slot for a `CodePush` bundle,
/// `CodePush` delta, native desktop artifact, or native binary delta.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "updates")]
#[rpc::action]
pub async fn begin_update_upload(
	cx: &rpc::ActionCx,
	organization: String,
	project: String,
	environment: String,
	kind: UpdateUploadKind,
	digest: Digest,
	size: u64,
) -> rpc::Result<BeganUpdateUpload> {
	crate::server::updates::begin_update_upload(
		cx,
		crate::server::updates::BeginUpdateUploadArgs {
			organization,
			project,
			environment,
			kind,
			digest,
			size,
		},
	)
	.await
}

/// Publishes a signed `CodePush` Wasm release (and optional `LKD2`/JSON deltas)
/// to LeptosKit Cloud for an environment.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "updates")]
#[rpc::action]
#[allow(clippy::too_many_arguments)]
pub async fn publish_codepush_release(
	cx: &rpc::ActionCx,
	organization: String,
	project: String,
	environment: String,
	app: String,
	channel: String,
	version: String,
	build: u64,
	bundle_upload_id: Uuid,
	index_json: String,
	signature_json: String,
	#[serde(default)] mandatory: bool,
	#[serde(default)] deltas: Vec<CodepushDeltaInput>,
	#[serde(default)] approvals: BTreeMap<String, String>,
) -> rpc::Result<CodepushReleaseSummary> {
	Box::pin(crate::server::updates::publish_codepush_release(
		cx,
		crate::server::updates::PublishCodepushArgs {
			organization,
			project,
			environment,
			app,
			channel,
			version,
			build,
			bundle_upload_id,
			index_json,
			signature_json,
			mandatory,
			deltas,
			approvals,
		},
	))
	.await
}

/// Lists hosted `CodePush` releases for an environment (optionally filtered by
/// `app` and `channel`), newest first.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "updates")]
#[rpc::query]
pub async fn codepush_releases(
	cx: &rpc::QueryCx,
	organization: String,
	project: String,
	environment: String,
	#[serde(default)] app: Option<String>,
	#[serde(default)] channel: Option<String>,
	#[serde(default)] limit: Option<u32>,
) -> rpc::Result<Vec<CodepushReleaseSummary>> {
	crate::server::updates::codepush_releases(
		cx,
		&organization,
		&project,
		&environment,
		app.as_deref(),
		channel.as_deref(),
		limit,
	)
	.await
}

/// Prunes superseded `CodePush` releases and deletes their backing objects from
/// object storage, keeping the active release plus `keep_previous` older ones.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "updates")]
#[rpc::action]
pub async fn prune_codepush_releases(
	cx: &rpc::ActionCx,
	organization: String,
	project: String,
	environment: String,
	app: String,
	channel: String,
	#[serde(default)] keep_previous: Option<u32>,
) -> rpc::Result<UpdatePruneSummary> {
	Box::pin(crate::server::updates::prune_codepush_releases(
		cx,
		&organization,
		&project,
		&environment,
		&app,
		&channel,
		keep_previous,
	))
	.await
}

/// Publishes a native desktop auto-updater release (signed manifest + verified
/// platform artifacts and `LKD2` binary deltas) to LeptosKit Cloud.
///
/// Enforces signed artifacts and manifest signatures for macOS and Windows
/// targets while allowing unsigned Linux targets.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "updates")]
#[rpc::action]
#[allow(clippy::too_many_arguments)]
pub async fn publish_native_release(
	cx: &rpc::ActionCx,
	organization: String,
	project: String,
	environment: String,
	channel: String,
	manifest_json: String,
	objects: Vec<NativeReleaseObjectInput>,
) -> rpc::Result<NativeReleaseSummary> {
	Box::pin(crate::server::updates::publish_native_release(
		cx,
		crate::server::updates::PublishNativeArgs {
			organization,
			project,
			environment,
			channel,
			manifest_json,
			objects,
		},
	))
	.await
}

/// Adjusts the staged rollout percentage or active status of a hosted native
/// desktop release.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "updates")]
#[rpc::mutation]
pub async fn set_native_release_rollout(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	environment: String,
	release_id: Uuid,
	rollout_percent: u8,
	#[serde(default)] active: Option<bool>,
) -> rpc::Result<NativeReleaseSummary> {
	crate::server::updates::set_native_release_rollout(
		cx,
		&organization,
		&project,
		&environment,
		release_id,
		rollout_percent,
		active,
	)
	.await
}

/// Lists hosted native desktop releases for an environment (optionally filtered
/// by `channel`), newest first.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "updates")]
#[rpc::query]
pub async fn native_releases(
	cx: &rpc::QueryCx,
	organization: String,
	project: String,
	environment: String,
	#[serde(default)] channel: Option<String>,
	#[serde(default)] limit: Option<u32>,
) -> rpc::Result<Vec<NativeReleaseSummary>> {
	crate::server::updates::native_releases(
		cx,
		&organization,
		&project,
		&environment,
		channel.as_deref(),
		limit,
	)
	.await
}

/// Returns the environment's automatic retention policy for old `CodePush` and
/// native desktop update releases.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "updates")]
#[rpc::query]
pub async fn update_retention(
	cx: &rpc::QueryCx,
	organization: String,
	project: String,
	environment: String,
) -> rpc::Result<UpdateRetentionSummary> {
	crate::server::updates::update_retention(cx, &organization, &project, &environment).await
}

/// Configures how many previous `CodePush` and native desktop releases LeptosKit
/// Cloud retains per channel before automatic background cleanup removes them.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "updates")]
#[rpc::mutation]
pub async fn set_update_retention(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	environment: String,
	codepush_keep_previous: u32,
	native_keep_previous: u32,
) -> rpc::Result<UpdateRetentionSummary> {
	crate::server::updates::set_update_retention(
		cx,
		&organization,
		&project,
		&environment,
		codepush_keep_previous,
		native_keep_previous,
	)
	.await
}

/// Prunes superseded native desktop releases and deletes their artifact and
/// binary-delta blobs from object storage.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "updates")]
#[rpc::action]
pub async fn prune_native_releases(
	cx: &rpc::ActionCx,
	organization: String,
	project: String,
	environment: String,
	channel: String,
	#[serde(default)] keep_previous: Option<u32>,
) -> rpc::Result<UpdatePruneSummary> {
	Box::pin(crate::server::updates::prune_native_releases(
		cx,
		&organization,
		&project,
		&environment,
		&channel,
		keep_previous,
	))
	.await
}
