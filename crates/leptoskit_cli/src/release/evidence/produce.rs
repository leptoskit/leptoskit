//! Run the trusted generator ourselves. A previously populated, ignored
//! directory cannot establish which checkout or release profile wrote it.

use std::process::Command;
use std::process::Stdio;

use anyhow::bail;
use leptoskit_codepush::capability::HostCapabilityDescriptor;
use leptoskit_codepush::manifest::read_container;

use super::*;
use crate::native;
use crate::native::Target;
use crate::release::version;

pub(in crate::release) fn produce(input: &Path, data: &Path, out: &str) -> Result<FileDigest> {
	capture(&std::env::current_dir()?, input, data, out, |request| {
		let status = Command::new(std::env::current_exe()?)
			.env("LEPTOSKIT_APP_TARGET", &request.target)
			.args([
				"release",
				"prepare-evidence",
				&request.platform,
				"--build-number",
				&request.candidate.build.to_string(),
			])
			.stdout(Stdio::from(std::io::stderr()))
			.status()?;
		ensure!(status.success(), "native release preparation failed");
		Ok(())
	})
}

fn clean(root: &Path, commit: &str) -> Result<()> {
	let git = |args: &[&str]| -> Result<String> {
		let output = crate::git::command(root)
			.env("GIT_NO_REPLACE_OBJECTS", "1")
			.env("GIT_NO_LAZY_FETCH", "1")
			.env("GIT_ALLOW_PROTOCOL", "")
			.args(args)
			.output()?;
		ensure!(output.status.success(), "could not check release checkout");
		Ok(String::from_utf8(output.stdout)?)
	};
	ensure!(
		git(&["rev-parse", "--show-prefix"])?.trim().is_empty()
			&& git(&["rev-parse", "--verify", "HEAD"])?.trim() == commit
			&& git(&[
				"status",
				"--porcelain",
				"--untracked-files=all",
				"--ignore-submodules=none"
			])?
			.is_empty(),
		"expected a clean Git root at the pinned candidate commit"
	);
	Ok(())
}

fn regular(path: &Path) -> Result<PathBuf> {
	let absolute = std::path::absolute(path)?;
	ensure!(
		absolute == path.canonicalize()? && absolute.symlink_metadata()?.is_file(),
		"expected a regular file without symlinks or traversal: {}",
		path.display()
	);
	Ok(absolute)
}

pub(in crate::release) fn capture(
	root: &Path,
	input: &Path,
	data: &Path,
	out: &str,
	prepare: impl FnOnce(&Request) -> Result<()>,
) -> Result<FileDigest> {
	let input = regular(input)?;
	let parent = input.parent().context("missing request directory")?;
	ensure!(
		!parent.starts_with(root)
			&& !out.is_empty()
			&& out != "."
			&& out != ".."
			&& out
				.bytes()
				.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
		"expected a directory name beside a request outside the checkout"
	);
	let output = parent.join(out);
	ensure!(
		!output.try_exists()? && !output.is_symlink(),
		"output already exists"
	);
	let data = fs::read(regular(data)?)?;
	let contract: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&data)?;
	ensure!(!contract.is_empty(), "empty data contract");
	let request: Request = serde_json::from_slice(&fs::read(&input)?)?;
	let (target, config) = preflight(root, &request)?;
	let generated = native::generated_dir(root, target);
	prepare(&request)?;
	clean(root, &request.candidate.commit)?;
	ensure!(
		generated.canonicalize()? == generated,
		"generated directory is a symlink"
	);
	let inputs = native_inputs(&generated, &request, &config)?;
	let codepush = fs::read(generated.join("mobile/codepush.json"))?;
	ensure!(
		inputs["mobile/codepush.json"] == hash_bytes(&codepush),
		"code push config changed during capture"
	);
	let update: UpdateConfiguration = serde_json::from_slice(&codepush)?;
	verify_config(&update, &request, &request.candidate, &config)?;
	let (guest, wasm) = runtimes(root, &generated, target, &config, &update)?;
	let host = serde_json::to_vec(&update.runtime)?;

	let stage = tempfile::tempdir_in(parent)?;
	let dir = stage.path();
	fs::create_dir(dir.join("native"))?;
	fs::write(dir.join("native/inputs.json"), serde_json::to_vec(&inputs)?)?;
	fs::write(dir.join("data.json"), &data)?;
	fs::write(dir.join("runtime.json"), &guest)?;
	fs::write(dir.join("host.json"), &host)?;
	fs::write(dir.join("codepush.json"), &codepush)?;
	fs::write(dir.join("app.wasm"), &wasm)?;
	let bytes = serde_json::to_vec(&Receipt {
		request_sha256: Some(request.approval_digest()?),
		shipped_sha256: request
			.shipped
			.and_then(|build| build.evidence)
			.map(|pin| pin.sha256),
		codepush_sha256: Some(hash_bytes(&codepush)),
		wasm_sha256: Some(hash_bytes(&wasm)),
		commit: request.candidate.commit,
		app_id: request.app_id,
		target: request.target,
		platform: request.platform,
		distribution: request.distribution,
		native: inventory(&dir.join("native"))?,
		data_sha256: hash_bytes(&data),
		runtime_sha256: hash_bytes(&guest),
		host_sha256: Some(hash_bytes(&host)),
	})?;
	fs::write(dir.join("receipt.json"), &bytes)?;
	fs::rename(dir, output)?;
	Ok(FileDigest {
		path: Path::new(out).join("receipt.json"),
		sha256: hash_bytes(&bytes),
	})
}

