//! A fixed, already signed release. No source builds, automatic numbering,
//! TestFlight distribution or public release requests on this path.

mod review;
mod signing;
#[cfg(test)]
mod tests;

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Platform;
use serde_json::Value;
use sha2::Digest as _;
use sha2::Sha256;
use url::Url;

use super::API;
use super::AppStore;
use super::Key;
use super::filter;
use crate::publish::Credentials;
use crate::publish::Store;
use crate::publish::apple_version;
use crate::publish::http::Http;
use crate::publish::http::poll;
use crate::publish::images;
use crate::publish::tools::Runner;
use crate::publish::tools::System;
use crate::publish::tools::Tool;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum StorePlatform {
	Ios,
	Macos,
}

impl StorePlatform {
	fn api(self) -> &'static str {
		match self {
			Self::Ios => "IOS",
			Self::Macos => "MAC_OS",
		}
	}
}

/// Inputs pinned by the job that signed and verified the artifact.
#[derive(Debug, clap::Args)]
#[allow(clippy::struct_excessive_bools, reason = "each is a command-line flag")]
pub struct Delivery {
	/// Numeric Apple ID of the app in App Store Connect.
	#[arg(long)]
	app_id: String,
	#[arg(long)]
	bundle_id: String,
	/// Expected Apple signing team, required when the project does not name it.
	#[arg(long)]
	team_id: Option<String>,
	#[arg(long, value_enum)]
	platform: StorePlatform,
	#[arg(long)]
	marketing_version: String,
	#[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
	build_number: u64,
	/// Signed .ipa (ios) or Mac Installer Distribution .pkg (macos).
	#[arg(long)]
	artifact: PathBuf,
	/// SHA-256 recorded by the trusted verification job.
	#[arg(long)]
	sha256: String,
	/// Check local inputs only, without credentials or store requests.
	#[arg(long, conflicts_with_all = ["submit", "credentials", "resume"])]
	preflight: bool,
	/// Submit for App Review. Release after approval stays manual.
	#[arg(
		long,
		required_unless_present = "preflight",
		requires = "declarations_confirmed"
	)]
	submit: bool,
	/// Confirm privacy, ratings, rights, export compliance and review access are complete.
	#[arg(long)]
	declarations_confirmed: bool,
	/// After an interrupted upload, wait for Apple even if no record is visible yet.
	#[arg(long)]
	resume: bool,
	/// Existing publish credentials file, as an alternative to the environment.
	#[arg(long)]
	credentials: Option<PathBuf>,
}

struct Metadata {
	store: Store,
	screenshots: Vec<images::Set>,
}

impl Delivery {
	pub(crate) fn run(&self) -> Result<()> {
		let (config, root) = LeptoskitConfig::load()?;
		let metadata = self.metadata(&config, &root)?;
		let dir = tempfile::tempdir()?;
		let artifact = self.verify(dir.path(), &System, self.team(&config)?)?;

		if self.preflight {
			println!(
				"Verified {} and {}.",
				self.artifact.display(),
				images::describe(&metadata.screenshots)
			);

			return Ok(());
		}

		ensure!(
			self.submit && self.declarations_confirmed,
			"confirm declarations before submission"
		);

		let credentials = Credentials::load(self.credentials.as_deref(), &root)?;
		let key = Key::from_credentials(&credentials)?;
		ensure!(
			!key.issuer.expose().trim().is_empty()
				&& !key.id.expose().is_empty()
				&& key.id.expose().bytes().all(|b| b.is_ascii_alphanumeric()),
			"invalid App Store Connect issuer or key ID"
		);
		let http = Http::default();
		let client = AppStore::new(&http, API, &key);
		let build = self.deliver(&client, &artifact, &System)?;
		let state = self.review(&client, &build, &metadata)?;
		println!(
			"{} {} {} build {} ({build}): {state}. Release is manual.",
			self.bundle_id,
			self.platform.api(),
			self.marketing_version,
			self.build_number
		);

		Ok(())
	}

