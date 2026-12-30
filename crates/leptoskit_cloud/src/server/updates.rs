//! Server-side implementation of LeptosKit Cloud's hosted over-the-air update
//! endpoints, RPCs, signing enforcement, and automatic version retention
//! cleanup.
//!
//! Public CDN endpoints (mounted outside session/OAuth layers):
//! - `CodePush` (`200 OK` direct streaming, zero redirects — required by
//!   `leptoskit_codepush::installed` which enforces `max_redirects(0)`):
//!   - `GET /_leptoskit/codepush/{org}/{project}/{env}/{app}/{channel}/index.json`
//!   - `GET /_leptoskit/codepush/{org}/{project}/{env}/{app}/{channel}/{release}/release.lkb`
//!   - `GET /_leptoskit/codepush/{org}/{project}/{env}/{app}/{channel}/{release}/release.sig`
//!   - `GET /_leptoskit/codepush/{org}/{project}/{env}/{app}/{channel}/{release}/deltas/{file}`
//!   - `GET /_leptoskit/codepush/{org}/{project}/{env}/{app}/{channel}/{release}/approvals/{file}`
//! - Native Desktop Auto-Updater (`307 Temporary Redirect` to presigned object
//!   storage URLs for direct `Range` resume with zero control-plane RAM):
//!   - `GET /_leptoskit/updates/{org}/{project}/{env}/{channel}/manifest.json`
//!   - `GET /_leptoskit/updates/{org}/{project}/{env}/{channel}/check/{target}/{current_version}`
//!   - `GET /_leptoskit/updates/{org}/{project}/{env}/{channel}/{version}/artifacts/{target}/{filename}`
//!   - `GET /_leptoskit/updates/{org}/{project}/{env}/{channel}/{version}/deltas/{target}/{filename}`

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::extract::Path;
use leptoskit_axum::axum::extract::State;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::axum::http::header;
use leptoskit_axum::axum::response::IntoResponse;
use leptoskit_axum::axum::response::Response;
use leptoskit_axum::axum::routing::get;
use leptoskit_codepush::layout::ChannelIndex;
use leptoskit_codepush::layout::IMMUTABLE_CACHE_CONTROL;
use leptoskit_codepush::layout::INDEX_CACHE_CONTROL;
use leptoskit_codepush::signing::ReleaseSignature;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use leptoskit_plugin_updater::feed::TargetPlatformId;
use leptoskit_plugin_updater::signing::SignedReleaseManifest;
use leptoskit_plugin_updater::signing::SigningPolicy;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use super::Services;
use super::authorize;
use super::delta;
use super::organizations::Org;
use super::projects::environment;
use super::services;
use super::storage::Bucket;
use super::storage::Verification;
use super::storage::codepush_object_key;
use super::storage::native_update_object_key;
use crate::access::Permission;
use crate::archive::Digest;
use crate::deployments::UploadTicket;
use crate::tables::CodepushRelease;
use crate::tables::Environment;
use crate::tables::NativeAppRelease;
use crate::tables::NewCodepushRelease;
use crate::tables::NewNativeAppRelease;
use crate::tables::NewUpdateRetentionPolicy;
use crate::tables::NewUpdateUpload;
use crate::tables::Project;
use crate::tables::UpdateRetentionPolicy;
use crate::tables::UpdateUpload;
use crate::updates::BeganUpdateUpload;
use crate::updates::CODEPUSH_PATH_PREFIX;
use crate::updates::CodepushDeltaInput;
use crate::updates::CodepushReleaseSummary;
use crate::updates::DEFAULT_KEEP_PREVIOUS;
use crate::updates::NATIVE_UPDATES_PATH_PREFIX;
use crate::updates::NativeObjectKind;
use crate::updates::NativeReleaseObjectInput;
use crate::updates::NativeReleaseSummary;
use crate::updates::UpdatePruneSummary;
use crate::updates::UpdateRetentionSummary;
use crate::updates::UpdateUploadKind;
use crate::updates::codepush_base_url;
use crate::updates::native_updates_base_url;

/// Default listing size when `limit` is omitted.
const DEFAULT_LIST: u32 = 20;
/// Maximum listing size per call.
const MAX_LIST: u32 = 100;
/// Extra grace window before an uncommitted upload is eligible for sweeping.
const UPLOAD_GRACE: std::time::Duration = std::time::Duration::from_secs(600);

/// Metadata stored inside `deltas_json` and `objects_json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct StoredObjectRef {
	#[serde(default)]
	object_key: String,
	digest: String,
	size: u64,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	external_url: Option<String>,
}

/// Arguments for [`begin_update_upload`].
pub(crate) struct BeginUpdateUploadArgs {
	pub(crate) organization: String,
	pub(crate) project: String,
	pub(crate) environment: String,
	pub(crate) kind: UpdateUploadKind,
	pub(crate) digest: Digest,
	pub(crate) size: u64,
}

/// Arguments for [`publish_codepush_release`].
pub(crate) struct PublishCodepushArgs {
	pub(crate) organization: String,
	pub(crate) project: String,
	pub(crate) environment: String,
	pub(crate) app: String,
	pub(crate) channel: String,
	pub(crate) version: String,
	pub(crate) build: u64,
	pub(crate) bundle_upload_id: Uuid,
	pub(crate) index_json: String,
	pub(crate) signature_json: String,
	pub(crate) mandatory: bool,
	pub(crate) deltas: Vec<CodepushDeltaInput>,
	pub(crate) approvals: BTreeMap<String, String>,
}

/// Arguments for [`publish_native_release`].
pub(crate) struct PublishNativeArgs {
	pub(crate) organization: String,
	pub(crate) project: String,
	pub(crate) environment: String,
	pub(crate) channel: String,
	pub(crate) manifest_json: String,
	pub(crate) objects: Vec<NativeReleaseObjectInput>,
}

fn valid_segment(value: &str, max_len: usize) -> bool {
	!value.is_empty()
		&& value.len() <= max_len
		&& value != "."
		&& value != ".."
		&& !value.contains("..")
		&& value
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
}

fn is_hex_of_len(value: &str, expected_len: usize) -> bool {
	value.len() == expected_len && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn i64_to_u64(value: i64) -> u64 {
	u64::try_from(value).unwrap_or_default()
}

fn i64_to_u32(value: i64) -> u32 {
	u32::try_from(value).unwrap_or_default()
}

fn codepush_summary(
	origin: &str,
	org_slug: &str,
	project_slug: &str,
	env_name: &str,
	row: &CodepushRelease,
) -> CodepushReleaseSummary {
	let deltas: BTreeMap<String, StoredObjectRef> =
		serde_json::from_str(&row.deltas_json).unwrap_or_default();
	let server_url = codepush_base_url(origin, org_slug, project_slug, env_name);
	let index_url = format!("{server_url}/{}/{}/index.json", row.app, row.channel);
	CodepushReleaseSummary {
		id: row.id.into(),
		environment: env_name.to_owned(),
		app: row.app.clone(),
		channel: row.channel.clone(),
		version: row.version.clone(),
		build: i64_to_u64(row.build),
		release_dir: row.release_dir.clone(),
		bundle_hash: row.bundle_hash.clone(),
		bundle_size: i64_to_u64(row.bundle_size),
		mandatory: row.mandatory,
		delta_count: u32::try_from(deltas.len()).unwrap_or(u32::MAX),
		active: row.active,
		server_url,
		index_url,
		created_at: row.created_at,
	}
}

fn native_summary(
	origin: &str,
	org_slug: &str,
	project_slug: &str,
	env_name: &str,
	row: &NativeAppRelease,
) -> NativeReleaseSummary {
	let targets: Vec<String> = serde_json::from_str::<SignedReleaseManifest>(&row.manifest_json)
		.map(|signed| {
			signed
				.manifest
				.artifacts
				.keys()
				.map(|target| target.as_str().to_owned())
				.collect()
		})
		.unwrap_or_default();
	let feed_url = native_updates_base_url(origin, org_slug, project_slug, env_name);
	let manifest_url = format!("{feed_url}/{}/manifest.json", row.channel);
	NativeReleaseSummary {
		id: row.id.into(),
		environment: env_name.to_owned(),
		channel: row.channel.clone(),
		version: row.version.clone(),
		notes: row.notes.clone(),
		mandatory: row.mandatory,
		minimum_version: row.minimum_version.clone(),
		rollout_percent: u8::try_from(row.rollout_percent.clamp(0, 100)).unwrap_or(100),
		signed: row.signed,
		targets,
		active: row.active,
		feed_url,
		manifest_url,
		created_at: row.created_at,
	}
}

// -------------------------------------------------------------------------
// RPC: begin_update_upload
// -------------------------------------------------------------------------
#[derive(Clone, Serialize, Deserialize)]
struct ReserveUpdateUploadOp {
	organization: String,
	project: String,
	environment: String,
	kind: UpdateUploadKind,
	digest: Digest,
	size: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct ReservedUpdateUpload {
	upload_id: Uuid,
	object_key: String,
}

impl rpc::Operation for ReserveUpdateUploadOp {
	type Context = rpc::MutationCx;
	type Output = ReservedUpdateUpload;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "reserve_update_upload";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<ReservedUpdateUpload>> + Send {
		reserve_update_upload(cx, self)
	}
}

async fn reserve_update_upload(
	cx: &rpc::MutationCx,
	args: ReserveUpdateUploadArgs,
) -> rpc::Result<ReservedUpdateUpload> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		&args.organization,
		&args.project,
		Permission::Publish,
	)
	.await?;
	let env = environment(cx.tx(), &project, &args.environment).await?;

	if args.size == 0 {
		return Err(rpc::Error::invalid(
			"upload_empty: update artifact or delta cannot be empty",
		));
	}

	if args.size > args.kind.max_bytes() {
		return Err(rpc::Error::invalid(format!(
			"upload_too_large: exceeds the {} MiB limit for {}",
			args.kind.max_bytes() / 1024 / 1024,
			args.kind.as_str()
		)));
	}

	let services = services(cx.context())?;
	let ttl = services.shipping().settings.upload + UPLOAD_GRACE;
	let expires_at = leptoskit_db::now() + delta(ttl);

	let object_uuid = Uuid::now_v7();
	let org_uuid: Uuid = access.organization.id.into();

	let object_key = match args.kind {
		UpdateUploadKind::CodepushBundle | UpdateUploadKind::CodepushDelta => {
			codepush_object_key(org_uuid, object_uuid, &args.digest)
		}
		UpdateUploadKind::NativeArtifact | UpdateUploadKind::NativeDelta => {
			native_update_object_key(org_uuid, object_uuid, &args.digest)
		}
	};

	let size_i64 = i64::try_from(args.size)
		.map_err(|_| rpc::Error::invalid("upload_too_large: size overflows i64"))?;

	let inserted = NewUpdateUpload {
		organization_id: access.organization.id,
		project_id: project.id,
		environment_id: env.id,
		kind: args.kind.as_str().to_owned(),
		object_key: object_key.clone(),
		digest: args.digest.as_str().to_owned(),
		size: size_i64,
		committed: false,
		expires_at,
	}
	.insert(cx.tx())
	.await?;

	Ok(ReservedUpdateUpload {
		upload_id: inserted.id.into(),
		object_key,
	})
}

