//! The publisher-side release store: versioned releases on channels, with
//! on-ingest deltas against the previous release, kept in the static
//! [`crate::layout`] so the store directory can be hosted as is.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::io::Read;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::PoisonError;
use std::sync::RwLock;
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
#[cfg(test)]
use std::sync::atomic::Ordering;
use std::time::SystemTime;

use semver::Version;

use crate::CodePushError;
use crate::delta::Delta;
use crate::delta::create_delta_with_hashes;
use crate::durable;
use crate::durable::write_atomically;
use crate::layout::ChannelIndex;
use crate::layout::DELTAS_DIR;
use crate::layout::INDEX_FORMAT_VERSION;
use crate::layout::ObjectKey;
use crate::layout::ObjectKind;
use crate::layout::RELEASE_FILE;
use crate::layout::ROLLOUT_INDEX_VERSION;
use crate::layout::RegistryIndex;
use crate::layout::SIGNATURE_FILE;
use crate::layout::StaticObject;
use crate::layout::binary_delta_file_name;
use crate::layout::channel_path;
use crate::layout::delta_file_name;
use crate::layout::parse_binary_delta_file_name;
use crate::layout::parse_delta_file_name;
use crate::layout::parse_release_name;
use crate::layout::release_path;
use crate::manifest::BundleManifest;
use crate::manifest::bounded_container_manifest;
use crate::manifest::container_bytes;
use crate::manifest::hash_bytes;
use crate::manifest::pack_directory;
use crate::manifest::read_container;
use crate::manifest::read_container_manifest_from_file;
use crate::provenance::ReleaseApprovals;
use crate::provenance::SignedApproval;
use crate::rollout::Rollout;
use crate::rollout::Track;
use crate::signing::ReleaseSignature;
use crate::signing::ReleaseSigningKey;

// Publisher metadata only; static clients continue to use the public layout.
const CONTAINER_HASH_FILE: &str = "release.sha256";

/// A stored release: its manifest, its container bytes, and its publisher
/// signature.
#[derive(Debug, Clone)]
pub struct ReleaseRecord {
	/// The release manifest.
	pub manifest: BundleManifest,
	/// The full container bytes.
	pub container: Vec<u8>,
	/// The publisher signature over the manifest. `None` only for a release
	/// published before signing existed, which clients reject.
	pub signature: Option<ReleaseSignature>,
}

impl ReleaseRecord {
	/// The `index.json` that points at this release.
	pub fn channel_index(&self) -> ChannelIndex {
		ChannelIndex {
			format_version: INDEX_FORMAT_VERSION,
			manifest: self.manifest.clone(),
			signature: self.signature.clone(),
		}
	}

	/// The version and build, which order releases on a channel.
	pub(crate) fn id(&self) -> (&Version, u64) {
		(&self.manifest.version, self.manifest.build)
	}
}

/// What an ingest published: the new release, and the delta to it from the
/// release that was the channel's newest before it.
#[derive(Debug, Clone)]
pub struct IngestedRelease {
	/// The new release.
	pub record: ReleaseRecord,
	/// The delta from the previous newest release, when there was one with
	/// different contents and the delta is at most three quarters of the
	/// container's size; a device downloads the container otherwise.
	pub delta_from_previous: Option<Delta>,
}

/// What attaching approvals did to one release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedApprovals {
	/// The release, as `app/channel/version+build`.
	pub release: String,
	/// How many of the approvals were new to it.
	pub added: usize,
	/// How many approvals it holds now.
	pub total: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
	len: u64,
	modified: Option<SystemTime>,
}

impl FileStamp {
	fn from_metadata(metadata: &fs::Metadata) -> Self {
		Self {
			len: metadata.len(),
			modified: metadata.modified().ok(),
		}
	}
}

#[derive(Debug, Clone)]
struct CachedReleaseEntry {
	manifest: BundleManifest,
	signature: Option<ReleaseSignature>,
}

#[derive(Debug, Clone)]
struct CachedReleaseMeta {
	lkb_stamp: FileStamp,
	sig_stamp: Option<FileStamp>,
	header_len: usize,
	header_hash: String,
	/// `None` caches an unsupported container format version skipped by `list`.
	parsed: Option<CachedReleaseEntry>,
}

type ReleaseDir = ((Version, u64), PathBuf);

enum CacheLookup {
	Miss,
	UnsupportedFormat,
	Hit(Box<CachedReleaseEntry>),
}

/// Policy controlling automatic cleanup of older releases in a store or on
/// a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RetentionPolicy {
	/// How many historical releases to keep *in addition to* the currently
	/// active release (for example `1` keeps the active release plus its
	/// immediate rollback predecessor; `0` keeps only the active release).
	pub keep_previous: usize,
	/// Optional maximum age in seconds for superseded releases. When `Some`,
	/// releases older than `now - max_age_secs` that are not protected by the
	/// active index are also pruned.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_age_secs: Option<u64>,
}

impl Default for RetentionPolicy {
	fn default() -> Self {
		Self {
			keep_previous: 3,
			max_age_secs: None,
		}
	}
}

/// Summary of files and bytes reclaimed by an automatic or explicit cleanup.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CleanupReport {
	/// Number of old release directories removed.
	pub removed_releases: usize,
	/// Number of orphaned temporary files or directories removed.
	pub removed_temp_files: usize,
	/// Total disk bytes reclaimed.
	pub bytes_reclaimed: u64,
}

