//! The images builds make, stored by the cloud itself.
//!
//! A build worker hands an image over in pieces, the way a person hands over
//! an archive: `begin_image_upload` answers a presigned `PUT` for each layer
//! the project doesn't have yet, bound to its size and SHA-256, and
//! `complete_image_upload` checks that all of them arrived before it keeps
//! the manifest that names them. The bytes go straight to the object store,
//! and the worker holds no credential for it, or for any registry.
//!
//! Clusters pull from here too. [`serve`] is the half of the OCI
//! distribution protocol that reads: a manifest by its digest, and each
//! layer as a redirect to a presigned `GET`. An image is named
//! `<this control plane>/<organization id>/<project id>@<digest>`, and
//! nothing about it is configured project by project: a project has a place
//! for its images from the moment it exists.
//!
//! # Who may pull
//!
//! Every project has one login, worked out from the vault's keys and the two
//! IDs rather than kept in a table ([`Images::login`]). A cluster worker is
//! given it with each release, and it opens that project's images and
//! nothing else.
//!
//! An operator who would rather keep images in a registry of their own names
//! one ([`super::ControlConfig::registry`]); builds then push there. Images
//! already stored here can still be pulled.

use std::collections::BTreeMap;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures::StreamExt as _;
use futures::TryStreamExt as _;
use hmac::Mac as _;
use leptoskit_auth::Keys;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::extract::Path;
use leptoskit_axum::axum::extract::State;
use leptoskit_axum::axum::http::HeaderMap;
use leptoskit_axum::axum::http::HeaderName;
use leptoskit_axum::axum::http::Method;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::axum::http::header;
use leptoskit_axum::axum::response::IntoResponse as _;
use leptoskit_axum::axum::response::Response;
use leptoskit_axum::axum::routing::get;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;
use subtle::ConstantTimeEq as _;
use uuid::Uuid;

use super::Services;
use super::delta;
use super::identity::worker;
use super::jobs;
use super::jobs::StoredInput;
use super::services;
use super::storage::Bucket;
use super::storage::Verification;
use super::storage::image_key;
use crate::archive::Digest;
use crate::deployments::UploadTicket;
use crate::tables::ImageObject;
use crate::tables::Job;
use crate::tables::NewImageObject;
use crate::tables::Project;
use crate::workers::BuildServerOutput;
use crate::workers::BuiltImage;
use crate::workers::ImageBlob;
use crate::workers::ImagePull;
use crate::workers::ImageUpload;
use crate::workers::MAX_IMAGE_BLOB_BYTES;
use crate::workers::MAX_IMAGE_BLOBS;
use crate::workers::MAX_IMAGE_BYTES;
use crate::workers::MAX_IMAGE_MANIFEST_BYTES;

type HmacSha256 = hmac::Hmac<sha2::Sha256>;

/// What the vault's keys are asked for the pull logins' key with.
const PULL_PURPOSE: &[u8] = b"leptoskit cloud image pull v1";

/// What a pull login's password starts with, so a leaked one is recognised.
const PULL_PREFIX: &str = "lki_";

/// The manifest types a build may hand over: one image, never an index of
/// several.
const MANIFEST_TYPES: [&str; 2] = [OCI_MANIFEST, DOCKER_MANIFEST];
const OCI_MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";
const DOCKER_MANIFEST: &str = "application/vnd.docker.distribution.manifest.v2+json";

/// How many layers the store is asked about at once.
const CONCURRENT_CHECKS: usize = 8;

/// Where images go, and who may pull the ones kept here. Its `Debug` never
/// shows the keys.
#[derive(Clone)]
pub(crate) struct Images {
	/// The operator's own registry, when builds push to one.
	registry: Option<String>,
	/// This control plane's host, and its port when it isn't the scheme's
	/// own: what an image kept here is named after.
	host: String,
	/// One key per vault key, the newest first.
	keys: Arc<[[u8; 32]]>,
}

impl std::fmt::Debug for Images {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Images")
			.field("registry", &self.registry)
			.field("host", &self.host)
			.finish_non_exhaustive()
	}
}