type ReserveUpdateUploadArgs = ReserveUpdateUploadOp;

pub(crate) async fn begin_update_upload(
	cx: &rpc::ActionCx,
	args: BeginUpdateUploadArgs,
) -> rpc::Result<BeganUpdateUpload> {
	let reserved = cx
		.mutate(ReserveUpdateUploadOp {
			organization: args.organization,
			project: args.project,
			environment: args.environment,
			kind: args.kind,
			digest: args.digest.clone(),
			size: args.size,
		})
		.await?;

	let services = services(cx.context())?;
	let shipping = services.shipping();
	let presigned = shipping.store.presign_put(
		Bucket::Sources,
		&reserved.object_key,
		args.size,
		&args.digest,
		shipping.settings.upload,
	)?;

	Ok(BeganUpdateUpload {
		upload_id: reserved.upload_id,
		ticket: UploadTicket {
			url: presigned.url,
			method: "PUT".to_owned(),
			headers: presigned.headers,
			expires_at: presigned.expires_at,
		},
	})
}

// -------------------------------------------------------------------------
// RPC: publish_codepush_release
// -------------------------------------------------------------------------
#[derive(Clone, Serialize, Deserialize)]
struct VerifiedUploadRow {
	id: Uuid,
	kind: String,
	object_key: String,
	digest: String,
	size: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct LoadUploadsOp {
	organization: String,
	project: String,
	environment: String,
	upload_ids: Vec<Uuid>,
}

impl rpc::Operation for LoadUploadsOp {
	type Context = rpc::QueryCx;
	type Output = Vec<VerifiedUploadRow>;

	const KIND: rpc::Kind = rpc::Kind::Query;
	const NAME: &'static str = "load_update_uploads";

	fn run(
		self,
		cx: &rpc::QueryCx,
	) -> impl Future<Output = rpc::Result<Vec<VerifiedUploadRow>>> + Send {
		load_uploads(cx, self)
	}
}

async fn load_uploads(
	cx: &rpc::QueryCx,
	args: LoadUploadsOp,
) -> rpc::Result<Vec<VerifiedUploadRow>> {
	let (_, project) = authorize::project(
		cx.db(),
		cx.context(),
		&args.organization,
		&args.project,
		Permission::Publish,
	)
	.await?;
	let env = environment(cx.db(), &project, &args.environment).await?;
	let env_id = env.id;

	let mut out = Vec::with_capacity(args.upload_ids.len());

	for id in args.upload_ids {
		let row = UpdateUpload::query()
			.filter(|u| u.id.eq(Id::<UpdateUpload>::from_uuid(id)) & u.environment_id.eq(env_id))
			.first(cx.db())
			.await?
			.ok_or_else(|| {
				rpc::Error::not_found(format!(
					"upload_not_found: update upload {id} not found in `{}`",
					env.name
				))
			})?;

		if row.committed {
			return Err(rpc::Error::conflict(format!(
				"upload_already_used: update upload {id} was already published"
			)));
		}

		out.push(VerifiedUploadRow {
			id,
			kind: row.kind,
			object_key: row.object_key,
			digest: row.digest,
			size: i64_to_u64(row.size),
		});
	}

	Ok(out)
}

async fn verify_uploaded_objects(
	services: &Services,
	uploads: &[VerifiedUploadRow],
) -> rpc::Result<()> {
	let store = &services.shipping().store;

	for upload in uploads {
		let digest = Digest::parse(&upload.digest)
			.map_err(|_| rpc::Error::server("stored upload digest malformed"))?;

		match store
			.verify(Bucket::Sources, &upload.object_key, upload.size, &digest)
			.await?
		{
			Verification::Matches => {}
			Verification::Missing => {
				return Err(rpc::Error::not_found(format!(
					"upload_missing: object for upload {} has not been uploaded yet",
					upload.id
				)));
			}
			Verification::Mismatch(_) => {
				let _ = store.delete(Bucket::Sources, &upload.object_key).await;
				return Err(rpc::Error::conflict(format!(
					"upload_mismatch: uploaded bytes for {} do not match promised size/SHA-256",
					upload.id
				)));
			}
		}
	}

	Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
struct CommitCodepushOp {
	organization: String,
	project: String,
	environment: String,
	app: String,
	channel: String,
	version: String,
	build: u64,
	release_dir: String,
	bundle_hash: String,
	bundle_object_key: String,
	bundle_size: u64,
	mandatory: bool,
	index_json: String,
	signature_json: String,
	deltas_json: String,
	approvals_json: Option<String>,
	upload_ids: Vec<Uuid>,
}

impl rpc::Operation for CommitCodepushOp {
	type Context = rpc::MutationCx;
	type Output = CodepushReleaseSummary;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "commit_codepush_release";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<CodepushReleaseSummary>> + Send {
		commit_codepush(cx, self)
	}
}

async fn commit_codepush(
	cx: &rpc::MutationCx,
	args: CommitCodepushOp,
) -> rpc::Result<CodepushReleaseSummary> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		&args.organization,
		&args.project,
		Permission::Publish,
	)
	.await?;
	let env = environment(cx.tx(), &project, &args.environment).await?;
	let env_id = env.id;
	let build_i64 = i64::try_from(args.build)
		.map_err(|_| rpc::Error::invalid("invalid_build: build number overflows i64"))?;
	let bundle_size_i64 = i64::try_from(args.bundle_size)
		.map_err(|_| rpc::Error::invalid("invalid_size: bundle size overflows i64"))?;

	// Reject duplicate (environment, app, channel, version, build).
	let existing = CodepushRelease::query()
		.filter(|row| {
			row.environment_id.eq(env_id)
				& row.app.eq(args.app.as_str())
				& row.channel.eq(args.channel.as_str())
				& row.version.eq(args.version.as_str())
				& row.build.eq(build_i64)
		})
		.first(cx.tx())
		.await?;

	if existing.is_some() {
		return Err(rpc::Error::conflict(format!(
			"release_exists: CodePush release {} on {}/{} already exists",
			args.release_dir, args.app, args.channel
		)));
	}

	// Mark prior active releases on this (environment, app, channel) inactive.
	let active_rows = CodepushRelease::query()
		.filter(|row| {
			row.environment_id.eq(env_id)
				& row.app.eq(args.app.as_str())
				& row.channel.eq(args.channel.as_str())
				& row.active.eq(true)
		})
		.all(cx.tx())
		.await?;

	for mut prior in active_rows {
		prior.active = false;
		prior.save(cx.tx()).await?;
	}

	// Mark uploads committed so the sweeper preserves them.
	for id in &args.upload_ids {
		let mut upload = UpdateUpload::query()
			.filter(|u| u.id.eq(Id::<UpdateUpload>::from_uuid(*id)) & u.environment_id.eq(env_id))
			.first(cx.tx())
			.await?
			.ok_or_else(|| rpc::Error::not_found(format!("upload_not_found: {id}")))?;

		if upload.committed {
			return Err(rpc::Error::conflict(format!(
				"upload_already_used: update upload {id} was already published"
			)));
		}

		upload.committed = true;
		upload.save(cx.tx()).await?;
	}

	let row = NewCodepushRelease {
		organization_id: access.organization.id,
		project_id: project.id,
		environment_id: env.id,
		app: args.app,
		channel: args.channel,
		version: args.version,
		build: build_i64,
		release_dir: args.release_dir,
		bundle_hash: args.bundle_hash,
		mandatory: args.mandatory,
		bundle_object_key: args.bundle_object_key,
		bundle_size: bundle_size_i64,
		index_json: args.index_json,
		signature_json: args.signature_json,
		deltas_json: args.deltas_json,
		approvals_json: args.approvals_json,
		active: true,
	}
	.insert(cx.tx())
	.await?;

	let services = services(cx.context())?;
	Ok(codepush_summary(
		services.origin(),
		&access.organization.slug,
		&project.slug,
		&env.name,
		&row,
	))
}

