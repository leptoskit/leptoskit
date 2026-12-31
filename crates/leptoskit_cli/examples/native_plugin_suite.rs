//! Builds the optional Android plugin integration fixture from a fresh
//! scaffold.
//!
//! ```sh
//! cargo build -p leptoskit_cli --bin leptoskit
//! cargo run -p leptoskit_cli --example native_plugin_suite -- \
//!   --cli target/debug/leptoskit --destination target/native-plugin-suite \
//!   --target android-x86_64
//! ```
//! Then run `./gradlew :app:connectedDebugAndroidTest` in the generated
//! project's `android` directory with `ANDROID_SERIAL` set.
//!
//! With `--push` it builds the push-enabled companion instead: the scaffold
//! with only the notifications plugin, `[native.android] push` on, fake
//! `[native.android.firebase]` settings, and `NotificationsPushTest` as its one
//! test. With `--push-without-firebase` that companion has no Firebase
//! settings, and `NotificationsWithoutFirebaseTest`.

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Context;
use anyhow::Result;
use clap::Parser;

const BASE_PLUGINS: &[(&str, &str)] = &[
	("os", "leptoskit_plugin_os"),
	("crypto", "leptoskit_plugin_crypto"),
	("clipboard", "leptoskit_plugin_clipboard"),
	("haptics", "leptoskit_plugin_haptics"),
	("battery", "leptoskit_plugin_battery"),
	("cellular", "leptoskit_plugin_cellular"),
	("device", "leptoskit_plugin_device"),
	("secure-store", "leptoskit_plugin_secure_store"),
	("filesystem", "leptoskit_plugin_filesystem"),
];

const OPTIONAL_PLUGINS: &[(&str, &str)] = &[
	("permissions", "leptoskit_plugin_permissions"),
	("network", "leptoskit_plugin_network"),
	("network-info", "leptoskit_plugin_network_info"),
	("application", "leptoskit_plugin_application"),
	("localization", "leptoskit_plugin_localization"),
	("accessibility", "leptoskit_plugin_accessibility"),
	("accelerometer", "leptoskit_plugin_accelerometer"),
	("device_motion", "leptoskit_plugin_device_motion"),
	("gyroscope", "leptoskit_plugin_gyroscope"),
	("magnetometer", "leptoskit_plugin_magnetometer"),
	("barometer", "leptoskit_plugin_barometer"),
	("sensors", "leptoskit_plugin_sensors"),
	("light_sensor", "leptoskit_plugin_light_sensor"),
	("pedometer", "leptoskit_plugin_pedometer"),
	("calendar", "leptoskit_plugin_calendar"),
	("camera", "leptoskit_plugin_camera"),
	("contacts", "leptoskit_plugin_contacts"),
	("health", "leptoskit_plugin_health"),
	("document-picker", "leptoskit_plugin_document_picker"),
	("image-picker", "leptoskit_plugin_image_picker"),
	("screen-orientation", "leptoskit_plugin_screen_orientation"),
	("posture", "leptoskit_plugin_posture"),
	("print", "leptoskit_plugin_print"),
	("brightness", "leptoskit_plugin_brightness"),
	("thermal", "leptoskit_plugin_thermal"),
	("home-widgets", "leptoskit_plugin_home_widgets"),
	("picture-in-picture", "leptoskit_plugin_picture_in_picture"),
	("keep-awake", "leptoskit_plugin_keep_awake"),
	("sqlite", "leptoskit_plugin_sqlite"),
	("store", "leptoskit_plugin_store"),
	("speech", "leptoskit_plugin_speech"),
	("video", "leptoskit_plugin_video"),
	("video-thumbnails", "leptoskit_plugin_video_thumbnails"),
	("logging", "leptoskit_plugin_logging"),
	("location", "leptoskit_plugin_location"),
	("app-usage", "leptoskit_plugin_app_usage"),
	(
		"local-authentication",
		"leptoskit_plugin_local_authentication",
	),
	("device-keys", "leptoskit_plugin_device_keys"),
	("notifications", "leptoskit_plugin_notifications"),
	("image_manipulator", "leptoskit_plugin_image_manipulator"),
	("screen-capture", "leptoskit_plugin_screen_capture"),
	("sharing", "leptoskit_plugin_sharing"),
	("store-review", "leptoskit_plugin_store_review"),
	("live-activities", "leptoskit_plugin_live_activities"),
	(
		"tracking-transparency",
		"leptoskit_plugin_tracking_transparency",
	),
	("passkeys", "leptoskit_plugin_passkeys"),
	("web-auth", "leptoskit_plugin_web_auth"),
	("sms", "leptoskit_plugin_sms"),
	("mail-composer", "leptoskit_plugin_mail_composer"),
	("media-library", "leptoskit_plugin_media_library"),
	("background-task", "leptoskit_plugin_background_task"),
	("maps", "leptoskit_plugin_maps"),
	("live-photo", "leptoskit_plugin_live_photo"),
	("web-browser", "leptoskit_plugin_web_browser"),
	("app-integrity", "leptoskit_plugin_app_integrity"),
	("blob", "leptoskit_plugin_blob"),
	("diagnostics", "leptoskit_plugin_diagnostics"),
	("dev-client", "leptoskit_plugin_dev_client"),
	("asset", "leptoskit_plugin_asset"),
	("age-range", "leptoskit_plugin_age_range"),
	("audio", "leptoskit_plugin_audio"),
	("recorder", "leptoskit_plugin_recorder"),
	(
		"android_alarm_manager",
		"leptoskit_plugin_android_alarm_manager",
	),
	("android_intent", "leptoskit_plugin_android_intent"),
];