fn preflight(root: &Path, request: &Request) -> Result<(Target, LeptoskitConfig)> {
	let build = &request.candidate;

	let target = match request.platform.as_str() {
		"android" => Target::Android,
		"ios" => Target::Ios,
		_ => bail!("release evidence supports iOS and Android device builds"),
	};

	ensure!(
		!request.distribution.trim().is_empty(),
		"missing distribution"
	);
	version(build)?;
	let config = Snapshot::load(root, request, build)?.resolved(request)?;
	clean(root, &build.commit)?;
	ensure!(
		config.native.package_id == request.app_id,
		"resolved package ID differs"
	);
	let host = native::host_dir(root, target);

	regular(&host.join("Cargo.toml"))?;

	if target == Target::Android {
		let gradle = fs::read_to_string(regular(&host.join("app/build.gradle.kts"))?)?;
		ensure!(
			android_identity(&gradle, &request.app_id),
			"expected a single literal Android applicationId matching the target and no release suffix"
		);
	}

	let generated = native::generated_dir(root, target);
	let state = root.join(".leptoskit");
	ensure!(
		!state.is_symlink()
			&& !state.join("native.lock").is_symlink()
			&& !generated.try_exists()?
			&& !generated.is_symlink(),
		"prepare evidence in a fresh checkout without generated target files"
	);
	Ok((target, config))
}

fn runtimes(
	root: &Path,
	dir: &Path,
	target: Target,
	config: &LeptoskitConfig,
	update: &UpdateConfiguration,
) -> Result<(Vec<u8>, Vec<u8>)> {
	let read = |name: &str| fs::read(dir.join(name));
	let capabilities: HostCapabilityDescriptor =
		serde_json::from_slice(&read("capabilities.json")?)?;
	let host = &update.runtime;
	let guest = read("bundle/runtime.json")?;
	let runtime: RuntimeContract = serde_json::from_slice(&guest)?;
	ensure!(
		(update.track.is_some()
			|| update.channel
				== native::config::channel(root, &config.codepush.channel, target.platform()))
			&& host.shell == native::config::shell(root, config, target.platform())
			&& !host.shell.trim().is_empty()
			&& host.host.as_ref() == Some(&capabilities)
			&& capabilities.platform == target.platform().to_string()
			&& capabilities.flavor == target.flavor()
			&& capabilities.state_of(CAP_HOST_UPDATE_CODEPUSH).is_some()
			&& update.verify_guest(&runtime)? == ContractCompatibility::Verified,
		"unverified or mismatched release runtime"
	);
	let wasm = verified_guest_wasm(dir, update, &config.app.version, &guest)?;
	Ok((guest, wasm))
}

fn verified_guest_wasm(
	dir: &Path,
	update: &UpdateConfiguration,
	version: &semver::Version,
	guest: &[u8],
) -> Result<Vec<u8>> {
	let manifest = read_container(&fs::read(dir.join("mobile/app.lkb"))?)?.manifest;
	let wasm = fs::read(dir.join("bundle/app.wasm"))?;
	ensure!(
		manifest.app == update.app
			&& manifest.channel == update.channel
			&& manifest.version == *version
			&& manifest.build == 0
			&& manifest.entry == "app.wasm"
			&& manifest
				.file("runtime.json")
				.is_some_and(|f| f.hash == hash_bytes(guest))
			&& manifest.files.len() == 2
			&& manifest
				.file("app.wasm")
				.is_some_and(|f| f.size > 0 && f.hash == hash_bytes(&wasm)),
		"embedded guest differs from the release build"
	);
	Ok(wasm)
}

