//! Only the layout produced by the single-executable AppKit host is supported.

use std::fs;
use std::io::Read as _;
use std::num::NonZeroU64;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_config::LeptoskitConfig;
use plist::Value;
use walkdir::WalkDir;

use crate::publish::tools::Runner;
use crate::publish::tools::Tool;

const INFO: &str = "Contents/Info.plist";
const EXECUTABLE: &str = "Contents/MacOS/App";
const GUEST: &str = "Contents/Resources/app.wasm";
const RELEASE: &str = "LeptosKitUnsignedReleaseWithoutCodePush";

/// The ad-hoc signature seals this build's configuration. Only write the
/// assembled copy, never a host's (possibly generated) source plist.
pub(in crate::native) fn mark_release(
	info: &mut plist::Dictionary,
	config: &LeptoskitConfig,
	build: Option<u64>,
) -> Result<()> {
	info.insert(RELEASE.into(), (!config.codepush.enabled).into());

	if let Some(build) = build {
		ensure!(build > 0, "--build-number must be positive");
		info.insert("CFBundleVersion".into(), build.to_string().into());
		info.insert(
			"CFBundleShortVersionString".into(),
			config.app.version.to_string().into(),
		);
	}

	Ok(())
}

pub(super) fn stage(
	source: &Path,
	app: &Path,
	config: &LeptoskitConfig,
	build: NonZeroU64,
	runner: &dyn Runner,
) -> Result<()> {
	ensure!(
		source.extension().is_some_and(|e| e == "app") && source.symlink_metadata()?.is_dir(),
		"expected an unsigned .app directory"
	);

	for entry in WalkDir::new(source).follow_root_links(false).min_depth(1) {
		let entry = entry?;
		let relative = entry.path().strip_prefix(source)?;
		let name = relative.to_str().context("expected a UTF-8 bundle path")?;
		#[cfg(windows)]
		let name = &*name.replace('\\', "/");

		let ty = entry.file_type();
		let allowed = if ty.is_dir() {
			matches!(
				name,
				"Contents" | "Contents/MacOS" | "Contents/_CodeSignature"
			) || relative.starts_with("Contents/Resources")
		} else {
			ty.is_file()
				&& (matches!(
					name,
					INFO | EXECUTABLE | "Contents/_CodeSignature/CodeResources"
				) || relative.starts_with("Contents/Resources"))
		};

		ensure!(
			allowed && !nested_code(entry.path()),
			"unsupported helper, nested code or link at {name}"
		);

		let to = app.join(relative);

		if ty.is_dir() {
			fs::create_dir_all(to)?;
		} else {
			fs::copy(entry.path(), &to)?;
			check_staged_file(&to, name)?;
		}
	}

	ensure!(app.join(EXECUTABLE).is_file(), "missing host executable");
	let guest = fs::read(app.join(GUEST)).context("read staged app.wasm")?;
	ensure!(
		wasmparser::Parser::is_core_wasm(&guest),
		"expected a core WebAssembly module in app.wasm"
	);
	wasmparser::validate(&guest).context("invalid app.wasm")?;

	let path = app.join(INFO);
	let mut value = Value::from_file(&path).context("read app Info.plist")?;
	let info = value
		.as_dictionary_mut()
		.context("expected an Info.plist dictionary")?;

	ensure!(
		info.remove(RELEASE) == Some(Value::Boolean(true)),
		"rebuild with --release --unsigned and CodePush disabled"
	);

	let version = &config.app.version;
	ensure!(
		version.pre.is_empty() && version.build.is_empty(),
		"use a numeric app.version for the Mac App Store"
	);

	for (key, expected) in [
		("CFBundlePackageType", "APPL"),
		("CFBundleExecutable", "App"),
		("CFBundleIdentifier", &config.native.package_id),
		("CFBundleShortVersionString", &version.to_string()),
		("CFBundleVersion", &build.to_string()),
	] {
		ensure!(
			info.get(key).and_then(Value::as_string) == Some(expected),
			"missing or mismatched {key}, expected {expected}"
		);
	}

	ensure!(
		info.get("CFBundleSupportedPlatforms") == Some(&Value::Array(vec!["MacOSX".into()])),
		"CFBundleSupportedPlatforms must contain only MacOSX"
	);

	ensure!(
		info.get("ITSAppUsesNonExemptEncryption")
			.and_then(Value::as_boolean)
			.is_some(),
		"set ITSAppUsesNonExemptEncryption to the approved Boolean declaration in the macOS Info.plist"
	);

	ensure!(
		info.get("LSApplicationCategoryType")
			.and_then(Value::as_string)
			.is_some_and(category),
		"set a valid LSApplicationCategoryType in the macOS Info.plist"
	);

	ensure!(
		![
			"SMPrivilegedExecutables",
			"SMAuthorizedClients",
			"NSExtension",
			"XPCService",
			"LSEnvironment"
		]
		.iter()
		.any(|key| info.contains_key(key)),
		"unsupported helper or service declaration"
	);

	runner.run(
		&Tool::new("/usr/bin/codesign")
			.args([
				"--verify",
				"--strict",
				"-R",
				"=!(certificate leaf[subject.CN] exists)",
			])
			.path(app),
	)?;
	value.to_file_xml(path)?;
	Ok(())
}