const ANDROID_TESTS: &[&str] = &[
	"leptoskit_bridge_ffi/android-tests/AccessibilityTest.kt",
	"leptoskit_bridge_ffi/android-tests/ActivityResultBrokerTest.kt",
	"leptoskit_bridge_ffi/android-tests/NativeVectorViewTest.kt",
	"leptoskit_bridge_ffi/android-tests/NativeFailureViewTest.kt",
	"leptoskit_bridge_ffi/android-tests/NativeControlsTest.kt",
	"leptoskit_bridge_ffi/android-tests/NativeTextMeasurerTest.kt",
	"leptoskit_bridge_ffi/android-tests/NativeTextConstraintsTest.kt",
	"leptoskit_bridge_ffi/android-tests/NativeTextDrawTest.kt",
	"leptoskit_bridge_ffi/android-tests/RenderBatchTest.kt",
	"leptoskit_bridge_ffi/android-tests/RenderBatchFixture.kt",
	"leptoskit_plugin_secure_store/tests/android/SecureStorePluginTest.kt",
	"leptoskit_plugin_permissions/tests/android/PermissionsPluginTest.kt",
	"leptoskit_plugin_network/tests/android/NetworkPluginTest.kt",
	"leptoskit_plugin_network_info/tests/android/NetworkInfoPluginTest.kt",
	"leptoskit_plugin_application/tests/android/ApplicationPluginTest.kt",
	"leptoskit_plugin_device/tests/android/DevicePluginTest.kt",
	"leptoskit_plugin_device/tests/android/DeviceWireFixtures.kt",
	"leptoskit_plugin_localization/tests/android/LocalizationPluginTest.kt",
	"leptoskit_plugin_accessibility/tests/android/AccessibilityPluginTest.kt",
	"leptoskit_sensor/android-tests/MotionSensorTest.kt",
	"leptoskit_sensor/android-tests/SensorEncodingTest.kt",
	"leptoskit_plugin_health/tests/android/HealthWireTest.kt",
	"leptoskit_plugin_brightness/tests/android/BrightnessPluginTest.kt",
	"leptoskit_plugin_thermal/tests/android/ThermalPluginTest.kt",
	"leptoskit_plugin_home_widgets/tests/android/HomeWidgetsPluginTest.kt",
	"leptoskit_plugin_picture_in_picture/tests/android/PictureInPicturePluginTest.kt",
	"leptoskit_plugin_keep_awake/tests/android/KeepAwakePluginTest.kt",
	"leptoskit_plugin_speech/tests/android/SpeechPluginTest.kt",
	"leptoskit_plugin_video/tests/android/VideoPluginTest.kt",
	"leptoskit_plugin_video_thumbnails/tests/android/VideoThumbnailsWireTest.kt",
	"leptoskit_plugin_background_task/tests/android/BackgroundTaskWireTest.kt",
	"leptoskit_plugin_location/android-tests/LocationPluginTest.kt",
	"leptoskit_plugin_app_usage/android-tests/AppUsagePluginTest.kt",
	"leptoskit_plugin_local_authentication/tests/android/LocalAuthenticationPluginTest.kt",
	"leptoskit_plugin_device_keys/tests/android/DeviceKeysPluginTest.kt",
	"leptoskit_plugin_notifications/tests/android/NotificationsPluginTest.kt",
	"leptoskit_plugin_notifications/tests/android/WebPushTest.kt",
	"leptoskit_plugin_screen_capture/tests/android/ScreenCapturePluginTest.kt",
	"leptoskit_plugin_screen_orientation/tests/android/ScreenOrientationPluginTest.kt",
	"leptoskit_plugin_posture/tests/android/PosturePluginTest.kt",
	"leptoskit_plugin_calendar/tests/android/CalendarWireTest.kt",
	"leptoskit_plugin_camera/tests/android/CameraPluginTest.kt",
	"leptoskit_plugin_contacts/tests/android/ContactsWireTest.kt",
	"leptoskit_plugin_document_picker/tests/android/DocumentEncodingTest.kt",
	"leptoskit_plugin_image_picker/tests/android/ImagePickerEncodingTest.kt",
	"leptoskit_plugin_store_review/tests/android/StoreReviewPluginTest.kt",
	"leptoskit_plugin_sharing/tests/android/SharingTest.kt",
	"leptoskit_plugin_passkeys/tests/android/PasskeysPluginTest.kt",
	"leptoskit_plugin_web_auth/tests/android/WebAuthPluginTest.kt",
	"leptoskit_plugin_android_alarm_manager/tests/android/AlarmWireTest.kt",
	"leptoskit_plugin_android_alarm_manager/tests/android/AndroidAlarmManagerPluginTest.kt",
	"leptoskit_plugin_android_intent/tests/android/AndroidIntentWireTest.kt",
	"leptoskit_plugin_android_intent/tests/android/AndroidIntentPluginTest.kt",
	"leptoskit_plugin_sms/tests/android/SmsWireTest.kt",
	"leptoskit_plugin_mail_composer/tests/android/MailComposerWireTest.kt",
	"leptoskit_plugin_media_library/tests/android/MediaLibraryWireTest.kt",
	"leptoskit_plugin_maps/tests/android/MapsWireTest.kt",
	"leptoskit_plugin_live_photo/tests/android/LivePhotoWireTest.kt",
	"leptoskit_plugin_web_browser/tests/android/WebBrowserWireTest.kt",
	"leptoskit_plugin_print/tests/android/PrintWireTest.kt",
	"leptoskit_plugin_device_motion/tests/android/DeviceMotionWireTest.kt",
	"leptoskit_plugin_app_integrity/tests/android/AppIntegrityWireTest.kt",
	"leptoskit_plugin_blob/tests/android/BlobWireTest.kt",
	"leptoskit_plugin_diagnostics/tests/android/DiagnosticsWireTest.kt",
	"leptoskit_plugin_dev_client/tests/android/DevClientWireTest.kt",
	"leptoskit_plugin_asset/tests/android/AssetWireTest.kt",
	"leptoskit_plugin_age_range/tests/android/AgeRangeWireTest.kt",
	"leptoskit_plugin_recorder/tests/android/RecorderWireTest.kt",
];

