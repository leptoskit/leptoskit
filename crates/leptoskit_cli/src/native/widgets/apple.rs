//! The `WidgetKit` extension.
//!
//! `xcodebuild` builds it on macOS too, where the app itself is a Swift
//! package: only Xcode's build writes the App Intents metadata without which
//! a widget's buttons do nothing.

use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Context;
use anyhow::Result;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::widgets::WidgetSize;

use super::super::project::app_extension::AppExtension;
use super::super::project::ios::EXTENSION_SETTINGS;
use super::super::project::ios::marketing_version;
use super::super::project::write;
use super::super::registry::Registry;
use crate::native::Target;

/// The extension's name, which is also its executable's.
pub const NAME: &str = "Widgets";
/// The entitlement for storage an iOS app shares with its extensions.
pub const APP_GROUPS: &str = "com.apple.security.application-groups";
/// The `Info.plist` key that tells the app and its widgets which group that is.
pub const APP_GROUP_KEY: &str = "LeptosKitAppGroup";
/// The `Info.plist` key that tells the extension which app it belongs to.
const APP_KEY: &str = "LeptosKitWidgetApp";
/// Object ids after the Safari extension's.
const FIRST_ID: usize = 71;
const FIRST_FILE_ID: usize = 4000;

const MACOS_FAMILIES: [(WidgetSize, &str); 4] = [
	(WidgetSize::Small, "systemSmall"),
	(WidgetSize::Medium, "systemMedium"),
	(WidgetSize::Large, "systemLarge"),
	(WidgetSize::ExtraLarge, "systemExtraLarge"),
];
const IOS_FAMILIES: [(WidgetSize, &str); 7] = [
	(WidgetSize::Small, "systemSmall"),
	(WidgetSize::Medium, "systemMedium"),
	(WidgetSize::Large, "systemLarge"),
	(WidgetSize::ExtraLarge, "systemExtraLarge"),
	(WidgetSize::LockInline, "accessoryInline"),
	(WidgetSize::LockCircular, "accessoryCircular"),
	(WidgetSize::LockRectangular, "accessoryRectangular"),
];
const MACOS_SETTINGS: &str = "SDKROOT = macosx; MACOSX_DEPLOYMENT_TARGET = 14.0; \
                              LD_RUNPATH_SEARCH_PATHS = \
                              (\"$(inherited)\",\"@executable_path/../Frameworks\",\"\
                              @executable_path/../../../../Frameworks\");";

fn families(macos: bool) -> &'static [(WidgetSize, &'static str)] {
	if macos {
		&MACOS_FAMILIES
	} else {
		&IOS_FAMILIES
	}
}

/// Whether the app carries the extension.
#[must_use]
pub fn configured(config: &LeptoskitConfig, macos: bool) -> bool {
	super::sized(config, families(macos)).next().is_some()
}

/// The extension's bundle identifier, which Apple requires to start with the
/// app's.
#[must_use]
pub fn bundle_id(config: &LeptoskitConfig) -> String {
	format!("{}.widgets", config.native.package_id)
}

/// The App Group an iOS app shares with its widgets, when it has any.
///
/// # Errors
///
/// When it has widgets and names no group.
pub fn app_group(config: &LeptoskitConfig) -> Result<Option<&str>> {
	if !configured(config, false) {
		return Ok(None);
	}

	config
		.native
		.ios
		.app_group
		.as_deref()
		.map(Some)
		.with_context(|| {
			format!(
				"an iOS app shares what its widgets show through an App Group; set app-group = \
				 \"group.{}\" under [native.ios]",
				config.native.package_id
			)
		})
}

/// The iOS extension's target, or nothing for an app without widgets there.
///
/// # Errors
///
/// When the plugin is missing or a source can't be written.
pub(in crate::native) fn ios_extension(
	root: &Path,
	config: &LeptoskitConfig,
	registry: &Registry,
	dir: &Path,
) -> Result<Option<AppExtension<'static>>> {
	configured(config, false)
		.then(|| extension(root, config, registry, &dir.join(NAME), false))
		.transpose()
}

