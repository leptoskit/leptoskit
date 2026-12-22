//! Review an already signed APK without invoking the source publication flow.

#[cfg(unix)]
mod publisher;
#[cfg(all(test, unix))]
mod tests;

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Platform;
use leptoskit_db::base58;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

use super::android_artifact::AndroidArtifact;
use super::solana;

/// This is also the exact --expect-release schema the publisher checks before signing.
#[derive(Debug, clap::Args, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Release {
	#[arg(long)]
	package: String,
	#[arg(long)]
	version_name: String,
	#[arg(long, value_parser = clap::value_parser!(u32).range(1..=2_100_000_000))]
	version_code: u32,
	#[arg(long = "sha256", value_parser = digest)]
	apk_sha256: String,
	#[arg(long, value_parser = digest)]
	certificate_sha256: String,
	#[arg(long)]
	app_mint: String,
	/// Public address of the publisher wallet.
	#[arg(long)]
	publisher: String,
}

/// Check a signed release locally or send it for immediate publication on approval.
#[derive(Debug, clap::Args)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "independent operator confirmations"
)]
pub struct Delivery {
	#[command(flatten)]
	release: Release,
	#[arg(long)]
	artifact: PathBuf,
	#[arg(long, value_parser = digest)]
	play_upload_sha256: String,
	#[arg(long, value_parser = digest)]
	play_app_signing_sha256: String,
	#[arg(long)]
	whats_new: String,
	/// Inspect the APK offline without credentials or a publisher installation.
	#[arg(long, conflicts_with = "submit")]
	preflight: bool,
	/// Spend from the publisher wallet and submit for review with the approved publisher.
	#[arg(long, required_unless_present = "preflight", requires_all = [
		"first_listing_confirmed", "kyb_confirmed", "wallet_funded", "spend_approved",
		"app_nft_confirmed", "release_approved", "public_on_approval_confirmed",
		"state_dir", "publisher_bin", "publisher_sha256", "publisher_version", "publisher_revision"
	])]
	submit: bool,
	/// Continue an acknowledged interruption using the original private state.
	#[arg(long, requires = "submit")]
	resume: bool,
	/// Existing persistent directory owned by the runner, mode 0700.
	#[arg(long)]
	state_dir: Option<PathBuf>,
	/// Absolute path to the native solana-kit-publisher.
	#[arg(long)]
	publisher_bin: Option<PathBuf>,
	/// Trusted executable digest from the protected runner lock.
	#[arg(long, value_parser = digest)]
	publisher_sha256: Option<String>,
	#[arg(long)]
	publisher_version: Option<String>,
	/// Reviewed full git revision from the protected runner lock.
	#[arg(long)]
	publisher_revision: Option<String>,
	#[arg(long)]
	first_listing_confirmed: bool,
	#[arg(long)]
	kyb_confirmed: bool,
	#[arg(long)]
	wallet_funded: bool,
	#[arg(long)]
	spend_approved: bool,
	#[arg(long)]
	app_nft_confirmed: bool,
	#[arg(long)]
	release_approved: bool,
	#[arg(long)]
	public_on_approval_confirmed: bool,
}

fn digest(value: &str) -> Result<String, &'static str> {
	if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
		Ok(value.to_ascii_lowercase())
	} else {
		Err("expected 64 SHA-256 hex digits")
	}
}

fn address(value: &str) -> bool {
	base58::decode_exact::<32>(value).is_some_and(|bytes| bytes != [0; 32])
}

fn verified_copy(source: &Path, target: &Path, expected: &str) -> Result<()> {
	ensure!(source.is_file(), "expected a regular file");
	let mut file = fs::File::create_new(target)?;
	ensure!(
		std::io::copy(&mut fs::File::open(source)?, &mut file)? > 0,
		"empty file"
	);
	drop(file);
	let mut hash = Sha256::new();
	std::io::copy(&mut fs::File::open(target)?, &mut hash)?;
	ensure!(hex::encode(hash.finalize()) == expected, "SHA-256 mismatch");
	Ok(())
}

impl Delivery {
	pub(crate) fn run(&self) -> Result<()> {
		let (config, root) = LeptoskitConfig::load()?;
		let builder = &mut tempfile::Builder::new();
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt as _;
			builder.permissions(fs::Permissions::from_mode(0o700));
		}
		let dir = builder.tempdir()?;
		let private = dir.path().canonicalize()?;
		let path = std::env::var_os("PATH").context("missing Android tools PATH")?;

		self.verify(&config, &root, &private, &path)?;

		if self.preflight {
			println!("Signed Solana APK verified offline.");

			return Ok(());
		}