impl Images {
	/// Images for the control plane at `origin`: in `registry` when there is
	/// one, and here otherwise.
	pub(crate) fn new(origin: &str, registry: Option<&str>, vault: &Keys) -> Self {
		let host = origin
			.split_once("://")
			.map_or(origin, |(_, host)| host)
			.trim_end_matches('/');

		Self {
			registry: registry.map(|registry| registry.trim_end_matches('/').to_owned()),
			host: host.to_owned(),
			keys: vault
				.ids()
				.into_iter()
				.filter_map(|id| vault.derive(id, PULL_PURPOSE))
				.collect(),
		}
	}

	/// Whether the images of new builds are stored here.
	pub(crate) const fn stored_here(&self) -> bool {
		self.registry.is_none()
	}

	/// What the images of `project`'s next build are named: `<registry or
	/// this control plane>/<organization id>/<project id>`.
	///
	/// Here the organisation is the one the project was made in
	/// ([`Project::made_in`]), as in its cluster's namespaces, so one name
	/// and one login open every image it ever had, also after it moves to
	/// another organisation.
	pub(crate) fn repository(&self, project: &Project) -> String {
		let (place, organization) = match &self.registry {
			Some(registry) => (registry, project.organization_id),
			None => (&self.host, project.made_in()),
		};
		format!("{place}/{organization}/{}", project.id)
	}

	/// The name `repository` has here, `<organization id>/<project id>`, if
	/// it is one of this control plane's.
	fn name<'r>(&self, repository: &'r str) -> Option<&'r str> {
		repository
			.strip_prefix(self.host.as_str())
			.and_then(|rest| rest.strip_prefix('/'))
	}

	/// The login a cluster pulls `repository` with, or `None` for an image
	/// that isn't kept here, which this control plane has no login for.
	pub(crate) fn login(
		&self,
		repository: &str,
		organization: Uuid,
		project: Uuid,
	) -> Option<ImagePull> {
		let name = format!("{organization}/{project}");

		if self.name(repository) != Some(name.as_str()) {
			return None;
		}

		let key = self.keys.first()?;
		Some(ImagePull {
			registry: self.host.clone(),
			password: password(key, &name),
			username: name,
		})
	}

	/// The project `headers` may pull from, as `<organization id>/<project
	/// id>`: the username, once its password is that project's.
	fn admitted(&self, headers: &HeaderMap) -> Option<String> {
		let given = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
		let (scheme, encoded) = given.split_once(' ')?;

		if !scheme.eq_ignore_ascii_case("basic") {
			return None;
		}

		let decoded = String::from_utf8(STANDARD.decode(encoded.trim()).ok()?).ok()?;
		let (name, given) = decoded.split_once(':')?;
		// Every key is tried, so an answer takes as long whichever one, if
		// any, it was.
		let admitted = self.keys.iter().fold(false, |found, key| {
			found
				| bool::from(
					password(key, name)
						.as_bytes()
						.ct_eq(given.trim_end().as_bytes()),
				)
		});
		admitted.then(|| name.to_owned())
	}
}

fn password(key: &[u8; 32], name: &str) -> String {
	let mut mac = <HmacSha256 as hmac::Mac>::new_from_slice(key).expect("HMAC takes any key size");
	mac.update(name.as_bytes());
	format!("{PULL_PREFIX}{}", hex::encode(mac.finalize().into_bytes()))
}

// --- Handing an image over --------------------------------------------------

/// The build a worker holds, and whose image it is making.
struct Building {
	organization: Id<leptoskit_auth::Organization>,
	project: Id<Project>,
	repository: String,
}

