//! The app's hand-written commands, from the crate that `cli.commands` names.

use std::fs;
use std::path::Component;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_config::CliConfig;
use leptoskit_config::cli::SIGNING_KEY_ENV;
use leptoskit_rpc_codegen::CliCommands;

/// The way from `.leptoskit/cli/projects/<digest>` back to the project root.
const TO_ROOT: &str = "../../../..";

/// A crate of commands to build into the app CLI.
#[derive(Debug)]
pub(super) struct Crate {
	package: String,
	/// Relative to the generated crate, so the sources, and their digest, are the same on every
	/// machine that builds a release.
	path: String,
}

impl Crate {
	pub(super) fn load(root: &Path, config: &CliConfig) -> Result<Option<Self>> {
		let Some(directory) = &config.commands else {
			return Ok(None);
		};
		let file = root.join(directory).join("Cargo.toml");
		let manifest: toml::Table = fs::read_to_string(&file)
			.with_context(|| {
				format!(
					"cli.commands must name a crate, but {} can't be read",
					file.display()
				)
			})?
			.parse()
			.with_context(|| format!("reading {}", file.display()))?;
		let package = manifest
			.get("package")
			.and_then(|package| package.get("name")?.as_str())
			.with_context(|| {
				format!(
					"cli.commands must name a crate, but {} has no package name",
					file.display()
				)
			})?;
		let mut path = TO_ROOT.to_owned();

		for part in directory.components() {
			if part != Component::CurDir {
				path.push('/');
				path.push_str(
					part.as_os_str()
						.to_str()
						.context("cli.commands is not UTF-8")?,
				);
			}
		}

		Ok(Some(Self {
			package: package.to_owned(),
			path,
		}))
	}

	pub(super) fn dependency(&self) -> CliCommands<'_> {
		CliCommands {
			package: &self.package,
			path: &self.path,
		}
	}

	/// Clap only sees a clash between two commands once the program runs. Completions walk every
	/// command there is, so one run here finds what a user would otherwise be the first to hit.
	/// Another platform's build is checked by the machine that can run it.
	pub(super) fn check(&self, program: &Path, target: &str) -> Result<()> {
		if crate::wasm::host_target_triple() != Some(target) {
			return Ok(());
		}

		let output = Command::new(program)
			.args(["completions", "bash"])
			.env_remove(SIGNING_KEY_ENV)
			.stdin(Stdio::null())
			.output()
			.with_context(|| format!("running {}", program.display()))?;
		ensure!(
			output.status.success(),
			"the commands of `{}` don't fit with the generated ones:\n{}",
			self.package,
			String::from_utf8_lossy(&output.stderr).trim()
		);
		Ok(())
	}
}