/// An on-disk registry of releases, kept in the static [`crate::layout`]:
/// `<root>/<app>/<channel>/index.json`, and per release
/// `<version>+<build>/release.lkb`, `release.sig`,
/// `deltas/<base hash>.lkdelta`, `deltas/<base hash>.jsondelta`, and, once
/// approvers have approved it, `approvals/<bundle hash>.json`. The directory
/// is the whole registry state: the axum routes in [`crate::routes`] are a
/// thin reader over it, and any static file server or bucket holding a copy
/// serves the same thing.
///
/// Releases are immutable once ingested. A release directory is assembled
/// whole, container, signature, and delta, under a uniquely named temporary
/// directory next to it, synced, and renamed into place, so no reader ever
/// sees a release with some of its files, and an ingest that dies part way
/// leaves only a temporary directory that nothing reads. The rename is the
/// lock on the release: it never replaces a release directory, so of two
/// concurrent ingests of the same version and build exactly one wins and the
/// other gets [`CodePushError::ReleaseExists`]. Only the winner then writes
/// `index.json`, so a static reader never learns of a release before its
/// files exist.
#[derive(Debug, Clone)]
pub struct ReleaseStore {
	root: PathBuf,
	cache: Arc<RwLock<HashMap<PathBuf, CachedReleaseMeta>>>,
	emit_binary_deltas: bool,
	#[cfg(test)]
	parse_count: Arc<AtomicUsize>,
}

impl ReleaseStore {
	/// A store rooted at `root`, created if missing.
	pub fn open(root: impl Into<PathBuf>) -> Result<Self, CodePushError> {
		let root = root.into();
		fs::create_dir_all(&root)?;
		Ok(Self {
			root,
			cache: Arc::new(RwLock::new(HashMap::new())),
			emit_binary_deltas: false,
			#[cfg(test)]
			parse_count: Arc::new(AtomicUsize::new(0)),
		})
	}

	/// Enables or disables emitting compact `LKD2` binary deltas (`.lkdelta`)
	/// alongside `.jsondelta` during [`Self::ingest_directory`].
	#[must_use]
	pub const fn with_binary_deltas(mut self, enabled: bool) -> Self {
		self.emit_binary_deltas = enabled;
		self
	}

	/// The store root.
	pub fn root(&self) -> &Path {
		&self.root
	}

	fn path_of(&self, key: &ObjectKey) -> PathBuf {
		self.root.join(key.as_str())
	}

	/// The directory of a release: `<root>/<app>/<channel>/<version>+<build>`.
	fn release_dir(&self, app: &str, channel: &str, version: &Version, build: u64) -> PathBuf {
		self.root.join(release_path(app, channel, version, build))
	}

	fn invalidate_release(&self, release_dir: &Path) {
		self.cache
			.write()
			.unwrap_or_else(PoisonError::into_inner)
			.remove(release_dir);
	}