/// The build `job` while this worker holds its `attempt`, if its image is to
/// be stored here.
async fn building(cx: &rpc::MutationCx, job: Uuid, attempt: u32) -> rpc::Result<Building> {
	let caller = worker(cx.context())?;
	super::workers::live_worker(cx.tx(), caller).await?;
	let row = super::workers::held_attempt(cx.tx(), caller, job, attempt).await?;

	let StoredInput::BuildServer {
		image_repository,
		image_upload: true,
		..
	} = &row.input.0
	else {
		return Err(rpc::Error::invalid(
			"image_unexpected: this job doesn't hand over an image; only a build whose input says \
			 `image_upload` does",
		));
	};

	let Some(tenant) = jobs::tenant(cx.tx(), &row).await? else {
		return Err(rpc::Error::not_found(
			"project_not_found: the project this build is for was deleted",
		));
	};

	Ok(Building {
		organization: row.organization_id,
		project: Id::from_uuid(tenant.project),
		repository: image_repository.clone(),
	})
}

/// `project`'s rows for `digests`, by digest.
async fn rows(
	db: &impl leptoskit_db::Read,
	project: Id<Project>,
	digests: Vec<String>,
) -> rpc::Result<BTreeMap<String, ImageObject>> {
	Ok(ImageObject::query()
		.filter(|row| row.project_id.eq(project) & row.digest.in_list(digests))
		.all(db)
		.await?
		.into_iter()
		.map(|row| (row.digest.clone(), row))
		.collect())
}

fn too_large(why: &str) -> rpc::Error {
	rpc::Error::invalid(format!(
		"image_too_large: {why}; copy less into the image, or build it in stages and keep only \
		 what the app needs to run"
	))
}

pub(crate) async fn begin_image_upload(
	cx: &rpc::ActionCx,
	job: Uuid,
	attempt: u32,
	blobs: Vec<ImageBlob>,
) -> rpc::Result<Vec<ImageUpload>> {
	worker(cx.context())?;

	if blobs.is_empty() || blobs.len() > MAX_IMAGE_BLOBS {
		return Err(rpc::Error::invalid(format!(
			"image_blobs: name between 1 and {MAX_IMAGE_BLOBS} layers"
		)));
	}

	if blobs.iter().any(|blob| blob.size > MAX_IMAGE_BLOB_BYTES) {
		return Err(too_large(&format!(
			"one of the image's layers is over {} MiB, the most this cloud takes",
			MAX_IMAGE_BLOB_BYTES / 1024 / 1024
		)));
	}

	if blobs
		.iter()
		.fold(0_u64, |total, blob| total.saturating_add(blob.size))
		> MAX_IMAGE_BYTES
	{
		return Err(too_large(&format!(
			"the image is over {} MiB, the most this cloud takes",
			MAX_IMAGE_BYTES / 1024 / 1024
		)));
	}

	let places = cx
		.mutate(BeginImage {
			job,
			attempt,
			blobs: blobs.clone(),
		})
		.await?;
	let services = services(cx.context())?;
	let shipping = services.shipping();
	blobs
		.iter()
		.zip(places)
		.map(|(blob, place)| {
			let Some(key) = place else {
				return Ok(ImageUpload::Stored);
			};
			let presigned = shipping.store.presign_put(
				Bucket::Sources,
				&key,
				blob.size,
				&blob.digest,
				shipping.settings.upload,
			)?;
			Ok(ImageUpload::Upload {
				ticket: UploadTicket {
					url: presigned.url,
					method: "PUT".to_owned(),
					headers: presigned.headers,
					expires_at: presigned.expires_at,
				},
			})
		})
		.collect()
}

/// `begin_image_upload`'s checks and rows: for each layer, the key it goes
/// under, or `None` when the project has it. Never registered.
#[derive(Clone, Serialize, Deserialize)]
struct BeginImage {
	job: Uuid,
	attempt: u32,
	blobs: Vec<ImageBlob>,
}

impl rpc::Operation for BeginImage {
	type Context = rpc::MutationCx;
	type Output = Vec<Option<String>>;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "begin_image_upload";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<Vec<Option<String>>>> + Send {
		begin(cx, self)
	}
}

