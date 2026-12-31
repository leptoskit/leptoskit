pub(super) mod app_extension;
pub(super) mod ios;
pub(super) mod platform_sources;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
pub(super) use ios::apple_plugins;
#[cfg(test)]
pub(super) use ios::linked_frameworks as ios_linked_frameworks;

use super::Target;
use super::registry::Constructor;
use super::registry::Flavour;
use super::registry::Implementation;
use super::registry::Registry;
use super::registry::RustRegistration;
use super::signing::IosSigning;

/// Validate destination support before writing any generated source.
pub fn generate(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	registry: &Registry,
	target: Target,
	release: bool,
) -> Result<()> {
	generate_signed(root, config, registry, target, release, None)
}

/// [`generate`], for a build signed with `ios_signing`.
pub(super) fn generate_signed(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	registry: &Registry,
	target: Target,
	release: bool,
	ios_signing: Option<&IosSigning>,
) -> Result<()> {
	for warning in registry.warnings() {
		eprintln!("{warning}");
	}

	if matches!(target, Target::Windows | Target::Linux | Target::Tui) {
		return super::rust_desktop::generate(root, config, registry, target);
	}

	registry.implementations(target)?;

	if matches!(target, Target::Ios | Target::IosSimulator) {
		validate_ios_usage_descriptions(root, registry)?;
	}

	if release
		&& target.is_android()
		&& let Some(warning) = android_keep_rules_warning(root)
	{
		crate::ui::warning(warning);
	}

	if target.is_android() {
		validate_android_push(root, config, registry)?;
	}

	let package = super::machine_code::bridge_package(root, registry, target, release);
	registrant(root, config, registry, target, package.as_deref())?;

	match target {
		Target::Macos => super::desktop::generate(root, config, registry),
		Target::Windows | Target::Linux | Target::Tui => {
			unreachable!("desktop registrant generated above")
		}
		Target::Ios | Target::IosSimulator => ios::generate(root, config, registry, ios_signing),
		Target::Android => android(root, config, registry, "arm64-v8a"),
		Target::AndroidX86_64 => android(root, config, registry, "x86_64"),
		Target::Quest => android_host(
			root,
			config,
			registry,
			"arm64-v8a",
			Some(&config.native.quest),
		),
		Target::Wearos => android_host_for(
			root,
			config,
			registry,
			Target::Wearos,
			"arm64-v8a",
			None,
			Some(&config.native.wearos),
		),
		Target::Harmonyos | Target::HarmonyosX86_64 => {
			super::harmonyos::generate(root, config, registry, target)
		}
		Target::Watchos => super::watch::generate_watchos(root, config, registry),
	}
}

/// Writes only the Rust registrant the app-owned host crate includes, which
/// is all the workspace needs to compile, without the platform project.
/// With `package`, the app runs the guest's machine code at that path.
pub(super) fn registrant(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	registry: &Registry,
	target: Target,
	package: Option<&Path>,
) -> Result<()> {
	if matches!(target, Target::Windows | Target::Linux | Target::Tui) {
		return super::rust_desktop::generate(root, config, registry, target);
	}

	let generated = super::generated_dir(root, target);

	if let Ok(metadata) = std::fs::symlink_metadata(&generated) {
		anyhow::ensure!(
			metadata.is_dir() && !metadata.file_type().is_symlink(),
			".leptoskit must be an ordinary generated directory"
		);
	}

	std::fs::create_dir_all(&generated)?;
	let rust = rust_registrant(registry, target, package)?;
	write(&generated.join("registrant.rs"), &rust)
}

fn validate_ios_usage_descriptions(root: &Path, registry: &Registry) -> Result<()> {
	let required: std::collections::BTreeSet<_> = registry
		.plugins
		.iter()
		.flat_map(|plugin| &plugin.apple_usage_descriptions)
		.collect();

	if required.is_empty() {
		return Ok(());
	}

	let path = super::host_dir(root, Target::Ios).join("Info.plist");
	let plist = plist::Value::from_file(&path).with_context(|| {
		format!(
			"read app-owned iOS usage descriptions from {}",
			path.display()
		)
	})?;
	let dictionary = plist
		.as_dictionary()
		.context("iOS Info.plist must contain a property-list dictionary")?;

	for key in required {
		anyhow::ensure!(
			dictionary
				.get(key)
				.and_then(plist::Value::as_string)
				.is_some_and(|text| !text.trim().is_empty() && !text.contains('\0')),
			"selected iOS plugins require a nonempty app-owned string for `{key}` in {}; describe \
			 your app's actual use before building",
			path.display()
		);
	}

	Ok(())
}

/// The Firebase SDK the push-enabled Android app builds against. Explicit
/// Maven coordinates only: never Gradle expressions or version ranges.
const FCM_MESSAGING_DEPENDENCY: &str = "com.google.firebase:firebase-messaging:26.0.2";

/// The Gradle plugin a push-enabled app with its own `google-services.json`
/// applies: it turns that file into the resources Google's SDK starts from.
/// With `[native.android.firebase]` generation writes them itself.
const GOOGLE_SERVICES_PLUGIN: &str = "com.google.gms.google-services";

/// The messaging service the generated app declares: Google Play services
/// delivers refreshed FCM registration tokens to it, in the notifications
/// plugin's package, and the tokens land in that plugin's broker.
const MESSAGING_SERVICE: &str = "dev.leptoskit.plugins.notifications.LeptosKitMessagingService";

/// The generated messaging service's file name, so turning push off removes
/// exactly what turning it on wrote.
const MESSAGING_SERVICE_FILE: &str = "LeptosKitMessagingService.kt";

/// The intent action Firebase resolves an app's messaging service by. A
/// service declared without it is never chosen: every event goes to the
/// SDK's own default service instead.
const MESSAGING_EVENT: &str = "com.google.firebase.MESSAGING_EVENT";

/// The manifest entry naming the channel Firebase posts a push through when
/// the message names none, or names one the device doesn't have.
const DEFAULT_CHANNEL_KEY: &str = "com.google.firebase.messaging.default_notification_channel_id";

/// The default push channel: the notifications plugin's `default` channel,
/// under the prefix the plugin gives every channel it creates. The plugin
/// creates it when the app starts and the manifest names it.
const DEFAULT_CHANNEL: &str = "leptoskit.notifications.default";

/// The manifest entry naming the small icon Firebase shows for a push.
const DEFAULT_ICON_KEY: &str = "com.google.firebase.messaging.default_notification_icon";

/// The drawable `[app.icons] notification` generates, which the
/// notifications plugin also uses for local posts.
const NOTIFICATION_ICON: &str = "ic_notification";