	/// Ingests a directory as a new release on the channel, signed by
	/// `signer`.
	///
	/// Packs the directory into a container, signs its manifest, computes a
	/// delta against the current latest release, publishes them with the
	/// container hash in one directory rename, and then points the channel's
	/// `index.json` at the newest release. The delta is kept only when it is
	/// at most three quarters of the container's size. Fails with
	/// [`CodePushError::ReleaseExists`] when the version and build are already
	/// released on the channel. Once a channel has a rollout, its index
	/// stays on the previous release until [`Self::set_rollout`] signs the new one.
	#[expect(
		clippy::too_many_arguments,
		reason = "each argument is an independent part of the release identity"
	)]
	pub fn ingest_directory(
		&self,
		signer: &ReleaseSigningKey,
		app: &str,
		channel: &str,
		version: &Version,
		build: u64,
		dir: &Path,
		mandatory: bool,
	) -> Result<IngestedRelease, CodePushError> {
		let release_exists =
			|| CodePushError::ReleaseExists(format!("{app}/{channel}/{version}+{build}"));
		let release_dir = self.release_dir(app, channel, version, build);

		if release_dir.join(RELEASE_FILE).try_exists()? {
			return Err(release_exists());
		}

		let (mut manifest, blobs) = pack_directory(dir)?;
		manifest.app = app.into();
		manifest.channel = channel.into();
		manifest.version = version.clone();
		manifest.build = build;
		manifest.mandatory = mandatory;
		let signature = signer.sign(&manifest);

		// The container bytes are built once and become the single artifact:
		// what lands on disk, what the record carries, and what the delta is
		// computed against are the same bytes, so a client patched onto them
		// verifies.
		let container = container_bytes(&manifest, &blobs)?;
		bounded_container_manifest(&container)?;
		let container_hash = hash_bytes(&container);

		// Snapshot the previous release before the new one becomes visible,
		// so the delta is computed against it rather than against itself.
		let previous = self.latest(app, channel)?;

		let delta = match previous {
			Some(previous) if previous.manifest.bundle_hash() != manifest.bundle_hash() => {
				let prev_hash = self
					.container_hash(
						app,
						channel,
						&previous.manifest.version,
						previous.manifest.build,
					)
					.ok()
					.flatten()
					.unwrap_or_else(|| hash_bytes(&previous.container));
				worthwhile_deltas(
					&previous.container,
					prev_hash,
					&container,
					container_hash.clone(),
					self.emit_binary_deltas,
				)?
			}

			_ => None,
		};

		let signature_json = serde_json::to_vec_pretty(&signature)?;
		let json_delta_path = delta.as_ref().and_then(|d| {
			d.json_bytes
				.as_ref()
				.map(|_| format!("{DELTAS_DIR}/{}", delta_file_name(&d.delta.base_hash)))
		});
		let bin_delta_path = delta.as_ref().and_then(|d| {
			d.binary_bytes.as_ref().map(|_| {
				format!(
					"{DELTAS_DIR}/{}",
					binary_delta_file_name(&d.delta.base_hash)
				)
			})
		});
		let mut files = vec![
			(RELEASE_FILE, container.as_slice()),
			(SIGNATURE_FILE, signature_json.as_slice()),
			(CONTAINER_HASH_FILE, container_hash.as_bytes()),
		];

		if let (Some(path), Some(Some(bytes))) = (
			&json_delta_path,
			delta.as_ref().map(|d| d.json_bytes.as_ref()),
		) {
			files.push((path.as_str(), bytes.as_slice()));
		}

		if let (Some(path), Some(Some(bytes))) = (
			&bin_delta_path,
			delta.as_ref().map(|d| d.binary_bytes.as_ref()),
		) {
			files.push((path.as_str(), bytes.as_slice()));
		}

		let _lock = self.lock_channel(app, channel)?;

		if !publish_release_dir(&release_dir, &files)? {
			return Err(release_exists());
		}

		self.invalidate_release(&release_dir);
		self.refresh_index(app, channel)?;

		Ok(IngestedRelease {
			record: ReleaseRecord {
				manifest,
				container,
				signature: Some(signature),
			},
			delta_from_previous: delta.map(|d| d.delta),
		})
	}

	/// Imports a release published elsewhere, such as a bucket's newest
	/// release, byte for byte: its container and the publisher signature
	/// that came with it.
	///
	/// The container is parsed and every file checked against its manifest,
	/// which names the app, channel, version, and build the release is stored
	/// under. The signature is stored, not verified: callers that take a
	/// release from an untrusted source check it against their trusted keys
	/// first, as [`crate::pull_channel`] does.
	///
	/// Returns `true` when the release was new to the store and `false` when
	/// the store already held these exact bytes, in which case the container
	/// hash is refreshed and a missing signature is written. Fails with
	/// [`CodePushError::ReleaseExists`] when the store holds a different
	/// release under the same version and build.
	pub fn import_release(
		&self,
		container: &[u8],
		signature: &ReleaseSignature,
	) -> Result<bool, CodePushError> {
		let (manifest, _) = bounded_container_manifest(container)?;
		let (app, channel) = (manifest.app.as_str(), manifest.channel.as_str());
		let _lock = self.lock_channel(app, channel)?;
		let imported = self.import_files(container, signature)?;
		self.refresh_index(app, channel)?;
		Ok(imported)
	}

	/// Install immutable files first. The caller holds the channel lock and
	/// commits the entire index, including any rollout, in a single rename.
	pub(crate) fn import_files(
		&self,
		container: &[u8],
		signature: &ReleaseSignature,
	) -> Result<bool, CodePushError> {
		let manifest = read_container(container)?.manifest;
		let (app, channel) = (manifest.app.as_str(), manifest.channel.as_str());
		let (version, build) = (&manifest.version, manifest.build);
		let release_dir = self.release_dir(app, channel, version, build);
		let signature_json = serde_json::to_vec_pretty(signature)?;
		let container_hash = hash_bytes(container);
		let imported = !release_dir.join(RELEASE_FILE).try_exists()?
			&& publish_release_dir(
				&release_dir,
				&[
					(RELEASE_FILE, container),
					(SIGNATURE_FILE, signature_json.as_slice()),
					(CONTAINER_HASH_FILE, container_hash.as_bytes()),
				],
			)?;

		if !imported {
			if fs::read(release_dir.join(RELEASE_FILE))? != container {
				return Err(CodePushError::ReleaseExists(format!(
					"{app}/{channel}/{version}+{build}"
				)));
			}

			write_atomically(
				&release_dir.join(CONTAINER_HASH_FILE),
				container_hash.as_bytes(),
			)?;
			// Older stores wrote the container and the signature one after the
			// other; a release left without its signature is completed by
			// importing it again.
			let signature_path = release_dir.join(SIGNATURE_FILE);

			match read_optional_json::<ReleaseSignature>(&signature_path)? {
				Some(existing) if existing != *signature => {
					return Err(CodePushError::RegistryConflict(format!(
						"{app}/{channel}/{version}+{build}"
					)));
				}

				Some(_) => {}
				None => write_atomically(&signature_path, &signature_json)?,
			}
		}

		self.invalidate_release(&release_dir);
		Ok(imported)
	}

	// The index itself is replaced atomically, so lock a stable sibling.
	pub(crate) fn lock_channel(&self, app: &str, channel: &str) -> Result<fs::File, CodePushError> {
		let dir = self.root.join(channel_path(app, channel));
		fs::create_dir_all(&dir)?;
		let file = fs::OpenOptions::new()
			.create(true)
			.truncate(false)
			.read(true)
			.write(true)
			.open(dir.join("index.lock"))?;
		file.lock()?;
		Ok(file)
	}

	/// Called under the channel lock. A new immutable release must never
	/// advance a governed index without a new policy bound to its hash.
	pub(crate) fn refresh_index(&self, app: &str, channel: &str) -> Result<(), CodePushError> {
		if self
			.registry_index(app, channel)?
			.is_some_and(|index| index.rollout.is_some())
		{
			return Ok(());
		}

		if let Some(latest) = self.latest(app, channel)? {
			let delta_bases = self.delta_bases(
				app,
				channel,
				&latest.manifest.version,
				latest.manifest.build,
			)?;
			self.write_index(
				app,
				channel,
				&RegistryIndex {
					release: latest.channel_index(),
					rollout: None,
					delta_bases: Some(delta_bases),
				},
			)?;
		}

		Ok(())
	}

	pub(crate) fn write_index(
		&self,
		app: &str,
		channel: &str,
		index: &RegistryIndex,
	) -> Result<(), CodePushError> {
		write_atomically(
			&self.path_of(&ObjectKey::index(app, channel)),
			&index.bytes()?,
		)?;
		Ok(())
	}

	pub(crate) fn registry_index(
		&self,
		app: &str,
		channel: &str,
	) -> Result<Option<RegistryIndex>, CodePushError> {
		let file = match fs::File::open(self.path_of(&ObjectKey::index(app, channel))) {
			Ok(file) => file,

			Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
			Err(error) => return Err(error.into()),
		};

		let mut bytes = Vec::new();
		file.take(ObjectKind::Index.max_bytes() + 1)
			.read_to_end(&mut bytes)?;
		RegistryIndex::parse(&bytes).map(Some)
	}

	/// Sign a rollout for the newest stored release, then atomically publish
	/// both in the local index. Use a higher revision across release changes.
	/// Exact retries are harmless. Keep older publisher keys pinned in
	/// `track` until the last policy signed by them has been superseded.
	pub fn set_rollout(
		&self,
		track: Track<'_>,
		signer: &ReleaseSigningKey,
		policy: Rollout,
		now: u64,
	) -> Result<BundleManifest, CodePushError> {
		let Track { app, channel, keys } = track;
		let _lock = self.lock_channel(app, channel)?;
		let previous = self.registry_index(app, channel)?;
		let latest = self
			.latest(app, channel)?
			.ok_or_else(|| CodePushError::NoReleases(format!("{app}/{channel}")))?;
		let mut release = latest.channel_index();
		release.format_version = ROLLOUT_INDEX_VERSION;
		policy.check_expiry(now)?;

		if !keys.contains(&signer.public_key()) {
			return Err(CodePushError::UntrustedKey(signer.public_key().to_hex()));
		}

		let delta_bases = self.delta_bases(
			app,
			channel,
			&release.manifest.version,
			release.manifest.build,
		)?;
		let rollout = Some(policy.sign(&release.manifest, signer)?);
		let index = RegistryIndex {
			release,
			rollout,
			delta_bases: Some(delta_bases),
		};
		index.verify_change(track, previous.as_ref())?;

		if previous.as_ref() != Some(&index) {
			self.write_index(app, channel, &index)?;
		}

		Ok(index.release.manifest)
	}

	/// The release portion of the channel's `index.json`. For governed
	/// indexes use [`crate::CodePushClient::latest_with_rollout`] to check policy.
	pub fn index(&self, app: &str, channel: &str) -> Result<Option<ChannelIndex>, StoreError> {
		Ok(self
			.registry_index(app, channel)?
			.map(|index| index.release))
	}

	/// The delta into the release `version`+`build` from the container that
	/// hashes to `base_hash`, when the store has one.
	pub fn delta(
		&self,
		app: &str,
		channel: &str,
		version: &Version,
		build: u64,
		base_hash: &str,
	) -> Result<Option<Delta>, StoreError> {
		match ObjectKey::delta(app, channel, version, build, base_hash) {
			Some(key) => read_optional_json(&self.path_of(&key)),
			None => Ok(None),
		}
	}

	/// The approvals attached to the release `manifest` describes, when it
	/// has any. Nothing in them is verified.
	pub fn approvals(
		&self,
		manifest: &BundleManifest,
	) -> Result<Option<ReleaseApprovals>, StoreError> {
		match read_optional(&self.path_of(&ObjectKey::approvals_of(manifest)))? {
			Some(bytes) => Ok(Some(ReleaseApprovals::from_slice(&bytes)?)),
			None => Ok(None),
		}
	}

	/// Attaches signed approvals to the releases they approve, without
	/// touching the releases or their publisher signatures.
	///
	/// Each approval's signature must verify against its own key, and its
	/// statement must name a release in the store by app, channel, version,
	/// build, and bundle hash. Which approvers count is each host's decision,
	/// so no approver is checked against a policy here. Approvals already
	/// attached are skipped. When any approval is invalid or names a release
	/// the store lacks, nothing is attached.
	///
	/// One writer at a time: the read, merge, and write of a release's
	/// approvals is not atomic against another attach to the same release.
	pub fn attach_approvals(
		&self,
		approvals: &[SignedApproval],
	) -> Result<Vec<AttachedApprovals>, CodePushError> {
		let mut releases: Vec<(BundleManifest, Vec<SignedApproval>)> = Vec::new();

		for approval in approvals {
			let (_, statement) = approval.open()?;
			let release = statement.release();
			let (app, channel) = (statement.app.as_str(), statement.channel.as_str());
			let manifest = self
				.find(app, channel, &statement.version, statement.build)?
				.ok_or_else(|| CodePushError::UnknownRelease(release.clone()))?
				.manifest;
			let bundle_hash = manifest.bundle_hash();

			if bundle_hash != statement.bundle_hash {
				return Err(CodePushError::HashMismatch {
					path: release,
					expected: bundle_hash,
					actual: statement.bundle_hash,
				});
			}

			match releases
				.iter_mut()
				.find(|(attached, _)| attached.bundle_hash() == bundle_hash)
			{
				Some((_, pending)) => pending.push(approval.clone()),
				None => releases.push((manifest, vec![approval.clone()])),
			}
		}

		let mut attached = Vec::with_capacity(releases.len());

		for (manifest, pending) in releases {
			let mut approvals = self
				.approvals(&manifest)?
				.unwrap_or_else(ReleaseApprovals::empty);
			let added = approvals.merge(pending)?;

			if added > 0 {
				let path = self.path_of(&ObjectKey::approvals_of(&manifest));
				fs::create_dir_all(durable::parent_of(&path))?;
				write_atomically(&path, &approvals.to_vec()?)?;
			}

			attached.push(AttachedApprovals {
				release: format!(
					"{}/{}/{}+{}",
					manifest.app, manifest.channel, manifest.version, manifest.build
				),
				added,
				total: approvals.approvals.len(),
			});
		}

		Ok(attached)
	}

	/// The bytes of a file in the layout, or `None` when it does not exist.
	pub fn read_object(&self, key: &ObjectKey) -> Result<Option<Vec<u8>>, StoreError> {
		read_optional(&self.path_of(key)).map_err(StoreError::from)
	}

	/// The persisted container hash, without reading the release body. Older
	/// stores without publisher metadata can still offer full downloads.
	pub(crate) fn container_hash(
		&self,
		app: &str,
		channel: &str,
		version: &Version,
		build: u64,
	) -> Result<Option<String>, StoreError> {
		let release = self.path_of(&ObjectKey::release(app, channel, version, build));

		if !self.object_exists(&ObjectKey::release(app, channel, version, build))? {
			return Ok(None);
		}

		let file = match fs::File::open(release.with_file_name(CONTAINER_HASH_FILE)) {
			Ok(file) => file,

			Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
			Err(error) => return Err(error.into()),
		};

		let mut hash = String::new();
		file.take(65).read_to_string(&mut hash)?;

		if hash.len() != 64
			|| !hash
				.bytes()
				.all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
		{
			return Err(
				std::io::Error::new(ErrorKind::InvalidData, "invalid container hash").into(),
			);
		}

		Ok(Some(hash))
	}

	pub(crate) fn object_exists(&self, key: &ObjectKey) -> Result<bool, StoreError> {
		match fs::metadata(self.path_of(key)) {
			Ok(metadata) if metadata.is_file() => Ok(true),
			Ok(_) => {
				Err(std::io::Error::new(ErrorKind::InvalidData, "expected a release file").into())
			}

			Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
			Err(error) => Err(error.into()),
		}
	}

	/// Every file of a release: its container, its signature when it has one,
	/// and its deltas, in that order.
	pub fn release_objects(&self, record: &ReleaseRecord) -> Result<Vec<StaticObject>, StoreError> {
		let manifest = &record.manifest;
		let (app, channel) = (manifest.app.as_str(), manifest.channel.as_str());
		let (version, build) = (&manifest.version, manifest.build);
		let mut objects = vec![StaticObject {
			key: ObjectKey::release(app, channel, version, build),
			bytes: record.container.clone(),
		}];
		let signature = ObjectKey::signature(app, channel, version, build);

		if let Some(bytes) = self.read_object(&signature)? {
			objects.push(StaticObject {
				key: signature,
				bytes,
			});
		}

		let deltas_dir = self
			.path_of(&ObjectKey::release(app, channel, version, build))
			.with_file_name(DELTAS_DIR);

		let entries = match fs::read_dir(&deltas_dir) {
			Ok(entries) => entries,

			Err(error) if error.kind() == ErrorKind::NotFound => return Ok(objects),
			Err(error) => return Err(error.into()),
		};

		let mut deltas = Vec::new();

		for entry in entries {
			let name = entry?.file_name();
			// Temporary files of an interrupted write, and anything else that
			// is not a delta, are not part of the release.
			let Some(key) = name.to_str().and_then(|file_name| {
				parse_binary_delta_file_name(file_name)
					.and_then(|base_hash| {
						ObjectKey::binary_delta(app, channel, version, build, base_hash)
					})
					.or_else(|| {
						parse_delta_file_name(file_name).and_then(|base_hash| {
							ObjectKey::delta(app, channel, version, build, base_hash)
						})
					})
			}) else {
				continue;
			};

			if let Some(bytes) = self.read_object(&key)? {
				deltas.push(StaticObject { key, bytes });
			}
		}

		deltas.sort_by(|left, right| left.key.as_str().cmp(right.key.as_str()));
		objects.extend(deltas);
		Ok(objects)
	}

	/// Container SHA-256 hashes of every valid delta file stored for a release,
	/// sorted lexicographically and deduplicated across `.jsondelta` and
	/// `.lkdelta`.
	pub(crate) fn delta_bases(
		&self,
		app: &str,
		channel: &str,
		version: &Version,
		build: u64,
	) -> Result<Vec<String>, StoreError> {
		let deltas_dir = self
			.path_of(&ObjectKey::release(app, channel, version, build))
			.with_file_name(DELTAS_DIR);

		let entries = match fs::read_dir(&deltas_dir) {
			Ok(entries) => entries,
			Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
			Err(error) => return Err(error.into()),
		};

		let mut bases = Vec::new();

		for entry in entries {
			let entry = entry?;
			if !entry.file_type()?.is_file() {
				continue;
			}
			let name = entry.file_name();
			if let Some(base_hash) = name
				.to_str()
				.and_then(|s| parse_delta_file_name(s).or_else(|| parse_binary_delta_file_name(s)))
			{
				bases.push(base_hash.to_owned());
			}
		}

		bases.sort();
		bases.dedup();
		Ok(bases)
	}

	/// The raw compact `LKD2` binary delta into `version`+`build` from
	/// `base_hash`, when stored.
	pub fn binary_delta(
		&self,
		app: &str,
		channel: &str,
		version: &Version,
		build: u64,
		base_hash: &str,
	) -> Result<Option<Vec<u8>>, StoreError> {
		match ObjectKey::binary_delta(app, channel, version, build, base_hash) {
			Some(key) => self.read_object(&key),
			None => Ok(None),
		}
	}

	/// Every release directory under `app/channel`, sorted newest first by its
	/// canonical `<version>+<build>` name.
	fn release_dirs(&self, app: &str, channel: &str) -> Result<Vec<ReleaseDir>, StoreError> {
		let channel_dir = self.root.join(channel_path(app, channel));
		let mut dirs = Vec::new();

		let entries = match fs::read_dir(&channel_dir) {
			Ok(entries) => entries,
			Err(error) if error.kind() == ErrorKind::NotFound => return Ok(dirs),
			Err(error) => return Err(error.into()),
		};

		for entry in entries {
			let entry = entry?;
			let Some(parsed_id) = entry.file_name().to_str().and_then(parse_release_name) else {
				continue;
			};

			if !entry.file_type()?.is_dir() {
				continue;
			}

			dirs.push((parsed_id, entry.path()));
		}

		dirs.sort_by(|left, right| right.0.cmp(&left.0));
		Ok(dirs)
	}

	fn read_cache(
		&self,
		release_dir: &Path,
		lkb_stamp: FileStamp,
		sig_stamp: Option<FileStamp>,
		container: &[u8],
	) -> CacheLookup {
		if lkb_stamp.modified.is_none() || sig_stamp.is_some_and(|stamp| stamp.modified.is_none()) {
			return CacheLookup::Miss;
		}

		let guard = self.cache.read().unwrap_or_else(PoisonError::into_inner);
		let Some(cached) = guard.get(release_dir) else {
			return CacheLookup::Miss;
		};

		if cached.lkb_stamp != lkb_stamp
			|| cached.sig_stamp != sig_stamp
			|| container.len() as u64 != lkb_stamp.len
		{
			return CacheLookup::Miss;
		}

		let Some(header) = container.get(..cached.header_len) else {
			return CacheLookup::Miss;
		};
		if hash_bytes(header) != cached.header_hash {
			return CacheLookup::Miss;
		}

		match &cached.parsed {
			Some(entry) => CacheLookup::Hit(Box::new(entry.clone())),
			None => CacheLookup::UnsupportedFormat,
		}
	}

	fn write_cache(
		&self,
		release_dir: &Path,
		lkb_stamp: FileStamp,
		sig_stamp: Option<FileStamp>,
		container: &[u8],
		parsed: Option<CachedReleaseEntry>,
	) {
		if lkb_stamp.modified.is_none() || sig_stamp.is_some_and(|stamp| stamp.modified.is_none()) {
			return;
		}

		let Some(header_len) = manifest_prefix_end(container) else {
			return;
		};

		let entry = CachedReleaseMeta {
			lkb_stamp,
			sig_stamp,
			header_len,
			header_hash: hash_bytes(&container[..header_len]),
			parsed,
		};

		self.cache
			.write()
			.unwrap_or_else(PoisonError::into_inner)
			.insert(release_dir.to_path_buf(), entry);
	}

	/// Loads a single release directory using the metadata cache so unchanged
	/// `.lkb` archives are not re-decompressed and re-hashed on every call.
	fn load_release_dir(&self, release_dir: &Path) -> Result<Option<ReleaseRecord>, StoreError> {
		let lkb_path = release_dir.join(RELEASE_FILE);
		let lkb_meta = match fs::metadata(&lkb_path) {
			Ok(metadata) => metadata,
			Err(error) if error.kind() == ErrorKind::NotFound => {
				self.invalidate_release(release_dir);
				return Ok(None);
			}
			Err(error) => return Err(error.into()),
		};
		let lkb_stamp = FileStamp::from_metadata(&lkb_meta);
		let sig_path = release_dir.join(SIGNATURE_FILE);
		let sig_stamp = optional_file_stamp(&sig_path)?;

		let container = match fs::read(&lkb_path) {
			Ok(container) => container,
			Err(error) if error.kind() == ErrorKind::NotFound => {
				self.invalidate_release(release_dir);
				return Ok(None);
			}
			Err(error) => return Err(error.into()),
		};

		match self.read_cache(release_dir, lkb_stamp, sig_stamp, &container) {
			CacheLookup::Hit(entry) => {
				return Ok(Some(ReleaseRecord {
					manifest: entry.manifest,
					container,
					signature: entry.signature,
				}));
			}
			CacheLookup::UnsupportedFormat => return Ok(None),
			CacheLookup::Miss => {}
		}

		#[cfg(test)]
		self.parse_count.fetch_add(1, Ordering::Relaxed);

		let parsed = match read_container(&container) {
			Ok(parsed) => parsed,
			Err(CodePushError::UnsupportedFormatVersion(_)) => {
				self.write_cache(release_dir, lkb_stamp, sig_stamp, &container, None);
				return Ok(None);
			}
			Err(error) => return Err(error.into()),
		};

		let signature = read_optional_json(&sig_path)?;
		self.write_cache(
			release_dir,
			lkb_stamp,
			sig_stamp,
			&container,
			Some(CachedReleaseEntry {
				manifest: parsed.manifest.clone(),
				signature: signature.clone(),
			}),
		);

		Ok(Some(ReleaseRecord {
			manifest: parsed.manifest,
			container,
			signature,
		}))
	}

	/// Every release manifest for an app and channel, newest first, read from
	/// container headers only without decompressing bundle payloads.
	pub fn list_manifests(
		&self,
		app: &str,
		channel: &str,
	) -> Result<Vec<BundleManifest>, StoreError> {
		let dirs = self.release_dirs(app, channel)?;
		let mut manifests = Vec::with_capacity(dirs.len());

		for (_, dir) in dirs {
			let release_file = dir.join(RELEASE_FILE);

			let manifest = match read_container_manifest_from_file(&release_file) {
				Ok(manifest) => manifest,
				Err(CodePushError::Io(error)) if error.kind() == ErrorKind::NotFound => continue,
				Err(CodePushError::UnsupportedFormatVersion(_)) => continue,
				Err(error) => return Err(error.into()),
			};

			manifests.push(manifest);
		}

		Ok(manifests)
	}

	/// Every complete release for an app and channel, newest first.
	///
	/// Only directories named `<version>+<build>` are releases, so the
	/// temporary directory of an interrupted ingest is skipped, and so is a
	/// release directory without a `release.lkb`, which an older store could
	/// leave behind. Releases written in a container format newer than this
	/// build understands are skipped too, so a newer publisher sharing the
	/// store cannot take a channel down for older servers. Any other failure
	/// (an unreadable or corrupt container, signature, or delta) is returned as
	/// an error rather than hidden. Signatures are read, not verified:
	/// verification is the client's job, against keys the server never holds.
	pub fn list(&self, app: &str, channel: &str) -> Result<Vec<ReleaseRecord>, StoreError> {
		let mut records = Vec::new();

		for (_, dir) in self.release_dirs(app, channel)? {
			if let Some(record) = self.load_release_dir(&dir)? {
				records.push(record);
			}
		}

		records.sort_by(|left, right| right.id().cmp(&left.id()));
		Ok(records)
	}

	/// The newest release for an app and channel.
	///
	/// Inspects directory names first and reads only the newest valid release
	/// instead of loading and decompressing every historical version.
	pub fn latest(&self, app: &str, channel: &str) -> Result<Option<ReleaseRecord>, StoreError> {
		for (_, dir) in self.release_dirs(app, channel)? {
			if let Some(record) = self.load_release_dir(&dir)? {
				return Ok(Some(record));
			}
		}

		Ok(None)
	}

	/// A specific release by version and build, resolved directly in `O(1)`.
	pub fn find(
		&self,
		app: &str,
		channel: &str,
		version: &Version,
		build: u64,
	) -> Result<Option<ReleaseRecord>, StoreError> {
		let release_dir = self.release_dir(app, channel, version, build);

		match fs::metadata(&release_dir) {
			Ok(metadata) if metadata.is_dir() => {}
			Ok(_) => return Ok(None),
			Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
			Err(error) => return Err(error.into()),
		}

		let Some(record) = self.load_release_dir(&release_dir)? else {
			return Ok(None);
		};

		Ok(
			(record.manifest.version == *version && record.manifest.build == build)
				.then_some(record),
		)
	}

	/// Removes superseded release directories and orphaned temporary files on
	/// `app`/`channel` according to `policy`.
	///
	/// The currently active release referenced by `index.json`, the newest
	/// stored release, and up to `policy.keep_previous` immediately preceding
	/// releases are always preserved.
	pub fn prune(
		&self,
		app: &str,
		channel: &str,
		policy: &RetentionPolicy,
	) -> Result<CleanupReport, CodePushError> {
		let _lock = self.lock_channel(app, channel)?;
		let channel_dir = self.root.join(channel_path(app, channel));

		if !channel_dir.is_dir() {
			return Ok(CleanupReport::default());
		}

		let mut report = CleanupReport::default();

		// 1. Clean up orphaned temporary files/directories left by crashed writes.
		for entry in fs::read_dir(&channel_dir)? {
			let entry = entry?;

			if entry
				.file_name()
				.to_str()
				.is_some_and(durable::is_temporary)
			{
				let path = entry.path();
				let bytes = dir_size(&path);

				if entry.file_type()?.is_dir() {
					fs::remove_dir_all(&path)?;
				} else {
					fs::remove_file(&path)?;
				}

				report.removed_temp_files += 1;
				report.bytes_reclaimed = report.bytes_reclaimed.saturating_add(bytes);
			}
		}

		// 2. Identify protected active release from index.json.
		let active_id = self.registry_index(app, channel)?.map(|index| {
			(
				index.release.manifest.version.clone(),
				index.release.manifest.build,
			)
		});

		let dirs = self.release_dirs(app, channel)?;
		let keep_total = policy.keep_previous.saturating_add(1);
		let now_unix = SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map_or(0, |d| d.as_secs());

		for (idx, ((version, build), dir)) in dirs.into_iter().enumerate() {
			let is_active = active_id
				.as_ref()
				.is_some_and(|(v, b)| v == &version && *b == build);

			if is_active || idx == 0 {
				continue;
			}

			let over_count = idx >= keep_total;
			let over_age = policy.max_age_secs.is_some_and(|max_age| {
				read_container_manifest_from_file(&dir.join(RELEASE_FILE))
					.is_ok_and(|manifest| now_unix.saturating_sub(manifest.created_unix) > max_age)
			});

			if over_count || over_age {
				let bytes = dir_size(&dir);
				fs::remove_dir_all(&dir)?;
				self.invalidate_release(&dir);
				report.removed_releases += 1;
				report.bytes_reclaimed = report.bytes_reclaimed.saturating_add(bytes);
			}
		}

		if report.removed_releases > 0 || report.removed_temp_files > 0 {
			durable::sync_directory(&channel_dir)?;
		}

		Ok(report)
	}
}

