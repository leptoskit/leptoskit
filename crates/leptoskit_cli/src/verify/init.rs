//! `leptoskit verify init`: zero-boilerplate setup for verifiable builds,
//! signed deployment policies, and declared behavioral capabilities.

use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_codepush::ed25519_dalek::SigningKey;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::TrackingPolicy;

use super::deployment::create_new;

/// Default digest-pinned Rust builder image when none is passed.
const DEFAULT_BUILDER_IMAGE: &str = "docker.io/library/rust@sha256:ed2c95ca377d6571b124b05e75e01207973ded639dce7d5542eb7bcd797e32aa";

/// Arguments for `leptoskit verify init`.
#[derive(Debug, clap::Args)]
pub struct InitArgs {
	/// Canonical public GitHub repository (`https://github.com/<owner>/<repo>`).
	#[arg(long)]
	pub repository: String,
	/// Canonical HTTPS origin serving this deployment (repeat for multiple).
	#[arg(long = "origin", required = true)]
	pub origins: Vec<String>,
	/// Deployment name, such as `production`.
	#[arg(long, default_value = "production")]
	pub deployment: String,
	/// Path outside the repository where the new private Ed25519 key is saved.
	#[arg(long)]
	pub key_out: PathBuf,
	/// Declared tracking posture (`none`, `first_party_consent`, `first_party`, `third_party`).
	#[arg(long, default_value = "none")]
	pub tracking: String,
	/// Digest-pinned builder container image (`<image>@sha256:...`).
	#[arg(long, default_value = DEFAULT_BUILDER_IMAGE)]
	pub builder_image: String,
	/// Print the `[verify]` TOML block without modifying `leptoskit.toml`.
	#[arg(long)]
	pub dry_run: bool,
}

/// Generates a new deployment signing key and emits a `[verify]` configuration
/// block for `leptoskit.toml`.
pub(super) fn run(args: &InitArgs) -> Result<()> {
	super::validate_repository(&args.repository)?;
	ensure!(
		super::is_name(&args.deployment, b"-_."),
		"deployment must be a plain identifier such as `production`"
	);

	let mut origins = Vec::with_capacity(args.origins.len());
	for raw in &args.origins {
		let canonical = super::deployment::origin(raw)?;
		ensure!(
			canonical == *raw,
			"write origin {raw:?} in canonical form as {canonical:?}"
		);
		origins.push(canonical);
	}

	let tracking = parse_tracking(&args.tracking)?;
	let public_key = generate_key(&args.key_out)?;
	let snippet = render_toml(args, &origins, tracking, &public_key);

	if args.dry_run {
		println!("Generated private key at {}", args.key_out.display());
		println!("Public key: {public_key}\n");
		println!("{snippet}");
		return Ok(());
	}

	let (_config, root) = LeptoskitConfig::load()
		.context("run `verify init` inside a leptoskit project or pass --dry-run")?;
	let config_path = root.join(leptoskit_config::CONFIG_FILE);
	let existing = std::fs::read_to_string(&config_path)?;
	ensure!(
		!existing.contains("[verify]"),
		"{} already defines [verify]; pass --dry-run to inspect the snippet instead",
		config_path.display()
	);

	let updated = format!("{}\n\n{snippet}", existing.trim_end());
	// Validate the resulting file parses cleanly before committing to disk.
	LeptoskitConfig::from_toml(&updated, &root)
		.context("generated [verify] block failed leptoskit.toml validation")?;
	std::fs::write(&config_path, updated)?;

	println!(
		"Wrote [verify] into {} and private key to {}",
		config_path.display(),
		args.key_out.display()
	);
	println!("Public key: {public_key}");
	println!(
		"Keep {} private and outside Git. Next: run `lk verify build --out release`.",
		args.key_out.display()
	);
	Ok(())
}

fn generate_key(path: &std::path::Path) -> Result<String> {
	let mut seed = [0_u8; 32];
	getrandom::fill(&mut seed).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
	let key = SigningKey::from_bytes(&seed);
	create_new(path, format!("{}\n", hex::encode(seed)).as_bytes(), true)?;
	Ok(hex::encode(key.verifying_key().as_bytes()))
}

fn parse_tracking(raw: &str) -> Result<TrackingPolicy> {
	match raw {
		"none" => Ok(TrackingPolicy::None),
		"first_party_consent" => Ok(TrackingPolicy::FirstPartyConsent),
		"first_party" => Ok(TrackingPolicy::FirstParty),
		"third_party" => Ok(TrackingPolicy::ThirdParty),
		_ => anyhow::bail!(
			"tracking must be one of `none`, `first_party_consent`, `first_party`, or `third_party`"
		),
	}
}

fn render_toml(
	args: &InitArgs,
	origins: &[String],
	tracking: TrackingPolicy,
	public_key: &str,
) -> String {
	let origins_list = origins
		.iter()
		.map(|o| format!("\"{o}\""))
		.collect::<Vec<_>>()
		.join(", ");
	format!(
		"[verify]\n\
		 repository = \"{}\"\n\
		 deployment = \"{}\"\n\
		 origins = [{origins_list}]\n\
		 builder_image = \"{}\"\n\
		 deployment_keys = [\"{public_key}\"]\n\n\
		 [verify.capabilities]\n\
		 tracking = \"{}\"\n\
		 sri = true\n\
		 strict_csp = true\n",
		args.repository,
		args.deployment,
		args.builder_image,
		tracking.as_str(),
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn init_writes_valid_verify_section_and_private_key() {
		let dir = tempfile::tempdir().unwrap();
		let key_dir = tempfile::tempdir().unwrap();
		let key_path = key_dir.path().join("deploy.key");

		let snippet = render_toml(
			&InitArgs {
				repository: "https://github.com/example/notes".to_owned(),
				origins: vec!["https://notes.example.com".to_owned()],
				deployment: "production".to_owned(),
				key_out: key_path.clone(),
				tracking: "none".to_owned(),
				builder_image: DEFAULT_BUILDER_IMAGE.to_owned(),
				dry_run: true,
			},
			&["https://notes.example.com".to_owned()],
			TrackingPolicy::None,
			&"a".repeat(64),
		);
		let toml = format!("[app]\nname = \"notes\"\nplatforms = [\"web\"]\n\n{snippet}");
		let parsed = LeptoskitConfig::from_toml(&toml, dir.path()).unwrap();
		parsed.validate().unwrap();
		let verify = parsed.verify.unwrap();
		assert_eq!(
			verify.repository.as_deref(),
			Some("https://github.com/example/notes")
		);
		assert_eq!(verify.capabilities.tracking, TrackingPolicy::None);
		assert!(verify.capabilities.sri);

		let pub_key = generate_key(&key_path).unwrap();
		assert_eq!(pub_key.len(), 64);
		assert!(key_path.is_file());
	}
}
