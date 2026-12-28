//! Resolve development secrets before starting the app's processes.

use std::process::Command;

use anyhow::Context as _;

const RESOLVED: &str = "LEPTOSKIT_SECRETS_RESOLVED";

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

	let mut command = Command::new("monosecret");
	command.arg("--file").arg(&manifest_path);
	if let Some(profile) = profile {
		command.arg("--profile").arg(profile);
	}
	let status = match command
		.arg("run")
		.arg("--")
		.arg(executable)
		.args(arguments)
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
}
