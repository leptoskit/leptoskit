//! Prepare every artifact in one private directory before committing the release.

use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_cloud::archive::Limits;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::cli::Provider;
use ring::signature::Ed25519KeyPair;
use ring::signature::KeyPair;

use super::build::Project;
use super::directory;
use super::downloads;
use super::name;
use super::release;
use super::release::Manifest;
use crate::s3::S3Bucket;
use crate::s3::S3Location;

/// Check the signer before fetching the spec or building the server.
pub(super) struct Signer<'a> {
	config: &'a LeptoskitConfig,
	key: Ed25519KeyPair,
	dry_run: bool,
}

impl<'a> Signer<'a> {
	pub(super) fn load(config: &'a LeptoskitConfig, dry_run: bool) -> Result<Self> {
		Self::new(config, release::key(dry_run)?, dry_run)
	}

	pub(super) fn new(
		config: &'a LeptoskitConfig,
		key: Ed25519KeyPair,
		dry_run: bool,
	) -> Result<Self> {
		let settings = &config.cli.publish;

		if !dry_run && (settings.provider == Provider::Cloud || settings.public_key.is_some()) {
			ensure!(
				hex::encode(key.public_key().as_ref()) == downloads::public_key(config)?,
				"CLI signing key does not match [cli.publish].public_key"
			);
		}

		Ok(Self {
			config,
			key,
			dry_run,
		})
	}
}

pub(super) fn run(
	signer: Signer<'_>,
	output: &Path,
	project: &Project<'_>,
	targets: &[String],
	artifacts: Option<&Path>,
) -> Result<()> {
	distribute(signer, output, targets, |target| match artifacts {
		Some(dir) => project.import(dir, target),
		None => project.compile(target),
	})
}

pub(super) fn distribute(
	Signer {
		config,
		key,
		dry_run,
	}: Signer<'_>,
	output: &Path,
	targets: &[String],
	build: impl Fn(&str) -> Result<Vec<u8>>,
) -> Result<()> {
	let settings = &config.cli.publish;

	if settings.provider == Provider::Cloud {
		ensure!(
			targets == super::targets(&config.cli, Vec::new(), true)?,
			"Cloud downloads must match the configured targets. Set [cli.publish].targets"
		);
	}

	let mut manifest = Manifest {
		schema_version: 1,
		app: config.app.name.clone(),
		name: name(config).to_owned(),
		version: config.app.version.clone(),
		artifacts: Vec::new(),
	};
	let tag = format!("{}-v{}", manifest.name, manifest.version);
	let stage = tempfile::tempdir_in(output)?;
	let mut files = Vec::new();

	for target in targets {
		let bytes = build(target)?;
		let (artifact, archive) = release::package(&manifest, target, &bytes)?;
		ensure!(
			settings.provider != Provider::Cloud || artifact.size <= Limits::DEFAULT.max_file_bytes,
			"{} exceeds the Cloud file size limit",
			artifact.file
		);
		let (checksum, line) = artifact.checksum();
		fs::write(stage.path().join(&artifact.file), archive)?;
		fs::write(stage.path().join(&checksum), &line)?;
		print!("{line}");

		files.extend([artifact.file.clone(), checksum]);
		manifest.artifacts.push(artifact);
	}

	let signed = manifest.sign(&key)?;
	signed.verify(&config.app.name, &signed.public_key)?;
	fs::write(
		stage.path().join(downloads::INDEX),
		downloads::page(&signed.manifest)?,
	)?;
	files.push(downloads::INDEX.to_owned());
	fs::write(
		stage.path().join(release::FILE),
		serde_json::to_vec_pretty(&signed)?,
	)?;
	files.push(release::FILE.to_owned());

	if dry_run {
		println!(
			"Dry run: verified {tag} for {:?} with a temporary key. Nothing published.",
			settings.provider
		);

		return Ok(());
	}

	match settings.provider {
		Provider::Local | Provider::Cloud => {
			let dest = directory(output, "releases")?.join(&tag);
			ensure!(
				!dest.is_symlink() && !dest.try_exists()?,
				"release {} already exists",
				dest.display()
			);
			fs::rename(stage.path(), &dest)?;
			if settings.provider == Provider::Cloud {
				println!(
					"Staged {}. Run lk deploy to serve /assets/cli/index.html.",
					dest.display()
				);
			} else {
				println!("Published {}", dest.display());
			}
		}
		Provider::Github => {
			github(
				settings
					.repository
					.as_deref()
					.context("missing GitHub repository")?,
				&tag,
				stage.path(),
				&files,
			)?;
		}
		Provider::S3 => {
			let s3 = settings.s3.as_ref().context("missing S3 location")?;
			let bucket = S3Bucket::from_env(&S3Location {
				endpoint: s3.endpoint.clone(),
				bucket: s3.bucket.clone(),
				region: s3.region.clone(),
				prefix: s3.prefix.clone(),
				path_style: s3.path_style,
			})?;
			// The manifest is the commit point. Conditional creates ensure
			// concurrent attempts can never replace a referenced archive.
			for file in files {
				bucket.upload_cli_file(
					&format!("{tag}/{file}"),
					&fs::read(stage.path().join(file))?,
				)?;
			}

			println!("Published {tag}/{}", release::FILE);
		}
	}

	println!("CLI signing public key: {}", signed.public_key);
	Ok(())
}

fn github(repository: &str, tag: &str, stage: &Path, files: &[String]) -> Result<()> {
	let revision = Command::new("git")
		.env_remove(leptoskit_config::cli::SIGNING_KEY_ENV)
		.args(["rev-parse", "HEAD"])
		.output()?;
	ensure!(
		revision.status.success(),
		"cannot resolve the release commit"
	);
	let sha = String::from_utf8(revision.stdout)?;
	let gh = || {
		let mut cmd = Command::new("gh");
		cmd.env_remove(leptoskit_config::cli::SIGNING_KEY_ENV)
			.args(["release", "--repo", repository]);
		cmd
	};
	let status = gh()
		.args([
			"create",
			tag,
			"--draft",
			"--target",
			sha.trim(),
			"--title",
			tag,
			"--notes",
			"Signed app CLI release",
		])
		.args(files.iter().map(|file| stage.join(file)))
		.status()
		.context("running gh release create")?;
	ensure!(
		status.success(),
		"GitHub release preparation failed. Inspect any draft for {tag} before retrying"
	);
	ensure!(
		gh().args(["edit", tag, "--draft=false"])
			.status()?
			.success(),
		"GitHub could not publish the prepared draft {tag}"
	);
	Ok(())
}