/// Writes the extension's sources, `Info.plist`, and entitlements in `dir`,
/// which it owns.
fn extension(
	root: &Path,
	config: &LeptoskitConfig,
	registry: &Registry,
	dir: &Path,
	macos: bool,
) -> Result<AppExtension<'static>> {
	let sources_dir = dir.join("Sources");

	if sources_dir.is_dir() {
		std::fs::remove_dir_all(&sources_dir)?;
	}

	let drawing = super::plugin(registry)?.join("apple-widgets");
	super::super::safari::copy_tree(&drawing, &sources_dir).with_context(|| {
		format!(
			"the home-widgets plugin has no sources for [[native.widgets]] at {}; update \
			 leptoskit_plugin_home_widgets to the CLI's version",
			drawing.display()
		)
	})?;
	write(
		&sources_dir.join("GeneratedWidgets.swift"),
		&widgets_swift(config, macos)?,
	)?;
	let mut sources: Vec<_> = walkdir::WalkDir::new(&sources_dir)
		.into_iter()
		.collect::<walkdir::Result<Vec<_>>>()?
		.into_iter()
		.map(walkdir::DirEntry::into_path)
		.filter(|path| path.extension().is_some_and(|kind| kind == "swift"))
		.collect();
	sources.sort();
	let info = dir.join("Info.plist");
	write(
		&info,
		&info_plist(config, &app_name(root, config, macos), macos)?,
	)?;
	let entitlements_path = dir.join(format!("{NAME}.entitlements"));
	write(&entitlements_path, &entitlements(config, macos)?)?;

	Ok(AppExtension {
		first_id: FIRST_ID,
		first_file_id: FIRST_FILE_ID,
		name: NAME,
		bundle_id: bundle_id(config),
		info_plist: info,
		entitlements: Some(entitlements_path),
		sources,
		resources: Vec::new(),
		version: marketing_version(config),
		settings: if macos {
			MACOS_SETTINGS
		} else {
			EXTENSION_SETTINGS
		},
	})
}

/// One `Widget` for each entry, and the bundle that offers them.
fn widgets_swift(config: &LeptoskitConfig, macos: bool) -> Result<String> {
	let mut swift = String::from(
		"// Generated by leptoskit from [[native.widgets]].\nimport SwiftUI\nimport WidgetKit\n",
	);
	let mut bundle = String::new();

	for (widget, sizes) in super::sized(config, families(macos)) {
		let name = super::type_name(widget);
		writeln!(
			swift,
			"\nstruct {name}: Widget {{\n    var body: some WidgetConfiguration {{\n        \
			 leptosKitWidget(\n            kind: {},\n            name: {},\n            \
			 description: {},\n            families: [.{}]\n        )\n    }}\n}}",
			literal(&widget.kind),
			literal(&widget.name),
			literal(&widget.description),
			sizes.join(", .")
		)?;
		writeln!(bundle, "        {name}()")?;
	}

	write!(
		swift,
		"\n@main\nstruct GeneratedWidgets: WidgetBundle {{\n    var body: some Widget \
		 {{\n{bundle}    }}\n}}\n"
	)?;
	Ok(swift)
}

