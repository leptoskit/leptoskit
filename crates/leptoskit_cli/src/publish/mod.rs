//! `leptoskit publish`: from source to each store's review queue.
//!
//! Publishing has two steps on every store. **Upload** puts a build where
//! the store keeps it as a draft; `--submit` also sends it for review or
//! release, which reaches users, so nothing does without it. `--dry-run`
//! builds and checks everything and contacts no store. Every run ends with
//! the steps the stores' APIs can't take, which a person, or an agent with
//! `leptoskit skill`, finishes in each dashboard.

mod android_artifact;
pub mod app_store;
pub mod chrome;
pub mod edge;
pub mod firefox;
pub mod google;
pub mod http;
pub mod images;

pub mod listing;

pub mod macos;
pub mod play;
mod play_artifact;
mod preflight;
pub mod quest;
pub mod screenshots;
pub mod secrets;
pub mod solana;

pub mod solana_artifact;
pub mod steps;
pub mod tools;

use std::io::IsTerminal as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::publish::PREFLIGHT_ONLY_STORES;

use self::listing::Store;
use self::secrets::Credentials;
use self::secrets::Secret;
use self::steps::Field;
use self::steps::Report;
use self::steps::Status;
use self::steps::Step;
use self::steps::Who;

/// Single-purpose delivery commands, separate from the source build flow.
#[derive(Debug, clap::Subcommand)]
pub enum PublishCommand {
	/// Check or submit a verified IPA or Mac App Store PKG for manual release.
	Apple(Box<app_store::delivery::Delivery>),
	/// List, or with `--apply` make, the changes at Apple that let an iPhone app receive
	/// pushes.
	ApplePush(Box<app_store::push::PushSetup>),
	/// Verify a signed Android bundle, upload a draft, or submit for managed Play review.
	PlayArtifact(Box<play_artifact::Args>),
	/// Verify an approved Android APK for Solana dApp Store review.
	SolanaArtifact(Box<solana_artifact::Delivery>),
}

/// `leptoskit publish`'s arguments.
#[derive(Debug, Clone, clap::Args)]
#[allow(clippy::struct_excessive_bools, reason = "each is a command-line flag")]
pub struct PublishArgs {
	/// Choose from `chrome`, `edge`, `firefox`, `app_store`, `macos`,
	/// `play`, `solana`, and `quest`. Omit names to publish to all configured
	/// upload targets. Use `mac_app_store`, `microsoft_store`, and `appgallery` only
	/// with `--preflight`. To submit a signed PKG for a sandboxed Mac app,
	/// use `lk publish apple --platform macos`.
	/// `credentials` lists the credentials each configured store needs,
	/// `screenshots` captures the stores' screenshots, and `workflow` writes
	/// the GitHub Actions workflow that publishes on a version tag, instead.
	pub stores: Vec<String>,
	/// Check local release inputs without credentials, builds, writes or network access.
	#[arg(long, conflicts_with_all = ["dry_run", "submit", "staged", "yes", "credentials"])]
	pub preflight: bool,
	/// Build and check everything, and contact no store.
	#[arg(long)]
	pub dry_run: bool,
	/// Also send the upload for review or release, which reaches users.
	#[arg(long)]
	pub submit: bool,
	/// On the Chrome Web Store, keep an approved version until it is
	/// published by hand.
	#[arg(long)]
	pub staged: bool,
	/// Don't ask before submitting; for scripts.
	#[arg(long)]
	pub yes: bool,
	/// Print the report as JSON.
	#[arg(long)]
	pub json: bool,
	/// The app stores' build number (`CFBundleVersion`, `versionCode`):
	/// `auto`, one more than the store's highest, or a number. The macOS
	/// download keeps the app's own unless a number is given.
	#[arg(long, default_value = "auto")]
	pub build_number: BuildNumber,
	/// A TOML file of credentials, by their environment variables' names,
	/// outside the project.
	#[arg(long)]
	pub credentials: Option<PathBuf>,
}

/// Where the report and the store-ready files go.
const OUTPUT: &str = ".leptoskit/publish";

/// The stores that publish the browser extension's packages.
const EXTENSION_STORES: [&str; 3] = ["chrome", "edge", "firefox"];

/// An app store's build number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildNumber {
	/// One more than the store's highest.
	Auto,
	Number(u64),
}

impl BuildNumber {
	fn explicit(self) -> Option<u64> {
		match self {
			Self::Auto => None,
			Self::Number(number) => Some(number),
		}
	}

	fn apk_description(self) -> String {
		match self {
			Self::Auto => "the one the APK carries".to_owned(),
			Self::Number(number) => number.to_string(),
		}
	}
}

impl std::str::FromStr for BuildNumber {
	type Err = String;

	fn from_str(text: &str) -> Result<Self, Self::Err> {
		if text == "auto" {
			return Ok(Self::Auto);
		}

		match text.parse() {
			Ok(number) if number > 0 => Ok(Self::Number(number)),
			_ => Err("a build number is `auto` or a whole number above 0".to_owned()),
		}
	}
}

/// A credential a store needs.
struct Needed {
	store: &'static str,
	name: &'static str,
	how: &'static str,
}

const NEEDED: [Needed; 28] = [
	Needed {
		store: "chrome",
		name: chrome::CREDENTIAL,
		how: chrome::HOW,
	},
	Needed {
		store: "edge",
		name: edge::CLIENT_ID,
		how: edge::HOW,
	},
	Needed {
		store: "edge",
		name: edge::API_KEY,
		how: edge::HOW,
	},
	Needed {
		store: "firefox",
		name: firefox::ISSUER,
		how: firefox::HOW,
	},
	Needed {
		store: "firefox",
		name: firefox::SECRET,
		how: firefox::HOW,
	},
	Needed {
		store: "app_store",
		name: app_store::ISSUER,
		how: app_store::HOW,
	},
	Needed {
		store: "app_store",
		name: app_store::KEY_ID,
		how: app_store::HOW,
	},
	Needed {
		store: "app_store",
		name: app_store::KEY,
		how: app_store::HOW,
	},
	Needed {
		store: "macos",
		name: macos::IDENTITY,
		how: macos::HOW,
	},
	Needed {
		store: "macos",
		name: app_store::ISSUER,
		how: app_store::HOW,
	},
	Needed {
		store: "macos",
		name: app_store::KEY_ID,
		how: app_store::HOW,
	},
	Needed {
		store: "macos",
		name: app_store::KEY,
		how: app_store::HOW,
	},
	Needed {
		store: "play",
		name: play::CREDENTIAL,
		how: play::HOW,
	},
	Needed {
		store: "play",
		name: play::KEYSTORE,
		how: play::KEYSTORE_HOW,
	},
	Needed {
		store: "play",
		name: play::KEYSTORE_PASSWORD,
		how: play::KEYSTORE_HOW,
	},
	Needed {
		store: "play",
		name: play::KEY_ALIAS,
		how: play::KEYSTORE_HOW,
	},
	Needed {
		store: "play",
		name: play::KEY_PASSWORD,
		how: play::KEYSTORE_HOW,
	},
	Needed {
		store: "solana",
		name: solana::API_KEY,
		how: solana::API_KEY_HOW,
	},
	Needed {
		store: "solana",
		name: solana::KEYPAIR,
		how: solana::KEYPAIR_HOW,
	},
	Needed {
		store: "solana",
		name: solana::KEYSTORE,
		how: solana::KEYSTORE_HOW,
	},
	Needed {
		store: "solana",
		name: solana::KEYSTORE_PASSWORD,
		how: solana::KEYSTORE_HOW,
	},
	Needed {
		store: "solana",
		name: solana::KEY_ALIAS,
		how: solana::KEYSTORE_HOW,
	},
	Needed {
		store: "solana",
		name: solana::KEY_PASSWORD,
		how: solana::KEYSTORE_HOW,
	},
	Needed {
		store: "quest",
		name: quest::APP_SECRET,
		how: quest::AUTH_HOW,
	},
	Needed {
		store: "quest",
		name: quest::KEYSTORE,
		how: quest::KEYSTORE_HOW,
	},
	Needed {
		store: "quest",
		name: quest::KEYSTORE_PASSWORD,
		how: quest::KEYSTORE_HOW,
	},
	Needed {
		store: "quest",
		name: quest::KEY_ALIAS,
		how: quest::KEYSTORE_HOW,
	},
	Needed {
		store: "quest",
		name: quest::KEY_PASSWORD,
		how: quest::KEYSTORE_HOW,
	},
];

/// The credential that stands in for `name`: a keystore's bytes, base64
/// encoded, for its file's path, or a Meta user token for the App Secret.
fn alternative(name: &str) -> Option<&'static str> {
	match name {
		crate::native::signing::ANDROID_KEYSTORE => {
			Some(crate::native::signing::ANDROID_KEYSTORE_BASE64)
		}
		solana::KEYSTORE => Some(solana::KEYSTORE_BASE64),
		quest::APP_SECRET => Some(quest::TOKEN),
		_ => None,
	}
}

/// An API's address: the store's own, or an override for a proxy or a
/// test server, such as `LEPTOSKIT_PUBLISH_CHROME_API`. Whatever address
/// this names receives the store's credentials and signed tokens, so only
/// set it deliberately.
fn api(variable: &str, default: &str) -> String {
	std::env::var(variable).unwrap_or_else(|_| default.to_owned())
}

fn require_credentials(stores: &[&str], credentials: &Credentials) -> Result<()> {
	for needed in NEEDED
		.iter()
		.filter(|needed| stores.contains(&needed.store))
	{
		// Keystore bytes and Meta user tokens can stand in for other credentials.
		if alternative(needed.name).is_some_and(|other| credentials.get(other).is_some()) {
			continue;
		}

		credentials.require(needed.name, needed.how)?;
	}

	Ok(())
}

/// Preserve configuration order and publish each store only once, even when
/// the command line names it more than once.
fn selected_stores(
	mut configured: Vec<&'static str>,
	requested: &[String],
) -> Result<Vec<&'static str>> {
	if requested.is_empty() {
		return Ok(configured);
	}

	for store in requested {
		anyhow::ensure!(
			configured.contains(&store.as_str()),
			"`{store}` isn't configured: add [publish.{store}] to leptoskit.toml"
		);
	}

	configured.retain(|store| requested.iter().any(|named| named == store));
	Ok(configured)
}

/// A declared internal or direct distribution cannot override an actual
/// mobile store destination.
fn check_codepush_stores(config: &LeptoskitConfig, stores: &[&str]) -> Result<()> {
	if config.codepush.native_track.is_some()
		&& let Some(store) = stores
			.iter()
			.find(|store| matches!(**store, "app_store" | "play" | "solana" | "quest"))
	{
		anyhow::bail!("strict code push builds cannot be published to {store}");
	}
	Ok(())
}