/// The push-enabled app's only instrumentation test. It drives the messaging
/// service generation writes, which exists only while push is on, and so
/// cannot run in the suite app: that app is push-off, as
/// `NotificationsPluginTest` requires.
const PUSH_TEST: &str = "leptoskit_plugin_notifications/tests/android/NotificationsPushTest.kt";

/// The only instrumentation test of the app that has push on and no Firebase
/// settings: what its manifest declares, and what the plugin's own
/// registration answers in it.
const NO_FIREBASE_TEST: &str =
	"leptoskit_plugin_notifications/tests/android/NotificationsWithoutFirebaseTest.kt";

/// The Firebase app the push build's `[native.android.firebase]` names.
/// Nothing about it is real: generation only writes the values into
/// resources, and the test reads them back from `FirebaseApp`.
const FAKE_FIREBASE_PROJECT: &str = "leptoskit-ci-fake";
const FAKE_FIREBASE_APP_ID: &str = "1:000000000000:android:0000000000000000000000";
/// Shaped like a Google API key (`A` and 38 more), so the Firebase SDK's
/// format check passes, but it is no key at all.
const FAKE_FIREBASE_API_KEY: &str = "AIza-leptoskit-ci-fake-not-a-real-key00";

/// Instrumentation wrappers that call each plugin test file's `main`.
const WRAPPERS: &[(&str, &str)] = &[
	(
		"DocumentEncodingInstrumentationTest.kt",
		DOCUMENT_ENCODING_TEST,
	),
	("SmsWireInstrumentationTest.kt", SMS_WIRE_TEST),
	(
		"MailComposerWireInstrumentationTest.kt",
		MAIL_COMPOSER_WIRE_TEST,
	),
	(
		"WebBrowserWireInstrumentationTest.kt",
		WEB_BROWSER_WIRE_TEST,
	),
	(
		"ImagePickerEncodingInstrumentationTest.kt",
		IMAGE_PICKER_ENCODING_TEST,
	),
	("PrintWireInstrumentationTest.kt", PRINT_WIRE_TEST),
	(
		"DeviceMotionWireInstrumentationTest.kt",
		DEVICE_MOTION_WIRE_TEST,
	),
	("ContactsWireInstrumentationTest.kt", CONTACTS_WIRE_TEST),
	("AlarmWireInstrumentationTest.kt", ALARM_WIRE_TEST),
	("CalendarWireInstrumentationTest.kt", CALENDAR_WIRE_TEST),
	(
		"MediaLibraryWireInstrumentationTest.kt",
		MEDIA_LIBRARY_WIRE_TEST,
	),
	("MapsWireInstrumentationTest.kt", MAPS_WIRE_TEST),
	(
		"BackgroundTaskWireInstrumentationTest.kt",
		BACKGROUND_TASK_WIRE_TEST,
	),
	("LivePhotoWireInstrumentationTest.kt", LIVE_PHOTO_WIRE_TEST),
	(
		"VideoThumbnailsWireInstrumentationTest.kt",
		VIDEO_THUMBNAILS_WIRE_TEST,
	),
	(
		"AppIntegrityWireInstrumentationTest.kt",
		APP_INTEGRITY_WIRE_TEST,
	),
	("BlobWireInstrumentationTest.kt", BLOB_WIRE_TEST),
	(
		"DiagnosticsWireInstrumentationTest.kt",
		DIAGNOSTICS_WIRE_TEST,
	),
	("DevClientWireInstrumentationTest.kt", DEV_CLIENT_WIRE_TEST),
	("AssetWireInstrumentationTest.kt", ASSET_WIRE_TEST),
	("AgeRangeWireInstrumentationTest.kt", AGE_RANGE_WIRE_TEST),
];