/// A Swift string literal. Configuration refuses control characters.
fn literal(value: &str) -> String {
	format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The name the app itself shows. The widget gallery lists the widgets under
/// the extension's, so the two must agree, and an app that owns its
/// `Info.plist` may be called something other than `app.name`.
fn app_name(root: &Path, config: &LeptoskitConfig, macos: bool) -> String {
	if let Some(name) = config.app.display_name.as_deref() {
		return name.to_owned();
	}

	let target = if macos { Target::Macos } else { Target::Ios };
	let owned = plist::Value::from_file(super::super::host_dir(root, target).join("Info.plist"));

	owned
		.ok()
		.and_then(|plist| {
			let keys = plist.as_dictionary()?;

			["CFBundleDisplayName", "CFBundleName"]
				.into_iter()
				.filter_map(|key| keys.get(key)?.as_string())
				// A build setting such as `$(PRODUCT_NAME)` is the app target's.
				.find(|name| !name.is_empty() && !name.contains("$("))
				.map(ToOwned::to_owned)
		})
		.unwrap_or_else(|| config.display_name().to_owned())
}

/// The extension's `Info.plist`, for an app that shows itself as `name`.
fn info_plist(config: &LeptoskitConfig, name: &str, macos: bool) -> Result<String> {
	let mut keys: Vec<(&str, plist::Value)> = vec![
		("CFBundleDevelopmentRegion", "en".into()),
		("CFBundleDisplayName", name.into()),
		("CFBundleExecutable", NAME.into()),
		("CFBundleIdentifier", bundle_id(config).into()),
		("CFBundleInfoDictionaryVersion", "6.0".into()),
		("CFBundleName", NAME.into()),
		("CFBundlePackageType", "XPC!".into()),
		// The App Store requires these to match the app's; see the Safari
		// extension.
		("CFBundleShortVersionString", "$(MARKETING_VERSION)".into()),
		("CFBundleVersion", "$(CURRENT_PROJECT_VERSION)".into()),
		(APP_KEY, config.native.package_id.as_str().into()),
		(
			if macos {
				"LSMinimumSystemVersion"
			} else {
				"MinimumOSVersion"
			},
			if macos { "14.0" } else { "17.0" }.into(),
		),
		(
			"NSExtension",
			plist::Dictionary::from_iter([(
				"NSExtensionPointIdentifier",
				"com.apple.widgetkit-extension",
			)])
			.into(),
		),
	];

	if !macos && let Some(group) = app_group(config)? {
		keys.push((APP_GROUP_KEY, group.into()));
	}

	xml(plist::Dictionary::from_iter(keys))
}

/// What the extension is signed with. macOS runs an extension only in the App
/// Sandbox, and lets one signed without a developer team share a folder with
/// its app, but not an App Group.
///
/// # Errors
///
/// When an iOS app names no App Group.
pub fn entitlements(config: &LeptoskitConfig, macos: bool) -> Result<String> {
	let mut keys = plist::Dictionary::new();

	if macos {
		keys.insert("com.apple.security.app-sandbox".into(), true.into());
		keys.insert(
			"com.apple.security.temporary-exception.files.home-relative-path.read-write".into(),
			plist::Value::Array(vec![
				format!(
					"/Library/Application Support/{}/LeptosKitWidgets/",
					config.native.package_id
				)
				.into(),
			]),
		);
	} else if let Some(group) = app_group(config)? {
		keys.insert(APP_GROUPS.into(), plist::Value::Array(vec![group.into()]));
	}

	xml(keys)
}

fn xml(dictionary: plist::Dictionary) -> Result<String> {
	let mut xml = Vec::new();
	plist::Value::Dictionary(dictionary).to_writer_xml(&mut xml)?;
	Ok(String::from_utf8(xml)?)
}

/// Where the macOS build keeps the extension's project.
fn macos_dir(root: &Path) -> PathBuf {
	root.join(".leptoskit/macos").join(NAME)
}

/// Where a macOS app carries its widgets.
pub fn path(application: &Path) -> PathBuf {
	application
		.join("Contents/PlugIns")
		.join(format!("{NAME}.appex"))
}

/// Writes the macOS extension's project, or removes what an earlier build
/// left once the app has no widgets.
///
/// # Errors
///
/// When the plugin is missing or a file can't be written.
pub fn generate_macos(root: &Path, config: &LeptoskitConfig, registry: &Registry) -> Result<()> {
	let dir = macos_dir(root);

	if !configured(config, true) {
		// The assembled app outlives a build too.
		let appex = path(&root.join(".leptoskit/macos/App.app"));

		for stale in [&dir, &appex] {
			if stale.is_dir() {
				std::fs::remove_dir_all(stale)
					.with_context(|| format!("could not clear {}", stale.display()))?;
			}
		}

		// Gone too, unless another extension is in it.
		if let Some(extensions) = appex.parent() {
			let _ = std::fs::remove_dir(extensions);
		}

		return Ok(());
	}

	let extension = extension(root, config, registry, &dir, true)?;
	write(
		&dir.join("Widgets.xcodeproj/project.pbxproj"),
		&extension.standalone()?,
	)
}

/// The architectures `executable` runs on, as `lipo` lists them: `arm64`,
/// `x86_64`, or both with a space between.
fn architectures(executable: &Path) -> Result<String> {
	let output = Command::new("lipo")
		.arg("-archs")
		.arg(executable)
		.output()
		.context("could not execute lipo")?;
	let architectures = String::from_utf8(output.stdout)?.trim().to_owned();
	anyhow::ensure!(
		output.status.success() && !architectures.is_empty(),
		"could not read the architectures of {}: {}",
		executable.display(),
		String::from_utf8_lossy(&output.stderr).trim()
	);
	Ok(architectures)
}

/// Builds the extension in `dir` for `architectures`. The extension runs
/// beside the app, so one built for another processor never starts.
pub(super) fn macos_build(dir: &Path, architectures: &str) -> Command {
	let products = dir.join("build");
	let mut command = Command::new("xcodebuild");
	command
		.current_dir(dir)
		.args(["-quiet", "-project", "Widgets.xcodeproj", "-target", NAME])
		.args(["-configuration", "Release", "CODE_SIGNING_ALLOWED=NO"])
		.arg(format!("ARCHS={architectures}"))
		.arg(format!("SYMROOT={}", products.display()))
		.arg(format!("OBJROOT={}", products.join("objects").display()))
		.arg("build");
	command
}

/// Builds the extension into the macOS app at `application`, and signs it,
/// before the app itself is signed. `executable` is the app's own, whose
/// architectures the extension gets.
///
/// # Errors
///
/// When Xcode is missing, or building, copying, or signing fails.
pub fn assemble_macos(root: &Path, application: &Path, executable: &Path) -> Result<()> {
	let dir = macos_dir(root);
	super::super::run_tool(&mut macos_build(&dir, &architectures(executable)?)).context(
		"building the app's widgets, which needs Xcode itself: the command line tools alone can't \
		 build them. Install it from the App Store, then run `sudo xcode-select --switch \
		 /Applications/Xcode.app`",
	)?;
	let appex = path(application);

	if appex.exists() {
		std::fs::remove_dir_all(&appex)
			.with_context(|| format!("could not clear {}", appex.display()))?;
	}

	super::super::safari::copy_tree(
		&dir.join("build/Release").join(format!("{NAME}.appex")),
		&appex,
	)?;
	super::super::run_tool(
		Command::new("codesign")
			.args([
				"--force",
				"--sign",
				"-",
				"--timestamp=none",
				"--entitlements",
			])
			.arg(dir.join(format!("{NAME}.entitlements")))
			.arg(&appex),
	)
	.context("signing the app's widgets")
}