/// `leptoskit publish`.
///
/// # Errors
///
/// When the configuration, a check, a credential, or a store fails.
pub fn run(args: &PublishArgs) -> Result<()> {
	if args.preflight {
		return preflight::run(args);
	}

	let (config, root) = LeptoskitConfig::load()?;

	for store in &args.stores {
		anyhow::ensure!(
			!PREFLIGHT_ONLY_STORES.contains(&store.as_str()),
			"`{store}` is a preflight-only target. Run `lk publish --preflight {store}`. \
			 `lk publish {store}` does not upload packages."
		);
	}

	let credentials = Credentials::load(args.credentials.as_deref(), &root)?;

	if args.stores.iter().any(|store| store == "screenshots") {
		return screenshots::run(&root, &config.native.package_id, args.dry_run);
	}

	if args.stores.iter().any(|store| store == "workflow") {
		return write_workflow(&root, &config);
	}

	let configured = config.publish.stores();
	let preflight_only = config.publish.preflight_only_stores();
	anyhow::ensure!(
		!configured.is_empty(),
		if preflight_only.is_empty() {
			"no store is configured: add a [publish] table for a store, such as [publish.chrome] \
			 or [publish.play], to leptoskit.toml"
				.to_owned()
		} else {
			format!(
				"only preflight-only targets ({}) are configured. Run `lk publish --preflight` \
				 to check them, or add an upload target such as [publish.chrome] or [publish.play]",
				preflight_only.join(", ")
			)
		}
	);

	if args.stores.iter().any(|store| store == "credentials") {
		print!("{}", list_credentials(&configured, &credentials));

		return Ok(());
	}

	if args.stores.is_empty() && !preflight_only.is_empty() {
		eprintln!(
			"skipping preflight-only targets ({}). Run `lk publish --preflight` to check them.",
			preflight_only.join(", ")
		);
	}

	let stores = selected_stores(configured, &args.stores)?;
	check_codepush_stores(&config, &stores)?;

	if !args.dry_run {
		require_credentials(&stores, &credentials)?;
	}

	let store = Store::load(&root)?;
	let extension = if stores.iter().any(|store| EXTENSION_STORES.contains(store)) {
		Some(Extension::build()?)
	} else {
		None
	};

	let (name, version) = match &extension {
		Some(extension) => (
			extension.manifest["name"]
				.as_str()
				.unwrap_or_default()
				.to_owned(),
			extension.manifest["version"]
				.as_str()
				.unwrap_or_default()
				.to_owned(),
		),
		None => (display_name(&config), apple_version(&config)),
	};

	let submit = args.submit && !args.dry_run && confirm(args, &name, &version, &stores)?;
	let http = http::Http::default();
	let session = Session {
		args,
		root: &root,
		config: &config,
		credentials: &credentials,
		store: &store,
		http: &http,
		runner: &tools::System,
		extension: extension.as_ref(),
		name,
		version,
		submit,
	};
	let mut report = Report::default();

	for store_name in &stores {
		let (summary, steps) = session.publish(store_name)?;
		report.steps.extend(steps);
		report.stores.push(Status {
			store: (*store_name).to_owned(),
			summary,
		});
	}

	let written = report.write(&root.join(OUTPUT))?;

	if args.json {
		println!("{}", serde_json::to_string_pretty(&report)?);
	} else {
		print!("{}", report.text());
		println!(
			"\nWrote these steps to {} (and next-steps.json).",
			written.display()
		);
	}

	Ok(())
}

/// The browser extension's release build, which the extension stores
/// upload.
struct Extension {
	built: crate::extension::Built,
	manifest: serde_json::Value,
}

impl Extension {
	fn build() -> Result<Self> {
		let built = crate::extension::build(true, None)?;
		let manifest = {
			let chromium = built
				.packages
				.iter()
				.find(|package| package.browser == leptoskit_config::Browser::Chromium)
				.or_else(|| built.packages.first())
				.context("the build made no package")?;
			serde_json::from_slice(&std::fs::read(chromium.dir.join("manifest.json"))?)?
		};
		Ok(Self { built, manifest })
	}
}

/// The app's name, as people see it.
fn display_name(config: &LeptoskitConfig) -> String {
	config
		.app
		.display_name
		.clone()
		.or_else(|| {
			config
				.extension
				.as_ref()
				.and_then(|extension| extension.name.clone())
		})
		.or_else(|| config.auth.as_ref().and_then(|auth| auth.app_name.clone()))
		.unwrap_or_else(|| config.app.name.clone())
}

#[cfg(test)]
mod display_name_tests {
	use super::*;

	#[test]
	fn display_name_prefers_app_display_name_over_auth_and_extension() {
		let mut config = LeptoskitConfig::default();
		config.app.name = "water".into();
		config.auth = Some(leptoskit_config::AuthConfig {
			app_name: Some("Water Auth".into()),
			..leptoskit_config::AuthConfig::default()
		});
		assert_eq!(display_name(&config), "Water Auth");

		config.extension = Some(leptoskit_config::ExtensionConfig {
			name: Some("Water Ext".into()),
			..leptoskit_config::ExtensionConfig::default()
		});
		assert_eq!(display_name(&config), "Water Ext");

		config.app.display_name = Some("Water Staging".into());
		assert_eq!(display_name(&config), "Water Staging");
	}
}

/// `app.version` as Apple's version: up to three integers, so a
/// pre-release's label is dropped.
fn apple_version(config: &LeptoskitConfig) -> String {
	let version = &config.app.version;
	format!("{}.{}.{}", version.major, version.minor, version.patch)
}

/// Everything one run's stores share.
struct Session<'a> {
	args: &'a PublishArgs,
	root: &'a Path,
	config: &'a LeptoskitConfig,
	credentials: &'a Credentials,
	store: &'a Store,
	http: &'a http::Http,
	runner: &'a dyn tools::Runner,
	extension: Option<&'a Extension>,
	name: String,
	version: String,
	submit: bool,
}

impl Session<'_> {
	fn extension(&self) -> &Extension {
		self.extension
			.expect("the extension stores build the extension first")
	}

	/// A browser family's zip.
	fn package(&self, browser: leptoskit_config::Browser) -> Result<PathBuf> {
		self.extension()
			.built
			.packages
			.iter()
			.find(|package| package.browser == browser)
			.and_then(|package| package.zip.clone())
			.with_context(|| {
				format!("the build made no {browser} package; add it to [extension].browsers")
			})
	}

	fn checked(&self) -> String {
		format!(
			"{} {} is built and checked; nothing was uploaded.",
			self.name, self.version
		)
	}

	fn chrome(&self) -> Result<(String, Vec<Step>)> {
		let settings = self.config.publish.chrome.as_ref().expect("configured");
		let zip = self.package(leptoskit_config::Browser::Chromium)?;
		let summary = if self.args.dry_run {
			self.checked()
		} else {
			let account = self.credentials.require(chrome::CREDENTIAL, chrome::HOW)?;
			let client = chrome::Chrome::connect(
				self.http,
				&api("LEPTOSKIT_PUBLISH_CHROME_API", chrome::API),
				&api("LEPTOSKIT_PUBLISH_GOOGLE_OAUTH", chrome::OAUTH),
				&account,
				&settings.publisher_id,
				&settings.item_id,
			)?;
			client.upload(std::fs::read(&zip)?)?;

			if self.submit {
				let state = client.submit(self.args.staged)?;
				format!(
					"{} {} is submitted for review ({state}).",
					self.name, self.version
				)
			} else {
				format!("{} {} is uploaded as a draft.", self.name, self.version)
			}
		};

		Ok((
			summary,
			chrome_steps(
				self.root,
				self.config,
				self.store,
				&self.extension().manifest,
				self.submit,
			),
		))
	}

	fn edge(&self) -> Result<(String, Vec<Step>)> {
		let settings = self.config.publish.edge.as_ref().expect("configured");
		let zip = self.package(leptoskit_config::Browser::Chromium)?;
		let summary = if self.args.dry_run {
			self.checked()
		} else {
			let client = edge::Edge::new(
				self.http,
				&api("LEPTOSKIT_PUBLISH_EDGE_API", edge::API),
				&settings.product_id,
				self.credentials.require(edge::CLIENT_ID, edge::HOW)?,
				self.credentials.require(edge::API_KEY, edge::HOW)?,
			);
			client.upload(std::fs::read(&zip)?)?;

			if self.submit {
				let notes = self
					.store
					.release_notes
					.clone()
					.unwrap_or_else(|| format!("Version {}.", self.version));
				client.submit(&notes)?;
				format!(
					"{} {} is submitted for certification.",
					self.name, self.version
				)
			} else {
				format!("{} {} is uploaded as a draft.", self.name, self.version)
			}
		};

		Ok((
			summary,
			edge_steps(self.root, self.config, self.store, self.submit),
		))
	}

	fn firefox(&self) -> Result<(String, Vec<Step>)> {
		let settings = self.config.publish.firefox.clone().unwrap_or_default();
		let guid = self
			.config
			.extension
			.as_ref()
			.and_then(|extension| extension.firefox.as_ref())
			.map(|firefox| firefox.id.clone())
			.context("[extension.firefox] needs the add-on's id")?;
		self.fits("firefox")?;
		let listed = settings.channel == leptoskit_config::publish::FirefoxChannel::Listed;
		// addons.mozilla.org shows one set of screenshots: the first size that
		// has any.
		let screenshots: Vec<images::Set> = if listed {
			images::load(self.root, "firefox")?
				.into_iter()
				.take(1)
				.collect()
		} else {
			Vec::new()
		};

		let zip = self.package(leptoskit_config::Browser::Firefox)?;
		let source = self
			.extension()
			.built
			.source
			.clone()
			.context("the build wrote no Firefox source archive")?;
		let mut run = FirefoxRun {
			guid: &guid,
			settings: &settings,
			store: self.store,
			submitted: self.submit,
			exists: true,
			zip: &zip,
			source: &source,
			root: self.root,
			screenshots: !screenshots.is_empty(),
		};
		let summary = if self.args.dry_run {
			self.checked() + &checked_images(&screenshots)
		} else {
			self.upload_firefox(&mut run, &screenshots)?
		};

		Ok((summary, firefox_steps(&run)))
	}

	/// A missing add-on requires a first submission on the site, so skip
	/// listing updates and report that step instead of aborting the release.
	fn upload_firefox(
		&self,
		run: &mut FirefoxRun<'_>,
		screenshots: &[images::Set],
	) -> Result<String> {
		let client = firefox::Firefox::new(
			self.http,
			&api("LEPTOSKIT_PUBLISH_FIREFOX_API", firefox::API),
			run.guid,
			self.credentials.require(firefox::ISSUER, firefox::HOW)?,
			self.credentials.require(firefox::SECRET, firefox::HOW)?,
		);
		let upload = client.upload(&std::fs::read(run.zip)?, run.settings.channel.name())?;

		let summary = if self.submit {
			match client.submit(&upload, &std::fs::read(run.source)?) {
				Ok(_) => {
					format!(
						"{} {} is submitted ({} channel).",
						self.name,
						self.version,
						run.settings.channel.name()
					)
				}

				Err(error) if error.to_string().contains("has no add-on") => {
					run.exists = false;

					return Ok(format!(
						"{} {} passed validation; the add-on needs its first submission on \
						 the site.",
						self.name, self.version
					));
				}
				Err(error) => return Err(error),
			}
		} else {
			format!(
				"{} {} passed addons.mozilla.org's validation; nothing is submitted yet.",
				self.name, self.version
			)
		};

		if run.settings.channel == leptoskit_config::publish::FirefoxChannel::Listed {
			run.exists = client.listing(
				self.store.listing.name.as_deref(),
				self.store.summary.as_deref(),
				self.store.description.as_deref(),
			)?;
		}

		if run.exists
			&& let Some(set) = screenshots.first()
		{
			run.exists = client.replace_previews(&set.images)?;

			return Ok(summary + &uploaded_images(screenshots));
		}

		Ok(summary)
	}
}