/// When a piece nobody finished handing over is deleted: once the longest a
/// build may run has passed since it was last asked about, so nothing a
/// running build relies on goes.
fn unfinished(services: &Services) -> leptoskit_db::Timestamp {
	let settings = services.shipping().settings;
	leptoskit_db::now() + delta(settings.build_deadline) + delta(settings.upload)
}

/// The row for a piece of `building`'s image, kept until `expires_at` unless
/// the image is completed first.
async fn reserve(
	tx: &Tx,
	building: &Building,
	existing: Option<ImageObject>,
	blob: &ImageBlob,
	media_type: Option<&str>,
	expires_at: leptoskit_db::Timestamp,
) -> rpc::Result<ImageObject> {
	let size = i64::try_from(blob.size)
		.map_err(|_| rpc::Error::invalid("image_too_large: a layer's size is out of range"))?;

	let Some(mut row) = existing else {
		return Ok(NewImageObject {
			organization_id: building.organization,
			project_id: building.project,
			digest: blob.digest.as_str().to_owned(),
			size,
			media_type: media_type.map(str::to_owned),
			stored_at: None,
			expires_at: Some(expires_at),
		}
		.insert(tx)
		.await?);
	};

	// A digest names one sequence of bytes, so it has one size.
	if row.size != size {
		return Err(rpc::Error::conflict(format!(
			"image_size_conflict: {} was named with {} bytes before, not {}",
			blob.digest, row.size, blob.size
		)));
	}

	if row.stored_at.is_none() {
		row.expires_at = Some(expires_at);
		row.save(tx).await?;
	}

	Ok(row)
}

fn key(row: &ImageObject) -> rpc::Result<String> {
	let digest = Digest::parse(&row.digest)
		.map_err(|_| rpc::Error::server("an image's digest is malformed"))?;
	Ok(image_key(
		row.organization_id.uuid(),
		row.id.uuid(),
		&digest,
	))
}

async fn begin(cx: &rpc::MutationCx, args: BeginImage) -> rpc::Result<Vec<Option<String>>> {
	let building = building(cx, args.job, args.attempt).await?;
	let expires_at = unfinished(services(cx.context())?);
	let digests = args
		.blobs
		.iter()
		.map(|blob| blob.digest.as_str().to_owned())
		.collect();
	let mut known = rows(cx.tx(), building.project, digests).await?;
	let mut places = Vec::with_capacity(args.blobs.len());

	for blob in &args.blobs {
		let existing = known.remove(blob.digest.as_str());
		let row = reserve(cx.tx(), &building, existing, blob, None, expires_at).await?;
		places.push(if row.stored_at.is_some() {
			None
		} else {
			Some(key(&row)?)
		});
		// An image may use one layer twice.
		known.insert(row.digest.clone(), row);
	}

	Ok(places)
}

/// What a manifest names, as far as storing it needs.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
	schema_version: u32,
	#[serde(default)]
	media_type: Option<String>,
	config: ImageBlob,
	layers: Vec<ImageBlob>,
}

/// `text` as one image's manifest: its media type, and every piece it names,
/// once each.
fn parse_manifest(text: &str) -> rpc::Result<(String, Vec<ImageBlob>)> {
	let invalid = |why: &str| rpc::Error::invalid(format!("image_invalid: {why}"));

	if text.len() > MAX_IMAGE_MANIFEST_BYTES {
		return Err(invalid("its manifest is too long"));
	}

	let manifest: Manifest = serde_json::from_str(text).map_err(|_| {
		invalid(
			"its manifest isn't one image's; build for one platform, with no attestations beside \
			 the image",
		)
	})?;
	let media_type = manifest
		.media_type
		.unwrap_or_else(|| OCI_MANIFEST.to_owned());

	if manifest.schema_version != 2 || !MANIFEST_TYPES.contains(&media_type.as_str()) {
		return Err(invalid(
			"its manifest is of a kind this cloud doesn't store",
		));
	}

	let mut blobs: Vec<ImageBlob> = Vec::with_capacity(manifest.layers.len() + 1);

	for blob in std::iter::once(manifest.config).chain(manifest.layers) {
		if !blobs.iter().any(|known| known.digest == blob.digest) {
			blobs.push(blob);
		}
	}

	if blobs.len() > MAX_IMAGE_BLOBS {
		return Err(invalid("it has too many layers"));
	}

	Ok((media_type, blobs))
}

