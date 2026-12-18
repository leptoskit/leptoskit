//! Versioned app CLI release format. Verify with a separately trusted public key.

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use flate2::Compression;
use flate2::write::GzEncoder;
use leptoskit_config::cli::SIGNING_KEY_ENV;
use ring::signature;
use ring::signature::Ed25519KeyPair;
use ring::signature::KeyPair;
use serde::Deserialize;
use serde::Serialize;

use super::build::executable;
use super::sha256;

/// File published after all its referenced archives.
pub const FILE: &str = "manifest.json";
const DOMAIN: &[u8] = b"leptoskit-cli-release-v1\0";

/// One signed version. The public key identifies the signer, never the trust root.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedRelease {
	pub manifest: Manifest,
	pub public_key: String,
	pub signature: String,
}

/// Signed data, serialized in declaration order as compact JSON.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
	pub schema_version: u32,
	pub app: String,
	pub name: String,
	pub version: semver::Version,
	pub artifacts: Vec<Artifact>,
}

/// One gzip-compressed tar file beside the manifest.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
	pub target: String,
	pub file: String,
	pub executable: String,
	pub size: u64,
	pub sha256: String,
}

impl Artifact {
	pub(super) fn checksum(&self) -> (String, String) {
		(
			format!("{}.sha256", self.file),
			format!("{}  {}\n", self.sha256, self.file),
		)
	}

	/// Validate the downloaded archive before extraction.
	pub fn verify(&self, bytes: &[u8]) -> Result<()> {
		ensure!(
			bytes.len() as u64 == self.size && sha256(bytes) == self.sha256,
			"CLI archive verification failed for {}",
			self.target
		);
		Ok(())
	}
}

pub(super) fn archive_name(name: &str, version: &semver::Version, target: &str) -> String {
	format!("{name}-v{version}-{target}.tar.gz")
}

impl Manifest {
	fn message(&self) -> Result<Vec<u8>> {
		let mut message = DOMAIN.to_vec();
		serde_json::to_writer(&mut message, self)?;
		Ok(message)
	}

	pub(super) fn sign(self, key: &Ed25519KeyPair) -> Result<SignedRelease> {
		let signature = hex::encode(key.sign(&self.message()?).as_ref());
		Ok(SignedRelease {
			manifest: self,
			public_key: hex::encode(key.public_key().as_ref()),
			signature,
		})
	}
}

impl SignedRelease {
	/// Authenticate the release for this app with a pinned hex Ed25519 public key.
	pub fn verify(&self, app: &str, trusted_key: &str) -> Result<&Manifest> {
		let manifest = &self.manifest;
		ensure!(
			manifest.schema_version == 1 && manifest.app == app && self.public_key == trusted_key,
			"unexpected CLI schema, app or signing key"
		);
		signature::UnparsedPublicKey::new(&signature::ED25519, hex::decode(trusted_key)?)
			.verify(&manifest.message()?, &hex::decode(&self.signature)?)
			.map_err(|_| anyhow::anyhow!("invalid CLI release signature"))?;
		Ok(manifest)
	}
}

pub(super) fn key(dry_run: bool) -> Result<Ed25519KeyPair> {
	let mut seed = [0; 32];

	if dry_run {
		getrandom::fill(&mut seed)
			.map_err(|e| anyhow::anyhow!("creating temporary dry-run key: {e}"))?;
	} else {
		let raw = std::env::var(SIGNING_KEY_ENV).with_context(|| {
			format!("set {SIGNING_KEY_ENV} to a dedicated 32-byte hex Ed25519 seed")
		})?;
		hex::decode_to_slice(raw.trim(), &mut seed)
			.map_err(|_| anyhow::anyhow!("{SIGNING_KEY_ENV} must be 64 hex characters"))?;
	}

	Ed25519KeyPair::from_seed_unchecked(&seed)
		.map_err(|_| anyhow::anyhow!("invalid Ed25519 signing key"))
}

pub(super) fn package(
	manifest: &Manifest,
	target: &str,
	bytes: &[u8],
) -> Result<(Artifact, Vec<u8>)> {
	let executable = executable(&manifest.name, target);
	let mut header = tar::Header::new_gnu();
	header.set_size(bytes.len() as u64);
	header.set_mode(0o755);
	header.set_mtime(0);
	let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
	tar.append_data(&mut header, &executable, bytes)?;
	let archive = tar.into_inner()?.finish()?;
	let artifact = Artifact {
		target: target.to_owned(),
		file: archive_name(&manifest.name, &manifest.version, target),
		executable,
		size: archive.len() as u64,
		sha256: sha256(&archive),
	};
	Ok((artifact, archive))
}