/// What a push-enabled release build keeps from R8. The notifications
/// plugin compiles without Firebase, so it reaches `FirebaseMessaging` and
/// the task's listeners by name at runtime; a shrunk build renames or
/// removes names nothing refers to in code, and registration would then
/// answer `firebase-not-configured`, `os-refused`, or nothing at all.
const PUSH_KEEP_RULES: &str = include_str!("templates/push-proguard-rules.pro");

/// The Gradle-plugins data file the app's build script reads: each line is
/// applied as a plugin id, and the file exists only while the app is
/// push-enabled, so an existing app's script applies nothing until
/// `[native.android] push` turns on.
const GRADLE_PLUGINS_FILE: &str = "gradle-plugins.txt";

/// The resources only generation writes, which the app's Gradle script adds
/// to its main source set.
const GENERATED_RES: &str = ".leptoskit/android/res";

/// The generated resource file the Firebase SDK reads its settings from.
const FIREBASE_VALUES_FILE: &str = "values/leptoskit_firebase.xml";

/// The notifications plugin's receiver for a push that comes without
/// Firebase. The plugin takes its place in the manifest as the app's choice
/// of that route.
const WEB_PUSH_RECEIVER: &str = "dev.leptoskit.plugins.notifications.WebPushReceiver";

/// The broadcast Google Play services delivers a push with.
const WEB_PUSH_EVENT: &str = "com.google.android.c2dm.intent.RECEIVE";

/// What an app holds to be sent that broadcast.
const WEB_PUSH_PERMISSION: &str = "com.google.android.c2dm.permission.RECEIVE";

/// What the sender of that broadcast must hold. Only Google Play services
/// does, so no other app on the phone can hand this one a push.
const WEB_PUSH_SENDER_PERMISSION: &str = "com.google.android.c2dm.permission.SEND";

/// Google Play services' package. Android hides it from an app that doesn't
/// name it, and the plugin would then find no Play services to ask.
const PLAY_SERVICES: &str = "com.google.android.gms";

/// How a push reaches an Android app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AndroidPush<'a> {
	/// `[native.android] push` is off.
	Off,
	/// Firebase, set up from `[native.android.firebase]`.
	FirebaseSettings(&'a leptoskit_config::FirebaseConfig),
	/// Firebase, set up from the app author's own `google-services.json`.
	GoogleServicesFile,
	/// Google Play services alone, with a Web Push address like the ones it
	/// gives Chrome. The app belongs to no Firebase project.
	WebPush,
}

impl<'a> AndroidPush<'a> {
	/// The app's own Firebase settings decide. With none, the phone's Google
	/// Play services give the app an address without Firebase.
	fn of(root: &Path, config: &'a leptoskit_config::LeptoskitConfig) -> Self {
		if !config.native.android.push {
			return Self::Off;
		}

		if let Some(settings) = &config.native.android.firebase {
			return Self::FirebaseSettings(settings);
		}

		if google_services_file(root).is_file() {
			Self::GoogleServicesFile
		} else {
			Self::WebPush
		}
	}

	/// Whether the build carries Google's Firebase library.
	fn firebase(self) -> bool {
		matches!(self, Self::FirebaseSettings(_) | Self::GoogleServicesFile)
	}
}

/// Where an app keeps the settings file the Firebase console issues.
fn google_services_file(root: &Path) -> std::path::PathBuf {
	super::host_dir(root, Target::Android).join("app/google-services.json")
}

/// `[native.android] push` needs what generation cannot make up: the
/// notifications plugin that enrolls the device and, for an app with a
/// Firebase project, an app-owned Gradle script that reads what generation
/// writes for its settings. Those come from `[native.android.firebase]`, or
/// from the app author's own `google-services.json`, which is never
/// generated or committed. All of it is checked before any write, so a
/// refused configuration leaves the generated project exactly as it was.
fn validate_android_push(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	registry: &Registry,
) -> Result<()> {
	let push = AndroidPush::of(root, config);

	if push == AndroidPush::Off {
		return Ok(());
	}

	anyhow::ensure!(
		registry
			.plugins
			.iter()
			.any(|plugin| plugin.name == "notifications"),
		"native.android.push enrolls the device through the notifications plugin; add \
		 \"notifications\" to [native] plugins"
	);

	match push {
		AndroidPush::Off | AndroidPush::WebPush => Ok(()),
		AndroidPush::FirebaseSettings(_) => {
			validate_firebase_settings(root, &google_services_file(root))
		}
		AndroidPush::GoogleServicesFile => validate_google_services_file(root),
	}
}

/// A `google-services.json` reaches the app through Google's Gradle plugin,
/// so the app's script must apply the plugins generation lists.
fn validate_google_services_file(root: &Path) -> Result<()> {
	let script_path = super::host_dir(root, Target::Android).join("app/build.gradle.kts");
	let script = std::fs::read_to_string(&script_path)
		.with_context(|| format!("read the app's Gradle script {}", script_path.display()))?;
	anyhow::ensure!(
		script.contains(GRADLE_PLUGINS_FILE),
		"native.android.push applies {GOOGLE_SERVICES_PLUGIN} through \
		 .leptoskit/android/{GRADLE_PLUGINS_FILE}, which {} doesn't read. Add these lines to it, \
		 right after its plugins block:\n\n    \
		 file(\"../../.leptoskit/android/{GRADLE_PLUGINS_FILE}\").takeIf {{ it.exists() \
		 }}?.readLines()?.filter {{ it.isNotBlank() }}?.forEach {{\n        apply(plugin = it)\n    \
		 }}\n",
		script_path.display()
	);
	anyhow::ensure!(
		!applies_plugins_as_scripts(&script),
		"{} applies the plugins in .leptoskit/android/{GRADLE_PLUGINS_FILE} with `apply(plugin)`, \
		 which Gradle reads as a script path: the build would fail looking for a file named \
		 {GOOGLE_SERVICES_PLUGIN}. Change that call to `apply(plugin = plugin)`.",
		script_path.display()
	);

	Ok(())
}

