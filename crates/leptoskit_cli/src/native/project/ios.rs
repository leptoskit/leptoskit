//! Xcode project assembly for the generated native application.
use super::app_extension::AppExtension;
use super::app_extension::PROJECT;
use super::app_extension::PROJECT_CONFIGURATIONS;
use super::app_extension::ROOT_GROUP;
use super::app_extension::id;
use super::app_extension::project;
use super::*;
use crate::native::signing::IosStyle;
pub(super) fn generate(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	registry: &Registry,
	signing: Option<&IosSigning>,
) -> Result<()> {
	let dir = root.join(".leptoskit/ios");
	// Cargo registry directories have version suffixes. Give Swift packages
	// stable sibling names so their local bridge dependency also resolves
	// after publication, without modifying Cargo's cached sources.
	let package_root = dir.join("packages");
	let bridge_package = package_root.join("leptoskit_bridge_ffi");
	copy_package(&registry.bridge, &bridge_package)?;
	write(
		&dir.join("GeneratedPlugins.swift"),
		&ios_registrant(registry)?,
	)?;
	// The build installs pods only while a selected plugin declares them;
	// stale pods from an earlier selection must not keep it on the workspace
	// path.
	let pods = registry.apple_pods()?;

	if pods.is_empty() {
		let _ = std::fs::remove_file(dir.join("Podfile"));
		let _ = std::fs::remove_dir_all(dir.join("Host.xcworkspace"));
	} else {
		write(&dir.join("Podfile"), &podfile(&pods)?)?;
	}

	let mut objects = String::new();
	let (source_files, source_refs) = ios_sources(root, registry, &dir, &mut objects)?;
	let (package_refs, products, frameworks) =
		package_references(registry, &package_root, bridge_package, &mut objects)?;
	// The store-shipped guest travels only inside its container; the host reads
	// its Wasm through the update store.
	let mobile = super::super::generated_dir(root, Target::Ios).join("mobile");

	for (offset, name) in [
		(BUNDLE_FILE, "app.lkb"),
		(UPDATE_FILE, "codepush.json"),
		(FONTS_FILE, "fonts.json"),
		(THEME_FILE, "theme.json"),
	] {
		writeln!(
			objects,
			"{} = {{isa = PBXFileReference; lastKnownFileType = file; path = {}; sourceTree = \
			 \"<absolute>\"; }};\n{} = {{isa = PBXBuildFile; fileRef = {}; }};",
			id(offset),
			quote(&mobile.join(name))?,
			id(offset + 1),
			id(offset)
		)?;
	}

	let mut extensions = Vec::new();

	if super::super::safari::configured(config) {
		extensions.push(safari_extension(root, config, &dir)?);
	}

	if let Some(widgets) =
		super::super::widgets::apple::ios_extension(root, config, registry, &dir)?
	{
		extensions.push(widgets);
	}

	let mut extras = app_extensions(&mut objects, &extensions)?;

	// `asset://` images, 3D models, and sounds read the bundle's `assets`
	// folder, a copy of the app's own.
	let mut resources = String::new();

	if registry.scene3d || root.join(&config.build.inputs.assets).is_dir() {
		writeln!(
			objects,
			"{} = {{isa = PBXFileReference; lastKnownFileType = folder; name = assets; path = {}; \
			 sourceTree = \"<absolute>\"; }};\n{} = {{isa = PBXBuildFile; fileRef = {}; }};",
			id(SCENE_ASSETS_FILE),
			quote(&mobile.join("assets"))?,
			id(SCENE_ASSETS_BUILD),
			id(SCENE_ASSETS_FILE)
		)?;
		write!(extras.group, "{},", id(SCENE_ASSETS_FILE))?;
		write!(resources, ",{}", id(SCENE_ASSETS_BUILD))?;
	}

	// `app.icon` becomes the app's asset catalog, with its AppIcon set, and
	// `app.launch_screen` adds the colour and image `UILaunchScreen` names.
	let icon = crate::icons::write(root, config, crate::icons::Platform::Ios, &dir)?;
	let launch = crate::launch::Launch::load(root, config)?;

	for set in [
		crate::launch::IOS_COLOR.to_owned() + ".colorset",
		crate::launch::IOS_IMAGE.to_owned() + ".imageset",
	] {
		let path = dir.join("Assets.xcassets").join(set);

		if path.is_dir() {
			std::fs::remove_dir_all(&path)?;
		}
	}

	if let Some(launch) = &launch
		&& launch.for_ios()
	{
		crate::launch::write_files(&dir, launch.ios_files()?)?;
	}

	let launch_assets = launch.as_ref().is_some_and(crate::launch::Launch::for_ios);

	if icon || launch_assets {
		writeln!(
			objects,
			"{} = {{isa = PBXFileReference; lastKnownFileType = folder.assetcatalog; path = {}; \
			 sourceTree = \"<absolute>\"; }};\n{} = {{isa = PBXBuildFile; fileRef = {}; }};",
			id(ICON_FILE),
			quote(&dir.join("Assets.xcassets"))?,
			id(ICON_BUILD),
			id(ICON_FILE)
		)?;
		write!(extras.group, "{},", id(ICON_FILE))?;
		write!(resources, ",{}", id(ICON_BUILD))?;
	}

	build_phases(
		&mut objects,
		root,
		config,
		&format!("{source_refs}{}", extras.group),
		&source_files,
		&frameworks,
		&resources,
	)?;
	let entitlements = entitlements(registry, &dir, config)?;
	ios_configurations(
		&mut objects,
		root,
		config,
		&package_root,
		icon,
		launch
			.as_ref()
			.filter(|screen| screen.for_ios())
			.map(crate::launch::Launch::ios_plist),
		&linked_frameworks(registry)?,
		&background_modes(registry, config),
		&bg_task_identifiers(registry),
		entitlements.as_deref(),
		signing,
	)?;
	targets(&mut objects, &products, &package_refs, &extras)?;
	write(
		&dir.join("Host.xcodeproj/project.pbxproj"),
		&project(&objects),
	)?;
	let scheme = format!(
		r#"<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion="1600" version="1.3">
<BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES"><BuildActionEntries><BuildActionEntry buildForTesting="YES" buildForRunning="YES" buildForProfiling="YES" buildForArchiving="YES" buildForAnalyzing="YES"><BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{}" BuildableName="App.app" BlueprintName="App" ReferencedContainer="container:Host.xcodeproj"/></BuildActionEntry></BuildActionEntries></BuildAction>
<TestAction buildConfiguration="Debug" selectedDebuggerIdentifier="Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier="Xcode.IDEFoundation.Launcher.LLDB"><Testables><TestableReference skipped="NO"><BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{}" BuildableName="AppUITests.xctest" BlueprintName="AppUITests" ReferencedContainer="container:Host.xcodeproj"/></TestableReference></Testables></TestAction>
<LaunchAction buildConfiguration="Debug" selectedDebuggerIdentifier="Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier="Xcode.IDEFoundation.Launcher.LLDB" launchStyle="0" useCustomWorkingDirectory="NO" ignoresPersistentStateOnLaunch="NO" debugDocumentVersioning="YES" allowLocationSimulation="YES"><BuildableProductRunnable runnableDebuggingMode="0"><BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{}" BuildableName="App.app" BlueprintName="App" ReferencedContainer="container:Host.xcodeproj"/></BuildableProductRunnable></LaunchAction>
<ArchiveAction buildConfiguration="Release" revealArchiveInOrganizer="YES"/>
</Scheme>"#,
		id(APP_TARGET),
		id(TEST_TARGET),
		id(APP_TARGET)
	);
	write(
		&dir.join("Host.xcodeproj/xcshareddata/xcschemes/App.xcscheme"),
		&scheme,
	)
}
fn ios_tests(objects: &mut String, root: &Path, package: &str) -> Result<()> {
	writeln!(
		objects,
		"{} = {{isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = {}; \
		 sourceTree = \"<absolute>\"; }};",
		id(TEST_SOURCE),
		quote(&super::super::host_dir(root, Target::Ios).join("AppUITests.swift"))?
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXBuildFile; fileRef = {}; }};",
		id(TEST_SOURCE_BUILD),
		id(TEST_SOURCE)
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXFileReference; explicitFileType = wrapper.cfbundle; path = \
		 AppUITests.xctest; sourceTree = BUILT_PRODUCTS_DIR; }};",
		id(TEST_PRODUCT)
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXNativeTarget; buildConfigurationList = {}; buildPhases = ({}); \
		 buildRules = (); dependencies = ({}); name = AppUITests; productName = AppUITests; \
		 productReference = {}; productType = \"com.apple.product-type.bundle.ui-testing\"; }};",
		id(TEST_TARGET),
		id(TEST_CONFIGURATIONS),
		id(TEST_SOURCE_PHASE),
		id(TEST_DEPENDENCY),
		id(TEST_PRODUCT)
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXSourcesBuildPhase; buildActionMask = 2147483647; files = ({}); \
		 runOnlyForDeploymentPostprocessing = 0; }};",
		id(TEST_SOURCE_PHASE),
		id(TEST_SOURCE_BUILD)
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXTargetDependency; target = {}; targetProxy = {}; }};",
		id(TEST_DEPENDENCY),
		id(APP_TARGET),
		id(TEST_PROXY)
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXContainerItemProxy; containerPortal = {}; proxyType = 1; \
		 remoteGlobalIDString = {}; remoteInfo = App; }};",
		id(TEST_PROXY),
		id(PROJECT),
		id(APP_TARGET)
	)?;
	writeln!(
		objects,
		"{} = {{isa = XCConfigurationList; buildConfigurations = ({},{}); \
		 defaultConfigurationIsVisible = 0; defaultConfigurationName = Debug; }};",
		id(TEST_CONFIGURATIONS),
		id(TEST_DEBUG),
		id(TEST_RELEASE)
	)?;

	for (offset, name) in [(0, "Debug"), (1, "Release")] {
		writeln!(
			objects,
			"{} = {{isa = XCBuildConfiguration; name = {name}; buildSettings = {{ PRODUCT_NAME = \
			 AppUITests; PRODUCT_BUNDLE_IDENTIFIER = \"{package}.uitests\"; \
			 GENERATE_INFOPLIST_FILE = YES; SWIFT_VERSION = 6.0; TEST_TARGET_NAME = App; \
			 TARGETED_DEVICE_FAMILY = \"1,2\"; }}; }};",
			id(TEST_DEBUG + offset)
		)?;
	}

	Ok(())
}
/// Swift imports native plugins independently of Rust service installation.
fn ios_registrant(registry: &Registry) -> Result<String> {
	let mut swift = String::from(
		"// Generated by leptoskit.\nimport CLeptosKitBridge\nimport LeptosKitBridge\n",
	);

	let plugins = apple_plugins(registry, Target::Ios)?;

	for (plugin, module, _) in &plugins {
		// A pods plugin's Swift compiles into the app target beside this
		// file, so its type is already in scope and importing its module
		// would fail.
		if plugin.uses_pods() {
			continue;
		}

		writeln!(swift, "import {module}")?;
	}

	swift.push_str(
		"\n@MainActor\nenum GeneratedPlugins {\n    static func register(\n        _ bridge: \
		 OpaquePointer,\n        _ dispatcher: NativeDispatcher,\n        _ context: \
		 NativePluginContext\n    ) throws {\n",
	);

	for (plugin, _, kind) in &plugins {
		writeln!(
			swift,
			"        try dispatcher.register({kind}({}), on: bridge)",
			if plugin.apple_context {
				"context: context"
			} else {
				""
			}
		)?;
	}

	swift.push_str("    }\n}\n");
	Ok(swift)
}
/// Stable package destinations preserve local bridge dependencies after
/// publication.
fn ios_packages(
	registry: &Registry,
	package_root: &Path,
	packages: &mut Vec<(std::path::PathBuf, String)>,
) -> Result<()> {
	for (plugin, module, _) in apple_plugins(registry, Target::Ios)? {
		// Pods plugins compile into the app target instead; see
		// `pods_plugin_sources`.
		if plugin.uses_pods() {
			continue;
		}

		let directory = package_root.join(&plugin.package_name);
		copy_package(&plugin.directory, &directory)?;
		packages.push((directory, module.to_owned()));
	}

	for helper in &registry.support {
		if let Some(module) = &helper.apple_module {
			let directory = package_root.join(&helper.package_name);
			copy_package(&helper.directory, &directory)?;
			packages.push((directory, module.clone()));
		}
	}

	Ok(())
}
fn ios_sources(
	root: &Path,
	registry: &Registry,
	dir: &Path,
	objects: &mut String,
) -> Result<(String, String)> {
	let mut sources: Vec<_> =
		std::iter::once(super::super::host_dir(root, Target::Ios).join("App.swift"))
			.chain(
				platform_sources::IOS
					.iter()
					.map(|path| registry.bridge.join(path)),
			)
			.chain(std::iter::once(dir.join("GeneratedPlugins.swift")))
			.collect();
	sources.extend(pods_plugin_sources(registry)?);
	let mut source_files = String::new();
	let mut source_refs = String::new();

	for (index, path) in sources.iter().enumerate() {
		let file = id(SOURCE_START + index);
		let build = id(SOURCE_BUILD_START + index);
		writeln!(
			objects,
			"{file} = {{isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = {}; \
			 sourceTree = \"<absolute>\"; }};",
			quote(path)?
		)?;
		writeln!(
			objects,
			"{build} = {{isa = PBXBuildFile; fileRef = {file}; }};"
		)?;
		write!(source_files, "{build},")?;
		write!(source_refs, "{file},")?;
	}

	Ok((source_files, source_refs))
}