fn testflight_audience(groups: &[app_store::Group]) -> String {
	if groups.is_empty() {
		String::new()
	} else {
		format!(
			" for {}",
			groups
				.iter()
				.map(|group| group.name.as_str())
				.collect::<Vec<_>>()
				.join(", ")
		)
	}
}

impl Session<'_> {
	fn archive_ios(
		&self,
		key: &app_store::Key,
		out: &Path,
		team: &str,
		version: &str,
		build: u64,
	) -> Result<()> {
		crate::native::run(crate::native::NativeCommand::Prepare {
			target: crate::native::Target::Ios,
			release: true,
		})?;
		// Installing the pods generation wrote turns the project into the
		// workspace the archive below builds.
		crate::native::install_ios_pods(self.root)?;

		for stale in ["App.xcarchive", "export"] {
			let stale = out.join(stale);

			if stale.exists() {
				std::fs::remove_dir_all(&stale)?;
			}
		}

		let file = key.file(out)?;
		self.runner.run(&app_store::archive(
			self.root, out, team, version, build, &file,
		))?;
		self.runner.run(&app_store::export(out, &file))
	}

	/// Update the draft listing on every upload. Only a submission attaches the
	/// build and sends this version to App Review.
	fn app_store_listing(
		&self,
		client: &app_store::AppStore<'_>,
		app: &str,
		version: &str,
		id: &str,
		screenshots: &[images::Set],
	) -> Result<String> {
		let (version_id, first) = client.version(app, version)?;
		let text = app_store_text(self.store);

		if !text.is_empty() || !screenshots.is_empty() {
			let localization =
				client.localize(&version_id, "en-US", &serde_json::Value::Object(text))?;

			for set in screenshots {
				client.replace_screenshots(&localization, set.target.kind, &set.images)?;
			}
		}

		if let Some(url) = &self.store.listing.privacy_policy {
			client.privacy_policy(app, url)?;
		}

		if !self.submit {
			return Ok(String::new());
		}

		if !first {
			let notes = self
				.store
				.release_notes
				.clone()
				.unwrap_or_else(|| format!("Version {version}."));
			client.localize(
				&version_id,
				"en-US",
				&serde_json::json!({ "whatsNew": notes }),
			)?;
		}

		client.attach(&version_id, id)?;
		let state = client.submit_for_review(app, &version_id)?;
		Ok(format!(", and submitted for App Review ({state})"))
	}

	fn app_store(&self) -> Result<(String, Vec<Step>)> {
		let settings = self.config.publish.app_store.as_ref().expect("configured");
		let app = &settings.app_id;
		let team = settings
			.team(self.config.native.apple_team_id.as_deref())
			.context("[publish.app_store] needs team_id")?;
		self.fits("app_store")?;
		let screenshots = images::load(self.root, "app_store")?;
		let version = apple_version(self.config);
		let out = self.root.join(OUTPUT).join("ios");
		std::fs::create_dir_all(&out)?;

		std::fs::write(
			out.join("ExportOptions.plist"),
			app_store::export_options(team),
		)?;
		let info_plist =
			crate::native::host_dir(self.root, crate::native::Target::Ios).join("Info.plist");
		let mut uploaded = None;
		let mut beta_review = None;
		let summary = if self.args.dry_run {
			let build = match self.args.build_number {
				BuildNumber::Auto => "one more than App Store Connect's highest".to_owned(),
				BuildNumber::Number(number) => number.to_string(),
			};

			format!(
				"{} {version} is checked; an upload archives it for team {team}, and its build \
				 number will be {build}.{} Nothing was built or uploaded.",
				self.name,
				checked_images(&screenshots)
			)
		} else {
			let key = app_store::Key::from_credentials(self.credentials)?;
			let client = app_store::AppStore::new(
				self.http,
				&api("LEPTOSKIT_PUBLISH_APPLE_API", app_store::API),
				&key,
			);

			let build = match self.args.build_number {
				BuildNumber::Auto => client.highest_build(app)?.map_or(1, |highest| highest + 1),
				BuildNumber::Number(number) => number,
			};

			self.archive_ios(&key, &out, team, &version, build)?;
			let id = client.wait_for_build(app, &version, build)?;
			uploaded = Some(build);
			let groups = client.add_to_groups(app, &id, &settings.testflight_groups)?;

			if groups.iter().any(|group| !group.internal)
				&& let Err(error) = client.submit_for_beta_review(&id)
			{
				beta_review = Some(format!("{error:#}"));
			}
			let tested = testflight_audience(&groups);
			let review = self.app_store_listing(&client, app, &version, &id, &screenshots)?;
			format!(
				"{} {version} (build {build}) is in TestFlight{tested}{review}.{}",
				self.name,
				uploaded_images(&screenshots)
			)
		};

		Ok((
			summary,
			app_store_steps(&AppStoreRun {
				app,
				version: &version,
				build: uploaded,
				root: self.root,
				info_plist: &info_plist,
				encryption_answered: encryption_answered(&info_plist),
				beta_review: beta_review.as_deref(),
				submitted: self.submit,
				store: self.store,
				screenshots: &screenshots,
			}),
		))
	}
}

/// How to get the screenshots of `sizes` (folder names, or prefixes ending
/// in `-`): run the capture when `store/screenshots/screenshots.toml` has
/// one of them, or add `add` to it.
fn capture(root: &Path, sizes: &[&str], add: &str) -> String {
	let planned: Vec<String> = screenshots::Plan::load(root)
		.map(|plan| {
			plan.devices
				.into_keys()
				.filter(|folder| {
					sizes.iter().any(|size| {
						folder == size || (size.ends_with('-') && folder.starts_with(size))
					})
				})
				.collect()
		})
		.unwrap_or_default();

	if planned.is_empty() {
		format!(
			"add {add} to store/screenshots/screenshots.toml, and run `leptoskit publish \
			 screenshots`"
		)
	} else {
		format!(
			"run `leptoskit publish screenshots`, which captures {}",
			planned.join(" and ")
		)
	}
}

/// What a dry run checked of the images, for its summary.
fn checked_images(sets: &[images::Set]) -> String {
	if sets.is_empty() {
		String::new()
	} else {
		format!(" Its screenshots are checked: {}.", images::describe(sets))
	}
}

/// What an upload sent of the images, for its summary.
fn uploaded_images(sets: &[images::Set]) -> String {
	if sets.is_empty() {
		String::new()
	} else {
		format!(" Its screenshots are uploaded: {}.", images::describe(sets))
	}
}

impl Session<'_> {
	/// The relative path of a file under the project, for messages.
	fn relative(&self, path: &Path) -> String {
		path.strip_prefix(self.root)
			.unwrap_or(path)
			.display()
			.to_string()
	}

	fn distribute_macos(&self, plan: &macos::Plan<'_>) -> Result<macos::Artifacts> {
		let identity = self.credentials.require(macos::IDENTITY, macos::HOW)?;
		let key = app_store::Key::from_credentials(self.credentials)?;
		crate::native::run(crate::native::NativeCommand::Build {
			target: crate::native::Target::Macos,
			release: true,
			// The distribution signs the app itself, below, with the
			// Developer ID identity, the entitlements, and the profile.
			// A push-enabled app's own build would otherwise ask for a
			// second, local identity only to have its signature replaced.
			options: crate::native::signing::ReleaseOptions {
				unsigned: plan.provisioning_profile.is_some(),
				..crate::native::signing::ReleaseOptions::default()
			},
		})?;
		std::fs::create_dir_all(plan.out)?;

		for (name, path) in plan.extensions {
			let entitlements = if *name == crate::native::widgets::apple::NAME {
				crate::native::widgets::apple::entitlements(self.config, true)?
			} else {
				crate::native::safari::ENTITLEMENTS.to_owned()
			};

			std::fs::write(path, entitlements)?;
		}

		std::fs::write(
			plan.entitlements,
			crate::native::desktop::distribution_entitlements(self.config)?,
		)?;
		let file = key.file(plan.out)?;
		macos::distribute(
			self.runner,
			&macos::Plan {
				identity: identity.expose(),
				..*plan
			},
			&file,
		)
	}

	fn macos(&self) -> Result<(String, Vec<Step>)> {
		let settings = self.config.publish.macos.clone().unwrap_or_default();
		let out = self.root.join(OUTPUT).join("macos");
		let version = apple_version(self.config);
		let extensions: Vec<_> = [
			(
				crate::native::safari::NAME,
				crate::native::safari::configured(self.config),
			),
			(
				crate::native::widgets::apple::NAME,
				crate::native::widgets::apple::configured(self.config, true),
			),
		]
		.into_iter()
		.filter(|(_, configured)| *configured)
		.map(|(name, _)| (name, out.join(format!("{name}.entitlements"))))
		.collect();
		let extensions: Vec<_> = extensions
			.iter()
			.map(|(name, path)| (*name, path.as_path()))
			.collect();
		let app_entitlements = out.join("App.entitlements");

		// A push-enabled app is checked for its provisioning profile here,
		// before anything is built: without one embedded, macOS refuses to
		// launch what this would sign and notarize.
		let profile = crate::native::desktop::provisioning_profile(self.root, self.config)?;
		let plan = macos::Plan {
			built: &self.root.join(".leptoskit/macos/App.app"),
			out: &out,
			name: &self.name,
			version: &version,
			build: self.args.build_number.explicit(),
			identity: "",
			extensions: &extensions,
			entitlements: &app_entitlements,
			provisioning_profile: profile.as_deref(),
		};
		let artifacts = plan.artifacts();
		let (dmg, zip) = (self.relative(&artifacts.dmg), self.relative(&artifacts.zip));
		let tag = format!("v{}", self.config.app.version);

		let summary = if self.args.dry_run {
			format!(
				"{} {version} is checked; an upload signs it with your Developer ID, notarizes \
				 it, and writes {dmg} and {zip}. Nothing was built or notarized.",
				self.name
			)
		} else {
			let artifacts = self.distribute_macos(&plan)?;

			if self.submit
				&& let Some(repository) = &settings.github_release
			{
				let notes = self
					.store
					.release_notes
					.clone()
					.unwrap_or_else(|| format!("{} {version}.", self.name));
				macos::release(
					self.runner,
					repository,
					&tag,
					&format!("{} {version}", self.name),
					&notes,
					&[&artifacts.dmg, &artifacts.zip],
				)?;

				return Ok((
					format!(
						"{} {version} is notarized, and attached to the release {tag} of \
						 {repository}.",
						self.name
					),
					Vec::new(),
				));
			}

			format!(
				"{} {version} is signed, notarized, and stapled: {dmg} and {zip}.",
				self.name
			)
		};

		let steps = match &settings.github_release {
			Some(repository) => {
				vec![step(
					"macos",
					Who::Person,
					&format!(
						"Decide to release it, then run `leptoskit publish macos --submit`, which \
						 attaches {dmg} and {zip} to the release {tag} of {repository}."
					),
					None,
					Vec::new(),
					"a release on GitHub reaches everyone who downloads from it",
					"the release lists both files",
				)]
			}
			None => {
				vec![step(
					"macos",
					Who::Agent,
					"Put the disk image on the page people download the app from.",
					None,
					vec![
						field("Disk image", dmg),
						field("For updaters and scripts", zip),
					],
					"leptoskit doesn't host downloads; set [publish.macos].github_release to \
					 attach them to a GitHub release",
					"the page offers the new version",
				)]
			}
		};

		Ok((summary, steps))
	}
}