const DOCUMENT_ENCODING_TEST: &str = r"package dev.leptoskit.plugins.documentpicker

import org.junit.Test

/** Runs the shared synthetic stream fixture without presenting a picker. */
class DocumentEncodingInstrumentationTest {
    @Test
    fun boundedReadsAndCancellation() {
        main()
    }
}
";

const SMS_WIRE_TEST: &str = r"package dev.leptoskit.plugins.sms

import org.junit.Test

/** Validates synthetic SMS compose framing without opening a messenger. */
class SmsWireInstrumentationTest {
    @Test
    fun boundedRecipientsAndBodies() {
        main()
    }
}
";

const MAIL_COMPOSER_WIRE_TEST: &str = r"package dev.leptoskit.plugins.mailcomposer

import org.junit.Test

/** Validates synthetic mail compose framing without opening a mail client. */
class MailComposerWireInstrumentationTest {
    @Test
    fun boundedAddressesAndFields() {
        main()
    }
}
";

const WEB_BROWSER_WIRE_TEST: &str = r"package dev.leptoskit.plugins.webbrowser

import org.junit.Test

/** Validates synthetic browser URL framing without opening Custom Tabs. */
class WebBrowserWireInstrumentationTest {
    @Test
    fun boundedHttpUrls() {
        main()
    }
}
";

const IMAGE_PICKER_ENCODING_TEST: &str = r"package dev.leptoskit.plugins.imagepicker

import org.junit.Test

/** Runs the shared reply-framing fixture without presenting a picker. */
class ImagePickerEncodingInstrumentationTest {
    @Test
    fun replyFramingRoundTrip() {
        main()
    }
}
";

const PRINT_WIRE_TEST: &str = r"package dev.leptoskit.plugins.print

import org.junit.Test

/** Validates synthetic print job framing without opening PrintManager. */
class PrintWireInstrumentationTest {
    @Test
    fun boundedHtmlAndPdfUris() {
        main()
    }
}
";

const DEVICE_MOTION_WIRE_TEST: &str = r"package dev.leptoskit.plugins.devicemotion

import org.junit.Test

/** Validates synthetic fused reading framing without opening SensorManager. */
class DeviceMotionWireInstrumentationTest {
    @Test
    fun fusedReadingRoundTrip() {
        main()
    }
}
";

const CONTACTS_WIRE_TEST: &str = r"package dev.leptoskit.plugins.contacts

import org.junit.Test

/** Validates synthetic contact framing without opening the address book. */
class ContactsWireInstrumentationTest {
    @Test
    fun boundedContactFields() {
        main()
    }
}
";

const ALARM_WIRE_TEST: &str = r"package dev.leptoskit.plugins.androidalarmmanager

import org.junit.Test

/** Runs the JVM wire, store and timing checks on the device too. */
class AlarmWireInstrumentationTest {
    @Test
    fun wireStoreAndTiming() {
        main()
    }
}
";

const CALENDAR_WIRE_TEST: &str = r"package dev.leptoskit.plugins.calendar