/// The `apple/` Swift sources of pods plugins, in stable order, exactly as
/// their Swift package target would have compiled them.
fn pods_plugin_sources(registry: &Registry) -> Result<Vec<std::path::PathBuf>> {
	let mut sources = Vec::new();

	for (plugin, ..) in apple_plugins(registry, Target::Ios)? {
		if !plugin.uses_pods() {
			continue;
		}

		let apple = plugin.directory.join("apple");
		anyhow::ensure!(
			!apple.is_symlink() && apple.is_dir(),
			"an apple-pods plugin needs an ordinary apple/ directory: {}",
			apple.display()
		);
		sources.extend(swift_sources(&apple)?);
	}

	Ok(sources)
}

fn swift_sources(directory: &Path) -> Result<Vec<std::path::PathBuf>> {
	let mut sources = Vec::new();

	for entry in std::fs::read_dir(directory)
		.with_context(|| format!("could not read {}", directory.display()))?
	{
		let path = entry?.path();

		if path.is_dir() {
			sources.extend(swift_sources(&path)?);
		} else if path
			.extension()
			.is_some_and(|extension| extension == "swift")
		{
			sources.push(path);
		}
	}

	sources.sort();
	Ok(sources)
}

/// The generated Podfile: pods the selected plugins declare. The build runs
/// `pod install` on it, so apps never manage `CocoaPods` by hand. The
/// deployment target mirrors `IPHONEOS_DEPLOYMENT_TARGET`, including for the
/// pods themselves: Xcode rejects targets below its SDK's supported floor,
/// which older podspecs still declare.
fn podfile(pods: &std::collections::BTreeMap<String, Option<String>>) -> Result<String> {
	let mut ruby = String::from(
		"# Generated by leptoskit. Declare pods in a plugin's apple-pods metadata; the build runs \
		 `pod install` itself.\nplatform :ios, '17.0'\n\ntarget 'App' do\n  use_frameworks! \
		 :linkage => :static\n",
	);

	for (name, version) in pods {
		match version {
			Some(version) => writeln!(ruby, "  pod '{name}', '{version}'")?,
			None => writeln!(ruby, "  pod '{name}'")?,
		}
	}

	writeln!(
		ruby,
		"end\n\npost_install do |installer|\n  \
		 installer.pods_project.targets.each do |target|\n    \
		 target.build_configurations.each do |config|\n      \
		 config.build_settings['IPHONEOS_DEPLOYMENT_TARGET'] = '17.0'\n    end\n  end\nend\n"
	)?;
	Ok(ruby)
}
/// `OTHER_LDFLAGS` linking the system frameworks the selected iOS Rust
/// plugins call, or nothing when none do.
pub(in crate::native) fn linked_frameworks(registry: &Registry) -> Result<String> {
	let frameworks: std::collections::BTreeSet<&str> = registry
		.implementations(Target::Ios)?
		.into_iter()
		.filter(|(_, _, implementation)| implementation.rust().is_some())
		.flat_map(|(_, plugin, _)| plugin.apple_frameworks.iter().map(String::as_str))
		.collect();

	if frameworks.is_empty() {
		return Ok(String::new());
	}

	let flags: Vec<String> = frameworks
		.into_iter()
		.map(|framework| format!("\"-framework\",\"{framework}\""))
		.collect();
	Ok(format!(
		" OTHER_LDFLAGS = (\"$(inherited)\",{});",
		flags.join(",")
	))
}

