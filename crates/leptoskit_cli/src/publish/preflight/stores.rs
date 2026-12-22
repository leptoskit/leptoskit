//! Local checks for store names accepted only by `lk publish --preflight`.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use leptoskit_config::IconPlatform;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Platform;
use leptoskit_config::publish::MacAppStore;
use leptoskit_config::publish::MicrosoftPackage;
use leptoskit_config::publish::MicrosoftStore;
use semver::Version;

use super::Report;
use crate::native::Target;

const MAC_APP_STORE: &str = "mac_app_store";
const MICROSOFT_STORE: &str = "microsoft_store";
const APP_GALLERY: &str = "appgallery";
const HARMONYOS_VERSION_NAME_LIMIT: usize = 127;
const MSIX_VERSION_PART_LIMIT: u64 = 65535;
const HARMONYOS_BUNDLE_NAME_MIN: usize = 7;
const HARMONYOS_BUNDLE_NAME_MAX: usize = 128;

impl Report {
	/// Check the Mac App Store table and the macOS platform it requires.
	pub(super) fn check_mac_app_store(&mut self, root: &Path, config: &LeptoskitConfig) {
		self.require_platform(
			MAC_APP_STORE,
			config,
			Platform::Macos,
			"the Mac App Store takes the macOS app",
		);

		if let Some(settings) = config.publish.mac_app_store.as_ref() {
			self.check_mac_app_store_settings(config, settings);
		}

		self.warnings.push(format!(
			"{MAC_APP_STORE}: verify the signed app carries the App Sandbox entitlement \
			 (com.apple.security.app-sandbox); App Review Guideline 2.4.5(i) requires it and \
			 preflight cannot inspect the signed build"
		));

		if config.codepush.enabled {
			self.errors.push(format!(
				"{MAC_APP_STORE}: disable code push; App Review Guideline 2.4.5(vii) requires Mac \
				 App Store apps to get updates only through the Mac App Store"
			));
		}

		self.check_store_icon(root, config, MAC_APP_STORE, IconPlatform::Macos);
		self.warnings.push(format!(
			"{MAC_APP_STORE}: add at least one 16:10 Mac screenshot (1280x800, 1440x900, \
			 2560x1600 or 2880x1800) in App Store Connect"
		));
		self.manual.push(format!(
			"{MAC_APP_STORE}: Create the macOS app record in App Store Connect, sign with Apple \
			 Distribution and Mac Installer Distribution certificates and a Mac App Store \
			 provisioning profile, upload the .pkg with Transporter or Xcode, then answer export \
			 compliance and App Privacy."
		));
	}

	/// Validate the values a Mac App Store App Store Connect record needs.
	fn check_mac_app_store_settings(&mut self, config: &LeptoskitConfig, settings: &MacAppStore) {
		if !numeric_id(&settings.app_id) {
			self.errors.push(format!(
				"{MAC_APP_STORE}: set publish.mac_app_store.app_id to the numeric Apple ID from \
				 App Store Connect"
			));
		}

		let team = settings
			.team_id
			.as_deref()
			.or(config.native.apple_team_id.as_deref());

		if !valid_apple_team(team) {
			self.errors.push(format!(
				"{MAC_APP_STORE}: set publish.mac_app_store.team_id or native.apple_team_id to \
				 the 10-character Apple Developer team ID"
			));
		}

		if !MAC_APP_CATEGORIES.contains(&settings.category.as_str()) {
			self.errors.push(format!(
				"{MAC_APP_STORE}: set publish.mac_app_store.category to an Apple \
				 LSApplicationCategoryType, such as public.app-category.productivity"
			));
		}

		if config.native.package_id.trim().is_empty() {
			self.errors.push(format!(
				"{MAC_APP_STORE}: add native.package_id to leptoskit.toml; the App Store Connect \
				 record needs the app's bundle identifier"
			));
		}

		if has_pre_release_or_build(&config.app.version) {
			self.errors.push(format!(
				"{MAC_APP_STORE}: app.version must be three period-separated integers without a \
				 pre-release or build metadata for CFBundleShortVersionString"
			));
		}
	}

	/// Check the Microsoft Store table and the Windows platform it requires.
	pub(super) fn check_microsoft_store(&mut self, root: &Path, config: &LeptoskitConfig) {
		self.require_platform(
			MICROSOFT_STORE,
			config,
			Platform::Windows,
			"the Microsoft Store takes the Windows app",
		);

		if let Some(settings) = config.publish.microsoft_store.as_ref() {
			self.check_microsoft_package(config, settings);
		}

		self.check_store_icon(root, config, MICROSOFT_STORE, IconPlatform::Windows);
		self.warnings.push(format!(
			"{MICROSOFT_STORE}: add at least one desktop screenshot of 1366x768 or larger (PNG) \
			 in Partner Center"
		));
		self.manual.push(format!(
			"{MICROSOFT_STORE}: Complete the age rating questionnaire in Partner Center."
		));
	}