import org.junit.Test

/** Validates synthetic calendar framing without opening the calendar store. */
class CalendarWireInstrumentationTest {
    @Test
    fun boundedCalendarFields() {
        main()
    }
}
";

const MEDIA_LIBRARY_WIRE_TEST: &str = r"package dev.leptoskit.plugins.medialibrary

import org.junit.Test

/** Validates synthetic media-library framing without touching MediaStore. */
class MediaLibraryWireInstrumentationTest {
    @Test
    fun boundedListAndSave() {
        main()
    }
}
";

const VIDEO_THUMBNAILS_WIRE_TEST: &str = r"package dev.leptoskit.plugins.videothumbnails

import org.junit.Test

/** Validates synthetic video-thumbnail framing without decoding a video. */
class VideoThumbnailsWireInstrumentationTest {
    @Test
    fun boundedGetThumbnail() {
        main()
    }
}
";

const LIVE_PHOTO_WIRE_TEST: &str = r"package dev.leptoskit.plugins.livephoto

import org.junit.Test

/** Validates synthetic live-photo framing without loading a Live Photo. */
class LivePhotoWireInstrumentationTest {
    @Test
    fun boundedCreateAndPlayback() {
        main()
    }
}
";

const APP_INTEGRITY_WIRE_TEST: &str = r"package dev.leptoskit.plugins.appintegrity

import org.junit.Test

/** Validates synthetic app-integrity framing without OS attestation. */
class AppIntegrityWireInstrumentationTest {
    @Test
    fun boundedChallengeAndStatus() {
        main()
    }
}
";

const BLOB_WIRE_TEST: &str = r"package dev.leptoskit.plugins.blob

import org.junit.Test

/** Validates synthetic blob framing. */
class BlobWireInstrumentationTest {
    @Test
    fun smoke() {
        main()
    }
}
";

const DEV_CLIENT_WIRE_TEST: &str = r"package dev.leptoskit.plugins.devclient

import org.junit.Test

/** Validates development-guest addresses without a camera. */
class DevClientWireInstrumentationTest {
    @Test
    fun localAddressesMatchTheRustParser() {
        main()
    }
}
";

const DIAGNOSTICS_WIRE_TEST: &str = r"package dev.leptoskit.plugins.diagnostics

import org.junit.Test

/** Validates synthetic diagnostics framing. */
class DiagnosticsWireInstrumentationTest {
    @Test
    fun smoke() {
        main()
    }
}
";

const ASSET_WIRE_TEST: &str = r"package dev.leptoskit.plugins.asset

import org.junit.Test

/** Validates synthetic asset framing. */
class AssetWireInstrumentationTest {
    @Test
    fun smoke() {
        main()
    }
}
";

const AGE_RANGE_WIRE_TEST: &str = r"package dev.leptoskit.plugins.agerange

import org.junit.Test

/** Validates synthetic age-range framing without OS age APIs. */
class AgeRangeWireInstrumentationTest {
    @Test
    fun boundedThresholdAndStatus() {
        main()
    }
}
";

const BACKGROUND_TASK_WIRE_TEST: &str = r"package dev.leptoskit.plugins.backgroundtask

import org.junit.Test

/** Validates synthetic background-task framing without scheduling WorkManager. */
class BackgroundTaskWireInstrumentationTest {
    @Test
    fun boundedRegisterAndStatus() {
        main()
    }
}
";

const MAPS_WIRE_TEST: &str = r"package dev.leptoskit.plugins.maps

import org.junit.Test

/** Validates synthetic maps framing without creating a Google Map. */
class MapsWireInstrumentationTest {
    @Test
    fun boundedCameraAndMarkers() {
        main()
    }
}
";

#[derive(Parser)]
struct Args {
	/// Built `LeptosKit` CLI binary; its SDK and templates must match this
	/// checkout.
	#[arg(long)]
	cli: PathBuf,
	/// New destination. Existing directories are never overwritten.
	#[arg(long)]
	destination: PathBuf,
	/// Android native architecture, matching the eventual test emulator.
	#[arg(long, value_parser = ["android", "android-x86_64"], default_value = "android-x86_64")]
	target: String,
	/// Builds the push-enabled companion app instead of the plugin suite:
	/// `[native.android] push` on, a fake Firebase configuration, and only
	/// the push test.
	#[arg(long)]
	push: bool,
	/// Builds that companion without a Firebase configuration, as an app is
	/// that turns `[native.android] push` on and does nothing else.
	#[arg(long, conflicts_with = "push")]
	push_without_firebase: bool,
}

