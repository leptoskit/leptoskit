use std::cell::RefCell;

use clap::Parser;

use super::*;
use crate::cli::Cli;
use crate::cli::Command;
use crate::native::NativeCommand;

const TEAM_ID: &str = "ABCDE12345";
const ID: &str = "com.example.notes";
const APP: &str = "Apple Distribution: Example (ABCDE12345)";
const INSTALLER: &str = "3rd Party Mac Developer Installer: Example (ABCDE12345)";
const TRUSTED: &str = "Status: signed by a developer certificate issued by Apple (Development)";
const LEAF: &[u8] = b"fixture certificate";

fn dictionary<const N: usize>(entries: [(&str, Value); N]) -> Value {
	Value::Dictionary(entries.into_iter().collect())
}

fn xml(value: &Value) -> String {
	let mut data = Vec::new();
	value.to_writer_xml(&mut data).unwrap();
	String::from_utf8(data).unwrap()
}

struct Mac {
	seen: RefCell<Vec<Tool>>,
	profile: Value,
	signed: Value,
	report: String,
	write_pkg: bool,
	fail: Option<usize>,
}

impl Mac {
	fn record(&self, tool: &Tool) -> Result<()> {
		let mut seen = self.seen.borrow_mut();
		seen.push(tool.clone());
		ensure!(Some(seen.len()) != self.fail, "simulated tool failure");
		Ok(())
	}
}

impl Runner for Mac {
	fn run(&self, tool: &Tool) -> Result<()> {
		self.record(tool)?;
		match tool.program.as_str() {
			"/usr/bin/productbuild" if self.write_pkg => {
				fs::write(tool.args.last().unwrap(), "signed package")?;
			}
			"/usr/bin/codesign" | "/usr/bin/productbuild" => {}
			_ => panic!("unexpected tool {tool:?}"),
		}
		Ok(())
	}

	fn output(&self, tool: &Tool) -> Result<String> {
		self.record(tool)?;
		match tool.program.as_str() {
			"/usr/bin/security" => {
				assert_eq!(fs::read(tool.args.last().unwrap())?, b"profile");
				Ok(xml(&self.profile))
			}
			"/usr/bin/codesign" => {
				fs::write(tool.dir.as_ref().unwrap().join("cert0"), LEAF)?;
				Ok(xml(&self.signed))
			}
			"/usr/sbin/pkgutil" => Ok(self.report.clone()),
			_ => panic!("unexpected tool {tool:?}"),
		}
	}
}

struct Fixture {
	root: tempfile::TempDir,
	config: LeptoskitConfig,
	opts: Options,
	mac: Mac,
}

impl Fixture {
	fn new() -> Self {
		let root = tempfile::tempdir().unwrap();
		let dir = root.path();
		let mut config = LeptoskitConfig::default();
		config.native.package_id = ID.into();
		config.native.apple_team_id = Some(TEAM_ID.into());
		config.app.version = "2.3.4".parse().unwrap();
		let opts = Options {
			app: dir.join("App.app"),
			approved_entitlements: dir.join("Store.entitlements"),
			provisioning_profile: dir.join("Store.provisionprofile"),
			team_id: TEAM_ID.into(),
			app_identity: APP.into(),
			installer_identity: INSTALLER.into(),
			build_number: NonZeroU64::new(42).unwrap(),
			out: dir.join("My Notes.pkg"),
		};
		let contents = opts.app.join("Contents");
		fs::create_dir_all(contents.join("MacOS")).unwrap();
		fs::create_dir_all(contents.join("Resources")).unwrap();
		let binary = contents.join("MacOS/App");
		fs::write(&binary, [0xcf, 0xfa, 0xed, 0xfe]).unwrap();
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt as _;
			fs::set_permissions(binary, fs::Permissions::from_mode(0o755)).unwrap();
		}
		fs::write(contents.join("Resources/app.wasm"), b"\0asm\x01\0\0\0").unwrap();
		let mut info = dictionary([
			("CFBundlePackageType", "APPL".into()),
			("CFBundleIdentifier", ID.into()),
			("CFBundleExecutable", "App".into()),
			("CFBundleVersion", "1".into()),
			("CFBundleShortVersionString", "0.1.0".into()),
			(
				"CFBundleSupportedPlatforms",
				Value::Array(vec!["MacOSX".into()]),
			),
			("ITSAppUsesNonExemptEncryption", true.into()),
			(
				"LSApplicationCategoryType",
				"public.app-category.finance".into(),
			),
		]);
		mark_release(info.as_dictionary_mut().unwrap(), &config, Some(42)).unwrap();
		info.to_file_xml(contents.join("Info.plist")).unwrap();
		fs::write(dir.join("build.json"), r#"{"build":42}"#).unwrap();
		fs::write(&opts.provisioning_profile, "profile").unwrap();
		let ids = [
			(TEAM, Value::from(TEAM_ID)),
			(APP_ID, format!("{TEAM_ID}.{ID}").into()),
		];
		let signed = dictionary([
			ids[0].clone(),
			ids[1].clone(),
			(SANDBOX, true.into()),
			(CLIENT, true.into()),
		]);
		signed.to_file_xml(&opts.approved_entitlements).unwrap();
		let profile = dictionary([
			("TeamIdentifier", Value::Array(vec![TEAM_ID.into()])),
			("Platform", Value::Array(vec!["OSX".into()])),
			(
				"ExpirationDate",
				plist::Date::from_xml_format("2099-01-01T00:00:00Z")
					.unwrap()
					.into(),
			),
			("Entitlements", dictionary(ids)),
			(
				"DeveloperCertificates",
				Value::Array(vec![Value::Data(LEAF.to_vec())]),
			),
		]);
		let mac = Mac {
			seen: RefCell::default(),
			profile,
			signed,
			report: format!("{TRUSTED}\n   Certificate Chain:\n    1. {INSTALLER}\n"),
			write_pkg: true,
			fail: None,
		};
		Self {
			root,
			config,
			opts,
			mac,
		}
	}

