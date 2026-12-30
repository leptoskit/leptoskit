//! App flavors: staging, beta, or dev builds defined inside `leptoskit.toml`.
//!
//! A flavor is a partial copy of `leptoskit.toml` written under
//! `[flavors.<name>]`. Its tables merge recursively over the base file, while
//! scalars and arrays replace. The file without a flavor is production.

use std::collections::BTreeMap;
use std::path::Path;

use toml::Table;
use toml::Value;

use crate::CONFIG_FILE;
use crate::ConfigError;
use crate::LeptoskitConfig;
use crate::default_package_id;

/// Environment variable that selects a flavor from `leptoskit.toml`.
pub const FLAVOR_ENV: &str = "LEPTOSKIT_FLAVOR";

/// Environment variable that selects a target from `leptoskit.toml`.
pub const APP_TARGET_ENV: &str = "LEPTOSKIT_APP_TARGET";

/// The flavor selected by the loader; never written into configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedFlavor {
	/// The selected flavor name (for example `"staging"`).
	pub name: String,
	/// The app's effective `native.package_id` without the flavor applied.
	pub base_package_id: String,
}

/// Validates a flavor name (`^[a-z][a-z0-9-]*$`, excluding `production`).
pub(crate) fn validate_flavor_name(name: &str) -> Result<(), ConfigError> {
	if name == "production" {
		return Err(ConfigError::InvalidFlavor {
			flavor: name.to_owned(),
			reason: "the file without a flavor is production; remove `[flavors.production]` and \
			         put production settings at the top level"
				.to_owned(),
		});
	}

	let mut bytes = name.bytes();
	let valid = matches!(bytes.next(), Some(b'a'..=b'z'))
		&& bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');

	if !valid {
		return Err(ConfigError::InvalidFlavor {
			flavor: name.to_owned(),
			reason: "flavor names must start with a lowercase letter and contain only lowercase \
			         letters, digits, and hyphens (`^[a-z][a-z0-9-]*$`)"
				.to_owned(),
		});
	}

	Ok(())
}

/// Validates `[env]` entries in the configuration.
pub(crate) fn validate_env(env: &BTreeMap<String, String>) -> Result<(), ConfigError> {
	for key in env.keys() {
		if key == FLAVOR_ENV || key == APP_TARGET_ENV {
			return Err(ConfigError::InvalidEnv(format!(
				"`{key}` is reserved by leptoskit and cannot be set under `[env]`"
			)));
		}

		if !crate::infra::env_name(key) {
			return Err(ConfigError::InvalidEnv(format!(
				"`{key}` is not a valid environment variable name; use uppercase letters, digits, \
				 and underscores starting with a letter or underscore"
			)));
		}
	}

	Ok(())
}

/// Validates `app.display_name` when set.
pub(crate) fn validate_display_name(display_name: Option<&str>) -> Result<(), ConfigError> {
	let Some(name) = display_name else {
		return Ok(());
	};

	if name.trim().is_empty() {
		return Err(ConfigError::InvalidDisplayName(
			"cannot be empty or whitespace".to_owned(),
		));
	}

	if name.contains(['\n', '\r']) {
		return Err(ConfigError::InvalidDisplayName(
			"cannot contain newlines".to_owned(),
		));
	}

	Ok(())
}

/// Rejects keys that are not allowed inside `[flavors.<name>]`.
fn validate_overlay_keys(flavor: &str, overlay: &Table) -> Result<(), ConfigError> {
	let refuse = |reason: &str| {
		Err(ConfigError::InvalidFlavor {
			flavor: flavor.to_owned(),
			reason: reason.to_owned(),
		})
	};

	if overlay.contains_key("flavors") {
		return refuse(
			"`flavors` cannot be nested inside a flavor; declare every flavor directly under \
			 `[flavors.<name>]`",
		);
	}

	if overlay.contains_key("schema_version") {
		return refuse(
			"`schema_version` cannot be overridden in a flavor; keep it at the top level",
		);
	}

	if overlay
		.get("app")
		.and_then(Value::as_table)
		.is_some_and(|app| app.contains_key("name"))
	{
		return refuse(
			"`app.name` cannot be overridden in a flavor because it names the Cargo package; use \
			 `app.display_name` to change the name users see",
		);
	}

	if overlay.contains_key("cloud") {
		return refuse(
			"`cloud` cannot be set inside a flavor; flavors are for the app people install — use \
			 Cloud environments (for example `lk cloud deploy -e staging`) for servers",
		);
	}

	if overlay.contains_key("infra") {
		return refuse(
			"`infra` cannot be set inside a flavor; flavors are for the app people install — \
			 configure servers with Cloud environments or their own infra config",
		);
	}

	Ok(())
}

