//! User-level remote machine configuration (`$XDG_CONFIG_HOME/leptoskit/devices.toml`).
//!
//! Remotes are stored in one user-level file so control documents, CLI flags,
//! and MCP calls only ever refer to remotes by their configured short name.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use leptoskit_testing::control::remote::Remote;
use leptoskit_testing::control::remote::validate_name;
use serde::Deserialize;
use serde::Serialize;

/// Top-level `devices.toml` structure.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevicesConfig {
	/// Configured remotes, keyed by short remote name.
	#[serde(default)]
	pub remotes: BTreeMap<String, RemoteEntry>,
}

/// One `[remotes.<name>]` table in `devices.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteEntry {
	/// Remote URL (`ssh://[user@]host[:port]` or `adb://host[:port]`).
	pub url: String,
	/// Optional Appium endpoint listening on that machine.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub appium: Option<String>,
	/// Extra directories prepended to `PATH` on that machine.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub path: Vec<String>,
}

/// Returns `$XDG_CONFIG_HOME/leptoskit/devices.toml` when either
/// `XDG_CONFIG_HOME` or `HOME` is set, or [`None`] when neither is set.
pub fn optional_default_path() -> Option<PathBuf> {
	path_from(
		std::env::var_os("XDG_CONFIG_HOME"),
		std::env::var_os("HOME"),
	)
	.ok()
}

/// Returns `$XDG_CONFIG_HOME/leptoskit/devices.toml`, falling back to
/// `$HOME/.config/leptoskit/devices.toml`.
pub fn default_path() -> Result<PathBuf> {
	path_from(
		std::env::var_os("XDG_CONFIG_HOME"),
		std::env::var_os("HOME"),
	)
}

/// Computes the `devices.toml` path from explicit `XDG_CONFIG_HOME` and `HOME`
/// values.
pub fn path_from(
	xdg_config_home: Option<std::ffi::OsString>,
	home: Option<std::ffi::OsString>,
) -> Result<PathBuf> {
	let root = if let Some(root) = xdg_config_home.filter(|value| !value.is_empty()) {
		PathBuf::from(root)
	} else {
		let home = home
			.filter(|value| !value.is_empty())
			.context("Set HOME or XDG_CONFIG_HOME.")?;
		PathBuf::from(home).join(".config")
	};

	Ok(root.join("leptoskit").join("devices.toml"))
}

/// Loads all configured remotes from the default user config file. Returns an
/// empty list when the file does not exist yet or when neither `HOME` nor
/// `XDG_CONFIG_HOME` is set.
pub fn load_remotes() -> Result<Vec<Remote>> {
	load_remotes_with_env(
		std::env::var_os("XDG_CONFIG_HOME"),
		std::env::var_os("HOME"),
	)
}

/// Loads all configured remotes from explicit `XDG_CONFIG_HOME` and `HOME`
/// values, returning an empty list when neither is set.
pub fn load_remotes_with_env(
	xdg_config_home: Option<std::ffi::OsString>,
	home: Option<std::ffi::OsString>,
) -> Result<Vec<Remote>> {
	let Ok(path) = path_from(xdg_config_home, home) else {
		return Ok(Vec::new());
	};
	load_remotes_from(&path)
}

/// Loads and validates all configured remotes from `path`.
pub fn load_remotes_from(path: &Path) -> Result<Vec<Remote>> {
	let config = load_config_from(path)?;
	remotes_from_config(&config)
}

/// Loads the raw [`DevicesConfig`] from `path`, returning an empty config when
/// the file does not exist.
pub fn load_config_from(path: &Path) -> Result<DevicesConfig> {
	if !path.try_exists()? {
		return Ok(DevicesConfig::default());
	}

	let raw = std::fs::read_to_string(path)
		.with_context(|| format!("reading remote configuration at {}", path.display()))?;
	toml::from_str(&raw)
		.with_context(|| format!("parsing remote configuration at {}", path.display()))
}

/// Validates and converts a [`DevicesConfig`] into [`Remote`] values.
pub fn remotes_from_config(config: &DevicesConfig) -> Result<Vec<Remote>> {
	let mut remotes = Vec::with_capacity(config.remotes.len());

	for (name, entry) in &config.remotes {
		let remote = Remote::new(
			name,
			&entry.url,
			entry.appium.as_deref(),
			entry.path.clone(),
		)
		.with_context(|| format!("invalid remote {name:?} in devices.toml"))?;
		remotes.push(remote);
	}

	Ok(remotes)
}