/// The app target's signing settings. A release signed by hand names its
/// identity and profile here, on the one target that takes them, and not on
/// `xcodebuild`'s command line, which would hand them to every Swift package.
fn code_signing(signing: Option<&IosSigning>) -> Result<String> {
	let Some(IosSigning {
		team,
		style: IosStyle::Manual { identity, profile },
		..
	}) = signing
	else {
		return Ok("CODE_SIGN_STYLE = Automatic;".to_owned());
	};

	Ok(format!(
		"CODE_SIGN_STYLE = Manual; DEVELOPMENT_TEAM = {}; CODE_SIGN_IDENTITY = {}; \
		 PROVISIONING_PROFILE_SPECIFIER = {};",
		quote_text(team)?,
		quote_text(identity)?,
		quote_text(profile)?
	))
}

#[allow(clippy::too_many_arguments)]
fn ios_configurations(
	objects: &mut String,
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	package_root: &Path,
	icon: bool,
	launch_screen: Option<plist::Dictionary>,
	frameworks: &str,
	background_modes: &[String],
	bg_task_identifiers: &[String],
	entitlements: Option<&Path>,
	signing: Option<&IosSigning>,
) -> Result<()> {
	let info = versioned_info_plist(
		root,
		&InfoPlistOptions {
			background_modes,
			bg_task_identifiers,
			launch_screen,
			orientation: config.native.orientation,
			app_group: super::super::widgets::apple::app_group(config)?,
			display_name: config.app.display_name.as_deref(),
			has_flavor: config.selected_flavor.is_some(),
		},
	)?;
	let version = marketing_version(config);
	// Settings only some apps carry: the icon set and plugin entitlements.
	let mut optional = if icon {
		" ASSETCATALOG_COMPILER_APPICON_NAME = AppIcon;".to_owned()
	} else {
		String::new()
	};

	if let Some(path) = entitlements {
		write!(optional, " CODE_SIGN_ENTITLEMENTS = {};", quote(path)?)?;
	}

	for (offset, name) in [(0, "Debug"), (1, "Release")] {
		writeln!(
			objects,
			"{} = {{isa = XCBuildConfiguration; name = {name}; buildSettings = {{ \
			 CLANG_ENABLE_MODULES = YES; COMPILER_INDEX_STORE_ENABLE = NO; SDKROOT = iphoneos; \
			 IPHONEOS_DEPLOYMENT_TARGET = 17.0; }}; }};",
			id(PROJECT_DEBUG + offset)
		)?;
		let release_strip = if offset == 1 {
			" DEAD_CODE_STRIPPING = YES; DEPLOYMENT_POSTPROCESSING = YES; ENABLE_NS_ASSERTIONS = \
			 NO; GCC_OPTIMIZATION_LEVEL = s; STRIP_INSTALLED_PRODUCT = YES; STRIP_STYLE = all; \
			 SWIFT_COMPILATION_MODE = wholemodule; SWIFT_OPTIMIZATION_LEVEL = \"-Osize\";"
		} else {
			""
		};
		let code_signing = code_signing(signing.filter(|_| name == "Release"))?;

		writeln!(
			objects,
			"{} = {{isa = XCBuildConfiguration; name = {name}; buildSettings = {{ PRODUCT_NAME = \
			 App; PRODUCT_BUNDLE_IDENTIFIER = {}; INFOPLIST_FILE = {}; SWIFT_VERSION = 6.0; \
			 TARGETED_DEVICE_FAMILY = \"1,2\"; SUPPORTED_PLATFORMS = \"iphoneos \
			 iphonesimulator\"; {code_signing} LIBRARY_SEARCH_PATHS = \
			 (\"$(inherited)\",{}); SWIFT_INCLUDE_PATHS = {}; OTHER_SWIFT_FLAGS = \
			 (\"$(inherited)\",\"-I\",{}); LD_RUNPATH_SEARCH_PATHS = \
			 (\"$(inherited)\",\"@executable_path/Frameworks\"); MARKETING_VERSION = {version}; \
			 CURRENT_PROJECT_VERSION = 1;{optional}{frameworks}{release_strip} }}; }};",
			id(APP_DEBUG + offset),
			config.native.package_id,
			quote(&info)?,
			quote(&super::super::generated_dir(root, Target::Ios).join("lib"))?,
			quote(&package_root.join("leptoskit_bridge_ffi/include"))?,
			quote(&package_root.join("leptoskit_bridge_ffi/include"))?
		)?;
	}

	Ok(())
}
/// The entitlements the iOS app is signed with, in
/// `.leptoskit/ios/App.entitlements`: each selected plugin's keys as `true`,
/// and, when `[native.ios] aps-environment` opts the app into push, the APNs
/// environment as its exact string. `None`, and no stale file, when nothing
/// needs one, so apps that never opted in generate without it.
fn entitlements(
	registry: &Registry,
	dir: &Path,
	config: &leptoskit_config::LeptoskitConfig,
) -> Result<Option<std::path::PathBuf>> {
	let path = dir.join("App.entitlements");
	let keys: std::collections::BTreeSet<_> = registry
		.plugins
		.iter()
		.flat_map(|plugin| &plugin.apple_entitlements)
		.collect();
	let aps = config.native.ios.aps_environment;

	let group = super::super::widgets::apple::app_group(config)?;

	if keys.is_empty() && aps.is_none() && group.is_none() {
		if std::fs::symlink_metadata(&path).is_ok() {
			std::fs::remove_file(&path)?;
		}

		return Ok(None);
	}

	let mut dictionary = plist::Dictionary::new();

	for key in keys {
		dictionary.insert(key.clone(), plist::Value::Boolean(true));
	}

	if let Some(environment) = aps {
		dictionary.insert(
			"aps-environment".into(),
			plist::Value::String(environment.as_str().into()),
		);
	}

	if let Some(group) = group {
		dictionary.insert(
			super::super::widgets::apple::APP_GROUPS.into(),
			plist::Value::Array(vec![group.into()]),
		);
	}

	let mut xml = Vec::new();
	plist::Value::Dictionary(dictionary).to_writer_xml(&mut xml)?;
	write(&path, &String::from_utf8(xml)?)?;
	Ok(Some(path))
}

/// The app's version for `CFBundleShortVersionString`: Apple takes up to
/// three integers, so a pre-release's label is dropped.
pub(in crate::native) fn marketing_version(config: &leptoskit_config::LeptoskitConfig) -> String {
	let version = &config.app.version;
	format!("{}.{}.{}", version.major, version.minor, version.patch)
}

/// Settings applied to the generated `.leptoskit/ios/Info.plist`.
#[derive(Default)]
struct InfoPlistOptions<'a> {
	background_modes: &'a [String],
	bg_task_identifiers: &'a [String],
	launch_screen: Option<plist::Dictionary>,
	orientation: Option<leptoskit_config::NativeOrientation>,
	app_group: Option<&'a str>,
	display_name: Option<&'a str>,
	has_flavor: bool,
}