impl Session<'_> {
	fn play(&self) -> Result<(String, Vec<Step>)> {
		self.fits("play")?;
		let screenshots = images::load(self.root, "play")?;
		// Google Play's listing icon: 512 pixels, from app.icon.
		let icon = match &self.config.app.icon {
			Some(path) => Some(
				crate::icons::Icon::load(&self.root.join(path))
					.with_context(|| format!("app.icon {}", path.display()))?,
			),
			None => None,
		};

		let settings = self.config.publish.play.clone().unwrap_or_default();
		let track = settings.track.as_str();
		let package = &self.config.native.package_id;
		let android = crate::native::host_dir(self.root, crate::native::Target::Android);
		let script = android.join("app/build.gradle.kts");

		let text = std::fs::read_to_string(&script)
			.with_context(|| format!("could not read {}", script.display()))?;
		let problems = play::problems(&text, &script);
		anyhow::ensure!(
			problems.is_empty(),
			"Google Play can't take this app's bundle yet:\n- {}",
			problems.join("\n- ")
		);
		let notes = self.store.release_notes.as_deref();

		if let Some(notes) = notes {
			anyhow::ensure!(
				notes.chars().count() <= play::NOTES_LIMIT,
				"store/en-US/release_notes.md has {} characters; Google Play takes at most {}",
				notes.chars().count(),
				play::NOTES_LIMIT
			);
		}

		let version = self.config.app.version.to_string();
		let aab = play::bundle_path(&android);
		let mut run = PlayRun {
			package,
			track,
			aab: &self.relative(&aab),
			exists: true,
			rollout: play::Rollout::Draft,
			submitted: self.submit,
			store: self.store,
			root: self.root,
			screenshots: &screenshots,
			icon: icon.is_some(),
		};
		let summary = if self.args.dry_run {
			let code = match self.args.build_number {
				BuildNumber::Auto => "one more than the highest on Google Play".to_owned(),
				BuildNumber::Number(number) => number.to_string(),
			};

			format!(
				"{} {version} is checked; an upload builds an App Bundle signed with your upload \
				 key, numbered {code}, and puts it on the {track} track as a draft.{} Nothing was \
				 built or uploaded.",
				self.name,
				checked_images(&screenshots)
			)
		} else {
			self.upload_play(
				&mut run,
				&android,
				&aab,
				&version,
				settings.rollout,
				icon.as_ref(),
			)?
		};

		Ok((summary, play_steps(&run)))
	}

	/// Check the current version in a disposable edit before building. The
	/// second edit commits the bundle, listing and rollout together.
	fn upload_play(
		&self,
		run: &mut PlayRun<'_>,
		android: &Path,
		aab: &Path,
		version: &str,
		fraction: Option<f64>,
		icon: Option<&crate::icons::Icon>,
	) -> Result<String> {
		let package = run.package;
		let track = run.track;
		let account = self.credentials.require(play::CREDENTIAL, play::HOW)?;
		let signing = play::Signing {
			keystore: self
				.credentials
				.require(play::KEYSTORE, play::KEYSTORE_HOW)?,
			keystore_password: self
				.credentials
				.require(play::KEYSTORE_PASSWORD, play::KEYSTORE_HOW)?,
			key_alias: self
				.credentials
				.require(play::KEY_ALIAS, play::KEYSTORE_HOW)?,
			key_password: self
				.credentials
				.require(play::KEY_PASSWORD, play::KEYSTORE_HOW)?,
		};
		let client = play::Play::connect(
			self.http,
			&api("LEPTOSKIT_PUBLISH_PLAY_API", play::API),
			&api("LEPTOSKIT_PUBLISH_GOOGLE_OAUTH", google::OAUTH),
			&account,
			package,
		)?;

		let highest = if let Some(edit) = client.edit()? {
			let highest = edit.highest_version_code();
			edit.discard();

			highest?
		} else {
			run.exists = false;
			None
		};

		let code = match self.args.build_number {
			BuildNumber::Auto => highest.map_or(1, |highest| highest + 1),
			BuildNumber::Number(number) => number,
		};

		crate::native::run(crate::native::NativeCommand::Prepare {
			target: crate::native::Target::Android,
			release: true,
		})?;

		if aab.exists() {
			std::fs::remove_file(aab)?;
		}

		self.runner.run(&play::bundle(android, code, &signing))?;

		let Some(edit) = client.edit()?.filter(|_| run.exists) else {
			run.exists = false;

			return Ok(format!(
				"{} {version} (versionCode {code}) is built; Google Play has no app \
				 {package} yet, so its first bundle is uploaded by hand.",
				self.name
			));
		};

		let script = android.join("app/build.gradle.kts");
		let uploaded = edit.upload(
			std::fs::read(aab).with_context(|| format!("Gradle wrote no {}", aab.display()))?,
		)?;
		anyhow::ensure!(
			uploaded == code,
			"Google Play read versionCode {uploaded} from the bundle, not {code}; \
			 check versionCode in {}",
			script.display()
		);

		run.rollout = match (run.submitted, track, fraction) {
			(false, _, _) => play::Rollout::Draft,
			(true, "production", Some(fraction)) => play::Rollout::Staged(fraction),
			(true, _, _) => play::Rollout::Everyone,
		};

		self.play_listing(&edit, run.screenshots, icon)?;
		let notes = run.store.release_notes.as_deref();
		edit.release(track, &play::release(version, code, run.rollout, notes))?;
		edit.commit()?;
		Ok(play_summary(&self.name, version, code, track, run.rollout)
			+ &uploaded_images(run.screenshots))
	}
}

impl Session<'_> {
	/// The Solana dApp Store: checks, the signed APK, and — with `--submit` —
	/// Solana Mobile's official tool, whose one invocation submits the
	/// release for review. The tool has no draft stage, so without
	/// `--submit` nothing is sent.
	fn solana(&self) -> Result<(String, Vec<Step>)> {
		let settings = self.config.publish.solana.clone().unwrap_or_default();
		self.fits("solana")?;
		let screenshots = images::load(self.root, "solana")?;
		solana::check_abis(self.root)?;
		solana::refuse_the_play_keystore(self.root, self.credentials)?;
		// The tool submits every release with "What's New" text, shown to
		// users.
		let notes = self.store.release_notes.clone().context(
			"the Solana dApp Store takes \"What's New\" text with every release; write it in \
			 store/en-US/release_notes.md",
		)?;
		let rpc = solana_rpc(&settings, std::env::var(solana::RPC_OVERRIDE).ok());

		if self.args.dry_run {
			// The keypair is parsed when its credential is set, so a typo
			// fails before anything builds.
			if let Some(credential) = self.credentials.get(solana::KEYPAIR) {
				solana::KeypairFile::resolve(self.root, &credential)?;
			}

			let code = self.args.build_number.apk_description();
			let address = self
				.credentials
				.get(solana::KEYPAIR)
				.map(|credential| solana::KeypairFile::resolve(self.root, &credential))
				.transpose()?
				.map(|keypair| keypair.address());

			return Ok((
				format!(
					"{} {} is checked; an upload builds the release APK signed with your dApp \
					 Store key (versionCode {code}) and submits it for review with the dapp-store \
					 tool.{} Nothing was built or sent.",
					self.name,
					self.version,
					checked_images(&screenshots)
				),
				solana_steps(&SolanaRun {
					package: &self.config.native.package_id,
					address: address.as_deref(),
					apk: ".leptoskit/publish/solana/app-release.apk",
					submitted: false,
					store: self.store,
					screenshots: &screenshots,
				}),
			));
		}

		// A real run: every credential is required here, so a missing one is
		// named before anything builds.
		let api_key = self
			.credentials
			.require(solana::API_KEY, solana::API_KEY_HOW)?;
		let credential = self
			.credentials
			.require(solana::KEYPAIR, solana::KEYPAIR_HOW)?;
		let keypair = solana::KeypairFile::resolve(self.root, &credential)?;
		let keystore = crate::native::signing::AndroidSigning::resolve(
			self.root,
			&|name| {
				self.credentials
					.get(name)
					.map(|secret| secret.expose().to_owned())
			},
			&solana::KEYSTORE_VARS,
		)?;
		let signing = solana::Signing {
			keystore: Secret::new(keystore.path().display().to_string()),
			keystore_password: self
				.credentials
				.require(solana::KEYSTORE_PASSWORD, solana::KEYSTORE_HOW)?,
			key_alias: self
				.credentials
				.require(solana::KEY_ALIAS, solana::KEYSTORE_HOW)?,
			key_password: self
				.credentials
				.require(solana::KEY_PASSWORD, solana::KEYSTORE_HOW)?,
		};

		// Minting the release NFT costs about 0.015 SOL of rent and fees,
		// and the tool refuses to start without it, so the wallet is funded
		// before the build. An RPC outage only warns: the tool reads the
		// balance again itself, and a release must not stop on one.
		let address = keypair.address();
		solana_balance(self.http, &rpc, &address)?;
		let send = SolanaSend {
			root: self.root,
			runner: self.runner,
			submit: self.submit,
			build_number: self.args.build_number.explicit(),
			signing,
			keypair: &keypair,
			api_key,
			cli_version: &settings.cli_version,
			notes: &notes,
			name: &self.name,
			version: &self.version,
		};
		let (summary, apk) = solana_send(&send, || {
			crate::native::run(crate::native::NativeCommand::Prepare {
				target: crate::native::Target::Android,
				release: true,
			})
		})?;

		Ok((
			summary,
			solana_steps(&SolanaRun {
				package: &self.config.native.package_id,
				address: Some(&address),
				apk: &apk,
				submitted: self.submit,
				store: self.store,
				screenshots: &screenshots,
			}),
		))
	}
}

/// What one Solana dApp Store run sends.
struct SolanaSend<'a> {
	root: &'a Path,
	runner: &'a dyn tools::Runner,
	submit: bool,
	/// The `versionCode` Gradle stamps, when `--build-number` named one. The
	/// store takes one more than its own highest, which the portal checks.
	build_number: Option<u64>,
	signing: solana::Signing,
	keypair: &'a solana::KeypairFile,
	api_key: Secret,
	cli_version: &'a str,
	notes: &'a str,
	name: &'a str,
	version: &'a str,
}

