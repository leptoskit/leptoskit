//! The updater client: check, verify, download (full or delta), verify,
//! stage.
//!
//! Nothing from the registry is trusted. An offer is accepted only when its
//! manifest is signed by a key in the client's [`TrustedKeys`], names the
//! client's own app and channel, and is newer than the running release; the
//! downloaded container must then carry exactly that signed manifest, which
//! is checked before any file is decompressed, and every file must match its
//! hash in it. A registry or proxy can therefore withhold updates, but not
//! ship its own code or roll a device back to an older release.
//!
//! A client given a [`ProvenancePolicy`] also requires the release's [source
//! approvals](crate::provenance) before it downloads the container: enough
//! distinct approvers it trusts, all naming one commit of the policy's
//! repository. A release without them is an error, never staged.
//!
//! The client speaks the static [`crate::layout`]: it reads the channel's
//! `index.json`, asks for the delta from its exact container by hash, and
//! falls back to the full container on a miss. Every request is a plain GET
//! of a file that never changes except the index, so the registry can be
//! `leptoskit codepush serve`, any static file server, or an object store
//! behind a CDN.
//!
//! The transport is a trait so each platform shell brings its own HTTP stack
//! — `URLSession` on iOS, `OkHttp` on Android, `reqwest` on desktop — and
//! everything else (the protocol, the verification, the staging) is shared.

use std::io::Read;
use std::path::Path;

use semver::Version;
use serde::Deserialize;
use serde::Serialize;

use crate::CodePushError;
use crate::durable;
use crate::layout::ChannelIndex;
use crate::layout::INDEX_FORMAT_VERSION;
use crate::layout::ObjectKey;
use crate::layout::ObjectKind;
use crate::layout::RegistryIndex;
use crate::layout::encode_component;
use crate::manifest::BundleManifest;
use crate::manifest::hash_bytes;
use crate::manifest::read_container;
use crate::provenance::ProvenancePolicy;
use crate::provenance::ReleaseApprovals;
use crate::provenance::VerifiedSource;
use crate::rollout::SignedRollout;
use crate::rollout::Track;
use crate::signing::ReleaseSignature;
use crate::signing::TrustedKeys;
use crate::store::ReleaseStore;

/// The result of a conditional fetch ([`Transport::fetch_if_modified`]).
#[allow(variant_size_differences)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
	/// The server answered `304 Not Modified` for the supplied `ETag`.
	NotModified,
	/// The server returned a representation along with its `ETag` if present.
	Modified {
		/// The response body bytes.
		body: Vec<u8>,
		/// The response `ETag` header value, if any.
		etag: Option<String>,
	},
}

/// How a client fetches bytes from the release registry.
pub trait Transport {
	/// Fetches `url`, returning the body of a successful response.
	///
	/// A missing file, an HTTP 404, must be reported as
	/// [`CodePushError::NotFound`]: that is how the client learns a channel
	/// has no releases yet or that no delta exists from its container. Any
	/// other failure, a 403 included, is a [`CodePushError::Transport`], so a
	/// misconfigured registry is an error rather than a silent "up to date";
	/// serve the registry publicly, so that missing files are 404s.
	fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError>;

	/// Fetches `url` like [`Self::fetch`], failing when the body is over
	/// `max_bytes`.
	///
	/// The client calls this with each object's own bound, such as the 2 MiB
	/// channel index it reads on every check. The default reads the whole
	/// body before measuring it; a transport that can stop reading at the
	/// limit should override it, as the built-in `HttpTransport` does, so an
	/// unsigned oversized response is never buffered in full.
	fn fetch_within(&mut self, url: &str, max_bytes: u64) -> Result<Vec<u8>, CodePushError> {
		let body = self.fetch(url)?;

		if body.len() as u64 > max_bytes {
			return Err(CodePushError::Malformed(format!(
				"{url} is {} bytes, over the {max_bytes} byte limit",
				body.len()
			)));
		}

		Ok(body)
	}

	/// Fetches `url` within `max_bytes`, sending `If-None-Match` when
	/// `if_none_match` is `Some`.
	///
	/// HTTP transports should override this to forward `If-None-Match`, return
	/// [`FetchOutcome::NotModified`] on HTTP `304`, and capture the response
	/// `ETag` header on `200`. The default delegates to [`Self::fetch_within`]
	/// without a validator so existing transports continue working unchanged.
	fn fetch_if_modified(
		&mut self,
		url: &str,
		max_bytes: u64,
		_if_none_match: Option<&str>,
	) -> Result<FetchOutcome, CodePushError> {
		let body = self.fetch_within(url, max_bytes)?;
		Ok(FetchOutcome::Modified { body, etag: None })
	}
}

impl<T: Transport + ?Sized> Transport for &mut T {
	fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
		(**self).fetch(url)
	}

	fn fetch_within(&mut self, url: &str, max_bytes: u64) -> Result<Vec<u8>, CodePushError> {
		(**self).fetch_within(url, max_bytes)
	}

	fn fetch_if_modified(
		&mut self,
		url: &str,
		max_bytes: u64,
		if_none_match: Option<&str>,
	) -> Result<FetchOutcome, CodePushError> {
		(**self).fetch_if_modified(url, max_bytes, if_none_match)
	}
}