/// Acquires an exclusive advisory lock on a sibling `.lock` file next to
/// `path`, creating parent directories as needed.
fn lock_config_file(path: &Path) -> Result<std::fs::File> {
	let parent = path
		.parent()
		.context("remote configuration file needs a parent directory")?;
	std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
	let lock_path = path.with_extension("toml.lock");
	let file = std::fs::OpenOptions::new()
		.create(true)
		.read(true)
		.write(true)
		.truncate(false)
		.open(&lock_path)
		.with_context(|| format!("opening lock file {}", lock_path.display()))?;
	file.lock()
		.with_context(|| format!("locking {}", lock_path.display()))?;
	Ok(file)
}

/// Atomically saves `config` to `path`, creating parent directories as needed.
pub fn save_config_to(path: &Path, config: &DevicesConfig) -> Result<()> {
	let parent = path
		.parent()
		.context("remote configuration file needs a parent directory")?;
	std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
	let serialized = toml::to_string_pretty(config).context("serializing devices.toml")?;
	let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
	temporary.write_all(serialized.as_bytes())?;
	temporary.as_file().sync_all()?;
	temporary
		.persist(path)
		.with_context(|| format!("writing {}", path.display()))?;
	Ok(())
}

/// Adds a validated remote to `path`, failing if the name already exists.
pub fn add_remote_to(
	path: &Path,
	name: &str,
	url: &str,
	appium: Option<&str>,
	extra_paths: Vec<String>,
) -> Result<Remote> {
	let remote = Remote::new(name, url, appium, extra_paths)?;
	let _lock = lock_config_file(path)?;
	let mut config = load_config_from(path)?;

	if config.remotes.contains_key(name) {
		bail!(
			"remote {name:?} already exists in {}; remove it first with `{} device remote \
			 remove {name}`",
			path.display(),
			crate::cli::invoked_name()
		);
	}

	config.remotes.insert(
		remote.name.clone(),
		RemoteEntry {
			url: remote.url(),
			appium: appium.map(str::to_owned),
			path: remote.path.clone(),
		},
	);
	save_config_to(path, &config)?;
	Ok(remote)
}

/// Adds a validated remote to `path` under the exclusive config lock when its
/// name is not already registered, returning `Ok(true)` if added or `Ok(false)`
/// if it already existed.
pub fn add_remote_if_absent_to(
	path: &Path,
	name: &str,
	url: &str,
	appium: Option<&str>,
	extra_paths: Vec<String>,
) -> Result<bool> {
	let remote = Remote::new(name, url, appium, extra_paths)?;
	let _lock = lock_config_file(path)?;
	let mut config = load_config_from(path)?;

	if config.remotes.contains_key(name) {
		return Ok(false);
	}

	config.remotes.insert(
		remote.name.clone(),
		RemoteEntry {
			url: remote.url(),
			appium: appium.map(str::to_owned),
			path: remote.path.clone(),
		},
	);
	save_config_to(path, &config)?;
	Ok(true)
}

/// Removes a remote by name from `path`, failing if it does not exist.
pub fn remove_remote_from(path: &Path, name: &str) -> Result<RemoteEntry> {
	validate_name(name)?;
	let _lock = lock_config_file(path)?;
	let mut config = load_config_from(path)?;
	let removed = config.remotes.remove(name).with_context(|| {
		format!(
			"unknown remote {name:?}; run `{} device remote list` to see configured remotes",
			crate::cli::invoked_name()
		)
	})?;
	save_config_to(path, &config)?;
	Ok(removed)
}