// Reject syntax that could hide a block boundary or copy debug settings.
fn obscures_android_identity(line: &str) -> bool {
	const UNSUPPORTED: &[&str] = &[
		"/*",
		"*/",
		"//",
		"\"\"\"",
		"`",
		"\\",
		"'",
		"initWith",
		"productFlavors",
		"androidComponents",
	];

	if UNSUPPORTED.iter().any(|token| line.contains(token))
		|| !line.matches('"').count().is_multiple_of(2)
	{
		return true;
	}

	// The block tracker below must never count braces inside string literals.
	line.split('"')
		.skip(1)
		.step_by(2)
		.any(|literal| literal.contains(['{', '}']))
}

// Recognize the scaffold's line-oriented Kotlin DSL only. In particular,
// never discard an applicationIdSuffix merely because it follows a debug block.
fn android_identity(gradle: &str, app_id: &str) -> bool {
	let expected = format!("applicationId = \"{app_id}\"");
	let mut blocks = Vec::new();
	let mut found = false;
	let mut debug_suffix = false;
	let mut lines = gradle
		.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty() && !line.starts_with("//"))
		.peekable();

	while let Some(line) = lines.next() {
		if obscures_android_identity(line) {
			return false;
		}

		if line == "debug {" && blocks == ["android {", "buildTypes {"] {
			if debug_suffix
				|| lines.next() != Some("applicationIdSuffix = \".kitdebug\"")
				|| lines.next() != Some("}")
			{
				return false;
			}

			debug_suffix = true;
			continue;
		}

		if line.to_ascii_lowercase().contains("applicationid") {
			if found
				|| line != expected
				|| blocks != ["android {", "defaultConfig {"]
				|| lines.peek().is_some_and(|s| s.starts_with(['.', '+', '?']))
			{
				return false;
			}

			found = true;
		}

		match line.matches(['{', '}']).collect::<String>().as_str() {
			"{" if line.ends_with('{') => blocks.push(line),
			"}" if line.starts_with('}') && blocks.pop().is_some() => {}
			"" | "{}" | "{{}}" => {}
			_ => return false,
		}
	}

	found && blocks.is_empty()
}

// A platform-specific key can override the unqualified value. Inspect all
// remaining key names without retaining unrelated settings or their values.
fn has_identity_override<'de, D: serde::Deserializer<'de>>(de: D) -> Result<bool, D::Error> {
	struct Overrides;

	impl<'de> serde::de::Visitor<'de> for Overrides {
		type Value = bool;

		fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			formatter.write_str("additional Info.plist entries")
		}

		fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<bool, M::Error> {
			const KEYS: &[&str] = &[
				"CFBundleIdentifier",
				"CFBundleShortVersionString",
				"CFBundleVersion",
			];
			let mut found = false;

			while let Some((key, _)) = map.next_entry::<String, serde::de::IgnoredAny>()? {
				found |= KEYS.iter().any(|base| key.starts_with(base));
			}

			Ok(found)
		}
	}

	de.deserialize_map(Overrides)
}

fn ios_identity(bytes: &[u8], app_id: &str) -> Result<()> {
	// Deserialize directly so duplicate identity keys fail instead of being
	// overwritten when constructing a plist dictionary.
	#[derive(Deserialize)]
	struct Identity {
		#[serde(rename = "CFBundleIdentifier")]
		id: String,
		#[serde(rename = "CFBundleShortVersionString")]
		version: String,
		#[serde(rename = "CFBundleVersion")]
		build: String,
		#[serde(flatten, deserialize_with = "has_identity_override")]
		has_override: bool,
	}
	let info: Identity =
		plist::from_reader_xml(bytes).context("invalid generated iOS Info.plist")?;
	ensure!(
		(info.id == app_id || info.id == "$(PRODUCT_BUNDLE_IDENTIFIER)")
			&& info.version == "$(MARKETING_VERSION)"
			&& info.build == "$(CURRENT_PROJECT_VERSION)"
			&& !info.has_override,
		"unexpected or ambiguous generated iOS Info.plist identity or version"
	);
	Ok(())
}

fn quoted_path(path: &Path) -> Result<String> {
	Ok(serde_json::to_string(
		path.to_str().context("native build path is not UTF-8")?,
	)?)
}

