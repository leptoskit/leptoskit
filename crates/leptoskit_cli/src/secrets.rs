//! Resolve development secrets before starting the app's processes.

use std::process::Command;

use anyhow::Context as _;

pub(crate) const RESOLVED: &str = "LEPTOSKIT_SECRETS_RESOLVED";

/// Re-executes only development through Monosecret. Build and scaffold commands
/// never need credentials. Existing projects opt in by adding a manifest.
pub(crate) fn development(arguments: &[String], disabled: bool) -> anyhow::Result<Option<i32>> {
	if disabled || std::env::var_os(RESOLVED).is_some() {
		return Ok(None);
	}

	let (config, root) = leptoskit_config::LeptoskitConfig::load()?;
	let manifest_path = root.join("monosecret.toml");

	if !manifest_path.is_file() {
		return Ok(None);
	}

	let manifest = std::fs::read_to_string(&manifest_path).unwrap_or_default();
	let flavor = config
		.selected_flavor
		.as_ref()
		.map(|selected| selected.name.as_str());
	let profile = monosecret_profile(
		&manifest,
		flavor,
		std::env::var_os("MONOSECRET_PROFILE").as_deref(),
	);

	let executable = std::env::current_exe().context("locate the leptoskit executable")?;
	let args = monosecret_args(&manifest_path, profile.as_deref(), &executable, arguments);

	let status = match Command::new("monosecret")
		.args(&args)
		.env(RESOLVED, "1")
		.env(
			"MONOSECRET_REASON",
			std::env::var_os("MONOSECRET_REASON")
				.unwrap_or_else(|| "Start leptoskit development processes".into()),
		)
		.status()
	{
		Ok(status) => status,

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
			crate::ui::warning(
				"monosecret.toml is present, but `monosecret` is not installed; continuing with \
				 the current environment (install monosecret or pass `--no-secrets` to silence)",
			);
			return Ok(None);
		}

		Err(error) => {
			return Err(error).context(
				"run monosecret to resolve monosecret.toml, or use `leptoskit dev --no-secrets` \
				 for an environment supplied by your host",
			);
		}
	};

	Ok(Some(status.code().unwrap_or(1)))
}

/// Builds the `monosecret` command arguments, placing `--profile` after
/// `run` as required by Monosecret.
pub(crate) fn monosecret_args(
	manifest_path: &std::path::Path,
	profile: Option<&str>,
	executable: &std::path::Path,
	arguments: &[String],
) -> Vec<std::ffi::OsString> {
	let mut args: Vec<std::ffi::OsString> = vec![
		"--file".into(),
		manifest_path.as_os_str().to_owned(),
		"run".into(),
	];

	if let Some(profile) = profile {
		args.push("--profile".into());
		args.push(profile.into());
	}

	args.push("--".into());
	args.push(executable.as_os_str().to_owned());
	args.extend(arguments.iter().map(Into::into));
	args
}

/// Selects `--profile <flavor>` for Monosecret when a flavor is active,
/// `monosecret.toml` declares `[profiles.<flavor>]`, and `MONOSECRET_PROFILE`
/// is unset.
pub(crate) fn monosecret_profile(
	manifest: &str,
	flavor: Option<&str>,
	existing_profile: Option<&std::ffi::OsStr>,
) -> Option<String> {
	if existing_profile.is_some() {
		return None;
	}
	let flavor = flavor.filter(|name| !name.is_empty())?;
	let table: toml::Table = toml::from_str(manifest).ok()?;
	let profiles = table.get("profiles")?.as_table()?;
	profiles.contains_key(flavor).then(|| flavor.to_owned())
}

#[cfg(test)]
mod tests {
	#[test]
	fn supplied_environment_bypasses_resolution() {
		assert_eq!(super::development(&[], true).unwrap(), None);
	}

	#[test]
	fn monosecret_profile_selection() {
		let manifest = "[profiles.staging]\nFOO = \"bar\"\n";
		assert_eq!(
			super::monosecret_profile(manifest, Some("staging"), None).as_deref(),
			Some("staging")
		);
		assert_eq!(
			super::monosecret_profile(manifest, Some("beta"), None),
			None
		);
		assert_eq!(super::monosecret_profile(manifest, None, None), None);
		assert_eq!(
			super::monosecret_profile(manifest, Some("staging"), Some("custom".as_ref())),
			None
		);
	}

	#[test]
	fn monosecret_args_place_profile_after_run() {
		let manifest = std::path::Path::new("monosecret.toml");
		let exe = std::path::Path::new("lk");
		let rest = vec![
			"dev".to_owned(),
			"--flavor".to_owned(),
			"staging".to_owned(),
		];
		let with_profile = super::monosecret_args(manifest, Some("staging"), exe, &rest);
		let strings: Vec<_> = with_profile
			.iter()
			.map(|arg| arg.to_string_lossy().into_owned())
			.collect();
		assert_eq!(
			strings,
			vec![
				"--file",
				"monosecret.toml",
				"run",
				"--profile",
				"staging",
				"--",
				"lk",
				"dev",
				"--flavor",
				"staging"
			]
		);

		let without_profile = super::monosecret_args(manifest, None, exe, &["dev".to_owned()]);
		let strings: Vec<_> = without_profile
			.iter()
			.map(|arg| arg.to_string_lossy().into_owned())
			.collect();
		assert_eq!(
			strings,
			vec!["--file", "monosecret.toml", "run", "--", "lk", "dev"]
		);
	}
}
