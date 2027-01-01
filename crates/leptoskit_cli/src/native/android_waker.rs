//! Android debug host wake-ups on Apple Silicon.

use std::ffi::OsString;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use super::Target;

const TRIPLE: &str = "aarch64-linux-android";
pub(super) const PIPE: &str = "mio_unsupported_force_waker_pipe";

// On macOS apksim, an unread edge-triggered eventfd only wakes Tokio once.
// Remove mio's unsupported pipe override when apksim delivers subsequent edges.
pub(super) fn configure(
	command: &mut Command,
	target: Target,
	release: bool,
	host: &str,
	variable: impl Fn(&str) -> Option<OsString>,
) -> Result<(), &'static str> {
	if release || host != "aarch64-apple-darwin" || target.rust() != TRIPLE {
		return Ok(());
	}

	for name in ["CARGO_ENCODED_RUSTFLAGS", "RUSTFLAGS"] {
		if let Some(flags) = variable(name) {
			return already_set(&flags.to_string_lossy(), name);
		}
	}

	let root = command.get_current_dir().unwrap_or(Path::new("."));
	let home = variable("CARGO_HOME")
		.map(|path| root.join(path))
		.or_else(|| variable("HOME").map(|path| PathBuf::from(path).join(".cargo")));
	let mut build_flags =
		variable("CARGO_BUILD_RUSTFLAGS").map(|s| s.to_string_lossy().into_owned());
	let mut target_flags = variable("CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS")
		.is_some_and(|flags| !flags.is_empty());

	// Cargo concatenates target arrays and target environment flags. An array
	// conflicts with a string at the same key, and target flags replace build flags.
	for directory in root.ancestors().map(|path| path.join(".cargo")).chain(home) {
		let Some(config) = cargo_config(&directory)? else {
			continue;
		};

		if let Some(flags) = config
			.get("target")
			.and_then(|table| table.get(TRIPLE))
			.and_then(|table| table.get("rustflags"))
		{
			if let Some(text) = flags.as_str() {
				return already_set(text, "string-valued target rustflags");
			}
			target_flags |= flags.as_array().is_some_and(|args| !args.is_empty());
		}

		if let Some(flags) = config.get("build").and_then(|table| table.get("rustflags")) {
			build_flags.get_or_insert_with(|| match flags.as_array() {
				Some(args) => args
					.iter()
					.filter_map(toml::Value::as_str)
					.collect::<Vec<_>>()
					.join("\x1f"),
				None => flags.as_str().unwrap_or_default().to_owned(),
			});
		}
	}

	if !target_flags && let Some(flags) = build_flags {
		return already_set(&flags, "build.rustflags");
	}

	command.args([
		"--config",
		&format!(r#"target.{TRIPLE}.rustflags=["--cfg","{PIPE}"]"#),
	]);
	Ok(())
}

fn cargo_config(directory: &Path) -> Result<Option<toml::Table>, &'static str> {
	// Cargo prefers the extensionless file if both exist.
	for name in ["config", "config.toml"] {
		let path = directory.join(name);
		if path.is_file() {
			let text = std::fs::read_to_string(path).map_err(|_| "unreadable Cargo config")?;
			let config: toml::Table = toml::from_str(&text).map_err(|_| "invalid Cargo config")?;
			if config.contains_key("include") {
				return Err("included Cargo configuration");
			}
			return Ok(Some(config));
		}
	}
	Ok(None)
}

fn already_set(flags: &str, source: &'static str) -> Result<(), &'static str> {
	let mut cfg = false;
	for arg in flags.split([' ', '\x1f']).filter(|s| !s.is_empty()) {
		if (cfg && arg == PIPE) || arg.strip_prefix("--cfg=") == Some(PIPE) {
			return Ok(());
		}
		cfg = arg == "--cfg";
	}
	Err(source)
}

#[cfg(test)]
mod tests {
	use super::*;

	const MAC: &str = "aarch64-apple-darwin";
	const FLAGS: &str =
		r#"target.aarch64-linux-android.rustflags=["--cfg","mio_unsupported_force_waker_pipe"]"#;

	#[test]
	fn apksim_waker_only_changes_debug_android_arm_on_apple_silicon() {
		let temp = tempfile::tempdir().unwrap();

		for (target, release, host, expected) in [
			(Target::Android, false, MAC, true),
			(Target::Android, true, MAC, false),
			(Target::AndroidX86_64, false, MAC, false),
			(Target::Ios, false, MAC, false),
			(Target::Android, false, "x86_64-apple-darwin", false),
			(Target::Android, false, "aarch64-unknown-linux-gnu", false),
		] {
			let mut command = Command::new("cargo");
			command.current_dir(temp.path());
			configure(&mut command, target, release, host, |_| None).unwrap();
			let args = command.get_args().collect::<Vec<_>>();

			if expected {
				assert_eq!(args, ["--config", FLAGS]);
			} else {
				assert!(args.is_empty(), "{target:?} {release} {host}");
			}
		}
	}

	#[test]
	fn apksim_waker_preserves_cargo_rustflags() {
		let temp = tempfile::tempdir().unwrap();
		let config = temp.path().join(".cargo/config.toml");
		std::fs::create_dir(config.parent().unwrap()).unwrap();
		let plan = |env: &[(&str, &str)], contents: &str| {
			std::fs::write(&config, contents).unwrap();
			let mut command = Command::new("cargo");
			command.current_dir(temp.path());
			let result = configure(&mut command, Target::Android, false, MAC, |key| {
				env.iter()
					.find(|(k, _)| *k == key)
					.map(|(_, v)| OsString::from(v))
			});
			assert_eq!(command.get_envs().count(), 0);
			if result.is_err() {
				assert_eq!(command.get_args().count(), 0);
			}
			result.map(|()| command.get_args().any(|arg| arg == FLAGS))
		};

		let global = "RUSTFLAGS";
		let encoded = "CARGO_ENCODED_RUSTFLAGS";
		let target = "CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS";
		let pipe = "--cfg mio_unsupported_force_waker_pipe";
		let encoded_pipe = "--cfg\x1fmio_unsupported_force_waker_pipe";
		let custom = "-Copt-level=1";
		let array = "target.aarch64-linux-android.rustflags=['-Copt-level=1']";
		let string = "target.aarch64-linux-android.rustflags='-Copt-level=1'";
		let build = "build.rustflags=['-Copt-level=1']";

		assert_eq!(plan(&[(global, custom)], ""), Err(global));
		assert_eq!(plan(&[(encoded, custom)], ""), Err(encoded));
		assert_eq!(plan(&[(global, pipe)], ""), Ok(false));
		assert_eq!(
			plan(&[(encoded, encoded_pipe), (global, "")], ""),
			Ok(false)
		);
		assert_eq!(plan(&[(encoded, ""), (global, pipe)], ""), Err(encoded));
		assert_eq!(plan(&[(global, &format!("{pipe}_other"))], ""), Err(global));
		assert_eq!(plan(&[(target, custom)], ""), Ok(true));
		assert_eq!(plan(&[], array), Ok(true));
		assert_eq!(plan(&[(target, custom)], array), Ok(true));
		assert_eq!(plan(&[], string), Err("string-valued target rustflags"));
		assert_eq!(plan(&[], build), Err("build.rustflags"));
		assert_eq!(plan(&[(target, custom)], build), Ok(true));
		assert_eq!(
			plan(&[("CARGO_BUILD_RUSTFLAGS", custom)], ""),
			Err("build.rustflags")
		);
		assert_eq!(
			plan(&[], "include=['more.toml']"),
			Err("included Cargo configuration")
		);
	}
}