/// An authenticated container, downloaded without changing running identity.
pub struct VerifiedDownload {
	/// Complete original container, retained for offline signature
	/// verification.
	pub container: Vec<u8>,
	/// Manifest authenticated before downloading.
	pub manifest: BundleManifest,
	/// Detached publisher signature.
	pub signature: ReleaseSignature,
	/// Whether the container was reconstructed from a delta.
	pub used_delta: bool,
	/// The release's approvals, when the client has a [`ProvenancePolicy`]:
	/// kept so the host can check them again before every launch.
	pub approvals: Option<ReleaseApprovals>,
	/// What the policy verified, when the client has one.
	pub source: Option<VerifiedSource>,
}

// Containers run to megabytes; a debug print names them by size.
impl std::fmt::Debug for VerifiedDownload {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("VerifiedDownload")
			.field("container_len", &self.container.len())
			.field("manifest", &self.manifest)
			.field("signature", &self.signature)
			.field("used_delta", &self.used_delta)
			.field("approvals", &self.approvals)
			.field("source", &self.source)
			.finish()
	}
}

/// A transport that reads from the filesystem, for tests and local channels:
/// `file:///srv/releases` as the registry base reads a store directory or a
/// copy of a bucket.
#[derive(Debug, Default)]
pub struct FileTransport;

impl Transport for FileTransport {
	fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
		self.fetch_within(url, u64::MAX)
	}

	fn fetch_within(&mut self, url: &str, max_bytes: u64) -> Result<Vec<u8>, CodePushError> {
		let path = decode_path(url.strip_prefix("file://").unwrap_or(url))?;
		// Windows verbatim paths from canonicalize require backslashes even
		// in the URL suffix the client appends to the store root.
		#[cfg(windows)]
		let path = if path.starts_with(r"\\?\") {
			path.replace('/', r"\")
		} else {
			path
		};

		let file = std::fs::File::open(&path).map_err(|error| {
			if error.kind() == std::io::ErrorKind::NotFound {
				CodePushError::NotFound(path)
			} else {
				CodePushError::Transport(format!("could not read {path}: {error}"))
			}
		})?;
		let mut bytes = Vec::new();

		file.take(max_bytes.saturating_add(1))
			.read_to_end(&mut bytes)?;

		if bytes.len() as u64 > max_bytes {
			return Err(CodePushError::Malformed(format!(
				"{url} exceeds {max_bytes} bytes"
			)));
		}

		Ok(bytes)
	}
}

/// Decodes the percent escapes of a URL path.
fn decode_path(path: &str) -> Result<String, CodePushError> {
	let malformed = || CodePushError::Transport(format!("malformed path {path:?}"));
	let mut decoded = Vec::with_capacity(path.len());
	let mut bytes = path.bytes();

	while let Some(byte) = bytes.next() {
		if byte != b'%' {
			decoded.push(byte);
			continue;
		}

		let high = bytes
			.next()
			.and_then(|digit| char::from(digit).to_digit(16));

		let low = bytes
			.next()
			.and_then(|digit| char::from(digit).to_digit(16));
		let (Some(high), Some(low)) = (high, low) else {
			return Err(malformed());
		};
		decoded.push((high * 16 + low) as u8);
	}

	String::from_utf8(decoded).map_err(|_| malformed())
}

/// The answer to an update check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdatePlan {
	/// The client already runs the newest release.
	UpToDate,
	/// A newer release is available.
	Available(Box<UpdateOffer>),
}

/// A downloadable update.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateOffer {
	/// The manifest of the new release.
	pub manifest: BundleManifest,
	/// The publisher signature over the manifest. Clients reject offers
	/// without one.
	#[serde(default)]
	pub signature: Option<ReleaseSignature>,
	/// The full container download URL.
	pub download_url: String,
	/// The JSON delta download URL, when the server can serve one against the
	/// client's version.
	pub delta_url: Option<String>,
	/// The compact `LKD2` binary delta download URL, preferred over
	/// `delta_url` when present on the server.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub binary_delta_url: Option<String>,
	/// The hash of the base the delta expects, verified before applying.
	pub delta_base_hash: Option<String>,
}

/// What the sync pass did.
#[derive(Debug, Clone, PartialEq)]
pub struct SyncReport {
	/// Whether an update was downloaded and staged.
	pub updated: bool,
	/// The version now staged, when one is.
	pub version: Option<Version>,
	/// Whether the update arrived as a delta.
	pub used_delta: bool,
}

enum IndexFetch {
	Missing,
	NotModified,
	Loaded(Box<(RegistryIndex, Option<String>)>),
}

