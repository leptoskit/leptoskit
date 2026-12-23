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
	let inputs = native_inputs(&generated, &request)?;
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

fn ios_project_digest(dir: &Path, bytes: &[u8], request: &Request) -> Result<String> {
	let project = std::str::from_utf8(bytes)?;
	let version = &request.candidate.version;
	let setting = format!("MARKETING_VERSION = {version}; CURRENT_PROJECT_VERSION = 1;");
	let app = format!("PRODUCT_BUNDLE_IDENTIFIER = {};", request.app_id);
	let tests = format!(
		"PRODUCT_NAME = AppUITests; PRODUCT_BUNDLE_IDENTIFIER = \"{}.uitests\";",
		request.app_id
	);

	// The generator writes one line per build configuration. Both app
	// configurations must pair this identity with the version settings.
	ensure!(
		project
			.lines()
			.filter(|line| line.contains(&setting) && line.contains(&app))
			.count() == 2
			&& project.matches("MARKETING_VERSION").count() == 2
			&& project.matches("CURRENT_PROJECT_VERSION").count() == 2
			&& project.matches("PRODUCT_BUNDLE_IDENTIFIER").count()
				== 2 + project.matches(&tests).count(),
		"unexpected generated iOS identity or version"
	);
	ensure!(
		!project.contains("CODE_SIGN_ENTITLEMENTS")
			|| dir
				.join("App.entitlements")
				.symlink_metadata()
				.is_ok_and(|m| m.is_file() && m.len() > 0),
		"missing generated entitlements"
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
fn native_inputs(dir: &Path, request: &Request) -> Result<BTreeMap<String, String>> {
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
		let digest = native_input_digest(dir, request, &path, &bytes)?;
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
fn native_input_digest(dir: &Path, request: &Request, path: &str, bytes: &[u8]) -> Result<String> {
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
		("ios", "Host.xcodeproj/project.pbxproj") => ios_project_digest(dir, bytes, request),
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