	fn metadata(&self, config: &LeptoskitConfig, root: &Path) -> Result<Metadata> {
		ensure!(
			!config.codepush.enabled,
			"set codepush.enabled = false for App Store delivery"
		);
		ensure!(
			!self.app_id.is_empty() && self.app_id.bytes().all(|b| b.is_ascii_digit()),
			"expected a numeric --app-id"
		);
		ensure!(
			config.native.package_id == self.bundle_id,
			"--bundle-id differs from native.package_id"
		);
		ensure!(
			apple_version(config) == self.marketing_version,
			"--marketing-version differs from app.version"
		);

		let (platform, store_name) = match self.platform {
			StorePlatform::Ios => {
				if let Some(store) = &config.publish.app_store {
					ensure!(
						store.app_id == self.app_id,
						"--app-id differs from publish.app_store.app_id"
					);
				}

				(Platform::Ios, "app_store")
			}
			StorePlatform::Macos => (Platform::Macos, "mac_app_store"),
		};

		ensure!(
			config.app.platforms.contains(&platform),
			"{platform} is missing from app.platforms"
		);
		let counter = root.join("build.json");

		if counter.try_exists()? {
			let value: Value = serde_json::from_slice(&fs::read(counter)?)?;
			ensure!(
				value["build"].as_u64() == Some(self.build_number),
				"--build-number differs from build.json"
			);
		}

		let store = Store::load(root)?;
		let problems = store.too_long("app_store", &config.app.name);
		ensure!(problems.is_empty(), "{}", problems.join(", "));
		ensure!(
			store.description.is_some()
				&& store.keywords().is_some()
				&& store
					.listing
					.keywords
					.iter()
					.all(|word| !word.trim().is_empty()),
			"provide store/en-US/description.md and keywords in store/listing.toml"
		);
		ensure!(
			store
				.release_notes
				.as_ref()
				.is_some_and(|text| text.chars().count() <= 4000),
			"provide store/en-US/release_notes.md (up to 4000 characters)"
		);
		for (field, value) in [
			("privacy_policy", &store.listing.privacy_policy),
			("support", &store.listing.support),
			("homepage", &store.listing.homepage),
		] {
			if field == "homepage" && value.is_none() {
				continue;
			}

			ensure!(
				value
					.as_deref()
					.and_then(|s| Url::parse(s).ok())
					.is_some_and(|url| url.scheme() == "https"
						&& url.has_host() && url.username().is_empty()
						&& url.password().is_none()),
				"provide an HTTPS {field} without credentials in store/listing.toml"
			);
		}
		let screenshots = images::load(root, store_name)?;
		ensure!(
			!screenshots.is_empty(),
			"missing {platform} screenshots in store/screenshots"
		);
		Ok(Metadata { store, screenshots })
	}

	// Upload the same private copy we hashed and inspected, even if a later
	// job step replaces the original path.
	fn verify(&self, dir: &Path, runner: &dyn Runner, team: &str) -> Result<PathBuf> {
		let extension = match self.platform {
			StorePlatform::Ios => "ipa",
			StorePlatform::Macos => "pkg",
		};

		ensure!(
			self.artifact
				.extension()
				.is_some_and(|ext| ext == extension),
			"expected a .{extension} artifact"
		);
		let artifact = dir.join(format!("App.{extension}"));
		ensure!(fs::copy(&self.artifact, &artifact)? > 0, "empty artifact");
		let mut digest = Sha256::new();
		std::io::copy(&mut fs::File::open(&artifact)?, &mut digest)?;
		ensure!(
			hex::encode(digest.finalize()).eq_ignore_ascii_case(&self.sha256),
			"artifact SHA-256 mismatch"
		);
		let expanded = dir.join("expanded");

		let app = match self.platform {
			StorePlatform::Ios => {
				runner.run(
					&Tool::new("/usr/bin/ditto")
						.args(["-x", "-k"])
						.path(&artifact)
						.path(&expanded),
				)?;
				sole_app(&expanded.join("Payload"), false)?
			}
			StorePlatform::Macos => {
				let signature = runner.output(
					&Tool::new("/usr/sbin/pkgutil")
						.arg("--check-signature")
						.path(&artifact),
				)?;
				ensure!(
					signature.lines().any(|line| line
						.trim()
						.starts_with("1. 3rd Party Mac Developer Installer:")
						&& line.trim().ends_with(&format!("({team})"))),
					"expected a Mac App Store installer signature"
				);
				runner.run(
					&Tool::new("/usr/sbin/pkgutil")
						.arg("--expand-full")
						.path(&artifact)
						.path(&expanded),
				)?;
				sole_app(&expanded, true)?
			}
		};

		self.verify_signing(&app, dir, runner, team)?;

		let (plist, runtime) = match self.platform {
			StorePlatform::Ios => ("Info.plist", "codepush.json"),
			StorePlatform::Macos => ("Contents/Info.plist", "Contents/Resources/codepush.json"),
		};

		let runtime = app.join(runtime);

		if runtime.try_exists()? {
			let bundled: Value = serde_json::from_slice(&fs::read(runtime)?)?;
			ensure!(
				bundled["enabled"] == false,
				"App Store package must disable CodePush"
			);
		}

		let info = plist::Value::from_file(app.join(plist))?;
		let info = info.as_dictionary().context("invalid app Info.plist")?;

		let expected = match self.platform {
			StorePlatform::Ios => "iPhoneOS",
			StorePlatform::Macos => "MacOSX",
		};

		ensure!(
			info.get("CFBundleSupportedPlatforms")
				.and_then(plist::Value::as_array)
				.is_some_and(
					|platforms| platforms.len() == 1 && platforms[0].as_string() == Some(expected)
				),
			"artifact platform mismatch"
		);
		for (field, expected) in [
			("CFBundleIdentifier", &self.bundle_id),
			("CFBundleShortVersionString", &self.marketing_version),
			("CFBundleVersion", &self.build_number.to_string()),
		] {
			ensure!(
				info.get(field).and_then(plist::Value::as_string) == Some(expected),
				"artifact {field} mismatch"
			);
		}
		ensure!(
			info.get("ITSAppUsesNonExemptEncryption")
				.and_then(plist::Value::as_boolean)
				.is_some(),
			"missing ITSAppUsesNonExemptEncryption declaration"
		);
		Ok(artifact)
	}