	/// Check the package-specific fields and portal steps for Partner Center.
	fn check_microsoft_package(&mut self, config: &LeptoskitConfig, settings: &MicrosoftStore) {
		match settings.package {
			MicrosoftPackage::Msix => {
				self.check_msix_identity(settings);
				self.check_msix_version(&config.app.version);
				self.manual.push(format!(
					"{MICROSOFT_STORE}: LeptosKit doesn't package MSIX yet: package with the MSIX \
					 Packaging Tool or makeappx, copy Identity Name, Publisher and \
					 PublisherDisplayName exactly from Partner Center > Product identity, run the \
					 Windows App Certification Kit, and submit in Partner Center."
				));
			}
			MicrosoftPackage::Installer => {
				self.manual.push(format!(
					"{MICROSOFT_STORE}: Host a signed, silent, standalone .msi or .exe at a \
					 versioned HTTPS URL that never changes after submission; sign every PE file \
					 with a certificate that chains to the Microsoft Trusted Root Program; submit \
					 the URL in Partner Center."
				));
			}
		}
	}

	/// Check the Partner Center identity copied into an MSIX manifest.
	fn check_msix_identity(&mut self, settings: &MicrosoftStore) {
		if is_blank(settings.identity_name.as_deref()) {
			self.errors.push(format!(
				"{MICROSOFT_STORE}: set publish.microsoft_store.identity_name to the Identity Name \
				 from Partner Center's Product identity"
			));
		}

		let publisher = settings.publisher.as_deref();

		if is_blank(publisher) {
			self.errors.push(format!(
				"{MICROSOFT_STORE}: set publish.microsoft_store.publisher to the Publisher from \
				 Partner Center's Product identity"
			));
		} else if publisher.is_some_and(|publisher| !publisher.starts_with("CN=")) {
			self.errors.push(format!(
				"{MICROSOFT_STORE}: publish.microsoft_store.publisher must start with `CN=`, as \
				 Partner Center's Product identity shows it"
			));
		}

		if is_blank(settings.publisher_display_name.as_deref()) {
			self.errors.push(format!(
				"{MICROSOFT_STORE}: set publish.microsoft_store.publisher_display_name to the \
				 Publisher display name from Partner Center's Product identity"
			));
		}
	}

	/// Check that `app.version` fits an MSIX manifest version.
	fn check_msix_version(&mut self, version: &Version) {
		if !valid_msix_parts(version) {
			self.errors.push(format!(
				"{MICROSOFT_STORE}: app.version must be an MSIX version (major.minor.patch.0): \
				 major from 1 to 65535 and minor and patch at most 65535"
			));
		}

		if has_pre_release_or_build(version) {
			self.errors.push(format!(
				"{MICROSOFT_STORE}: app.version must not have a pre-release or build-metadata part \
				 for MSIX"
			));
		}
	}

	/// Check the `AppGallery` Connect table and the HarmonyOS platform it requires.
	pub(super) fn check_app_gallery(&mut self, root: &Path, config: &LeptoskitConfig) {
		let bundle = appgallery_bundle_name(config);
		self.require_platform(
			APP_GALLERY,
			config,
			Platform::Harmonyos,
			"AppGallery takes the HarmonyOS app",
		);

		if config.codepush.enabled {
			self.errors.push(format!(
				"{APP_GALLERY}: HarmonyOS does not support code push; set codepush.enabled = false"
			));
		}

		if !valid_bundle_name(&bundle) {
			self.errors.push(format!(
				"{APP_GALLERY}: set native.package_id to a valid HarmonyOS bundle name: 7 to 128 \
				 bytes, at least three dot-separated segments of ASCII letters, digits or \
				 underscores, starting with a letter or digit and the first starting with a letter"
			));
		}

		if [self.build_number, self.checked_in_build]
			.into_iter()
			.flatten()
			.any(|number| number > 2_147_483_647)
		{
			self.errors.push(format!(
				"{APP_GALLERY}: the versionCode from --build-number or build.json must not exceed \
				 2147483647"
			));
		}

		if config.app.version.to_string().len() > HARMONYOS_VERSION_NAME_LIMIT {
			self.errors.push(format!(
				"{APP_GALLERY}: app.version must be at most 127 bytes for the HarmonyOS versionName"
			));
		}

		self.check_app_gallery_manifest(root, config, &bundle);
		self.check_appgallery_app_id(config);
		self.warnings.push(format!(
			"{APP_GALLERY}: the HarmonyOS host uses its own AppScope/resources media icon; verify \
			 it in AppGallery Connect"
		));
		self.manual.push(format!(
			"{APP_GALLERY}: Request the release certificate (.cer) and release profile (.p7b) for \
			 this bundle name in AppGallery Connect, sign with your .p12, build the release .app \
			 pack (LeptosKit's HarmonyOS host is experimental and builds HAPs), and upload it \
			 with the privacy policy URL in AppGallery Connect."
		));
	}