/// The updater.
pub struct CodePushClient<T: Transport> {
	transport: T,
	base_url: String,
	app: String,
	channel: String,
	current_version: Version,
	current_build: u64,
	/// The bytes of the currently running container.
	current_container: Vec<u8>,
	/// Precomputed or lazily cached SHA-256 of the running container when callers
	/// defer reading container bytes until a delta is actually offered.
	current_container_hash: Option<String>,
	/// The publisher keys releases must be signed by.
	trusted_keys: TrustedKeys,
	/// The largest container the client accepts, downloaded or rebuilt.
	max_container_bytes: u64,
	/// The source approvals releases must carry, when the host requires them.
	provenance: Option<ProvenancePolicy>,
	native_track: Option<crate::installed::NativeTrack>,
	/// Cached `(ETag, RegistryIndex)` from the last verified index fetch.
	cached_index: Option<(String, RegistryIndex)>,
	/// Persisted `ETag` from a settled non-governed poll, used to short-circuit
	/// `304 Not Modified` without an in-memory index copy.
	settled_etag: Option<String>,
	/// Whether to probe compact `LKD2` `.lkdelta` files before `.jsondelta`.
	prefer_binary_deltas: bool,
}

impl<T: Transport> CodePushClient<T> {
	/// Creates a client tracking `base_url` for an app and channel, running
	/// `current_version`+`current_build`, that installs only releases signed
	/// by one of `trusted_keys`.
	///
	/// The shell must pass the release it actually runs — the store build or
	/// the last staged update — because it is the floor every offer has to
	/// beat: an older release, however validly signed, is never installed.
	#[expect(
		clippy::too_many_arguments,
		reason = "each argument is required, independent client state"
	)]
	pub fn new(
		transport: T,
		base_url: impl Into<String>,
		app: impl Into<String>,
		channel: impl Into<String>,
		current_version: Version,
		current_build: u64,
		current_container: Vec<u8>,
		trusted_keys: TrustedKeys,
	) -> Self {
		Self {
			transport,
			base_url: base_url.into().trim_end_matches('/').to_owned(),
			app: app.into(),
			channel: channel.into(),
			current_version,
			current_build,
			current_container,
			current_container_hash: None,
			trusted_keys,
			max_container_bytes: crate::manifest::MAX_CONTAINER_BYTES,
			provenance: None,
			native_track: None,
			cached_index: None,
			settled_etag: None,
			prefer_binary_deltas: false,
		}
	}

	/// Enables requesting compact `LKD2` binary deltas (`.lkdelta`) before
	/// falling back to `.jsondelta` or the full container.
	#[must_use]
	pub const fn with_binary_deltas(mut self, prefer: bool) -> Self {
		self.prefer_binary_deltas = prefer;
		self
	}

	/// The installed host has already verified the channel against this pin.
	pub(crate) fn with_native_track(mut self, track: crate::installed::NativeTrack) -> Self {
		self.native_track = Some(track);
		self
	}

	/// Seeds the client with an `ETag` previously observed when this device had
	/// no pending update on a non-governed channel, so [`Self::check`] sends
	/// `If-None-Match` and treats `304 Not Modified` as up to date.
	#[must_use]
	pub fn with_index_etag(mut self, etag: impl Into<String>) -> Self {
		self.settled_etag = Some(etag.into());
		self
	}

	/// The `ETag` of the last verified `index.json`, if the registry sent one.
	pub fn index_etag(&self) -> Option<&str> {
		self.cached_index
			.as_ref()
			.map(|(etag, _)| etag.as_str())
			.or(self.settled_etag.as_deref())
	}

	pub(crate) fn with_cached_index(mut self, etag: String, index: RegistryIndex) -> Self {
		self.cached_index = Some((etag, index));
		self.settled_etag = None;
		self
	}

	pub(crate) fn take_cached_index(&mut self) -> Option<(String, RegistryIndex)> {
		self.cached_index.take()
	}

	pub(crate) fn with_current_container_hash(mut self, hash: String) -> Self {
		self.current_container_hash = Some(hash);
		self
	}

	pub(crate) fn set_current_container(&mut self, container: Vec<u8>) {
		self.current_container = container;
		self.current_container_hash = None;
	}

	/// Requires every release to carry source approvals that satisfy
	/// `policy`, checked before the container is downloaded.
	///
	/// The policy is the host's, like the trusted keys: pass the one compiled
	/// into or shipped with the store build, never one that came with a
	/// download. Without one, releases need only the publisher signature.
	#[must_use]
	pub fn with_provenance(mut self, policy: ProvenancePolicy) -> Self {
		self.provenance = Some(policy);
		self
	}

	/// Caps the size of a container the client accepts, whether downloaded
	/// in full or rebuilt from a delta. Defaults to
	/// [`MAX_CONTAINER_BYTES`](crate::manifest::MAX_CONTAINER_BYTES), the
	/// largest container a client can read, so a delta can never make it
	/// allocate more than that.
	///
	/// A delta whose output would exceed the cap, or whose own body does, is
	/// refused before anything is allocated for it, and the client falls back
	/// to the full download. A full download over the cap is an error before
	/// it is parsed or decompressed. The transport has already received that
	/// body, so the [`Transport`] must bound what it reads as well, as the
	/// built-in `HttpTransport` does.
	#[must_use]
	pub fn with_max_container_bytes(mut self, limit: u64) -> Self {
		self.max_container_bytes = limit;
		self
	}

	/// Reads the channel's `index.json` and turns it into an update plan.
	///
	/// The index is verified — signed by a trusted key, for this client's app
	/// and channel — before anything else; a rejected index is an error, never
	/// a silent up-to-date. A channel without an index yet, or one whose
	/// newest release is not newer than the running one (a CDN still serving
	/// the previous index, say), is up to date.
	///
	/// When the index advertises `delta_bases`, an offer names a delta only
	/// when the running container's hash is listed, skipping a 404 probe.
	/// Legacy indexes omit `delta_bases`, so an offer names the delta by the
	/// running container's hash and [`Self::sync`] falls back to the full
	/// container on a miss.
	pub fn check(&mut self) -> Result<UpdatePlan, CodePushError> {
		let (index, loaded_etag) = match self.fetch_index(self.native_track.is_none())? {
			IndexFetch::Missing => return Ok(UpdatePlan::UpToDate),
			IndexFetch::NotModified => match &self.cached_index {
				Some((_, cached)) => (cached.clone(), None),
				None => return Ok(UpdatePlan::UpToDate),
			},
			IndexFetch::Loaded(loaded) => {
				let (index, etag) = *loaded;
				(index, Some(etag))
			}
		};

		if self.native_track.is_some() || index.rollout.is_some() {
			return Err(CodePushError::Activation(
				"this channel requires a rollout-aware host".into(),
			));
		}

		self.verify_release(&index.release.manifest, index.release.signature.as_ref())?;

		if let Some(etag) = loaded_etag {
			self.record_verified_index(&index, etag);
		}

		if !self.is_newer(&index.release.manifest) {
			return Ok(UpdatePlan::UpToDate);
		}

		Ok(UpdatePlan::Available(Box::new(
			self.offer(index.release, index.delta_bases.as_deref()),
		)))
	}

	/// Fetches one bounded index, even when the release is current or older.
	/// Returns `None` only on a missing index. Verifies the signed manifest
	/// and any signed rollout, including its binding and expiry at Unix second
	/// `now`. No container, delta or approvals are fetched.
	///
	/// This is not installation authorization. Strict hosts must require a
	/// control, check it against persisted [rollout state](crate::rollout::RolloutState)
	/// and enforce their release floor before downloading.
	pub fn latest_with_rollout(
		&mut self,
		now: u64,
	) -> Result<Option<(UpdateOffer, Option<SignedRollout>)>, CodePushError> {
		let (index, loaded_etag) = match self.fetch_index(false)? {
			IndexFetch::Missing => return Ok(None),
			IndexFetch::NotModified => {
				let Some((_, cached)) = &self.cached_index else {
					return Err(CodePushError::Transport(
						"unexpected 304 Not Modified without cached index".into(),
					));
				};
				(cached.clone(), None)
			}
			IndexFetch::Loaded(loaded) => {
				let (index, etag) = *loaded;
				(index, Some(etag))
			}
		};
		let track = Track {
			app: &self.app,
			channel: &self.channel,
			keys: &self.trusted_keys,
		};

		if let Some(policy) = index.verify(track)? {
			policy.check_expiry(now)?;
		} else if self.native_track.is_some() {
			return Err(CodePushError::Activation(
				"native tracks require a signed rollout".into(),
			));
		}

		index.release.manifest.verify_target(
			&self.app,
			&self.channel,
			self.native_track.as_ref(),
		)?;

		if let Some(etag) = loaded_etag {
			self.record_verified_index(&index, etag);
		}

		let offer = self.offer(index.release, index.delta_bases.as_deref());
		Ok(Some((offer, index.rollout)))
	}

	fn record_verified_index(&mut self, index: &RegistryIndex, etag: Option<String>) {
		self.settled_etag = None;
		self.cached_index = etag.map(|tag| (tag, index.clone()));
	}

	fn fetch_index(&mut self, allow_settled_etag: bool) -> Result<IndexFetch, CodePushError> {
		let index_url = self.url(&ObjectKey::index(&self.app, &self.channel));
		let settled_etag = allow_settled_etag
			.then_some(self.settled_etag.as_deref())
			.flatten();
		let if_none_match = self
			.cached_index
			.as_ref()
			.map(|(etag, _)| etag.as_str())
			.or(settled_etag);

		// The index has a tighter bound than releases, and it is read on
		// every check, so the transport stops reading at that bound.
		match self.transport.fetch_if_modified(
			&index_url,
			ObjectKind::Index.max_bytes(),
			if_none_match,
		) {
			Ok(FetchOutcome::NotModified) => {
				if if_none_match.is_some() {
					Ok(IndexFetch::NotModified)
				} else {
					Err(CodePushError::Transport(
						"unexpected 304 Not Modified without If-None-Match".into(),
					))
				}
			}
			Ok(FetchOutcome::Modified { body, etag }) => {
				let index = RegistryIndex::parse(&body)?;
				Ok(IndexFetch::Loaded(Box::new((index, etag))))
			}
			Err(CodePushError::NotFound(_)) => {
				self.cached_index = None;
				self.settled_etag = None;
				Ok(IndexFetch::Missing)
			}
			Err(error) => Err(error),
		}
	}

	fn current_container_hash(&mut self) -> Option<String> {
		if let Some(hash) = &self.current_container_hash {
			return Some(hash.clone());
		}

		if self.current_container.is_empty() {
			return None;
		}

		let hash = hash_bytes(&self.current_container);
		self.current_container_hash = Some(hash.clone());
		Some(hash)
	}

	fn offer(&mut self, index: ChannelIndex, delta_bases: Option<&[String]>) -> UpdateOffer {
		let manifest = index.manifest;
		let (app, channel) = (manifest.app.as_str(), manifest.channel.as_str());
		let (version, build) = (&manifest.version, manifest.build);
		let release = ObjectKey::release(app, channel, version, build);
		// Without a running container there is nothing to patch. When the
		// index advertises available delta bases (`Some`), skip the delta
		// request unless our running container hash is listed. Legacy indexes
		// omit `delta_bases` (`None`), so we probe as before.
		let delta = self
			.is_newer(&manifest)
			.then(|| self.current_container_hash())
			.flatten()
			.filter(|base_hash| delta_bases.is_none_or(|bases| bases.contains(base_hash)))
			.and_then(|base_hash| {
				let json_key = ObjectKey::delta(app, channel, version, build, &base_hash)?;
				let bin_key = self
					.prefer_binary_deltas
					.then(|| ObjectKey::binary_delta(app, channel, version, build, &base_hash))
					.flatten();
				Some((json_key, bin_key, base_hash))
			});

		UpdateOffer {
			download_url: format!("/{}", release.url_path()),
			delta_url: delta
				.as_ref()
				.map(|(json_key, _, _)| format!("/{}", json_key.url_path())),
			binary_delta_url: delta
				.as_ref()
				.and_then(|(_, bin_key, _)| bin_key.as_ref())
				.map(|key| format!("/{}", key.url_path())),
			delta_base_hash: delta.map(|(_, _, base_hash)| base_hash),
			manifest,
			signature: index.signature,
		}
	}

	/// Checks that an offer may be installed: signed by a trusted key, for
	/// this client's app and channel, and newer than the running release.
	///
	/// The signature covers the whole manifest — app, channel, version, build,
	/// mandatory flag, and every file hash — so once it verifies, the other
	/// checks are checks of what the publisher actually released.
	pub fn verify_offer(&self, offer: &UpdateOffer) -> Result<(), CodePushError> {
		let manifest = &offer.manifest;
		self.verify_release(manifest, offer.signature.as_ref())?;

		if !self.is_newer(manifest) {
			return Err(CodePushError::NotNewer {
				current: format!("{}+{}", self.current_version, self.current_build),
				offered: format!("{}+{}", manifest.version, manifest.build),
			});
		}

		Ok(())
	}

	/// Checks that a release is signed by a trusted key and is for this
	/// client's app and channel.
	fn verify_release(
		&self,
		manifest: &BundleManifest,
		signature: Option<&ReleaseSignature>,
	) -> Result<(), CodePushError> {
		self.trusted_keys.verify(manifest, signature)?;

		manifest.verify_target(&self.app, &self.channel, self.native_track.as_ref())
	}

	/// Whether a release is newer than the running one, comparing version and
	/// then build.
	fn is_newer(&self, manifest: &BundleManifest) -> bool {
		(&manifest.version, manifest.build) > (&self.current_version, self.current_build)
	}

	/// Runs one full sync: check, download, verify, stage into `staging_dir`.
	///
	/// The offer is verified by [`Self::check`] before anything is downloaded,
	/// and the container, whether downloaded or rebuilt from a delta, must
	/// carry the signed manifest and match every file hash in it before
	/// anything is staged.
	///
	/// When the offer includes a delta, the compact `LKD2` binary delta is
	/// tried first, then the JSON delta; if fetching, parsing, or applying
	/// fails for any reason (not on the registry, stale base, corrupt bytes,
	/// over the size cap), the sync falls back to the full download and reports
	/// `used_delta: false`. Failures of the full download or of container
	/// verification are returned as errors.
	///
	/// The release replaces `staging_dir` whole: it is written to a temporary
	/// directory next to it and renamed into place, so files of the previous
	/// release do not survive, and a sync that fails leaves the previous
	/// staging as it was.
	pub fn sync(&mut self, staging_dir: &Path) -> Result<SyncReport, CodePushError> {
		let UpdatePlan::Available(offer) = self.check()? else {
			return Ok(SyncReport {
				updated: false,
				version: None,
				used_delta: false,
			});
		};
		let (download, parsed) = self.download_offer_parsed(*offer)?;
		stage(staging_dir, &parsed)?;
		self.current_container = download.container;
		self.current_container_hash = None;
		self.current_version = download.manifest.version.clone();
		self.current_build = download.manifest.build;

		Ok(SyncReport {
			updated: true,
			version: Some(download.manifest.version),
			used_delta: download.used_delta,
		})
	}

	/// Downloads and authenticates an update without staging or advancing the
	/// running release. Native hosts confirm identity only after a healthy
	/// frame.
	pub fn download_verified(&mut self) -> Result<Option<VerifiedDownload>, CodePushError> {
		match self.check()? {
			UpdatePlan::UpToDate => Ok(None),
			UpdatePlan::Available(offer) => self.download_offer(*offer).map(Some),
		}
	}

	/// Fetches the approvals file of the release `manifest` describes. A
	/// registry without one, a 404, has no approvals for it yet.
	///
	/// The file is bounded by [`ObjectKind::Approvals`]'s size before it is
	/// parsed, and nothing in it is verified: that is
	/// [`ProvenancePolicy::verify`]'s job.
	pub fn fetch_approvals(
		&mut self,
		manifest: &BundleManifest,
	) -> Result<ReleaseApprovals, CodePushError> {
		let url = self.url(&ObjectKey::approvals_of(manifest));

		match self
			.transport
			.fetch_within(&url, ObjectKind::Approvals.max_bytes())
		{
			Ok(body) => ReleaseApprovals::from_slice(&body),
			Err(CodePushError::NotFound(_)) => Ok(ReleaseApprovals::empty()),
			Err(error) => Err(error),
		}
	}

	/// Downloads and authenticates the container of an offer [`Self::check`]
	/// returned, so already verified.
	///
	/// With a [`ProvenancePolicy`], the release's approvals are fetched and
	/// verified first, so an unapproved release is refused before its
	/// container is downloaded.
	pub(crate) fn download_offer(
		&mut self,
		offer: UpdateOffer,
	) -> Result<VerifiedDownload, CodePushError> {
		self.download_offer_parsed(offer)
			.map(|(download, _)| download)
	}

	/// Downloads, authenticates, and returns both the [`VerifiedDownload`] and
	/// its already-verified [`crate::manifest::Container`] so callers do not
	/// decompress and re-hash the container a second time.
	pub(crate) fn download_offer_parsed(
		&mut self,
		offer: UpdateOffer,
	) -> Result<(VerifiedDownload, crate::manifest::Container), CodePushError> {
		let (approvals, source) = if self.provenance.is_some() {
			let approvals = self.fetch_approvals(&offer.manifest)?;
			let policy = self.provenance.as_ref().expect("checked above");
			let source = policy.verify(&offer.manifest, &approvals.approvals)?;
			(Some(approvals), Some(source))
		} else {
			(None, None)
		};

		let delta_bytes = if let Some(base_hash) = offer.delta_base_hash.as_deref() {
			offer
				.binary_delta_url
				.as_deref()
				.and_then(|url| self.fetch_binary_delta(url, base_hash).ok())
				.or_else(|| {
					offer
						.delta_url
						.as_deref()
						.and_then(|url| self.fetch_delta(url, base_hash).ok())
				})
		} else {
			None
		};

		let used_delta = delta_bytes.is_some();
		let container_bytes = if let Some(bytes) = delta_bytes {
			bytes
		} else {
			let url = self.resolve(&offer.download_url);
			let bytes = self
				.transport
				.fetch_within(&url, self.max_container_bytes)?;
			self.within_limit("container", bytes.len())?;
			bytes
		};

		let (manifest, _) = crate::manifest::container_manifest(&container_bytes)?;

		if manifest.bundle_hash() != offer.manifest.bundle_hash() {
			return Err(CodePushError::HashMismatch {
				path: "<container>".to_owned(),
				expected: offer.manifest.bundle_hash(),
				actual: manifest.bundle_hash(),
			});
		}

		let parsed = read_container(&container_bytes)?;
		let signature = offer
			.signature
			.ok_or_else(|| CodePushError::Unsigned(parsed.manifest.bundle_hash()))?;

		let download = VerifiedDownload {
			container: container_bytes,
			manifest: parsed.manifest.clone(),
			signature,
			used_delta,
			approvals,
			source,
		};

		Ok((download, parsed))
	}

	/// Fails when `len` bytes are over [`Self::with_max_container_bytes`].
	fn within_limit(&self, what: &str, len: usize) -> Result<(), CodePushError> {
		if len as u64 > self.max_container_bytes {
			return Err(CodePushError::Malformed(format!(
				"the {what} is {len} bytes, over the {} byte limit",
				self.max_container_bytes
			)));
		}

		Ok(())
	}

	/// Fetches the compact `LKD2` binary delta and applies it directly to the
	/// running container using the cached base hash.
	fn fetch_binary_delta(
		&mut self,
		delta_url: &str,
		base_hash: &str,
	) -> Result<Vec<u8>, CodePushError> {
		let url = self.resolve(delta_url);
		let delta_bytes = self
			.transport
			.fetch_within(&url, self.max_container_bytes)?;
		self.within_limit("binary delta", delta_bytes.len())?;
		let current_hash = self
			.current_container_hash()
			.unwrap_or_else(|| hash_bytes(&self.current_container));

		if current_hash != base_hash {
			return Err(CodePushError::DeltaBaseMismatch {
				expected: base_hash.to_owned(),
				actual: current_hash,
			});
		}

		crate::delta::apply_binary_delta(
			&self.current_container,
			Some(&current_hash),
			&delta_bytes,
			self.max_container_bytes,
		)
	}

	/// Fetches the offered delta (either JSON `.jsondelta` or compact `LKD2`
	/// binary delta) and applies it to the running container, returning the
	/// patched container bytes.
	fn fetch_delta(&mut self, delta_url: &str, base_hash: &str) -> Result<Vec<u8>, CodePushError> {
		let url = self.resolve(delta_url);
		let delta_bytes = self
			.transport
			.fetch_within(&url, self.max_container_bytes)?;
		self.within_limit("delta", delta_bytes.len())?;
		let current_hash = self
			.current_container_hash()
			.unwrap_or_else(|| hash_bytes(&self.current_container));

		if delta_bytes.starts_with(crate::delta::BINARY_DELTA_MAGIC) {
			if current_hash != base_hash {
				return Err(CodePushError::DeltaBaseMismatch {
					expected: base_hash.to_owned(),
					actual: current_hash,
				});
			}
			return crate::delta::apply_binary_delta(
				&self.current_container,
				Some(&current_hash),
				&delta_bytes,
				self.max_container_bytes,
			);
		}

		let delta: crate::delta::Delta = serde_json::from_slice(&delta_bytes)?;

		if delta.base_hash != base_hash || delta.base_hash != current_hash {
			return Err(CodePushError::DeltaBaseMismatch {
				expected: base_hash.to_owned(),
				actual: current_hash,
			});
		}

		crate::delta::apply_delta_with_base_hash(
			&self.current_container,
			&current_hash,
			&delta,
			self.max_container_bytes,
		)
	}

	/// Resolves an offer URL: they are path-absolute (`/app/channel/...`),
	/// resolved against the registry base rather than fetched on their own.
	fn resolve(&self, url: &str) -> String {
		format!("{}/{}", self.base_url, url.trim_start_matches('/'))
	}

	/// The URL of a file in the registry.
	fn url(&self, key: &ObjectKey) -> String {
		format!("{}/{}", self.base_url, key.url_path())
	}

	/// The version the client now tracks.
	pub fn current_version(&self) -> &Version {
		&self.current_version
	}
}