/// Validates and commits a staged `CodePush` release and its optional deltas
/// and approvals into LeptosKit Cloud.
pub(crate) async fn publish_codepush_release(
	cx: &rpc::ActionCx,
	args: PublishCodepushArgs,
) -> rpc::Result<CodepushReleaseSummary> {
	let mut all_ids = vec![args.bundle_upload_id];
	all_ids.extend(args.deltas.iter().map(|d| d.upload_id));

	// Authorize the caller on the target project/environment before inspecting
	// or validating the release payload.
	let uploads = cx
		.query(LoadUploadsOp {
			organization: args.organization.clone(),
			project: args.project.clone(),
			environment: args.environment.clone(),
			upload_ids: all_ids.clone(),
		})
		.await?;

	let index = validate_codepush_publish(&args)?;
	let (bundle, deltas_map) = resolve_codepush_uploads(&args, &uploads)?;

	let services = services(cx.context())?;
	verify_uploaded_objects(services, &uploads).await?;

	let bundle_digest = Digest::parse(&bundle.digest)
		.map_err(|_| rpc::Error::server("stored bundle digest malformed"))?;
	let release_dir = format!("{}+{}", args.version, args.build);
	let deltas_json = serde_json::to_string(&deltas_map)
		.map_err(|_| rpc::Error::server("serialize deltas map"))?;
	let approvals_json = if args.approvals.is_empty() {
		None
	} else {
		Some(
			serde_json::to_string(&args.approvals)
				.map_err(|_| rpc::Error::server("serialize approvals map"))?,
		)
	};

	Box::pin(cx.mutate(CommitCodepushOp {
		organization: args.organization,
		project: args.project,
		environment: args.environment,
		app: args.app,
		channel: args.channel,
		version: args.version,
		build: args.build,
		release_dir,
		bundle_hash: bundle_digest.hex().to_owned(),
		bundle_object_key: bundle.object_key,
		bundle_size: bundle.size,
		mandatory: args.mandatory || index.manifest.mandatory,
		index_json: args.index_json,
		signature_json: args.signature_json,
		deltas_json,
		approvals_json,
		upload_ids: all_ids,
	}))
	.await
}

fn validate_codepush_publish(args: &PublishCodepushArgs) -> rpc::Result<ChannelIndex> {
	if !valid_segment(&args.app, 128) {
		return Err(rpc::Error::invalid(
			"invalid_app: invalid CodePush app name",
		));
	}

	if !valid_segment(&args.channel, 128) {
		return Err(rpc::Error::invalid(
			"invalid_channel: invalid CodePush channel name",
		));
	}

	if semver::Version::parse(&args.version).is_err() {
		return Err(rpc::Error::invalid(format!(
			"invalid_version: `{}` is not a valid SemVer version",
			args.version
		)));
	}

	if args.index_json.len() > 2 * 1024 * 1024 {
		return Err(rpc::Error::invalid(
			"invalid_index: index_json exceeds 2 MiB",
		));
	}

	let index: ChannelIndex = serde_json::from_str(&args.index_json)
		.map_err(|error| rpc::Error::invalid(format!("invalid_index: {error}")))?;

	if index.manifest.app != args.app
		|| index.manifest.channel != args.channel
		|| index.manifest.version.to_string() != args.version
		|| index.manifest.build != args.build
	{
		return Err(rpc::Error::invalid(
			"index_mismatch: index.json manifest does not match app/channel/version/build",
		));
	}

	if index.signature.is_none() {
		return Err(rpc::Error::invalid(
			"signature_required: CodePush releases must carry a publisher signature",
		));
	}

	let _sig: ReleaseSignature = serde_json::from_str(&args.signature_json)
		.map_err(|error| rpc::Error::invalid(format!("invalid_signature: {error}")))?;

	validate_codepush_filenames(args)?;

	Ok(index)
}

fn validate_codepush_filenames(args: &PublishCodepushArgs) -> rpc::Result<()> {
	let mut seen_delta_names = BTreeSet::new();

	for delta in &args.deltas {
		if !valid_segment(&delta.filename, 200)
			|| !(delta.filename.ends_with(".lkdelta") || delta.filename.ends_with(".jsondelta"))
		{
			return Err(rpc::Error::invalid(format!(
				"invalid_delta: `{}` must be a safe `.lkdelta` or `.jsondelta` filename",
				delta.filename
			)));
		}

		if !seen_delta_names.insert(delta.filename.as_str()) {
			return Err(rpc::Error::invalid(format!(
				"duplicate_delta: `{}` listed twice",
				delta.filename
			)));
		}
	}

	for filename in args.approvals.keys() {
		let is_json = std::path::Path::new(filename)
			.extension()
			.is_some_and(|ext| ext.eq_ignore_ascii_case("json"));

		if !valid_segment(filename, 200) || !is_json {
			return Err(rpc::Error::invalid(format!(
				"invalid_approval: `{filename}` must be a safe `.json` filename"
			)));
		}
	}

	Ok(())
}

fn resolve_codepush_uploads(
	args: &PublishCodepushArgs,
	uploads: &[VerifiedUploadRow],
) -> rpc::Result<(VerifiedUploadRow, BTreeMap<String, StoredObjectRef>)> {
	let upload_by_id: BTreeMap<Uuid, &VerifiedUploadRow> =
		uploads.iter().map(|u| (u.id, u)).collect();

	let bundle = upload_by_id
		.get(&args.bundle_upload_id)
		.copied()
		.ok_or_else(|| rpc::Error::not_found("upload_not_found: bundle upload missing"))?;

	if bundle.kind != UpdateUploadKind::CodepushBundle.as_str() {
		return Err(rpc::Error::invalid(
			"wrong_upload_kind: bundle_upload_id must be a `codepush-bundle` upload",
		));
	}

	let mut deltas_map = BTreeMap::new();

	for delta in &args.deltas {
		let row = upload_by_id
			.get(&delta.upload_id)
			.copied()
			.ok_or_else(|| rpc::Error::not_found("upload_not_found: delta upload missing"))?;

		if row.kind != UpdateUploadKind::CodepushDelta.as_str() {
			return Err(rpc::Error::invalid(format!(
				"wrong_upload_kind: delta `{}` must be a `codepush-delta` upload",
				delta.filename
			)));
		}

		deltas_map.insert(
			delta.filename.clone(),
			StoredObjectRef {
				object_key: row.object_key.clone(),
				digest: row.digest.clone(),
				size: row.size,
				external_url: None,
			},
		);
	}

	Ok((bundle.clone(), deltas_map))
}

// -------------------------------------------------------------------------
// RPC: codepush_releases
// -------------------------------------------------------------------------
pub(crate) async fn codepush_releases(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	app: Option<&str>,
	channel: Option<&str>,
	limit: Option<u32>,
) -> rpc::Result<Vec<CodepushReleaseSummary>> {
	let (access, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	let env = environment(cx.db(), &project, environment_name).await?;
	let env_id = env.id;
	let cap = usize::try_from(limit.unwrap_or(DEFAULT_LIST).min(MAX_LIST)).unwrap_or(20);

	let mut rows = CodepushRelease::query()
		.filter(|row| row.environment_id.eq(env_id))
		.all(cx.db())
		.await?;
	rows.retain(|row| app.is_none_or(|a| row.app == a) && channel.is_none_or(|c| row.channel == c));
	rows.sort_by(|a, b| {
		b.created_at
			.cmp(&a.created_at)
			.then_with(|| b.build.cmp(&a.build))
	});
	rows.truncate(cap);

	let services = services(cx.context())?;
	Ok(rows
		.iter()
		.map(|row| {
			codepush_summary(
				services.origin(),
				&access.organization.slug,
				&project.slug,
				&env.name,
				row,
			)
		})
		.collect())
}

// -------------------------------------------------------------------------
// RPC: publish_native_release & set_native_release_rollout & native_releases
// -------------------------------------------------------------------------
#[derive(Clone, Serialize, Deserialize)]
struct CommitNativeOp {
	organization: String,
	project: String,
	environment: String,
	channel: String,
	version: String,
	notes: String,
	mandatory: bool,
	minimum_version: Option<String>,
	rollout_percent: u8,
	signed: bool,
	manifest_json: String,
	objects_json: String,
	upload_ids: Vec<Uuid>,
}

impl rpc::Operation for CommitNativeOp {
	type Context = rpc::MutationCx;
	type Output = NativeReleaseSummary;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "commit_native_release";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<NativeReleaseSummary>> + Send {
		commit_native(cx, self)
	}
}

async fn commit_native(
	cx: &rpc::MutationCx,
	args: CommitNativeOp,
) -> rpc::Result<NativeReleaseSummary> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		&args.organization,
		&args.project,
		Permission::Publish,
	)
	.await?;
	let env = environment(cx.tx(), &project, &args.environment).await?;
	let env_id = env.id;

	let existing = NativeAppRelease::query()
		.filter(|row| {
			row.environment_id.eq(env_id)
				& row.channel.eq(args.channel.as_str())
				& row.version.eq(args.version.as_str())
		})
		.first(cx.tx())
		.await?;

	if existing.is_some() {
		return Err(rpc::Error::conflict(format!(
			"release_exists: native release {} on channel `{}` already exists",
			args.version, args.channel
		)));
	}

	let active_rows = NativeAppRelease::query()
		.filter(|row| {
			row.environment_id.eq(env_id)
				& row.channel.eq(args.channel.as_str())
				& row.active.eq(true)
		})
		.all(cx.tx())
		.await?;

	for mut prior in active_rows {
		prior.active = false;
		prior.save(cx.tx()).await?;
	}

	for id in &args.upload_ids {
		let mut upload = UpdateUpload::query()
			.filter(|u| u.id.eq(Id::<UpdateUpload>::from_uuid(*id)) & u.environment_id.eq(env_id))
			.first(cx.tx())
			.await?
			.ok_or_else(|| rpc::Error::not_found(format!("upload_not_found: {id}")))?;

		if upload.committed {
			return Err(rpc::Error::conflict(format!(
				"upload_already_used: update upload {id} was already published"
			)));
		}

		upload.committed = true;
		upload.save(cx.tx()).await?;
	}

	let row = NewNativeAppRelease {
		organization_id: access.organization.id,
		project_id: project.id,
		environment_id: env.id,
		channel: args.channel,
		version: args.version,
		notes: args.notes,
		mandatory: args.mandatory,
		minimum_version: args.minimum_version,
		rollout_percent: i64::from(args.rollout_percent),
		signed: args.signed,
		manifest_json: args.manifest_json,
		objects_json: args.objects_json,
		active: true,
	}
	.insert(cx.tx())
	.await?;

	let services = services(cx.context())?;
	Ok(native_summary(
		services.origin(),
		&access.organization.slug,
		&project.slug,
		&env.name,
		&row,
	))
}

