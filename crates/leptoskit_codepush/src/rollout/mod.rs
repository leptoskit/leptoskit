//! Signed rollout controls and host decisions for one native release track.
//!
//! A publisher can expand a pilot, pause it, or withdraw a staged bundle
//! without replacing any release files. Each change needs a new signed revision
//! on the same app and channel. Renew before expiry. Offline installations can
//! use their last authenticated control until it expires, so a pause takes
//! effect on receipt and cannot recall a confirmed release.
//!
//! # Example
//!
//! An internal host can stage a fix during checkout and wait for settlement
//! before trying it. Only the publisher needs the signing key.
//!
//! ```
//! use leptoskit_codepush::{rollout::*, semver::Version};
//! # use leptoskit_codepush::{BundleManifest, CodePushError, ReleaseSigningKey, TrustedKeys, UpdateOffer};
//! # fn main() -> Result<(), CodePushError> {
//! # let key = ReleaseSigningKey::from_seed(&[7; 32]);
//! # let manifest = BundleManifest {
//! #     app: "shop".into(), channel: "ios-internal-1.0.0-a".into(), version: Version::new(1, 0, 1),
//! #     format_version: 1, build: 1, entry: "main.wasm".into(), files: vec![],
//! #     created_unix: 1, mandatory: false,
//! # };
//! # let offer = UpdateOffer { signature: Some(key.sign(&manifest)), manifest,
//! #     download_url: String::new(), delta_url: None, binary_delta_url: None, delta_base_hash: None };
//! # let pinned_keys = TrustedKeys::new([key.public_key()])?;
//! # let local_id = [3; 16];
//! let control = Rollout {
//!     revision: 1, expires_unix: 2_000_000_000, basis_points: 10_000,
//!     status: Status::Running, requirement: Requirement::Optional,
//! }.sign(&offer.manifest, &key)?;
//!
//! // On the host, pin the track independently of the offer.
//! let track = Track { app: "shop", channel: "ios-internal-1.0.0-a", keys: &pinned_keys };
//! let current = ReleaseVersion { version: Version::new(1, 0, 0), build: 1 };
//! let mut host = Host {
//!     installation: &local_id, active: &current, floor: &current, native: &current,
//!     staged_hash: None, work: Work::InFlight, connectivity: Connectivity::Online,
//!     now: 1_900_000_000,
//! };
//! let mut state = RolloutState::default(); // First use only.
//! if state.control() != Some(&control) {
//!     state.accept(track, &offer, &control, host.now)?;
//! }
//! assert_eq!(state.decide(track, &offer, &host)?.action, Action::StageSilently);
//! let saved = serde_json::to_vec(&state)?;
//!
//! // After durable storage, independent verification and staging.
//! let mut state: RolloutState = serde_json::from_slice(&saved)?;
//! let hash = offer.manifest.bundle_hash();
//! host.staged_hash = Some(&hash);
//! assert_eq!(state.decide(track, &offer, &host)?.action, Action::Defer);
//! host.work = Work::SavedOrRecovered; // Payment settled and receipt saved.
//! assert_eq!(state.decide(track, &offer, &host)?.action, Action::Activate);
//! # Ok(())
//! # }
//! ```
//!
//! Serialize access to the state and persist it alongside the signed offer
//! before each action. Fetch controls even if the newest release is unchanged.
//! Call [`RolloutState::accept`] for new revisions and [`RolloutState::decide`]
//! for the cached one. A missing or invalid control never authorizes a stage
//! or launch. Keep the current app and recovery paths usable on errors.
//!
//! This module performs no I/O. The host checks native compatibility, source
//! approvals, downloaded bytes and prior failed launches. Recheck at each
//! safe point with fresh time and work state. Only health confirmation can
//! raise the installed floor. To revert a confirmed update, package the
//! known-good files under a higher version, sign it and advance the revision.
//! Use `lk codepush rollout` to sign the channel index. Hosts must opt in
//! explicitly and persist the accepted revision before downloading.

use semver::Version;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;

use crate::BundleManifest;
use crate::CodePushError;
use crate::ReleasePublicKey;
use crate::ReleaseSigningKey;
use crate::TrustedKeys;
use crate::UpdateOffer;
use crate::signing::decode_hex;

mod decision;
pub use decision::*;