/// Recursively merges `overlay` into `base`. Tables merge key by key; every
/// other value (including arrays) replaces.
pub(crate) fn merge_tables(base: &mut Table, overlay: &Table) {
	for (key, value) in overlay {
		match (base.get_mut(key), value) {
			(Some(Value::Table(base_table)), Value::Table(overlay_table)) => {
				merge_tables(base_table, overlay_table);
			}
			_ => {
				base.insert(key.clone(), value.clone());
			}
		}
	}
}

/// Converts a flavor name like `user-testing` to `User Testing`.
#[must_use]
pub fn title_case_flavor(name: &str) -> String {
	name.split('-')
		.filter(|part| !part.is_empty())
		.map(|part| {
			let mut chars = part.chars();
			match chars.next() {
				Some(first) => {
					let mut word = first.to_uppercase().to_string();
					word.push_str(chars.as_str());
					word
				}
				None => String::new(),
			}
		})
		.collect::<Vec<_>>()
		.join(" ")
}

/// Returns the package ID suffix for a flavor: only lowercase ASCII letters and
/// digits kept.
#[must_use]
pub fn package_id_suffix(name: &str) -> String {
	name.chars()
		.filter(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
		.collect()
}

fn has_nested_key(table: &Table, path: &[&str]) -> bool {
	let Some((first, rest)) = path.split_first() else {
		return false;
	};
	match table.get(*first) {
		Some(_) if rest.is_empty() => true,
		Some(Value::Table(inner)) => has_nested_key(inner, rest),
		_ => false,
	}
}

fn base_package_id(base: &LeptoskitConfig) -> String {
	if base.native.package_id.is_empty() {
		default_package_id(&base.app.name)
	} else {
		base.native.package_id.clone()
	}
}

fn build_flavor_config(
	raw_base: &Table,
	base: &LeptoskitConfig,
	flavor_name: &str,
	overlay: &Table,
	dir: &Path,
) -> Result<LeptoskitConfig, ConfigError> {
	validate_flavor_name(flavor_name)?;
	validate_overlay_keys(flavor_name, overlay)?;

	let mut merged = raw_base.clone();
	merged.remove("flavors");
	merge_tables(&mut merged, overlay);

	let path = dir.join(CONFIG_FILE);
	let mut config: LeptoskitConfig =
		Value::Table(merged.clone())
			.try_into()
			.map_err(|source| ConfigError::InvalidFlavor {
				flavor: flavor_name.to_owned(),
				reason: format!("in {}: {source}", path.display()),
			})?;
	config.flavors.clear();

	let base_id = base_package_id(base);
	let suffix = package_id_suffix(flavor_name);
	let suffix_title = title_case_flavor(flavor_name);

	// Derived native.package_id when the flavor does not set one.
	if has_nested_key(overlay, &["native", "package_id"]) {
		if config.native.package_id.trim().is_empty() {
			return Err(ConfigError::InvalidFlavor {
				flavor: flavor_name.to_owned(),
				reason: "`native.package_id` cannot be empty inside a flavor; remove it to \
				         derive a distinct id or set a reverse-domain id"
					.to_owned(),
			});
		}
	} else {
		config.native.package_id = format!("{base_id}.{suffix}");
	}

	// Derived targets.*.native.package_id when the flavor does not set it, and
	// record each target's unflavored effective package id for `project_target`.
	let mut target_base_package_ids = BTreeMap::new();
	for (target_name, target) in &mut config.targets {
		let base_target = base.targets.get(target_name);
		let target_base_id = match base_target.and_then(|t| t.native.as_ref()) {
			Some(native) if native.package_id.is_empty() => default_package_id(&base.app.name),
			Some(native) => native.package_id.clone(),
			None => base_id.clone(),
		};
		target_base_package_ids.insert(target_name.clone(), target_base_id.clone());

		if has_nested_key(overlay, &["targets", target_name, "native", "package_id"]) {
			if target
				.native
				.as_ref()
				.is_some_and(|native| native.package_id.trim().is_empty())
			{
				return Err(ConfigError::InvalidFlavor {
					flavor: flavor_name.to_owned(),
					reason: format!(
						"`targets.{target_name}.native.package_id` cannot be empty inside a \
						 flavor; remove it to derive a distinct id or set a reverse-domain id"
					),
				});
			}
			continue;
		}
		if let Some(native) = &mut target.native {
			native.package_id = format!("{target_base_id}.{suffix}");
		}
	}
	config.target_base_package_ids = target_base_package_ids;
	config = config.with_defaults_from(dir);

	// Derived app.display_name when the flavor does not set one.
	if !has_nested_key(overlay, &["app", "display_name"]) {
		config.app.display_name = Some(format!("{} {suffix_title}", base.display_name()));
	}

	// Derived extension.name when the base sets it and the flavor does not.
	if !has_nested_key(overlay, &["extension", "name"])
		&& let (Some(base_ext), Some(ext)) = (&base.extension, &mut config.extension)
		&& let Some(base_ext_name) = &base_ext.name
	{
		ext.name = Some(format!("{base_ext_name} {suffix_title}"));
	}

	// Derived codepush.channel when the flavor does not set one.
	if !has_nested_key(overlay, &["codepush", "channel"]) {
		flavor_name.clone_into(&mut config.codepush.channel);
	}

	// Derived targets.*.codepush.channel when the target has codepush and the
	// flavor does not set its channel.
	for (target_name, target) in &mut config.targets {
		if has_nested_key(overlay, &["targets", target_name, "codepush", "channel"]) {
			continue;
		}
		if let Some(codepush) = &mut target.codepush {
			flavor_name.clone_into(&mut codepush.channel);
		}
	}

	// Filter [publish] when the flavor's package ID differs from the base's:
	// keep only store tables the flavor itself names (merged over the base's).
	if config.native.package_id != base_id {
		let allowed_stores: Option<&Table> = overlay.get("publish").and_then(Value::as_table);
		let mut publish_table = match merged.get("publish") {
			Some(Value::Table(table)) => table.clone(),
			_ => Table::new(),
		};
		publish_table
			.retain(|store, _| allowed_stores.is_some_and(|allowed| allowed.contains_key(store)));
		config.publish = Value::Table(publish_table).try_into().map_err(|source| {
			ConfigError::InvalidFlavor {
				flavor: flavor_name.to_owned(),
				reason: format!("invalid [publish]: {source}"),
			}
		})?;
	}

	config.selected_flavor = Some(SelectedFlavor {
		name: flavor_name.to_owned(),
		base_package_id: base_id,
	});

	config
		.validate()
		.map_err(|error| ConfigError::InvalidFlavor {
			flavor: flavor_name.to_owned(),
			reason: error.to_string(),
		})?;

	Ok(config)
}

/// Validates every flavor declared in `base` and returns the selected flavor's
/// resolved configuration if `requested` is `Some`.
pub(crate) fn resolve_flavors(
	raw: &str,
	base: &LeptoskitConfig,
	dir: &Path,
	requested: Option<&str>,
) -> Result<LeptoskitConfig, ConfigError> {
	if base.flavors.is_empty() {
		if let Some(name) = requested {
			return Err(ConfigError::UnknownFlavor {
				flavor: name.to_owned(),
				available: String::new(),
			});
		}

		return Ok(base.clone());
	}

	if let Some(name) = requested
		&& !base.flavors.contains_key(name)
	{
		let available = base.flavors.keys().cloned().collect::<Vec<_>>().join(", ");
		return Err(ConfigError::UnknownFlavor {
			flavor: name.to_owned(),
			available,
		});
	}

	let raw_base: Table = toml::from_str(raw).map_err(|source| ConfigError::Parse {
		path: dir.join(CONFIG_FILE),
		source,
	})?;

	let mut selected = None;
	let mut seen_ids: BTreeMap<String, (String, bool)> = BTreeMap::new();

	for (name, overlay) in &base.flavors {
		let resolved = build_flavor_config(&raw_base, base, name, overlay, dir)?;
		let derived = !has_nested_key(overlay, &["native", "package_id"]);
		if let Some((other, other_derived)) = seen_ids.get(&resolved.native.package_id)
			&& (derived || *other_derived)
		{
			return Err(ConfigError::InvalidFlavor {
				flavor: name.clone(),
				reason: format!(
					"derived `native.package_id` `{}` collides with flavor `{other}`; set a \
					 distinct `native.package_id` on one of them",
					resolved.native.package_id
				),
			});
		}
		seen_ids
			.entry(resolved.native.package_id.clone())
			.or_insert((name.clone(), derived));
		if requested == Some(name.as_str()) {
			selected = Some(resolved);
		}
	}

	Ok(selected.unwrap_or_else(|| base.clone()))
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use super::*;

	fn dir() -> &'static Path {
		Path::new("/tmp/water")
	}

	fn parse(raw: &str, flavor: Option<&str>) -> Result<LeptoskitConfig, ConfigError> {
		LeptoskitConfig::from_toml_with_flavor(raw, dir(), flavor)
	}

	#[test]
	fn config_without_flavors_is_unchanged() {
		let raw = r#"
[app]
name = "water"

[native]
package_id = "com.example.water"
"#;
		let config = parse(raw, None).unwrap();
		assert_eq!(config.app.name, "water");
		assert_eq!(config.app.display_name, None);
		assert_eq!(config.display_name(), "water");
		assert_eq!(config.native.package_id, "com.example.water");
		assert_eq!(config.codepush.channel, "production");
		assert!(config.env.is_empty());
		assert!(config.flavors.is_empty());
		assert!(config.selected_flavor.is_none());
		assert_eq!(config.output_directory("dist"), Path::new("dist"));
		assert_eq!(config.artifact_root(dir()), dir());
		// Serialization omits empty env/flavors and None display_name.
		let toml_out = config.to_toml_string().unwrap();
		assert!(!toml_out.contains("display_name"));
		assert!(!toml_out.contains("[env]"));
		assert!(!toml_out.contains("[flavors"));
	}

	#[test]
	fn empty_flavor_gets_all_derived_values() {
		let raw = r#"
[app]
name = "water"
display_name = "Water"

[native]
package_id = "com.example.water"

[flavors.user-testing]
"#;
		let config = parse(raw, Some("user-testing")).unwrap();
		assert_eq!(config.app.name, "water");
		assert_eq!(
			config.app.display_name.as_deref(),
			Some("Water User Testing")
		);
		assert_eq!(config.display_name(), "Water User Testing");
		assert_eq!(config.native.package_id, "com.example.water.usertesting");
		assert_eq!(config.codepush.channel, "user-testing");
		assert_eq!(
			config
				.selected_flavor
				.as_ref()
				.map(|f| (f.name.as_str(), f.base_package_id.as_str())),
			Some(("user-testing", "com.example.water"))
		);
		assert_eq!(
			config.output_directory("dist"),
			Path::new(".leptoskit/flavors/user-testing/dist")
		);
		assert_eq!(
			config.artifact_root(dir()),
			dir().join(".leptoskit/flavors/user-testing")
		);
	}

	#[test]
	fn flavor_overrides_derived_values_and_merges_tables_replaces_arrays() {
		let raw = r#"
[app]
name = "water"
display_name = "Water"
platforms = ["web", "ios", "android"]

[native]
package_id = "com.example.water"

[env]
API_URL = "https://water.example"
LOG_LEVEL = "info"

[codepush]
channel = "production"

[flavors.staging]
app.display_name = "Water Beta"
app.platforms = ["web", "ios"]
app.default_platform = "web"
native.package_id = "com.example.water.beta"
codepush.channel = "beta"
env.API_URL = "https://staging.water.example"
"#;
		let config = parse(raw, Some("staging")).unwrap();
		assert_eq!(config.display_name(), "Water Beta");
		assert_eq!(config.native.package_id, "com.example.water.beta");
		assert_eq!(config.codepush.channel, "beta");
		assert_eq!(
			config.env.get("API_URL").map(String::as_str),
			Some("https://staging.water.example")
		);
		assert_eq!(
			config.env.get("LOG_LEVEL").map(String::as_str),
			Some("info")
		);
		assert_eq!(config.app.platforms.len(), 2);
	}

	#[test]
	fn extension_name_gets_flavor_suffix_unless_overridden() {
		let raw = r#"
[app]
name = "water"
platforms = ["web", "extension"]

[extension]
name = "Water Ext"
popup = { route = "/popup" }

[extension.firefox]
id = "water@example.com"

[flavors.staging]

[flavors.custom]
extension.name = "Water Custom"
"#;
		let staging = parse(raw, Some("staging")).unwrap();
		assert_eq!(
			staging.extension.as_ref().and_then(|e| e.name.as_deref()),
			Some("Water Ext Staging")
		);
		let custom = parse(raw, Some("custom")).unwrap();
		assert_eq!(
			custom.extension.as_ref().and_then(|e| e.name.as_deref()),
			Some("Water Custom")
		);
	}

	#[test]
	fn targets_plus_flavors_derive_package_id_and_channel_and_paths() {
		let raw = r#"
[app]
name = "water"
platforms = ["ios", "android"]
default_platform = "ios"

[native]
package_id = "com.example.water"

[targets.ios_app]
platform = "ios"
native.package_id = "com.example.water.ios"

[targets.android_empty]
platform = "android"
native.package_id = ""

[flavors.staging]
"#;
		let config = parse(raw, Some("staging")).unwrap();
		let ios = config.resolve_target(Some("ios_app")).unwrap();
		assert_eq!(ios.native.package_id, "com.example.water.ios.staging");
		assert_eq!(
			ios.output_directory("dist"),
			Path::new(".leptoskit/targets/ios_app/flavors/staging/dist")
		);
		assert_eq!(
			ios.artifact_root(dir()),
			dir().join(".leptoskit/targets/ios_app/flavors/staging")
		);
		assert_eq!(
			ios.selected_flavor
				.as_ref()
				.map(|f| f.base_package_id.as_str()),
			Some("com.example.water.ios")
		);

		let android = config.resolve_target(Some("android_empty")).unwrap();
		assert_eq!(
			android.native.package_id,
			format!("{}.staging", default_package_id("water"))
		);
		assert_eq!(
			android
				.selected_flavor
				.as_ref()
				.map(|f| f.base_package_id.as_str()),
			Some(default_package_id("water").as_str())
		);
	}

	#[test]
	fn empty_package_id_in_flavor_is_refused() {
		let raw = r#"
[app]
name = "water"

[native]
package_id = "com.example.water"

[flavors.staging]
native.package_id = ""
"#;
		let err = parse(raw, Some("staging")).unwrap_err().to_string();
		assert!(err.contains("cannot be empty inside a flavor"), "{err}");

		let target_raw = r#"
[app]
name = "water"
platforms = ["android"]
default_platform = "android"

[native]
package_id = "com.example.water"

[targets.a]
platform = "android"

[flavors.staging]
targets.a.native.package_id = ""
"#;
		let err = parse(target_raw, Some("staging")).unwrap_err().to_string();
		assert!(err.contains("targets.a.native.package_id"), "{err}");
	}

	#[test]
	fn colliding_flavor_package_ids_are_refused() {
		let raw = r#"
[app]
name = "water"

[native]
package_id = "com.example.water"

[flavors.user-testing]
[flavors.usertesting]
"#;
		let err = parse(raw, None).unwrap_err().to_string();
		assert!(err.contains("user-testing"), "{err}");
		assert!(err.contains("usertesting"), "{err}");
		assert!(err.contains("collides"), "{err}");
	}

	#[test]
	fn explicit_flavors_may_share_a_package_id() {
		let raw = r#"
[app]
name = "water"

[native]
package_id = "com.example.water"

[flavors.beta]
native.package_id = "com.example.water.shared"

[flavors.qa]
native.package_id = "com.example.water.shared"
"#;
		let config = parse(raw, Some("qa")).unwrap();
		assert_eq!(config.native.package_id, "com.example.water.shared");
	}

	#[test]
	fn flavor_output_directory_only_redirects_dist_for_flavors() {
		let raw = r#"
[app]
name = "water"
platforms = ["ios", "android"]
default_platform = "ios"

[native]
package_id = "com.example.water"

[targets.ios_app]
platform = "ios"

[flavors.staging]
"#;
		let config = parse(raw, Some("staging")).unwrap();
		assert_eq!(
			config.flavor_output_directory("dist"),
			Path::new(".leptoskit/flavors/staging/dist")
		);
		assert_eq!(config.flavor_output_directory("other"), Path::new("other"));

		let target = config.resolve_target(Some("ios_app")).unwrap();
		assert_eq!(
			target.flavor_output_directory("dist"),
			Path::new(".leptoskit/targets/ios_app/flavors/staging/dist")
		);
		assert_eq!(target.flavor_output_directory("other"), Path::new("other"));

		let base = parse(raw, None).unwrap();
		assert_eq!(base.flavor_output_directory("dist"), Path::new("dist"));
		let base_target = base.resolve_target(Some("ios_app")).unwrap();
		assert_eq!(
			base_target.flavor_output_directory("dist"),
			Path::new("dist")
		);
		assert_eq!(
			base_target.flavor_output_directory("other"),
			Path::new("other")
		);
	}

	#[test]
	fn publish_is_filtered_when_package_id_changes() {
		let raw = r#"
[app]
name = "water"
platforms = ["android", "ios"]
default_platform = "android"

[native]
package_id = "com.example.water"

[publish.play]
track = "production"

[publish.app_store]
app_id = "123456789"
team_id = "ABCDE12345"

[flavors.staging]
publish.play.track = "internal"

[flavors.same-id]
native.package_id = "com.example.water"
"#;
		let staging = parse(raw, Some("staging")).unwrap();
		assert_eq!(
			staging.publish.play.as_ref().map(|p| p.track.as_str()),
			Some("internal")
		);
		assert!(staging.publish.app_store.is_none());

		let same_id = parse(raw, Some("same-id")).unwrap();
		assert!(same_id.publish.play.is_some());
		assert!(same_id.publish.app_store.is_some());
	}

	#[test]
	fn refusals_have_clear_messages() {
		let cases = [
			(
				"[app]\nname = \"w\"\n[flavors.production]\n",
				"without a flavor is production",
			),
			(
				"[app]\nname = \"w\"\n[flavors.BadName]\n",
				"lowercase letter",
			),
			(
				"[app]\nname = \"w\"\n[flavors.staging]\nflavors.inner = {}\n",
				"nested",
			),
			(
				"[app]\nname = \"w\"\n[flavors.staging]\nschema_version = 0\n",
				"schema_version",
			),
			(
				"[app]\nname = \"w\"\n[flavors.staging]\napp.name = \"other\"\n",
				"app.display_name",
			),
			(
				"[app]\nname = \"w\"\n[flavors.staging]\ncloud.project = \"x\"\n",
				"Cloud environments",
			),
			(
				"[app]\nname = \"w\"\n[flavors.staging]\ninfra.domain = \"x.com\"\n",
				"infra",
			),
			(
				"[app]\nname = \"w\"\n[env]\nLEPTOSKIT_FLAVOR = \"x\"\n",
				"reserved",
			),
			(
				"[app]\nname = \"w\"\n[env]\nLEPTOSKIT_APP_TARGET = \"x\"\n",
				"reserved",
			),
			(
				"[app]\nname = \"w\"\n[env]\nbad_key = \"x\"\n",
				"valid environment variable name",
			),
			(
				"[app]\nname = \"w\"\ndisplay_name = \"   \"\n",
				"empty or whitespace",
			),
			(
				"[app]\nname = \"w\"\ndisplay_name = \"a\\nb\"\n",
				"newlines",
			),
		];
		for (raw, needle) in cases {
			let error = parse(raw, None).unwrap_err().to_string();
			assert!(
				error.contains(needle),
				"expected `{needle}` in error `{error}` for:\n{raw}"
			);
		}
	}

	#[test]
	fn unknown_and_invalid_unselected_flavors_fail() {
		let raw = r#"
[app]
name = "water"

[flavors.staging]
[flavors.beta]
"#;
		let err = parse(raw, Some("nightly")).unwrap_err().to_string();
		assert!(err.contains("nightly"), "{err}");
		assert!(err.contains("beta") && err.contains("staging"), "{err}");

		let no_flavors = "[app]\nname = \"water\"\n";
		let err = parse(no_flavors, Some("staging")).unwrap_err().to_string();
		assert!(err.contains("no flavors are declared"), "{err}");

		let invalid_unselected = r#"
[app]
name = "water"

[flavors.broken]
unknown_key = true
"#;
		let err = parse(invalid_unselected, None).unwrap_err().to_string();
		assert!(err.contains("broken"), "{err}");
	}

	#[cfg(feature = "schema")]
	#[test]
	fn schema_describes_flavors_object_with_root_ref() {
		let schema = crate::schema::configuration("https://leptoskit.dev/test.schema.json");
		let json = serde_json::to_value(schema).unwrap();
		let flavors = &json["properties"]["flavors"];
		assert_eq!(flavors["type"], "object");
		assert_eq!(flavors["propertyNames"]["pattern"], "^[a-z][a-z0-9-]*$");
		assert_eq!(flavors["additionalProperties"]["$ref"], "#");
	}
}