/// Resolves a list of requested remote names against `configured`, preserving
/// requested order (deduplicated) and failing on unknown names or URLs.
pub fn select_remotes(configured: &[Remote], requested: &[String]) -> Result<Vec<Remote>> {
	let mut selected = Vec::new();

	for name in requested {
		validate_name(name)?;
		let found = configured
			.iter()
			.find(|remote| remote.name == *name)
			.with_context(|| {
				format!(
					"unknown remote {name:?}; register it with `{} device remote add {name} \
					 <url>`",
					crate::cli::invoked_name()
				)
			})?;

		if !selected
			.iter()
			.any(|existing: &Remote| existing.name == found.name)
		{
			selected.push(found.clone());
		}
	}

	Ok(selected)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn path_prefers_xdg_config_home_and_falls_back_to_home() {
		let xdg = path_from(Some("/tmp/xdg".into()), Some("/home/alice".into())).unwrap();
		assert_eq!(xdg, PathBuf::from("/tmp/xdg/leptoskit/devices.toml"));

		let home = path_from(None, Some("/home/alice".into())).unwrap();
		assert_eq!(
			home,
			PathBuf::from("/home/alice/.config/leptoskit/devices.toml")
		);

		let empty_xdg = path_from(Some("".into()), Some("/home/alice".into())).unwrap();
		assert_eq!(
			empty_xdg,
			PathBuf::from("/home/alice/.config/leptoskit/devices.toml")
		);
	}

	#[test]
	fn config_roundtrips_add_load_and_remove_in_temp_dir() {
		let temp = tempfile::tempdir().unwrap();
		let path = path_from(Some(temp.path().as_os_str().to_owned()), None).unwrap();

		// Missing file loads empty.
		assert_eq!(load_remotes_from(&path).unwrap(), Vec::new());

		// Add ssh and adb remotes.
		let studio = add_remote_to(
			&path,
			"studio",
			"ssh://macbookpro",
			Some("http://127.0.0.1:4724"),
			vec!["/opt/android/platform-tools".to_owned()],
		)
		.unwrap();
		assert_eq!(studio.name, "studio");
		assert_eq!(studio.url(), "ssh://macbookpro");

		let farm = add_remote_to(&path, "farm", "adb://192.168.1.50:5038", None, vec![]).unwrap();
		assert_eq!(farm.url(), "adb://192.168.1.50:5038");

		// Duplicate name is rejected.
		assert!(add_remote_to(&path, "studio", "ssh://other", None, vec![]).is_err());

		// Reload from disk matches.
		let loaded = load_remotes_from(&path).unwrap();
		assert_eq!(loaded.len(), 2);
		assert_eq!(loaded[0].name, "farm");
		assert_eq!(loaded[1].name, "studio");
		assert_eq!(loaded[1].appium, "http://127.0.0.1:4724");
		assert_eq!(loaded[1].path, vec!["/opt/android/platform-tools"]);

		// Select resolves known names and rejects unknown names / URLs.
		let selected = select_remotes(&loaded, &["studio".to_owned()]).unwrap();
		assert_eq!(selected.len(), 1);
		assert!(select_remotes(&loaded, &["missing".to_owned()]).is_err());
		assert!(select_remotes(&loaded, &["ssh://macbookpro".to_owned()]).is_err());

		// Remove drops the entry.
		remove_remote_from(&path, "studio").unwrap();
		let after = load_remotes_from(&path).unwrap();
		assert_eq!(after.len(), 1);
		assert_eq!(after[0].name, "farm");
		assert!(remove_remote_from(&path, "studio").is_err());
	}

	#[test]
	fn missing_home_and_xdg_loads_empty_remotes_without_failing() {
		assert_eq!(load_remotes_with_env(None, None).unwrap(), Vec::new());
		assert!(path_from(None, None).is_err());
	}

	#[test]
	fn https_appium_is_rejected_at_add_and_at_config_load() {
		let temp = tempfile::tempdir().unwrap();
		let path = path_from(Some(temp.path().as_os_str().to_owned()), None).unwrap();

		let add_err = add_remote_to(
			&path,
			"studio",
			"ssh://macbookpro",
			Some("https://127.0.0.1:4723"),
			vec![],
		)
		.unwrap_err();
		assert!(
			add_err.to_string().contains("target.endpoint"),
			"{add_err:#}"
		);

		// Also reject when written directly into devices.toml.
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		std::fs::write(
			&path,
			"[remotes.studio]\nurl = \"ssh://macbookpro\"\nappium = \"https://macbookpro:4723\"\n",
		)
		.unwrap();
		let load_err = load_remotes_from(&path).unwrap_err();
		assert!(
			format!("{load_err:#}").contains("target.endpoint"),
			"{load_err:#}"
		);
	}

	#[test]
	fn concurrent_remote_adds_do_not_lose_entries() {
		let temp = tempfile::tempdir().unwrap();
		let path = path_from(Some(temp.path().as_os_str().to_owned()), None).unwrap();
		let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));

		std::thread::scope(|scope| {
			for index in 0..4 {
				let path = path.clone();
				let barrier = std::sync::Arc::clone(&barrier);
				scope.spawn(move || {
					barrier.wait();
					add_remote_to(
						&path,
						&format!("box-{index}"),
						&format!("ssh://host-{index}"),
						None,
						vec![],
					)
					.unwrap();
				});
			}
		});

		let loaded = load_remotes_from(&path).unwrap();
		let names: Vec<&str> = loaded.iter().map(|r| r.name.as_str()).collect();
		assert_eq!(names, ["box-0", "box-1", "box-2", "box-3"]);
	}
}