/// `[native.android.firebase]` reaches the app as generated string
/// resources, so the app's script must add those to the build. A
/// `google-services.json` beside it would leave two answers to which
/// Firebase project the app belongs to, and an app that applies Google's
/// plugin itself would define each resource twice.
fn validate_firebase_settings(root: &Path, configuration: &Path) -> Result<()> {
	anyhow::ensure!(
		!configuration.exists(),
		"the app's Firebase settings are in both [native.android.firebase] and {}. Keep one: \
		 delete the file to use leptoskit.toml, or remove the table to use the file.",
		configuration.display()
	);

	let script_path = super::host_dir(root, Target::Android).join("app/build.gradle.kts");
	let script = std::fs::read_to_string(&script_path)
		.with_context(|| format!("read the app's Gradle script {}", script_path.display()))?;
	anyhow::ensure!(
		script.contains(GENERATED_RES),
		"native.android.firebase reaches the app through {GENERATED_RES}, which {} doesn't add to \
		 the build. Add this line to its main source set, next to the assets line:\n\n    \
		 res.directories += \"../../../{GENERATED_RES}\"\n",
		script_path.display()
	);

	Ok(())
}

/// Whether the app's Gradle script still carries the scaffold's earlier
/// plugin loop, which passed each plugin id as `apply`'s first positional
/// argument. In Gradle's Kotlin scripts that argument is `from`, a script
/// to read, so the Google services plugin was never applied and the build
/// stopped on a script that doesn't exist.
fn applies_plugins_as_scripts(script: &str) -> bool {
	let compact: String = script
		.chars()
		.filter(|character| !character.is_whitespace())
		.collect();

	compact.contains("->apply(plugin)}") || compact.contains("{apply(it)}")
}

/// Apps scaffolded before the CLI generated its R8 rules list only their own
/// `proguard-rules.pro`, so release minification strips the members the JNI
/// library calls and the app crashes at launch. The Gradle script is
/// app-owned, so the build names the fix rather than editing it. A missing
/// script has nothing to warn about: Gradle reports it.
fn android_keep_rules_warning(root: &Path) -> Option<String> {
	let path = super::host_dir(root, Target::Android).join("app/build.gradle.kts");
	let script = std::fs::read_to_string(&path).ok()?;

	(!script.contains(".leptoskit/android/proguard-rules.pro")).then(|| {
		format!(
			"warning: {} does not pass .leptoskit/android/proguard-rules.pro to proguardFiles; R8 \
			 will strip the members the JNI library calls and the release app will crash at \
			 launch. Add the generated file to the release proguardFiles list.",
			path.display()
		)
	})
}

/// Apps scaffolded before `app.icon` don't add the generated resources to
/// their Gradle script, so the launcher icons wouldn't reach the app.
fn android_res_warning(root: &Path) -> Option<String> {
	let path = super::host_dir(root, Target::Android).join("app/build.gradle.kts");
	let script = std::fs::read_to_string(&path).ok()?;
	(!script.contains(GENERATED_RES)).then(|| {
		format!(
			"warning: {} doesn't add {GENERATED_RES} to the main source set's res \
			 directories, so app.icon's launcher icons, app.launch_screen, and native.widgets \
			 won't reach the app. Add it next to the assets line, as `leptoskit new` writes it.",
			path.display()
		)
	})
}

/// The version the app's Gradle script reads: `versionName` is
/// `app.version`, and `versionCode` is 1 until `leptoskit publish play`
/// passes the upload's own.
fn android_version(config: &leptoskit_config::LeptoskitConfig) -> String {
	format!(
		"# Generated by leptoskit from app.version.\nversionName={}\nversionCode=1\n",
		config.app.version
	)
}

/// Copy only ordinary package files so generated builds cannot traverse
/// symlinks.
pub(super) fn copy_package(source: &Path, destination: &Path) -> Result<()> {
	ensure_directory(destination)?;

	for entry in std::fs::read_dir(destination)? {
		let entry = entry?;

		if entry.file_type()?.is_dir() {
			std::fs::remove_dir_all(entry.path())?;
		} else {
			std::fs::remove_file(entry.path())?;
		}
	}

	for entry in walkdir::WalkDir::new(source)
		.into_iter()
		.filter_entry(|entry| {
			!matches!(
				entry.file_name().to_str(),
				Some("target" | ".build" | ".git" | ".swiftpm" | ".leptoskit" | "node_modules")
			)
		}) {
		let entry = entry?;
		anyhow::ensure!(
			!entry.file_type().is_symlink(),
			"native package source cannot be a symlink: {}",
			entry.path().display()
		);

		if entry.file_type().is_file() {
			copy(
				entry.path(),
				&destination.join(entry.path().strip_prefix(source)?),
			)?;
		}
	}
	Ok(())
}

fn android(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	registry: &Registry,
	abi: &str,
) -> Result<()> {
	android_host_for(root, config, registry, Target::Android, abi, None, None)
}

fn android_host(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	registry: &Registry,
	abi: &str,
	quest: Option<&leptoskit_config::QuestConfig>,
) -> Result<()> {
	let target = if quest.is_some() {
		Target::Quest
	} else {
		Target::Android
	};

	android_host_for(root, config, registry, target, abi, quest, None)
}

