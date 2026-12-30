use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use anyhow::Result;
use leptoskit_codepush::ReleaseStore;
use leptoskit_codepush::TrustedKeys;
use leptoskit_codepush::layout::parse_release_name;
use leptoskit_codepush::rollout::ReleaseVersion;
use leptoskit_codepush::rollout::Requirement;
use leptoskit_codepush::rollout::Rollout;
use leptoskit_codepush::rollout::Status;
use leptoskit_codepush::rollout::Track;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Platform;

/// A complete replacement policy for the channel's latest release.
#[derive(Debug, clap::Args)]
#[command(group(clap::ArgGroup::new("minimum").multiple(true).args(["minimum_bundle", "minimum_native"])))]
pub struct RolloutArgs {
	/// Release store directory.
	#[arg(long, default_value = "releases")]
	store: String,
	/// Release channel, as passed to `release`. Defaults to the flavor's
	/// `codepush.channel` when a flavor is active, otherwise `production`.
	#[arg(long)]
	channel: Option<String>,
	/// Resolve the channel for this application platform.
	#[arg(long)]
	platform: Option<Platform>,
	/// Publisher key file. Defaults to `LEPTOSKIT_CODEPUSH_SIGNING_KEY`.
	#[arg(long, value_name = "PATH")]
	signing_key: Option<String>,
	/// Positive, increasing revision across all releases on this channel.
	#[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
	revision: u64,
	/// First Unix second when this policy can no longer authorize an update.
	#[arg(long)]
	expires_unix: u64,
	/// Use running to start, resume or expand a rollout.
	#[arg(long, value_parser = parse_status, value_name = "running|paused|withdrawn")]
	status: Status,
	/// Cohort size from 0 to 10000 (100 basis points is 1%).
	#[arg(long, value_parser = clap::value_parser!(u16).range(0..=10_000))]
	basis_points: u16,
	/// Minimum supported bundle on this channel.
	#[arg(long, requires = "deadline_unix", value_parser = parse_minimum, value_name = "VERSION+BUILD")]
	minimum_bundle: Option<ReleaseVersion>,
	/// Minimum supported native shell.
	#[arg(long, requires = "deadline_unix", value_parser = parse_minimum, value_name = "VERSION+BUILD")]
	minimum_native: Option<ReleaseVersion>,
	/// First Unix second to restrict new sensitive work below a minimum.
	#[arg(long, requires = "minimum")]
	deadline_unix: Option<u64>,
}

fn parse_status(value: &str) -> Result<Status, String> {
	match value {
		"running" => Ok(Status::Running),
		"paused" => Ok(Status::Paused),
		"withdrawn" => Ok(Status::Withdrawn),
		_ => Err("expected running, paused or withdrawn".into()),
	}
}

fn parse_minimum(value: &str) -> Result<ReleaseVersion, String> {
	parse_release_name(value)
		.map(|(version, build)| ReleaseVersion { version, build })
		.ok_or_else(|| "expected VERSION+BUILD, e.g. 1.2.3+4".into())
}

impl RolloutArgs {
	pub(super) fn run(self) -> Result<()> {
		let (config, root) = LeptoskitConfig::load()?;
		let requested_channel = super::effective_channel(self.channel.as_deref(), &config);
		let (channel, baseline) =
			super::release_target(&root, &config, requested_channel, self.platform)?;
		let signer = super::load_signing_key(self.signing_key.as_deref())?;
		let keys = if let Some(host) = &baseline {
			TrustedKeys::from_hex(&host.public_keys)?
		} else if config.codepush.public_keys.is_empty() {
			TrustedKeys::new([signer.public_key()])?
		} else {
			TrustedKeys::from_hex(&config.codepush.public_keys)?
		};

		let track = Track {
			app: &config.app.name,
			channel: &channel,
			keys: &keys,
		};

		let requirement = match self.deadline_unix {
			None => Requirement::Optional,
			Some(deadline_unix) => Requirement::Security {
				minimum_bundle: self.minimum_bundle,
				minimum_native: self.minimum_native,
				deadline_unix,
			},
		};

		let policy = Rollout {
			revision: self.revision,
			expires_unix: self.expires_unix,
			status: self.status,
			basis_points: self.basis_points,
			requirement,
		};
		let store = ReleaseStore::open(root.join(self.store))?;

		if let Some(host) = baseline
			&& let Some(latest) = store.latest(track.app, track.channel)?
		{
			host.verify_target(&latest.manifest)?;
		}
		let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
		let manifest = store.set_rollout(track, &signer, policy, now)?;
		println!(
			"signed rollout {} for {} {}+{} on {channel} ({}, {:?}, {} basis points)",
			self.revision,
			manifest.app,
			manifest.version,
			manifest.build,
			manifest.bundle_hash(),
			self.status,
			self.basis_points
		);
		Ok(())
	}
}