	fn deliver(
		&self,
		client: &AppStore<'_>,
		artifact: &Path,
		runner: &dyn Runner,
	) -> Result<String> {
		let app = client.json(
			"GET",
			&format!("/v1/apps/{}", self.app_id),
			None,
			"checking the app",
		)?;
		ensure!(
			app["data"]["id"] == self.app_id
				&& app["data"]["attributes"]["bundleId"] == self.bundle_id,
			"App Store Connect app or bundle ID mismatch"
		);
		let mut seen = self.build(client)?;

		if seen.is_none() && !self.check_upload(client, None)? && !self.resume {
			let key = client
				.key
				.file(artifact.parent().context("missing artifact directory")?)?;
			runner
				.run(
					&Tool::new("xcrun")
						.args(["altool", "--upload-package"])
						.path(artifact)
						.args([
							"--api-key",
							key.id.expose(),
							"--api-issuer",
							key.issuer.expose(),
							"--p8-file-path",
						])
						.path(&key.path),
				)
				.context("upload outcome unknown, retry with --resume")?;
		}

		let build = poll(
			"Apple build processing (retry with --resume)",
			120,
			Duration::from_secs(30),
			|| {
				if let Some((id, valid)) = &seen
					&& *valid
				{
					return Ok(Some(id.clone()));
				}
				let next = self.build(client)?;
				if let Some((id, _)) = &seen {
					ensure!(
						next.as_ref().is_some_and(|(found, _)| found == id),
						"build changed during processing"
					);
				}

				seen = next;
				Ok(seen
					.as_ref()
					.and_then(|(id, valid)| valid.then(|| id.clone())))
			},
		)?;
		ensure!(
			self.check_upload(client, Some(&build))?,
			"no upload record for this build"
		);
		Ok(build)
	}