	fn package(&self) -> Result<()> {
		self.opts.package(self.root.path(), &self.config, &self.mac)
	}

	fn rejected(&self, error: &str) {
		let message = format!("{:#}", self.package().unwrap_err());
		assert!(message.contains(error), "{message} should contain {error}");
		assert!(!self.opts.out.exists());
	}

	fn change_info(&self, key: &str, value: Value) {
		let path = self.opts.app.join("Contents/Info.plist");
		let mut info = Value::from_file(&path).unwrap();
		info.as_dictionary_mut().unwrap().insert(key.into(), value);
		info.to_file_xml(path).unwrap();
	}
}

#[test]
fn command_requires_every_input_and_a_fixed_positive_build() {
	let mut args = vec![
		"lk",
		"native",
		"package-mac-app-store",
		"--app",
		"App.app",
		"--approved-entitlements",
		"store.plist",
		"--team-id",
		TEAM_ID,
		"--provisioning-profile",
		"store.provisionprofile",
		"--app-identity",
		APP,
		"--installer-identity",
		INSTALLER,
		"--out",
		"Notes.pkg",
		"--build-number",
		"42",
	];
	assert!(matches!(
		Cli::try_parse_from(&args).unwrap().command,
		Command::Native {
			command: NativeCommand::PackageMacAppStore(_)
		}
	));
	for i in (3..args.len()).step_by(2) {
		let mut missing = args.clone();
		missing.drain(i..i + 2);
		assert!(Cli::try_parse_from(missing).is_err());
	}
	args.pop();
	for invalid in ["0", "auto", "-1", "1.2"] {
		assert!(Cli::try_parse_from(args.iter().copied().chain([invalid])).is_err());
	}
}

#[test]
fn signs_a_copy_and_verifies_the_app_and_package_before_delivery() {
	let f = Fixture::new();
	let path = f.opts.app.join("Contents/Info.plist");
	let before = fs::read(&path).unwrap();
	let info = Value::from_file(&path).unwrap().into_dictionary().unwrap();
	assert_eq!(info["CFBundleVersion"].as_string(), Some("42"));
	assert_eq!(
		info["CFBundleShortVersionString"].as_string(),
		Some("2.3.4")
	);
	f.package().unwrap();
	assert_eq!(fs::read(path).unwrap(), before);
	assert!(
		!f.opts
			.app
			.join("Contents/embedded.provisionprofile")
			.exists()
	);
	assert_eq!(fs::read_to_string(&f.opts.out).unwrap(), "signed package");
	let calls = f.mac.seen.borrow();
	assert_eq!(calls.len(), 7);
	let app = &calls[0].args[4];
	assert!(Path::new(app).ends_with("My Notes.app"));
	assert!(!Path::new(app).exists());
	assert_eq!(calls[0].args[..3], ["--verify", "--strict", "-R"]);
	assert_eq!(calls[1].args[..3], ["cms", "-D", "-i"]);
	assert_eq!(
		calls[2].args[..5],
		[
			"--force",
			"--sign",
			APP,
			"--timestamp=none",
			"--entitlements"
		]
	);
	assert_eq!(calls[2].args.last(), Some(app));
	assert!(calls[3].args[3].contains(APP) && calls[3].args[3].contains(ID));
	assert_eq!(
		calls[4].args[..5],
		[
			"--display",
			"--entitlements",
			"-",
			"--xml",
			"--extract-certificates=cert"
		]
	);
	assert_eq!(
		calls[5].args[..5],
		["--component", app, "/Applications", "--sign", INSTALLER]
	);
	assert_eq!(calls[6].args, ["--check-signature", &calls[5].args[5]]);
}

