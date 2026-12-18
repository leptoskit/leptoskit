//! Turn a verified, staged CLI release into public web assets.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::Path;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_cloud::archive::Limits;
use leptoskit_config::LeptoskitConfig;

use super::build::executable;
use super::name;
use super::release;
use super::release::Manifest;
use super::release::SignedRelease;

#[cfg(test)]
mod tests;

pub(super) const INDEX: &str = "index.html";

pub(super) fn public_key(config: &LeptoskitConfig) -> Result<&str> {
	config
		.cli
		.publish
		.public_key
		.as_deref()
		.context("set [cli.publish].public_key for Cloud downloads")
}

fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
	let meta = path
		.symlink_metadata()
		.with_context(|| format!("reading {}", path.display()))?;
	ensure!(
		meta.is_file(),
		"expected a regular CLI release file at {}",
		path.display()
	);
	ensure!(
		meta.len() <= limit,
		"oversized CLI release file at {}",
		path.display()
	);
	let mut data = Vec::new();
	fs::File::open(path)?
		.take(limit + 1)
		.read_to_end(&mut data)?;
	ensure!(
		data.len() as u64 == meta.len(),
		"CLI release file changed while reading {}",
		path.display()
	);
	Ok(data)
}

/// Only pass bytes verified in memory to the packer. Never walk the release
/// directory or copy the unsigned local page.
pub(crate) fn assets(
	root: &Path,
	config: &LeptoskitConfig,
	prefix: &str,
) -> Result<BTreeMap<String, Vec<u8>>> {
	let tag = format!("{}-v{}", name(config), config.app.version);
	let mut dir = root.to_owned();

	for part in [".leptoskit", "cli", "releases", &tag] {
		dir.push(part);
		let meta = dir
			.symlink_metadata()
			.with_context(|| format!("reading {}", dir.display()))?;
		ensure!(
			meta.is_dir(),
			"expected a CLI release directory at {}",
			dir.display()
		);
	}

	// The signed format has at most six targets and no embedded archive data.
	let bytes = read_file(&dir.join(release::FILE), 64 * 1024)?;
	let signed: SignedRelease =
		serde_json::from_slice(&bytes).context("invalid CLI manifest.json")?;
	let manifest = signed.verify(&config.app.name, public_key(config)?)?;
	ensure!(
		manifest.name == name(config) && manifest.version == config.app.version,
		"CLI release does not match the configured binary name and app version"
	);
	let targets = super::targets(&config.cli, Vec::new(), true)?;
	ensure!(
		manifest.artifacts.len() == targets.len(),
		"unexpected CLI release target count"
	);

	let mut assets = BTreeMap::new();

	for target in targets {
		let artifact = manifest
			.artifacts
			.iter()
			.find(|a| a.target == target)
			.with_context(|| format!("missing CLI release target {target}"))?;
		let file = release::archive_name(&manifest.name, &manifest.version, &target);
		ensure!(
			artifact.file == file && artifact.executable == executable(&manifest.name, &target),
			"unexpected CLI archive or executable name for {target}"
		);
		ensure!(
			(1..=Limits::DEFAULT.max_file_bytes).contains(&artifact.size),
			"invalid CLI archive size for {target}"
		);
		let archive = read_file(&dir.join(&file), artifact.size)?;
		artifact.verify(&archive)?;
		let (checksum, line) = artifact.checksum();
		let sidecar = read_file(&dir.join(&checksum), line.len() as u64)?;

		ensure!(
			sidecar == line.as_bytes(),
			"invalid CLI checksum file for {target}"
		);
		assets.insert(format!("{prefix}/{file}"), archive);
		assets.insert(format!("{prefix}/{checksum}"), sidecar);
	}

	assets.insert(
		format!("{prefix}/{}", release::FILE),
		serde_json::to_vec_pretty(&signed)?,
	);
	assets.insert(format!("{prefix}/{INDEX}"), page(manifest)?.into_bytes());
	Ok(assets)
}

fn escape(value: &str) -> String {
	value
		.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('>', "&gt;")
		.replace('"', "&quot;")
}

pub(super) fn page(manifest: &Manifest) -> Result<String> {
	let name = escape(&manifest.name);
	let mut links = String::new();

	for artifact in &manifest.artifacts {
		let (arch, platform) = artifact
			.target
			.split_once('-')
			.context("invalid CLI target")?;

		let os = match platform {
			"apple-darwin" => "macOS",
			"pc-windows-msvc" => "Windows",
			"unknown-linux-gnu" => "Linux (GNU)",
			_ => anyhow::bail!("unsupported CLI platform"),
		};

		let arch = match arch {
			"aarch64" => "ARM64",
			"x86_64" => "x86-64",
			_ => anyhow::bail!("unsupported CLI architecture"),
		};

		let file = escape(&artifact.file);
		writeln!(
			links,
			r#"<li><a href="./{file}" download>{os} {arch}</a> ({size} bytes) · <a href="./{file}.sha256" download>SHA-256</a></li>"#,
			size = artifact.size
		)?;
	}

	Ok(format!(
		r#"<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Download {name} CLI</title>
<main>
<h1>Download {name} CLI v{version}</h1>
<ul>{links}</ul>
<h2>Verify and run</h2>
<p>Verify the <a href="./manifest.json">signed manifest</a> with the Ed25519 public key you obtained from the publisher through a trusted channel. Compare the archive size and SHA-256 with the signed entry for your platform.</p>
<p>Extract the verified tar.gz archive and put the executable on your PATH. Run <code>{name} --help</code> to list commands.</p>
</main>
</html>
"#,
		version = manifest.version
	))
}