pub(crate) async fn complete_image_upload(
	cx: &rpc::ActionCx,
	job: Uuid,
	attempt: u32,
	manifest: String,
) -> rpc::Result<BuiltImage> {
	worker(cx.context())?;
	let (media_type, blobs) = parse_manifest(&manifest)?;
	let digest = Digest::of(manifest.as_bytes());
	let mut completing = CompleteImage {
		job,
		attempt,
		manifest: ImageBlob {
			digest: digest.clone(),
			size: manifest.len() as u64,
		},
		media_type,
		blobs,
		arrived: None,
	};
	let found = cx.mutate(completing.clone()).await?;
	let image = BuiltImage {
		repository: found.repository,
		digest,
	};

	if found.waiting.is_empty() {
		return Ok(image);
	}

	let services = services(cx.context())?.clone();
	let store = &services.shipping().store;
	let mut arrived = Vec::with_capacity(found.waiting.len());
	let mut layers = Vec::with_capacity(found.waiting.len());

	for piece in found.waiting {
		arrived.push(piece.row);

		if piece.manifest {
			store
				.put(Bucket::Sources, &piece.key, manifest.clone().into_bytes())
				.await?;
		} else {
			layers.push(piece);
		}
	}

	futures::stream::iter(layers)
		.map(|piece| async move {
			match store
				.arrived(Bucket::Sources, &piece.key, piece.size, &piece.digest)
				.await?
			{
				Verification::Matches => Ok(()),
				Verification::Mismatch(why) => {
					store.delete(Bucket::Sources, &piece.key).await?;
					Err(rpc::Error::conflict(format!(
						"image_upload_mismatch: {} isn't what was promised: {why}; upload it again",
						piece.digest
					)))
				}
				Verification::Missing => Err(rpc::Error::not_found(format!(
					"image_upload_missing: {} never arrived; PUT it to its ticket's address first",
					piece.digest
				))),
			}
		})
		.buffer_unordered(CONCURRENT_CHECKS)
		.try_collect::<Vec<()>>()
		.await?;

	completing.arrived = Some(arrived);
	cx.mutate(completing).await?;
	Ok(image)
}

/// `complete_image_upload`'s two steps: find what the image is still waiting
/// for, then record that `arrived` did. Never registered.
#[derive(Clone, Serialize, Deserialize)]
struct CompleteImage {
	job: Uuid,
	attempt: u32,
	manifest: ImageBlob,
	media_type: String,
	blobs: Vec<ImageBlob>,
	/// The rows whose objects were checked, in the second step.
	arrived: Option<Vec<Uuid>>,
}

/// What [`CompleteImage`] found.
#[derive(Clone, Serialize, Deserialize)]
struct Found {
	repository: String,
	/// The pieces with no object checked yet.
	waiting: Vec<Piece>,
}

/// A piece of an image, and where its bytes are.
#[derive(Clone, Serialize, Deserialize)]
struct Piece {
	row: Uuid,
	key: String,
	digest: Digest,
	size: u64,
	manifest: bool,
}

impl rpc::Operation for CompleteImage {
	type Context = rpc::MutationCx;
	type Output = Found;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "complete_image_upload";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<Found>> + Send {
		complete(cx, self)
	}
}