	// Build numbers alone don't prove that a previous run sent these bytes.
	fn check_upload(&self, client: &AppStore<'_>, build: Option<&str>) -> Result<bool> {
		let uploads = client.json(
			"GET",
			&format!(
				"/v1/apps/{}/buildUploads?{}={}&{}={}&{}={}&include=assetFile,build&limit=2",
				self.app_id,
				filter("filter[platform]"),
				self.platform.api(),
				filter("filter[cfBundleShortVersionString]"),
				self.marketing_version,
				filter("filter[cfBundleVersion]"),
				self.build_number
			),
			None,
			"checking incoming uploads",
		)?;
		let Some(upload) = single(&uploads, "upload")? else {
			return Ok(false);
		};
		let attrs = &upload["attributes"];
		ensure!(
			attrs["platform"] == self.platform.api()
				&& attrs["cfBundleShortVersionString"] == self.marketing_version
				&& attrs["cfBundleVersion"].as_str()
					== Some(self.build_number.to_string().as_str()),
			"upload identity mismatch"
		);
		ensure!(
			matches!(
				attrs["state"]["state"].as_str(),
				Some("PROCESSING" | "COMPLETE")
			),
			"failed or incomplete upload, check App Store Connect"
		);

		if let Some(build) = build {
			ensure!(
				attrs["state"]["state"] == "COMPLETE"
					&& upload["relationships"]["build"]["data"]["id"] == build,
				"upload does not match the processed build"
			);

			let asset = id(&upload["relationships"]["assetFile"]["data"])?;
			let file = included(&uploads, "buildUploadFiles", asset)?;
			let checksum = &file["attributes"]["sourceFileChecksums"]["file"];
			ensure!(
				checksum["algorithm"] == "SHA_256"
					&& checksum["hash"]
						.as_str()
						.is_some_and(|hash| hash.eq_ignore_ascii_case(&self.sha256)),
				"missing or mismatched SHA-256 for Apple's upload file"
			);
		}

		Ok(true)
	}

	fn build(&self, client: &AppStore<'_>) -> Result<Option<(String, bool)>> {
		let builds = client.json(
			"GET",
			&format!(
				"/v1/builds?{}={}&{}={}&{}={}&{}={}&include=app,preReleaseVersion&limit=2",
				filter("filter[app]"),
				self.app_id,
				filter("filter[version]"),
				self.build_number,
				filter("filter[preReleaseVersion.version]"),
				self.marketing_version,
				filter("filter[preReleaseVersion.platform]"),
				self.platform.api()
			),
			None,
			"looking up the exact build",
		)?;
		let Some(build) = single(&builds, "build")? else {
			return Ok(None);
		};
		let attrs = &build["attributes"];
		let train = &build["relationships"]["preReleaseVersion"]["data"];
		let version = included(&builds, "preReleaseVersions", id(train)?)?;
		ensure!(
			build["relationships"]["app"]["data"]["id"] == self.app_id
				&& attrs["version"].as_str() == Some(self.build_number.to_string().as_str())
				&& version["attributes"]["version"] == self.marketing_version
				&& version["attributes"]["platform"] == self.platform.api(),
			"build identity mismatch"
		);

		let valid = match attrs["processingState"].as_str() {
			Some("PROCESSING") => false,
			Some("VALID") => {
				ensure!(
					attrs["expired"] == false && attrs["buildAudienceType"] == "APP_STORE_ELIGIBLE",
					"build is expired or ineligible for the App Store"
				);
				ensure!(
					attrs["usesNonExemptEncryption"].is_boolean(),
					"missing export compliance declaration"
				);
				true
			}
			_ => anyhow::bail!("build processing failed or returned an unknown state"),
		};

		Ok(Some((id(build)?.to_owned(), valid)))
	}
}

fn included<'a>(response: &'a Value, kind: &str, key: &str) -> Result<&'a Value> {
	let mut matches = response["included"]
		.as_array()
		.context("missing related resources")?
		.iter()
		.filter(|item| item["type"] == kind && item["id"] == key);
	let resource = matches
		.next()
		.with_context(|| format!("missing {kind} record"))?;
	ensure!(matches.next().is_none(), "ambiguous {kind} record");
	Ok(resource)
}

fn sole_app(root: &Path, recursive: bool) -> Result<PathBuf> {
	let mut dirs = vec![root.to_owned()];
	let mut app = None;

	while let Some(dir) = dirs.pop() {
		for entry in fs::read_dir(dir)? {
			let entry = entry?;

			if entry.file_type()?.is_dir() {
				let path = entry.path();

				if path.extension().is_some_and(|ext| ext == "app") {
					ensure!(
						app.replace(path).is_none(),
						"multiple app bundles in artifact"
					);
				} else if recursive {
					dirs.push(path);
				}
			}
		}
	}

	app.context("missing app bundle in artifact")
}

fn id(resource: &Value) -> Result<&str> {
	resource["id"]
		.as_str()
		.filter(|s| !s.is_empty())
		.context("missing App Store Connect ID")
}

fn single<'a>(response: &'a Value, what: &str) -> Result<Option<&'a Value>> {
	let data = response["data"]
		.as_array()
		.context("expected a store resource list")?;
	ensure!(
		response["links"]["next"].is_null() && data.len() <= 1,
		"ambiguous {what}"
	);
	Ok(data.first())
}
