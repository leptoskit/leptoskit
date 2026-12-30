//! Host configuration and Cargo feature ownership for asynchronous plugins.

use super::*;
const MAX_OPTIONS_BYTES: usize = 65_536;

pub(super) fn validate_async(plugin: &Plugin) -> Result<()> {
	anyhow::ensure!(
		!plugin.rust_async
			|| (plugin.rust_factory.is_some() && !plugin.rust_worker && !plugin.rust_main_thread),
		"rust-async requires rust-factory and cannot be combined with rust-worker or \
		 rust-main-thread"
	);
	anyhow::ensure!(
		!plugin.rust_async || plugin.background.is_none(),
		"rust-async cannot be combined with runtime.background"
	);
	Ok(())
}

pub(super) fn configure_plugin(
	plugin: &mut Plugin,
	config: &leptoskit_config::LeptoskitConfig,
	name: &str,
) -> Result<()> {
	plugin.experimental_rust_plugins = config.native.experimental_rust_plugins;

	if plugin.declares_async() {
		anyhow::ensure!(
			plugin.background.is_none(),
			"async plugin `{name}` cannot declare runtime.background"
		);
		let synthesized;
		let options = if let Some(explicit) = config.native.plugin_options.get(name) {
			explicit
		} else if name == "updater" && config.updater.enabled {
			synthesized = synthesize_updater_options(config);
			&synthesized
		} else {
			anyhow::bail!(
				"async plugin `{name}` requires [native.plugin-options.{name}] host configuration"
			);
		};

		// The factory reads these when the app starts; without them it fails
		// there, before the app shows anything.
		for option in &plugin.required_options {
			anyhow::ensure!(
				options.get(option).is_some_and(|value| !empty(value)),
				"plugin `{name}` needs `{option}` in [native.plugin-options.{name}]: without it, \
				 the app stops at launch when the plugin starts"
			);
		}

		let json = serde_json::to_string(options)
			.with_context(|| format!("serializing native.plugin-options.{name}"))?;
		anyhow::ensure!(
			json.len() <= MAX_OPTIONS_BYTES,
			"native.plugin-options.{name} exceeds 64 KiB"
		);
		plugin.options_json = Some(json);
		plugin.enabled_features = plugin
			.option_features
			.iter()
			.filter(|(option, _)| options.contains_key(option.as_str()))
			.map(|(_, feature)| feature.clone())
			.collect();
	} else if let Some(background) = plugin.background.take() {
		anyhow::ensure!(
			plugin.option_features.is_empty(),
			"plugin `{name}` declares option-features but takes no async plugin options"
		);
		anyhow::ensure!(
			plugin.required_options.is_empty(),
			"plugin `{name}` declares required-options but takes no async plugin options"
		);
		let foreground_only = foreground_only_option(name, config.native.plugin_options.get(name))?;

		if !foreground_only {
			extend_unique(
				&mut plugin.apple_usage_descriptions,
				background.apple_usage_descriptions,
			);
			extend_unique(
				&mut plugin.apple_background_modes,
				background.apple_background_modes,
			);
			extend_unique(
				&mut plugin.android_permissions,
				background.android_permissions,
			);
		}
	} else {
		anyhow::ensure!(
			!config.native.plugin_options.contains_key(name),
			"plugin `{name}` does not accept native.plugin-options"
		);
		anyhow::ensure!(
			plugin.option_features.is_empty(),
			"plugin `{name}` declares option-features but takes no native.plugin-options"
		);
		anyhow::ensure!(
			plugin.required_options.is_empty(),
			"plugin `{name}` declares required-options but takes no native.plugin-options"
		);
	}

	Ok(())
}

