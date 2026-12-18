//! Explicit, credential-free downloads of signed app CLI releases.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use reqwest::{Client, Url};
use ring::{digest, signature};
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::ux::Failure;

const NAME: &str = env!("CARGO_PKG_NAME");
const TARGET: &str = env!("CLI_BUILD_TARGET");

#[derive(Debug, clap::Args)]
pub struct Options {
	/// Check the signed manifest without downloading an archive.
	#[arg(
		long,
		required_unless_present = "download",
		conflicts_with = "download"
	)]
	check: bool,
	/// Save a verified newer archive to a new file. Never install or run it.
	#[arg(long, value_name = "PATH")]
	download: Option<String>,
	/// Use a public HTTPS manifest with archives in the same directory.
	#[arg(long, value_name = "URL")]
	manifest_url: Option<String>,
}

// Match app_cli::release v1 exactly. Field order determines the signed bytes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedRelease {
	manifest: Manifest,
	public_key: String,
	signature: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
	schema_version: u32,
	app: String,
	name: String,
	version: Version,
	artifacts: Vec<Artifact>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
	target: String,
	file: String,
	executable: String,
	size: u64,
	sha256: String,
}

fn verify(bytes: &[u8]) -> Option<(Version, Artifact)> {
	let signed: SignedRelease = serde_json::from_slice(bytes).ok()?;
	let manifest = signed.manifest;

	if manifest.schema_version != 1
		|| manifest.app != APP
		|| manifest.name != NAME
		|| signed.public_key != PUBLIC_KEY
	{
		return None;
	}
	let mut message = b"leptoskit-cli-release-v1\0".to_vec();
	serde_json::to_writer(&mut message, &manifest).ok()?;
	signature::UnparsedPublicKey::new(&signature::ED25519, hex::decode(PUBLIC_KEY).ok()?)
		.verify(&message, &hex::decode(signed.signature).ok()?)
		.ok()?;

	let version = manifest.version;
	let mut matches = manifest
		.artifacts
		.into_iter()
		.filter(|a| a.target == TARGET);
	let artifact = matches.next()?;

	if matches.next().is_some()
		|| artifact.file != format!("{NAME}-v{version}-{TARGET}.tar.gz")
		|| artifact.executable != format!("{NAME}{}", std::env::consts::EXE_SUFFIX)
		|| !(1..=64 * 1024 * 1024).contains(&artifact.size)
		|| artifact.sha256.len() != 64
		|| !artifact
			.sha256
			.bytes()
			.all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
	{
		return None;
	}
	Some((version, artifact))
}

fn manifest_url(raw: &str) -> Result<Url, Failure> {
	let invalid = || {
		Failure::input(
			"Expected a public HTTPS manifest URL without credentials, query or fragment",
		)
	};
	let url = Url::parse(raw).map_err(|_| invalid())?;
	let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));

	if !(url.scheme() == "https" || local && url.scheme() == "http")
		|| !url.username().is_empty()
		|| url.password().is_some()
		|| url.query().is_some()
		|| url.fragment().is_some()
	{
		return Err(invalid());
	}
	Ok(url)
}

async fn fetch(client: &Client, url: Url, limit: u64) -> Result<Vec<u8>, Failure> {
	let failed = || Failure::update("Unable to fetch CLI release");
	let mut response = client.get(url).send().await.map_err(|_| failed())?;

	if response.status() != reqwest::StatusCode::OK
		|| response.content_length().is_some_and(|n| n > limit)
	{
		return Err(failed());
	}
	let mut bytes = Vec::new();

	while let Some(chunk) = response.chunk().await.map_err(|_| failed())? {
		if chunk.len() as u64 > limit - bytes.len() as u64 {
			return Err(failed());
		}

		bytes.extend_from_slice(&chunk);
	}

	Ok(bytes)
}

pub async fn run(options: Options) -> Result<String, Failure> {
	let url = manifest_url(
		options
			.manifest_url
			.as_deref()
			.or(DEFAULT_MANIFEST)
			.ok_or_else(|| Failure::input("Supply --manifest-url for this release host"))?,
	)?;
	let client = Client::builder()
		.no_proxy()
		.redirect(reqwest::redirect::Policy::none())
		.timeout(Duration::from_secs(60))
		.build()
		.map_err(|_| Failure::update("Unable to create download client"))?;
	let (version, artifact) = verify(&fetch(&client, url.clone(), 64 * 1024).await?)
		.ok_or_else(|| Failure::update("Invalid signed CLI release for this app or target"))?;
	let current = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
	let order = version.cmp_precedence(&current);

	if order.is_lt() || (options.download.is_some() && order.is_eq()) {
		return Err(Failure::update(
			"The signed release is not newer than this CLI",
		));
	}

	if let Some(path) = options.download.as_deref().map(Path::new) {
		let exists = || Failure::input("Choose a new file in a writable directory");

		if !matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
			return Err(exists());
		}

		let archive = url
			.join(&artifact.file)
			.map_err(|_| Failure::input("Invalid archive URL"))?;
		let bytes = fetch(&client, archive, artifact.size).await?;

		if bytes.len() as u64 != artifact.size
			|| hex::encode(digest::digest(&digest::SHA256, &bytes)) != artifact.sha256
		{
			return Err(Failure::update("CLI archive verification failed"));
		}
		let mut temp = tempfile::NamedTempFile::new_in(path.parent().ok_or_else(exists)?)
			.map_err(|_| exists())?;
		temp.write_all(&bytes)
			.map_err(|_| Failure::update("Unable to save archive"))?;
		temp.persist_noclobber(path).map_err(|_| exists())?;
	}

	Ok(serde_json::json!({
		"current": current, "version": version, "target": TARGET,
		"available": order.is_gt(), "download": options.download,
	})
	.to_string())
}