/// The app-owned `Info.plist` with its two version keys read from the build
/// settings, so `app.version` and the build number `leptoskit publish`
/// chooses reach the app: `.leptoskit/ios/Info.plist`. Without an app-owned
/// plist, Xcode is pointed at the missing file and says so. Selected plugins
/// contribute `UIBackgroundModes` and `BGTaskSchedulerPermittedIdentifiers`,
/// a `launch_screen` replaces its `UILaunchScreen`, an explicit mobile
/// orientation replaces the host's supported orientations, and an app with
/// widgets names the App Group it shares with them.
fn versioned_info_plist(root: &Path, options: &InfoPlistOptions<'_>) -> Result<std::path::PathBuf> {
	let owned = super::super::host_dir(root, Target::Ios).join("Info.plist");

	let mut plist = match plist::Value::from_file(&owned) {
		Ok(plist) => plist,

		Err(_)
			if options.orientation.is_none()
				&& options.display_name.is_none()
				&& !options.has_flavor =>
		{
			return Ok(owned);
		}
		Err(error) => return Err(error).with_context(|| format!("read {}", owned.display())),
	};

	let dictionary = plist
		.as_dictionary_mut()
		.with_context(|| format!("{} must contain a dictionary", owned.display()))?;
	dictionary.insert(
		"CFBundleShortVersionString".into(),
		"$(MARKETING_VERSION)".into(),
	);
	dictionary.insert(
		"CFBundleVersion".into(),
		"$(CURRENT_PROJECT_VERSION)".into(),
	);

	if let Some(name) = options.display_name {
		dictionary.insert("CFBundleDisplayName".into(), name.into());
	}

	if options.has_flavor {
		dictionary.insert(
			"CFBundleIdentifier".into(),
			"$(PRODUCT_BUNDLE_IDENTIFIER)".into(),
		);
	}
	merge_string_array(dictionary, "UIBackgroundModes", options.background_modes);
	merge_string_array(
		dictionary,
		"BGTaskSchedulerPermittedIdentifiers",
		options.bg_task_identifiers,
	);

	if let Some(screen) = &options.launch_screen {
		dictionary.insert("UILaunchScreen".into(), screen.clone().into());
	}

	if let Some(group) = options.app_group {
		dictionary.insert(
			super::super::widgets::apple::APP_GROUP_KEY.into(),
			group.into(),
		);
	}

	if let Some(leptoskit_config::NativeOrientation::Portrait) = options.orientation {
		set_portrait_orientation(dictionary);
	}

	let mut xml = Vec::new();
	plist.to_writer_xml(&mut xml)?;

	let generated = root.join(".leptoskit/ios/Info.plist");
	write(&generated, &String::from_utf8(xml)?)?;
	Ok(generated)
}

/// Sets upright portrait for both device families and requests the iPad
/// full-screen compatibility mode required for a single supported orientation.
fn set_portrait_orientation(dictionary: &mut plist::Dictionary) {
	const ORIENTATIONS: &str = "UISupportedInterfaceOrientations";
	const FULL_SCREEN: &str = "UIRequiresFullScreen";
	let portrait = plist::Value::Array(vec!["UIInterfaceOrientationPortrait".into()]);

	// Qualified keys take precedence, so apply the setting there as well.
	for (key, value) in dictionary.iter_mut() {
		if is_ios_plist_key(key, ORIENTATIONS) {
			*value = portrait.clone();
		} else if is_ios_plist_key(key, FULL_SCREEN) {
			*value = true.into();
		}
	}

	for suffix in ["", "~iphone", "~ipad"] {
		dictionary.insert(format!("{ORIENTATIONS}{suffix}"), portrait.clone());
	}

	dictionary.insert(FULL_SCREEN.into(), true.into());
}

/// Whether the key is the common key or an iPhone or iPad variant.
fn is_ios_plist_key(key: &str, base: &str) -> bool {
	let Some(suffix) = key.strip_prefix(base) else {
		return false;
	};
	let family = suffix.strip_prefix("-iphoneos").unwrap_or(suffix);

	family.is_empty()
		|| family.eq_ignore_ascii_case("~iphone")
		|| family.eq_ignore_ascii_case("~ipad")
}

/// Unions plugin-declared string values into an existing array key, preserving
/// the app's own entries and dropping duplicates.
fn merge_string_array(dictionary: &mut plist::Dictionary, key: &str, values: &[String]) {
	if values.is_empty() {
		return;
	}

	let mut merged: Vec<String> = dictionary
		.get(key)
		.and_then(plist::Value::as_array)
		.into_iter()
		.flatten()
		.filter_map(|value| value.as_string().map(str::to_owned))
		.collect();

	for value in values {
		if !merged.iter().any(|existing| existing == value) {
			merged.push(value.clone());
		}
	}

	dictionary.insert(
		key.to_owned(),
		plist::Value::Array(merged.into_iter().map(plist::Value::String).collect()),
	);
}

/// The background mode that lets iOS wake the app for a push that shows
/// nothing: a silent data message from the notifications service.
const REMOTE_NOTIFICATION_MODE: &str = "remote-notification";

/// The `UIBackgroundModes` the app declares: each selected plugin's, and,
/// when `[native.ios] aps-environment` opts the app into push, the one that
/// lets a silent data message wake it. An app that never opted into push
/// declares nothing for it.
fn background_modes(
	registry: &Registry,
	config: &leptoskit_config::LeptoskitConfig,
) -> Vec<String> {
	let mut seen = std::collections::BTreeSet::new();
	let mut output = Vec::new();
	let push = config
		.native
		.ios
		.aps_environment
		.map(|_| REMOTE_NOTIFICATION_MODE.to_owned());

	for mode in registry
		.plugins
		.iter()
		.flat_map(|plugin| &plugin.apple_background_modes)
		.chain(&push)
	{
		if seen.insert(mode.clone()) {
			output.push(mode.clone());
		}
	}

	output
}

fn bg_task_identifiers(registry: &Registry) -> Vec<String> {
	let mut seen = std::collections::BTreeSet::new();
	let mut output = Vec::new();

	for plugin in &registry.plugins {
		for identifier in &plugin.apple_bg_task_identifiers {
			if seen.insert(identifier.clone()) {
				output.push(identifier.clone());
			}
		}
	}

	output
}
const APP_TARGET: usize = 3;
const SOURCE_PHASE: usize = 4;
const RESOURCE_PHASE: usize = 5;
const FRAMEWORK_PHASE: usize = 6;

const APP_CONFIGURATIONS: usize = 8;
const BUNDLE_FILE: usize = 30;
const BUNDLE_BUILD: usize = 31;
const APP_PRODUCT: usize = 32;
const UPDATE_FILE: usize = 34;
const UPDATE_BUILD: usize = 35;
const ICON_FILE: usize = 36;
const ICON_BUILD: usize = 37;

const SCENE_ASSETS_FILE: usize = 38;
const SCENE_ASSETS_BUILD: usize = 39;

const PROJECT_DEBUG: usize = 40;
const PROJECT_RELEASE: usize = 41;
const APP_DEBUG: usize = 42;
const APP_RELEASE: usize = 43;
const FONTS_FILE: usize = 44;
const FONTS_BUILD: usize = 45;
const THEME_FILE: usize = 46;
const THEME_BUILD: usize = 47;

const TEST_SOURCE: usize = 50;
const TEST_SOURCE_BUILD: usize = 51;
const TEST_PRODUCT: usize = 52;
const TEST_TARGET: usize = 53;

const TEST_CONFIGURATIONS: usize = 54;
const TEST_SOURCE_PHASE: usize = 55;
const TEST_DEPENDENCY: usize = 56;
const TEST_PROXY: usize = 57;
const TEST_DEBUG: usize = 58;
const TEST_RELEASE: usize = 59;

const PACKAGE_START: usize = 100;
const PRODUCT_START: usize = 200;
const PACKAGE_BUILD_START: usize = 300;
const SOURCE_START: usize = 1000;
const SOURCE_BUILD_START: usize = 2000;

