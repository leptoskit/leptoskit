//! Running `rustfmt` directly against a located toolchain binary.

use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

use crate::config::Settings;
use crate::engine::Stats;
use crate::error::FormatError;

/// The environment variable naming a rustfmt binary to use instead of
/// looking one up for the configured toolchain.
pub const RUSTFMT_ENV: &str = "LEPTOSKIT_RUSTFMT";

/// A located rustfmt binary.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Rustfmt {
	program: PathBuf,
	/// `+toolchain` for rustup's proxy, when the binary could not be found
	/// directly.
	toolchain: Option<String>,
	/// Retained for API compatibility.
	concurrent: bool,
}

impl Rustfmt {
	/// A specific rustfmt binary.
	pub fn at(program: impl Into<PathBuf>) -> Self {
		Self {
			program: program.into(),
			toolchain: None,
			concurrent: false,
		}
	}

	/// Retained for API compatibility; formatting runs a single `rustfmt`
	/// process per file.
	#[must_use]
	pub fn concurrent(mut self, concurrent: bool) -> Self {
		self.concurrent = concurrent;
		self
	}

	/// Finds rustfmt for a rustup toolchain such as `stable`.
	///
	/// [`RUSTFMT_ENV`] wins when set, and an empty toolchain means whatever
	/// `rustfmt` is on the `PATH`. Otherwise the toolchain's own binary is
	/// used, found in rustup's toolchain directory, so each run skips the
	/// rustup proxy and its startup cost.
	///
	/// # Errors
	///
	/// Returns [`FormatError::RustfmtMissing`] when the toolchain has no
	/// rustfmt.
	pub fn locate(toolchain: &str) -> Result<Self, FormatError> {
		if let Some(program) = std::env::var_os(RUSTFMT_ENV) {
			return Ok(Self::at(program));
		}

		if toolchain.is_empty() {
			return Ok(Self::at("rustfmt"));
		}

		let rustup_home = std::env::var_os("RUSTUP_HOME")
			.map(PathBuf::from)
			.or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".rustup")));

		if let Some(program) = rustup_home.and_then(|home| toolchain_binary(&home, toolchain)) {
			return Ok(Self::at(program));
		}

		let output = Command::new("rustup")
			.args(["which", "--toolchain", toolchain, "rustfmt"])
			.output();

		match output {
			Ok(output) if output.status.success() => {
				let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
				Ok(Self::at(path))
			}

			Ok(output) => Err(FormatError::RustfmtMissing {
				toolchain: toolchain.to_owned(),
				message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
			}),
			// No rustup: the toolchain cannot be chosen, so use what is there.
			Err(_) => Ok(Self::at("rustfmt")),
		}
	}

	/// The binary this runs.
	#[must_use]
	pub fn program(&self) -> &Path {
		&self.program
	}

	/// What decides the output: the binary and the toolchain it runs.
	pub(crate) fn identity(&self) -> (&Path, Option<&str>) {
		(&self.program, self.toolchain.as_deref())
	}

	/// Formats `input` with the file's settings.
	pub(crate) fn run(
		&self,
		input: &str,
		settings: &Settings,
		stats: &mut Stats,
	) -> Result<String, String> {
		let started = std::time::Instant::now();
		let result = self.spawn(input, settings);
		stats.rustfmt_runs += 1;
		stats.rustfmt += started.elapsed();
		result
	}

	fn spawn(&self, input: &str, settings: &Settings) -> Result<String, String> {
		let mut command = Command::new(&self.program);

		if let Some(toolchain) = &self.toolchain {
			command.arg(format!("+{toolchain}"));
		}

		command
			.args(["--emit", "stdout", "--edition", &settings.edition])
			.args(["--config", "newline_style=Unix"]);

		if let Some(config) = &settings.rustfmt_config {
			command.arg("--config-path").arg(config);
		}

		if settings.directory.is_dir() {
			command.current_dir(&settings.directory);
		}

		let mut child = command
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.spawn()
			.map_err(|error| format!("could not run {}: {error}", self.program.display()))?;
		let mut stdin = child.stdin.take().ok_or("rustfmt has no stdin")?;
		let input = input.to_owned();
		let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
		let output = child
			.wait_with_output()
			.map_err(|error| format!("rustfmt did not finish: {error}"))?;
		let written = writer
			.join()
			.map_err(|_| "writing to rustfmt panicked".to_owned())?;

		if !output.status.success() {
			return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
		}

		written.map_err(|error| format!("could not write to rustfmt: {error}"))?;
		String::from_utf8(output.stdout)
			.map_err(|error| format!("rustfmt wrote invalid UTF-8: {error}"))
	}
}

/// The rustfmt binary of a rustup toolchain, when exactly one toolchain
/// installed in rustup's `home` matches this host.
fn toolchain_binary(home: &Path, toolchain: &str) -> Option<PathBuf> {
	let binary = if cfg!(windows) {
		"rustfmt.exe"
	} else {
		"rustfmt"
	};

	let prefix = format!("{toolchain}-{}-", std::env::consts::ARCH);

	let os = match std::env::consts::OS {
		"macos" => "apple-darwin",
		"windows" => "pc-windows",
		other => other,
	};

	let mut matches = std::fs::read_dir(home.join("toolchains"))
		.ok()?
		.filter_map(Result::ok)
		.filter(|entry| {
			entry
				.file_name()
				.to_str()
				.is_some_and(|name| name.starts_with(&prefix) && name.contains(os))
		})
		.map(|entry| entry.path().join("bin").join(binary))
		.filter(|path| path.is_file());
	let found = matches.next()?;
	matches.next().is_none().then_some(found)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn finds_the_toolchain_binary_for_this_host() {
		let home =
			std::env::temp_dir().join(format!("leptoskit-fmt-rustup-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&home);
		let binary = if cfg!(windows) {
			"rustfmt.exe"
		} else {
			"rustfmt"
		};

		let os = match std::env::consts::OS {
			"macos" => "apple-darwin",
			"windows" => "pc-windows-msvc",
			other => other,
		};

		let install = |name: &str| {
			let bin = home.join("toolchains").join(name).join("bin");
			std::fs::create_dir_all(&bin).expect("toolchain dir");
			std::fs::write(bin.join(binary), "").expect("binary");
			bin.join(binary)
		};
		let arch = std::env::consts::ARCH;

		assert_eq!(toolchain_binary(&home, "nightly"), None);
		let nightly = install(&format!("nightly-{arch}-{os}"));
		install(&format!("nightly-2026-01-01-{arch}-{os}"));
		install(&format!("stable-{arch}-{os}"));
		assert_eq!(toolchain_binary(&home, "nightly"), Some(nightly));
		// Two matches are ambiguous: rustup decides instead.
		install(&format!("stable-{arch}-{os}-other"));
		assert_eq!(toolchain_binary(&home, "stable"), None);
		std::fs::remove_dir_all(&home).expect("clean up");
	}
}
