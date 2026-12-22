//! Validate the extracted app independently of the archive digest and installer.
//! Apple TN3125 describes the signed profile and the two app identifier keys.

use std::fs;
use std::path::Path;
use std::time::SystemTime;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_config::LeptoskitConfig;
use plist::Dictionary;
use plist::Value;

use super::Delivery;
use super::Runner;
use super::StorePlatform;
use super::Tool;

impl Delivery {
	pub(super) fn team<'a>(&'a self, config: &'a LeptoskitConfig) -> Result<&'a str> {
		let native = config.native.apple_team_id.as_deref();

		let configured = match self.platform {
			StorePlatform::Ios => config
				.publish
				.app_store
				.as_ref()
				.and_then(|s| s.team(native))
				.or(native),
			StorePlatform::Macos => native,
		};

		let team = self
			.team_id
			.as_deref()
			.or(configured)
			.context("set --team-id or native.apple_team_id to the Apple distribution team")?;
		ensure!(
			team.len() == 10
				&& team
					.bytes()
					.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
			"expected a 10-character Apple team ID"
		);
		ensure!(
			configured.is_none_or(|id| id == team),
			"--team-id differs from the configured Apple team"
		);
		Ok(team)
	}

	pub(super) fn verify_signing(
		&self,
		app: &Path,
		dir: &Path,
		runner: &dyn Runner,
		team: &str,
	) -> Result<()> {
		runner
			.run(
				&Tool::new("/usr/bin/codesign")
					.args([
						"--verify",
						"--deep",
						"--strict",
						"-R",
						"=anchor apple generic",
					])
					.path(app),
			)
			.context("invalid Apple app signature")?;

		let entitlements = dir.join("entitlements.plist");
		let mut display = Tool::new("/usr/bin/codesign")
			.args(["--display", "--verbose=4", "--xml", "--entitlements"])
			.path(&entitlements)
			.arg(format!(
				"--extract-certificates={}",
				dir.join("certificate").display()
			))
			.path(app);
		display.read_stderr = true;
		let report = runner.output(&display)?;
		self.check_identity(&report, team)?;

		let profile = match self.platform {
			StorePlatform::Ios => "embedded.mobileprovision",
			StorePlatform::Macos => "Contents/embedded.provisionprofile",
		};

		let decoded = dir.join("profile.plist");
		runner
			.run(
				&Tool::new("/usr/bin/security")
					.args(["cms", "-D", "-i"])
					.path(&app.join(profile))
					.arg("-o")
					.path(&decoded),
			)
			.context("cannot decode the embedded App Store profile")?;
		let signed = Value::from_file(entitlements)?;
		let profile = Value::from_file(decoded)?;
		self.check_profile(
			profile
				.as_dictionary()
				.context("invalid provisioning profile")?,
			signed
				.as_dictionary()
				.context("invalid signed entitlements")?,
			&fs::read(dir.join("certificate0"))?,
			team,
		)
	}

	fn check_identity(&self, report: &str, team: &str) -> Result<()> {
		let field = |name| report.lines().find_map(|line| line.strip_prefix(name));
		ensure!(
			field("TeamIdentifier=") == Some(team) && field("Identifier=") == Some(&self.bundle_id),
			"signed bundle or TeamIdentifier mismatch"
		);
		let leaf = field("Authority=").context("missing signing authority")?;

		let legacy = match self.platform {
			StorePlatform::Ios => "iPhone Distribution: ",
			StorePlatform::Macos => "3rd Party Mac Developer Application: ",
		};

		ensure!(
			(leaf.starts_with("Apple Distribution: ") || leaf.starts_with(legacy))
				&& leaf.ends_with(&format!("({team})")),
			"expected an Apple distribution signing identity"
		);
		Ok(())
	}

	fn check_profile(
		&self,
		profile: &Dictionary,
		signed: &Dictionary,
		leaf: &[u8],
		team: &str,
	) -> Result<()> {
		let (platform, identifier) = match self.platform {
			StorePlatform::Ios => ("iOS", "application-identifier"),
			StorePlatform::Macos => ("OSX", "com.apple.application-identifier"),
		};

		ensure!(
			profile
				.get("Platform")
				.and_then(Value::as_array)
				.is_some_and(|values| values.iter().any(|v| v.as_string() == Some(platform))),
			"wrong provisioning platform"
		);
		ensure!(
			!profile.contains_key("ProvisionedDevices")
				&& !profile.contains_key("ProvisionsAllDevices"),
			"device and enterprise profiles cannot be submitted"
		);
		ensure!(
			profile
				.get("ExpirationDate")
				.and_then(Value::as_date)
				.is_some_and(|date| SystemTime::from(date) > SystemTime::now()),
			"missing or expired App Store profile"
		);
		ensure!(
			only(profile, "TeamIdentifier")?.as_string() == Some(team),
			"provisioning team mismatch"
		);
		ensure!(
			!leaf.is_empty() && only(profile, "DeveloperCertificates")?.as_data() == Some(leaf),
			"profile does not authorize the app signing certificate"
		);

		let prefix = only(profile, "ApplicationIdentifierPrefix")?
			.as_string()
			.context("missing app identifier prefix")?;
		let app_id = format!("{prefix}.{}", self.bundle_id);
		let allowed = profile
			.get("Entitlements")
			.and_then(Value::as_dictionary)
			.context("missing provisioning entitlements")?;

		for entitlements in [allowed, signed] {
			ensure!(
				entitlements.get(identifier).and_then(Value::as_string) == Some(&app_id)
					&& entitlements
						.get("com.apple.developer.team-identifier")
						.and_then(Value::as_string)
						== Some(team),
				"app or team entitlement mismatch"
			);

			for key in ["get-task-allow", "com.apple.security.get-task-allow"] {
				ensure!(
					entitlements
						.get(key)
						.is_none_or(|v| v.as_boolean() == Some(false)),
					"App Store delivery forbids {key}"
				);
			}
		}

		if self.platform == StorePlatform::Macos {
			ensure!(
				signed
					.get("com.apple.security.app-sandbox")
					.and_then(Value::as_boolean)
					== Some(true),
				"Mac App Store delivery requires App Sandbox"
			);
		}

		Ok(())
	}
}

fn only<'a>(profile: &'a Dictionary, key: &str) -> Result<&'a Value> {
	match profile
		.get(key)
		.and_then(Value::as_array)
		.map(Vec::as_slice)
	{
		Some([value]) => Ok(value),
		_ => anyhow::bail!("expected exactly one {key} in the App Store profile"),
	}
}