fn ensure_entitlements_file(path: &Path) -> Result<()> {
	ensure!(
		path.symlink_metadata()
			.is_ok_and(|meta| meta.is_file() && meta.len() > 0),
		"missing generated entitlements"
	);
	Ok(())
}

fn record_ios_config(mask: &mut u8, name: &str) -> Result<()> {
	let bit = match name {
		"Debug" => 1,
		"Release" => 2,
		_ => bail!("unexpected generated iOS build configuration"),
	};

	ensure!(
		*mask & bit == 0,
		"duplicate generated iOS build configuration"
	);
	*mask |= bit;
	Ok(())
}

const IOS_CONFIG_KEYS: &[&str] = &[
	"PRODUCT_NAME",
	"PRODUCT_BUNDLE_IDENTIFIER",
	"MARKETING_VERSION",
	"CURRENT_PROJECT_VERSION",
	"CODE_SIGN_ENTITLEMENTS",
	"APPLICATION_EXTENSION_API_ONLY",
];

/// Parses one generated `XCBuildConfiguration` line into its configuration
/// name and `buildSettings` pairs without accepting duplicate keys or masked
/// names that could hide an identity, version, or signing override.
fn parse_ios_build_config(line: &str) -> Result<(&str, BTreeMap<&str, &str>)> {
	let (_, rest) = line
		.split_once("isa = XCBuildConfiguration; name = ")
		.context("malformed generated iOS build configuration")?;
	let (name, rest) = rest
		.split_once("; buildSettings = { ")
		.context("malformed generated iOS build settings")?;
	let body = rest
		.trim_end()
		.strip_suffix("}; };")
		.context("malformed generated iOS build settings terminator")?;

	let mut settings = BTreeMap::new();
	let mut start = 0usize;
	let mut in_quotes = false;
	let mut escaped = false;

	for (index, &byte) in body.as_bytes().iter().enumerate() {
		match (in_quotes, escaped, byte) {
			(true, true, _) => escaped = false,
			(true, false, b'\\') => escaped = true,
			(true, false, b'"') => in_quotes = false,
			(false, _, b'"') => in_quotes = true,
			(false, _, b';') => {
				let entry = body[start..index].trim();
				let (key, value) = entry
					.split_once(" = ")
					.context("malformed generated iOS build setting")?;
				let (key, value) = (key.trim(), value.trim());
				ensure!(
					!key.is_empty() && !value.is_empty() && settings.insert(key, value).is_none(),
					"duplicate or malformed generated iOS build setting"
				);
				start = index + 1;
			}
			(true, false, _) | (false, _, _) => {}
		}
	}

	ensure!(
		!in_quotes && body[start..].trim().is_empty(),
		"unterminated generated iOS build settings"
	);

	// Reject any non-canonical key that looks like an identity, version, or
	// signing override (for example `OTHER_PRODUCT_NAME`).
	for key in settings.keys() {
		let is_sensitive = IOS_CONFIG_KEYS.iter().any(|known| key.contains(known));
		ensure!(
			!is_sensitive || IOS_CONFIG_KEYS.contains(key),
			"unexpected generated iOS build setting"
		);
	}

	Ok((name, settings))
}

fn check_app_config(
	settings: &BTreeMap<&str, &str>,
	app_id: &str,
	version: &str,
	app_entitlements_path: &Path,
	app_entitlements_quoted: &str,
	require_entitlements: bool,
) -> Result<()> {
	ensure!(
		settings.get("PRODUCT_BUNDLE_IDENTIFIER") == Some(&app_id)
			&& settings.get("MARKETING_VERSION") == Some(&version)
			&& settings.get("CURRENT_PROJECT_VERSION") == Some(&"1")
			&& !settings.contains_key("APPLICATION_EXTENSION_API_ONLY"),
		"unexpected generated iOS identity or version"
	);

	if let Some(&quoted) = settings.get("CODE_SIGN_ENTITLEMENTS") {
		ensure!(
			quoted == app_entitlements_quoted,
			"unexpected generated iOS app entitlements path"
		);
		ensure_entitlements_file(app_entitlements_path)
	} else {
		ensure!(
			!require_entitlements,
			"missing generated iOS app entitlements reference"
		);
		Ok(())
	}
}