fn package_references(
	registry: &Registry,
	package_root: &Path,
	bridge_package: std::path::PathBuf,
	objects: &mut String,
) -> Result<(String, String, String)> {
	let mut package_refs = String::new();
	let mut products = String::new();
	let mut frameworks = String::new();
	let mut packages = vec![(bridge_package, "LeptosKitBridge".to_owned())];

	ios_packages(registry, package_root, &mut packages)?;

	for (index, (path, product)) in packages.iter().enumerate() {
		let package_id = id(PACKAGE_START + index);
		let product_id = id(PRODUCT_START + index);
		let build_id = id(PACKAGE_BUILD_START + index);
		writeln!(
			objects,
			"{package_id} = {{isa = XCLocalSwiftPackageReference; relativePath = {}; \
			 }};\n{product_id} = {{isa = XCSwiftPackageProductDependency; package = {package_id}; \
			 productName = {product}; }};\n{build_id} = {{isa = PBXBuildFile; productRef = \
			 {product_id}; }};",
			quote(path)?
		)?;
		write!(package_refs, "{package_id},")?;
		write!(products, "{product_id},")?;
		write!(frameworks, "{build_id},")?;
	}

	Ok((package_refs, products, frameworks))
}

fn build_phases(
	objects: &mut String,
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	source_refs: &str,
	source_files: &str,
	frameworks: &str,
	resources: &str,
) -> Result<()> {
	writeln!(
		objects,
		"{} = {{isa = PBXFileReference; explicitFileType = wrapper.application; path = App.app; \
		 sourceTree = BUILT_PRODUCTS_DIR; }};",
		id(APP_PRODUCT)
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXGroup; children = ({source_refs}{},{},{},{},{},{},{}); sourceTree = \
		 \"<group>\"; }};",
		id(ROOT_GROUP),
		id(BUNDLE_FILE),
		id(UPDATE_FILE),
		id(FONTS_FILE),
		id(THEME_FILE),
		id(APP_PRODUCT),
		id(TEST_SOURCE),
		id(TEST_PRODUCT)
	)?;
	ios_tests(objects, root, &config.native.package_id)?;
	writeln!(
		objects,
		"{} = {{isa = PBXSourcesBuildPhase; buildActionMask = 2147483647; files = \
		 ({source_files}); runOnlyForDeploymentPostprocessing = 0; }};",
		id(SOURCE_PHASE)
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXResourcesBuildPhase; buildActionMask = 2147483647; files = \
		 ({},{},{},{}{resources}); runOnlyForDeploymentPostprocessing = 0; }};",
		id(RESOURCE_PHASE),
		id(BUNDLE_BUILD),
		id(UPDATE_BUILD),
		id(FONTS_BUILD),
		id(THEME_BUILD)
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXFrameworksBuildPhase; buildActionMask = 2147483647; files = \
		 ({frameworks}); runOnlyForDeploymentPostprocessing = 0; }};",
		id(FRAMEWORK_PHASE)
	)?;

	Ok(())
}

/// What app extensions add to the app's target: files in the project's group,
/// a build phase and dependencies of the app, and the targets themselves.
#[derive(Default)]
struct Extras {
	group: String,
	app_phases: String,
	app_dependencies: String,
	targets: String,
}

const EMBED_PHASE: usize = 60;
const SAFARI: usize = 61;
const SAFARI_FILES: usize = 3000;
/// The settings an extension needs to run where the app does.
pub(in crate::native) const EXTENSION_SETTINGS: &str = "TARGETED_DEVICE_FAMILY = \"1,2\"; SUPPORTED_PLATFORMS = \"iphoneos iphonesimulator\"; \
	 LD_RUNPATH_SEARCH_PATHS = \
	 (\"$(inherited)\",\"@executable_path/Frameworks\",\"@executable_path/../../Frameworks\");";

/// Writes each extension's target and embeds them all in the app.
fn app_extensions(objects: &mut String, extensions: &[AppExtension<'_>]) -> Result<Extras> {
	let mut extras = Extras::default();

	if extensions.is_empty() {
		return Ok(extras);
	}

	let mut embedded = String::new();

	for extension in extensions {
		extras.group.push_str(&extension.write(objects)?);
		extension.write_embedding(objects)?;
		write!(embedded, "{},", extension.embedded())?;
		write!(extras.app_dependencies, "{},", extension.dependency())?;
		write!(extras.targets, ",{}", extension.target())?;
	}

	writeln!(
		objects,
		"{} = {{isa = PBXCopyFilesBuildPhase; buildActionMask = 2147483647; dstPath = \"\"; \
		 dstSubfolderSpec = 13; files = ({embedded}); name = \"Embed Foundation Extensions\"; \
		 runOnlyForDeploymentPostprocessing = 0; }};",
		id(EMBED_PHASE)
	)?;
	extras.app_phases = format!(",{}", id(EMBED_PHASE));
	Ok(extras)
}

/// The Safari extension: an app extension whose resources are the extension's
/// Safari package.
fn safari_extension(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	dir: &Path,
) -> Result<AppExtension<'static>> {
	use super::super::safari;

	let extension_dir = dir.join(safari::NAME);
	let handler = extension_dir.join("SafariWebExtensionHandler.swift");
	let info_plist = extension_dir.join("Info.plist");
	write(&handler, safari::handler_swift())?;
	write(&info_plist, &safari::info_plist(config, false))?;
	let package = root.join(crate::extension::OUTPUT).join("safari");
	anyhow::ensure!(
		package.is_dir(),
		"the Safari package is missing from {}; build the extension first",
		package.display()
	);
	// Safari reads the extension from the app extension's resources, which
	// on iOS is the bundle's top level: each file and folder of the package
	// goes there as it is.
	let mut resources = std::fs::read_dir(&package)
		.with_context(|| format!("could not read {}", package.display()))?
		.map(|entry| Ok(entry?.path()))
		.collect::<std::io::Result<Vec<_>>>()?;
	resources.sort();
	Ok(AppExtension {
		first_id: SAFARI,
		first_file_id: SAFARI_FILES,
		name: safari::NAME,
		bundle_id: safari::bundle_id(config),
		info_plist,
		entitlements: None,
		sources: vec![handler],
		resources,
		version: marketing_version(config),
		settings: EXTENSION_SETTINGS,
	})
}

fn targets(
	objects: &mut String,
	products: &str,
	package_refs: &str,
	extras: &Extras,
) -> Result<()> {
	writeln!(
		objects,
		"{} = {{isa = XCConfigurationList; buildConfigurations = ({},{}); \
		 defaultConfigurationIsVisible = 0; defaultConfigurationName = Debug; }};",
		id(PROJECT_CONFIGURATIONS),
		id(PROJECT_DEBUG),
		id(PROJECT_RELEASE)
	)?;
	writeln!(
		objects,
		"{} = {{isa = XCConfigurationList; buildConfigurations = ({},{}); \
		 defaultConfigurationIsVisible = 0; defaultConfigurationName = Debug; }};",
		id(APP_CONFIGURATIONS),
		id(APP_DEBUG),
		id(APP_RELEASE)
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXNativeTarget; buildConfigurationList = {}; buildPhases = ({},{},{}{}); \
		 buildRules = (); dependencies = ({}); name = App; productName = App; productReference = \
		 {}; productType = \"com.apple.product-type.application\"; packageProductDependencies = \
		 ({products}); }};",
		id(APP_TARGET),
		id(APP_CONFIGURATIONS),
		id(SOURCE_PHASE),
		id(RESOURCE_PHASE),
		id(FRAMEWORK_PHASE),
		extras.app_phases,
		extras.app_dependencies,
		id(APP_PRODUCT)
	)?;
	writeln!(
		objects,
		"{} = {{isa = PBXProject; attributes = {{ LastUpgradeCheck = 1600; }}; \
		 buildConfigurationList = {}; compatibilityVersion = \"Xcode 14.0\"; developmentRegion = \
		 en; knownRegions = (en,Base); mainGroup = {}; projectDirPath = \"\"; projectRoot = \"\"; \
		 targets = ({},{}{}); packageReferences = ({package_refs}); }};",
		id(PROJECT),
		id(PROJECT_CONFIGURATIONS),
		id(ROOT_GROUP),
		id(APP_TARGET),
		id(TEST_TARGET),
		extras.targets
	)?;
	Ok(())
}