fn main() -> Result<()> {
	let args = Args::parse();
	let cli = args.cli.canonicalize().context("locate --cli binary")?;
	let sdk = Path::new(env!("CARGO_MANIFEST_DIR"))
		.join("../..")
		.canonicalize()
		.context("locate SDK checkout")?;
	let destination = std::path::absolute(&args.destination)?;
	// Its own name, and so its own package id, so the apps never replace each
	// other on the emulator they share.
	let name = if args.push {
		"native_push_suite"
	} else if args.push_without_firebase {
		"native_web_push_suite"
	} else {
		"native_plugin_suite"
	};

	run(Command::new(&cli)
		.args(["generate", "app"])
		.arg(&destination)
		.args(["--name", name, "--platform", "android", "--sdk-path"])
		.arg(&sdk))?;

	if args.push {
		configure_push(&destination, &sdk, Some(fake_firebase()), PUSH_TEST)?;
	} else if args.push_without_firebase {
		configure_push(&destination, &sdk, None, NO_FIREBASE_TEST)?;
	} else {
		configure(&destination, &sdk)?;
	}

	run(Command::new(&cli)
		.current_dir(&destination)
		.args(["native", "prepare", &args.target]))?;
	println!(
		"Android plugin suite prepared in {}\nrun the connectedDebugAndroidTest Gradle task there",
		destination.join("android").display()
	);
	Ok(())
}

fn run(command: &mut Command) -> Result<()> {
	let status = command
		.status()
		.with_context(|| format!("start {command:?}"))?;
	anyhow::ensure!(status.success(), "{command:?} exited with {status}");
	Ok(())
}

fn configure(destination: &Path, sdk: &Path) -> Result<()> {
	edit_toml(&destination.join("android/Cargo.toml"), |manifest| {
		for (_, package) in BASE_PLUGINS.iter().chain(OPTIONAL_PLUGINS) {
			add_dependency(manifest, sdk, package, Side::Host)?;
		}

		Ok(())
	})?;
	edit_toml(
		&destination.join("native_plugin_suite_app/Cargo.toml"),
		|manifest| {
			let dependencies = manifest
				.get_mut("dependencies")
				.and_then(toml::Value::as_table_mut)
				.context("app lacks dependencies table")?;
			dependencies.insert("serde_json".into(), "1".into());
			let mut futures = toml::Table::new();
			futures.insert("version".into(), "0.3".into());
			futures.insert("features".into(), vec!["executor"].into());
			dependencies.insert("futures".into(), futures.into());
			for package in [
				"leptoskit_bridge",
				"leptoskit_plugin_haptics",
				"leptoskit_plugin_battery",
				"leptoskit_plugin_device",
				"leptoskit_plugin_secure_store",
				"leptoskit_plugin_filesystem",
			] {
				add_dependency(manifest, sdk, package, Side::Guest)?;
			}
			for package in [
				"leptoskit_plugin_sqlite",
				"leptoskit_plugin_store",
				"leptoskit_plugin_logging",
				"leptoskit_plugin_crypto",
				"leptoskit_plugin_android_alarm_manager",
			] {
				add_dependency(manifest, sdk, package, Side::Guest)?;
			}
			// The guest needs only the wire protocol, not the image codecs.
			add_dependency(
				manifest,
				sdk,
				"leptoskit_plugin_image_manipulator",
				Side::GuestWithoutDefaults,
			)?;
			Ok(())
		},
	)?;
	edit_toml(&destination.join("leptoskit.toml"), |manifest| {
		let native = manifest
			.get_mut("native")
			.and_then(toml::Value::as_table_mut)
			.context("scaffold lacks native table")?;
		let plugins = native
			.entry("plugins")
			.or_insert_with(|| toml::Value::Array(Vec::new()))
			.as_array_mut()
			.context("native.plugins must be an array")?;
		for (name, _) in BASE_PLUGINS.iter().chain(OPTIONAL_PLUGINS) {
			plugins.push((*name).into());
		}

		// `HomeWidgetsPluginTest` draws from the layouts this generates.
		let widget = toml::toml! {
			kind = "status"
			name = "Status"
			sizes = ["small", "medium", "large"]
		};
		native.insert("widgets".into(), vec![widget].into());
		let ios = native
			.entry("ios")
			.or_insert_with(|| toml::Table::new().into())
			.as_table_mut()
			.context("native.ios must be a table")?;
		ios.insert("app-group".into(), "group.dev.leptoskit.suite".into());
		Ok(())
	})?;

	// This fixture never requests ATT. A selected plugin still requires an
	// app-owned purpose before iOS preparation; production scaffolds stay
	// blank.
	let plist_path = destination.join("ios/Info.plist");
	let mut info = plist::Value::from_file(&plist_path)?;
	info.as_dictionary_mut()
		.context("fixture Info.plist is not a dictionary")?
		.insert(
			"NSUserTrackingUsageDescription".into(),
			plist::Value::String(
				"This synthetic integration fixture validates tracking authorization status \
				 without requesting tracking permission."
					.into(),
			),
		);
	info.to_file_xml(plist_path)?;

	let guest = destination.join("native_plugin_suite_app/src/lib.rs");
	std::fs::write(guest, suite_guest()?)?;

	let tests = destination.join("android/app/src/androidTest/java");
	let config = leptoskit_config::LeptoskitConfig::load_from(destination)?;
	std::fs::write(
		tests.join("NativeAppTest.kt"),
		include_str!("../src/native/templates/NativeAppTest.kt")
			.replace("dev.leptoskit.generated", &config.native.package_id),
	)?;

	for relative in ANDROID_TESTS {
		let source = sdk.join("crates").join(relative);
		let name = source.file_name().context("test source lacks a filename")?;
		let output = tests.join(name);
		anyhow::ensure!(!output.exists(), "duplicate test file {}", output.display());

		std::fs::copy(&source, &output)
			.with_context(|| format!("copy Android test {}", source.display()))?;
	}

	std::fs::write(
		tests.join("SystemBarsTest.kt"),
		include_str!("../tests/fixtures/native_plugin_suite/SystemBarsTest.kt"),
	)?;
	std::fs::write(
		tests.join("LoggingFileTest.kt"),
		include_str!("../tests/fixtures/native_plugin_suite/LoggingFileTest.kt"),
	)?;

	for &(name, source) in WRAPPERS {
		let wrapper = tests.join(name);
		anyhow::ensure!(
			!wrapper.exists(),
			"duplicate test file {}",
			wrapper.display()
		);
		std::fs::write(wrapper, source)?;
	}

	Ok(())
}