/// The generated half of the Android host, for a phone, a Meta Quest headset
/// (`quest`), or a Wear OS smartwatch (`wearos`).
fn android_host_for(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	registry: &Registry,
	target: Target,
	abi: &str,
	quest: Option<&leptoskit_config::QuestConfig>,
	wearos: Option<&leptoskit_config::WearosConfig>,
) -> Result<()> {
	let push = AndroidPush::of(root, config);
	let dir = android_output_dir(root, target);
	write(&dir.join("version.properties"), &android_version(config))?;
	write(
		&dir.join("plugin-dependencies.txt"),
		&android_dependencies(registry, push.firebase()),
	)?;
	write(&dir.join("abi.txt"), abi)?;
	push_plugins_file(&dir, push == AndroidPush::GoogleServicesFile)?;
	write_keep_rules(registry, &dir, push.firebase())?;
	let sources = dir.join("sources");
	prepare_android_sources(registry, &sources)?;
	let mut kotlin = String::from(
		"// Generated by leptoskit.\npackage dev.leptoskit.mobile\n\nimport \
		 android.content.Context\nimport dev.leptoskit.bridge.NativeDispatcher\n\nobject \
		 GeneratedPlugins {\n    fun register(\n        context: Context,\n        bridge: \
		 Long,\n        dispatcher: NativeDispatcher,\n    ) {\n",
	);

	android_registrant(registry, target, &sources, &mut kotlin)?;

	if push.firebase() {
		write(
			&sources.join(MESSAGING_SERVICE_FILE),
			&messaging_service_kotlin(),
		)?;
	} else {
		let _ = std::fs::remove_file(sources.join(MESSAGING_SERVICE_FILE));
	}

	let host = {
		let candidate = super::host_dir(root, target);
		if candidate.join("app/src/main/AndroidManifest.xml").is_file() {
			candidate
		} else {
			super::host_dir(root, Target::Android)
		}
	};
	let manifest = std::fs::read_to_string(host.join("app/src/main/AndroidManifest.xml"))?;
	let mut permissions = std::collections::BTreeSet::new();
	let mut query_actions = std::collections::BTreeSet::new();
	let mut query_intents = std::collections::BTreeSet::new();
	let mut query_packages = std::collections::BTreeSet::new();
	let mut activities = Vec::new();

	for plugin in &registry.plugins {
		permissions.extend(plugin.android_permissions.iter().map(String::as_str));
		query_packages.extend(plugin.android_query_packages.iter().map(String::as_str));
		activities.extend(&plugin.android_activities);
		query_actions.extend(plugin.android_query_actions.iter().map(String::as_str));
		query_intents.extend(
			plugin
				.android_query_intents
				.iter()
				.map(|query| (query.action.as_str(), query.scheme.as_str())),
		);
	}

	if push == AndroidPush::WebPush {
		permissions.insert(WEB_PUSH_PERMISSION);
		query_packages.insert(PLAY_SERVICES);
	}

	let mut manifest =
		super::manifest::merge(&manifest, &permissions, &query_actions, &query_intents)?;
	manifest = super::manifest::components::merge(&manifest, &query_packages, &activities)?;
	let mut services = android_services(registry);

	if push.firebase() {
		// The messaging service is unexported: only Google Play services'
		// own delivery talks to it. It is not a foreground service, so it
		// names no foregroundServiceType.
		services.push(super::manifest::services::ServiceComponent {
			name: MESSAGING_SERVICE.to_owned(),
			foreground_service_type: String::new(),
			exported: false,
			actions: vec![MESSAGING_EVENT.to_owned()],
		});
	}

	let mut receivers = android_receivers(registry);

	if push == AndroidPush::WebPush {
		receivers.push(super::manifest::services::ReceiverComponent {
			name: WEB_PUSH_RECEIVER.to_owned(),
			exported: true,
			permission: Some(WEB_PUSH_SENDER_PERMISSION),
			label: None,
			actions: vec![WEB_PUSH_EVENT.to_owned()],
			meta_data: Vec::new(),
		});
	}

	// A watch and a headset have no home screen to put a widget on.
	let widgets = target == Target::Android && super::widgets::android::configured(config);

	if widgets {
		write(
			&sources.join(super::widgets::android::SOURCE),
			&super::widgets::android::kotlin(config)?,
		)?;
		receivers.extend(super::widgets::android::receivers(config));
	}

	manifest = super::manifest::services::app_components(&manifest, &services, &receivers)?;
	// `app.icon` becomes the launcher icons, in resources only leptoskit
	// writes.
	let res = dir.join("res");

	if res.is_dir() {
		std::fs::remove_dir_all(&res)?;
	}

	if widgets {
		for (path, xml) in super::widgets::android::resources(config)? {
			write(&res.join(path), &xml)?;
		}
	}

	if let AndroidPush::FirebaseSettings(firebase) = push {
		write(&res.join(FIREBASE_VALUES_FILE), &firebase_values(firebase)?)?;
	}

	let icon = crate::icons::write(root, config, crate::icons::Platform::Android, &res)?;

	if icon {
		manifest = super::manifest::with_icon(&manifest)?;
	}

	manifest = super::manifest::with_rtl(&manifest)?;

	// `app.launch_screen` becomes a theme for the launcher activity, which
	// extends the application's own.
	let launch = crate::launch::Launch::load(root, config)?;

	if let Some(launch) = &launch
		&& launch.for_android()
	{
		let parent = super::manifest::application_theme(&manifest)?
			.unwrap_or_else(|| "@android:style/Theme.Material.Light.NoActionBar".to_owned());
		crate::launch::write_files(&res, launch.android_files(&parent)?)?;
		let (themed, set) =
			super::manifest::with_launch_theme(&manifest, crate::launch::ANDROID_THEME)?;

		if !set {
			crate::ui::warning(format!(
				"warning: the launcher activity in {} has a theme of its own, so 				 \
				 app.launch_screen isn't shown. Remove its android:theme, or extend @style/{} 				 \
				 from it.",
				super::host_dir(root, Target::Android)
					.join("app/src/main/AndroidManifest.xml")
					.display(),
				crate::launch::ANDROID_THEME
			));
		}

		manifest = themed;
	}

	let launch_assets = launch
		.as_ref()
		.is_some_and(crate::launch::Launch::for_android);

	if (icon || launch_assets || widgets)
		&& let Some(warning) = android_res_warning(root)
	{
		crate::ui::warning(warning);
	}

	manifest = android_file_providers(registry, &res, &manifest)?;

	if push != AndroidPush::Off {
		manifest = android_push_look(root, &res, push, &manifest)?;
	}

	let manifest = apply_android_host_overrides(root, target, config, manifest, quest, wearos)?;

	write(&dir.join("AndroidManifest.xml"), &manifest)?;
	write_android_cmake(root, target, registry, &[])
}

/// Names the default channel and the small icon a push is shown with, and
/// says what a person building the app should know about its pushes.
fn android_push_look(
	root: &Path,
	res: &Path,
	push: AndroidPush<'_>,
	manifest: &str,
) -> Result<String> {
	if push == AndroidPush::WebPush {
		// Said each time, because a `google-services.json` that didn't reach
		// this machine leaves the same configuration behind.
		crate::ui::tagged_error(
			"push",
			"the app has no Firebase settings, so its pushes come through Google Play services",
		);
	}

	// The generated resources are final here, so the manifest names the
	// notification icon only when the build will find it: generation wrote
	// the drawable, and the app's script adds the generated resources to the
	// build.
	let icon = res
		.join(format!("drawable-mdpi/{NOTIFICATION_ICON}.png"))
		.is_file()
		&& android_res_warning(root).is_none();

	if !icon {
		crate::ui::warning(
			"warning: native.android.push is on and the app has no notification icon, so a push \
			 shows the launcher icon's outline, which Android draws as a plain white shape. Set \
			 `notification` under [app.icons] to a white-on-transparent image.",
		);
	}

	super::manifest::with_meta_data(manifest, &push_meta_data(icon))
}