async fn complete(cx: &rpc::MutationCx, args: CompleteImage) -> rpc::Result<Found> {
	let building = building(cx, args.job, args.attempt).await?;
	let expires_at = unfinished(services(cx.context())?);
	let digests = args
		.blobs
		.iter()
		.chain([&args.manifest])
		.map(|blob| blob.digest.as_str().to_owned())
		.collect();
	let mut known = rows(cx.tx(), building.project, digests).await?;
	let manifest = known.remove(args.manifest.digest.as_str());
	let mut pieces = Vec::with_capacity(args.blobs.len() + 1);

	for blob in &args.blobs {
		let Some(row) = known.remove(blob.digest.as_str()) else {
			return Err(rpc::Error::not_found(format!(
				"image_upload_missing: the manifest names {}, which no `begin_image_upload` did",
				blob.digest
			)));
		};
		pieces.push((blob, Some(row), None));
	}

	pieces.push((&args.manifest, manifest, Some(args.media_type.as_str())));
	let mut waiting = Vec::new();

	for (blob, row, media_type) in pieces {
		let mut row = reserve(cx.tx(), &building, row, blob, media_type, expires_at).await?;

		if row.stored_at.is_some() {
			continue;
		}

		if args
			.arrived
			.as_ref()
			.is_some_and(|arrived| arrived.contains(&row.id.uuid()))
		{
			row.stored_at = Some(leptoskit_db::now());
			row.expires_at = None;
			row.save(cx.tx()).await?;
			continue;
		}

		waiting.push(Piece {
			row: row.id.uuid(),
			key: key(&row)?,
			digest: blob.digest.clone(),
			size: blob.size,
			manifest: media_type.is_some(),
		});
	}

	if args.arrived.is_some() && !waiting.is_empty() {
		return Err(rpc::Error::retry(
			"image_changed: part of the image was replaced while it was being stored; hand it over \
			 again",
		));
	}

	Ok(Found {
		repository: building.repository,
		waiting,
	})
}

/// The first image `output` names that was to be stored here for `job` and
/// wasn't.
pub(crate) async fn unstored<'o>(
	tx: &Tx,
	job: &Job,
	output: &'o BuildServerOutput,
) -> rpc::Result<Option<&'o BuiltImage>> {
	let StoredInput::BuildServer {
		image_upload: true, ..
	} = &job.input.0
	else {
		return Ok(None);
	};
	let Some(tenant) = jobs::tenant(tx, job).await? else {
		return Ok(None);
	};
	let project = Id::<Project>::from_uuid(tenant.project);

	for image in output.images() {
		let stored = ImageObject::query()
			.filter(|row| {
				row.project_id.eq(project)
					& row.digest.eq(image.digest.as_str())
					& row.media_type.is_not_null()
					& row.stored_at.is_not_null()
					& row.expires_at.is_null()
			})
			.exists(tx)
			.await?;

		if !stored {
			return Ok(Some(image));
		}
	}

	Ok(None)
}

// --- Letting go -------------------------------------------------------------

/// Marks everything stored for `project` to be deleted, as the project is.
pub(crate) async fn forget_project(tx: &Tx, project: Id<Project>) -> rpc::Result<()> {
	ImageObject::update()
		.filter(|row| row.project_id.eq(project))
		.set(|row| row.expires_at, Some(leptoskit_db::now()))
		.run(tx)
		.await?;
	Ok(())
}

/// Deletes what nobody finished handing over, and what a deleted project
/// left.
pub(crate) async fn sweep(services: &Services, batch: u64) -> rpc::Result<u32> {
	let db = services.db();
	let now = leptoskit_db::now();
	let expired = ImageObject::query()
		.filter(|row| row.expires_at.lt(now))
		.limit(batch)
		.all(db)
		.await?;
	let mut keys = Vec::new();

	for candidate in expired {
		let id = candidate.id;
		let gone = jobs::serializable(db, move |tx| {
			Box::pin(async move {
				// Read again: a build that names the same layer since the
				// candidates were listed keeps it.
				let Some(row) = ImageObject::query()
					.filter(|row| row.id.eq(id) & row.expires_at.lt(leptoskit_db::now()))
					.first(tx)
					.await?
				else {
					return Ok(None);
				};
				let key = key(&row)?;
				row.destroy(tx).await?;
				Ok(Some(key))
			})
		})
		.await?;

		if let Some(key) = gone {
			// The row is gone first: an object without one is unreachable,
			// and its key is never used again.
			keys.push(key);
		}
	}

	jobs::delete_objects(&services.shipping().store, Bucket::Sources, keys).await
}

