//! Inspect local release inputs before loading credentials or creating a build.
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::Result;
use leptoskit_config::ConfigError;
use leptoskit_config::IconPlatform;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::publish::STORES;
use serde::Deserialize;
use serde::Serialize;
use url::Url;

use super::PublishArgs;
use super::Store;
use super::images;
use super::play;
use super::quest;
use crate::native::Target;

#[derive(Default, Serialize)]
struct Report {
	ok: bool,
	stores: Vec<&'static str>,
	version: Option<String>,
	build_number: Option<u64>,
	checked_in_build: Option<u64>,
	errors: Vec<String>,
	warnings: Vec<String>,
	manual: Vec<String>,
}

pub(super) fn run(args: &PublishArgs) -> Result<()> {
	let mut report = Report {
		build_number: args.build_number.explicit(),
		..Report::default()
	};

	match LeptoskitConfig::load() {
		Ok((config, root)) => report.check(&root, &config, &args.stores),
		Err(error) => report.errors.push(config_problem(&error)),
	}
	report.ok = report.errors.is_empty();

	if args.json {
		println!("{}", serde_json::to_string_pretty(&report)?);
	} else {
		report.print();
	}

	anyhow::ensure!(report.ok, "publish preflight failed");
	Ok(())
}

// Configuration errors can quote arbitrary input, including secret values.
fn config_problem(error: &ConfigError) -> String {
	match error {
		ConfigError::InvalidPackageId { reason, .. } => {
			format!("Invalid native.package_id: {reason}")
		}
		ConfigError::InvalidPublish(_) => {
			"Check [publish] store settings, platforms and identifiers in leptoskit.toml".into()
		}
		ConfigError::Parse { source, .. } => {
			let location = source
				.span()
				.map_or_else(String::new, |span| format!(" at byte {}", span.start));
			format!("Check leptoskit.toml syntax and field types{location}, including app.version")
		}
		ConfigError::NotFound => error.to_string(),
		_ => "Check leptoskit.toml and the selected app target with lk verify".into(),
	}
}

impl Report {
	fn print(&self) {
		println!(
			"Local publish preflight: {}",
			if self.ok { "passed" } else { "failed" }
		);
		if let Some(version) = &self.version {
			println!("Stores: {}\nApp version: {version}", self.stores.join(", "));
			println!(
				"Build number: {}",
				self.build_number
					.map_or_else(|| "auto".to_owned(), |n| n.to_string())
			);
			if let Some(n) = self.checked_in_build {
				println!("build.json: {n}");
			}
		}
		for (label, messages) in [
			("Error", &self.errors),
			("Warning", &self.warnings),
			("Manual", &self.manual),
		] {
			for message in messages {
				println!("{label}: {message}");
			}
		}
	}

	fn check(&mut self, root: &Path, config: &LeptoskitConfig, requested: &[String]) {
		self.version = Some(config.app.version.to_string());
		let configured = config.publish.stores();
		self.stores = if requested.is_empty() {
			configured.clone()
		} else {
			let Ok(selected) = super::selected_stores(STORES.to_vec(), requested) else {
				self.errors.push(format!(
					"--preflight accepts only store names: {}",
					STORES.join(", ")
				));
				return;
			};
			selected
		};
		if self.stores.is_empty() {
			self.errors.push(
				"Add a store such as [publish.play] or [publish.app_store] to leptoskit.toml"
					.into(),
			);
			return;
		}

		self.check_build(root);
		let store = Store::load(root).unwrap_or_else(|error| {
			self.errors.push(error.to_string());
			Store::default()
		});
		self.check_listing(&store);
		for name in self.stores.clone() {
			if !configured.contains(&name) {
				self.errors
					.push(format!("Add [publish.{name}] to leptoskit.toml"));
			}
			self.errors
				.extend(store.too_long(name, &super::display_name(config)));
			self.check_images(root, name);
			self.check_store(root, config, name);
		}
		self.manual.push("Verify public links, privacy and account deletion, reviewer access with sample data, and the installed release before rollout.".into());
	}

	fn check_build(&mut self, root: &Path) {
		#[derive(Deserialize)]
		struct Counter {
			build: u64,
		}
		match fs::read(root.join("build.json")) {
			Ok(bytes) => match serde_json::from_slice::<Counter>(&bytes) {
				Ok(counter) if counter.build > 0 => self.checked_in_build = Some(counter.build),
				_ => self
					.errors
					.push("Set build.json to an object with a positive integer build field".into()),
			},
			Err(error) if error.kind() == ErrorKind::NotFound => {}
			Err(_) => self.errors.push("Could not read build.json".into()),
		}
		if let Some(build) = self.checked_in_build {
			match self.build_number {
				Some(number) if number != build => self.errors.push(format!(
					"--build-number {number} differs from build.json ({build})"
				)),
				None => self.warnings.push(format!(
					"Auto does not use build.json. Pass --build-number {build} to use its counter."
				)),
				Some(_) => {}
			}
		}
		if self.stores.contains(&"play")
			&& [self.build_number, self.checked_in_build]
				.into_iter()
				.flatten()
				.any(|n| n > 2_100_000_000)
		{
			self.errors.push("Google Play versionCode must not exceed 2100000000. Check --build-number and build.json".into());
		}
	}