fn apply_android_host_overrides(
	root: &Path,
	target: Target,
	config: &leptoskit_config::LeptoskitConfig,
	mut manifest: String,
	quest: Option<&leptoskit_config::QuestConfig>,
	wearos: Option<&leptoskit_config::WearosConfig>,
) -> Result<String> {
	if target == Target::Android
		&& let Some(leptoskit_config::NativeOrientation::Portrait) = config.native.orientation
	{
		let namespace = config
			.selected_flavor
			.as_ref()
			.map_or(config.native.package_id.as_str(), |flavor| {
				flavor.base_package_id.as_str()
			});
		manifest = super::manifest::with_portrait_launcher(&manifest, namespace)?;
	}

	if config.app.display_name.is_some() {
		manifest = super::manifest::with_label(&manifest, config.display_name())?;
	}

	// Quest packages the same host for the headset: its manifest says so.
	if let Some(quest) = quest {
		manifest = super::quest::manifest(&manifest, quest)?;
	}

	// Wear OS packages the host for smartwatches (Pixel Watch, Galaxy Watch,
	// etc.).
	if let Some(wearos) = wearos {
		manifest = super::wearos::manifest(&manifest, wearos)?;
	}

	write_android_flavor_init_script(root, config)?;
	Ok(manifest)
}

fn write_android_flavor_init_script(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
) -> Result<()> {
	let init_script = android_flavor_init_script(root);
	if let Some(flavor) = &config.selected_flavor {
		write(
			&init_script,
			&android_flavor_init_script_contents(&flavor.name, &config.native.package_id),
		)?;
	} else if init_script.is_file() {
		std::fs::remove_file(&init_script)?;
	}
	Ok(())
}

/// Relative path of the Gradle init script written when building an Android flavor.
pub(super) const ANDROID_FLAVOR_INIT_SCRIPT: &str = ".leptoskit/android/flavor.init.gradle";

/// Path to the Gradle init script written for an active Android flavor.
pub(super) fn android_flavor_init_script(root: &Path) -> std::path::PathBuf {
	root.join(ANDROID_FLAVOR_INIT_SCRIPT)
}

/// Contents of the Gradle init script that overrides `defaultConfig.applicationId`
/// via `androidComponents.finalizeDsl` without modifying app-owned `build.gradle.kts`.
pub(super) fn android_flavor_init_script_contents(flavor: &str, package_id: &str) -> String {
	format!(
		"// Generated by leptoskit for flavor `{flavor}`. Do not edit by hand.\n\
		 allprojects {{ project ->\n\
		 \tproject.plugins.withId(\"com.android.application\") {{\n\
		 \t\tdef androidComponents = project.extensions.findByName(\"androidComponents\")\n\
		 \t\tif (androidComponents != null) {{\n\
		 \t\t\tandroidComponents.finalizeDsl {{ extension ->\n\
		 \t\t\t\textension.defaultConfig.applicationId = \"{package_id}\"\n\
		 \t\t\t}}\n\
		 \t\t}}\n\
		 \t}}\n\
		 }}\n"
	)
}

/// Generated directory for an Android or Wear OS host build.
pub(super) fn android_output_dir(root: &Path, target: Target) -> std::path::PathBuf {
	if target == Target::Wearos && root.join("platforms/wearos/Cargo.toml").is_file() {
		root.join(".leptoskit/wearos")
	} else {
		root.join(".leptoskit/android")
	}
}

/// Writes the `CMake` project that builds the host's JNI library around the
/// Rust archive. `native` is what rustc reports for that archive with
/// `--print native-static-libs`: an archive carries no link directives, so the
/// plugins' system libraries (`aaudio`, `OpenSLES`, `mediandk`, …) have to be
/// named again here.
pub(super) fn write_android_cmake(
	root: &Path,
	target: Target,
	registry: &Registry,
	native: &[String],
) -> Result<()> {
	let output_dir = android_output_dir(root, target);
	let cmake = format!(
		"cmake_minimum_required(VERSION 3.22)\nproject(leptoskit_app LANGUAGES \
		 CXX)\nadd_library(runtime STATIC IMPORTED)\nset_target_properties(runtime PROPERTIES \
		 IMPORTED_LOCATION {})\nadd_library(leptoskit_bridge_jni SHARED {} \
		 {})\ntarget_compile_features(leptoskit_bridge_jni PRIVATE \
		 cxx_std_20)\ntarget_compile_options(leptoskit_bridge_jni PRIVATE -Wall -Wextra \
		 -Werror)\ntarget_compile_options(leptoskit_bridge_jni PRIVATE -ffunction-sections \
		 -fdata-sections -fvisibility=hidden \
		 -fvisibility-inlines-hidden)\ntarget_link_options(leptoskit_bridge_jni PRIVATE \
		 -Wl,--gc-sections -Wl,--exclude-libs,ALL \
		 -Wl,--icf=safe)\ntarget_link_libraries(leptoskit_bridge_jni PRIVATE {})\n",
		quote(&super::generated_dir(root, target).join("lib/libleptoskit_bridge_ffi.a"))?,
		quote(&registry.bridge.join("android/bridge.cpp"))?,
		quote(&registry.bridge.join("mobile/app.cpp"))?,
		android_link_libraries(native)
	);
	write(&output_dir.join("CMakeLists.txt"), &cmake)
}

/// The C++ runtime, which the host project owns: `CMake` compiles the JNI
/// library's own C++ against the NDK's `c++_static`, so a dependency's
/// preference for `c++_shared` would only add an `libc++_shared.so` the APK
/// does not carry.
const ANDROID_CPP_RUNTIMES: [&str; 4] = ["c++", "c++_shared", "c++_static", "stdc++"];

/// The host's link line: the archive, the NDK libraries the JNI library already
/// names, then every library rustc reported, in its order, without repeats.
fn android_link_libraries(native: &[String]) -> String {
	// `aaudio` is always named. The `ndk` crate references its symbols from the
	// archive even when rustc's native-static-libs line omits the library, and
	// the NDK does not add it on its own.
	let mut libraries = vec!["runtime", "log", "android", "dl", "m", "aaudio"];

	for library in native {
		let library = library.as_str();

		if libraries.contains(&library) || ANDROID_CPP_RUNTIMES.contains(&library) {
			continue;
		}

		libraries.push(library);
	}

	libraries.join(" ")
}