// --- Pulling ----------------------------------------------------------------

/// Adds the reading half of the OCI distribution protocol to `router`, under
/// `/v2/`. It has a login of its own, so it goes outside the session's and
/// the CLI's layers.
///
/// The routes are added one by one: merging in a router of them would put
/// its fallback in the place of `router`'s, which its layers answer from.
pub(crate) fn serve(router: Router, services: &Services) -> Router {
	router
		.route("/v2/", get(version).with_state(services.clone()))
		.route(
			"/v2/{organization}/{project}/manifests/{reference}",
			get(manifest).with_state(services.clone()),
		)
		.route(
			"/v2/{organization}/{project}/blobs/{digest}",
			get(blob).with_state(services.clone()),
		)
}

const API_VERSION: (HeaderName, &str) = (
	HeaderName::from_static("docker-distribution-api-version"),
	"registry/2.0",
);
const CONTENT_DIGEST: HeaderName = HeaderName::from_static("docker-content-digest");
/// Nothing on the way may keep an answer, or change its bytes: a client
/// checks them against a digest.
const PRIVATE: (HeaderName, &str) = (header::CACHE_CONTROL, "private, no-store, no-transform");

/// An error as the protocol writes it.
fn refusal(status: StatusCode, code: &str, message: &str) -> Response {
	(
		status,
		[
			API_VERSION,
			PRIVATE,
			(header::CONTENT_TYPE, "application/json"),
		],
		serde_json::json!({ "errors": [{ "code": code, "message": message }] }).to_string(),
	)
		.into_response()
}

fn unauthorized() -> Response {
	let mut response = refusal(
		StatusCode::UNAUTHORIZED,
		"UNAUTHORIZED",
		"sign in with the login this cloud gave the project's cluster",
	);
	response.headers_mut().insert(
		header::WWW_AUTHENTICATE,
		header::HeaderValue::from_static("Basic realm=\"LeptosKit Cloud images\""),
	);
	response
}

/// Whether the protocol is spoken here, and whether the caller's login is
/// one: what `docker login` asks.
async fn version(State(services): State<Services>, headers: HeaderMap) -> Response {
	if services.shipping().images.admitted(&headers).is_none() {
		return unauthorized();
	}

	(
		[
			API_VERSION,
			PRIVATE,
			(header::CONTENT_TYPE, "application/json"),
		],
		"{}",
	)
		.into_response()
}

/// The stored piece `digest` of the project the caller may pull, or the
/// answer that says why not.
async fn piece(
	services: &Services,
	headers: &HeaderMap,
	organization: &str,
	project: &str,
	digest: &str,
	manifest: bool,
) -> Result<ImageObject, Box<Response>> {
	let name = format!("{organization}/{project}");

	// Another project's images and ones that don't exist are refused the
	// same way.
	if services.shipping().images.admitted(headers).as_ref() != Some(&name) {
		return Err(Box::new(unauthorized()));
	}

	let (code, what) = if manifest {
		("MANIFEST_UNKNOWN", "manifest")
	} else {
		("BLOB_UNKNOWN", "layer")
	};
	let unknown = || {
		Box::new(refusal(
			StatusCode::NOT_FOUND,
			code,
			&format!("this project has no such {what}; images are named by digest, not by tag"),
		))
	};
	let (Ok(project), Ok(digest)) = (Uuid::parse_str(project), Digest::parse(digest)) else {
		return Err(unknown());
	};
	let project = Id::<Project>::from_uuid(project);

	match ImageObject::query()
		.filter(|row| {
			row.project_id.eq(project)
				& row.digest.eq(digest.as_str())
				& row.stored_at.is_not_null()
				& row.expires_at.is_null()
		})
		.first(services.db())
		.await
	{
		Ok(Some(row)) if row.media_type.is_some() == manifest => Ok(row),
		Ok(_) => Err(unknown()),
		Err(_) => Err(Box::new(unavailable())),
	}
}