/// Builds the signed APK and, with `--submit`, runs the official tool.
/// `prepare` stands in for `native prepare android --release`, which tests
/// replace with a no-op so no guest is compiled.
///
/// # Errors
///
/// When the prepare, the build, or the tool fails.
fn solana_send(
	run: &SolanaSend<'_>,
	prepare: impl FnOnce() -> Result<()>,
) -> Result<(String, String)> {
	let android = crate::native::host_dir(run.root, crate::native::Target::Android);
	let out = run.root.join(OUTPUT).join("solana");
	std::fs::create_dir_all(&out)?;
	prepare()?;
	// The phone build is the only one the store takes; the prepare above
	// writes the ABI list, so an x86-only configuration is named now.
	solana::check_abis(run.root)?;
	crate::native::signing::clear_android_outputs(&android)?;
	run.runner
		.run(&solana::apk(&android, &run.signing, run.build_number))?;
	let built = crate::native::signing::signed_apk(&android)?;
	let copied = out.join("app-release.apk");
	std::fs::copy(&built, &copied)
		.with_context(|| format!("could not copy {} to {}", built.display(), copied.display()))?;

	if !run.submit {
		return Ok((
			format!(
				"{} {} is built as a signed APK at {}; nothing was sent. Run `leptoskit publish \
				 solana --submit` to submit it for review.",
				run.name,
				run.version,
				copied.strip_prefix(run.root).unwrap_or(&copied).display()
			),
			".leptoskit/publish/solana/app-release.apk".to_owned(),
		));
	}

	// The tool's output is captured and dropped, not echoed: it runs with
	// the portal API key in its environment, and its own printing never
	// reaches the terminal. Its failure names the command to check.
	let _ = run.runner.output(&solana::submit(
		&copied,
		run.keypair,
		run.notes,
		run.api_key.clone(),
		run.cli_version,
	))?;
	Ok((
		format!(
			"{} {} is submitted to the Solana dApp Store and is in review; updates are reviewed \
			 in 1 to 2 business days.",
			run.name, run.version
		),
		".leptoskit/publish/solana/app-release.apk".to_owned(),
	))
}

/// The RPC address the wallet's balance is read from: the environment's
/// override, the configuration's, or the public mainnet RPC.
fn solana_rpc(
	settings: &leptoskit_config::publish::SolanaStore,
	override_from: Option<String>,
) -> String {
	override_from
		.filter(|url| !url.trim().is_empty())
		.unwrap_or_else(|| {
			settings
				.rpc_url
				.clone()
				.unwrap_or_else(|| solana::DEFAULT_RPC_URL.to_owned())
		})
}

/// The wallet's balance, checked against what minting the release NFT
/// costs. An RPC outage is a warning, as the official tool's own preflight
/// is, not a failure.
///
/// # Errors
///
/// When the balance is under the tool's minimum.
fn solana_balance(http: &http::Http, rpc: &str, address: &str) -> Result<()> {
	match solana::balance(http, rpc, address) {
		Ok(lamports) => {
			anyhow::ensure!(
				lamports >= solana::MIN_BALANCE_LAMPORTS,
				"{address} holds {lamports} lamports; the release NFT's mint needs about 0.016 \
				 SOL ({min} lamports), and the dapp-store tool refuses to start without it. Fund \
				 {address} first",
				min = solana::MIN_BALANCE_LAMPORTS
			);
		}
		Err(error) => {
			eprintln!(
				"warning: could not read {address}'s balance from {rpc}: {error:#}; the \
				 dapp-store tool checks it again before it submits"
			);
		}
	}

	Ok(())
}

/// What one Solana dApp Store run did, for its steps.
struct SolanaRun<'a> {
	/// The Android package name the portal matches the app by.
	package: &'a str,
	/// The publishing wallet's address, when its keypair is set.
	address: Option<&'a str>,
	/// The built APK's path in the project.
	apk: &'a str,
	submitted: bool,
	store: &'a Store,
	/// The images in `store/screenshots/`, which the portal's listing takes.
	screenshots: &'a [images::Set],
}

/// What the Solana dApp Store can't do: its onboarding, its listing, and
/// the release decision are portal and wallet steps.
fn solana_steps(run: &SolanaRun<'_>) -> Vec<Step> {
	let portal = "https://publish.solanamobile.com".to_owned();
	let address = run
		.address
		.unwrap_or("(set LEPTOSKIT_PUBLISH_SOLANA_KEYPAIR to a funded Solana keypair)");
	let has = |folder: &str| {
		run.screenshots
			.iter()
			.any(|set| set.target.folder == folder)
	};
	let mut steps = Vec::new();

	if run.submitted {
		// In review; what is left is what happens after a rejection.
		steps.push(step(
			"solana",
			Who::Agent,
			"If the review rejects the release, fix the cause its email names — most often a \
			 publisher site that doesn't load, or Terms of Use and privacy policy addresses that \
			 are broken or not public — and run `leptoskit publish solana --submit` again.",
			Some(portal),
			vec![
				field("Website", homepage(run.store)),
				field("Terms of Use", "(a public HTTPS page the portal checks)"),
				field("Privacy policy", privacy_policy(run.store)),
			],
			"the rejection email names the cause, and only a new submission clears it",
			"the release shows as published in the portal",
		));

		return steps;
	}

	steps.extend([
		step(
			"solana",
			Who::Person,
			"Create the Publisher Portal account and the publisher profile, and pass KYC \
			 (individual) or KYB (company).",
			Some(portal.clone()),
			Vec::new(),
			"identity verification has no API, and needs the account holder",
			"the portal lets you add a dApp",
		),
		step(
			"solana",
			Who::Person,
			"Connect the publisher wallet in the portal: a new Solana wallet dedicated to \
			 publishing, which every future submission of this app must sign with.",
			Some(portal.clone()),
			vec![field("Wallet address", address)],
			"wallet custody is the account holder's, and losing the wallet blocks every future \
			 submission",
			"the portal shows the wallet connected",
		),
		step(
			"solana",
			Who::Agent,
			"Create the app in the portal: the app details form and its listing images.",
			Some(portal.clone()),
			vec![
				field("Package name", run.package),
				field(
					"Name",
					run.store.listing.name.clone().unwrap_or_else(|| {
						"(add name to store/listing.toml, 25 characters at most)".to_owned()
					}),
				),
				field(
					"Short description",
					run.store.summary.clone().unwrap_or_else(|| {
						"(write it in store/en-US/summary.md, 50 characters at most)".to_owned()
					}),
				),
				field("Website", homepage(run.store)),
				field(
					"Support email",
					run.store.listing.support.clone().unwrap_or_default(),
				),
				field("Terms of Use", "(a public HTTPS page the portal checks)"),
				field("Privacy policy", privacy_policy(run.store)),
				field(
					"Icon",
					"store/screenshots/solana-icon/*.png (512×512, no transparency)",
				),
				field("Banner", "store/screenshots/solana-banner/*.png (1200×600)"),
				field(
					"Previews",
					"store/screenshots/solana-previews/*.png (4 to 8, all one size)",
				),
			],
			"the first app and its listing are created in the portal; the official tool only \
			 updates an app that already exists there, matched by the package name",
			"the app exists with its App NFT minted",
		),
		step(
			"solana",
			Who::Person,
			"Approve the App NFT mint transaction in the connected wallet, and every signing \
			 request the portal raises after it.",
			Some(portal.clone()),
			Vec::new(),
			"the mint is a Solana transaction only the wallet's holder can sign",
			"the portal shows the app's App NFT minted",
		),
		step(
			"solana",
			Who::Person,
			"Create the portal API key, and set it as LEPTOSKIT_PUBLISH_SOLANA_API_KEY.",
			Some("https://publish.solanamobile.com/dashboard/settings/api-keys".to_owned()),
			Vec::new(),
			"an API key is created by the signed-in account holder",
			"`leptoskit publish credentials` lists it as set",
		),
		step(
			"solana",
			Who::Person,
			"Fund the publishing wallet with about 0.02 SOL; the dapp-store tool refuses to start \
			 below 0.016 SOL, which minting the release NFT costs.",
			None,
			vec![field("Wallet address", address)],
			"only the wallet's holder can move its SOL",
			"`leptoskit publish solana` gets past the balance check",
		),
	]);
	let listing = missing(&[
		(
			"Name",
			run.store.listing.name.is_some(),
			"add name to store/listing.toml, 25 characters at most",
		),
		(
			"Short description",
			run.store.summary.is_some(),
			"write it in store/en-US/summary.md, 50 characters at most",
		),
		(
			"Icon",
			has("solana-icon"),
			"put one 512×512 image in store/screenshots/solana-icon/",
		),
		(
			"Banner",
			has("solana-banner"),
			"put one 1200×600 image in store/screenshots/solana-banner/",
		),
		(
			"Previews",
			has("solana-previews"),
			"put four to eight images of one size in store/screenshots/solana-previews/",
		),
	]);

	if !listing.is_empty() {
		steps.push(step(
			"solana",
			Who::Agent,
			"Add what the app's listing is missing to the project, and upload again.",
			Some(portal.clone()),
			listing,
			"the portal's listing form and its images have no API, and the official tool takes \
			 none of them",
			"the portal's listing shows them",
		));
	}

	steps.push(step(
		"solana",
		Who::Person,
		"Decide to release it, then run `leptoskit publish solana --submit`, which submits the \
		 release for review.",
		None,
		vec![field("Release", run.apk)],
		"submitting mints the release NFT and sends the app to review, which is the account \
		 holder's decision",
		"the portal shows the release in review",
	));
	steps
}