/// Parses `[native.plugin-options.<name>]` for a plugin with
/// `runtime.background` metadata. Omitting the table or setting
/// `foreground-only = false` keeps the background requirements; setting
/// `foreground-only = true` omits them. Any other key or non-boolean value is
/// rejected.
fn foreground_only_option(name: &str, options: Option<&toml::Table>) -> Result<bool> {
	let Some(options) = options else {
		return Ok(false);
	};

	for key in options.keys() {
		anyhow::ensure!(
			key == "foreground-only",
			"unknown option `{key}` in [native.plugin-options.{name}]; only `foreground-only` is \
			 supported"
		);
	}

	match options.get("foreground-only") {
		None => Ok(false),
		Some(toml::Value::Boolean(value)) => Ok(*value),
		Some(_) => {
			anyhow::bail!("`foreground-only` in [native.plugin-options.{name}] must be a boolean")
		}
	}
}

fn extend_unique(target: &mut Vec<String>, additions: Vec<String>) {
	for value in additions {
		if !target.contains(&value) {
			target.push(value);
		}
	}
}

/// A value that says nothing: an empty string, list, or table.
fn empty(value: &toml::Value) -> bool {
	match value {
		toml::Value::String(text) => text.is_empty(),
		toml::Value::Array(items) => items.is_empty(),
		toml::Value::Table(table) => table.is_empty(),
		_ => false,
	}
}

pub(super) fn host_features(
	app: &Package,
	node: &Node,
	packages: &BTreeMap<&String, &Package>,
	plugins: &[Plugin],
	target: Option<Target>,
) -> Result<Vec<String>> {
	// Without a target, every async declaration counts.
	let runs_async = |plugin: &Plugin| match target {
		Some(target) => plugin
			.implementation(target, HostCapabilities::of(target))
			.is_ok_and(|implementation| {
				implementation
					.rust()
					.is_some_and(|rust| rust.flavour == Flavour::Async)
			}),
		None => plugin.declares_async(),
	};

	let mut features = Vec::new();

	for plugin in plugins.iter().filter(|plugin| runs_async(plugin)) {
		let key = cargo_dependency_key(app, &plugin.package_name, &plugin.crate_name)?;
		features.push(format!("{key}/async-host"));

		// Features the app's options for the plugin turn on, such as the
		// `xr` plugin's `depth-estimation` for `depth-model`.
		for feature in &plugin.enabled_features {
			anyhow::ensure!(
				packages
					.get(&plugin.package_id)
					.is_some_and(|package| package.features.contains_key(feature)),
				"plugin `{}` turns on feature `{feature}` for its options, but {} has no such \
				 feature",
				plugin.name,
				plugin.package_name
			);
			features.push(format!("{key}/{feature}"));
		}
	}

	if !features.is_empty() {
		features.push(bridge_feature(app, node, packages, "async-host")?);
	}

	Ok(features)
}

/// The app's direct `leptoskit_bridge_ffi` dependency's `feature`, named
/// under the key the app's manifest gives the dependency.
pub(super) fn bridge_feature(
	app: &Package,
	node: &Node,
	packages: &BTreeMap<&String, &Package>,
	feature: &str,
) -> Result<String> {
	let bridge_alias = node
		.deps
		.iter()
		.filter(|dependency| normal_dependency(dependency))
		.find(|dependency| {
			packages
				.get(&dependency.pkg)
				.is_some_and(|package| package.name == "leptoskit_bridge_ffi")
		})
		.context("bridge alias missing")?;
	Ok(format!(
		"{}/{feature}",
		cargo_dependency_key(app, "leptoskit_bridge_ffi", &bridge_alias.name)?
	))
}

fn cargo_dependency_key<'a>(
	app: &'a Package,
	package_name: &str,
	rust_alias: &str,
) -> Result<&'a str> {
	let dependency = app
		.dependencies
		.iter()
		.find(|dependency| {
			dependency.kind.is_none()
				&& dependency.name == package_name
				&& dependency
					.rename
					.as_ref()
					.is_none_or(|rename| rename.replace('-', "_") == rust_alias)
		})
		.with_context(|| format!("Cargo dependency key missing for `{rust_alias}`"))?;
	Ok(dependency.rename.as_deref().unwrap_or(&dependency.name))
}