/// The selected plugins whose Swift type the dispatcher registers on `target`,
/// with their module and type.
pub(in crate::native) fn apple_plugins(
	registry: &Registry,
	target: Target,
) -> Result<Vec<(&super::super::registry::Plugin, &str, &str)>> {
	Ok(registry
		.implementations(target)?
		.into_iter()
		.filter_map(
			|(_, plugin, implementation)| match implementation.native() {
				Some(&Implementation::Apple { module, ty }) => Some((plugin, module, ty)),
				_ => None,
			},
		)
		.collect())
}

#[cfg(test)]
mod tests {
	use std::path::Path;
	use std::path::PathBuf;

	use leptoskit_config::LeptoskitConfig;

	use super::super::super::registry::Registry;
	use super::app_extensions;
	use super::safari_extension;

	fn config() -> LeptoskitConfig {
		LeptoskitConfig::from_toml(
			"[app]\nplatforms = [\"web\", \"ios\", \"extension\"]\nversion = \
			 \"1.2.3\"\n[native]\npackage_id = \"com.example.notes\"\n[extension]\nname = \
			 \"Notes\"\nbrowsers = [\"safari\"]\n[extension.popup]\nroute = \"/\"\n",
			Path::new("notes"),
		)
		.unwrap()
	}

	#[test]
	fn the_app_s_versions_come_from_the_build_settings() {
		let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
		let temporary = tempfile::Builder::new()
			.prefix("leptoskit-ios-")
			.tempdir_in(base)
			.unwrap();
		let root = temporary.path();
		std::fs::create_dir_all(root.join("hosts/ios")).unwrap();
		std::fs::write(
			root.join("hosts/ios/Info.plist"),
			include_str!("../templates/Info.plist")
				.replace("__PACKAGE__", "com.example.notes")
				.replace("__NAME__", "notes"),
		)
		.unwrap();
		let generated =
			super::versioned_info_plist(root, &super::InfoPlistOptions::default()).unwrap();
		assert_eq!(generated, root.join(".leptoskit/ios/Info.plist"));
		let plist = plist::Value::from_file(&generated).unwrap();

		let plist = plist.as_dictionary().unwrap();
		let get = |key: &str| plist.get(key).and_then(plist::Value::as_string).unwrap();
		assert_eq!(get("CFBundleShortVersionString"), "$(MARKETING_VERSION)");
		assert_eq!(get("CFBundleVersion"), "$(CURRENT_PROJECT_VERSION)");
		assert_eq!(get("CFBundleIdentifier"), "com.example.notes");
		assert_eq!(super::marketing_version(&config()), "1.2.3");
		// The template's empty launch screen stays until one is configured.
		assert!(
			plist
				.get("UILaunchScreen")
				.and_then(plist::Value::as_dictionary)
				.unwrap()
				.is_empty()
		);

		let mut screen = plist::Dictionary::new();
		screen.insert("UIColorName".into(), "LaunchBackground".into());
		let generated = super::versioned_info_plist(
			root,
			&super::InfoPlistOptions {
				launch_screen: Some(screen),
				..super::InfoPlistOptions::default()
			},
		)
		.unwrap();
		let plist = plist::Value::from_file(&generated).unwrap();
		assert_eq!(
			plist
				.as_dictionary()
				.and_then(|plist| plist.get("UILaunchScreen"))
				.and_then(plist::Value::as_dictionary)
				.and_then(|screen| screen.get("UIColorName"))
				.and_then(plist::Value::as_string),
			Some("LaunchBackground")
		);

		let generated = super::versioned_info_plist(
			root,
			&super::InfoPlistOptions {
				display_name: Some("Notes Staging"),
				has_flavor: true,
				..super::InfoPlistOptions::default()
			},
		)
		.unwrap();
		let plist = plist::Value::from_file(&generated).unwrap();
		let plist = plist.as_dictionary().unwrap();
		assert_eq!(
			plist
				.get("CFBundleDisplayName")
				.and_then(plist::Value::as_string),
			Some("Notes Staging")
		);
		assert_eq!(
			plist
				.get("CFBundleIdentifier")
				.and_then(plist::Value::as_string),
			Some("$(PRODUCT_BUNDLE_IDENTIFIER)")
		);
	}

	#[test]
	fn the_safari_target_embeds_the_extension_s_package() {
		let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
		let temporary = tempfile::Builder::new()
			.prefix("leptoskit-ios-")
			.tempdir_in(base)
			.unwrap();
		let root = temporary.path();
		let dir = root.join(".leptoskit/ios");
		let package = root.join(".leptoskit/extension/safari");
		std::fs::create_dir_all(package.join("assets")).unwrap();
		std::fs::write(package.join("manifest.json"), "{}").unwrap();
		std::fs::write(package.join("assets/icon.png"), "png").unwrap();

		let mut objects = String::new();
		let extension = safari_extension(root, &config(), &dir).unwrap();
		let extras = app_extensions(&mut objects, &[extension]).unwrap();

		assert!(objects.contains("SafariExtension"));
		assert!(objects.contains("manifest.json"));
		assert!(objects.contains("assets"));
		assert!(objects.contains("lastKnownFileType = folder"));
		assert_ne!(extras.targets, "");
		assert!(dir.join("SafariExtension/Info.plist").is_file());
	}

	fn pods_config() -> LeptoskitConfig {
		LeptoskitConfig::from_toml(
			"[app]\nplatforms = [\"web\", \"ios\"]\nversion = \"1.2.3\"\n[native]\npackage_id = \
			 \"com.example.pods\"\n",
			Path::new("pods"),
		)
		.unwrap()
	}

	/// A registry whose one plugin wraps pods, with its crate laid out like a
	/// published one.
	fn pods_registry(root: &Path) -> Registry {
		let plugin_directory = root.join("plugin");
		std::fs::create_dir_all(plugin_directory.join("apple/Shared")).unwrap();
		std::fs::write(
			plugin_directory.join("apple/FirebasePlugin.swift"),
			"// wraps pods",
		)
		.unwrap();
		std::fs::write(
			plugin_directory.join("apple/Shared/Wire.swift"),
			"// shared",
		)
		.unwrap();
		let mut plugin =
			serde_json::from_value::<super::super::super::registry::Plugin>(serde_json::json!({
				"name": "firebase",
				"apple-module": "LeptosKitFirebase",
				"apple-type": "FirebasePlugin",
				"apple-pods": [{"name": "FirebaseCore", "version": "~> 12.0"}],
			}))
			.unwrap();
		plugin.directory = plugin_directory;
		plugin.package_name = "leptoskit_plugin_firebase".into();
		std::fs::create_dir_all(root.join("bridge")).unwrap();

		std::fs::write(root.join("bridge/Package.swift"), "// bridge").unwrap();

		Registry {
			package: "app".into(),
			plugins: vec![plugin],
			support: Vec::new(),
			bridge: root.join("bridge"),
			target: root.join("target"),
			host_features: Vec::new(),
			devtools_feature: None,
			compiled_feature: None,
			optional_features: crate::native::registry::OptionalHostFeatures::default(),
			missing: Vec::new(),
			scene3d: false,
		}
	}

	#[test]
	fn pods_plugins_compile_into_the_app_target_instead_of_a_package() {
		let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
		let temporary = tempfile::Builder::new()
			.prefix("leptoskit-ios-pods-")
			.tempdir_in(base)
			.unwrap();
		let root = temporary.path();
		let registry = pods_registry(root);

		// The type is referenced directly; importing its module would fail
		// because no Swift package carries it.
		let registrant = super::ios_registrant(&registry).unwrap();
		assert!(!registrant.contains("import LeptosKitFirebase"));
		assert!(registrant.contains("FirebasePlugin"));

		let plugin = &registry.plugins[0].directory;
		assert_eq!(
			super::pods_plugin_sources(&registry).unwrap(),
			vec![
				plugin.join("apple/FirebasePlugin.swift"),
				plugin.join("apple/Shared/Wire.swift"),
			]
		);
	}

