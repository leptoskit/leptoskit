//! `lk admin`: runs the admin, `leptoskit-admin`, which is installed on its
//! own so that `lk` compiles none of it, nor the analytics service it reads.
//!
//! `lk admin serve …` runs `leptoskit-admin serve …` with the same
//! arguments, and tells it to run this `lk` for deployments.

use std::ffi::OsStr;
use std::ffi::OsString;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;

/// The admin's binary.
const ADMIN: &str = "leptoskit-admin";

/// The admin binary to run, instead of finding one.
const ADMIN_ENV: &str = "LEPTOSKIT_ADMIN";

/// Where the admin finds the `lk` its deployment worker runs.
const LK_ENV: &str = "LEPTOSKIT_CLI";

/// Runs the admin with `args`, such as `serve --project …`.
pub fn run(args: &[OsString]) -> Result<()> {
	let lk = std::env::current_exe()?;
	let admin = find(
		&lk,
		std::env::var_os(ADMIN_ENV).as_deref(),
		std::env::var_os("PATH").as_deref(),
	)?
	.with_context(|| {
		format!(
			"the admin is installed on its own, so `lk` doesn't carry it. Install the version \
			 that matches this `lk`:\n\n    cargo install leptoskit_admin --version {} \
			 --locked\n\nthen run `lk admin` again, or set {ADMIN_ENV} to its path",
			env!("CARGO_PKG_VERSION")
		)
	})?;
	let mut command = std::process::Command::new(&admin);
	command.args(args).env(LK_ENV, &lk);

	#[cfg(unix)]
	{
		use std::os::unix::process::CommandExt as _;

		// Only returns when the admin couldn't start.
		let error = command.exec();
		Err(error).with_context(|| format!("could not run {}", admin.display()))
	}

	#[cfg(not(unix))]
	{
		let status = command
			.status()
			.with_context(|| format!("could not run {}", admin.display()))?;

		if !status.success() {
			std::process::exit(status.code().unwrap_or(1));
		}

		Ok(())
	}
}

/// The admin binary: `admin_env` when set, else `leptoskit-admin` beside
/// `lk` (where `cargo install` puts both), else on `path`, a `PATH` value.
fn find(lk: &Path, admin_env: Option<&OsStr>, path: Option<&OsStr>) -> Result<Option<PathBuf>> {
	if let Some(named) = admin_env.filter(|named| !named.is_empty()) {
		let named = PathBuf::from(named);
		anyhow::ensure!(
			named.is_file(),
			"{ADMIN_ENV} is `{}`, which isn't a file",
			named.display()
		);

		return Ok(Some(named));
	}

	let name = Path::new(ADMIN).with_extension(std::env::consts::EXE_EXTENSION);
	let beside = lk.parent().map(|directory| directory.join(&name));

	Ok(beside
		.into_iter()
		.chain(
			path.into_iter()
				.flat_map(std::env::split_paths)
				.map(|directory| directory.join(&name)),
		)
		.find(|candidate| candidate.is_file()))
}

#[cfg(test)]
mod tests {
	use std::ffi::OsStr;
	use std::path::Path;
	use std::path::PathBuf;

	use clap::Parser as _;

	use super::find;
	use crate::cli::Cli;
	use crate::cli::Command;

	fn binary(directory: &Path, name: &str) -> PathBuf {
		let path = directory
			.join(name)
			.with_extension(std::env::consts::EXE_EXTENSION);
		std::fs::write(&path, "").unwrap();
		path
	}

	#[test]
	fn the_admin_s_arguments_pass_through_untouched() {
		let Command::Admin { args } = Cli::try_parse_from([
			"lk",
			"admin",
			"serve",
			"--project",
			"notes",
			"--notifications-url",
			"http://10.0.0.2:3120",
			"--help",
		])
		.unwrap()
		.command
		else {
			panic!("`lk admin` is the admin command");
		};
		assert_eq!(
			args,
			[
				"serve",
				"--project",
				"notes",
				"--notifications-url",
				"http://10.0.0.2:3120",
				"--help"
			]
		);
	}

	#[test]
	fn the_admin_is_found_beside_lk_before_the_path() {
		let installed = tempfile::tempdir().unwrap();
		let elsewhere = tempfile::tempdir().unwrap();
		let lk = binary(installed.path(), "lk");
		let beside = binary(installed.path(), "leptoskit-admin");
		let on_path = binary(elsewhere.path(), "leptoskit-admin");
		let path = elsewhere.path().as_os_str();

		assert_eq!(find(&lk, None, Some(path)).unwrap(), Some(beside.clone()));

		std::fs::remove_file(&beside).unwrap();
		assert_eq!(find(&lk, None, Some(path)).unwrap(), Some(on_path));
		assert_eq!(find(&lk, None, None).unwrap(), None);
	}

	#[test]
	fn a_named_admin_wins_and_must_exist() {
		let installed = tempfile::tempdir().unwrap();
		let lk = binary(installed.path(), "lk");
		binary(installed.path(), "leptoskit-admin");
		let named = binary(installed.path(), "my-admin");

		assert_eq!(
			find(&lk, Some(named.as_os_str()), None).unwrap(),
			Some(named)
		);
		let missing = installed.path().join("missing");
		let error = find(&lk, Some(missing.as_os_str()), None).unwrap_err();
		assert!(error.to_string().contains("isn't a file"), "{error}");
		// An empty variable is unset.
		assert!(find(&lk, Some(OsStr::new("")), None).unwrap().is_some());
	}
}
