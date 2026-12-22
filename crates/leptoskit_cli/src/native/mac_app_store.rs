//! A single sandboxed app for App Store Connect. Developer ID signing,
//! notarization and uploading are separate operations.

use std::fs;
use std::num::NonZeroU64;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_config::LeptoskitConfig;
use plist::Dictionary;
use plist::Value;

use crate::publish::tools::Runner;
use crate::publish::tools::System;
use crate::publish::tools::Tool;

mod bundle;
#[cfg(test)]
mod tests;

const SANDBOX: &str = "com.apple.security.app-sandbox";
const CLIENT: &str = "com.apple.security.network.client";
const APP_ID: &str = "com.apple.application-identifier";
const TEAM: &str = "com.apple.developer.team-identifier";

#[derive(Debug, Clone, clap::Args)]
pub struct Options {
	/// App from native build macos --release --unsigned.
	#[arg(long)]
	app: PathBuf,
	/// Reviewed App Sandbox plist with the team and application identifiers.
	#[arg(long)]
	approved_entitlements: PathBuf,
	/// Explicit Mac App Store distribution profile for this app.
	#[arg(long)]
	provisioning_profile: PathBuf,
	/// Apple Developer team ID.
	#[arg(long)]
	team_id: String,
	/// Positive `CFBundleVersion` already present in the app.
	#[arg(long)]
	build_number: NonZeroU64,
	/// Full Apple Distribution or 3rd Party Mac Developer Application certificate name.
	#[arg(long)]
	app_identity: String,
	/// Full 3rd Party Mac Developer Installer certificate name.
	#[arg(long)]
	installer_identity: String,
	/// New .pkg path in an existing directory. Example.pkg installs Example.app.
	#[arg(long)]
	out: PathBuf,
}

pub(super) use bundle::mark_release;

pub(super) fn run(options: &Options) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;
	config.ensure_application_root()?;
	super::ensure_target_enabled(&config, super::Target::Macos)?;
	ensure!(
		cfg!(target_os = "macos"),
		"Mac App Store packaging requires macOS"
	);
	let _guard = super::lock::acquire(&root)?;
	options.package(&root, &config, &System)?;
	println!("built Mac App Store package at {}", options.out.display());
	Ok(())
}