/// Replaces `staging_dir` with a parsed container's files.
///
/// The files are written and synced in a temporary sibling, which then takes
/// the place of the previous staging. Until that rename, the previous staging
/// is untouched; if the rename fails, the previous staging is moved back.
fn stage(staging_dir: &Path, container: &crate::manifest::Container) -> Result<(), CodePushError> {
	let parent = durable::parent_of(staging_dir);
	std::fs::create_dir_all(parent)?;
	let files: Vec<(&str, &[u8])> = container
		.files
		.iter()
		.map(|(path, content)| (path.as_str(), content.as_slice()))
		.collect();
	let staged = durable::assemble_directory(staging_dir, &files)?;
	let previous = if staging_dir.try_exists()? {
		let previous = durable::temporary_sibling(staging_dir)?;

		if let Err(error) = std::fs::rename(staging_dir, &previous) {
			// The rename already failed; that error is the one to report.
			let _ = std::fs::remove_dir_all(&staged);

			return Err(error.into());
		}

		Some(previous)
	} else {
		None
	};

	if let Err(error) = std::fs::rename(&staged, staging_dir) {
		// Put the previous staging back; the failed rename is what to report.
		if let Some(previous) = &previous {
			let _ = std::fs::rename(previous, staging_dir);
		}

		let _ = std::fs::remove_dir_all(&staged);

		return Err(error.into());
	}

	durable::sync_directory(parent)?;

	if let Some(previous) = previous {
		std::fs::remove_dir_all(previous)?;
	}

	Ok(())
}

