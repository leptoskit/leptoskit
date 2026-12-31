//! Publishing a channel from a [`ReleaseStore`] to a bucket, so an object
//! store behind a CDN can be the registry with no server running.
//!
//! The bucket is a mirror of the store's static [`crate::layout`]. A publish
//! uploads every release newer than the one the bucket's `index.json` names,
//! oldest first, and writes `index.json` last: a device never learns of a
//! release whose container, signature, or deltas are not there yet, and an
//! interrupted publish leaves the channel on its previous release until it
//! is run again.
//!
//! [`pull_channel`] goes the other way: it copies the bucket's newest
//! release into a store, so a CI runner that starts from nothing can number
//! its next build and compute a delta from what devices run, without keeping
//! the store between runs.
//!
//! The bucket needs no trust. Clients verify the signed manifest in
//! `index.json` before downloading anything, so whoever controls the bucket
//! can withhold updates but cannot ship code or roll devices back. The same
//! goes for [source approvals](crate::provenance): each is signed by its
//! approver, so the bucket can drop them but not forge them.

use semver::Version;

use crate::CodePushError;
use crate::installed::UpdateConfiguration;
use crate::layout::ObjectKey;
use crate::layout::ObjectKind;
use crate::layout::RegistryIndex;
use crate::layout::StaticObject;
use crate::layout::release_name;
use crate::manifest::BundleManifest;
use crate::manifest::container_manifest;
use crate::manifest::hash_bytes;
use crate::provenance::ReleaseApprovals;
use crate::rollout::Track;
use crate::signing::TrustedKeys;
use crate::store::ReleaseRecord;
use crate::store::ReleaseStore;

/// Metadata returned by a lightweight existence check ([`Bucket::head`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectMetadata {
	/// The object's byte length, when reported by the bucket.
	pub content_length: Option<u64>,
	/// The object's hex SHA-256 digest, when reported by the bucket (for
	/// example via a checksum header such as `x-amz-checksum-sha256`).
	pub sha256: Option<String>,
	/// The object's raw `ETag` header value, if present.
	pub etag: Option<String>,
}

/// Outcome of a lightweight [`Bucket::head`] check.
#[allow(variant_size_differences)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectHead {
	/// The backend does not implement metadata-only checks; callers fall back
	/// to [`Bucket::get`].
	Unsupported,
	/// The object does not exist in the bucket.
	Missing,
	/// The object exists in the bucket with the reported metadata.
	Present(ObjectMetadata),
}

/// An object store a channel is published to, such as an S3-compatible
/// bucket.
pub trait Bucket {
	/// Reads an object, returning `None` when it does not exist. Enforce
	/// [`crate::ObjectKind::max_bytes`] while reading the response body.
	fn get(&mut self, key: &ObjectKey) -> Result<Option<Vec<u8>>, CodePushError>;

	/// Checks whether an object exists and returns its metadata without
	/// downloading its body.
	///
	/// Backends that support HTTP `HEAD` or metadata lookup (such as S3
	/// `HeadObject` with SHA-256 checksums or strong SHA-256 `ETag`s) should
	/// override this so [`publish_channel`] avoids downloading existing
	/// multi-megabyte bundles. The default returns [`ObjectHead::Unsupported`],
	/// falling back cleanly to [`Self::get`].
	fn head(&mut self, _key: &ObjectKey) -> Result<ObjectHead, CodePushError> {
		Ok(ObjectHead::Unsupported)
	}

	/// Writes an object, replacing any existing one, with the
	/// [`crate::ObjectKind::content_type`] and
	/// [`crate::ObjectKind::cache_control`] of its key.
	fn put(&mut self, object: &StaticObject) -> Result<(), CodePushError>;
}

/// What a publish did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishReport {
	/// The version of the release `index.json` now names.
	pub version: Version,
	/// The build of the release `index.json` now names.
	pub build: u64,
	/// The releases uploaded, oldest first, as `version+build`.
	pub releases: Vec<String>,
	/// The releases whose approvals gained approvals from the store, as
	/// `version+build`.
	pub approvals: Vec<String>,
	/// How many objects were written, the index included.
	pub written: usize,
	/// How many release files were already in the bucket with the same
	/// contents, from an earlier, interrupted publish.
	pub already_present: usize,
}

