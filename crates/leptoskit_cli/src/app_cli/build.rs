//! Cargo owns the target directory. Only its reported executable is exported.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_rpc_codegen::Generated;
use object::Architecture;
use object::BinaryFormat;
use object::Object;
use object::ObjectKind;
use serde::Deserialize;
use serde::Serialize;
use tempfile::NamedTempFile;

use super::commands::Crate;
use super::directory;
use super::sha256;
use super::write_once;
use crate::cargo_messages;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Receipt {
	target: String,
	executable: String,
	source_sha256: String,
	binary_sha256: String,
}

pub(super) struct Project<'a> {
	name: &'a str,
	output: &'a Path,
	source: PathBuf,
	digest: String,
	/// The app's own commands, when it has any.
	pub(super) commands: Option<Crate>,
}

pub(super) fn executable(name: &str, target: &str) -> String {
	if target.ends_with("-windows-msvc") {
		format!("{name}.exe")
	} else {
		name.to_owned()
	}
}

impl<'a> Project<'a> {
	pub(super) fn new(name: &'a str, generated: &Generated, output: &'a Path) -> Result<Self> {
		// Hash the generator's portable paths and actual contents. Never merge
		// old modules or a previously edited manifest into a fresh build.
		let files = generated
			.files
			.iter()
			.map(|file| {
				(
					file.path.to_string_lossy().replace('\\', "/"),
					&file.contents,
				)
			})
			.collect::<Vec<_>>();
		let digest = sha256(&serde_json::to_vec(&files)?);
		let source = directory(&directory(output, "projects")?, &digest)?;

		for (file, contents) in files {
			let mut parent = source.clone();
			let mut parts = file.split('/').peekable();

			while let Some(part) = parts.next() {
				if parts.peek().is_some() {
					parent = directory(&parent, part)?;
				} else {
					write_once(&parent.join(part), contents.as_bytes())?;
				}
			}
		}

		Ok(Self {
			name,
			output,
			source,
			digest,
			commands: None,
		})
	}

	fn receipt(&self, target: &str, bytes: &[u8]) -> Receipt {
		Receipt {
			target: target.to_owned(),
			executable: executable(self.name, target),
			source_sha256: self.digest.clone(),
			binary_sha256: sha256(bytes),
		}
	}

	/// Cargo may build several binaries, so match the executable to both the manifest and target.
	pub(super) fn compile(&self, target: &str) -> Result<Vec<u8>> {
		let output = Command::new("cargo")
			.current_dir(&self.source)
			.args([
				"build",
				"--release",
				"--target",
				target,
				"--bin",
				self.name,
				"--message-format=json-render-diagnostics",
			])
			.env_remove(leptoskit_config::cli::SIGNING_KEY_ENV)
			.stderr(std::process::Stdio::inherit())
			.output()
			.context("running cargo build for the app CLI")?;
		let mut artifact = None;
		let manifest = self.source.join("Cargo.toml").canonicalize()?;
		cargo_messages::stream(output.stdout.as_slice(), |message| {
			if message.reason == "compiler-artifact"
				&& message
					.target
					.as_ref()
					.is_some_and(|t| t.kind.iter().any(|k| k == "bin"))
				&& message
					.manifest_path
					.as_ref()
					.and_then(|p| p.canonicalize().ok())
					.as_ref() == Some(&manifest)
				&& let Some(path) = &message.executable
			{
				artifact = Some(path.clone());
			}
		})?;
		ensure!(
			output.status.success(),
			"cargo build --release failed for {target} ({})",
			output.status
		);
		let artifact = artifact.context("Cargo reported no executable for the generated CLI")?;
		let bytes =
			fs::read(&artifact).with_context(|| format!("reading {}", artifact.display()))?;

		verify_target(&bytes, target)?;

		if let Some(commands) = &self.commands {
			commands.check(&artifact, target)?;
		}

		let dir = directory(&directory(self.output, "bin")?, target)?;
		let receipt = self.receipt(target, &bytes);
		let binary = dir.join(&receipt.executable);
		let metadata = dir.join(format!("{}.build.json", self.name));

		if metadata.try_exists()? || binary.try_exists()? {
			ensure!(
				metadata.symlink_metadata()?.is_file() && binary.symlink_metadata()?.is_file(),
				"refusing to overwrite unmanaged output in {}",
				dir.display()
			);
			let old: Receipt = serde_json::from_slice(&fs::read(&metadata)?)?;
			ensure!(
				old.target == target
					&& old.executable == receipt.executable
					&& old.binary_sha256 == sha256(&fs::read(&binary)?),
				"refusing to overwrite a changed CLI at {}",
				binary.display()
			);
		}

		let mut file = NamedTempFile::new_in(&dir)?;
		file.write_all(&bytes)?;
		file.as_file()
			.set_permissions(artifact.metadata()?.permissions())?;
		file.persist(&binary)?;
		let mut record = NamedTempFile::new_in(&dir)?;
		serde_json::to_writer(&mut record, &receipt)?;
		record.persist(metadata)?;
		println!("Built {}", binary.display());

		Ok(bytes)
	}

	pub(super) fn import(&self, artifacts: &Path, target: &str) -> Result<Vec<u8>> {
		let dir = artifacts.join(target);
		let receipt: Receipt = serde_json::from_slice(
			&fs::read(dir.join(format!("{}.build.json", self.name)))
				.with_context(|| format!("missing build receipt for {target}"))?,
		)?;
		let path = dir.join(executable(self.name, target));
		ensure!(
			path.symlink_metadata()?.is_file(),
			"expected a regular executable for {target}"
		);
		let bytes = fs::read(path)?;
		ensure!(
			receipt == self.receipt(target, &bytes),
			"stale or mismatched CLI build for {target}"
		);
		verify_target(&bytes, target)?;
		Ok(bytes)
	}
}

/// A copied receipt alone cannot establish the architecture of an imported binary.
pub(super) fn verify_target(bytes: &[u8], target: &str) -> Result<()> {
	let file = object::File::parse(bytes).context("invalid CLI executable")?;
	let arch = if target.starts_with("aarch64-") {
		Architecture::Aarch64
	} else {
		Architecture::X86_64
	};
	let format = if target.ends_with("-windows-msvc") {
		BinaryFormat::Pe
	} else if target.ends_with("-apple-darwin") {
		BinaryFormat::MachO
	} else {
		BinaryFormat::Elf
	};

	let pie =
		format == BinaryFormat::Elf && file.kind() == ObjectKind::Dynamic && file.entry() != 0;
	ensure!(
		file.is_64()
			&& file.is_little_endian()
			&& file.architecture() == arch
			&& file.format() == format
			&& (file.kind() == ObjectKind::Executable || pie),
		"expected a {target} executable, got {:?} {:?} {:?}",
		file.format(),
		file.architecture(),
		file.kind()
	);
	Ok(())
}