impl Session<'_> {
	fn quest_preview(
		&self,
		settings: &leptoskit_config::publish::QuestStore,
		draft: bool,
	) -> (String, Vec<Step>) {
		let code = self.args.build_number.apk_description();
		let mode = if draft {
			"as a draft"
		} else {
			"to the channel"
		};

		(
			format!(
				"{} {} is checked; an upload builds the signed Quest APK (versionCode {code}) \
				 and uploads it {mode} on `{}` via ovr-platform-util. Nothing was built or \
				 uploaded.",
				self.name, self.version, settings.channel
			),
			quest_steps(&QuestRun {
				app_id: &settings.app_id,
				channel: &settings.channel,
				apk: ".leptoskit/publish/quest/app-release.apk",
				draft,
				submitted: false,
				store: self.store,
			}),
		)
	}

	/// The Meta Horizon Store: checks, the release-signed Quest APK, and
	/// `ovr-platform-util upload-quest-build`. Without `--submit`, the upload
	/// goes up with `--draft` so nothing reaches testers or Production users.
	fn quest(&self) -> Result<(String, Vec<Step>)> {
		let settings = self.config.publish.quest.as_ref().expect("configured");
		self.fits("quest")?;
		quest::check_abis(self.root)?;
		quest::check_optional_paths(self.root, settings)?;

		let android = crate::native::host_dir(self.root, crate::native::Target::Quest);
		let script = android.join("app/build.gradle.kts");
		let text = std::fs::read_to_string(&script)
			.with_context(|| format!("could not read {}", script.display()))?;
		let problems = quest::gradle_problems(&text, &script);
		anyhow::ensure!(
			problems.is_empty(),
			"the Meta Horizon Store can't take this Quest APK yet:\n- {}",
			problems.join("\n- ")
		);

		let draft = !self.submit || settings.draft || settings.age_group.is_none();
		let notes = self.store.release_notes.as_deref();

		if self.args.dry_run {
			return Ok(self.quest_preview(settings, draft));
		}

		let auth = quest::Auth::resolve(self.credentials)?;
		let keystore = crate::native::signing::AndroidSigning::resolve(
			self.root,
			&|name| {
				self.credentials
					.get(name)
					.map(|secret| secret.expose().to_owned())
			},
			&crate::native::signing::PLAY_KEYSTORE,
		)?;
		let signing = quest::Signing {
			keystore: Secret::new(keystore.path().display().to_string()),
			keystore_password: self
				.credentials
				.require(quest::KEYSTORE_PASSWORD, quest::KEYSTORE_HOW)?,
			key_alias: self
				.credentials
				.require(quest::KEY_ALIAS, quest::KEYSTORE_HOW)?,
			key_password: self
				.credentials
				.require(quest::KEY_PASSWORD, quest::KEYSTORE_HOW)?,
		};

		let tool = quest::tool_program(std::env::var(quest::TOOL_ENV).ok());
		let obb = settings.obb.as_deref().map(|path| self.root.join(path));
		let assets_dir = settings
			.assets_dir
			.as_deref()
			.map(|path| self.root.join(path));
		let debug_symbols_dir = settings
			.debug_symbols_dir
			.as_deref()
			.map(|path| self.root.join(path));

		let send = QuestSend {
			root: self.root,
			runner: self.runner,
			tool: &tool,
			app_id: &settings.app_id,
			channel: &settings.channel,
			draft,
			age_group: settings.age_group,
			build_number: self.args.build_number.explicit(),
			signing,
			auth: &auth,
			notes,
			obb: obb.as_deref(),
			assets_dir: assets_dir.as_deref(),
			debug_symbols_dir: debug_symbols_dir.as_deref(),
			name: &self.name,
			version: &self.version,
		};
		let (summary, apk) = quest_send(&send, || {
			crate::native::run(crate::native::NativeCommand::Prepare {
				target: crate::native::Target::Quest,
				release: true,
			})
		})?;

		Ok((
			summary,
			quest_steps(&QuestRun {
				app_id: &settings.app_id,
				channel: &settings.channel,
				apk: &apk,
				draft,
				submitted: self.submit,
				store: self.store,
			}),
		))
	}
}

/// What one Meta Horizon Store upload sends.
struct QuestSend<'a> {
	root: &'a Path,
	runner: &'a dyn tools::Runner,
	tool: &'a str,
	app_id: &'a str,
	channel: &'a str,
	draft: bool,
	age_group: Option<leptoskit_config::publish::QuestAgeGroup>,
	build_number: Option<u64>,
	signing: quest::Signing,
	auth: &'a quest::Auth,
	notes: Option<&'a str>,
	obb: Option<&'a Path>,
	assets_dir: Option<&'a Path>,
	debug_symbols_dir: Option<&'a Path>,
	name: &'a str,
	version: &'a str,
}

/// Builds the signed Quest APK and uploads it with `ovr-platform-util`.
/// `prepare` stands in for `native prepare quest --release`, which tests
/// replace with a no-op so no guest is compiled.
fn quest_send(
	run: &QuestSend<'_>,
	prepare: impl FnOnce() -> Result<()>,
) -> Result<(String, String)> {
	let android = crate::native::host_dir(run.root, crate::native::Target::Quest);
	let out = run.root.join(OUTPUT).join("quest");
	std::fs::create_dir_all(&out)?;
	prepare()?;
	quest::check_abis(run.root)?;
	crate::native::signing::clear_android_outputs(&android)?;
	run.runner
		.run(&quest::apk(&android, &run.signing, run.build_number))?;
	let built = crate::native::signing::signed_apk(&android)?;
	let copied = out.join("app-release.apk");
	std::fs::copy(&built, &copied)
		.with_context(|| format!("could not copy {} to {}", built.display(), copied.display()))?;

	let tool = quest::upload(&quest::Upload {
		tool: run.tool,
		app_id: run.app_id,
		auth: run.auth,
		apk: &copied,
		channel: run.channel,
		draft: run.draft,
		age_group: run.age_group,
		notes: run.notes,
		obb: run.obb,
		assets_dir: run.assets_dir,
		debug_symbols_dir: run.debug_symbols_dir,
	});
	run.runner
		.output(&tool)
		.map_err(|error| quest::redact_error(error, run.auth))?;

	let summary = if run.draft {
		format!(
			"{} {} is uploaded to the Meta Horizon Store `{}` channel as a draft ({}).",
			run.name,
			run.version,
			run.channel,
			copied.strip_prefix(run.root).unwrap_or(&copied).display()
		)
	} else {
		format!(
			"{} {} is uploaded to the Meta Horizon Store `{}` channel ({}).",
			run.name,
			run.version,
			run.channel,
			copied.strip_prefix(run.root).unwrap_or(&copied).display()
		)
	};

	Ok((
		summary,
		".leptoskit/publish/quest/app-release.apk".to_owned(),
	))
}

/// What one Meta Horizon Store run did, for its steps.
struct QuestRun<'a> {
	app_id: &'a str,
	channel: &'a str,
	apk: &'a str,
	draft: bool,
	submitted: bool,
	store: &'a Store,
}

/// What `ovr-platform-util` can't do: organization/app creation, store listing,
/// Data Use Checkup, age rating, VRC compliance, and final review submission.
fn quest_steps(run: &QuestRun<'_>) -> Vec<Step> {
	let dashboard = format!(
		"https://developers.meta.com/horizon/manage/organizations/applications/{}/",
		run.app_id
	);
	let mut steps = vec![
		step(
			"quest",
			Who::Agent,
			"Fill in the Meta Horizon Store listing, art assets, and release notes in the \
			 Developer Dashboard.",
			Some(dashboard.clone()),
			vec![
				field("App ID", run.app_id),
				field("Channel", run.channel),
				field("APK", run.apk),
				field(
					"Description",
					run.store
						.description
						.clone()
						.unwrap_or_else(|| "(write it in store/en-US/description.md)".to_owned()),
				),
				field("Privacy policy", privacy_policy(run.store)),
				field("Website", homepage(run.store)),
			],
			"ovr-platform-util uploads binaries to release channels but does not edit store \
			 listings or art assets",
			"the Developer Dashboard shows the store listing as complete",
		),
		step(
			"quest",
			Who::Person,
			"Complete the Data Use Checkup, content/age rating, and VRC compliance declarations \
			 in the Developer Dashboard.",
			Some(dashboard.clone()),
			Vec::new(),
			"they are legal and policy declarations for the organization's account holder",
			"Data Use Checkup and content rating show as approved",
		),
	];

	if run.draft && !run.submitted {
		steps.push(step(
			"quest",
			Who::Person,
			&format!(
				"Inspect the draft build on `{}`, then run `leptoskit publish quest --submit` (or \
				 publish the draft in the Developer Dashboard) when ready.",
				run.channel
			),
			Some(dashboard.clone()),
			Vec::new(),
			"without --submit (or age_group), builds stay in draft so nothing reaches testers or \
			 Production users",
			"the build is active on the target release channel",
		));
	}

	steps.push(step(
		"quest",
		Who::Person,
		"Submit the Production (`store`) channel build for Meta Horizon Store Technical (VRC) and \
		 Content review in the Developer Dashboard.",
		Some(dashboard),
		Vec::new(),
		"Meta has no CLI or API endpoint to submit a Quest build for store review",
		"the Developer Dashboard shows the submission in review",
	));

	steps
}

impl Session<'_> {
	/// Sets the `en-US` listing inside `edit`: its text, images, and icon.
	fn play_listing(
		&self,
		edit: &play::Edit<'_, '_>,
		screenshots: &[images::Set],
		icon: Option<&crate::icons::Icon>,
	) -> Result<()> {
		if let (Some(short), Some(full)) = (&self.store.summary, &self.store.description) {
			let title = self.store.listing.name.as_deref().unwrap_or(&self.name);
			edit.listing("en-US", title, short, full)?;
		}

		for set in screenshots {
			edit.replace_images("en-US", set.target.kind, &set.images)?;
		}

		if let Some(icon) = icon {
			edit.replace_images(
				"en-US",
				"icon",
				&[images::Image {
					name: "icon-512.png".to_owned(),
					bytes: icon.png(512)?,
					width: 512,
					height: 512,
					content_type: "image/png",
				}],
			)?;
		}

		Ok(())
	}
}

/// Where an upload to Google Play stands.
fn play_summary(
	name: &str,
	version: &str,
	code: u64,
	track: &str,
	rollout: play::Rollout,
) -> String {
	match rollout {
		play::Rollout::Draft => {
			format!(
				"{name} {version} (versionCode {code}) is on the {track} track as a draft release."
			)
		}
		play::Rollout::Everyone => {
			format!("{name} {version} (versionCode {code}) is released on the {track} track.")
		}
		play::Rollout::Staged(fraction) => {
			format!(
				"{name} {version} (versionCode {code}) is rolling out to {}% of the {track} \
				 track's users.",
				fraction * 100.0
			)
		}
	}
}

/// What one Google Play run did, for its steps.
struct PlayRun<'a> {
	package: &'a str,
	track: &'a str,
	aab: &'a str,
	exists: bool,
	rollout: play::Rollout,
	submitted: bool,
	store: &'a Store,
	root: &'a Path,
	/// The images in `store/screenshots/`, which each upload sends.
	screenshots: &'a [images::Set],
	/// Whether app.icon makes the listing's icon.
	icon: bool,
}