/// Publishes a channel's releases from `store` to `bucket`.
///
/// Uploads every release newer than the one the bucket's `index.json` names
/// and then points the index at the store's newest release. Running it again
/// after a failure resumes where it stopped; running it with nothing new
/// writes nothing.
/// Optional deltas above [`ObjectKind::max_bytes`] are omitted, so clients
/// download the full release instead.
///
/// Approvals are the one release file that grows after publishing, so they
/// are reconciled for every release in the store, before the index: the
/// bucket keeps every approval it already holds and gains the store's. A
/// bucket approvals file that does not parse is a
/// [`CodePushError::RegistryConflict`] rather than something to overwrite.
///
/// Releases are immutable, so a release file that already exists in the
/// bucket must match the store's copy byte for byte, and the release the
/// bucket's index names must be the same release in the store. Fails with:
///
/// - [`CodePushError::NoReleases`] when the store has nothing on the channel;
/// - [`CodePushError::Unsigned`] when the newest release has no signature;
/// - [`CodePushError::RegistryAhead`] when the bucket names a newer release
///   than the store holds;
/// - [`CodePushError::RegistryConflict`] when the bucket holds different
///   contents for a release or file the store also has.
///
/// One publisher per channel at a time: the read-compare-write of each object
/// is not atomic against another publisher writing the same bucket.
/// For governed channels the local release signer is the trust anchor.
/// Use [`publish_channel_with_keys`] during rotation or with configured pins.
pub fn publish_channel(
	store: &ReleaseStore,
	app: &str,
	channel: &str,
	bucket: &mut impl Bucket,
) -> Result<PublishReport, CodePushError> {
	publish(store, app, channel, bucket, None, None)
}

/// Publish with explicit publisher pins for both the local and remote
/// rollout and release signatures, including during key rotation.
pub fn publish_channel_with_keys(
	store: &ReleaseStore,
	track: Track<'_>,
	bucket: &mut impl Bucket,
) -> Result<PublishReport, CodePushError> {
	publish(
		store,
		track.app,
		track.channel,
		bucket,
		Some(track.keys),
		None,
	)
}

impl UpdateConfiguration {
	fn verify_registry_target(&self, index: &RegistryIndex) -> Result<(), CodePushError> {
		self.verify_target(&index.release.manifest)?;

		if self.track.is_some() && index.rollout.is_none() {
			return Err(CodePushError::Activation(
				"native tracks require a signed rollout".into(),
			));
		}

		Ok(())
	}

	/// Publishes only records this archived store build trusts. A copied
	/// release directory or foreign bucket index fails before any writes.
	pub fn publish_channel(
		&self,
		store: &ReleaseStore,
		bucket: &mut impl Bucket,
	) -> Result<PublishReport, CodePushError> {
		if let Some(track) = &self.track {
			track.verify_pin(self)?;
		}

		let keys = TrustedKeys::from_hex(&self.public_keys)?;
		publish(
			store,
			&self.app,
			&self.channel,
			bucket,
			Some(&keys),
			Some(self),
		)
	}

	/// Seeds a publisher store with the same track and key checks a host
	/// makes before fetching a payload, in addition to project key policy.
	pub fn pull_channel(
		&self,
		store: &ReleaseStore,
		bucket: &mut impl Bucket,
		trusted: &TrustedKeys,
	) -> Result<PullReport, CodePushError> {
		if let Some(track) = &self.track {
			track.verify_pin(self)?;
		}

		pull(store, &self.app, &self.channel, bucket, trusted, Some(self))
	}
}

