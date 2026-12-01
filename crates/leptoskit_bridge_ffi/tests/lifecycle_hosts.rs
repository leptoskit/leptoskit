//! Every Android and iOS host that runs a guest says whether the app is on
//! screen, from before the guest can ask a plugin for anything. Plugins keep
//! the camera off out of sight; a host that says nothing leaves it on.
//!
//! The hosts run on devices; this holds their sources to it on every machine.

use std::path::Path;

fn source(name: &str) -> String {
	let path = Path::new(env!("CARGO_MANIFEST_DIR"))
		.join("mobile")
		.join(name);
	std::fs::read_to_string(&path)
		.unwrap_or_else(|error| panic!("{}: {error}", path.display()))
		.replace("\r\n", "\n")
}

/// The text from `start` to the first `end` after it.
fn section<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
	let from = source.find(start).unwrap_or_else(|| panic!("no {start:?}"));
	let length = source[from..]
		.find(end)
		.unwrap_or_else(|| panic!("{start:?} never reaches {end:?}"));
	&source[from..from + length]
}

#[test]
fn every_host_that_spawns_a_guest_thread_reports_the_lifecycle_first() {
	let mobile = Path::new(env!("CARGO_MANIFEST_DIR")).join("mobile");
	let mut hosts = Vec::new();

	for entry in std::fs::read_dir(mobile).unwrap() {
		let name = entry.unwrap().file_name().into_string().unwrap();
		let (spawn, enable) = match Path::new(&name).extension().and_then(|kind| kind.to_str()) {
			Some("kt") => ("NativeApp.guestSpawn(", "ableLifecycle("),
			Some("swift") => ("lk_guest_spawn(", "lk_app_enable_lifecycle("),
			_ => continue,
		};
		let source = source(&name);
		let Some(spawned) = source.find(spawn) else {
			continue;
		};
		let enabled = source
			.find(enable)
			.unwrap_or_else(|| panic!("{name} runs a guest and never reports the lifecycle"));
		assert!(enabled < spawned, "{name} reports the lifecycle too late");
		hosts.push(name);
	}

	hosts.sort();
	assert_eq!(
		hosts,
		[
			"LeptosKitView.kt",
			"NativeGuestRuntime.swift",
			"NativeHeadlessGuest.kt"
		]
	);
}

#[test]
fn android_takes_a_stopped_activity_and_no_other_for_out_of_sight() {
	let view = source("LeptosKitView.kt");
	let follower = section(&view, "internal class NativeActivityLifecycle(", "\n}\n");

	for (callback, state) in [
		("onActivityStarted(started: Activity)", "INACTIVE"),
		("onActivityResumed(resumed: Activity)", "ACTIVE"),
		("onActivityPaused(paused: Activity)", "INACTIVE"),
		("onActivityStopped(stopped: Activity)", "BACKGROUND"),
		("onActivityDestroyed(destroyed: Activity)", "BACKGROUND"),
	] {
		let line = section(follower, callback, "\n");
		assert!(
			line.ends_with(&format!("NativeAppState.{state})")),
			"{callback}: {line}"
		);
	}

	let states = section(&view, "internal object NativeAppState {", "\n}\n");

	for (state, code) in [("ACTIVE", 0), ("INACTIVE", 1), ("BACKGROUND", 2)] {
		assert!(states.contains(&format!("const val {state} = {code}")));
	}

	assert!(
		source("NativeHeadlessGuest.kt")
			.contains("NativeApp.enableLifecycle(app, NativeAppState.BACKGROUND)"),
		"a guest with no window is never on screen"
	);
}

#[test]
fn android_delivers_no_display_frame_out_of_sight() {
	let view = source("LeptosKitView.kt");

	for function in ["private fun scheduleFrame()", "private fun deliverFrame("] {
		assert!(
			section(&view, function, "\n    }\n").contains("!onScreen"),
			"{function}"
		);
	}

	assert!(
		section(&view, "private fun lifecycleChanged(", "\n    }\n").contains("scheduleFrame()"),
		"a guest waiting for a frame gets one once the app is back"
	);
}

#[test]
fn ios_takes_a_background_scene_and_no_other_for_out_of_sight() {
	let runtime = source("NativeGuestRuntime.swift");

	for (notification, state) in [
		("willEnterForegroundNotification", "inactive"),
		("didActivateNotification", "active"),
		("willDeactivateNotification", "inactive"),
		("didEnterBackgroundNotification", "background"),
		("didDisconnectNotification", "background"),
	] {
		assert!(
			runtime.contains(&format!("observe(UIScene.{notification}, .{state})")),
			"{notification}"
		);
	}

	for (state, code) in [("active", 0), ("inactive", 1), ("background", 2)] {
		assert!(runtime.contains(&format!("case {state} = {code}")));
	}
}