/// Copies each selected plugin's `FileProvider` paths XML into the generated
/// resources and declares the provider in the manifest.
fn android_file_providers(registry: &Registry, res: &Path, manifest: &str) -> Result<String> {
	let mut providers = Vec::new();

	for plugin in &registry.plugins {
		for provider in &plugin.android_file_providers {
			let source = plugin
				.directory
				.join("android/res/xml")
				.join(format!("{}.xml", provider.paths));
			let metadata = std::fs::symlink_metadata(&source)
				.with_context(|| format!("read file provider paths {}", source.display()))?;
			anyhow::ensure!(
				metadata.is_file() && !metadata.file_type().is_symlink(),
				"file provider paths must be a regular file: {}",
				source.display()
			);
			let xml = std::fs::read_to_string(&source)?;
			let document = roxmltree::Document::parse(&xml)
				.with_context(|| format!("invalid file provider paths {}", source.display()))?;
			anyhow::ensure!(
				document.root_element().has_tag_name("paths"),
				"file provider paths root must be <paths>: {}",
				source.display()
			);

			write(
				&res.join("xml").join(format!("{}.xml", provider.paths)),
				&xml,
			)?;
			providers.push(super::manifest::FileProvider {
				class: &provider.class,
				authority_suffix: &provider.authority_suffix,
				paths: &provider.paths,
			});
		}
	}

	super::manifest::with_file_providers(manifest, &providers)
}

fn android_dependencies(registry: &Registry, firebase: bool) -> String {
	let mut dependencies: std::collections::BTreeSet<&str> = registry
		.plugins
		.iter()
		.flat_map(|plugin| &plugin.android_dependencies)
		.map(String::as_str)
		.collect();

	// The messaging SDK rides the same data file as every plugin's own
	// dependencies: the app's Gradle script reads it as one `implementation`
	// line each, and an app without Firebase simply leaves it out.
	if firebase {
		dependencies.insert(FCM_MESSAGING_DEPENDENCY);
	}

	let mut output = String::new();

	for dependency in dependencies {
		output.push_str(dependency);
		output.push('\n');
	}

	output
}

/// The `<meta-data>` a push-enabled app's manifest carries: the default
/// channel always, and the small icon when the app generated one. Firebase
/// chose the names, and the notifications plugin reads the same two for a
/// push that comes without it.
/// Naming a drawable that doesn't exist would stop the build, and without
/// either entry Firebase posts through its own "Miscellaneous" channel with
/// the launcher icon.
fn push_meta_data(icon: bool) -> Vec<super::manifest::MetaData<'static>> {
	let mut entries = vec![super::manifest::MetaData {
		name: DEFAULT_CHANNEL_KEY,
		attribute: "value",
		value: DEFAULT_CHANNEL.to_owned(),
	}];

	if icon {
		entries.push(super::manifest::MetaData {
			name: DEFAULT_ICON_KEY,
			attribute: "resource",
			value: format!("@drawable/{NOTIFICATION_ICON}"),
		});
	}

	entries
}

/// Writes the R8 keep rules the app's release build reads: the bridge's own,
/// and, for an app with Firebase, the names the notifications plugin looks up
/// by reflection. Otherwise the file is the bridge's, byte for byte.
fn write_keep_rules(registry: &Registry, dir: &Path, firebase: bool) -> Result<()> {
	let source = registry.bridge.join("android/proguard-rules.pro");
	let destination = dir.join("proguard-rules.pro");

	if !firebase {
		return copy(&source, &destination);
	}

	let mut rules =
		std::fs::read_to_string(&source).with_context(|| format!("read {}", source.display()))?;
	rules.push_str(PUSH_KEEP_RULES);
	write(&destination, &rules)
}

/// The string resources the Firebase SDK starts from, under the names
/// Google's Gradle plugin gives them when it reads a `google-services.json`.
/// Configuration validation left no character in the values that XML or an
/// Android string resource would read as anything but itself.
fn firebase_values(firebase: &leptoskit_config::FirebaseConfig) -> Result<String> {
	let sender = firebase
		.sender_id()
		.context("native.android.firebase app-id names no sender")?;
	let mut resources = String::from(
		"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- Generated by leptoskit from \
		 [native.android.firebase]. -->\n<resources>\n",
	);

	for (name, value) in [
		("google_app_id", firebase.app_id.as_str()),
		("project_id", firebase.project_id.as_str()),
		("google_api_key", firebase.api_key.as_str()),
		("gcm_defaultSenderId", sender),
	] {
		writeln!(
			resources,
			"    <string name=\"{name}\" translatable=\"false\">{value}</string>"
		)?;
	}

	resources.push_str("</resources>\n");

	Ok(resources)
}

/// Writes the Gradle-plugins data file while the app's Firebase settings come
/// from its `google-services.json`, and removes a stale one otherwise, so the
/// app's script applies nothing rather than a plugin with no file to read.
fn push_plugins_file(dir: &Path, google_services: bool) -> Result<()> {
	let plugins = dir.join(GRADLE_PLUGINS_FILE);

	if google_services {
		write(&plugins, &format!("{GOOGLE_SERVICES_PLUGIN}\n"))?;
	} else {
		let _ = std::fs::remove_file(&plugins);
	}

	Ok(())
}

/// The generated messaging service: Google Play services hands the app what
/// arrives here. A refreshed FCM registration token lands in the
/// notifications plugin's broker exactly as a registration task's own answer
/// does; tokens are held in memory only and are never logged or stored. A
/// message Firebase does not post itself — a data message, and any push
/// while the app is open — goes to the plugin's received broker, which
/// posts the notification Firebase would have and keeps the message for the
/// app's code. The service decides nothing: it only compiles against
/// Firebase, which the plugin does not.
fn messaging_service_kotlin() -> String {
	"// Generated by leptoskit from [native.android] push. Google Play\n// services hands the app \
	 what arrives here. A refreshed registration\n// token lands in the notifications plugin's \
	 broker exactly as a\n// registration task's own answer does; tokens are held in memory \
	 only\n// and are never logged or stored. A message Firebase does not post\n// itself, a data \
	 message or any push while the app is open, goes to\n// the plugin, which posts the \
	 notification Firebase would have and\n// keeps the message for the app's code.\npackage \
	 dev.leptoskit.plugins.notifications\n\nimport \
	 com.google.firebase.messaging.FirebaseMessagingService\nimport \
	 com.google.firebase.messaging.RemoteMessage\n\nclass LeptosKitMessagingService : \
	 FirebaseMessagingService() {\n\x20   override fun onNewToken(token: String) {\n\x20       \
	 RemoteRegistration.noteToken(token)\n\x20   }\n\n\x20   override fun \
	 onMessageReceived(message: RemoteMessage) {\n\x20       val shown = \
	 message.notification\n\n\x20       ReceivedNotifications.noteMessage(this, message.data, \
	 shown?.title, shown?.body, shown?.channelId)\n\x20   }\n}\n"
		.to_owned()
}

fn android_services(registry: &Registry) -> Vec<super::manifest::services::ServiceComponent> {
	registry
		.plugins
		.iter()
		.flat_map(|plugin| &plugin.android_services)
		.map(|service| super::manifest::services::ServiceComponent {
			name: service.name.clone(),
			foreground_service_type: service.foreground_service_type.clone(),
			exported: service.exported,
			actions: Vec::new(),
		})
		.collect()
}