	fn check_listing(&mut self, store: &Store) {
		let listing = &store.listing;
		for (field, value) in [
			("privacy_policy", &listing.privacy_policy),
			("support", &listing.support),
			("homepage", &listing.homepage),
		] {
			if let Some(value) = value {
				if field == "support" && !self.stores.contains(&"app_store") {
					continue;
				}
				if !public_url(value) {
					self.errors.push(format!(
						"Set {field} in store/listing.toml to an HTTPS URL without credentials"
					));
				}
			} else if field == "privacy_policy"
				|| (field == "support" && self.stores.contains(&"app_store"))
			{
				self.warnings.push(format!(
					"Add {field} to store/listing.toml or verify it in the store console"
				));
			}
		}
		for (field, value) in [
			("summary", &store.summary),
			("description", &store.description),
			("release_notes", &store.release_notes),
		] {
			if value.is_none() {
				self.warnings.push(format!(
					"Check the store copy or add store/en-US/{field}.md"
				));
			}
		}
		if self.stores.contains(&"play")
			&& store
				.release_notes
				.as_ref()
				.is_some_and(|notes| notes.chars().count() > play::NOTES_LIMIT)
		{
			self.errors.push(format!(
				"Shorten store/en-US/release_notes.md to {} characters for Google Play",
				play::NOTES_LIMIT
			));
		}
	}

	fn check_images(&mut self, root: &Path, name: &str) {
		if !images::TARGETS.iter().any(|target| target.store == name) {
			return;
		}
		let sets = match images::load(root, name) {
			Ok(sets) => sets,
			Err(error) => {
				self.errors.push(error.to_string());
				return;
			}
		};
		if name == "play" {
			for folder in ["android-phone", "play-feature-graphic"] {
				if !sets.iter().any(|set| set.target.folder == folder) {
					self.warnings.push(format!(
						"Check Play Console or add store/screenshots/{folder}"
					));
				}
			}
		} else if sets.is_empty() {
			self.warnings.push(format!(
				"{name}: check screenshots or add them under store/screenshots"
			));
		}
	}

	fn check_store(&mut self, root: &Path, config: &LeptoskitConfig, name: &str) {
		let (platform, manual) = match name {
			"app_store" => (
				IconPlatform::Ios,
				"Verify the signing team, highest build, TestFlight access and export compliance.",
			),
			"macos" => (
				IconPlatform::Macos,
				"Check Developer ID signing, notarization and Gatekeeper for the direct download.",
			),
			"play" => (
				IconPlatform::Android,
				"Verify the highest versionCode, Play App Signing, Data safety, Advertising ID and test track.",
			),
			"solana" => (
				IconPlatform::Android,
				"Verify the publisher wallet and signed APK in the Publisher Portal.",
			),
			"quest" => (
				IconPlatform::Android,
				"Check signing and release channel in the Meta Horizon dashboard.",
			),
			_ => (
				IconPlatform::Extension,
				"Review extension permissions, justifications and privacy disclosures.",
			),
		};
		self.manual.push(format!("{name}: {manual}"));
		if matches!(name, "play" | "quest") {
			self.check_gradle(root, name);
		}
		let icon = config.app.icon_image(platform);
		if let Some(path) = &icon {
			self.check_icon(root, name, path);
		} else {
			self.warnings.push(format!(
				"{name}: check the packaged icon or configure app.icon"
			));
		}
		// Play's listing uses app.icon even when the launcher overrides it.
		if name == "play"
			&& icon != config.app.icon
			&& let Some(path) = &config.app.icon
		{
			self.check_icon(root, "Play listing", path);
		}
	}

	fn check_icon(&mut self, root: &Path, name: &str, path: &Path) {
		if crate::icons::Icon::load(&root.join(path)).is_err() {
			self.errors.push(format!(
				"{name}: check the configured icon path. Use a square PNG of at least 1024 pixels or an SVG"
			));
		}
	}