fn check_staged_file(path: &Path, name: &str) -> Result<()> {
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;

		ensure!(
			(path.metadata()?.permissions().mode() & 0o111 != 0) == (name == EXECUTABLE),
			"only {EXECUTABLE} may be executable, check {name}"
		);
	}

	let mut magic = Vec::new();
	fs::File::open(path)?.take(4).read_to_end(&mut magic)?;
	let native = matches!(
		magic.as_slice(),
		[0xfe, 0xed, 0xfa, 0xce | 0xcf]
			| [0xce | 0xcf, 0xfa, 0xed, 0xfe]
			| [0xca, 0xfe, 0xba, 0xbe | 0xbf]
			| [0xbe | 0xbf, 0xba, 0xfe, 0xca]
	);
	ensure!(
		native == (name == EXECUTABLE) && !magic.starts_with(b"#!"),
		"unexpected code at {name}"
	);

	Ok(())
}

fn nested_code(path: &Path) -> bool {
	let name = path
		.file_name()
		.unwrap_or_default()
		.to_string_lossy()
		.to_ascii_lowercase();
	matches!(
		name.as_str(),
		"launchagents" | "launchdaemons" | "loginitems" | "helpers" | "privilegedhelpertools"
	) || matches!(
		name.rsplit_once('.').map(|(_, suffix)| suffix),
		Some(
			"app"
				| "appex" | "xpc"
				| "framework"
				| "dylib" | "bundle"
				| "plugin" | "kext"
				| "systemextension"
		)
	)
}

fn category(uti: &str) -> bool {
	matches!(
		uti.strip_prefix("public.app-category."),
		Some(
			"business"
				| "developer-tools"
				| "education"
				| "entertainment"
				| "finance" | "games"
				| "graphics-design"
				| "healthcare-fitness"
				| "lifestyle"
				| "medical" | "music"
				| "news" | "photography"
				| "productivity"
				| "reference"
				| "social-networking"
				| "sports" | "travel"
				| "utilities"
				| "video" | "weather"
				| "action-games"
				| "adventure-games"
				| "arcade-games"
				| "board-games"
				| "card-games"
				| "casino-games"
				| "dice-games"
				| "educational-games"
				| "family-games"
				| "kids-games"
				| "music-games"
				| "puzzle-games"
				| "racing-games"
				| "role-playing-games"
				| "simulation-games"
				| "sports-games"
				| "strategy-games"
				| "trivia-games"
				| "word-games"
		)
	)
}
