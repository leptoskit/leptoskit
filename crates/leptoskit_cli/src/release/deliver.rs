//! Publish only a freshly planned, explicitly approved strict guest. The
//! publisher's local store (including its decision journal) is trusted state.

mod origin;

#[cfg(test)]
mod tests;

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_codepush::ReleaseSigningKey;
use leptoskit_codepush::TrustedKeys;
use leptoskit_codepush::hash_bytes;
use leptoskit_codepush::installed::UpdateConfiguration;
use leptoskit_codepush::rollout::Requirement;
use leptoskit_codepush::rollout::Rollout;
use leptoskit_codepush::rollout::Status;
use leptoskit_codepush::rollout::Track;
use serde::Serialize;

use super::Route;
use super::evidence;
use super::plan;
use super::version;

/// Delivery requires an independent pin of the complete request and an
/// explicit distribution policy decision. No credentials are read from disk.
#[derive(Debug, clap::Args)]
pub struct Args {
	/// Trusted release request in JSON, run from the app's Git root.
	#[arg(long, value_name = "REQUEST")]
	input: PathBuf,
	/// Independently approved SHA-256 of the exact request bytes.
	#[arg(long, value_name = "PIN")]
	request_sha256: String,
	/// Persistent local release store directory.
	#[arg(long, value_name = "DIR")]
	store: PathBuf,
	/// Increasing rollout revision for this native track.
	#[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..))]
	revision: u64,
	/// First Unix second when this approval expires.
	#[arg(long, value_name = "N")]
	expires_unix: u64,
	/// Initial cohort size from 0 to 10000 (100 means 1%).
	#[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(0..=10_000))]
	basis_points: u16,
	/// Confirm this distribution permits this downloaded code.
	#[arg(long, required = true)]
	policy_approved: bool,
}

#[derive(Debug, Serialize)]
struct Delivery {
	release_id: String,
	app: String,
	channel: String,
	version: semver::Version,
	build: u64,
	bundle_hash: String,
	rollout: Rollout,
}

fn now() -> Result<u64> {
	Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

impl Args {
	pub(super) fn run(self) -> Result<()> {
		let delivery = self.deliver(Path::new("."), || {
			crate::codepush::load_signing_key(None)
				.context("inject LEPTOSKIT_CODEPUSH_SIGNING_KEY with MonoSecret")
		})?;
		println!("{}", serde_json::to_string(&delivery)?);
		Ok(())
	}

	fn deliver(
		&self,
		root: &Path,
		load: impl FnOnce() -> Result<ReleaseSigningKey>,
	) -> Result<Delivery> {
		ensure!(
			self.policy_approved,
			"explicit distribution approval required"
		);
		ensure!(
			self.revision > 0 && self.basis_points <= 10_000 && self.expires_unix > now()?,
			"invalid or expired rollout approval"
		);
		let bytes = fs::read(&self.input)?;
		ensure!(
			hash_bytes(&bytes) == self.request_sha256,
			"release request SHA-256 mismatch"
		);
		let dir = self.input.parent().context("missing request directory")?;
		let plan = plan(root, dir, serde_json::from_slice(&bytes)?)?;
		ensure!(
			plan.route == Route::Ota,
			"delivery requires an ota plan: {:?}",
			plan.reasons
		);
		let ota = plan
			.ota
			.as_ref()
			.context("strict build evidence required")?;
		let shipped = plan
			.request
			.shipped
			.as_ref()
			.context("missing shipped build")?;
		let config: UpdateConfiguration =
			serde_json::from_slice(&evidence::read_pinned(dir, &ota.codepush)?)?;
		let native = config.track.as_ref().context("missing strict track")?;
		native.verify_pin(&config)?;
		let candidate = &plan.request.candidate;
		let next = version(candidate)?;
		native.verify_version(&next)?;
		ensure!(
			config.enabled
				&& !config.allow_http
				&& config.app == ota.app
				&& config.channel == ota.channel
				&& native.package_id == plan.request.app_id
				&& native.distribution == plan.request.distribution
				&& native.native_version == version(shipped)?
				&& native.native_build == shipped.build,
			"shipped track does not match approval"
		);
		let keys = TrustedKeys::from_hex(&config.public_keys)?;
		let track = Track {
			app: &config.app,
			channel: &config.channel,
			keys: &keys,
		};
		// Never pack an evidence directory. Only these two verified byte strings
		// cross the signing boundary, even if the archive changes afterwards.
		let guest = tempfile::tempdir()?;

		for (name, file) in [("app.wasm", &ota.wasm), ("runtime.json", &ota.runtime)] {
			fs::write(guest.path().join(name), evidence::read_pinned(dir, file)?)?;
		}

		let signer = load()?;
		ensure!(
			keys.contains(&signer.public_key()),
			"publisher not trusted by shipped build"
		);
		let rollout = Rollout {
			revision: self.revision,
			expires_unix: self.expires_unix,
			basis_points: self.basis_points,
			status: Status::Running,
			requirement: Requirement::Optional,
		};
		let origin = origin::Origin::open(&self.store, track)?;
		let bundle_hash =
			origin.publish(&plan, &self.request_sha256, &signer, &rollout, guest.path())?;
		Ok(Delivery {
			release_id: plan.release_id,
			app: config.app,
			channel: config.channel,
			version: next,
			build: candidate.build,
			bundle_hash,
			rollout,
		})
	}
}