	/// Check that `AppScope/app.json5` matches the app's identifier and version.
	fn check_app_gallery_manifest(&mut self, root: &Path, config: &LeptoskitConfig, bundle: &str) {
		let Some(document) = self.read_app_manifest(root) else {
			return;
		};
		let app = document.get("app");
		self.check_manifest_names(app, bundle, &config.app.version.to_string());
		self.check_manifest_version_code(app);
	}

	/// Read the generated HarmonyOS manifest, reporting missing or unreadable files.
	fn read_app_manifest(&mut self, root: &Path) -> Option<serde_json::Value> {
		let path = crate::native::host_dir(root, Target::Harmonyos).join("AppScope/app.json5");

		let raw = match fs::read_to_string(&path) {
			Ok(raw) => raw,

			Err(error) if error.kind() == ErrorKind::NotFound => {
				self.warnings.push(format!(
					"{APP_GALLERY}: prepare the HarmonyOS host to check AppScope/app.json5"
				));

				return None;
			}

			Err(_) => {
				self.errors
					.push(format!("{APP_GALLERY}: cannot read AppScope/app.json5"));

				return None;
			}
		};

		if let Ok(document) = serde_json::from_str(&raw) {
			Some(document)
		} else {
			self.errors.push(format!(
				"{APP_GALLERY}: AppScope/app.json5 is not valid JSON"
			));

			None
		}
	}

	/// Check the manifest's bundle name and version name against the config.
	fn check_manifest_names(
		&mut self,
		app: Option<&serde_json::Value>,
		bundle: &str,
		version: &str,
	) {
		if manifest_string(app, "bundleName") != Some(bundle) {
			self.errors.push(format!(
				"{APP_GALLERY}: AppScope/app.json5 bundleName does not match native.package_id"
			));
		}

		if manifest_string(app, "versionName") != Some(version) {
			self.errors.push(format!(
				"{APP_GALLERY}: AppScope/app.json5 versionName does not match app.version"
			));
		}
	}

	/// Check that the manifest's versionCode is valid and matches `--build-number`.
	fn check_manifest_version_code(&mut self, app: Option<&serde_json::Value>) {
		let code = app
			.and_then(|app| app.get("versionCode"))
			.and_then(serde_json::Value::as_u64);
		let Some(code) = code.filter(|code| (1..=2_147_483_647).contains(code)) else {
			self.errors.push(format!(
				"{APP_GALLERY}: AppScope/app.json5 versionCode must be a positive integer at most \
				 2147483647"
			));

			return;
		};

		if self
			.build_number
			.is_some_and(|build_number| build_number != code)
		{
			self.errors.push(format!(
				"{APP_GALLERY}: AppScope/app.json5 versionCode does not match --build-number"
			));
		}
	}

	/// Check the optional `AppGallery` Connect APP ID.
	fn check_appgallery_app_id(&mut self, config: &LeptoskitConfig) {
		let app_id = config
			.publish
			.appgallery
			.as_ref()
			.and_then(|store| store.app_id.as_deref());
		let Some(app_id) = app_id else {
			self.warnings.push(format!(
				"{APP_GALLERY}: add app_id to [publish.appgallery] with the AppGallery Connect APP \
				 ID"
			));

			return;
		};

		if !numeric_id(app_id) {
			self.errors.push(format!(
				"{APP_GALLERY}: publish.appgallery.app_id must be the numeric AppGallery Connect \
				 APP ID"
			));
		}
	}

	/// Error when the platform's host is not enabled in `app.platforms`.
	fn require_platform(
		&mut self,
		name: &str,
		config: &LeptoskitConfig,
		platform: Platform,
		description: &str,
	) {
		if config.app.platforms.contains(&platform) {
			return;
		}

		self.errors.push(format!(
			"{name}: add `{platform}` to app.platforms; {description}"
		));
	}