/// Validates a native desktop release manifest, enforces per-OS signing rules
/// (macOS and Windows signed by default; Linux optional), verifies uploaded
/// artifact/delta digests (or validated external HTTPS download URLs such as
/// GitHub Releases), and commits the release.
pub(crate) async fn publish_native_release(
	cx: &rpc::ActionCx,
	args: PublishNativeArgs,
) -> rpc::Result<NativeReleaseSummary> {
	let upload_ids: Vec<Uuid> = args
		.objects
		.iter()
		.filter_map(|obj| obj.upload_id)
		.collect();

	// Authorize the caller on the target project/environment before inspecting
	// or validating the release payload (even when all objects use external URLs).
	let uploads = cx
		.query(LoadUploadsOp {
			organization: args.organization.clone(),
			project: args.project.clone(),
			environment: args.environment.clone(),
			upload_ids: upload_ids.clone(),
		})
		.await?;

	let services = services(cx.context())?;
	let allow_http_external = services.origin().starts_with("http://");
	let (signed_manifest, rollout_percent, has_manifest_sig) =
		validate_native_publish(&args, allow_http_external)?;

	let objects_map = resolve_native_uploads(&args, &uploads, &signed_manifest.manifest)?;

	if !uploads.is_empty() {
		verify_uploaded_objects(services, &uploads).await?;
	}

	let objects_json = serde_json::to_string(&objects_map)
		.map_err(|_| rpc::Error::server("serialize native objects map"))?;
	let manifest = &signed_manifest.manifest;

	Box::pin(cx.mutate(CommitNativeOp {
		organization: args.organization,
		project: args.project,
		environment: args.environment,
		channel: args.channel,
		version: manifest.version.clone(),
		notes: manifest.notes.clone().unwrap_or_default(),
		mandatory: manifest.mandatory,
		minimum_version: manifest.minimum_version.clone(),
		rollout_percent,
		signed: has_manifest_sig,
		manifest_json: args.manifest_json,
		objects_json,
		upload_ids,
	}))
	.await
}

fn validate_native_publish(
	args: &PublishNativeArgs,
	allow_http_external: bool,
) -> rpc::Result<(SignedReleaseManifest, u8, bool)> {
	if !valid_segment(&args.channel, 64) {
		return Err(rpc::Error::invalid(
			"invalid_channel: invalid native update channel",
		));
	}

	if args.manifest_json.len() > 2 * 1024 * 1024 {
		return Err(rpc::Error::invalid(
			"invalid_manifest: manifest_json exceeds 2 MiB",
		));
	}

	let signed_manifest: SignedReleaseManifest = serde_json::from_str(&args.manifest_json)
		.map_err(|error| rpc::Error::invalid(format!("invalid_manifest: {error}")))?;
	let manifest = &signed_manifest.manifest;

	if manifest.channel.as_str() != args.channel {
		return Err(rpc::Error::invalid(format!(
			"channel_mismatch: manifest channel `{}` does not match `{}`",
			manifest.channel.as_str(),
			args.channel
		)));
	}

	if semver::Version::parse(&manifest.version).is_err() {
		return Err(rpc::Error::invalid(format!(
			"invalid_version: `{}` is not a valid SemVer version",
			manifest.version
		)));
	}

	if manifest.artifacts.is_empty() {
		return Err(rpc::Error::invalid(
			"no_artifacts: native release manifest must declare at least one target artifact",
		));
	}

	let rollout_percent = manifest.rollout_percent.unwrap_or(100);

	if rollout_percent > 100 {
		return Err(rpc::Error::invalid(
			"invalid_rollout: rollout_percent must be between 0 and 100",
		));
	}

	let has_manifest_sig = validate_native_signing(&signed_manifest)?;
	validate_native_object_names(&args.objects, allow_http_external)?;

	Ok((signed_manifest, rollout_percent, has_manifest_sig))
}

fn validate_native_signing(signed_manifest: &SignedReleaseManifest) -> rpc::Result<bool> {
	// Enforce default per-OS signing policy: macOS and Windows MUST be signed;
	// Linux may be signed or unsigned.
	let policy = SigningPolicy::default();
	let has_manifest_sig = signed_manifest
		.signature
		.as_deref()
		.is_some_and(|sig| is_hex_of_len(sig.trim(), 128));

	if signed_manifest.signature.is_some() && !has_manifest_sig {
		return Err(rpc::Error::invalid(
			"invalid_signature: manifest signature must be 128 hex characters",
		));
	}

	for (target, artifact) in &signed_manifest.manifest.artifacts {
		if !is_hex_of_len(artifact.sha256_hex.trim(), 64) {
			return Err(rpc::Error::invalid(format!(
				"invalid_digest: artifact for `{}` has invalid SHA-256",
				target.as_str()
			)));
		}

		validate_artifact_signature(*target, artifact, policy, has_manifest_sig)?;
	}

	Ok(has_manifest_sig)
}

fn validate_artifact_signature(
	target: TargetPlatformId,
	artifact: &leptoskit_plugin_updater::feed::PlatformArtifact,
	policy: SigningPolicy,
	has_manifest_sig: bool,
) -> rpc::Result<()> {
	if policy.requires_signature(target) {
		if !has_manifest_sig {
			return Err(rpc::Error::invalid(format!(
				"signature_required: target `{}` requires a signed release manifest (macOS and \
				 Windows updates must be signed)",
				target.as_str()
			)));
		}

		let artifact_sig = artifact.signature.as_deref().unwrap_or_default().trim();

		if !is_hex_of_len(artifact_sig, 128) {
			return Err(rpc::Error::invalid(format!(
				"signature_required: artifact for `{}` requires a 128-hex Ed25519 signature \
				 (macOS and Windows updates must be signed)",
				target.as_str()
			)));
		}

		return Ok(());
	}

	if let Some(sig) = artifact.signature.as_deref()
		&& !sig.trim().is_empty()
		&& !is_hex_of_len(sig.trim(), 128)
	{
		return Err(rpc::Error::invalid(format!(
			"invalid_signature: artifact signature for `{}` must be 128 hex characters",
			target.as_str()
		)));
	}

	Ok(())
}

fn validate_external_download_url(raw: &str, allow_http: bool) -> rpc::Result<()> {
	let trimmed = raw.trim();

	if trimmed.is_empty() || trimmed.len() > 2048 || trimmed.bytes().any(|b| b.is_ascii_control()) {
		return Err(rpc::Error::invalid(
			"invalid_external_url: external_url must be a non-empty URL under 2048 bytes",
		));
	}

	let parsed = reqwest::Url::parse(trimmed)
		.map_err(|error| rpc::Error::invalid(format!("invalid_external_url: {error}")))?;

	if !parsed.username().is_empty() || parsed.password().is_some() {
		return Err(rpc::Error::invalid(
			"invalid_external_url: credentials in redirect URLs are not allowed",
		));
	}

	let scheme_ok = match parsed.scheme() {
		"https" => true,
		"http" if allow_http => {
			matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "::1"))
		}
		_ => false,
	};

	if !scheme_ok || parsed.host_str().is_none() {
		return Err(rpc::Error::invalid(
			"invalid_external_url: external_url must use https:// (for example a GitHub Releases \
			 download URL)",
		));
	}

	Ok(())
}

fn validate_native_object_source(
	obj: &NativeReleaseObjectInput,
	allow_http_external: bool,
) -> rpc::Result<()> {
	match (&obj.upload_id, &obj.external_url) {
		(Some(_), None) => Ok(()),
		(None, Some(url)) => validate_external_download_url(url, allow_http_external),
		(Some(_), Some(_)) => Err(rpc::Error::invalid(format!(
			"ambiguous_object: `{}` cannot set both upload_id and external_url",
			obj.filename
		))),
		(None, None) => Err(rpc::Error::invalid(format!(
			"missing_object_source: `{}` must provide either upload_id or external_url",
			obj.filename
		))),
	}
}

fn validate_native_object_names(
	objects: &[NativeReleaseObjectInput],
	allow_http_external: bool,
) -> rpc::Result<()> {
	let mut seen_paths = BTreeSet::new();

	for obj in objects {
		if TargetPlatformId::parse(&obj.target).is_err() {
			return Err(rpc::Error::invalid(format!(
				"invalid_target: unknown desktop target `{}`",
				obj.target
			)));
		}

		if !valid_segment(&obj.filename, 200) {
			return Err(rpc::Error::invalid(format!(
				"invalid_filename: `{}` is not a safe filename",
				obj.filename
			)));
		}

		validate_native_object_source(obj, allow_http_external)?;

		if !seen_paths.insert(native_route_key(obj)) {
			return Err(rpc::Error::invalid(format!(
				"duplicate_object: `{}` listed twice",
				obj.filename
			)));
		}
	}

	Ok(())
}

