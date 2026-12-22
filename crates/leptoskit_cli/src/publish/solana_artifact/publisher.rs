//! A permanent per-package/build claim. A crash, uncertain effect or invalid
//! response leaves it closed. Only a verified interruption can
//! issue a single-use resume receipt.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::DirBuilderExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Output;
use std::process::Stdio;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use leptoskit_db::base58;
use ring::signature::Ed25519KeyPair;
use ring::signature::KeyPair as _;
use serde::Deserialize;
use sha2::Digest as _;
use sha2::Sha256;

use super::Delivery;
use super::Release;
use super::address;
use super::digest;
use super::verified_copy;
use crate::native::signing::write_private;
use crate::publish::Secret;

// Build solana_kit_dapp_publisher_cli --locked from this revision. Each runner
// must pin its executable digest independently of the APK job in a protected lock.
const PUBLISHER_REVISION: &str = "4dea5e9f7c72e028e1b609fb17b89223163dbb4d";
const PUBLISHER_VERSION: &str = "0.1.5";

impl Delivery {
	pub(super) fn publish(
		&self,
		dir: &Path,
		credentials: impl FnOnce() -> Result<(Secret, Secret)>,
	) -> Result<()> {
		ensure!(
			self.submit
				&& !self.preflight
				&& self.first_listing_confirmed
				&& self.kyb_confirmed
				&& self.wallet_funded
				&& self.spend_approved
				&& self.app_nft_confirmed
				&& self.release_approved
				&& self.public_on_approval_confirmed,
			"missing explicit Solana review approvals"
		);
		ensure!(
			self.publisher_revision.as_deref() == Some(PUBLISHER_REVISION)
				&& self.publisher_version.as_deref() == Some(PUBLISHER_VERSION),
			"unapproved publisher revision or version"
		);
		let state = self
			.state_dir
			.as_deref()
			.context("missing persistent state directory")?;
		ensure!(state.is_absolute(), "expected absolute state directory");
		private_directory(state)?;
		let source = self.publisher_bin.as_deref().context("missing publisher")?;
		ensure!(source.is_absolute(), "expected absolute publisher path");
		let binary = dir.join("solana-kit-publisher");
		verified_copy(
			source,
			&binary,
			self.publisher_sha256
				.as_deref()
				.context("missing publisher digest")?,
		)?;
		fs::set_permissions(&binary, fs::Permissions::from_mode(0o500))?;
		check_binary(&binary, dir)?;

		let expected = dir.join("expected.json");
		write_private(&expected, &serde_json::to_vec(&self.release)?)?;
		let wallet = dir.join("wallet.json");
		let (key, pair) = credentials()?;
		self.release.credentials(&key, &pair, &wallet)?;
		let claim = Claim::acquire(state, self)?;
		let mut command = isolated(&binary, &claim.dir);
		let previous = claim.start(self.resume, &self.release)?;

		if let Some(checkpoint) = &previous {
			command.args(["resume", "--session-id", &checkpoint.strict.publication_id]);
		} else {
			command
				.arg("--apk-file")
				.arg(dir.join("release.apk"))
				.args([
					"--whats-new",
					&self.whats_new,
					"--idempotency-key",
					&claim.key,
				]);
		}

		command
			.arg("--expect-release")
			.arg(expected)
			.arg("--keypair")
			.arg(wallet)
			.arg("--api-key-stdin");
		let output = invoke(&mut command, &key)?;
		claim.finish(&output, previous.as_ref(), &self.release)
	}
}

fn isolated(binary: &Path, dir: &Path) -> Command {
	let mut cmd = Command::new(binary);
	cmd.env_clear().current_dir(dir);
	cmd
}

fn check_binary(binary: &Path, dir: &Path) -> Result<()> {
	let output = isolated(binary, dir).arg("--version").output()?;
	ensure!(
		output.status.success()
			&& output.stderr.is_empty()
			&& output.stdout == format!("solana-kit-publisher {PUBLISHER_VERSION}\n").as_bytes(),
		"unexpected solana-kit-publisher version"
	);
	let help = isolated(binary, dir).arg("--help").output()?;
	ensure!(
		help.status.success()
			&& help.stderr.is_empty()
			&& std::str::from_utf8(&help.stdout)?.lines().any(|line| line
				.split_whitespace()
				.next() == Some(
				"--expect-release"
			)),
		"publisher lacks --expect-release"
	);
	Ok(())
}

impl Release {
	fn credentials(&self, api: &Secret, wallet: &Secret, target: &Path) -> Result<()> {
		ensure!(
			!api.expose().is_empty() && api.expose().bytes().all(|b| b.is_ascii_graphic()),
			"invalid publisher API key"
		);
		let bytes: Vec<u8> = serde_json::from_str(wallet.expose())
			.map_err(|_| anyhow::anyhow!("invalid wallet JSON"))?;
		ensure!(bytes.len() == 64, "expected 64 wallet bytes");
		let signer = Ed25519KeyPair::from_seed_and_public_key(&bytes[..32], &bytes[32..])
			.map_err(|_| anyhow::anyhow!("invalid publisher keypair"))?;
		ensure!(
			base58::encode(signer.public_key().as_ref()) == self.publisher,
			"wrong publisher wallet"
		);
		write_private(target, wallet.expose().as_bytes())?;
		ensure!(
			fs::metadata(target)?.mode() & 0o777 == 0o600,
			"wallet must be private"
		);
		Ok(())
	}