fn unavailable() -> Response {
	refusal(
		StatusCode::SERVICE_UNAVAILABLE,
		"UNAVAILABLE",
		"the image can't be read right now; try again",
	)
}

/// `Cache-Control` for an OCI manifest addressed by an immutable digest.
const IMMUTABLE_MANIFEST_CACHE_CONTROL: &str = "private, max-age=31536000, immutable";

/// `Cache-Control` header value for an OCI manifest reference: immutable when
/// addressed by `sha256:` digest, uncached otherwise.
fn manifest_cache_control(reference: &str) -> &'static str {
	if reference.starts_with("sha256:") {
		IMMUTABLE_MANIFEST_CACHE_CONTROL
	} else {
		PRIVATE.1
	}
}

async fn manifest(
	State(services): State<Services>,
	Path((organization, project, reference)): Path<(String, String, String)>,
	headers: HeaderMap,
) -> Response {
	let row = match piece(
		&services,
		&headers,
		&organization,
		&project,
		&reference,
		true,
	)
	.await
	{
		Ok(row) => row,
		Err(refusal) => return *refusal,
	};
	let etag = format!("\"{}\"", row.digest);
	let cache_control = manifest_cache_control(&reference);

	if super::control::if_none_match_matches(&headers, &etag) {
		return (
			StatusCode::NOT_MODIFIED,
			[
				(API_VERSION.0, API_VERSION.1.to_owned()),
				(header::CACHE_CONTROL, cache_control.to_owned()),
				(CONTENT_DIGEST, row.digest),
				(header::ETAG, etag),
			],
		)
			.into_response();
	}

	let Ok(key) = key(&row) else {
		return unavailable();
	};

	match services.shipping().store.get(Bucket::Sources, &key).await {
		Ok(Some(bytes)) => {
			let media_type = row.media_type.unwrap_or_else(|| OCI_MANIFEST.to_owned());
			(
				[
					(API_VERSION.0, API_VERSION.1.to_owned()),
					(header::CACHE_CONTROL, cache_control.to_owned()),
					(CONTENT_DIGEST, row.digest),
					(header::ETAG, etag),
					(header::CONTENT_TYPE, media_type),
				],
				bytes,
			)
				.into_response()
		}
		Ok(None) | Err(_) => unavailable(),
	}
}

async fn blob(
	State(services): State<Services>,
	Path((organization, project, digest)): Path<(String, String, String)>,
	method: Method,
	headers: HeaderMap,
) -> Response {
	let row = match piece(&services, &headers, &organization, &project, &digest, false).await {
		Ok(row) => row,
		Err(refusal) => return *refusal,
	};

	if method == Method::HEAD {
		return (
			[
				(API_VERSION.0, API_VERSION.1.to_owned()),
				(PRIVATE.0, PRIVATE.1.to_owned()),
				(CONTENT_DIGEST, row.digest),
				(header::CONTENT_TYPE, "application/octet-stream".to_owned()),
				(header::CONTENT_LENGTH, row.size.to_string()),
			],
			(),
		)
			.into_response();
	}

	let shipping = services.shipping();
	let presigned = key(&row).ok().and_then(|key| {
		shipping
			.store
			.presign_get(Bucket::Sources, &key, shipping.settings.download)
			.ok()
	});

	match presigned {
		Some(presigned) => (
			StatusCode::TEMPORARY_REDIRECT,
			[
				(API_VERSION.0, API_VERSION.1.to_owned()),
				(PRIVATE.0, PRIVATE.1.to_owned()),
				(CONTENT_DIGEST, row.digest),
				(header::LOCATION, presigned.url),
			],
		)
			.into_response(),
		None => unavailable(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn manifest_cache_control_distinguishes_digest_from_tag_references() {
		assert_eq!(
			manifest_cache_control(
				"sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
			),
			IMMUTABLE_MANIFEST_CACHE_CONTROL
		);
		assert_eq!(manifest_cache_control("latest"), PRIVATE.1);
		assert_eq!(manifest_cache_control("v1.2.3"), PRIVATE.1);
	}
}