#[cfg(test)]
mod tests;

const CONTEXT: &[u8] = b"leptoskit-codepush-rollout-v1:";
const MAX_STATEMENT_BYTES: usize = 4096;

/// The same ordering as the installed bundle floor, also usable for native builds.
#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseVersion {
	/// Semantic version.
	pub version: Version,
	/// Build number within the version.
	pub build: u64,
}

impl From<&BundleManifest> for ReleaseVersion {
	fn from(manifest: &BundleManifest) -> Self {
		Self {
			version: manifest.version.clone(),
			build: manifest.build,
		}
	}
}

/// Resume a paused release by signing a higher revision with `Running`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
	/// Admit the selected cohort.
	Running,
	/// Keep staged bytes but suspend staging and activation.
	Paused,
	/// Discard the candidate. To undo a confirmed release, publish the
	/// known-good files again with a higher signed version and revision.
	Withdrawn,
}

/// Security deadlines apply only while an installed version is below a signed minimum.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Requirement {
	/// No deadline or restrictions.
	Optional,
	/// At least one minimum must be set. Grace lasts until the absolute
	/// deadline, so neither a restart nor re-signing restarts the clock.
	Security {
		/// Lowest supported running bundle on this track.
		minimum_bundle: Option<ReleaseVersion>,
		/// Lowest supported native shell. Only a store upgrade can satisfy this.
		minimum_native: Option<ReleaseVersion>,
		/// First second at which new sensitive operations are restricted.
		deadline_unix: u64,
	},
}

/// Mutable publisher policy, signed independently of immutable release bytes.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rollout {
	/// Strictly increasing across all releases on this app and channel, starting at one.
	pub revision: u64,
	/// First Unix second at which this policy can no longer authorize anything.
	pub expires_unix: u64,
	/// Fraction of installations admitted, from zero through 10,000 inclusive.
	pub basis_points: u16,
	/// Whether the candidate is available.
	pub status: Status,
	/// Minimum versions and deadline, independent of the legacy mandatory bit.
	/// Only the admitted cohort of a running rollout is subject to these
	/// restrictions. Use 10,000 basis points for a track-wide deadline.
	pub requirement: Requirement,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Statement {
	app: String,
	channel: String,
	bundle_hash: String,
	rollout: Rollout,
}

/// Transport and cache envelope. The signature covers the exact UTF-8 statement
/// prefixed with `leptoskit-codepush-rollout-v1:`. Bound the response before
/// deserializing it and keep the signed string intact.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedRollout {
	statement: String,
	public_key: String,
	signature: String,
}

fn invalid(message: &str) -> CodePushError {
	CodePushError::Activation(format!("invalid rollout: {message}"))
}

impl Statement {
	fn validate(&self) -> Result<(), CodePushError> {
		let policy = &self.rollout;

		if policy.revision == 0
			|| policy.basis_points > 10_000
			|| policy.expires_unix == 0
			|| self.app.trim().is_empty()
			|| self.channel.trim().is_empty()
		{
			return Err(invalid("invalid track, revision, coverage or expiry"));
		}

		if self.bundle_hash.len() != 64
			|| !self
				.bundle_hash
				.bytes()
				.all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
		{
			return Err(invalid("invalid bundle hash"));
		}

		if let Requirement::Security {
			minimum_bundle,
			minimum_native,
			deadline_unix,
		} = &policy.requirement
		{
			if minimum_bundle.is_none() && minimum_native.is_none() {
				return Err(invalid("security policy needs a minimum version"));
			}

			if *deadline_unix >= policy.expires_unix {
				return Err(invalid("deadline must precede expiry"));
			}
		}

		Ok(())
	}
}

impl Rollout {
	fn validate_candidate(&self, manifest: &BundleManifest) -> Result<(), CodePushError> {
		if let Requirement::Security {
			minimum_bundle: Some(min),
			..
		} = &self.requirement
			&& min > &ReleaseVersion::from(manifest)
		{
			return Err(invalid("candidate cannot satisfy minimum bundle"));
		}

		Ok(())
	}