/// The `[native.android.firebase]` settings of the push build.
fn fake_firebase() -> toml::Table {
	toml::Table::from_iter([
		("project-id".into(), FAKE_FIREBASE_PROJECT.into()),
		("app-id".into(), FAKE_FIREBASE_APP_ID.into()),
		("api-key".into(), FAKE_FIREBASE_API_KEY.into()),
	])
}

/// The push-enabled companion: the scaffold as generated, plus the
/// notifications plugin, `[native.android] push`, the `firebase` settings if
/// it has any, and `test` as the app's only instrumentation test. Nothing
/// else from the suite: its tests expect push off, and one plugin keeps this
/// second app's build small.
fn configure_push(
	destination: &Path,
	sdk: &Path,
	firebase: Option<toml::Table>,
	test: &str,
) -> Result<()> {
	edit_toml(&destination.join("android/Cargo.toml"), |manifest| {
		add_dependency(manifest, sdk, "leptoskit_plugin_notifications", Side::Host)
	})?;
	edit_toml(&destination.join("leptoskit.toml"), |manifest| {
		let native = manifest
			.get_mut("native")
			.and_then(toml::Value::as_table_mut)
			.context("scaffold lacks native table")?;
		native
			.entry("plugins")
			.or_insert_with(|| toml::Value::Array(Vec::new()))
			.as_array_mut()
			.context("native.plugins must be an array")?
			.push("notifications".into());
		let android = native
			.entry("android")
			.or_insert_with(|| toml::Value::Table(toml::Table::new()))
			.as_table_mut()
			.context("native.android must be a table")?;
		android.insert("push".into(), true.into());

		if let Some(firebase) = firebase {
			android.insert("firebase".into(), firebase.into());
		}

		Ok(())
	})?;

	let tests = destination.join("android/app/src/androidTest/java");
	// The scaffold's own app test runs in CI's universal app already.
	std::fs::remove_file(tests.join("NativeAppTest.kt"))
		.context("remove the scaffold's NativeAppTest.kt")?;
	let source = sdk.join("crates").join(test);
	let name = source.file_name().context("test source lacks a filename")?;
	std::fs::copy(&source, tests.join(name))
		.with_context(|| format!("copy Android test {}", source.display()))?;
	Ok(())
}