fn android_receivers(registry: &Registry) -> Vec<super::manifest::services::ReceiverComponent> {
	registry
		.plugins
		.iter()
		.flat_map(|plugin| &plugin.android_receivers)
		.map(|receiver| super::manifest::services::ReceiverComponent {
			name: receiver.name.clone(),
			exported: receiver.exported,
			permission: None,
			label: None,
			actions: receiver.actions.clone(),
			meta_data: Vec::new(),
		})
		.collect()
}

fn copy_kotlin(package: &Path, destination: &Path, prefix: &str) -> Result<()> {
	let sources = package.join("android");
	anyhow::ensure!(
		!sources.is_symlink() && sources.is_dir(),
		"Android source directory must be ordinary: {}",
		sources.display()
	);

	for entry in std::fs::read_dir(sources)? {
		let path = entry?.path();

		if path.extension().is_some_and(|extension| extension == "kt") {
			anyhow::ensure!(
				path.is_file() && !path.is_symlink(),
				"Android source must be a regular file: {}",
				path.display()
			);
			let filename = path
				.file_name()
				.context("native source filename missing")?
				.to_str()
				.context("native source filename must be UTF-8")?;
			copy(&path, &destination.join(format!("{prefix}_{filename}")))?;
		}
	}

	Ok(())
}

fn quote(path: &Path) -> Result<String> {
	quote_text(path.to_str().context("native build path is not UTF-8")?)
}

fn quote_text(text: &str) -> Result<String> {
	Ok(serde_json::to_string(text)?)
}

pub(super) fn write(path: &Path, content: &str) -> Result<()> {
	check_output(path)?;

	if std::fs::read(path).is_ok_and(|existing| existing == content.as_bytes()) {
		return Ok(());
	}

	std::fs::write(path, content).with_context(|| format!("write {}", path.display()))
}

pub fn copy(from: &Path, to: &Path) -> Result<()> {
	check_output(to)?;
	std::fs::copy(from, to)
		.with_context(|| format!("copy {} to {}", from.display(), to.display()))?;
	Ok(())
}

fn check_output(path: &Path) -> Result<()> {
	ensure_directory(path.parent().context("generated file has no parent")?)?;

	if let Ok(metadata) = std::fs::symlink_metadata(path) {
		anyhow::ensure!(
			metadata.is_file() && !metadata.file_type().is_symlink(),
			"generated output must be a regular file: {}",
			path.display()
		);
	}

	Ok(())
}