	#[test]
	fn apps_that_draw_scenes_bundle_their_assets_folder() {
		let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
		let temporary = tempfile::Builder::new()
			.prefix("leptoskit-ios-scene3d-")
			.tempdir_in(base)
			.unwrap();
		let root = temporary.path();
		let mut registry = pods_registry(root);
		let project = |registry: &Registry| {
			super::generate(root, &pods_config(), registry, None).unwrap();
			std::fs::read_to_string(root.join(".leptoskit/ios/Host.xcodeproj/project.pbxproj"))
				.unwrap()
		};
		assert!(!project(&registry).contains("name = assets"));
		registry.scene3d = true;
		let project = project(&registry);

		assert!(project.contains("lastKnownFileType = folder; name = assets;"));
		for setting in [
			"DEAD_CODE_STRIPPING = YES;",
			"ENABLE_NS_ASSERTIONS = NO;",
			"GCC_OPTIMIZATION_LEVEL = s;",
			"SWIFT_COMPILATION_MODE = wholemodule;",
			"SWIFT_OPTIMIZATION_LEVEL = \"-Osize\";",
		] {
			assert!(
				project.contains(setting),
				"missing {setting} in:\n{project}"
			);
		}
		let assets =
			crate::native::generated_dir(root, crate::native::Target::Ios).join("mobile/assets");
		assert!(project.contains(&super::quote(&assets).unwrap()));
	}

	#[test]
	fn an_assets_folder_is_bundled_and_a_launch_screen_joins_the_catalog() {
		let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
		let temporary = tempfile::Builder::new()
			.prefix("leptoskit-ios-assets-")
			.tempdir_in(base)
			.unwrap();
		let root = temporary.path();
		let registry = pods_registry(root);
		std::fs::create_dir_all(root.join("assets/nfts")).unwrap();
		std::fs::write(root.join("assets/nfts/ada.webp"), b"RIFF").unwrap();
		let mut config = pods_config();
		config.app.launch_screen = Some(leptoskit_config::LaunchScreen {
			background: Some("#0b0c10".into()),
			..leptoskit_config::LaunchScreen::default()
		});

		super::generate(root, &config, &registry, None).unwrap();
		let project =
			std::fs::read_to_string(root.join(".leptoskit/ios/Host.xcodeproj/project.pbxproj"))
				.unwrap();

		assert!(project.contains("lastKnownFileType = folder; name = assets;"));
		// The font manifest ships beside the update configuration, and the
		// resources phase copies it into the bundle.
		let fonts = format!(
			"{} = {{isa = PBXFileReference; lastKnownFileType = file; path = {};",
			super::id(super::FONTS_FILE),
			super::quote(
				&crate::native::generated_dir(root, crate::native::Target::Ios)
					.join("mobile")
					.join("fonts.json"),
			)
			.unwrap()
		);
		assert!(project.contains(&fonts), "{project}");
		assert!(project.contains(&format!(
			"{} = {{isa = PBXBuildFile; fileRef = {}; }};",
			super::id(super::FONTS_BUILD),
			super::id(super::FONTS_FILE)
		)));
		let theme = format!(
			"{} = {{isa = PBXFileReference; lastKnownFileType = file; path = {};",
			super::id(super::THEME_FILE),
			super::quote(
				&crate::native::generated_dir(root, crate::native::Target::Ios)
					.join("mobile")
					.join("theme.json"),
			)
			.unwrap()
		);
		assert!(project.contains(&theme), "{project}");
		assert!(project.contains(&format!(
			"{} = {{isa = PBXBuildFile; fileRef = {}; }};",
			super::id(super::THEME_BUILD),
			super::id(super::THEME_FILE)
		)));
		assert!(project.contains(&format!(
			"{},{},{},{}",
			super::id(super::BUNDLE_BUILD),
			super::id(super::UPDATE_BUILD),
			super::id(super::FONTS_BUILD),
			super::id(super::THEME_BUILD)
		)));

		// Without app.icon, the launch screen's colour still needs the catalog,
		// but no AppIcon set.
		assert!(project.contains("folder.assetcatalog"));
		assert!(!project.contains("ASSETCATALOG_COMPILER_APPICON_NAME"));
		assert!(
			root.join(".leptoskit/ios/Assets.xcassets/LaunchBackground.colorset/Contents.json")
				.is_file()
		);

		// A launch screen that's gone takes its sets with it.
		config.app.launch_screen = None;
		super::generate(root, &config, &registry, None).unwrap();
		assert!(
			!root
				.join(".leptoskit/ios/Assets.xcassets/LaunchBackground.colorset")
				.exists()
		);
	}

	#[test]
	fn generation_installs_pods_only_while_a_plugin_declares_them() {
		let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
		let temporary = tempfile::Builder::new()
			.prefix("leptoskit-ios-podfile-")
			.tempdir_in(base)
			.unwrap();
		let root = temporary.path();
		let mut registry = pods_registry(root);
		super::generate(root, &pods_config(), &registry, None).unwrap();

		let podfile = std::fs::read_to_string(root.join(".leptoskit/ios/Podfile")).unwrap();
		assert!(podfile.contains("pod 'FirebaseCore', '~> 12.0'"));
		assert!(podfile.contains("use_frameworks! :linkage => :static"));
		assert!(podfile.contains("post_install"));
		let project =
			std::fs::read_to_string(root.join(".leptoskit/ios/Host.xcodeproj/project.pbxproj"))
				.unwrap();
		assert!(project.contains("FirebasePlugin.swift"));
		assert!(project.contains("COMPILER_INDEX_STORE_ENABLE = NO"));

		assert!(!project.contains("packages/leptoskit_plugin_firebase"));

		// Dropping the pods removes the Podfile and the workspace it made, so
		// the next build takes the plain project path again.
		std::fs::create_dir_all(root.join(".leptoskit/ios/Host.xcworkspace")).unwrap();
		registry.plugins[0].apple_pods.clear();
		super::generate(root, &pods_config(), &registry, None).unwrap();
		assert!(!root.join(".leptoskit/ios/Podfile").exists());
		assert!(!root.join(".leptoskit/ios/Host.xcworkspace").exists());
	}

	/// A push-enabled app declares the background mode a silent data
	/// message needs to wake it, once, beside what its plugins declare; an
	/// app that never opted into push declares nothing for it.
	#[test]
	fn a_push_enabled_app_declares_the_remote_notification_background_mode() {
		let plugin = |modes: &[&str]| -> super::super::super::registry::Plugin {
			serde_json::from_value(serde_json::json!({
				"name": "background",
				"apple-background-modes": modes,
			}))
			.unwrap()
		};
		let registry = |plugins| Registry {
			package: "app".into(),
			plugins,
			support: Vec::new(),
			bridge: PathBuf::new(),
			target: PathBuf::new(),
			host_features: Vec::new(),
			devtools_feature: None,
			compiled_feature: None,
			optional_features: crate::native::registry::OptionalHostFeatures::default(),
			missing: Vec::new(),
			scene3d: false,
		};
		let push = LeptoskitConfig::from_toml(
			"[app]\nplatforms = [\"web\", \"ios\"]\n[native]\npackage_id = \
			 \"com.example.notes\"\nplugins = [\"notifications\"]\n[native.ios]\naps-environment \
			 = \"development\"\n",
			Path::new("notes"),
		)
		.unwrap();

		assert_eq!(
			super::background_modes(&registry(vec![plugin(&["fetch"])]), &push),
			["fetch", "remote-notification"]
		);
		assert_eq!(
			super::background_modes(&registry(vec![plugin(&["remote-notification"])]), &push),
			["remote-notification"],
			"declared once"
		);
		assert_eq!(
			super::background_modes(&registry(vec![plugin(&["fetch"])]), &config()),
			["fetch"],
			"an app without push declares nothing for it"
		);
		assert_eq!(
			super::background_modes(&registry(Vec::new()), &config()),
			Vec::<String>::new()
		);
	}