/// The scaffold guest with the suite's optional workers and headless alarm
/// handler spliced in.
fn suite_guest() -> Result<String> {
	// The acceptance fixture exercises optional plugins without adding them to
	// the default application's counter or capability grants.
	let source = include_str!("../src/native/templates/guest.rs");
	let marker = "Ok(\"File roundtrip passed\".to_owned())";
	anyhow::ensure!(
		source.matches(marker).count() == 1,
		"scaffold file action changed; update optional worker integration"
	);
	let mut source = source.replacen(
		marker,
		&format!("optional_workers().await?;\n\t{marker}"),
		1,
	);
	// A headless alarm launch runs the same entry point with no window.
	let ready = "status(\"Ready\");";
	anyhow::ensure!(
		source.matches(ready).count() == 1,
		"scaffold startup changed; update the headless alarm integration"
	);
	source = source.replacen(ready, &format!("{ready}\n\talarm_launch();"), 1);
	source.push('\n');

	source.push_str(include_str!(
		"../tests/fixtures/native_plugin_suite/workers.rs"
	));
	source.push('\n');
	source.push_str(include_str!(
		"../tests/fixtures/native_plugin_suite/alarm.rs"
	));
	Ok(source)
}

fn edit_toml(path: &Path, edit: impl FnOnce(&mut toml::Table) -> Result<()>) -> Result<()> {
	let mut document = toml::from_str(&std::fs::read_to_string(path)?)?;
	edit(&mut document)?;
	std::fs::write(path, toml::to_string_pretty(&document)?)?;
	Ok(())
}

/// Which crate of the generated app depends on an SDK plugin.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
	Host,
	Guest,
	GuestWithoutDefaults,
}

fn add_dependency(manifest: &mut toml::Table, sdk: &Path, package: &str, side: Side) -> Result<()> {
	let path = sdk.join("crates").join(package);
	anyhow::ensure!(
		path.join("Cargo.toml").is_file(),
		"missing SDK crate {package}"
	);
	let mut dependency = toml::Table::new();
	dependency.insert(
		"path".into(),
		path.to_str().context("SDK path is not UTF-8")?.into(),
	);

	if side != Side::Host {
		dependency.insert("features".into(), vec!["guest"].into());
	}

	if side == Side::GuestWithoutDefaults {
		dependency.insert("default-features".into(), false.into());
	}

	let dependencies = manifest
		.entry("dependencies")
		.or_insert_with(|| toml::Value::Table(toml::Table::new()))
		.as_table_mut()
		.context("dependencies must be a table")?;
	anyhow::ensure!(
		!dependencies.contains_key(package),
		"duplicate dependency {package}"
	);
	dependencies.insert(package.into(), dependency.into());
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn optional_actions_have_app_owned_configuration_and_safe_test_sources() -> Result<()> {
		let sdk = Path::new(env!("CARGO_MANIFEST_DIR"))
			.join("../..")
			.canonicalize()?;
		let mut suffix = [0; 8];
		getrandom::fill(&mut suffix)?;
		let destination =
			std::env::temp_dir().join(format!("leptoskit-actions-fixture-{}", hex::encode(suffix)));
		leptoskit_cli::native::scaffold::run(
			destination.to_str().unwrap(),
			Some("native_plugin_suite"),
			sdk.to_str(),
		)?;
		let result = (|| -> Result<()> {
			let plist_path = destination.join("ios/Info.plist");
			assert!(
				plist::Value::from_file(&plist_path)?
					.as_dictionary()
					.unwrap()
					.get("NSUserTrackingUsageDescription")
					.is_none()
			);
			configure(&destination, &sdk)?;
			let info = plist::Value::from_file(plist_path)?;
			assert!(
				info.as_dictionary().unwrap()["NSUserTrackingUsageDescription"]
					.as_string()
					.unwrap()
					.contains("without requesting tracking permission")
			);
			let config: toml::Value = toml::from_str(&std::fs::read_to_string(
				destination.join("leptoskit.toml"),
			)?)?;
			let plugins = config["native"]["plugins"].as_array().unwrap();
			for name in [
				"sharing",
				"store-review",
				"tracking-transparency",
				"sms",
				"mail-composer",
				"web-browser",
				"print",
				"android_alarm_manager",
			] {
				assert!(plugins.iter().any(|value| value.as_str() == Some(name)));
			}

			let tests = destination.join("android/app/src/androidTest/java");
			for name in [
				"StoreReviewPluginTest.kt",
				"SharingTest.kt",
				"SmsWireTest.kt",
				"SmsWireInstrumentationTest.kt",
				"MailComposerWireTest.kt",
				"MailComposerWireInstrumentationTest.kt",
				"WebBrowserWireTest.kt",
				"WebBrowserWireInstrumentationTest.kt",
				"AlarmWireTest.kt",
				"AndroidAlarmManagerPluginTest.kt",
				"AlarmWireInstrumentationTest.kt",
			] {
				assert!(tests.join(name).is_file(), "missing {name}");
			}
			Ok(())
		})();
		std::fs::remove_dir_all(destination)?;

		result
	}
}