fn native_route_key(obj: &NativeReleaseObjectInput) -> String {
	let prefix = match obj.kind {
		NativeObjectKind::Artifact => "artifacts",
		NativeObjectKind::Delta => "deltas",
	};

	format!("{prefix}/{}/{}", obj.target, obj.filename)
}

fn resolve_native_object_ref(
	obj: &NativeReleaseObjectInput,
	upload_by_id: &BTreeMap<Uuid, &VerifiedUploadRow>,
	manifest: &leptoskit_plugin_updater::feed::ReleaseManifest,
) -> rpc::Result<StoredObjectRef> {
	if let Some(external_url) = obj.external_url.as_deref() {
		let (digest, size) = manifest_object_metadata(obj, manifest)?;
		return Ok(StoredObjectRef {
			object_key: String::new(),
			digest,
			size,
			external_url: Some(external_url.trim().to_owned()),
		});
	}

	let upload_id = obj
		.upload_id
		.ok_or_else(|| rpc::Error::invalid("missing_object_source: upload_id missing"))?;
	let row = upload_by_id
		.get(&upload_id)
		.copied()
		.ok_or_else(|| rpc::Error::not_found("upload_not_found: object upload missing"))?;

	let expected_kind = match obj.kind {
		NativeObjectKind::Artifact => UpdateUploadKind::NativeArtifact.as_str(),
		NativeObjectKind::Delta => UpdateUploadKind::NativeDelta.as_str(),
	};

	if row.kind != expected_kind {
		return Err(rpc::Error::invalid(format!(
			"wrong_upload_kind: `{}` must be uploaded as `{expected_kind}`",
			obj.filename
		)));
	}

	verify_native_object_digest(obj, row, manifest)?;
	Ok(StoredObjectRef {
		object_key: row.object_key.clone(),
		digest: row.digest.clone(),
		size: row.size,
		external_url: None,
	})
}

fn resolve_native_uploads(
	args: &PublishNativeArgs,
	uploads: &[VerifiedUploadRow],
	manifest: &leptoskit_plugin_updater::feed::ReleaseManifest,
) -> rpc::Result<BTreeMap<String, StoredObjectRef>> {
	let upload_by_id: BTreeMap<Uuid, &VerifiedUploadRow> =
		uploads.iter().map(|u| (u.id, u)).collect();
	let mut objects_map = BTreeMap::new();

	for obj in &args.objects {
		let stored = resolve_native_object_ref(obj, &upload_by_id, manifest)?;
		objects_map.insert(native_route_key(obj), stored);
	}

	Ok(objects_map)
}

fn manifest_object_metadata(
	obj: &NativeReleaseObjectInput,
	manifest: &leptoskit_plugin_updater::feed::ReleaseManifest,
) -> rpc::Result<(String, u64)> {
	let target_id = TargetPlatformId::parse(&obj.target).map_err(|_| {
		rpc::Error::invalid(format!(
			"invalid_target: unknown desktop target `{}`",
			obj.target
		))
	})?;
	let artifact = manifest.artifacts.get(&target_id).ok_or_else(|| {
		rpc::Error::invalid(format!(
			"missing_manifest_target: manifest does not declare target `{}`",
			obj.target
		))
	})?;

	if obj.kind == NativeObjectKind::Artifact {
		return Ok((
			format!("sha256:{}", artifact.sha256_hex.to_ascii_lowercase()),
			artifact.size_bytes,
		));
	}

	let suffix = format!("/{}", obj.filename);
	let delta = artifact
		.deltas
		.iter()
		.find(|d| d.url.ends_with(&suffix))
		.ok_or_else(|| {
			rpc::Error::invalid(format!(
				"missing_manifest_delta: manifest does not declare delta `{}` for `{}`",
				obj.filename, obj.target
			))
		})?;
	Ok((
		format!("sha256:{}", delta.sha256_hex.to_ascii_lowercase()),
		delta.size_bytes,
	))
}

fn verify_native_object_digest(
	obj: &NativeReleaseObjectInput,
	row: &VerifiedUploadRow,
	manifest: &leptoskit_plugin_updater::feed::ReleaseManifest,
) -> rpc::Result<()> {
	let digest = Digest::parse(&row.digest)
		.map_err(|_| rpc::Error::server("stored upload digest malformed"))?;
	let Ok(target_id) = TargetPlatformId::parse(&obj.target) else {
		return Ok(());
	};
	let Some(artifact) = manifest.artifacts.get(&target_id) else {
		return Ok(());
	};

	match obj.kind {
		NativeObjectKind::Artifact => {
			if !artifact.sha256_hex.eq_ignore_ascii_case(digest.hex())
				|| artifact.size_bytes != row.size
			{
				return Err(rpc::Error::invalid(format!(
					"digest_mismatch: uploaded artifact `{}` does not match manifest SHA-256/size \
					 for `{}`",
					obj.filename, obj.target
				)));
			}
		}
		NativeObjectKind::Delta => {
			let suffix = format!("/{}", obj.filename);

			if let Some(delta_meta) = artifact.deltas.iter().find(|d| d.url.ends_with(&suffix))
				&& (!delta_meta.sha256_hex.eq_ignore_ascii_case(digest.hex())
					|| delta_meta.size_bytes != row.size)
			{
				return Err(rpc::Error::invalid(format!(
					"digest_mismatch: uploaded delta `{}` does not match manifest SHA-256/size",
					obj.filename
				)));
			}
		}
	}

	Ok(())
}

pub(crate) async fn set_native_release_rollout(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	release_id: Uuid,
	rollout_percent: u8,
	active: Option<bool>,
) -> rpc::Result<NativeReleaseSummary> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::Publish,
	)
	.await?;

	if rollout_percent > 100 {
		return Err(rpc::Error::invalid(
			"invalid_rollout: rollout_percent must be between 0 and 100",
		));
	}

	let env = environment(cx.tx(), &project, environment_name).await?;
	let env_id = env.id;

	let mut release = NativeAppRelease::query()
		.filter(|row| {
			row.id.eq(Id::<NativeAppRelease>::from_uuid(release_id)) & row.environment_id.eq(env_id)
		})
		.first(cx.tx())
		.await?
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"release_not_found: native release {release_id} not found in `{}`",
				env.name
			))
		})?;

	if active == Some(true) && !release.active {
		let channel = release.channel.clone();
		let others = NativeAppRelease::query()
			.filter(|row| {
				row.environment_id.eq(env_id)
					& row.channel.eq(channel.as_str())
					& row.active.eq(true)
			})
			.all(cx.tx())
			.await?;

		for mut other in others {
			if other.id != release.id {
				other.active = false;
				other.save(cx.tx()).await?;
			}
		}
	}

	release.rollout_percent = i64::from(rollout_percent);

	if let Some(flag) = active {
		release.active = flag;
	}

	release.save(cx.tx()).await?;

	let services = services(cx.context())?;
	Ok(native_summary(
		services.origin(),
		&access.organization.slug,
		&project.slug,
		&env.name,
		&release,
	))
}

pub(crate) async fn native_releases(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	channel: Option<&str>,
	limit: Option<u32>,
) -> rpc::Result<Vec<NativeReleaseSummary>> {
	let (access, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	let env = environment(cx.db(), &project, environment_name).await?;
	let env_id = env.id;
	let cap = usize::try_from(limit.unwrap_or(DEFAULT_LIST).min(MAX_LIST)).unwrap_or(20);

	let mut rows = NativeAppRelease::query()
		.filter(|row| row.environment_id.eq(env_id))
		.all(cx.db())
		.await?;
	rows.retain(|row| channel.is_none_or(|c| row.channel == c));
	rows.sort_by_key(|row| std::cmp::Reverse(row.created_at));
	rows.truncate(cap);

	let services = services(cx.context())?;
	Ok(rows
		.iter()
		.map(|row| {
			native_summary(
				services.origin(),
				&access.organization.slug,
				&project.slug,
				&env.name,
				row,
			)
		})
		.collect())
}

// -------------------------------------------------------------------------
// Retention policy & pruning (CodePush + Native Desktop)
// -------------------------------------------------------------------------
pub(crate) async fn update_retention(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
	environment_name: &str,
) -> rpc::Result<UpdateRetentionSummary> {
	let (_, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	let env = environment(cx.db(), &project, environment_name).await?;
	let env_id = env.id;

	let row = UpdateRetentionPolicy::query()
		.filter(|p| p.environment_id.eq(env_id))
		.first(cx.db())
		.await?;
	Ok(match row {
		Some(policy) => UpdateRetentionSummary {
			environment: env.name,
			codepush_keep_previous: i64_to_u32(policy.codepush_keep_previous),
			native_keep_previous: i64_to_u32(policy.native_keep_previous),
			updated_at: policy.updated_at,
		},
		None => UpdateRetentionSummary {
			environment: env.name,
			codepush_keep_previous: DEFAULT_KEEP_PREVIOUS,
			native_keep_previous: DEFAULT_KEEP_PREVIOUS,
			updated_at: env.created_at,
		},
	})
}

pub(crate) async fn set_update_retention(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	codepush_keep_previous: u32,
	native_keep_previous: u32,
) -> rpc::Result<UpdateRetentionSummary> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::Publish,
	)
	.await?;

	if codepush_keep_previous > 100 || native_keep_previous > 100 {
		return Err(rpc::Error::invalid(
			"invalid_retention: keep_previous must be between 0 and 100",
		));
	}

	let env = environment(cx.tx(), &project, environment_name).await?;
	let env_id = env.id;

	let updated_at: Timestamp = if let Some(mut existing) = UpdateRetentionPolicy::query()
		.filter(|p| p.environment_id.eq(env_id))
		.first(cx.tx())
		.await?
	{
		existing.codepush_keep_previous = i64::from(codepush_keep_previous);
		existing.native_keep_previous = i64::from(native_keep_previous);
		existing.save(cx.tx()).await?;
		existing.updated_at
	} else {
		let created = NewUpdateRetentionPolicy {
			organization_id: access.organization.id,
			project_id: project.id,
			environment_id: env.id,
			codepush_keep_previous: i64::from(codepush_keep_previous),
			native_keep_previous: i64::from(native_keep_previous),
		}
		.insert(cx.tx())
		.await?;
		created.updated_at
	};

	Ok(UpdateRetentionSummary {
		environment: env.name,
		codepush_keep_previous,
		native_keep_previous,
		updated_at,
	})
}