#[test]
fn rejects_incompatible_config_and_identity_names_before_running_tools() {
	let mut f = Fixture::new();
	f.config.codepush.enabled = true;
	f.rejected("CodePush");
	f.change_info("LeptosKitUnsignedReleaseWithoutCodePush", false.into());
	f.config.codepush.enabled = false;
	f.rejected("CodePush");
	f.config.native.widgets = vec![leptoskit_config::widgets::WidgetConfig {
		kind: "status".into(),
		name: "Status".into(),
		description: String::new(),
		sizes: vec![leptoskit_config::widgets::WidgetSize::Small],
	}];
	f.rejected("native.widgets");
	f.config.native.widgets.clear();
	f.config.native.apple_team_id = Some("AAAAA11111".into());
	f.rejected("--team-id");
	f.config.native.apple_team_id = None;
	for wrong in [
		"Developer ID Application: Example (ABCDE12345)",
		"Apple Distribution: Example (AAAAA11111)",
		"Apple Distribution",
		INSTALLER,
	] {
		f.opts.app_identity = wrong.into();
		f.rejected("application identity");
	}
	f.opts.app_identity = APP.into();
	for wrong in [
		"Developer ID Installer: Example (ABCDE12345)",
		"3rd Party Mac Developer Installer: Example (AAAAA11111)",
		APP,
	] {
		f.opts.installer_identity = wrong.into();
		f.rejected("installer identity");
	}
	assert!(f.mac.seen.borrow().is_empty());
}

#[test]
fn requires_the_declared_encryption_answer_and_exact_mac_platform() {
	let f = Fixture::new();
	let path = f.opts.app.join("Contents/Info.plist");
	let mut info = Value::from_file(&path).unwrap();
	info.as_dictionary_mut()
		.unwrap()
		.remove("ITSAppUsesNonExemptEncryption");
	info.to_file_xml(&path).unwrap();
	f.rejected("ITSAppUsesNonExemptEncryption");
	f.change_info("ITSAppUsesNonExemptEncryption", "false".into());
	f.rejected("ITSAppUsesNonExemptEncryption");
	f.change_info("ITSAppUsesNonExemptEncryption", false.into());
	f.change_info(
		"CFBundleSupportedPlatforms",
		Value::Array(vec!["MacOSX".into(), "iPhoneOS".into()]),
	);
	f.rejected("CFBundleSupportedPlatforms");
	assert!(f.mac.seen.borrow().is_empty());
	f.change_info(
		"CFBundleSupportedPlatforms",
		Value::Array(vec!["MacOSX".into()]),
	);
	f.package().unwrap();
}