fn check_widget_config(
	settings: &BTreeMap<&str, &str>,
	bundle_id: &str,
	version: &str,
	entitlements_path: &Path,
	entitlements_quoted: &str,
) -> Result<()> {
	ensure!(
		settings.get("PRODUCT_BUNDLE_IDENTIFIER") == Some(&bundle_id)
			&& settings.get("APPLICATION_EXTENSION_API_ONLY") == Some(&"YES")
			&& settings.get("MARKETING_VERSION") == Some(&version)
			&& settings.get("CURRENT_PROJECT_VERSION") == Some(&"1")
			&& settings.get("CODE_SIGN_ENTITLEMENTS") == Some(&entitlements_quoted),
		"unexpected generated iOS widget identity, version, or entitlements"
	);
	ensure_entitlements_file(entitlements_path)
}

/// Validates every identity, version, and entitlement configuration in the
/// generated iOS Xcode project before normalizing `MARKETING_VERSION`.
fn ios_project_digest(
	dir: &Path,
	bytes: &[u8],
	request: &Request,
	config: &LeptoskitConfig,
) -> Result<String> {
	let project = std::str::from_utf8(bytes)?;
	let version = request.candidate.version.as_str();
	let setting = format!("MARKETING_VERSION = {version}; CURRENT_PROJECT_VERSION = 1;");
	let tests_id = format!("\"{}.uitests\"", request.app_id);
	let widgets = native::widgets::apple::configured(config, false);
	let widget_name = native::widgets::apple::NAME;
	let widget_id = native::widgets::apple::bundle_id(config);
	let app_entitlements_path = dir.join("App.entitlements");
	let app_entitlements_quoted = quoted_path(&app_entitlements_path)?;
	let widget_entitlements_path = dir
		.join(widget_name)
		.join(format!("{widget_name}.entitlements"));
	let widget_entitlements_quoted = quoted_path(&widget_entitlements_path)?;

	// Any signing reference requires the app's file in both configurations,
	// even if the reference falls outside the parsed build settings.
	let require_entitlements = widgets || project.contains("CODE_SIGN_ENTITLEMENTS");
	let mut app_configs = 0u8;
	let mut test_configs = 0u8;
	let mut widget_configs = 0u8;

	// The generator writes one line per build configuration. Each present role
	// must have exactly one Debug and one Release configuration.
	for line in project.lines() {
		if !IOS_CONFIG_KEYS.iter().any(|marker| line.contains(marker)) {
			continue;
		}

		let (config_name, settings) = parse_ios_build_config(line)?;

		match settings.get("PRODUCT_NAME").copied() {
			Some("App") => {
				check_app_config(
					&settings,
					&request.app_id,
					version,
					&app_entitlements_path,
					&app_entitlements_quoted,
					require_entitlements,
				)?;
				record_ios_config(&mut app_configs, config_name)?;
			}

			Some("AppUITests") => {
				ensure!(
					settings.get("PRODUCT_BUNDLE_IDENTIFIER") == Some(&tests_id.as_str())
						&& !settings.contains_key("MARKETING_VERSION")
						&& !settings.contains_key("CURRENT_PROJECT_VERSION")
						&& !settings.contains_key("APPLICATION_EXTENSION_API_ONLY")
						&& !settings.contains_key("CODE_SIGN_ENTITLEMENTS"),
					"unexpected generated iOS UI test identity"
				);
				record_ios_config(&mut test_configs, config_name)?;
			}

			Some(name) if widgets && name == widget_name => {
				check_widget_config(
					&settings,
					&widget_id,
					version,
					&widget_entitlements_path,
					&widget_entitlements_quoted,
				)?;
				record_ios_config(&mut widget_configs, config_name)?;
			}

			_ => bail!("unexpected generated iOS identity or version"),
		}
	}

	let expected_widgets = if widgets { 3 } else { 0 };
	let expected_versions = if widgets { 4 } else { 2 };

	// Account for raw markers too, including any hidden in a setting's value
	// or outside the parsed build settings.
	let app_id = format!("PRODUCT_BUNDLE_IDENTIFIER = {};", request.app_id);
	ensure!(
		app_configs == 3
			&& (test_configs == 0 || test_configs == 3)
			&& widget_configs == expected_widgets
			&& project.matches(&setting).count() == expected_versions
			&& project.matches("MARKETING_VERSION").count() == expected_versions
			&& project.matches(&app_id).count() == 2,
		"unexpected generated iOS identity or version"
	);

	let normalized = project.replace(
		&setting,
		"MARKETING_VERSION = <app.version>; CURRENT_PROJECT_VERSION = 1;",
	);
	Ok(hash_bytes(normalized.as_bytes()))
}