	fn check_summary(&self, output: &Output, confirmed_mint: Option<&str>) -> Result<()> {
		let summary = std::str::from_utf8(&output.stdout)?;
		let mut lines = summary.lines();
		let invalid = "unconfirmed store submission, reconcile before continuing";
		ensure!(
			output.stderr.is_empty() && lines.next() == Some("This app is now in review."),
			invalid
		);
		let mint = lines
			.next()
			.and_then(|line| line.strip_prefix("Release mint address: "))
			.context(invalid)?;
		ensure!(
			Some(mint) == confirmed_mint
				&& address(mint)
				&& mint != self.app_mint
				&& mint != self.publisher
				&& lines
					.next()
					.and_then(|line| line.strip_prefix("Collection mint address: "))
					== Some(&self.app_mint)
				&& lines
					.next()
					.is_none_or(|line| line.strip_prefix("Ticket ID: ").is_some_and(identifier))
				&& lines.next().is_none(),
			invalid
		);
		Ok(())
	}
}

fn invoke(cmd: &mut Command, key: &Secret) -> Result<Output> {
	let mut child = cmd
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()?;
	let sent = child
		.stdin
		.take()
		.context("missing publisher input")?
		.write_all(key.expose().as_bytes());
	let output = child.wait_with_output()?;
	sent.context("could not deliver publisher credentials")?;
	Ok(output)
}

fn private_directory(path: &Path) -> Result<()> {
	let meta = path.symlink_metadata()?;
	ensure!(
		meta.is_dir()
			&& meta.uid() == rustix::process::geteuid().as_raw()
			&& meta.mode() & 0o777 == 0o700,
		"expected a private 0700 directory owned by the runner"
	);
	Ok(())
}

fn persist(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
	let path = dir.join(name);
	write_private(&path, bytes)?;
	fs::File::open(path)?.sync_all()?;
	fs::File::open(dir)?.sync_all()?;
	Ok(())
}

struct Claim {
	dir: PathBuf,
	key: String,
	lock: fs::File,
}

impl Claim {
	fn acquire(state: &Path, delivery: &Delivery) -> Result<Self> {
		let release = &delivery.release;
		let identity = format!("{}:{}", release.package, release.version_code);
		let dir = state.join(hex::encode(Sha256::digest(identity)));
		let inputs = serde_json::to_vec(&(
			release,
			&delivery.whats_new,
			&delivery.play_upload_sha256,
			&delivery.play_app_signing_sha256,
			&delivery.publisher_sha256,
			&delivery.publisher_revision,
			&delivery.publisher_version,
		))?;
		let key = hex::encode(Sha256::digest(inputs));

		if !delivery.resume {
			fs::DirBuilder::new()
				.mode(0o700)
				.create(&dir)
				.context("cannot claim release, never restart an existing publication")?;
			fs::File::open(state)?.sync_all()?;
		}

		private_directory(&dir)?;
		let lock = fs::File::open(&dir)?;
		lock.try_lock().context("publication in progress")?;
		let checkpoint = dir.join(".solana-kit-publisher");

		if delivery.resume {
			private_directory(&checkpoint)?;
			ensure!(
				fs::read(dir.join("claim"))? == key.as_bytes(),
				"release differs from original claim"
			);
		} else {
			fs::DirBuilder::new().mode(0o700).create(checkpoint)?;
			persist(&dir, "claim", key.as_bytes())?;
		}

		Ok(Self { dir, key, lock })
	}

