//! Inspect local release inputs before loading credentials or creating a build.
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::Result;
use leptoskit_config::ConfigError;
use leptoskit_config::IconPlatform;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::publish::PREFLIGHT_ONLY_STORES;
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

mod stores;

#[derive(Default, Serialize)]
struct Report {
	ok: bool,
	stores: Vec<&'static str>,
	preflight_only: Vec<&'static str>,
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
	/// Print the report for a person, including each manual dashboard step.
	fn print(&self) {
		println!(
			"Local publish preflight: {}",
			if self.ok { "passed" } else { "failed" }
		);

		if let Some(version) = &self.version {
			println!("Stores: {}\nApp version: {version}", self.stores.join(", "));

			if !self.preflight_only.is_empty() {
				println!(
					"Preflight-only (no upload): {}",
					self.preflight_only.join(", ")
				);
			}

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
		let configured_preflight_only = config.publish.preflight_only_stores();
		let all_configured: Vec<&'static str> = configured
			.iter()
			.chain(configured_preflight_only.iter())
			.copied()
			.collect();
		self.stores = if requested.is_empty() {
			all_configured.clone()
		} else {
			let accepted: Vec<&'static str> = STORES
				.iter()
				.chain(PREFLIGHT_ONLY_STORES.iter())
				.copied()
				.collect();

			let Ok(selected) = super::selected_stores(accepted, requested) else {
				self.errors.push(format!(
					"--preflight accepts only store names: {}",
					STORES
						.iter()
						.chain(PREFLIGHT_ONLY_STORES.iter())
						.copied()
						.collect::<Vec<_>>()
						.join(", ")
				));

				return;
			};
			selected
		};

		self.preflight_only = self
			.stores
			.iter()
			.copied()
			.filter(|name| PREFLIGHT_ONLY_STORES.contains(name))
			.collect();

		if self.stores.is_empty() {
			self.errors.push(
				"Add a store such as [publish.play] or [publish.app_store] to leptoskit.toml"
					.into(),
			);

			return;
		}

		if let Err(error) = super::check_codepush_stores(config, &self.stores) {
			self.errors.push(error.to_string());
		}

		self.check_build(root);
		let store = Store::load(root).unwrap_or_else(|error| {
			self.errors.push(error.to_string());
			Store::default()
		});
		self.check_listing(&store);

		for name in self.stores.clone() {
			if !all_configured.contains(&name) {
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
		self.read_build_counter(root);
		self.check_checked_in_build();
		self.check_play_build_number();
	}

	/// Read and validate `build.json`'s build counter, when present.
	fn read_build_counter(&mut self, root: &Path) {
		#[derive(Deserialize)]
		struct Counter {
			build: u64,
		}

		let bytes = match fs::read(root.join("build.json")) {
			Ok(bytes) => bytes,

			Err(error) if error.kind() == ErrorKind::NotFound => return,
			Err(_) => {
				self.errors.push("Could not read build.json".into());

				return;
			}
		};

		match serde_json::from_slice::<Counter>(&bytes) {
			Ok(counter) if counter.build > 0 => self.checked_in_build = Some(counter.build),
			_ => self
				.errors
				.push("Set build.json to an object with a positive integer build field".into()),
		}
	}

	/// Compare a checked-in build counter with an explicit `--build-number`.
	fn check_checked_in_build(&mut self) {
		let Some(build) = self.checked_in_build else {
			return;
		};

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

	/// Refuse Google Play build numbers over 2100000000.
	fn check_play_build_number(&mut self) {
		if !self.stores.contains(&"play") {
			return;
		}

		let too_large = [self.build_number, self.checked_in_build]
			.into_iter()
			.flatten()
			.any(|number| number > 2_100_000_000);

		if too_large {
			self.errors.push("Google Play versionCode must not exceed 2100000000. Check --build-number and build.json".into());
		}
	}

	fn check_listing(&mut self, store: &Store) {
		let listing = &store.listing;
		let requires_support =
			self.stores.contains(&"app_store") || self.stores.contains(&"mac_app_store");
		self.check_listing_url("privacy_policy", listing.privacy_policy.as_deref(), true);

		if requires_support {
			self.check_listing_url("support", listing.support.as_deref(), true);
		}

		self.check_listing_url("homepage", listing.homepage.as_deref(), false);
		self.check_listing_copy(store);

		self.check_play_release_notes(store);
	}

	/// Check one listing URL, or warn when a required URL is missing.
	fn check_listing_url(&mut self, field: &str, value: Option<&str>, required: bool) {
		let Some(value) = value else {
			if required {
				self.warnings.push(format!(
					"Add {field} to store/listing.toml or verify it in the store console"
				));
			}

			return;
		};

		if public_url(value) {
			return;
		}

		self.errors.push(format!(
			"Set {field} in store/listing.toml to an HTTPS URL without credentials"
		));
	}

	/// Warn about store copy files that are missing from `store/`.
	fn check_listing_copy(&mut self, store: &Store) {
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
	}

	/// Refuse release notes longer than Google Play takes.
	fn check_play_release_notes(&mut self, store: &Store) {
		if !self.stores.contains(&"play") {
			return;
		}

		let Some(notes) = store.release_notes.as_ref() else {
			return;
		};

		if notes.chars().count() <= play::NOTES_LIMIT {
			return;
		}

		self.errors.push(format!(
			"Shorten store/en-US/release_notes.md to {} characters for Google Play",
			play::NOTES_LIMIT
		));
	}

	/// Check the image folders `store/screenshots/` has for a store.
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
			self.warn_missing_play_images(&sets);
		} else if sets.is_empty() {
			self.warnings.push(format!(
				"{name}: check screenshots or add them under store/screenshots"
			));
		}
	}

	/// Warn for each Google Play screenshot folder the project is missing.
	fn warn_missing_play_images(&mut self, sets: &[images::Set]) {
		for folder in ["android-phone", "play-feature-graphic"] {
			if sets.iter().any(|set| set.target.folder == folder) {
				continue;
			}

			self.warnings.push(format!(
				"Check Play Console or add store/screenshots/{folder}"
			));
		}
	}

	fn check_store(&mut self, root: &Path, config: &LeptoskitConfig, name: &str) {
		match name {
			"mac_app_store" => {
				self.check_mac_app_store(root, config);

				return;
			}
			"microsoft_store" => {
				self.check_microsoft_store(root, config);

				return;
			}
			"appgallery" => {
				self.check_app_gallery(root, config);

				return;
			}
			_ => {}
		}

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

	/// Check the Gradle script for the Play and Meta Horizon hosts.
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
				let problems = gradle_problems(name, &script, relative);
				self.errors.extend(problems);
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

/// The Gradle script problems for `play` or `quest`.
fn gradle_problems(name: &str, script: &str, relative: &Path) -> Vec<String> {
	if name == "play" {
		play::problems(script, relative)
	} else {
		quest::gradle_problems(script, relative)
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
mod tests;