fn ensure_directory(path: &Path) -> Result<()> {
	for parent in path.ancestors() {
		if let Ok(metadata) = std::fs::symlink_metadata(parent) {
			anyhow::ensure!(
				metadata.is_dir() && !metadata.file_type().is_symlink(),
				"generated directory must not traverse a symlink: {}",
				parent.display()
			);
		}
	}

	std::fs::create_dir_all(path)?;
	Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod quality_tests;

/// Service registration stays inert while the foreign constructor owns
/// temporary buffers.
///
/// With `package`, the app runs the machine code at that path, which a
/// release build compiled from its guest; see [`service_constructor`].
pub(super) fn rust_registrant(
	registry: &Registry,
	target: Target,
	package: Option<&Path>,
) -> Result<String> {
	let mut rust = String::from(
		"// Generated by leptoskit. Edit native.plugins and Cargo dependencies instead.\n",
	);

	let implementations = registry.implementations(target)?;
	rust.push_str(&service_constructor(package)?);
	rust.push_str(
		if implementations.iter().any(|(_, _, implementation)| {
			implementation.rust().is_some() || implementation.service().is_some()
		}) {
			"app"
		} else {
			"_app"
		},
	);
	rust.push_str(", _context| {\n");

	for (_, plugin, implementation) in &implementations {
		register_rust_plugin(plugin, implementation, &Installer::MOBILE, &mut rust)?;
	}

	rust.push_str("                Ok(())\n            },\n        )\n    }\n}\n");
	Ok(rust)
}

/// Whether every plugin `registrant` installs goes through `App::register`,
/// so that a factory that fails at launch is named in the app's error.
#[cfg(test)]
pub(crate) fn installs_only_named_plugins(registrant: &str) -> bool {
	let lines: Vec<_> = registrant.lines().map(str::trim).collect();
	let installs: Vec<_> = (0..lines.len())
		.filter(|&index| {
			lines[index].starts_with("app.install") || lines[index].starts_with("app.defer_service")
		})
		.collect();
	!installs.is_empty()
		&& installs.iter().all(|&index| {
			index > 0
				&& lines[index - 1].starts_with("app.register(\"")
				&& lines[index - 1].ends_with("\", |app| {")
		}) && !registrant.lines().any(|line| {
		let line = line.trim();
		(line.contains("app.install") || line.contains("app.defer_service"))
			&& !line.starts_with("app.install")
			&& !line.starts_with("app.defer_service")
	})
}

/// How a registrant spells the calls that install one plugin.
pub(super) struct Installer {
	/// The receiver and leading arguments of every install call.
	call: &'static str,
	/// The `&AppContext` that context factories take.
	context: &'static str,
	/// The same context, as a place whose directories can be borrowed.
	directories: &'static str,
	indent: &'static str,
	/// Whether the host runs plugin services.
	services: bool,
	/// Whether each plugin installs through `App::register`, which names the
	/// plugin in the error when its factory or installation fails.
	named: bool,
}

impl Installer {
	/// Inside a desktop runner's generated `plugins` function.
	pub(super) const DESKTOP: Self = Self {
		call: "plugins.{install}(host, ",
		context: "&context",
		directories: "context",
		indent: "    ",
		services: false,
		named: false,
	};
	/// Inside the mobile and macOS registrant's `create_with_context`
	/// closure.
	const MOBILE: Self = Self {
		call: "app.{install}(",
		context: "_context",
		directories: "_context",
		indent: "                ",
		services: true,
		named: true,
	};

	fn install(&self, install: &str) -> String {
		self.call.replace("{install}", install)
	}

	/// Writes the statement that installs `plugin` with `expression`, an
	/// install call that returns `Result<_, Error>`.
	fn statement(&self, plugin: &str, expression: &str, rust: &mut String) -> Result<()> {
		if self.named {
			let indent = self.indent;
			writeln!(
				rust,
				"{indent}app.register({plugin:?}, |app| {{\n{indent}    \
				 {expression}\n{indent}}})?;"
			)?;
		} else {
			writeln!(rust, "{}{expression}?;", self.indent)?;
		}

		Ok(())
	}
}

/// Keep synchronous plugin ownership separate from deferred asynchronous
/// service ownership.
pub(super) fn register_rust_plugin(
	plugin: &super::registry::Plugin,
	implementation: &Implementation<'_>,
	installer: &Installer,
	rust: &mut String,
) -> Result<()> {
	let Installer {
		context,
		directories,
		..
	} = installer;

	if let Some(factory) = implementation.service() {
		anyhow::ensure!(
			installer.services,
			"{} declares a plugin service, which this host can't run",
			plugin.name
		);
		installer.statement(
			&plugin.name,
			&format!(
				"app.defer_service({}::{factory}(\n                        \
				 &_context.data_dir,\n                        &_context.cache_dir,\n                    \
				 )?)",
				plugin.crate_name
			),
			rust,
		)?;

		return Ok(());
	}

	let Some(RustRegistration {
		constructor,
		flavour,
	}) = implementation.rust()
	else {
		return Ok(());
	};

	let install = match flavour {
		Flavour::Worker => "install_worker",
		Flavour::MainThread => "install_main",
		Flavour::Sync | Flavour::Async => "install",
	};

	let crate_name = &plugin.crate_name;

	let expression = match constructor {
		Constructor::Type(kind) => {
			format!(
				"{}Box::new({crate_name}::{kind}::default()))",
				installer.install(install)
			)
		}

		Constructor::Factory(factory) if flavour == Flavour::Async => {
			let options = plugin
				.options_json
				.as_ref()
				.context("validated async plugin options missing")?;
			format!(
				"{}std::sync::Arc::new({crate_name}::{factory}({options:?})?))",
				installer.install("install_async")
			)
		}

		Constructor::ContextFactory(factory) if flavour == Flavour::Async => {
			let options = plugin
				.options_json
				.as_ref()
				.context("validated async plugin options missing")?;
			format!(
				"{}std::sync::Arc::new({crate_name}::{factory}({context}, {options:?})?))",
				installer.install("install_async")
			)
		}

		Constructor::Factory(factory) => {
			format!(
				"{}Box::new({crate_name}::{factory}(&{directories}.data_dir, \
				 &{directories}.cache_dir)?))",
				installer.install(install)
			)
		}

		Constructor::ContextFactory(factory) => {
			format!(
				"{}Box::new({crate_name}::{factory}({context})?))",
				installer.install(install)
			)
		}
	};

	installer.statement(&plugin.name, &expression, rust)
}

/// Native handlers retain order independently of Rust service installation.
fn android_registrant(
	registry: &Registry,
	target: Target,
	sources: &Path,
	kotlin: &mut String,
) -> Result<()> {
	for (index, plugin, implementation) in registry.implementations(target)? {
		let Some(Implementation::Android { ty }) = implementation.native() else {
			continue;
		};

		writeln!(
			kotlin,
			"        dispatcher.register(bridge, {ty}({}))",
			if plugin.android_context {
				"context"
			} else {
				""
			}
		)?;
		copy_kotlin(&plugin.directory, sources, &format!("plugin_{index}"))?;
	}

	for (index, helper) in registry.support.iter().enumerate() {
		if helper.android {
			copy_kotlin(&helper.directory, sources, &format!("support_{index}"))?;
		}
	}

	kotlin.push_str("    }\n}\n");
	write(&sources.join("GeneratedPlugins.kt"), kotlin)?;
	Ok(())
}

fn prepare_android_sources(registry: &Registry, sources: &Path) -> Result<()> {
	ensure_directory(sources)?;
	// Replaced as one generated source tree; removed dependencies cannot leave
	// an old registrant or handler compiled into the next application.
	for entry in std::fs::read_dir(sources)? {
		let path = entry?.path();
		anyhow::ensure!(
			path.is_file() && !path.is_symlink(),
			"unexpected generated source entry {}",
			path.display()
		);

		std::fs::remove_file(path)?;
	}

	std::fs::copy(
		registry.bridge.join("android/NativePlugin.kt"),
		sources.join("NativePlugin.kt"),
	)?;
	std::fs::copy(
		registry.bridge.join("mobile/LeptosKitView.kt"),
		sources.join("LeptosKitView.kt"),
	)?;

	for source in platform_sources::ANDROID {
		copy(
			&registry.bridge.join(source),
			&sources.join(
				Path::new(source)
					.file_name()
					.context("native source filename missing")?,
			),
		)?;
	}

	Ok(())
}

/// The service constructor has an explicit safety contract and readable
/// generated parameters. With `package`, the guest's machine code a release
/// build compiled, the registrant embeds that file and creates the app with
/// it.
fn service_constructor(package: Option<&Path>) -> Result<String> {
	let mut rust = String::from(
		r#"/// Creates an App with its inert service installer.
///
/// # Safety
/// Inputs and output must satisfy
/// `leptoskit_bridge_ffi::app::create_with_context`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn leptoskit_app_create_with_context(
    wasm: *const u8,
    len: usize,
    context: *const leptoskit_bridge_ffi::app::NativeAppContext,
    error: *mut leptoskit_bridge_ffi::Buffer,
) -> *mut leptoskit_bridge_ffi::app::App {
"#,
	);

	match package {
		Some(package) => {
			let package = std::path::absolute(package)?;
			let package = package
				.to_str()
				.context("the guest's machine code needs a UTF-8 path")?;
			write!(
				rust,
				r"    // SAFETY: The native app owns these input/output buffers for this call,
    // and `leptoskit build` compiled the package from this app's guest.
    unsafe {{
        leptoskit_bridge_ffi::app::create_packaged_with_context(
            wasm,
            len,
            include_bytes!({package:?}),
            context,
            error,
            |"
			)?;
		}

		None => {
			rust.push_str(
				r"    // SAFETY: The native app owns these input/output buffers for this call.
    unsafe {
        leptoskit_bridge_ffi::app::create_with_context(
            wasm,
            len,
            context,
            error,
            |",
			);
		}
	}

	Ok(rust)
}

#[cfg(test)]
mod flavor_tests {
	use super::*;

	#[test]
	fn android_init_script_uses_finalize_dsl_not_after_evaluate() {
		let script = android_flavor_init_script_contents("staging", "com.example.water.staging");
		assert!(script.contains("com.android.application"), "{script}");
		assert!(script.contains("androidComponents.finalizeDsl"), "{script}");
		assert!(
			script
				.contains("extension.defaultConfig.applicationId = \"com.example.water.staging\""),
			"{script}"
		);
		assert!(!script.contains("afterEvaluate"), "{script}");
	}
}