#[derive(Clone, Serialize, Deserialize)]
struct PrunedBatch {
	removed_releases: u32,
	objects: Vec<(String, u64)>,
}

#[derive(Clone, Serialize, Deserialize)]
struct PruneCodepushOp {
	organization: String,
	project: String,
	environment: String,
	app: String,
	channel: String,
	keep_previous: Option<u32>,
}

impl rpc::Operation for PruneCodepushOp {
	type Context = rpc::MutationCx;
	type Output = PrunedBatch;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "prune_codepush_db";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<PrunedBatch>> + Send {
		prune_codepush_db(cx, self)
	}
}

async fn prune_codepush_db(
	cx: &rpc::MutationCx,
	args: PruneCodepushOp,
) -> rpc::Result<PrunedBatch> {
	let (_, project) = authorize::project(
		cx.tx(),
		cx.context(),
		&args.organization,
		&args.project,
		Permission::Publish,
	)
	.await?;
	let env = environment(cx.tx(), &project, &args.environment).await?;
	let env_id = env.id;
	let keep = if let Some(n) = args.keep_previous {
		usize::try_from(n).unwrap_or(usize::MAX)
	} else {
		let policy = UpdateRetentionPolicy::query()
			.filter(|p| p.environment_id.eq(env_id))
			.first(cx.tx())
			.await?;
		usize::try_from(policy.map_or(DEFAULT_KEEP_PREVIOUS, |p| {
			i64_to_u32(p.codepush_keep_previous)
		}))
		.unwrap_or(2)
	};

	let mut rows = CodepushRelease::query()
		.filter(|r| {
			r.environment_id.eq(env_id)
				& r.app.eq(args.app.as_str())
				& r.channel.eq(args.channel.as_str())
		})
		.all(cx.tx())
		.await?;
	rows.sort_by(|a, b| {
		b.created_at
			.cmp(&a.created_at)
			.then_with(|| b.build.cmp(&a.build))
	});

	let mut kept_inactive = 0usize;
	let mut to_remove = Vec::new();

	for row in rows {
		if row.active {
			continue;
		}

		if kept_inactive < keep {
			kept_inactive += 1;
		} else {
			to_remove.push(row);
		}
	}

	let mut objects = Vec::new();
	let mut ids = Vec::with_capacity(to_remove.len());

	for row in &to_remove {
		ids.push(row.id);
		objects.push((row.bundle_object_key.clone(), i64_to_u64(row.bundle_size)));

		if let Ok(deltas) =
			serde_json::from_str::<BTreeMap<String, StoredObjectRef>>(&row.deltas_json)
		{
			for obj in deltas.into_values() {
				objects.push((obj.object_key, obj.size));
			}
		}
	}

	if !ids.is_empty() {
		CodepushRelease::query()
			.filter(|r| r.id.in_list(ids))
			.delete(cx.tx())
			.await?;
	}

	Ok(PrunedBatch {
		removed_releases: u32::try_from(to_remove.len()).unwrap_or(u32::MAX),
		objects,
	})
}

pub(crate) async fn prune_codepush_releases(
	cx: &rpc::ActionCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	app: &str,
	channel: &str,
	keep_previous: Option<u32>,
) -> rpc::Result<UpdatePruneSummary> {
	let batch = Box::pin(cx.mutate(PruneCodepushOp {
		organization: organization.to_owned(),
		project: project.to_owned(),
		environment: environment_name.to_owned(),
		app: app.to_owned(),
		channel: channel.to_owned(),
		keep_previous,
	}))
	.await?;
	let svc = services(cx.context())?;
	delete_pruned_objects(svc, batch).await
}

#[derive(Clone, Serialize, Deserialize)]
struct PruneNativeOp {
	organization: String,
	project: String,
	environment: String,
	channel: String,
	keep_previous: Option<u32>,
}

impl rpc::Operation for PruneNativeOp {
	type Context = rpc::MutationCx;
	type Output = PrunedBatch;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "prune_native_db";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<PrunedBatch>> + Send {
		prune_native_db(cx, self)
	}
}

async fn prune_native_db(cx: &rpc::MutationCx, args: PruneNativeOp) -> rpc::Result<PrunedBatch> {
	let (_, project) = authorize::project(
		cx.tx(),
		cx.context(),
		&args.organization,
		&args.project,
		Permission::Publish,
	)
	.await?;
	let env = environment(cx.tx(), &project, &args.environment).await?;
	let env_id = env.id;
	let keep = if let Some(n) = args.keep_previous {
		usize::try_from(n).unwrap_or(usize::MAX)
	} else {
		let policy = UpdateRetentionPolicy::query()
			.filter(|p| p.environment_id.eq(env_id))
			.first(cx.tx())
			.await?;
		usize::try_from(policy.map_or(DEFAULT_KEEP_PREVIOUS, |p| {
			i64_to_u32(p.native_keep_previous)
		}))
		.unwrap_or(2)
	};

	let mut rows = NativeAppRelease::query()
		.filter(|r| r.environment_id.eq(env_id) & r.channel.eq(args.channel.as_str()))
		.all(cx.tx())
		.await?;
	rows.sort_by_key(|row| std::cmp::Reverse(row.created_at));

	let mut kept_inactive = 0usize;
	let mut to_remove = Vec::new();

	for row in rows {
		if row.active {
			continue;
		}

		if kept_inactive < keep {
			kept_inactive += 1;
		} else {
			to_remove.push(row);
		}
	}

	let mut objects = Vec::new();
	let mut ids = Vec::with_capacity(to_remove.len());

	for row in &to_remove {
		ids.push(row.id);

		if let Ok(map) =
			serde_json::from_str::<BTreeMap<String, StoredObjectRef>>(&row.objects_json)
		{
			for obj in map.into_values() {
				if !obj.object_key.is_empty() {
					objects.push((obj.object_key, obj.size));
				}
			}
		}
	}

	if !ids.is_empty() {
		NativeAppRelease::query()
			.filter(|r| r.id.in_list(ids))
			.delete(cx.tx())
			.await?;
	}

	Ok(PrunedBatch {
		removed_releases: u32::try_from(to_remove.len()).unwrap_or(u32::MAX),
		objects,
	})
}

pub(crate) async fn prune_native_releases(
	cx: &rpc::ActionCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	channel: &str,
	keep_previous: Option<u32>,
) -> rpc::Result<UpdatePruneSummary> {
	let batch = Box::pin(cx.mutate(PruneNativeOp {
		organization: organization.to_owned(),
		project: project.to_owned(),
		environment: environment_name.to_owned(),
		channel: channel.to_owned(),
		keep_previous,
	}))
	.await?;
	let svc = services(cx.context())?;
	delete_pruned_objects(svc, batch).await
}

async fn delete_pruned_objects(
	services: &Services,
	batch: PrunedBatch,
) -> rpc::Result<UpdatePruneSummary> {
	let store = &services.shipping().store;
	let mut removed_objects = 0u32;
	let mut bytes_reclaimed = 0u64;

	for (key, size) in batch.objects {
		if store.delete(Bucket::Sources, &key).await.is_ok() {
			removed_objects = removed_objects.saturating_add(1);
			bytes_reclaimed = bytes_reclaimed.saturating_add(size);
		}
	}

	Ok(UpdatePruneSummary {
		removed_releases: batch.removed_releases,
		removed_objects,
		bytes_reclaimed,
	})
}

// -------------------------------------------------------------------------
// Background sweeper: cleans up expired uncommitted uploads & superseded
// releases beyond each environment's retention policy.
// -------------------------------------------------------------------------
/// Deletes expired uncommitted update uploads and enforces per-environment
/// `CodePush` and native desktop release retention policies.
pub(crate) async fn sweep(services: &Services, batch: u64) -> rpc::Result<u32> {
	let db = services.db();
	let mut swept = sweep_expired_uploads(services, batch).await?;

	let policies = UpdateRetentionPolicy::query().limit(batch).all(db).await?;

	for policy in policies {
		let cp_keep = usize::try_from(i64_to_u32(policy.codepush_keep_previous)).unwrap_or(2);
		let native_keep = usize::try_from(i64_to_u32(policy.native_keep_previous)).unwrap_or(2);
		swept = swept.saturating_add(
			sweep_codepush_retention(services, policy.environment_id, cp_keep).await?,
		);
		swept = swept.saturating_add(
			sweep_native_retention(services, policy.environment_id, native_keep).await?,
		);
	}

	Ok(swept)
}