	/// Check the platform icon like the uploadable stores do.
	fn check_store_icon(
		&mut self,
		root: &Path,
		config: &LeptoskitConfig,
		name: &str,
		platform: IconPlatform,
	) {
		let icon = config.app.icon_image(platform);

		if let Some(path) = &icon {
			self.check_icon(root, name, path);
		} else {
			self.warnings.push(format!(
				"{name}: check the packaged icon or configure app.icon"
			));
		}
	}
}

/// The `LSApplicationCategoryType` values App Store Connect accepts.
const MAC_APP_CATEGORIES: [&str; 40] = [
	"public.app-category.action-games",
	"public.app-category.adventure-games",
	"public.app-category.arcade-games",
	"public.app-category.board-games",
	"public.app-category.business",
	"public.app-category.card-games",
	"public.app-category.casino-games",
	"public.app-category.developer-tools",
	"public.app-category.dice-games",
	"public.app-category.education",
	"public.app-category.educational-games",
	"public.app-category.entertainment",
	"public.app-category.family-games",
	"public.app-category.finance",
	"public.app-category.games",
	"public.app-category.graphics-design",
	"public.app-category.healthcare-fitness",
	"public.app-category.kids-games",
	"public.app-category.lifestyle",
	"public.app-category.medical",
	"public.app-category.music",
	"public.app-category.music-games",
	"public.app-category.news",
	"public.app-category.photography",
	"public.app-category.productivity",
	"public.app-category.puzzle-games",
	"public.app-category.racing-games",
	"public.app-category.reference",
	"public.app-category.role-playing-games",
	"public.app-category.simulation-games",
	"public.app-category.social-networking",
	"public.app-category.sports",
	"public.app-category.sports-games",
	"public.app-category.strategy-games",
	"public.app-category.travel",
	"public.app-category.trivia-games",
	"public.app-category.utilities",
	"public.app-category.video",
	"public.app-category.weather",
	"public.app-category.word-games",
];

/// Whether a required value is missing or only whitespace.
fn is_blank(value: Option<&str>) -> bool {
	value.is_none_or(|value| value.trim().is_empty())
}

/// Whether an identifier is non-empty ASCII digits.
fn numeric_id(value: &str) -> bool {
	!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether the team contains 10 uppercase ASCII letters or digits.
fn valid_apple_team(team: Option<&str>) -> bool {
	team.is_some_and(|team| {
		team.len() == 10
			&& team
				.bytes()
				.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
	})
}

/// Whether a semantic version carries a pre-release label or build metadata.
fn has_pre_release_or_build(version: &Version) -> bool {
	!version.pre.is_empty() || !version.build.is_empty()
}

/// Whether an MSIX `major.minor.patch` fits 1..=65535, 0..=65535, 0..=65535.
fn valid_msix_parts(version: &Version) -> bool {
	(1..=MSIX_VERSION_PART_LIMIT).contains(&version.major)
		&& version.minor <= MSIX_VERSION_PART_LIMIT
		&& version.patch <= MSIX_VERSION_PART_LIMIT
}

/// The bundle name HarmonyOS builds use: `native.package_id`, or the default.
fn appgallery_bundle_name(config: &LeptoskitConfig) -> String {
	if config.native.package_id.is_empty() {
		leptoskit_config::default_package_id(&config.app.name)
	} else {
		config.native.package_id.clone()
	}
}

/// Read a string field from the manifest's `app` object.
fn manifest_string<'a>(app: Option<&'a serde_json::Value>, field: &str) -> Option<&'a str> {
	app.and_then(|app| app.get(field))
		.and_then(serde_json::Value::as_str)
}

/// Whether a bundle name is 7 to 128 bytes of valid HarmonyOS segments.
fn valid_bundle_name(name: &str) -> bool {
	let segments: Vec<&str> = name.split('.').collect();

	if !(HARMONYOS_BUNDLE_NAME_MIN..=HARMONYOS_BUNDLE_NAME_MAX).contains(&name.len())
		|| segments.len() < 3
	{
		return false;
	}

	segments
		.iter()
		.enumerate()
		.all(|(index, segment)| valid_bundle_segment(index, segment))
}

/// Whether one bundle segment starts correctly and uses only letters, digits or `_`.
fn valid_bundle_segment(index: usize, segment: &str) -> bool {
	let mut bytes = segment.bytes();
	let Some(first) = bytes.next() else {
		return false;
	};
	let starts_right = if index == 0 {
		first.is_ascii_alphabetic()
	} else {
		first.is_ascii_alphanumeric()
	};

	starts_right && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}