/// Computes total file bytes under `path` (file or directory tree), best-effort.
pub(crate) fn dir_size(path: &Path) -> u64 {
	let Ok(meta) = fs::symlink_metadata(path) else {
		return 0;
	};

	if meta.is_file() {
		return meta.len();
	}

	if !meta.is_dir() {
		return 0;
	}

	let mut total = 0u64;

	for entry in walkdir::WalkDir::new(path).into_iter().flatten() {
		if entry.file_type().is_file() {
			total = total.saturating_add(entry.metadata().map_or(0, |m| m.len()));
		}
	}

	total
}

fn optional_file_stamp(path: &Path) -> Result<Option<FileStamp>, StoreError> {
	match fs::metadata(path) {
		Ok(metadata) => Ok(Some(FileStamp::from_metadata(&metadata))),
		Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
		Err(error) => Err(error.into()),
	}
}

fn manifest_prefix_end(bytes: &[u8]) -> Option<usize> {
	const HEADER_LEN: usize = 12;

	if bytes.len() < HEADER_LEN || &bytes[..4] != crate::manifest::CONTAINER_MAGIC {
		return None;
	}

	let manifest_len = u64::from_le_bytes(bytes[4..HEADER_LEN].try_into().ok()?);
	if manifest_len > crate::manifest::MAX_MANIFEST_BYTES {
		return None;
	}

	let end = HEADER_LEN.checked_add(usize::try_from(manifest_len).ok()?)?;
	(end <= bytes.len()).then_some(end)
}