impl Options {
	fn validate(&self, root: &Path, config: &LeptoskitConfig) -> Result<()> {
		ensure!(
			!config.codepush.enabled,
			"disable CodePush and rebuild for the Mac App Store"
		);
		ensure!(
			!super::safari::configured(config) && config.native.macos.aps_environment.is_none(),
			"Safari extensions and push require separate entitlement review"
		);
		ensure!(
			!super::widgets::apple::configured(config, true),
			"native.widgets shares a folder with the app through a sandbox exception the Mac App \
			 Store doesn't accept; leave the widgets out of this build, or publish it with your \
			 Developer ID"
		);
		ensure!(
			!config.native.package_id.is_empty(),
			"set native.package_id"
		);
		ensure!(
			self.approved_entitlements.is_file() && self.provisioning_profile.is_file(),
			"provide regular files for --approved-entitlements and --provisioning-profile"
		);
		let team = &self.team_id;
		ensure!(
			team.len() == 10
				&& team
					.bytes()
					.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
				&& config
					.native
					.apple_team_id
					.as_ref()
					.is_none_or(|id| id == team),
			"invalid --team-id or mismatch with native.apple_team_id"
		);
		let matches = |name: &str, prefix: &str| {
			!name.contains(['"', '\\'])
				&& !name.chars().any(char::is_control)
				&& name
					.strip_prefix(prefix)
					.and_then(|s| s.strip_suffix(&format!(" ({team})")))
					.is_some_and(|holder| !holder.trim().is_empty())
		};
		ensure!(
			matches(&self.app_identity, "Apple Distribution: ")
				|| matches(&self.app_identity, "3rd Party Mac Developer Application: "),
			"expected a Mac App Store application identity for {team}"
		);
		ensure!(
			matches(
				&self.installer_identity,
				"3rd Party Mac Developer Installer: "
			),
			"expected a Mac App Store installer identity for {team}"
		);

		let counter = root.join("build.json");
		if counter.try_exists()? {
			let data: serde_json::Value =
				serde_json::from_slice(&fs::read(counter)?).context("invalid build.json")?;
			ensure!(
				data["build"].as_u64() == Some(self.build_number.get()),
				"--build-number must match the positive build in build.json"
			);
		}
		ensure!(
			self.out.extension().is_some_and(|ext| ext == "pkg"),
			"--out must name a .pkg"
		);
		ensure!(
			matches!(self.out.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
			"refusing to replace existing or inaccessible output {}",
			self.out.display()
		);
		Ok(())
	}

	fn package(&self, root: &Path, config: &LeptoskitConfig, runner: &dyn Runner) -> Result<()> {
		self.validate(root, config)?;
		let parent = std::path::absolute(&self.out)?
			.parent()
			.context("missing output directory")?
			.canonicalize()?;
		ensure!(
			!parent.starts_with(self.app.canonicalize()?),
			"output must be outside the app"
		);
		let scratch = tempfile::tempdir_in(parent)?;
		let dir = scratch.path();
		let app = dir.join(
			self.out
				.with_extension("app")
				.file_name()
				.context("missing app name")?,
		);
		ensure!(app.to_str().is_some(), "expected a UTF-8 output path");
		let id = &config.native.package_id;
		let approved = Value::from_file(&self.approved_entitlements)
			.context("read --approved-entitlements")?;
		let entitlements = approved
			.as_dictionary()
			.context("expected an entitlements dictionary")?;
		check_ids(entitlements, &self.team_id, id)?;
		ensure!(
			entitlements.get(SANDBOX) == Some(&Value::Boolean(true)),
			"App Sandbox must be enabled"
		);
		for (key, value) in entitlements {
			ensure!(
				matches!(key.as_str(), APP_ID | TEAM | SANDBOX)
					|| (key == CLIENT && value.as_boolean() == Some(true)),
				"unapproved entitlement: {key}"
			);
		}
		let plist = dir.join("approved.plist");
		approved.to_file_xml(&plist)?;

		bundle::stage(&self.app, &app, config, self.build_number, runner)?;
		super::desktop::embed_profile(&app, Some(&self.provisioning_profile))?;
		let xml = runner.output(
			&Tool::new("/usr/bin/security")
				.args(["cms", "-D", "-i"])
				.path(&app.join("Contents/embedded.provisionprofile")),
		)?;
		let profile =
			Value::from_reader_xml(xml.as_bytes()).context("decode provisioning profile")?;
		let certificates = profile_certificates(&profile, &self.team_id, id)?;

		runner.run(
			&Tool::new("/usr/bin/codesign")
				.args([
					"--force",
					"--sign",
					&self.app_identity,
					"--timestamp=none",
					"--entitlements",
				])
				.path(&plist)
				.path(&app),
		)?;
		let requirement = format!(
			r#"=anchor apple generic and identifier "{id}" and certificate leaf[subject.OU] = "{}" and certificate leaf[subject.CN] = "{}""#,
			self.team_id, self.app_identity
		);
		runner.run(
			&Tool::new("/usr/bin/codesign")
				.args(["--verify", "--strict", "-R", &requirement])
				.path(&app),
		)?;
		let signed = runner.output(
			&Tool::new("/usr/bin/codesign")
				.args([
					"--display",
					"--entitlements",
					"-",
					"--xml",
					"--extract-certificates=cert",
				])
				.dir(dir)
				.path(&app),
		)?;
		ensure!(
			Value::from_reader_xml(signed.as_bytes())? == approved,
			"signed entitlements differ from approval"
		);
		let leaf = fs::read(dir.join("cert0")).context("read app signing certificate")?;
		ensure!(
			certificates
				.iter()
				.any(|cert| cert.as_data() == Some(&leaf)),
			"app signer is not in the provisioning profile"
		);

		let pkg = dir.join("product.pkg");
		runner.run(
			&Tool::new("/usr/bin/productbuild")
				.arg("--component")
				.path(&app)
				.args(["/Applications", "--sign", &self.installer_identity])
				.path(&pkg),
		)?;
		let meta = pkg
			.symlink_metadata()
			.context("productbuild did not write a package")?;
		ensure!(
			meta.is_file() && meta.len() > 0,
			"expected a nonempty package"
		);
		let report = runner.output(
			&Tool::new("/usr/sbin/pkgutil")
				.arg("--check-signature")
				.path(&pkg),
		)?;
		// pkgutil can label a pre-submission Mac App Store installer
		// "(Development)". Require the exact Store leaf in every case.
		ensure!(
			report.lines().any(|line| matches!(
				line.trim(),
				"Status: signed by a certificate trusted by macOS"
					| "Status: signed by a developer certificate issued by Apple (Development)"
					| "Status: signed by a developer certificate issued by Apple for distribution"
			)) && report
				.lines()
				.find_map(|line| line.trim().strip_prefix("1. "))
				== Some(&self.installer_identity),
			"untrusted package or installer identity mismatch"
		);
		// The private staging directory is on the same volume. Publish only a
		// verified package, without replacing a concurrent writer's file.
		fs::hard_link(pkg, &self.out).context("publish new .pkg")?;
		Ok(())
	}
}

fn check_ids(entries: &Dictionary, team: &str, id: &str) -> Result<()> {
	ensure!(
		entries.get(TEAM).and_then(Value::as_string) == Some(team)
			&& entries.get(APP_ID).and_then(Value::as_string) == Some(&format!("{team}.{id}")),
		"entitlements must match the team and explicit application identifier"
	);
	Ok(())
}

fn profile_certificates<'a>(profile: &'a Value, team: &str, id: &str) -> Result<&'a [Value]> {
	let data = profile
		.as_dictionary()
		.context("expected a provisioning profile dictionary")?;
	ensure!(
		data.get("TeamIdentifier") == Some(&Value::Array(vec![team.into()]))
			&& data.get("Platform") == Some(&Value::Array(vec!["OSX".into()]))
			&& !data.contains_key("ProvisionedDevices")
			&& !data.contains_key("ProvisionsAllDevices"),
		"expected a Mac App Store distribution profile for {team}"
	);
	let expires = data
		.get("ExpirationDate")
		.and_then(Value::as_date)
		.context("missing profile expiration")?;
	ensure!(
		SystemTime::from(expires) > SystemTime::now(),
		"expired provisioning profile"
	);
	let entries = data
		.get("Entitlements")
		.and_then(Value::as_dictionary)
		.context("missing profile entitlements")?;
	check_ids(entries, team, id)?;
	for key in ["get-task-allow", "com.apple.security.get-task-allow"] {
		ensure!(
			entries
				.get(key)
				.is_none_or(|v| v.as_boolean() == Some(false)),
			"debug profile is unsupported"
		);
	}
	let certs = data
		.get("DeveloperCertificates")
		.and_then(Value::as_array)
		.context("missing profile certificates")?;
	ensure!(
		!certs.is_empty()
			&& certs
				.iter()
				.all(|v| v.as_data().is_some_and(|bytes| !bytes.is_empty())),
		"invalid profile certificates"
	);
	Ok(certs)
}