fn publish(
	store: &ReleaseStore,
	app: &str,
	channel: &str,
	bucket: &mut impl Bucket,
	trusted: Option<&TrustedKeys>,
	host: Option<&UpdateConfiguration>,
) -> Result<PublishReport, CodePushError> {
	let _lock = store.lock_channel(app, channel)?;
	let records = store.list(app, channel)?;

	if let (Some(host), Some(keys)) = (host, trusted) {
		for record in &records {
			keys.verify(&record.manifest, record.signature.as_ref())?;
			host.verify_target(&record.manifest)?;
		}
	}

	let latest = records
		.first()
		.ok_or_else(|| CodePushError::NoReleases(format!("{app}/{channel}")))?;
	let latest_name = release_name(&latest.manifest.version, latest.manifest.build);

	let Some(signature) = &latest.signature else {
		return Err(CodePushError::Unsigned(format!(
			"{app}/{channel}/{latest_name}"
		)));
	};

	let index_key = ObjectKey::index(app, channel);
	let index = store
		.registry_index(app, channel)?
		.ok_or_else(|| CodePushError::NotFound(index_key.as_str().into()))?;

	if index.release.manifest != latest.manifest || index.release.signature != latest.signature {
		return Err(CodePushError::RegistryConflict(format!(
			"{app}/{channel} latest release (sign its rollout before publishing)"
		)));
	}

	let remote_bytes = bucket.get(&index_key)?;
	let remote = remote_bytes
		.as_deref()
		.map(RegistryIndex::parse)
		.transpose()?;

	if let Some(host) = host {
		host.verify_registry_target(&index)?;

		if let Some(remote) = &remote {
			host.verify_registry_target(remote)?;
		}
	}

	if trusted.is_some()
		|| index.rollout.is_some()
		|| remote.as_ref().is_some_and(|index| index.rollout.is_some())
	{
		let local_keys;
		let keys = if let Some(keys) = trusted {
			keys
		} else {
			local_keys = TrustedKeys::from_hex([&signature.public_key])?;
			&local_keys
		};

		if let Some(policy) = index.verify_change(Track { app, channel, keys }, remote.as_ref())? {
			let now = std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map_err(|error| CodePushError::Activation(error.to_string()))?;
			policy.check_expiry(now.as_secs())?;
		}
	}
	let remote_id = remote.as_ref().map(|index| {
		(
			&index.release.manifest.version,
			index.release.manifest.build,
		)
	});

	if let (Some(remote), Some(remote_id)) = (&remote, remote_id) {
		let remote_name = release_name(remote_id.0, remote_id.1);

		if remote_id > latest.id() {
			return Err(CodePushError::RegistryAhead {
				registry: remote_name,
				store: latest_name,
			});
		}

		let diverged = records.iter().any(|record| {
			record.id() == remote_id
				&& record.manifest.bundle_hash() != remote.release.manifest.bundle_hash()
		});

		if diverged {
			return Err(CodePushError::RegistryConflict(format!(
				"{app}/{channel}/{remote_name}"
			)));
		}
	}

	let mut report = PublishReport {
		version: latest.manifest.version.clone(),
		build: latest.manifest.build,
		releases: Vec::new(),
		approvals: Vec::new(),
		written: 0,
		already_present: 0,
	};
	let pending = records
		.iter()
		.rev()
		.filter(|record| remote_id.is_none_or(|remote_id| record.id() > remote_id));

	for record in pending {
		for object in store.release_objects(record)? {
			if object.key.kind() == ObjectKind::Delta
				&& object.bytes.len() as u64 > ObjectKind::Delta.max_bytes()
			{
				continue;
			}

			publish_object(bucket, &object, &mut report)?;
		}

		report.releases.push(release_name(
			&record.manifest.version,
			record.manifest.build,
		));
	}

	publish_approvals(store, &records, bucket, &mut report)?;

	if remote.as_ref() != Some(&index) {
		// An upload can take minutes. Refuse to overwrite a pause or other
		// publication observed in the meantime. The final GET/PUT still
		// requires one publisher per channel.
		if bucket.get(&index_key)? != remote_bytes {
			return Err(CodePushError::RegistryConflict(index_key.as_str().into()));
		}

		bucket.put(&StaticObject {
			key: index_key,
			bytes: index.bytes()?,
		})?;
		report.written += 1;
	}

	Ok(report)
}