// Include newly generated files by default, including conditional entitlements,
// resources, plugin sources, dependency declarations and copied Swift packages.
// The Cargo scratch tree, compiled libraries and guest payload are not inputs.
fn native_inputs(
	dir: &Path,
	request: &Request,
	config: &LeptoskitConfig,
) -> Result<BTreeMap<String, String>> {
	let mut inputs = BTreeMap::new();
	let mut names = std::collections::BTreeSet::new();
	let scratch = dir.join("target");

	for entry in WalkDir::new(dir)
		.follow_root_links(false)
		.into_iter()
		.filter_entry(|entry| !entry.file_type().is_dir() || entry.path() != scratch)
	{
		let entry = entry?;

		if entry.file_type().is_dir() {
			continue;
		}

		ensure!(
			entry.file_type().is_file(),
			"expected regular generated inputs"
		);
		let path = entry
			.path()
			.strip_prefix(dir)?
			.to_str()
			.context("invalid input path")?
			.replace(std::path::MAIN_SEPARATOR, "/");
		ensure!(
			!path.contains('\\') && names.insert(path.to_lowercase()),
			"ambiguous generated input"
		);

		match path.as_str() {
			"app.cwasm"
			| "mobile/app.lkb"
			| "bundle/runtime.json"
			| "bundle/app.wasm"
			| "lib/libleptoskit_bridge_ffi.a" => continue,

			_ if path.starts_with("bundle/") => bail!("unexpected guest payload"),
			_ => {}
		}

		let bytes = fs::read(entry.path())?;
		let digest = native_input_digest(dir, request, config, &path, &bytes)?;
		inputs.insert(path, digest);
	}
	validate_inputs(&inputs, &request.platform)?;
	ensure!(
		dir.join("lib/libleptoskit_bridge_ffi.a").metadata()?.len() > 0,
		"missing host archive"
	);
	Ok(inputs)
}

// Normalize only the version fields that the generator rewrites on each build.
// An identity change must still change the native inventory.
fn native_input_digest(
	dir: &Path,
	request: &Request,
	config: &LeptoskitConfig,
	path: &str,
	bytes: &[u8],
) -> Result<String> {
	match (request.platform.as_str(), path) {
		("android", "version.properties") => {
			let properties = |version: &str| {
				format!(
					"# Generated by leptoskit from app.version.\nversionName={version}\nversionCode=1\n"
				)
			};
			ensure!(
				bytes == properties(&request.candidate.version).as_bytes(),
				"unexpected generated Android version"
			);
			Ok(hash_bytes(properties("<app.version>").as_bytes()))
		}
		("ios", "Info.plist") => {
			ios_identity(bytes, &request.app_id)?;
			Ok(hash_bytes(bytes))
		}
		("ios", "Host.xcodeproj/project.pbxproj") => {
			ios_project_digest(dir, bytes, request, config)
		}
		_ => Ok(hash_bytes(bytes)),
	}
}

pub(super) fn validate_inputs(inputs: &BTreeMap<String, String>, platform: &str) -> Result<()> {
	ensure!(
		inputs
			.values()
			.all(|digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())),
		"invalid generated input digest"
	);
	let required = if platform == "ios" {
		&[
			"Info.plist",
			"GeneratedPlugins.swift",
			"Host.xcodeproj/project.pbxproj",
			"Host.xcodeproj/xcshareddata/xcschemes/App.xcscheme",
			"packages/leptoskit_bridge_ffi/Package.swift",
		][..]
	} else {
		&[
			"AndroidManifest.xml",
			"CMakeLists.txt",
			"abi.txt",
			"ndk-path.txt",
			"version.properties",
			"plugin-dependencies.txt",
			"proguard-rules.pro",
			"sources/GeneratedPlugins.kt",
			"sources/LeptosKitView.kt",
			"sources/NativePlugin.kt",
		][..]
	};
	for path in required.iter().chain(&[
		"registrant.rs",
		"mobile/theme.json",
		"mobile/fonts.json",
		"mobile/codepush.json",
		"capabilities.json",
	]) {
		ensure!(
			inputs
				.get(*path)
				.is_some_and(|hash| *path == "plugin-dependencies.txt" || hash != &hash_bytes(&[])),
			"missing or empty generated input {path}"
		);
	}

	if platform == "android" {
		ensure!(
			inputs["abi.txt"] == hash_bytes(b"arm64-v8a"),
			"expected Android device ABI"
		);
	}

	Ok(())
}
