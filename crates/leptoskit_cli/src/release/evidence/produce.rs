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
		let id = format!("applicationId = \"{}\"", request.app_id);
		ensure!(
			gradle
				.lines()
				.map(str::trim)
				.filter(|line| line.starts_with("applicationId"))
				.eq([id.as_str()]),
			"expected a single literal Android applicationId matching the target"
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
	let manifest = read_container(&read("mobile/app.lkb")?)?.manifest;
	let wasm = read("bundle/app.wasm")?;
	ensure!(
		manifest.app == update.app
			&& manifest.channel == update.channel
			&& manifest.version == config.app.version
			&& manifest.build == 0
			&& manifest.entry == "app.wasm"
			&& manifest
				.file("runtime.json")
				.is_some_and(|f| f.hash == hash_bytes(&guest))
			&& manifest.files.len() == 2
			&& manifest
				.file("app.wasm")
				.is_some_and(|f| f.size > 0 && f.hash == hash_bytes(&wasm)),
		"embedded guest differs from the release build"
	);
	Ok((guest, wasm))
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

		let mut bytes = fs::read(entry.path())?;
		let version = &request.candidate.version;

		if path == "version.properties" && request.platform == "android" {
			ensure!(
				bytes
					== format!(
						"# Generated by leptoskit from app.version.\nversionName={version}\nversionCode=1\n"
					)
					.as_bytes(),
				"unexpected generated Android version"
			);
			bytes = b"# Generated by leptoskit from app.version.\nversionName=<app.version>\nversionCode=1\n".to_vec();
		} else if path == "Host.xcodeproj/project.pbxproj" && request.platform == "ios" {
			let project = std::str::from_utf8(&bytes)?;
			let setting = format!("MARKETING_VERSION = {version}; CURRENT_PROJECT_VERSION = 1;");
			// Two configurations of the app, and of each extension in it.
			let versions = project.matches(&setting).count();
			ensure!(
				versions >= 2
					&& versions.is_multiple_of(2)
					&& project.matches("MARKETING_VERSION").count() == versions
					&& project
						.matches(&format!("PRODUCT_BUNDLE_IDENTIFIER = {};", request.app_id))
						.count() == 2,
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
			bytes = project
				.replace(
					&setting,
					"MARKETING_VERSION = <app.version>; CURRENT_PROJECT_VERSION = 1;",
				)
				.into_bytes();
		}

		inputs.insert(path, hash_bytes(&bytes));
	}
	validate_inputs(&inputs, &request.platform)?;
	ensure!(
		dir.join("lib/libleptoskit_bridge_ffi.a").metadata()?.len() > 0,
		"missing host archive"
	);
	Ok(inputs)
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