/// Uploads one immutable release object unless the bucket already holds the
/// exact bytes, preferring [`Bucket::head`] over downloading multi-megabyte
/// bundles via [`Bucket::get`].
fn publish_object(
	bucket: &mut impl Bucket,
	object: &StaticObject,
	report: &mut PublishReport,
) -> Result<(), CodePushError> {
	match bucket.head(&object.key)? {
		ObjectHead::Missing => {
			bucket.put(object)?;
			report.written += 1;
			Ok(())
		}
		ObjectHead::Present(metadata) => {
			let expected_len = object.bytes.len() as u64;
			if metadata
				.content_length
				.is_some_and(|length| length != expected_len)
			{
				return Err(CodePushError::RegistryConflict(
					object.key.as_str().to_owned(),
				));
			}

			let remote_sha256 = metadata
				.sha256
				.as_deref()
				.map(str::trim)
				.filter(|digest| !digest.is_empty())
				.or_else(|| metadata.etag.as_deref().and_then(quoted_sha256_etag));

			if let Some(remote_sha256) = remote_sha256 {
				if remote_sha256.eq_ignore_ascii_case(&hash_bytes(&object.bytes)) {
					report.already_present += 1;
					Ok(())
				} else {
					Err(CodePushError::RegistryConflict(
						object.key.as_str().to_owned(),
					))
				}
			} else {
				publish_object_via_get(bucket, object, report)
			}
		}
		ObjectHead::Unsupported => publish_object_via_get(bucket, object, report),
	}
}

fn publish_object_via_get(
	bucket: &mut impl Bucket,
	object: &StaticObject,
	report: &mut PublishReport,
) -> Result<(), CodePushError> {
	match bucket.get(&object.key)? {
		Some(existing) if existing == object.bytes => report.already_present += 1,
		Some(_) => {
			return Err(CodePushError::RegistryConflict(
				object.key.as_str().to_owned(),
			));
		}
		None => {
			bucket.put(object)?;
			report.written += 1;
		}
	}

	Ok(())
}

/// Extracts a strong quoted 64-character hex SHA-256 digest from an `ETag`.
///
/// Weak tags (`W/"..."`), 32-hex MD5 tags, and multipart S3 tags return `None`
/// so callers fall back to a byte-for-byte read.
fn quoted_sha256_etag(etag: &str) -> Option<&str> {
	let inner = etag.trim().strip_prefix('"')?.strip_suffix('"')?;
	(inner.len() == 64 && inner.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(inner)
}

/// Uploads the store's approvals of every release in `records`, merged into
/// the bucket's, counting what it wrote and what was already there.
fn publish_approvals(
	store: &ReleaseStore,
	records: &[ReleaseRecord],
	bucket: &mut impl Bucket,
	report: &mut PublishReport,
) -> Result<(), CodePushError> {
	for record in records.iter().rev() {
		let Some(local) = store.approvals(&record.manifest)? else {
			continue;
		};

		if merge_approvals(bucket, &record.manifest, local)? {
			report.written += 1;
			report.approvals.push(release_name(
				&record.manifest.version,
				record.manifest.build,
			));
		} else {
			report.already_present += 1;
		}
	}

	Ok(())
}

/// Adds `local` to the bucket's approvals of the release `manifest`
/// describes, keeping every approval the bucket already has. Returns whether
/// anything was written.
fn merge_approvals(
	bucket: &mut impl Bucket,
	manifest: &BundleManifest,
	local: ReleaseApprovals,
) -> Result<bool, CodePushError> {
	let key = ObjectKey::approvals_of(manifest);
	let conflict = || CodePushError::RegistryConflict(key.as_str().to_owned());

	let remote = match bucket.get(&key)? {
		Some(bytes) => Some(ReleaseApprovals::from_slice(&bytes).map_err(|_| conflict())?),
		None => None,
	};

	let present = remote.is_some();
	let mut merged = remote.unwrap_or_else(ReleaseApprovals::empty);

	if merged.merge(local.approvals)? == 0 && present {
		return Ok(false);
	}

	bucket.put(&StaticObject {
		key,
		bytes: merged.to_vec()?,
	})?;
	Ok(true)
}

/// What a pull did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullReport {
	/// The bucket has no `index.json` for the channel yet.
	Empty,
	/// The bucket's newest release is in the store.
	Pulled {
		/// The version of the bucket's newest release.
		version: Version,
		/// The build of the bucket's newest release.
		build: u64,
		/// Whether the release was new to the store, rather than already in it.
		imported: bool,
	},
}

