//! Upload the signed bundle selected by CI as a draft or for managed review.
//! The owner controls publication in Play Console.

mod review;

use std::fs;
use std::io::Read as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Platform;
use serde::Deserialize;
use serde_json::Value;
use sha2::Digest;
use sha2::Sha256;

use super::Credentials;
use super::Secret;
use super::google;
use super::http::Http;
use super::play;

#[derive(Debug, Clone, clap::Args)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "explicit command-line confirmations"
)]
#[command(group(clap::ArgGroup::new("mode").required(true).args(["preflight", "upload_draft", "submit"])))]
pub struct Args {
	/// Signed release App Bundle (.aab).
	#[arg(long)]
	artifact: PathBuf,
	/// SHA-256 of the signed bytes from the trusted build job, in hex.
	#[arg(long)]
	sha256: String,
	/// Android application ID from the release record.
	#[arg(long)]
	bundle_id: String,
	/// Android versionName from the release record.
	#[arg(long)]
	marketing_version: String,
	/// Android versionCode, also checked against build.json.
	#[arg(long, value_parser = clap::value_parser!(u64).range(1..=2_100_000_000))]
	build_number: u64,
	/// Verify locally without credentials or Play access.
	#[arg(long)]
	preflight: bool,
	/// Create a draft on the configured empty track.
	#[arg(long, requires = "declarations_confirmed")]
	upload_draft: bool,
	/// Submit a production update for review. The owner must keep managed publishing on.
	#[arg(long, requires_all = ["track", "declarations_confirmed", "managed_publishing_confirmed"])]
	submit: bool,
	/// Explicit review destination. Drafts use the configured track instead.
	#[arg(long, value_parser = ["production"], conflicts_with = "upload_draft")]
	track: Option<String>,
	/// Confirm fresh owner approval for these exact bytes and managed publishing ON in Play Console.
	#[arg(long, requires = "submit")]
	managed_publishing_confirmed: bool,
	/// Reconcile a previous submission without uploading or committing again.
	#[arg(long, requires = "submit")]
	resume: bool,
	/// Durable private directory shared across attempts for this application.
	#[arg(long, requires = "submit")]
	state_dir: Option<PathBuf>,
	/// Confirm the account holder completed the Play Console declarations.
	#[arg(long, conflicts_with = "preflight")]
	declarations_confirmed: bool,
	/// Optional publisher credentials TOML, for upload only.
	#[arg(long, conflicts_with = "preflight")]
	credentials: Option<PathBuf>,
}

impl Args {
	pub(crate) fn run(&self) -> Result<()> {
		let (config, root) = LeptoskitConfig::load()?;
		let settings = config
			.publish
			.play
			.as_ref()
			.context("add [publish.play] to leptoskit.toml")?;
		let track = self.track.as_deref().unwrap_or(&settings.track);
		ensure!(
			self.track.is_none() || settings.rollout.is_none(),
			"remove publish.play.rollout before requesting managed review"
		);
		let bytes = self.verify(&root, &config, inspect)?;
		let outcome = if self.preflight {
			"verified locally"
		} else {
			ensure!(
				self.declarations_confirmed
					&& (self.upload_draft
						|| (self.submit
							&& self.managed_publishing_confirmed
							&& self.track.as_deref() == Some("production"))),
				"confirm Play declarations and the managed publishing guard for review"
			);

			let account = Credentials::load(self.credentials.as_deref(), &root)?
				.require(play::CREDENTIAL, play::HOW)?;
			let account = checked_account(&account)?;
			let http = Http::direct();
			let client =
				play::Play::connect(&http, play::API, google::OAUTH, &account, &self.bundle_id)?;

			if self.submit {
				self.submit_review(&client, &root, bytes)?
			} else {
				self.publish(&client, track, bytes)?
			}
		};

		println!(
			"Google Play {} {} (versionCode {}, track {track}, SHA-256 {}) {outcome}",
			self.bundle_id, self.marketing_version, self.build_number, self.sha256
		);
		Ok(())
	}