	fn check_gradle(&mut self, root: &Path, name: &str) {
		let target = if name == "play" {
			Target::Android
		} else {
			Target::Quest
		};
		let path = crate::native::host_dir(root, target).join("app/build.gradle.kts");
		match fs::read_to_string(&path) {
			Ok(script) => {
				let relative = path.strip_prefix(root).unwrap_or(&path);
				self.errors.extend(if name == "play" {
					play::problems(&script, relative)
				} else {
					quest::gradle_problems(&script, relative)
				});
			}
			Err(error) if error.kind() == ErrorKind::NotFound => self.warnings.push(format!(
				"{name}: prepare the native host to check app/build.gradle.kts"
			)),
			Err(_) => self
				.errors
				.push(format!("{name}: cannot read app/build.gradle.kts")),
		}
	}
}

fn public_url(value: &str) -> bool {
	Url::parse(value).is_ok_and(|url| {
		url.scheme() == "https"
			&& url.has_host()
			&& url.username().is_empty()
			&& url.password().is_none()
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn counter_is_optional_but_never_rounded_or_guessed() {
		let dir = tempfile::tempdir().unwrap();
		let check = |number| {
			let mut report = Report {
				stores: vec!["play"],
				build_number: number,
				..Report::default()
			};
			report.check_build(dir.path());
			report
		};
		assert!(check(None).errors.is_empty());
		assert!(check(Some(2_100_000_000)).errors.is_empty());
		assert!(!check(Some(2_100_000_001)).errors.is_empty());
		let path = dir.path().join("build.json");
		for invalid in [
			"{}",
			"0",
			r#"{"build":0}"#,
			r#"{"build":1.5}"#,
			r#"{"build":"4"}"#,
			r#"{"build":2100000001}"#,
			r#"{"build":3} {"build":4}"#,
		] {
			fs::write(&path, invalid).unwrap();
			assert!(!check(None).errors.is_empty(), "{invalid}");
		}
		fs::write(&path, r#"{"build":12}"#).unwrap();
		let report = check(None);
		assert_eq!(report.checked_in_build, Some(12));
		assert_eq!(report.build_number, None);
		assert_eq!(report.warnings.len(), 1);
		assert!(check(Some(12)).errors.is_empty());
		assert!(!check(Some(13)).errors.is_empty());
	}

	#[test]
	fn checks_selected_store_inputs_together_without_echoing_private_values() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let config = LeptoskitConfig::from_toml(
			"[app]\nname = 'notes'\nicon = 'missing.png'\n[publish.play]\n",
			root,
		)
		.unwrap();
		for path in [
			"store/en-US",
			"store/screenshots/android-phone",
			"hosts/android/app",
		] {
			fs::create_dir_all(root.join(path)).unwrap();
		}
		fs::write(
			root.join("store/listing.toml"),
			"privacy_policy = 'https://private@example.org'\nsupport = 'help@example.org'",
		)
		.unwrap();
		fs::write(root.join("store/en-US/summary.md"), "a".repeat(81)).unwrap();
		fs::write(root.join("store/en-US/release_notes.md"), "b".repeat(501)).unwrap();
		fs::write(
			root.join("store/screenshots/android-phone/bad.png"),
			b"invalid",
		)
		.unwrap();
		fs::write(
			root.join("hosts/android/app/build.gradle.kts"),
			"targetSdk = 10",
		)
		.unwrap();

		let mut report = Report::default();
		report.check(root, &config, &[]);
		let errors = report.errors.join("\n");
		for problem in [
			"privacy_policy",
			"summary.md",
			"release_notes.md",
			"android-phone",
			"build.gradle.kts",
			"icon",
		] {
			assert!(errors.contains(problem), "{problem} missing: {errors}");
		}
		assert!(!errors.contains("private"));
		assert!(!errors.contains("support"));
		let mut apple = Report::default();
		apple.check(root, &config, &["app_store".into()]);
		let errors = apple.errors.join("\n");
		assert!(errors.contains("[publish.app_store]"));
		assert!(errors.contains("support"));
		assert!(!errors.contains("build.gradle.kts"));
		assert!(!errors.contains("android-phone"));
	}

	#[test]
	fn malformed_configuration_and_listing_diagnostics_hide_input() {
		let root = tempfile::tempdir().unwrap();
		let error =
			LeptoskitConfig::from_toml("[app]\nversion = 'private'", root.path()).unwrap_err();
		assert!(!config_problem(&error).contains("private"));
		fs::create_dir(root.path().join("store")).unwrap();
		fs::write(root.path().join("store/listing.toml"), "name = private").unwrap();
		let mut report = Report::default();
		report.check(root.path(), &LeptoskitConfig::default(), &["play".into()]);
		assert!(report.errors.iter().any(|s| s.contains("listing.toml")));
		assert!(!serde_json::to_string(&report).unwrap().contains("private"));
	}
}