#[test]
fn rejects_stale_metadata_and_daemon_declarations() {
	for (key, wrong) in [
		("CFBundleIdentifier", "com.example.stale"),
		("CFBundleShortVersionString", "1.0.0"),
		("CFBundleVersion", "43"),
		("CFBundleExecutable", "Other"),
		("LSApplicationCategoryType", "public.app-category.invalid"),
		("SMPrivilegedExecutables", "daemon"),
	] {
		let f = Fixture::new();
		f.change_info(key, wrong.into());
		f.rejected(if key == "SMPrivilegedExecutables" {
			"helper"
		} else {
			key
		});
		assert!(f.mac.seen.borrow().is_empty());
	}
	let f = Fixture::new();
	fs::write(f.root.path().join("build.json"), r#"{"build":41}"#).unwrap();
	f.rejected("build.json");
}

#[test]
fn rejects_invalid_guests_before_running_any_platform_tool() {
	for guest in [
		&b"\0asm"[..],                // Truncated header.
		b"\0asm\x01\0\0\0\x08\x01\0", // Start function 0 does not exist.
		b"\0asm\x0d\0\x01\0",         // Empty WebAssembly component.
	] {
		let f = Fixture::new();
		fs::write(f.opts.app.join("Contents/Resources/app.wasm"), guest).unwrap();

		f.rejected("app.wasm");
		assert!(f.mac.seen.borrow().is_empty());
	}
}

#[test]
fn rejects_nested_code_even_when_disguised_as_a_resource() {
	for path in [
		"Library/LaunchDaemons/com.example.plist",
		"Helpers/child",
		"PlugIns/a.appex",
		"MacOS/extra",
		"Resources/inner.XPC",
		"Resources/hidden",
	] {
		let f = Fixture::new();
		let nested = f.opts.app.join("Contents").join(path);
		fs::create_dir_all(nested.parent().unwrap()).unwrap();
		fs::write(nested, [0xfe, 0xed, 0xfa, 0xcf]).unwrap();
		f.rejected(if path.ends_with("hidden") {
			"unexpected code"
		} else {
			"unsupported"
		});
		assert!(f.mac.seen.borrow().is_empty());
	}
	#[cfg(unix)]
	{
		let f = Fixture::new();
		std::os::unix::fs::symlink(
			&f.opts.approved_entitlements,
			f.opts.app.join("Contents/Resources/link"),
		)
		.unwrap();
		f.rejected("link");
	}
}

#[test]
fn rejects_unreviewed_privileges_and_missing_sandbox() {
	for (key, value) in [
		(SANDBOX, false.into()),
		(TEAM, "OTHER".into()),
		(APP_ID, "ABCDE12345.*".into()),
		(
			"com.apple.security.cs.allow-unsigned-executable-memory",
			true.into(),
		),
		("com.apple.security.get-task-allow", true.into()),
		("com.apple.security.network.server", true.into()),
		(CLIENT, "true".into()),
	] {
		let f = Fixture::new();
		let mut plist = f.mac.signed.clone();
		plist.as_dictionary_mut().unwrap().insert(key.into(), value);
		plist.to_file_xml(&f.opts.approved_entitlements).unwrap();
		assert!(f.package().is_err());
		assert!(f.mac.seen.borrow().is_empty());
	}
}

#[test]
fn rejects_wrong_platform_team_expiration_devices_and_profile_grants_before_signing() {
	for (key, value) in [
		("Platform", Value::Array(vec!["iOS".into()])),
		("TeamIdentifier", Value::Array(vec!["OTHER".into()])),
		("ProvisionedDevices", Value::Array(vec![])),
		("ProvisionsAllDevices", true.into()),
		(
			"ExpirationDate",
			plist::Date::from_xml_format("2000-01-01T00:00:00Z")
				.unwrap()
				.into(),
		),
		("DeveloperCertificates", Value::Array(vec![])),
		(APP_ID, "ABCDE12345.*".into()),
		(TEAM, "OTHER".into()),
		("get-task-allow", true.into()),
	] {
		let mut f = Fixture::new();
		let data = f.mac.profile.as_dictionary_mut().unwrap();
		let dict = if matches!(key, APP_ID | TEAM | "get-task-allow") {
			data.get_mut("Entitlements")
				.unwrap()
				.as_dictionary_mut()
				.unwrap()
		} else {
			data
		};
		dict.insert(key.into(), value);
		assert!(f.package().is_err(), "{key}");
		assert_eq!(f.mac.seen.borrow().len(), 2, "{key}");
	}
}

#[test]
fn never_delivers_stale_missing_or_unverified_output() {
	let mut f = Fixture::new();
	fs::write(&f.opts.out, "stale").unwrap();
	assert!(f.package().is_err());
	assert_eq!(fs::read_to_string(&f.opts.out).unwrap(), "stale");
	assert!(f.mac.seen.borrow().is_empty());
	fs::remove_file(&f.opts.out).unwrap();
	f.mac.write_pkg = false;
	f.rejected("did not write");
	f.mac.write_pkg = true;
	f.mac.report = format!("{TRUSTED}\n1. wrong\n2. {INSTALLER}");
	f.rejected("installer identity");
	f.mac.report = format!("Status: signed by untrusted certificate\n1. {INSTALLER}");
	f.rejected("untrusted package");
	f.mac.profile.as_dictionary_mut().unwrap().insert(
		"DeveloperCertificates".into(),
		Value::Array(vec![Value::Data(vec![0])]),
	);
	f.rejected("app signer");
	f.mac.signed.as_dictionary_mut().unwrap().remove(SANDBOX);
	f.rejected("differ from approval");
	for step in 1..=7 {
		let mut f = Fixture::new();
		f.mac.fail = Some(step);
		f.rejected("simulated tool failure");
	}
}