	fn verify(
		&self,
		root: &Path,
		config: &LeptoskitConfig,
		inspect_bundle: impl FnOnce(&Path) -> Result<String>,
	) -> Result<Vec<u8>> {
		#[derive(Deserialize)]
		struct Counter {
			build: u64,
		}
		ensure!(
			config.app.platforms.contains(&Platform::Android),
			"play-artifact requires android in app.platforms"
		);
		ensure!(
			!config.codepush.enabled,
			"play-artifact requires a store-only build with codepush.enabled = false"
		);
		ensure!(
			self.bundle_id == config.native.package_id,
			"--bundle-id differs from native.package_id"
		);
		ensure!(
			self.marketing_version == config.app.version.to_string(),
			"--marketing-version differs from app.version"
		);
		let counter: Counter = serde_json::from_slice(
			&fs::read(root.join("build.json")).context("could not read build.json")?,
		)
		.context("build.json must contain a positive integer build")?;
		ensure!(
			counter.build == self.build_number && (1..=2_100_000_000).contains(&counter.build),
			"--build-number must match a valid Google Play versionCode in build.json"
		);
		ensure!(
			self.artifact.extension().is_some_and(|ext| ext == "aab"),
			"--artifact must be a signed .aab"
		);
		let bytes = fs::read(&self.artifact)
			.with_context(|| format!("could not read {}", self.artifact.display()))?;
		ensure!(
			!bytes.is_empty()
				&& hex::encode(Sha256::digest(&bytes)).eq_ignore_ascii_case(&self.sha256),
			"empty bundle or SHA-256 mismatch"
		);

		verify_runtime(&bytes).context("checking base/assets/codepush.json in the signed AAB")?;

		// Inspect a private snapshot of the same bytes that will be uploaded,
		// even if a later build replaces the original file in the meantime.
		let dir = tempfile::tempdir()?;
		let snapshot = dir.path().join("release.aab");
		fs::write(&snapshot, &bytes)?;
		let xml = inspect_bundle(&snapshot)?;
		let manifest =
			roxmltree::Document::parse(&xml).context("invalid base manifest from bundletool")?;
		let base = manifest.root_element();
		let android = "http://schemas.android.com/apk/res/android";
		ensure!(
			base.has_tag_name("manifest")
				&& base.attribute("package") == Some(&self.bundle_id)
				&& base.attribute((android, "versionName")) == Some(&self.marketing_version)
				&& base.attribute((android, "versionCode"))
					== Some(self.build_number.to_string().as_str())
				&& !base.has_attribute((android, "versionCodeMajor")),
			"signed bundle package, versionName or versionCode differs from the release"
		);
		ensure!(
			base.children()
				.find(|node| node.has_tag_name("application"))
				.is_some_and(|app| matches!(
					app.attribute((android, "debuggable")),
					None | Some("false")
				)),
			"expected a non-debuggable Android application"
		);
		Ok(bytes)
	}

	fn publish(
		&self,
		client: &play::Play<'_>,
		track: &str,
		bytes: Vec<u8>,
	) -> Result<&'static str> {
		let edit = client
			.edit()?
			.context("create the app and upload its first bundle in Play Console")?;
		let result = self.stage(&edit, track, bytes);