	/// The generated app target's Swift compiles against the real modules:
	/// with the notifications or background plugin selected, its package is
	/// built for the iOS simulator and `App.swift`'s conditional import and
	/// call into it resolve; without either, the same file compiles with the
	/// plugins simply absent. Each plugin is checked on its own build, so the
	/// typecheck sees one copy of the bridge module. Anything but macOS, or a
	/// machine without Xcode, skips: the generated project is still
	/// exercised textually by the snapshot tests everywhere else.
	#[test]
	fn generated_app_swift_typechecks_with_and_without_the_plugin_modules() {
		let Some(sdk) = simulator_sdk() else {
			eprintln!("skipped: no iOS simulator SDK on this machine");

			return;
		};

		let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
		let temporary = tempfile::Builder::new()
			.prefix("leptoskit-ios-typecheck-")
			.tempdir_in(base)
			.unwrap();
		let root = temporary.path();
		write_host_files(root);
		let bridge = Path::new(env!("CARGO_MANIFEST_DIR")).join("../leptoskit_bridge_ffi");
		let registry = |plugins| Registry {
			package: "app".into(),
			plugins,
			support: Vec::new(),
			bridge: bridge.clone(),
			target: root.join("target"),
			host_features: Vec::new(),
			devtools_feature: None,
			compiled_feature: None,
			optional_features: crate::native::registry::OptionalHostFeatures::default(),
			missing: Vec::new(),
			scene3d: false,
		};
		let packages = root.join(".leptoskit/ios/packages");
		let app = root.join("hosts/ios/App.swift");

		let registrant = root.join(".leptoskit/ios/GeneratedPlugins.swift");
		let sources = app_sources(&bridge);

		// The real plugins the app delegate calls into, with their real
		// package directories: runtime name, module, type, and crate.
		for (name, module, kind, package) in [
			(
				"notifications",
				"LeptosKitNotifications",
				"NotificationsPlugin",
				"leptoskit_plugin_notifications",
			),
			(
				"background",
				"LeptosKitBackground",
				"BackgroundPlugin",
				"leptoskit_plugin_background",
			),
		] {
			let mut plugin: super::super::super::registry::Plugin =
				serde_json::from_value(serde_json::json!({
					"name": name,
					"apple-module": module,
					"apple-type": kind,
				}))
				.unwrap();
			plugin.directory = Path::new(env!("CARGO_MANIFEST_DIR"))
				.join("..")
				.join(package);
			plugin.package_name = package.into();
			super::generate(root, &pods_config(), &registry(vec![plugin]), None).unwrap();

			// Build the plugin package (and, through it, the bridge) for the
			// simulator: the module the conditional import names. Its target,
			// not its product: `--product` cannot name an automatic library,
			// and SwiftPM then builds the package's default targets instead.
			let plugin_build = root.join(format!("{package}-build"));
			swift(&[
				"build".into(),
				package_flag(&packages.join(package)),
				format!("--target={module}"),
				triple(),
				format!("--sdk={}", sdk.display()),
				format!("--build-path={}", plugin_build.display()),
			]);
			let plugin_modules = modules(&plugin_build, module);
			assert!(
				plugin_modules
					.join(format!("{module}.swiftmodule"))
					.exists(),
				"the {module} module was built for the simulator"
			);

			typecheck(
				&sdk,
				&plugin_modules,
				&bridge,
				&sources,
				&[app.clone(), registrant.clone()],
			);
		}

		// Without the plugins: the same `App.swift`, the modules absent from
		// the search path, and a registrant that registers nothing.
		super::generate(root, &pods_config(), &registry(Vec::new()), None).unwrap();
		let bridge_build = root.join("bridge-build");
		swift(&[
			"build".into(),
			package_flag(&packages.join("leptoskit_bridge_ffi")),
			// The package's macOS controller target does not build for iOS;
			// the bridge target's closure is the part the app target consumes.
			// `--product` cannot select the automatic library of the same name:
			// SwiftPM warns, builds every default target, controllers
			// included, and fails.
			"--target=LeptosKitBridge".into(),
			triple(),
			format!("--sdk={}", sdk.display()),
			format!("--build-path={}", bridge_build.display()),
		]);
		let bridge_modules = modules(&bridge_build, "LeptosKitBridge");

		for module in ["LeptosKitNotifications", "LeptosKitBackground"] {
			assert!(
				!bridge_modules
					.join(format!("{module}.swiftmodule"))
					.exists()
			);
		}

		typecheck(&sdk, &bridge_modules, &bridge, &sources, &[app, registrant]);
	}

	/// The iOS simulator SDK's path, when this machine has one.
	fn simulator_sdk() -> Option<PathBuf> {
		if !cfg!(target_os = "macos") {
			return None;
		}

		let output = std::process::Command::new("xcrun")
			.args(["--sdk", "iphonesimulator", "--show-sdk-path"])
			.output()
			.ok()?;

		if !output.status.success() {
			return None;
		}

		let path = String::from_utf8(output.stdout).ok()?.trim().to_owned();

		if path.is_empty() {
			return None;
		}

		Some(PathBuf::from(path))
	}

	fn package_flag(path: &Path) -> String {
		format!("--package-path={}", path.display())
	}

	fn triple() -> String {
		"--triple=arm64-apple-ios17.0-simulator".into()
	}

	fn swift(arguments: &[String]) {
		let output = std::process::Command::new("swift")
			.args(arguments)
			.output()
			.expect("swift runs");
		// The compiler's diagnostics go to stdout under `swift build`; stderr
		// carries only SwiftPM's own warnings.
		assert!(
			output.status.success(),
			"swift {} failed:\nstdout:\n{}\nstderr:\n{}",
			arguments.join(" "),
			String::from_utf8_lossy(&output.stdout),
			String::from_utf8_lossy(&output.stderr)
		);
	}

	/// The directory a `swift build` for the simulator exposes its built
	/// modules in — the products directory `SwiftPM` itself passes as `-I`
	/// to consumers, falling back to wherever the named module landed on an
	/// older layout.
	fn modules(build: &Path, module: &str) -> PathBuf {
		let named = format!("{module}.swiftmodule");
		let mut fallback = None;

		for entry in walkdir::WalkDir::new(build)
			.into_iter()
			.filter_map(Result::ok)
			.filter(|entry| entry.file_name().to_string_lossy() == named)
		{
			let parent = entry.path().parent().unwrap().to_path_buf();

			if parent
				.ancestors()
				.any(|ancestor| ancestor.file_name().is_some_and(|name| name == "Products"))
			{
				return parent;
			}
			fallback.get_or_insert(parent);
		}

		fallback.unwrap_or_else(|| panic!("no {named} under {}", build.display()))
	}

	/// The app target's own sources beside `App.swift`: the bridge's mobile
	/// files, exactly as `ios_sources` compiles them. `App.swift` and the
	/// generated registrant are passed by the caller.
	fn app_sources(bridge: &Path) -> Vec<PathBuf> {
		super::super::platform_sources::IOS
			.iter()
			.map(|path| bridge.join(path))
			.collect()
	}

	fn typecheck(sdk: &Path, import: &Path, bridge: &Path, sources: &[PathBuf], app: &[PathBuf]) {
		let mut command = std::process::Command::new("swiftc");
		command
			.arg("-typecheck")
			.arg("-target")
			.arg("arm64-apple-ios17.0-simulator")
			.arg("-sdk")
			.arg(sdk)
			.arg("-I")
			.arg(import)
			// The bridge's C header module, which the generated registrant
			// imports beside the Swift one.
			.arg("-Xcc")
			.arg(format!(
				"-fmodule-map-file={}",
				bridge.join("include/module.modulemap").display()
			));
		command.args(sources.iter().chain(app).map(|path| path as &Path));

		let output = command.output().expect("swiftc runs");
		assert!(
			output.status.success(),
			"typecheck failed:\n{}",
			String::from_utf8_lossy(&output.stderr)
		);
	}

	/// The host files generation reads: the app-owned Info.plist and the
	/// generated app delegate template.
	fn write_host_files(root: &Path) {
		std::fs::create_dir_all(root.join("hosts/ios")).unwrap();
		std::fs::write(
			root.join("hosts/ios/Info.plist"),
			include_str!("../templates/Info.plist")
				.replace("__PACKAGE__", "com.example.notes")
				.replace("__NAME__", "notes"),
		)
		.unwrap();
		std::fs::write(
			root.join("hosts/ios/App.swift"),
			include_str!("../templates/App.swift"),
		)
		.unwrap();
	}
}