/// Copies the newest release on a channel from `bucket` into `store`.
///
/// The release is verified before anything is written: `index.json` must be
/// in a format this build reads, name `app` and `channel`, and be signed by
/// one of `trusted`; the container must carry exactly that signed manifest,
/// which is checked before any file is decompressed; and every file must
/// match its hash in it. A bucket can therefore not plant a release in the
/// store that the next publish would build on, nor make the runner inflate
/// files the publisher never released.
/// Container size, expansion, metadata and file count are bounded as
/// described by [`crate::read_container`].
///
/// Only the newest release is pulled. It is all the next release needs: the
/// version and build to number from, and the container to compute the delta
/// against, which is the one devices on the channel run.
///
/// Fails with [`CodePushError::RegistryConflict`] when the store already
/// holds a different release under the same version and build.
pub fn pull_channel(
	store: &ReleaseStore,
	app: &str,
	channel: &str,
	bucket: &mut impl Bucket,
	trusted: &TrustedKeys,
) -> Result<PullReport, CodePushError> {
	pull(store, app, channel, bucket, trusted, None)
}

fn pull(
	store: &ReleaseStore,
	app: &str,
	channel: &str,
	bucket: &mut impl Bucket,
	trusted: &TrustedKeys,
	host: Option<&UpdateConfiguration>,
) -> Result<PullReport, CodePushError> {
	let Some(index_bytes) = bucket.get(&ObjectKey::index(app, channel))? else {
		return Ok(PullReport::Empty);
	};
	let index = RegistryIndex::parse(&index_bytes)?;
	let track = Track {
		app,
		channel,
		keys: trusted,
	};
	let _lock = store.lock_channel(app, channel)?;
	let previous = store.registry_index(app, channel)?;

	if index.rollout.is_some()
		|| previous
			.as_ref()
			.is_some_and(|index| index.rollout.is_some())
	{
		// A fresh runner may need to renew an expired policy. It still has
		// to authenticate that revision and cannot discard or rewind it.
		index.verify_change(track, previous.as_ref())?;
	} else {
		index.verify(track)?;
	}
	let manifest = &index.release.manifest;
	let signature = index
		.release
		.signature
		.as_ref()
		.expect("verified signature");

	if let Some(host) = host {
		host.verify_registry_target(&index)?;
		index.verify(Track {
			app,
			channel,
			keys: &TrustedKeys::from_hex(&host.public_keys)?,
		})?;
	}

	let (version, build) = (&manifest.version, manifest.build);
	let release_key = ObjectKey::release(app, channel, version, build);
	let container = bucket
		.get(&release_key)?
		.ok_or_else(|| CodePushError::NotFound(release_key.as_str().to_owned()))?;
	// The container's own manifest declares how large each file inflates, so
	// it must be the signed one before anything is decompressed.
	let (container_manifest, _) = container_manifest(&container)?;

	if container_manifest.bundle_hash() != manifest.bundle_hash() {
		return Err(CodePushError::HashMismatch {
			path: release_key.as_str().to_owned(),
			expected: manifest.bundle_hash(),
			actual: container_manifest.bundle_hash(),
		});
	}

	// Importing checks every file against the manifest.
	let imported = match store.import_files(&container, signature) {
		Ok(imported) => imported,
		Err(CodePushError::ReleaseExists(release)) => {
			return Err(CodePushError::RegistryConflict(release));
		}
		Err(error) => return Err(error),
	};

	if index.rollout.is_some() {
		if previous.as_ref() != Some(&index) {
			store.write_index(app, channel, &index)?;
		}
	} else {
		store.refresh_index(app, channel)?;
	}

	Ok(PullReport::Pulled {
		version: version.clone(),
		build,
		imported,
	})
}