async fn sweep_expired_uploads(services: &Services, batch: u64) -> rpc::Result<u32> {
	let db = services.db();
	let store = &services.shipping().store;
	let now = leptoskit_db::now();
	let expired = UpdateUpload::query()
		.filter(|u| u.committed.eq(false) & u.expires_at.lt(now))
		.limit(batch)
		.all(db)
		.await?;

	if expired.is_empty() {
		return Ok(0);
	}

	let mut deleted_ids = Vec::with_capacity(expired.len());

	for upload in &expired {
		if store
			.delete(Bucket::Sources, &upload.object_key)
			.await
			.is_ok()
		{
			deleted_ids.push(upload.id);
		}
	}

	if deleted_ids.is_empty() {
		return Ok(0);
	}

	let count = u32::try_from(deleted_ids.len()).unwrap_or(u32::MAX);
	UpdateUpload::query()
		.filter(|u| u.id.in_list(deleted_ids))
		.delete(db)
		.await?;

	Ok(count)
}

async fn sweep_codepush_retention(
	services: &Services,
	env_id: Id<Environment>,
	keep: usize,
) -> rpc::Result<u32> {
	let db = services.db();
	let store = &services.shipping().store;
	let rows = CodepushRelease::query()
		.filter(|r| r.environment_id.eq(env_id))
		.all(db)
		.await?;
	let mut groups: BTreeMap<(String, String), Vec<CodepushRelease>> = BTreeMap::new();

	for row in rows {
		groups
			.entry((row.app.clone(), row.channel.clone()))
			.or_default()
			.push(row);
	}

	let mut swept = 0u32;

	for (_, group) in groups {
		let (remove_ids, keys) = select_pruned_codepush(group, keep);

		if remove_ids.is_empty() {
			continue;
		}

		swept = swept.saturating_add(u32::try_from(remove_ids.len()).unwrap_or(u32::MAX));
		CodepushRelease::query()
			.filter(|r| r.id.in_list(remove_ids))
			.delete(db)
			.await?;
		delete_stored_keys(store, keys).await;
	}

	Ok(swept)
}

fn select_pruned_codepush(
	mut group: Vec<CodepushRelease>,
	keep: usize,
) -> (Vec<Id<CodepushRelease>>, Vec<String>) {
	group.sort_by(|a, b| {
		b.created_at
			.cmp(&a.created_at)
			.then_with(|| b.build.cmp(&a.build))
	});

	let mut kept_inactive = 0usize;
	let mut remove_ids = Vec::new();
	let mut keys = Vec::new();

	for row in group {
		if row.active {
			continue;
		}

		if kept_inactive < keep {
			kept_inactive += 1;
			continue;
		}

		remove_ids.push(row.id);
		keys.push(row.bundle_object_key);
		extend_json_object_keys(&row.deltas_json, &mut keys);
	}

	(remove_ids, keys)
}

async fn sweep_native_retention(
	services: &Services,
	env_id: Id<Environment>,
	keep: usize,
) -> rpc::Result<u32> {
	let db = services.db();
	let store = &services.shipping().store;
	let rows = NativeAppRelease::query()
		.filter(|r| r.environment_id.eq(env_id))
		.all(db)
		.await?;
	let mut groups: BTreeMap<String, Vec<NativeAppRelease>> = BTreeMap::new();

	for row in rows {
		groups.entry(row.channel.clone()).or_default().push(row);
	}

	let mut swept = 0u32;

	for (_, group) in groups {
		let (remove_ids, keys) = select_pruned_native(group, keep);

		if remove_ids.is_empty() {
			continue;
		}

		swept = swept.saturating_add(u32::try_from(remove_ids.len()).unwrap_or(u32::MAX));
		NativeAppRelease::query()
			.filter(|r| r.id.in_list(remove_ids))
			.delete(db)
			.await?;
		delete_stored_keys(store, keys).await;
	}

	Ok(swept)
}

fn select_pruned_native(
	mut group: Vec<NativeAppRelease>,
	keep: usize,
) -> (Vec<Id<NativeAppRelease>>, Vec<String>) {
	group.sort_by_key(|row| std::cmp::Reverse(row.created_at));

	let mut kept_inactive = 0usize;
	let mut remove_ids = Vec::new();
	let mut keys = Vec::new();

	for row in group {
		if row.active {
			continue;
		}

		if kept_inactive < keep {
			kept_inactive += 1;
			continue;
		}

		remove_ids.push(row.id);
		extend_json_object_keys(&row.objects_json, &mut keys);
	}

	(remove_ids, keys)
}

fn extend_json_object_keys(json: &str, keys: &mut Vec<String>) {
	if let Ok(objs) = serde_json::from_str::<BTreeMap<String, StoredObjectRef>>(json) {
		keys.extend(
			objs.into_values()
				.map(|o| o.object_key)
				.filter(|key| !key.is_empty()),
		);
	}
}

async fn delete_stored_keys(store: &crate::server::storage::ObjectStore, keys: Vec<String>) {
	for key in keys {
		let _ = store.delete(Bucket::Sources, &key).await;
	}
}

// -------------------------------------------------------------------------
// Public CDN HTTP routes (mounted outside session/OAuth middleware)
// -------------------------------------------------------------------------
/// Mounts LeptosKit Cloud's public `CodePush` and native auto-updater routes
/// onto `router`.
///
/// Uses `.route(..., get(...).with_state(...))` directly (like `images::serve`)
/// instead of `Router::merge` so the outer `idp.layer()` fallback serving
/// `/oauth/*` endpoints stays intact.
pub(crate) fn serve(router: Router, services: &Services) -> Router {
	router
		// CodePush static-compatible layout (200 OK direct streaming, no redirects)
		.route(
			&format!(
				"{CODEPUSH_PATH_PREFIX}/{{org}}/{{project}}/{{env}}/{{app}}/{{channel}}/index.json"
			),
			get(serve_codepush_index).with_state(services.clone()),
		)
		.route(
			&format!(
				"{CODEPUSH_PATH_PREFIX}/{{org}}/{{project}}/{{env}}/{{app}}/{{channel}}/{{release}}/release.lkb"
			),
			get(serve_codepush_bundle).with_state(services.clone()),
		)
		.route(
			&format!(
				"{CODEPUSH_PATH_PREFIX}/{{org}}/{{project}}/{{env}}/{{app}}/{{channel}}/{{release}}/release.sig"
			),
			get(serve_codepush_signature).with_state(services.clone()),
		)
		.route(
			&format!(
				"{CODEPUSH_PATH_PREFIX}/{{org}}/{{project}}/{{env}}/{{app}}/{{channel}}/{{release}}/deltas/{{file}}"
			),
			get(serve_codepush_delta).with_state(services.clone()),
		)
		.route(
			&format!(
				"{CODEPUSH_PATH_PREFIX}/{{org}}/{{project}}/{{env}}/{{app}}/{{channel}}/{{release}}/approvals/{{file}}"
			),
			get(serve_codepush_approvals).with_state(services.clone()),
		)
		// Native Desktop Auto-Updater endpoints
		.route(
			&format!(
				"{NATIVE_UPDATES_PATH_PREFIX}/{{org}}/{{project}}/{{env}}/{{channel}}/manifest.json"
			),
			get(serve_native_manifest).with_state(services.clone()),
		)
		.route(
			&format!(
				"{NATIVE_UPDATES_PATH_PREFIX}/{{org}}/{{project}}/{{env}}/{{channel}}/check/{{target}}/{{current_version}}"
			),
			get(serve_native_check).with_state(services.clone()),
		)
		.route(
			&format!(
				"{NATIVE_UPDATES_PATH_PREFIX}/{{org}}/{{project}}/{{env}}/{{channel}}/{{version}}/artifacts/{{target}}/{{filename}}"
			),
			get(serve_native_artifact).with_state(services.clone()),
		)
		.route(
			&format!(
				"{NATIVE_UPDATES_PATH_PREFIX}/{{org}}/{{project}}/{{env}}/{{channel}}/{{version}}/deltas/{{target}}/{{filename}}"
			),
			get(serve_native_delta).with_state(services.clone()),
		)
}

async fn resolve_public_env(
	services: &Services,
	org_slug: &str,
	project_slug: &str,
	env_name: &str,
) -> Option<Environment> {
	let org = Org::by_slug(services.db(), org_slug).await.ok()??;
	let org_id = org.id;
	let project = Project::query()
		.filter(|p| p.organization_id.eq(org_id) & p.slug.eq(project_slug))
		.first(services.db())
		.await
		.ok()??;
	let project_id = project.id;
	Environment::query()
		.filter(|e| e.project_id.eq(project_id) & e.name.eq(env_name))
		.first(services.db())
		.await
		.ok()?
}

async fn serve_codepush_index(
	State(services): State<Services>,
	Path((org, project, env, app, channel)): Path<(String, String, String, String, String)>,
) -> Response {
	let Some(environment) = resolve_public_env(&services, &org, &project, &env).await else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let env_id = environment.id;
	let release = CodepushRelease::query()
		.filter(|r| {
			r.environment_id.eq(env_id)
				& r.app.eq(app.as_str())
				& r.channel.eq(channel.as_str())
				& r.active.eq(true)
		})
		.first(services.db())
		.await;

	match release {
		Ok(Some(row)) => (
			StatusCode::OK,
			[
				(header::CONTENT_TYPE, "application/json"),
				(header::CACHE_CONTROL, INDEX_CACHE_CONTROL),
			],
			row.index_json,
		)
			.into_response(),
		Ok(None) => StatusCode::NOT_FOUND.into_response(),
		Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
	}
}