		if !matches!(result, Ok(Draft::Created)) {
			edit.discard();
		}
		Ok(match result? {
			Draft::Created => "draft created",
			Draft::Present => "draft already present",
		})
	}

	fn stage(&self, edit: &play::Edit<'_, '_>, track: &str, bytes: Vec<u8>) -> Result<Draft> {
		let (tracks, bundles) = edit.inventory()?;
		let draft = play::release(
			&self.marketing_version,
			self.build_number,
			play::Rollout::Draft,
			None,
		);

		if self.already_present(track, &draft, tracks, bundles)? {
			return Ok(Draft::Present);
		}

		self.upload_release(edit, track, &draft, bytes)?;
		edit.commit_guarded()
			.context("draft commit unconfirmed. Retry with the identical artifact to check Play")?;
		Ok(Draft::Created)
	}

	fn upload_release(
		&self,
		edit: &play::Edit<'_, '_>,
		track: &str,
		release: &Value,
		bytes: Vec<u8>,
	) -> Result<()> {
		let uploaded: Bundle = serde_json::from_value(edit.upload_bundle(bytes)?)
			.context("missing Google Play upload versionCode or SHA-256")?;
		ensure!(
			uploaded.matches(self),
			"Google Play returned a different versionCode or SHA-256"
		);
		let updated = edit.set_release(track, release)?.json()?;
		ensure!(
			updated["track"] == track
				&& updated["releases"]
					.as_array()
					.is_some_and(|releases| releases == std::slice::from_ref(release)),
			"Google Play did not confirm the requested release on {track}"
		);
		Ok(())
	}

	// Play's track PUT replaces every release. Only write to a known empty
	// track. On retry, both the exact draft and its bundle must be present.
	fn already_present(
		&self,
		target: &str,
		draft: &Value,
		tracks: Value,
		bundles: Value,
	) -> Result<bool> {
		let inventory = self.inventory(target, tracks, bundles)?;
		let present = inventory.releases.as_slice() == std::slice::from_ref(draft);
		ensure!(
			present || inventory.releases.is_empty(),
			"refusing to replace releases on {target}"
		);
		ensure!(
			present == inventory.found,
			"expected both the matching Play draft and bundle or neither"
		);
		Ok(present)
	}

	fn inventory(&self, target: &str, tracks: Value, bundles: Value) -> Result<Inventory> {
		#[derive(Deserialize)]
		struct Tracks {
			tracks: Vec<Track>,
		}
		#[derive(Deserialize)]
		struct Track {
			track: String,
			#[serde(default)]
			releases: Vec<Value>,
		}
		#[derive(Deserialize)]
		struct Bundles {
			bundles: Vec<Bundle>,
		}
		let Tracks { tracks } =
			serde_json::from_value(tracks).context("invalid Play track list")?;
		let Bundles { bundles } =
			serde_json::from_value(bundles).context("invalid Play bundle list")?;
		ensure!(
			!bundles.is_empty(),
			"upload the first bundle in Play Console"
		);
		let mut releases = None;
		let mut highest = 0;

		for track in tracks {
			ensure!(!track.track.is_empty(), "unnamed Play track");

			if track.track == target {
				ensure!(releases.is_none(), "duplicate Play track {target}");
				releases = Some(track.releases);
				continue;
			}

			for release in track.releases {
				ensure!(
					matches!(
						release["status"].as_str(),
						Some("draft" | "completed" | "halted" | "inProgress")
					),
					"unexpected Play release status"
				);
				let codes = release["versionCodes"]
					.as_array()
					.filter(|codes| !codes.is_empty())
					.context("missing Play versionCodes")?;

				for code in codes {
					let code = code
						.as_str()
						.context("invalid Play versionCode")?
						.parse::<u64>()?;
					ensure!(
						code > 0 && code != self.build_number,
						"invalid or conflicting versionCode on {}",
						track.track
					);
					highest = highest.max(code);
				}
			}
		}

		let releases = releases.context("configured track missing from Google Play")?;
		let mut found = false;

		for bundle in bundles {
			ensure!(bundle.version_code > 0, "invalid Play bundle versionCode");

			if bundle.version_code == self.build_number {
				ensure!(
					!found && bundle.matches(self),
					"conflicting Google Play bundle for this versionCode"
				);
				found = true;
			}

			highest = highest.max(bundle.version_code);
		}

		ensure!(
			found || self.build_number > highest,
			"versionCode must exceed {highest} across all Play bundles and tracks, including Wear OS"
		);
		Ok(Inventory { releases, found })
	}
}

// Pass the validated contents to the client so a credential file cannot
// change between checking its token URI and signing the OAuth assertion.
fn checked_account(account: &Secret) -> Result<Secret> {
	let key = google::read_account(account, play::CREDENTIAL)?;
	ensure!(
		key.is_object() && key.get("token_uri").is_none_or(|uri| uri == google::OAUTH),
		"{} must be a service account key with token_uri omitted or set to {}",
		play::CREDENTIAL,
		google::OAUTH
	);
	Ok(Secret::new(key.to_string()))
}

enum Draft {
	Created,
	Present,
}

struct Inventory {
	releases: Vec<Value>,
	found: bool,
}

#[derive(Deserialize)]
struct Bundle {
	#[serde(rename = "versionCode")]
	version_code: u64,
	sha256: String,
}

impl Bundle {
	fn matches(&self, args: &Args) -> bool {
		self.version_code == args.build_number && self.sha256.eq_ignore_ascii_case(&args.sha256)
	}
}

const RUNTIME: &str = "base/assets/codepush.json";