	/// Bind a policy to the exact release, without modifying its signature or payload.
	pub fn sign(
		self,
		manifest: &BundleManifest,
		key: &ReleaseSigningKey,
	) -> Result<SignedRollout, CodePushError> {
		self.validate_candidate(manifest)?;
		let statement = Statement {
			app: manifest.app.clone(),
			channel: manifest.channel.clone(),
			bundle_hash: manifest.bundle_hash(),
			rollout: self,
		};
		statement.validate()?;
		let statement = serde_json::to_string(&statement)?;
		let message = signed_message(&statement)?;
		Ok(SignedRollout {
			statement,
			public_key: key.public_key().to_hex(),
			signature: hex::encode(key.sign_message(&message)),
		})
	}
}

fn signed_message(statement: &str) -> Result<Vec<u8>, CodePushError> {
	if statement.len() > MAX_STATEMENT_BYTES {
		return Err(invalid("oversized statement"));
	}

	Ok([CONTEXT, statement.as_bytes()].concat())
}

/// Trusted inputs from the installed host, independent of the registry.
#[derive(Debug, Clone, Copy)]
pub struct Track<'a> {
	/// Installed app identifier.
	pub app: &'a str,
	/// Exact host-pinned channel encoding platform, distribution, native
	/// baseline and runtime lineage. Never derive this from an offer.
	pub channel: &'a str,
	/// Publisher keys pinned in the native app.
	pub keys: &'a TrustedKeys,
}

impl SignedRollout {
	// An expired control still authenticates the track's revision, even when
	// the next release has different bytes. It cannot authorize an action.
	fn verify_statement(&self, track: Track<'_>) -> Result<Statement, CodePushError> {
		let message = signed_message(&self.statement)?;
		let key = ReleasePublicKey::from_hex(&self.public_key)?;

		if !track.keys.contains(&key) {
			return Err(CodePushError::UntrustedKey(self.public_key.clone()));
		}
		if !key.verifies(
			&message,
			&decode_hex("a rollout signature", &self.signature)?,
		) {
			return Err(CodePushError::BadSignature("rollout".into()));
		}
		let statement: Statement = serde_json::from_str(&self.statement)?;
		statement.validate()?;

		if statement.app != track.app || statement.channel != track.channel {
			return Err(invalid("control belongs to another track"));
		}

		Ok(statement)
	}

	fn authenticate(
		&self,
		track: Track<'_>,
		offer: &UpdateOffer,
	) -> Result<Statement, CodePushError> {
		let manifest = &offer.manifest;
		track.keys.verify(manifest, offer.signature.as_ref())?;
		self.bound_statement(track, manifest)
	}

	/// Authenticate the binding even for an expired revision being renewed.
	/// The caller independently verifies the manifest signature.
	pub(crate) fn policy(
		&self,
		track: Track<'_>,
		manifest: &BundleManifest,
	) -> Result<Rollout, CodePushError> {
		Ok(self.bound_statement(track, manifest)?.rollout)
	}

	fn bound_statement(
		&self,
		track: Track<'_>,
		manifest: &BundleManifest,
	) -> Result<Statement, CodePushError> {
		let statement = self.verify_statement(track)?;

		if manifest.app != track.app
			|| manifest.channel != track.channel
			|| statement.bundle_hash != manifest.bundle_hash()
		{
			return Err(invalid("control, release or installed track mismatch"));
		}
		statement.rollout.validate_candidate(manifest)?;
		Ok(statement)
	}
}

impl Rollout {
	fn expired(&self, now: u64) -> bool {
		now >= self.expires_unix
	}

	pub(crate) fn check_expiry(&self, now: u64) -> Result<(), CodePushError> {
		if self.expired(now) {
			return Err(invalid("expired control"));
		}

		Ok(())
	}
}

impl Track<'_> {
	/// Stable bucket in 0..10,000 for a locally generated random installation
	/// ID. Length prefixes separate fields even if they contain delimiters.
	/// Neither the release nor the policy revision reshuffles installations.
	pub fn bucket(self, installation: &[u8; 16]) -> u16 {
		let mut hash = Sha256::new();
		hash.update(b"leptoskit-codepush-cohort-v1:");

		for field in [self.app, self.channel] {
			hash.update((field.len() as u64).to_be_bytes());
			hash.update(field.as_bytes());
		}

		hash.update(installation);
		let digest = hash.finalize();
		let mut bytes = [0; 8];

		bytes.copy_from_slice(&digest[..8]);
		(u64::from_be_bytes(bytes) % 10_000) as u16
	}
}