fn synthesize_updater_options(config: &leptoskit_config::LeptoskitConfig) -> toml::Table {
	use leptoskit_config::UpdaterMode;
	use leptoskit_config::UpdaterProvider;
	use leptoskit_config::UpdaterSigningPolicy;

	let updater = &config.updater;
	let provider = updater.effective_provider(config.cloud.as_ref());
	let mut table = toml::Table::new();
	table.insert(
		"current_version".into(),
		toml::Value::String(config.app.version.to_string()),
	);
	table.insert(
		"provider".into(),
		toml::Value::String(match provider {
			UpdaterProvider::Cloud => "cloud".into(),
			UpdaterProvider::Custom => "custom".into(),
		}),
	);
	let server = if !updater.server.trim().is_empty() {
		updater.server.clone()
	} else if let Some(cloud) = &config.cloud {
		cloud
			.url
			.clone()
			.unwrap_or_else(|| leptoskit_config::cloud::DEFAULT_CLOUD_URL.to_owned())
	} else {
		String::new()
	};

	table.insert("server".into(), toml::Value::String(server));

	if let Some(cloud) = &config.cloud {
		if let Some(org) = &cloud.organization {
			table.insert("org".into(), toml::Value::String(org.to_string()));
		}

		if let Some(project) = &cloud.project {
			table.insert("project".into(), toml::Value::String(project.to_string()));
		}
	}

	table.insert(
		"env".into(),
		toml::Value::String(updater.environment.clone()),
	);
	table.insert(
		"channel".into(),
		toml::Value::String(updater.channel.clone()),
	);
	table.insert(
		"mode".into(),
		toml::Value::String(match updater.mode {
			UpdaterMode::Prompt => "prompt".into(),
			UpdaterMode::ForceBackground => "force_background".into(),
			UpdaterMode::InstallOnQuit => "install_on_quit".into(),
		}),
	);
	table.insert(
		"auto_download".into(),
		toml::Value::Boolean(updater.auto_download),
	);
	table.insert(
		"install_on_quit".into(),
		toml::Value::Boolean(updater.install_on_quit),
	);

	if updater.check_interval_secs > 0 {
		table.insert(
			"auto_check_interval_secs".into(),
			toml::Value::Integer(i64::try_from(updater.check_interval_secs).unwrap_or(3600)),
		);
	}

	table.insert(
		"allow_prerelease".into(),
		toml::Value::Boolean(updater.allow_prerelease),
	);
	table.insert(
		"public_keys".into(),
		toml::Value::Array(
			updater
				.public_keys
				.iter()
				.cloned()
				.map(toml::Value::String)
				.collect(),
		),
	);

	let policy_str = |p: UpdaterSigningPolicy| match p {
		UpdaterSigningPolicy::Required => "required",
		UpdaterSigningPolicy::Optional => "optional",
	};

	let mut signing = toml::Table::new();
	signing.insert(
		"macos".into(),
		toml::Value::String(policy_str(updater.signing.macos).into()),
	);
	signing.insert(
		"windows".into(),
		toml::Value::String(policy_str(updater.signing.windows).into()),
	);
	signing.insert(
		"linux".into(),
		toml::Value::String(policy_str(updater.signing.linux).into()),
	);
	table.insert("signing".into(), toml::Value::Table(signing));

	let mut retention = toml::Table::new();
	retention.insert(
		"retain_previous_versions".into(),
		toml::Value::Integer(i64::try_from(updater.retain_previous_versions).unwrap_or(1)),
	);
	retention.insert(
		"max_cache_bytes".into(),
		toml::Value::Integer(
			i64::try_from(updater.max_cache_mib.saturating_mul(1024 * 1024))
				.unwrap_or(512 * 1024 * 1024),
		),
	);
	retention.insert("auto_cleanup".into(), toml::Value::Boolean(true));
	table.insert("retention".into(), toml::Value::Table(retention));
	table.insert(
		"allow_http".into(),
		toml::Value::Boolean(updater.allow_http),
	);
	table
}