// Read the actual runtime settings, not just the project that selected the
// AAB. Iterate the directory rather than looking up a name that may repeat.
fn verify_runtime(bytes: &[u8]) -> Result<()> {
	use rawzip::CompressionMethod;

	#[derive(Deserialize)]
	struct Runtime {
		enabled: bool,
	}

	let archive = rawzip::ZipArchive::from_slice(bytes)?;
	let mut entries = archive.entries();
	let mut runtime = None;
	let mut count = 0;

	while let Some(entry) = entries.next_entry()? {
		count += 1;
		let local = archive.get_entry(entry.wayfinder())?;
		let header = local.local_header();

		let path = std::str::from_utf8(entry.file_path().as_bytes())?;
		ensure!(
			header.file_path().as_bytes() == path.as_bytes()
				&& !entry.mode().is_symlink()
				&& !path.contains(['\\', '\0', ':'])
				&& !path
					.strip_suffix('/')
					.unwrap_or(path)
					.split('/')
					.any(|s| matches!(s, "" | "." | "..")),
			"unsafe or inconsistent AAB path"
		);

		if !path
			.trim_end_matches('/')
			.rsplit('/')
			.next()
			.is_some_and(|s| s.eq_ignore_ascii_case("codepush.json"))
		{
			continue;
		}
		ensure!(
			path == RUNTIME && runtime.is_none(),
			"duplicate or misplaced codepush.json"
		);
		ensure!(
			!entry.flags().is_encrypted()
				&& header.flags() == entry.flags()
				&& header.compression_method() == entry.compression_method(),
			"invalid CodePush entry headers"
		);

		let reader: Box<dyn std::io::Read> = match entry.compression_method() {
			CompressionMethod::STORE => Box::new(local.data()),
			CompressionMethod::DEFLATE => {
				Box::new(flate2::bufread::DeflateDecoder::new(local.data()))
			}
			_ => anyhow::bail!("unsupported CodePush entry compression"),
		};

		// Bound the actual decompressed bytes even if the header understates the size.
		const LIMIT: u64 = 1024 * 1024;
		let mut json = Vec::new();
		let size = local
			.verifying_reader(reader)
			.take(LIMIT + 1)
			.read_to_end(&mut json)?;
		ensure!(size as u64 <= LIMIT, "oversized CodePush settings");
		// A derived struct also accepts a JSON sequence. Require an object
		// and let serde reject a missing, duplicate or non-boolean field.
		ensure!(
			json.trim_ascii_start().starts_with(b"{"),
			"expected a CodePush object"
		);
		runtime = Some(serde_json::from_slice::<Runtime>(&json)?);
	}

	ensure!(count == archive.entries_hint(), "incomplete AAB directory");
	ensure!(
		!runtime.context("missing CodePush settings")?.enabled,
		"the signed AAB must disable CodePush"
	);
	Ok(())
}

fn verifier(program: &str) -> Command {
	let mut command = Command::new(program);
	command.env_clear();

	for key in ["PATH", "JAVA_HOME", "SystemRoot"] {
		if let Some(value) = std::env::var_os(key) {
			command.env(key, value);
		}
	}

	command
}

fn inspect(path: &Path) -> Result<String> {
	let signature = verifier("jarsigner")
		.args(["-J-Duser.language=en", "-verify", "-strict"])
		.arg(path)
		.output()
		.context("install the JDK to verify the AAB with jarsigner")?;
	ensure!(
		signature.status.success()
			|| (signature.status.code() == Some(4)
				&& self_signed_only(&String::from_utf8_lossy(&signature.stdout))),
		"jarsigner could not verify the signed App Bundle"
	);
	let manifest = verifier("bundletool")
		.args(["dump", "manifest", "--module=base"])
		.arg(format!("--bundle={}", path.display()))
		.output()
		.context("install bundletool on PATH to inspect the signed App Bundle")?;
	ensure!(
		manifest.status.success(),
		"bundletool could not read the base manifest"
	);
	Ok(String::from_utf8(manifest.stdout)?)
}

// Android upload keys are normally self-signed. Jarsigner's exit code 4
// also covers expired certificates and disabled algorithms, so check each
// reported error before allowing that code.
fn self_signed_only(output: &str) -> bool {
	let mut lines = output.lines().map(str::trim);

	if !lines.any(|line| line == "jar verified, with signer errors.")
		|| !lines.any(|line| line == "Error:")
	{
		return false;
	}
	let mut self_signed = false;

	for line in lines.take_while(|line| !line.is_empty()) {
		if line == "This jar contains entries whose signer certificate is self-signed." {
			self_signed = true;
		} else if !line.starts_with("This jar contains entries whose certificate chain is invalid. Reason: PKIX path building failed:") {
			return false;
		}
	}

	self_signed
}

#[cfg(test)]
mod tests;