impl ReleaseStore {
	/// Computes the update plan for a client, for the dynamic `check` route.
	///
	/// Reads only the channel index and publisher metadata. Release and delta
	/// bodies are never read while computing an offer.
	pub fn plan_update(
		&self,
		app: &str,
		channel: &str,
		current: &Version,
		current_build: u64,
	) -> Result<UpdatePlan, crate::store::StoreError> {
		let Some(index) = self.index(app, channel)? else {
			return Ok(UpdatePlan::UpToDate);
		};

		if index.format_version != INDEX_FORMAT_VERSION
			|| crate::installed::NativeTrack::is_channel(channel)
		{
			return Err(CodePushError::Activation(
				"this channel requires a rollout-aware host".into(),
			)
			.into());
		}
		let latest = index.manifest;
		let newer = latest.version > *current
			|| (latest.version == *current && latest.build > current_build);

		if !newer {
			return Ok(UpdatePlan::UpToDate);
		}

		// A delta applies only when the client runs exactly the release the
		// delta was computed against, matched by container hash rather than
		// by version: out-of-order ingests and rebuilt versions mean the
		// previous release is not necessarily the delta's base.
		let current_hash = self.container_hash(app, channel, current, current_build)?;
		let delta_key = current_hash
			.as_ref()
			.and_then(|hash| ObjectKey::delta(app, channel, &latest.version, latest.build, hash));

		let has_delta = match delta_key {
			Some(key) => self.object_exists(&key)?,
			None => false,
		};

		let (app, channel) = (encode_component(app), encode_component(channel));
		Ok(UpdatePlan::Available(Box::new(UpdateOffer {
			download_url: format!(
				"/{app}/{channel}/download/{}/{}",
				encode_component(&latest.version.to_string()),
				latest.build
			),
			delta_url: has_delta.then(|| {
				format!(
					"/{app}/{channel}/delta/{}/{current_build}",
					encode_component(&current.to_string())
				)
			}),
			binary_delta_url: current_hash
				.as_deref()
				.and_then(|hash| {
					ObjectKey::binary_delta(
						&latest.app,
						&latest.channel,
						&latest.version,
						latest.build,
						hash,
					)
				})
				.filter(|key| self.object_exists(key).unwrap_or(false))
				.map(|key| format!("/{}", key.url_path())),
			delta_base_hash: current_hash.filter(|_| has_delta),
			manifest: latest,
			signature: index.signature,
		})))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::manifest::Container;
	use crate::manifest::MANIFEST_FORMAT_VERSION;

	/// A parsed container holding `files`; staging reads nothing else.
	fn container(files: &[(&str, &[u8])]) -> Container {
		Container {
			manifest: BundleManifest {
				format_version: MANIFEST_FORMAT_VERSION,
				app: "app".to_owned(),
				channel: "production".to_owned(),
				version: Version::new(1, 0, 0),
				build: 1,
				entry: "app.wasm".to_owned(),
				files: Vec::new(),
				created_unix: 0,
				mandatory: false,
			},
			files: files
				.iter()
				.map(|(path, content)| ((*path).to_owned(), content.to_vec()))
				.collect(),
		}
	}

	/// Every file under `directory`, as a `/`-separated relative path and its
	/// contents, sorted.
	fn tree(directory: &Path) -> Vec<(String, Vec<u8>)> {
		walkdir::WalkDir::new(directory)
			.sort_by_file_name()
			.into_iter()
			.map(|entry| entry.expect("walk"))
			.filter(|entry| entry.file_type().is_file())
			.map(|entry| {
				let relative = entry
					.path()
					.strip_prefix(directory)
					.expect("under the directory")
					.to_string_lossy()
					.replace('\\', "/");
				(relative, std::fs::read(entry.path()).expect("read"))
			})
			.collect()
	}

	/// The names in `directory`, sorted.
	fn names(directory: &Path) -> Vec<String> {
		let mut names: Vec<_> = std::fs::read_dir(directory)
			.expect("read directory")
			.map(|entry| {
				entry
					.expect("entry")
					.file_name()
					.to_string_lossy()
					.into_owned()
			})
			.collect();
		names.sort();
		names
	}

	#[test]
	fn staging_replaces_the_previous_release_whole() {
		let parent = tempfile::tempdir().expect("parent");
		let staging = parent.path().join("staged");
		stage(
			&staging,
			&container(&[("app.wasm", b"v1"), ("assets/old.txt", b"not in v2")]),
		)
		.expect("stage v1");
		stage(&staging, &container(&[("app.wasm", b"v2")])).expect("stage v2");
		assert_eq!(tree(&staging), [("app.wasm".to_owned(), b"v2".to_vec())]);
		assert_eq!(
			names(parent.path()),
			["staged"],
			"nothing temporary survives"
		);
	}

	#[test]
	fn a_failed_stage_leaves_the_previous_staging_intact() {
		let parent = tempfile::tempdir().expect("parent");
		let staging = parent.path().join("staged");
		let v1 = [("app.wasm", b"v1".as_slice()), ("assets/logo.png", b"logo")];
		stage(&staging, &container(&v1)).expect("stage v1");
		// `assets` cannot be a file and a directory at once.
		let broken = container(&[
			("app.wasm", b"v2"),
			("assets", b"a file"),
			("assets/logo.png", b"new"),
		]);
		assert!(stage(&staging, &broken).is_err());
		assert_eq!(
			tree(&staging),
			v1.map(|(path, content)| (path.to_owned(), content.to_vec()))
		);
		assert_eq!(
			names(parent.path()),
			["staged"],
			"nothing temporary survives"
		);
	}
}