		#[cfg(unix)]
		{
			self.publish(&private, || {
				let credentials = super::Credentials::default();
				Ok((
					credentials.require(solana::API_KEY, solana::API_KEY_HOW)?,
					credentials
						.require(solana::KEYPAIR, "provide the wallet JSON via MonoSecret")?,
				))
			})?;
			println!("Submitted for review. Approval makes this release public immediately.");
			Ok(())
		}
		#[cfg(not(unix))]
		anyhow::bail!("submission requires a Unix runner with private state")
	}

	fn verify(
		&self,
		config: &LeptoskitConfig,
		root: &Path,
		dir: &Path,
		path: &OsStr,
	) -> Result<()> {
		let release = &self.release;
		config.ensure_platform_enabled(Platform::Android)?;
		ensure!(
			!config.codepush.enabled,
			"disable CodePush for Solana review"
		);
		ensure!(
			config.native.package_id == release.package
				&& config.app.version.to_string() == release.version_name,
			"release differs from native.package_id or app.version"
		);
		let counter = root.join("build.json");

		if counter.try_exists()? {
			let build: serde_json::Value = serde_json::from_slice(&fs::read(counter)?)?;
			ensure!(
				build["build"] == release.version_code,
				"version code differs from build.json"
			);
		}

		ensure!(
			address(&release.app_mint)
				&& address(&release.publisher)
				&& release.app_mint != release.publisher,
			"expected distinct App NFT and publisher addresses"
		);
		ensure!(
			!self.whats_new.trim().is_empty() && !self.whats_new.trim_start().starts_with('-'),
			"expected release notes, not a flag"
		);
		ensure!(
			release.certificate_sha256 != self.play_upload_sha256
				&& release.certificate_sha256 != self.play_app_signing_sha256,
			"the Solana certificate must differ from both Google Play certificates"
		);
		ensure!(
			self.artifact.extension().is_some_and(|ext| ext == "apk"),
			"expected a .apk"
		);
		let snapshot = dir.join("release.apk");
		verified_copy(&self.artifact, &snapshot, &release.apk_sha256)
			.context("APK verification failed")?;
		// Match the native publisher's local APK limit before loading the snapshot.
		ensure!(
			fs::metadata(&snapshot)?.len() <= 64 * 1024 * 1024,
			"APK exceeds the publisher's 64 MiB limit"
		);
		AndroidArtifact::Apk
			.verify_runtime(&fs::read(snapshot)?)
			.context("checking assets/codepush.json in the signed APK")?;
		let inspect = |tool: &str, args: &[&str]| -> Result<String> {
			let output = Command::new(tool)
				.env_clear()
				.env("PATH", path)
				.current_dir(dir)
				.args(args)
				.output()
				.with_context(|| format!("could not run {tool}"))?;
			ensure!(output.status.success(), "{tool} failed to verify the APK");
			String::from_utf8(output.stdout).context("invalid APK tool output")
		};
		let certs = inspect(
			"apksigner",
			&["verify", "--verbose", "--print-certs", "release.apk"],
		)?;
		let mut signers = certs.lines().filter(|line| {
			line.starts_with("Signer #") && line.contains("certificate SHA-256 digest:")
		});
		ensure!(
			signers
				.next()
				.and_then(|line| line.strip_prefix("Signer #1 certificate SHA-256 digest: "))
				.is_some_and(|value| value.eq_ignore_ascii_case(&release.certificate_sha256))
				&& signers.next().is_none(),
			"expected exactly the approved APK signer"
		);
		let badging = inspect("aapt", &["dump", "badging", "release.apk"])?;
		release.check_badging(&badging)
	}
}

impl Release {
	fn check_badging(&self, badging: &str) -> Result<()> {
		let mut packages = badging
			.lines()
			.filter_map(|line| line.strip_prefix("package: "));
		let package = packages.next().context("missing APK package")?;
		let expected = format!(
			"name='{}' versionCode='{}' versionName='{}'",
			self.package, self.version_code, self.version_name
		);
		ensure!(
			packages.next().is_none()
				&& package.strip_prefix(&expected).is_some_and(|rest| {
					rest.is_empty()
						|| (rest.starts_with(' ')
							&& ![" name=", " versionCode=", " versionName=", " split="]
								.iter()
								.any(|key| rest.contains(key)))
				}),
			"APK package, version or build mismatch"
		);
		ensure!(
			badging
				.lines()
				.filter_map(|line| line.strip_prefix("native-code: "))
				.any(|abis| abis
					.split_whitespace()
					.any(|abi| abi.trim_matches('\'') == solana::REQUIRED_ABI)),
			"APK lacks arm64-v8a"
		);
		Ok(())
	}
}