/// Reads a file that may not exist yet.
fn read_optional(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
	match fs::read(path) {
		Ok(bytes) => Ok(Some(bytes)),

		Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
		Err(error) => Err(error),
	}
}

/// Reads and parses a JSON file that may not exist yet.
fn read_optional_json<T: serde::de::DeserializeOwned>(
	path: &Path,
) -> Result<Option<T>, StoreError> {
	match read_optional(path)? {
		Some(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
		None => Ok(None),
	}
}

struct EncodedDeltas {
	delta: Delta,
	binary_bytes: Option<Vec<u8>>,
	json_bytes: Option<Vec<u8>>,
}

/// Computes the delta from `previous` to `container` and encodes JSON bytes
/// (and compact `LKD2` binary bytes when `emit_binary_deltas` is enabled) when
/// worthwhile (at most three quarters of the container's size).
fn worthwhile_deltas(
	previous: &[u8],
	previous_hash: String,
	container: &[u8],
	container_hash: String,
	emit_binary_deltas: bool,
) -> Result<Option<EncodedDeltas>, CodePushError> {
	let delta = create_delta_with_hashes(previous, container, previous_hash, container_hash);
	let json_candidate = serde_json::to_vec(&delta)?;
	let json_bytes = (json_candidate.len().saturating_mul(4) <= container.len().saturating_mul(3))
		.then_some(json_candidate);
	let binary_bytes = if emit_binary_deltas {
		let candidate = delta.encode_binary()?;
		(candidate.len().saturating_mul(4) <= container.len().saturating_mul(3))
			.then_some(candidate)
	} else {
		None
	};

	if json_bytes.is_none() && binary_bytes.is_none() {
		return Ok(None);
	}

	Ok(Some(EncodedDeltas {
		delta,
		binary_bytes,
		json_bytes,
	}))
}

/// Publishes a release directory whole: assembles `files` in a temporary
/// sibling of `release_dir`, then renames it into place.
///
/// Returns `false`, writing nothing, when the release already exists. A
/// rename never replaces a directory that has entries, so of two writers of
/// the same release exactly one succeeds; the loser recognizes the winner's
/// container.
fn publish_release_dir(release_dir: &Path, files: &[(&str, &[u8])]) -> Result<bool, CodePushError> {
	let channel_dir = durable::parent_of(release_dir);
	fs::create_dir_all(channel_dir)?;
	let assembled = durable::assemble_directory(release_dir, files)?;

	if let Err(error) = fs::rename(&assembled, release_dir) {
		// The rename already failed; that error, or the release that beat it
		// into place, is what to report.
		let _ = fs::remove_dir_all(&assembled);

		return if release_dir.join(RELEASE_FILE).try_exists()? {
			Ok(false)
		} else {
			Err(error.into())
		};
	}

	durable::sync_directory(channel_dir)?;
	Ok(true)
}

/// Errors raised by the release store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
	/// An IO error.
	#[error("io error: {0}")]
	Io(#[from] std::io::Error),
	/// A manifest or delta failed to parse.
	#[error("serialization error: {0}")]
	Serialize(#[from] serde_json::Error),
	/// A container was malformed.
	#[error("code push error: {0}")]
	CodePush(#[from] CodePushError),
}

#[cfg(test)]
mod tests {
	use super::*;

	fn write_release_source(root: &Path, name: &str, marker: &str) -> PathBuf {
		let dir = root.join(name);
		fs::create_dir_all(&dir).expect("source dir");
		let mut state = 0x9e37_79b9_u64;
		let wasm: Vec<u8> = (0..64 * 1024)
			.map(|_| {
				state ^= state << 13;
				state ^= state >> 7;
				state ^= state << 17;
				b"\0asm local.get call"[(state % 19) as usize]
			})
			.collect();
		fs::write(dir.join("app.wasm"), &wasm).expect("write wasm");
		fs::write(dir.join("marker.txt"), marker).expect("write marker");
		dir
	}

	#[test]
	fn metadata_cache_hits_on_repeated_reads_and_invalidates_on_changes() {
		let temp = tempfile::tempdir().expect("tempdir");
		let store = ReleaseStore::open(temp.path().join("releases")).expect("open");
		let signer = ReleaseSigningKey::from_seed(&[0x33; 32]);

		let v1_dir = write_release_source(temp.path(), "v1", "one");
		store
			.ingest_directory(
				&signer,
				"app",
				"production",
				&Version::new(1, 0, 0),
				1,
				&v1_dir,
				false,
			)
			.expect("ingest v1");

		let v2_dir = write_release_source(temp.path(), "v2", "two");
		store
			.ingest_directory(
				&signer,
				"app",
				"production",
				&Version::new(1, 1, 0),
				2,
				&v2_dir,
				false,
			)
			.expect("ingest v2");

		// Warm the cache for every release via `list`.
		let listed = store.list("app", "production").expect("list");
		assert_eq!(listed.len(), 2);
		let parses_after_warm = store.parse_count.load(Ordering::Relaxed);
		assert_eq!(parses_after_warm, 2);

		// Repeated `list`, `latest`, and `find` must not re-parse cached `.lkb` archives.
		assert_eq!(store.list("app", "production").expect("list 2").len(), 2);
		assert_eq!(
			store
				.latest("app", "production")
				.expect("latest")
				.expect("v2")
				.manifest
				.build,
			2
		);
		assert_eq!(
			store
				.find("app", "production", &Version::new(1, 0, 0), 1)
				.expect("find v1")
				.expect("v1")
				.manifest
				.build,
			1
		);
		assert_eq!(
			store.parse_count.load(Ordering::Relaxed),
			parses_after_warm,
			"cached releases must not be re-decompressed"
		);

		// Ingesting a new release parses only the new release, not v1 or v2.
		let v3_dir = write_release_source(temp.path(), "v3", "three");
		store
			.ingest_directory(
				&signer,
				"app",
				"production",
				&Version::new(1, 2, 0),
				3,
				&v3_dir,
				false,
			)
			.expect("ingest v3");
		assert_eq!(
			store
				.latest("app", "production")
				.expect("latest v3")
				.expect("v3")
				.manifest
				.build,
			3
		);
		assert_eq!(
			store.parse_count.load(Ordering::Relaxed),
			parses_after_warm + 1,
			"only the newly ingested release should be parsed"
		);

		// Removing a release's signature invalidates its cache entry.
		let v1_sig = store
			.root()
			.join("app/production/1.0.0+1")
			.join(SIGNATURE_FILE);
		fs::remove_file(&v1_sig).expect("remove sig");
		let v1 = store
			.find("app", "production", &Version::new(1, 0, 0), 1)
			.expect("find v1")
			.expect("v1");
		assert!(v1.signature.is_none());
		assert_eq!(
			store.parse_count.load(Ordering::Relaxed),
			parses_after_warm + 2,
			"signature removal must invalidate the cached release"
		);
	}

	#[test]
	fn index_advertises_delta_bases_for_each_release() {
		let temp = tempfile::tempdir().expect("tempdir");
		let store = ReleaseStore::open(temp.path().join("releases")).expect("open");
		let signer = ReleaseSigningKey::from_seed(&[0x44; 32]);

		let v1_dir = write_release_source(temp.path(), "v1", "one");
		let v1 = store
			.ingest_directory(
				&signer,
				"app",
				"production",
				&Version::new(1, 0, 0),
				1,
				&v1_dir,
				false,
			)
			.expect("ingest v1");
		let first_index = store
			.registry_index("app", "production")
			.expect("index")
			.expect("present");
		assert_eq!(first_index.delta_bases, Some(Vec::new()));

		let v2_dir = write_release_source(temp.path(), "v2", "two");
		let v2 = store
			.ingest_directory(
				&signer,
				"app",
				"production",
				&Version::new(1, 1, 0),
				2,
				&v2_dir,
				false,
			)
			.expect("ingest v2");
		assert!(v2.delta_from_previous.is_some());
		let second_index = store
			.registry_index("app", "production")
			.expect("index")
			.expect("present");
		assert_eq!(
			second_index.delta_bases,
			Some(vec![hash_bytes(&v1.record.container)])
		);
	}
}