async fn find_codepush_release(
	services: &Services,
	org: &str,
	project: &str,
	env: &str,
	app: &str,
	channel: &str,
	release_dir: &str,
) -> Result<Option<CodepushRelease>, StatusCode> {
	let Some(environment) = resolve_public_env(services, org, project, env).await else {
		return Ok(None);
	};
	let env_id = environment.id;
	CodepushRelease::query()
		.filter(|r| {
			r.environment_id.eq(env_id)
				& r.app.eq(app)
				& r.channel.eq(channel)
				& r.release_dir.eq(release_dir)
		})
		.first(services.db())
		.await
		.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

async fn stream_immutable_object(
	services: &Services,
	object_key: &str,
	content_type: &'static str,
) -> Response {
	match services
		.shipping()
		.store
		.stream(Bucket::Sources, object_key)
		.await
	{
		Ok(Some((body, length))) => {
			let mut response = (
				StatusCode::OK,
				[
					(header::CONTENT_TYPE, content_type),
					(header::CACHE_CONTROL, IMMUTABLE_CACHE_CONTROL),
				],
				body,
			)
				.into_response();
			if let Some(len) = length
				&& let Ok(val) = len.to_string().parse()
			{
				response.headers_mut().insert(header::CONTENT_LENGTH, val);
			}
			response
		}
		Ok(None) => StatusCode::NOT_FOUND.into_response(),
		Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
	}
}

async fn serve_codepush_bundle(
	State(services): State<Services>,
	Path((org, project, env, app, channel, release)): Path<(
		String,
		String,
		String,
		String,
		String,
		String,
	)>,
) -> Response {
	match find_codepush_release(&services, &org, &project, &env, &app, &channel, &release).await {
		Ok(Some(row)) => {
			stream_immutable_object(
				&services,
				&row.bundle_object_key,
				"application/octet-stream",
			)
			.await
		}
		Ok(None) => StatusCode::NOT_FOUND.into_response(),
		Err(status) => status.into_response(),
	}
}

async fn serve_codepush_signature(
	State(services): State<Services>,
	Path((org, project, env, app, channel, release)): Path<(
		String,
		String,
		String,
		String,
		String,
		String,
	)>,
) -> Response {
	match find_codepush_release(&services, &org, &project, &env, &app, &channel, &release).await {
		Ok(Some(row)) => (
			StatusCode::OK,
			[
				(header::CONTENT_TYPE, "application/json"),
				(header::CACHE_CONTROL, IMMUTABLE_CACHE_CONTROL),
			],
			row.signature_json,
		)
			.into_response(),
		Ok(None) => StatusCode::NOT_FOUND.into_response(),
		Err(status) => status.into_response(),
	}
}

async fn serve_codepush_delta(
	State(services): State<Services>,
	Path((org, project, env, app, channel, release, file)): Path<(
		String,
		String,
		String,
		String,
		String,
		String,
		String,
	)>,
) -> Response {
	let row = match find_codepush_release(&services, &org, &project, &env, &app, &channel, &release)
		.await
	{
		Ok(Some(row)) => row,

		Ok(None) => return StatusCode::NOT_FOUND.into_response(),
		Err(status) => return status.into_response(),
	};
	let deltas: BTreeMap<String, StoredObjectRef> =
		serde_json::from_str(&row.deltas_json).unwrap_or_default();
	let Some(obj) = deltas.get(&file) else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let content_type = if file.ends_with(".jsondelta") {
		"application/json"
	} else {
		"application/octet-stream"
	};

	stream_immutable_object(&services, &obj.object_key, content_type).await
}

async fn serve_codepush_approvals(
	State(services): State<Services>,
	Path((org, project, env, app, channel, release, file)): Path<(
		String,
		String,
		String,
		String,
		String,
		String,
		String,
	)>,
) -> Response {
	let row = match find_codepush_release(&services, &org, &project, &env, &app, &channel, &release)
		.await
	{
		Ok(Some(row)) => row,

		Ok(None) => return StatusCode::NOT_FOUND.into_response(),
		Err(status) => return status.into_response(),
	};
	let Some(raw) = row.approvals_json else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let approvals: BTreeMap<String, String> = serde_json::from_str(&raw).unwrap_or_default();

	match approvals.get(&file) {
		Some(body) => (
			StatusCode::OK,
			[
				(header::CONTENT_TYPE, "application/json"),
				(header::CACHE_CONTROL, INDEX_CACHE_CONTROL),
			],
			body.clone(),
		)
			.into_response(),
		None => StatusCode::NOT_FOUND.into_response(),
	}
}

async fn serve_native_manifest(
	State(services): State<Services>,
	Path((org, project, env, channel)): Path<(String, String, String, String)>,
) -> Response {
	let Some(environment) = resolve_public_env(&services, &org, &project, &env).await else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let env_id = environment.id;
	let release = NativeAppRelease::query()
		.filter(|r| {
			r.environment_id.eq(env_id) & r.channel.eq(channel.as_str()) & r.active.eq(true)
		})
		.first(services.db())
		.await;

	match release {
		Ok(Some(row)) if row.rollout_percent > 0 => (
			StatusCode::OK,
			[
				(header::CONTENT_TYPE, "application/json"),
				(header::CACHE_CONTROL, INDEX_CACHE_CONTROL),
			],
			row.manifest_json,
		)
			.into_response(),
		Ok(_) => StatusCode::NOT_FOUND.into_response(),
		Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
	}
}

async fn serve_native_check(
	State(services): State<Services>,
	Path((org, project, env, channel, target, current_version)): Path<(
		String,
		String,
		String,
		String,
		String,
		String,
	)>,
) -> Response {
	let Ok(target_id) = TargetPlatformId::parse(&target) else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	let Ok(current) = semver::Version::parse(&current_version) else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	let Some(environment) = resolve_public_env(&services, &org, &project, &env).await else {
		return StatusCode::NO_CONTENT.into_response();
	};
	let env_id = environment.id;

	let release = match NativeAppRelease::query()
		.filter(|r| {
			r.environment_id.eq(env_id) & r.channel.eq(channel.as_str()) & r.active.eq(true)
		})
		.first(services.db())
		.await
	{
		Ok(Some(row)) => row,

		Ok(None) => return StatusCode::NO_CONTENT.into_response(),
		Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
	};

	if release.rollout_percent <= 0 {
		return StatusCode::NO_CONTENT.into_response();
	}

	let Ok(signed) = serde_json::from_str::<SignedReleaseManifest>(&release.manifest_json) else {
		return StatusCode::SERVICE_UNAVAILABLE.into_response();
	};

	if !signed.manifest.artifacts.contains_key(&target_id) {
		return StatusCode::NO_CONTENT.into_response();
	}

	let Ok(available) = semver::Version::parse(&signed.manifest.version) else {
		return StatusCode::SERVICE_UNAVAILABLE.into_response();
	};

	if available <= current {
		return StatusCode::NO_CONTENT.into_response();
	}

	(
		StatusCode::OK,
		[
			(header::CONTENT_TYPE, "application/json"),
			(header::CACHE_CONTROL, INDEX_CACHE_CONTROL),
		],
		release.manifest_json,
	)
		.into_response()
}

async fn redirect_native_object(
	services: &Services,
	org: &str,
	project: &str,
	env: &str,
	channel: &str,
	version: &str,
	route_key: &str,
) -> Response {
	let Some(environment) = resolve_public_env(services, org, project, env).await else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let env_id = environment.id;

	let release = match NativeAppRelease::query()
		.filter(|r| r.environment_id.eq(env_id) & r.channel.eq(channel) & r.version.eq(version))
		.first(services.db())
		.await
	{
		Ok(Some(row)) => row,

		Ok(None) => return StatusCode::NOT_FOUND.into_response(),
		Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
	};
	let objects: BTreeMap<String, StoredObjectRef> =
		serde_json::from_str(&release.objects_json).unwrap_or_default();
	let Some(obj) = objects.get(route_key) else {
		return StatusCode::NOT_FOUND.into_response();
	};

	if let Some(external_url) = obj.external_url.as_deref() {
		return (
			StatusCode::TEMPORARY_REDIRECT,
			[
				(header::LOCATION, external_url.to_owned()),
				(header::CACHE_CONTROL, "public, max-age=300".to_owned()),
			],
		)
			.into_response();
	}

	if obj.object_key.is_empty() {
		return StatusCode::NOT_FOUND.into_response();
	}

	let shipping = services.shipping();

	match shipping
		.store
		.presign_get(Bucket::Sources, &obj.object_key, shipping.settings.download)
	{
		Ok(presigned) => (
			StatusCode::TEMPORARY_REDIRECT,
			[
				(header::LOCATION, presigned.url),
				(header::CACHE_CONTROL, IMMUTABLE_CACHE_CONTROL.to_owned()),
			],
		)
			.into_response(),
		Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
	}
}

async fn serve_native_artifact(
	State(services): State<Services>,
	Path((org, project, env, channel, version, target, filename)): Path<(
		String,
		String,
		String,
		String,
		String,
		String,
		String,
	)>,
) -> Response {
	let route_key = format!("artifacts/{target}/{filename}");
	redirect_native_object(
		&services, &org, &project, &env, &channel, &version, &route_key,
	)
	.await
}

async fn serve_native_delta(
	State(services): State<Services>,
	Path((org, project, env, channel, version, target, filename)): Path<(
		String,
		String,
		String,
		String,
		String,
		String,
		String,
	)>,
) -> Response {
	let route_key = format!("deltas/{target}/{filename}");
	redirect_native_object(
		&services, &org, &project, &env, &channel, &version, &route_key,
	)
	.await
}