/// What Google Play's API can't do.
fn play_steps(run: &PlayRun<'_>) -> Vec<Step> {
	let console = "https://play.google.com/console".to_owned();
	let mut steps = Vec::new();

	if !run.exists {
		steps.push(step(
			"play",
			Who::Agent,
			&format!(
				"Create the app {} in Play Console, and upload its first App Bundle to the {} \
				 track.",
				run.package, run.track
			),
			Some(console.clone()),
			vec![field("App Bundle", run.aab)],
			"Google Play's API publishes to an app only after Play Console has its first bundle",
			"`leptoskit publish play` uploads instead",
		));
	}

	if run.submitted {
		if let play::Rollout::Staged(fraction) = run.rollout {
			steps.push(step(
				"play",
				Who::Person,
				&format!(
					"Watch the first {}% of users, then raise the rollout in Play Console, or \
					 halt it.",
					fraction * 100.0
				),
				Some(console),
				Vec::new(),
				"how far to roll out is the account holder's decision",
				"the release reaches 100%",
			));
		}

		return steps;
	}

	let has = |folder: &str| {
		run.screenshots
			.iter()
			.any(|set| set.target.folder == folder)
	};
	let listing = missing(&[
		(
			"Icon",
			run.icon,
			"set app.icon in leptoskit.toml; each upload sends it at 512×512",
		),
		(
			"Feature graphic",
			has("play-feature-graphic"),
			"put one 1024×500 image in store/screenshots/play-feature-graphic/",
		),
		(
			"Phone screenshots",
			has("android-phone"),
			&format!(
				"{}; Google Play asks for at least two",
				capture(run.root, &["android-phone"], "the android-phone size")
			),
		),
		(
			"Short description",
			run.store.summary.is_some(),
			"write it in store/en-US/summary.md, 80 characters at most",
		),
		(
			"Full description",
			run.store.description.is_some(),
			"write it in store/en-US/description.md",
		),
	]);

	if !listing.is_empty() {
		steps.push(step(
			"play",
			Who::Agent,
			"Add what the main store listing is missing to the project, and upload again.",
			Some(console.clone()),
			listing,
			"leptoskit uploads the listing's text, icon, and images from store/ with each upload, \
			 and these aren't there yet",
			"Play Console's dashboard no longer lists the store listing as a task",
		));
	}

	steps.extend([
		step(
			"play",
			Who::Agent,
			"Set the privacy policy, under App content.",
			Some(console.clone()),
			vec![field("Privacy policy", privacy_policy(run.store))],
			"the Play Developer API has no App content endpoint",
			"App content shows the privacy policy as done",
		),
		step(
			"play",
			Who::Person,
			"Answer App content's declarations: data safety, the content rating questionnaire, \
			 the target audience, and ads.",
			Some(console),
			Vec::new(),
			"they are legal declarations about the app, which only the account holder can make",
			"App content shows no task left",
		),
		step(
			"play",
			Who::Person,
			&format!(
				"Decide to release it, then run `leptoskit publish play --submit`, which releases \
				 the {} track (a staged rollout on production when `rollout` is set).",
				run.track
			),
			None,
			Vec::new(),
			"releasing reaches the track's users, which is the account holder's decision",
			"the track's release shows as available or in progress",
		),
	]);
	steps
}

impl Session<'_> {
	/// Fails when `store/` has text too long for `store`, before anything is
	/// built.
	fn fits(&self, store: &str) -> Result<()> {
		let problems = self.store.too_long(store, &self.name);
		anyhow::ensure!(problems.is_empty(), "{}", problems.join("; "));
		Ok(())
	}
}

/// The version's text App Store Connect takes from `store/`.
fn app_store_text(store: &Store) -> serde_json::Map<String, serde_json::Value> {
	let mut text = serde_json::Map::new();
	for (field, value) in [
		("description", store.description.clone()),
		("keywords", store.keywords()),
		("promotionalText", store.summary.clone()),
		("supportUrl", store.listing.support.clone()),
		("marketingUrl", store.listing.homepage.clone()),
	] {
		if let Some(value) = value {
			text.insert(field.to_owned(), serde_json::Value::String(value));
		}
	}
	text
}

/// Fields for the text `store/` is missing, so a step says what to write.
fn missing(fields: &[(&str, bool, &str)]) -> Vec<Field> {
	fields
		.iter()
		.filter(|(_, present, _)| !present)
		.map(|(label, _, hint)| field(label, format!("({hint})")))
		.collect()
}

/// Whether the app's `Info.plist` answers export compliance for every build
/// with `ITSAppUsesNonExemptEncryption`.
fn encryption_answered(plist: &Path) -> bool {
	plist::Value::from_file(plist).is_ok_and(|plist| {
		plist
			.as_dictionary()
			.is_some_and(|plist| plist.contains_key("ITSAppUsesNonExemptEncryption"))
	})
}

/// What one App Store run did, for its steps.
struct AppStoreRun<'a> {
	app: &'a str,
	version: &'a str,
	/// The build uploaded, when one was.
	build: Option<u64>,
	root: &'a Path,
	/// The app-owned `Info.plist`.
	info_plist: &'a Path,
	encryption_answered: bool,
	/// Why TestFlight's beta review refused the build, when it did.
	beta_review: Option<&'a str>,
	submitted: bool,
	store: &'a Store,
	/// The screenshots in `store/screenshots/`, which each upload sends.
	screenshots: &'a [images::Set],
}

/// What version's App Store page is missing from `store/`: the screenshots
/// and text each upload sends.
fn app_store_page(run: &AppStoreRun<'_>) -> Vec<Field> {
	let has = |prefix: &str| {
		run.screenshots
			.iter()
			.any(|set| set.target.folder.starts_with(prefix))
	};
	missing(&[
		(
			"iPhone screenshots",
			has("iphone-"),
			&capture(
				run.root,
				&["iphone-"],
				"the iphone-6.3 size, which App Store Connect asks for,",
			),
		),
		(
			"iPad screenshots",
			has("ipad-"),
			&format!(
				"the app runs on iPad: {}",
				capture(run.root, &["ipad-"], "the ipad-13 size")
			),
		),
		(
			"Description",
			run.store.description.is_some(),
			"write it in store/en-US/description.md",
		),
		(
			"Keywords",
			run.store.keywords().is_some(),
			"add keywords to store/listing.toml",
		),
		(
			"Support URL",
			run.store.listing.support.is_some(),
			"add support to store/listing.toml",
		),
	])
}

/// What App Store Connect's API can't do.
fn app_store_steps(run: &AppStoreRun<'_>) -> Vec<Step> {
	let app = format!("https://appstoreconnect.apple.com/apps/{}", run.app);
	let build = run
		.build
		.map_or_else(|| "each build".to_owned(), |build| format!("build {build}"));
	let info_plist = run
		.info_plist
		.strip_prefix(run.root)
		.unwrap_or(run.info_plist)
		.display()
		.to_string();
	let mut steps = Vec::new();

	if let Some(problem) = run.beta_review {
		steps.push(step(
			"app_store",
			Who::Agent,
			&format!("Submit {build} for TestFlight's beta review, so external testers get it."),
			Some(format!("{app}/testflight/ios")),
			vec![field("App Store Connect said", problem)],
			"App Store Connect refused it through the API, usually until export compliance is \
			 answered",
			"the build shows as waiting for beta review",
		));
	}

	if !run.encryption_answered {
		steps.push(step(
			"app_store",
			Who::Person,
			&format!("Answer the export compliance question for {build} in TestFlight."),
			Some(format!("{app}/testflight/ios")),
			vec![field(
				"To answer it once",
				format!(
					"set ITSAppUsesNonExemptEncryption in {info_plist}, and every later build \
					 carries the answer"
				),
			)],
			"it is a legal declaration about the app's encryption",
			"the build no longer shows Missing Compliance",
		));
	}

	if run.submitted {
		// App Review takes a version only once everything below is done.
		return steps;
	}

	let listing = &run.store.listing;
	let page = app_store_page(run);

	if !page.is_empty() {
		steps.push(step(
			"app_store",
			Who::Agent,
			&format!(
				"Add what version {}'s App Store page is missing to store/, and upload again.",
				run.version
			),
			Some(format!("{app}/distribution/ios/version/inflight")),
			page,
			"leptoskit uploads the version's text and screenshots from store/ with each upload, \
			 and these aren't there yet",
			"`leptoskit publish app_store --submit` succeeds; App Review refuses a page without \
			 screenshots",
		));
	}

	steps.extend([
		step(
			"app_store",
			Who::Agent,
			"Choose the category, in App Information.",
			Some(format!("{app}/distribution/info")),
			std::iter::once(field(
				"Category",
				listing.category.clone().unwrap_or_else(|| {
					"(choose one, and add category to store/listing.toml)".to_owned()
				}),
			))
			.chain(missing(&[(
				"Privacy Policy URL",
				listing.privacy_policy.is_some(),
				"add privacy_policy to store/listing.toml",
			)]))
			.collect(),
			"the category is chosen from App Store Connect's list; leptoskit uploads the privacy \
			 policy's address",
			"a submit succeeds",
		),
		step(
			"app_store",
			Who::Person,
			"Answer the App Privacy questions: which data the app collects, and what for.",
			Some(format!("{app}/distribution/privacy")),
			Vec::new(),
			"they are a legal declaration about the app's data, which the API can't make",
			"a submit succeeds",
		),
		step(
			"app_store",
			Who::Person,
			"Answer the age rating questions, in App Information.",
			Some(format!("{app}/distribution/info")),
			Vec::new(),
			"a content rating's answers are the account holder's declaration",
			"a submit succeeds",
		),
		step(
			"app_store",
			Who::Person,
			"Give App Review a contact, and a demo account if the app needs signing in, on the \
			 version's page.",
			Some(format!("{app}/distribution/ios/version/inflight")),
			Vec::new(),
			"the contact details and the account are the account holder's own",
			"a submit succeeds",
		),
		step(
			"app_store",
			Who::Person,
			"Decide to release it, then run `leptoskit publish app_store --submit`.",
			None,
			Vec::new(),
			"submitting sends it to App Review and then to users",
			"App Store Connect shows the version waiting for review",
		),
	]);
	steps
}

impl Session<'_> {
	/// One store's upload, and the steps left in it.
	fn publish(&self, store: &str) -> Result<(String, Vec<Step>)> {
		let (summary, mut steps) = match store {
			"chrome" => self.chrome()?,
			"edge" => self.edge()?,
			"firefox" => self.firefox()?,
			"app_store" => self.app_store()?,
			"macos" => self.macos()?,
			"play" => self.play()?,
			"solana" => self.solana()?,
			"quest" => self.quest()?,
			other => anyhow::bail!("`{other}` isn't a store leptoskit publish publishes to"),
		};

		if let Some(step) = icon_step(self.root, self.config, store) {
			steps.insert(0, step);
		}

		Ok((summary, steps))
	}
}

/// A step to give the app an icon, when `store` needs one it doesn't have.
fn icon_step(root: &Path, config: &LeptoskitConfig, store: &str) -> Option<Step> {
	let extension = EXTENSION_STORES.contains(&store);
	let has_icon =
		config.app.icon.is_some() || (extension && root.join("assets/icon-128.png").is_file());

	if has_icon {
		return None;
	}

	Some(step(
		store,
		Who::Agent,
		"Give the app an icon: set app.icon in leptoskit.toml to a square PNG or SVG, 1024×1024 \
		 or larger, and run this again.",
		None,
		vec![field(
			"What it makes",
			"the iOS app icon, Android's launcher icons, the macOS .icns, and the extension's 16 \
			 to 128 pixel icons",
		)],
		"stores refuse an app without its icon sizes, and leptoskit makes them all from one image",
		"app.icon is set",
	))
}