	fn read_record(&self, name: &str) -> Result<Vec<u8>> {
		let path = self.dir.join(".solana-kit-publisher").join(name);
		let meta = path.symlink_metadata()?;
		ensure!(
			meta.is_file() && meta.nlink() == 1 && meta.len() <= 1024 * 1024,
			"invalid checkpoint file"
		);
		let bytes = fs::read(path)?;
		ensure!(
			bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{'),
			"expected checkpoint object"
		);
		Ok(bytes)
	}

	fn checkpoint(&self, release: &Release) -> Result<Recovery> {
		let workflow = self.read_record("checkpoint.json")?;
		let receipt = self.read_record("strict.json")?;
		let record: Checkpoint = serde_json::from_slice(&workflow).map_err(|_| {
			anyhow::anyhow!("invalid or pending checkpoint, reconcile the publication")
		})?;
		let strict: Strict = serde_json::from_slice(&receipt)
			.map_err(|_| anyhow::anyhow!("missing or malformed strict receipt"))?;
		ensure!(
			record.version == 1
				&& record.idempotency_key == self.key
				&& url::Url::parse(&record.metadata_uri)
					.is_ok_and(|uri| uri.scheme() == "https" && uri.has_host())
				&& digest(&record.input_hash).is_ok()
				&& identifier(&record.ingestion_id)
				&& !record.deleted
				&& !record.preserved_submitted
				&& identifier(&record.release_id)
				&& identifier(&record.publication_id)
				&& record.release_id == strict.release_id
				&& record.publication_id == strict.publication_id
				&& strict.expected == *release,
			"unrecognized publication checkpoint"
		);
		strict.validate()?;
		let hash = Sha256::new()
			.chain_update(Sha256::digest(workflow))
			.chain_update(Sha256::digest(receipt))
			.finalize()
			.into();
		Ok(Recovery {
			record,
			strict,
			hash,
		})
	}

	fn start(&self, resume: bool, release: &Release) -> Result<Option<Recovery>> {
		if !resume {
			return Ok(None);
		}

		ensure!(
			!self.dir.join("submitted").try_exists()?,
			"already submitted"
		);
		let receipt = self.dir.join("resumable");
		let hash = fs::read(&receipt)
			.context("no acknowledged interruption, reconcile the publication")?;
		let prior = self.checkpoint(release)?;
		ensure!(
			hash == prior.hash && prior.strict.minimum_stage != Stage::Submitted,
			"checkpoint changed since interruption"
		);
		fs::remove_file(receipt)?;

		self.lock.sync_all()?;
		Ok(Some(prior))
	}

	fn finish(
		&self,
		output: &Output,
		previous: Option<&Recovery>,
		release: &Release,
	) -> Result<()> {
		let current = self
			.checkpoint(release)
			.context("cannot confirm publisher state, reconcile the publication")?;
		let strict = &current.strict;

		if let Some(old) = previous {
			ensure!(
				old.record.ingestion_id == current.record.ingestion_id
					&& old.record.input_hash == current.record.input_hash
					&& old.record.metadata_uri == current.record.metadata_uri
					&& old.strict.release_id == strict.release_id
					&& old.strict.publication_id == strict.publication_id
					&& (old.strict.mint.is_none() || old.strict.mint == strict.mint),
				"publication identity changed"
			);
		}

		if output.status.success() {
			ensure!(strict.submitted, "store submission was not acknowledged");
			release.check_summary(output, strict.mint.as_deref())?;

			return persist(&self.dir, "submitted", &current.hash);
		}

		// Both files must be unchanged on resume. The native guard checks the
		// portal against the recorded stage and signature before advancing.
		if previous.is_none() && strict.can_resume(output) {
			persist(&self.dir, "resumable", &current.hash)?;
			bail!("acknowledged interruption, use --submit --resume with identical inputs");
		}

		bail!("publisher outcome uncertain, reconcile before any further action")
	}
}

fn identifier(value: &str) -> bool {
	!value.is_empty()
		&& value.len() <= 256
		&& !value.starts_with('-')
		&& value
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

// Require explicit null pending fields. Missing, unknown and duplicate fields
// fail closed. The publisher validates upload receipts and backend identities.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
	version: u8,
	idempotency_key: String,
	input_hash: String,
	ingestion_id: String,
	release_id: String,
	publication_id: String,
	deleted: bool,
	preserved_submitted: bool,
	#[serde(rename = "pending")]
	_pending: (),
	#[serde(rename = "pending_upload")]
	_pending_upload: (),
	#[serde(rename = "uploads")]
	_uploads: Vec<serde::de::IgnoredAny>,
	metadata_uri: String,
	#[serde(rename = "updated_on")]
	_updated_on: String,
}

struct Recovery {
	record: Checkpoint,
	strict: Strict,
	hash: [u8; 32],
}

#[derive(Deserialize, PartialEq, Eq)]
enum Stage {
	PreparedForMint,
	MintSubmitted,
	MintSaved,
	VerificationSubmitted,
	Verified,
	Attested,
	Submitted,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Strict {
	expected: Release,
	release_id: String,
	publication_id: String,
	minimum_stage: Stage,
	#[serde(deserialize_with = "Deserialize::deserialize")]
	mint: Option<String>,
	#[serde(deserialize_with = "Deserialize::deserialize")]
	signature: Option<String>,
	submitted: bool,
}

impl Strict {
	fn validate(&self) -> Result<()> {
		let has_mint = self.mint.as_deref().is_some_and(address);
		let has_signature = self
			.signature
			.as_deref()
			.is_some_and(|s| base58::decode_exact::<64>(s).is_some());
		ensure!(
			(!self.submitted || self.minimum_stage == Stage::Submitted)
				&& match self.minimum_stage {
					Stage::PreparedForMint =>
						(self.mint.is_none() || has_mint) && self.signature.is_none(),
					Stage::Submitted => has_mint && self.signature.is_none(),
					_ => has_mint && has_signature,
				},
			"invalid strict publication receipt"
		);
		Ok(())
	}

	fn can_resume(&self, output: &Output) -> bool {
		if output.status.code() != Some(1) || !output.stdout.is_empty() {
			return false;
		}

		match self.minimum_stage {
			Stage::Submitted => false,
			Stage::PreparedForMint => output
				.stderr
				.starts_with(b"Error: release mint preparation failed: "),
			_ => {
				output
					.stderr
					.starts_with(b"Error: publication refresh failed: ")
					|| output.stderr == b"Error: publication did not advance to the next stage\n"
			}
		}
	}
}