/// `leptoskit publish workflow`: the release workflow `leptoskit new`
/// writes, for a project made before it did.
fn write_workflow(root: &Path, config: &LeptoskitConfig) -> Result<()> {
	let path = root.join(crate::new_project::RELEASE_WORKFLOW);
	anyhow::ensure!(
		!path.exists(),
		"{} exists; remove it first to write this version's",
		path.display()
	);
	std::fs::create_dir_all(path.parent().expect("in a folder"))?;
	std::fs::write(&path, crate::new_project::release_workflow())?;
	println!(
		"wrote {}: it publishes to the stores in [publish] when you push a tag like v{}. Add the \
		 credentials `leptoskit publish credentials` lists as repository secrets.",
		crate::new_project::RELEASE_WORKFLOW,
		config.app.version
	);
	Ok(())
}

/// Asks before submitting, in a terminal; `--yes` and CI skip the question.
fn confirm(args: &PublishArgs, name: &str, version: &str, stores: &[&str]) -> Result<bool> {
	if args.yes || std::env::var_os("CI").is_some() || !std::io::stdin().is_terminal() {
		return Ok(true);
	}

	eprint!(
		"Submit {name} {version} to {} for review? Reviewed versions reach users. [y/N] ",
		stores.join(", ")
	);
	let mut answer = String::new();
	std::io::stdin().read_line(&mut answer)?;
	anyhow::ensure!(
		matches!(answer.trim(), "y" | "Y" | "yes"),
		"nothing was submitted"
	);
	Ok(true)
}

fn list_credentials(stores: &[&str], credentials: &Credentials) -> String {
	use std::fmt::Write as _;

	let mut out = format!("Credentials for {}:\n\n", stores.join(", "));

	for needed in NEEDED
		.iter()
		.filter(|needed| stores.contains(&needed.store))
	{
		let state = if credentials.get(needed.name).is_some()
			|| alternative(needed.name).is_some_and(|other| credentials.get(other).is_some())
		{
			"set"
		} else {
			"missing"
		};

		let _ = writeln!(out, "  {:<10} {:<42} {state}", needed.store, needed.name);

		if state == "missing" {
			let _ = writeln!(out, "             To make it: {}.", needed.how);
		}
	}

	out.push_str(
		"\nSet each as an environment variable, or put them in a TOML file outside the project \
		 and pass --credentials <file>. Values are never printed.\n",
	);
	out
}

fn step(
	store: &str,
	by: Who,
	what: &str,
	url: Option<String>,
	enter: Vec<Field>,
	why: &str,
	done_when: &str,
) -> Step {
	Step {
		store: store.to_owned(),
		by,
		what: what.to_owned(),
		url,
		enter,
		why: why.to_owned(),
		done_when: done_when.to_owned(),
	}
}

fn field(label: &str, value: impl Into<String>) -> Field {
	Field {
		label: label.to_owned(),
		value: value.into(),
	}
}

fn description(config: &LeptoskitConfig, store: &Store) -> String {
	store
		.description
		.clone()
		.or_else(|| {
			config
				.extension
				.as_ref()
				.and_then(|extension| extension.description.clone())
		})
		.unwrap_or_else(|| "(write it in store/en-US/description.md)".to_owned())
}

fn privacy_policy(store: &Store) -> String {
	store
		.listing
		.privacy_policy
		.clone()
		.unwrap_or_else(|| "(add privacy_policy to store/listing.toml)".to_owned())
}

/// The app's website, as the Solana dApp Store's portal form takes it.
fn homepage(store: &Store) -> String {
	store
		.listing
		.homepage
		.clone()
		.unwrap_or_else(|| "(add homepage to store/listing.toml)".to_owned())
}

/// The browser stores' screenshots, which are uploaded by hand: the folder
/// and how many it holds, or how to make them.
fn browser_screenshots(root: &Path) -> Field {
	match images::count(root, "chrome-1280x800") {
		0 => field(
			"Screenshots",
			format!(
				"({})",
				capture(root, &["chrome-1280x800"], "the chrome-1280x800 size")
			),
		),
		count => field(
			"Screenshots",
			format!(
				"upload store/screenshots/chrome-1280x800/*.png ({count} {}, made by \
					 `leptoskit publish screenshots`)",
				if count == 1 { "file" } else { "files" }
			),
		),
	}
}

/// What the Chrome Web Store's API can't set.
fn chrome_steps(
	root: &Path,
	config: &LeptoskitConfig,
	store: &Store,
	manifest: &serde_json::Value,
	submitted: bool,
) -> Vec<Step> {
	let settings = config.publish.chrome.as_ref().expect("configured");
	let item = format!(
		"https://chrome.google.com/webstore/devconsole/{}/{}",
		settings.publisher_id, settings.item_id
	);
	let mut justifications = vec![field(
		"Single purpose",
		config
			.extension
			.as_ref()
			.and_then(|extension| extension.description.clone())
			.unwrap_or_else(|| "(one sentence: what the extension is for)".to_owned()),
	)];

	for permission in manifest["permissions"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(|value| value.as_str())
	{
		justifications.push(field(permission, store.justification(permission)));
	}

	if manifest.get("host_permissions").is_some()
		|| manifest.get("optional_host_permissions").is_some()
	{
		justifications.push(field(
			"Host permission",
			store.justification("host_permissions"),
		));
	}
	let mut steps = vec![
		step(
			"chrome",
			Who::Agent,
			"Fill in the store listing: the description, category, and language, a 128×128 icon, \
			 and at least one 1280×800 screenshot.",
			Some(format!("{item}/edit")),
			vec![
				field("Description", description(config, store)),
				field(
					"Category",
					store.listing.category.clone().unwrap_or_else(|| {
						"(choose one, and add category to store/listing.toml)".to_owned()
					}),
				),
				field(
					"Homepage",
					store.listing.homepage.clone().unwrap_or_default(),
				),
				field("Support", store.listing.support.clone().unwrap_or_default()),
				browser_screenshots(root),
			],
			"the Chrome Web Store API uploads packages but can't edit the listing or its images",
			"a submit succeeds; the store refuses one while the listing is incomplete",
		),
		step(
			"chrome",
			Who::Agent,
			"Fill in the privacy practices: the single purpose, a justification for each \
			 permission, and the privacy policy's address.",
			Some(format!("{item}/edit/privacy")),
			justifications
				.into_iter()
				.chain([field("Privacy policy", privacy_policy(store))])
				.collect(),
			"the API has no privacy practices endpoint",
			"a submit succeeds",
		),
		step(
			"chrome",
			Who::Person,
			"Certify, on the same page, that the extension's data use follows the Developer \
			 Program Policies.",
			Some(format!("{item}/edit/privacy")),
			Vec::new(),
			"it is a legal declaration, which only the account holder can make",
			"a submit succeeds",
		),
	];

	if !submitted {
		steps.push(step(
			"chrome",
			Who::Person,
			"Decide to release it, then run `leptoskit publish chrome --submit`.",
			None,
			Vec::new(),
			"submitting sends it to review and then to users, which is the account holder's \
			 decision",
			"the store shows the version as pending review",
		));
	}

	steps
}

/// What Edge Add-ons' API can't set.
fn edge_steps(root: &Path, config: &LeptoskitConfig, store: &Store, submitted: bool) -> Vec<Step> {
	let settings = config.publish.edge.as_ref().expect("configured");
	let product = format!(
		"https://partner.microsoft.com/dashboard/microsoftedge/{}",
		settings.product_id
	);
	let mut steps = vec![step(
		"edge",
		Who::Agent,
		"Fill in the product's Properties (category, privacy policy, website, support) and its \
		 Store listing (description and screenshots).",
		Some(format!("{product}/properties")),
		vec![
			field("Description", description(config, store)),
			field("Privacy policy", privacy_policy(store)),
			field(
				"Website",
				store.listing.homepage.clone().unwrap_or_default(),
			),
			field("Support", store.listing.support.clone().unwrap_or_default()),
			field(
				"Category",
				store.listing.category.clone().unwrap_or_default(),
			),
			browser_screenshots(root),
		],
		"Edge Add-ons' Publish API uploads packages and submits them, but can't edit the listing \
		 or upload its images",
		"a submit succeeds",
	)];

	if !submitted {
		steps.push(step(
			"edge",
			Who::Person,
			"Decide to release it, then run `leptoskit publish edge --submit`.",
			None,
			Vec::new(),
			"submitting sends it to certification and then to users",
			"Partner Center shows the submission in certification",
		));
	}

	steps
}

/// What one addons.mozilla.org run did, for its steps.
struct FirefoxRun<'a> {
	guid: &'a str,
	settings: &'a leptoskit_config::publish::FirefoxStore,
	store: &'a Store,
	submitted: bool,
	exists: bool,
	zip: &'a Path,
	source: &'a Path,
	root: &'a Path,
	/// Whether `store/screenshots/` has the listing's screenshots.
	screenshots: bool,
}

/// What addons.mozilla.org's API can't do.
fn firefox_steps(run: &FirefoxRun<'_>) -> Vec<Step> {
	let FirefoxRun {
		guid,
		settings,
		store,
		submitted,
		exists,
		zip,
		source,
		root,
		screenshots,
	} = *run;
	let mut steps = Vec::new();

	if !exists {
		steps.push(step(
			"firefox",
			Who::Agent,
			"Submit the add-on's first version on the site, uploading the package and its source.",
			Some("https://addons.mozilla.org/developers/addon/submit/distribution".to_owned()),
			vec![
				field("Package", zip.display().to_string()),
				field("Source code", source.display().to_string()),
				field("Build instructions", "BUILD.md, inside the source archive"),
			],
			"the API publishes versions of an add-on that exists; creating one asks for a license \
			 and categories",
			"`leptoskit publish firefox --submit` creates versions instead",
		));
		steps.push(step(
			"firefox",
			Who::Person,
			"Choose the add-on's license on that page.",
			None,
			Vec::new(),
			"a license is a legal choice for the account holder",
			"the first submission is done",
		));
	}

	if settings.channel == leptoskit_config::publish::FirefoxChannel::Listed {
		steps.push(step(
			"firefox",
			Who::Agent,
			"Add the listing's privacy policy.",
			Some(format!(
				"https://addons.mozilla.org/developers/addon/{guid}/edit"
			)),
			std::iter::once(field("Privacy policy", privacy_policy(store)))
				.chain(missing(&[
					(
						"Screenshots",
						screenshots,
						&format!(
							"{}; each upload sends them",
							capture(root, &["chrome-1280x800"], "the chrome-1280x800 size")
						),
					),
					(
						"Summary",
						store.summary.is_some(),
						"write it in store/en-US/summary.md, 250 characters at most",
					),
					(
						"Description",
						store.description.is_some(),
						"write it in store/en-US/description.md",
					),
				]))
				.collect(),
			"leptoskit uploads the name, summary, description, and screenshots with each upload, \
			 but the API doesn't set the privacy policy",
			"the listing page shows it",
		));
	}

	if !submitted {
		steps.push(step(
			"firefox",
			Who::Person,
			"Decide to release it, then run `leptoskit publish firefox --submit`.",
			None,
			Vec::new(),
			"a listed version goes to review and then to users",
			"addons.mozilla.org shows the version awaiting review",
		));
	}

	steps
}

#[cfg(test)]
mod tests;
