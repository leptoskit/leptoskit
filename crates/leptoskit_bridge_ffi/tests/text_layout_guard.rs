//! Each Android host takes every setting that decides where text breaks and
//! how tall its lines are from one object, which both measures and draws.
//!
//! Layout reserves the box the host measured, so a text view that lays its
//! text out with a setting of its own can need a line more than its frame
//! holds and lose it: Android 15 broke text views' lines by glyph bounds, the
//! measurer broke them by advances, and the last letter of a word was never
//! drawn. The instrumented tests in `android-tests` hold the two to the same
//! result on a device; this test reads the sources wherever the crate's tests
//! run, and fails on a setting made outside the object.

use std::fs;
use std::path::Path;
use std::path::PathBuf;

/// Code that decides how Android lays text out, or makes a label that would
/// clip its ink to its frame.
const TEXT_LAYOUT: &[&str] = &[
	"StaticLayout.Builder",
	"DynamicLayout.Builder",
	"breakStrategy =",
	"setBreakStrategy(",
	"hyphenationFrequency =",
	"setHyphenationFrequency(",
	"isFallbackLineSpacing =",
	"setFallbackLineSpacing(",
	"setUseLineSpacingFromFallbacks(",
	"useBoundsForWidth =",
	"setUseBoundsForWidth(",
	"COMPLEX_UNIT_SP",
	"scaledDensity",
	"?: TextView(",
	"-> TextView(",
	"= TextView(",
	"    TextView(",
];

/// The object that lays text out for each host, by the file it is in.
const DESIGNATED: &[(&str, &str)] = &[
	(
		"leptoskit_bridge_ffi/mobile/NativeTextMeasurer.kt",
		"internal object NativeTextLayout {",
	),
	(
		"leptoskit_android/android/WidgetHost.kt",
		"internal object TextLayout {",
	),
];

/// What measures text and what draws it, and the call each makes.
const USERS: &[(&str, &str, usize)] = &[
	(
		"leptoskit_bridge_ffi/mobile/NativeTextMeasurer.kt",
		"NativeTextLayout.layout(",
		1,
	),
	(
		"leptoskit_bridge_ffi/mobile/NativeTextMeasurer.kt",
		"NativeTextLayout.lineHeight(",
		1,
	),
	(
		"leptoskit_bridge_ffi/mobile/NativeWidgetProps.kt",
		"NativeTextLayout.apply(",
		1,
	),
	(
		"leptoskit_bridge_ffi/mobile/NativeWidgetProps.kt",
		"NativeTextLayout.lineHeight(",
		1,
	),
	// Labels and buttons.
	(
		"leptoskit_bridge_ffi/mobile/NativeWidgetRenderer.kt",
		"NativeTextLayout.draw(",
		2,
	),
	(
		"leptoskit_android/android/WidgetHost.kt",
		" TextLayout.layout(",
		1,
	),
	(
		"leptoskit_android/android/WidgetHost.kt",
		" TextLayout.apply(",
		2,
	),
	(
		"leptoskit_android/android/WidgetHost.kt",
		"!TextLayout.draw(",
		2,
	),
];

/// The folders, under `crates/`, that hold the Android hosts' sources.
const HOSTS: &[&str] = &[
	"leptoskit_bridge_ffi/android",
	"leptoskit_bridge_ffi/mobile",
	"leptoskit_android/android",
];

/// Views that show the host's own words, such as its status or what a review
/// says, which layout never measures.
const STATUS: &[&str] = &[
	"leptoskit_bridge_ffi/mobile/LeptosKitApplicationView.kt",
	"leptoskit_bridge_ffi/mobile/LeptosKitView.kt",
	"leptoskit_bridge_ffi/mobile/NativeDevtoolsPanel.kt",
];

const UPDATE_NOTICE: &str = "leptoskit_bridge_ffi/mobile/NativeUpdateNotice.kt";
const STATUS_LABEL: &str = "val message = TextView(context)";

#[test]
fn android_lays_text_out_only_through_the_object_that_measures_it() {
	let mut scanned = 0;

	for folder in HOSTS {
		for (name, source) in sources(folder) {
			if STATUS.contains(&name.as_str()) {
				continue;
			}

			scanned += 1;
			let outside = match DESIGNATED.iter().find(|(file, _)| *file == name) {
				Some((_, object)) => {
					let body = object_body(&source, object);
					source.replace(body, "")
				}
				None => source,
			};

			for line in outside.lines().filter(|line| !is_comment(line)) {
				// Only the host's status label sits outside the measured guest tree.
				if name == UPDATE_NOTICE && line.trim() == STATUS_LABEL {
					continue;
				}

				for pattern in TEXT_LAYOUT {
					assert!(
						!line.contains(pattern),
						"{name} lays text out on its own ({}): take it from the object that \
						 measures, so the view needs the frame layout gave it",
						line.trim()
					);
				}
			}
		}
	}

	assert!(scanned > 0, "no Android host source was read");
}

#[test]
fn the_update_notice_announces_its_single_host_status_label() {
	let source = read(UPDATE_NOTICE);
	let compact: String = source.split_whitespace().collect();
	assert_eq!(compact.matches("TextView(").count(), 1, "{UPDATE_NOTICE}");

	for line in [
		STATUS_LABEL,
		r#"const val MESSAGE = "Update downloaded.""#,
		"message.text = MESSAGE",
		"addView(message, LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f))",
		"if (announce && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) accessibilityPaneTitle = MESSAGE",
	] {
		assert!(
			source.lines().any(|code| code.trim() == line),
			"{UPDATE_NOTICE} lost {line}"
		);
	}
}

#[test]
fn measuring_and_drawing_break_lines_by_advances() {
	for (file, object) in DESIGNATED {
		let source = read(file);
		let body = object_body(&source, object);

		for setting in [
			"setUseBoundsForWidth(false)",
			"useBoundsForWidth = false",
			".setBreakStrategy(BREAK_STRATEGY)",
			"breakStrategy = BREAK_STRATEGY",
			".setHyphenationFrequency(HYPHENATION)",
			"hyphenationFrequency = HYPHENATION",
			"setUseLineSpacingFromFallbacks(",
			"isFallbackLineSpacing = ",
			".setIncludePad(false)",
			"includeFontPadding = false",
		] {
			assert!(body.contains(setting), "{object} in {file} lost {setting}");
		}
	}
}

#[test]
fn measurers_and_renderers_use_the_object() {
	for (file, call, count) in USERS {
		let source = read(file);

		assert_eq!(
			source.matches(call).count(),
			*count,
			"calls of {call} in {file}"
		);
	}
}

/// The lines of `object`, from its declaration to its closing brace.
fn object_body<'a>(source: &'a str, object: &str) -> &'a str {
	let start = source.find(object).expect("the designated object");
	let end = source[start..].find("\n}\n").expect("the object's end");

	&source[start..start + end]
}

/// Whether `line` is only a comment.
fn is_comment(line: &str) -> bool {
	let line = line.trim_start();

	line.starts_with("//") || line.starts_with("* ") || line.starts_with("/*")
}

fn crates() -> &'static Path {
	Path::new(env!("CARGO_MANIFEST_DIR"))
		.parent()
		.expect("crates folder")
}

/// A host's source, with the line endings of every other checkout: Windows may
/// check it out with CRLF.
fn read(file: &str) -> String {
	fs::read_to_string(crates().join(file))
		.expect("a host source is UTF-8")
		.replace("\r\n", "\n")
}

/// Every Kotlin file directly in `folder`, by its name under `crates/`.
fn sources(folder: &str) -> Vec<(String, String)> {
	fs::read_dir(crates().join(folder))
		.expect("a host's folder")
		.map(|entry| entry.expect("a folder entry").path())
		.filter(|path: &PathBuf| path.extension().is_some_and(|extension| extension == "kt"))
		.map(|path| {
			let name = path.file_name().expect("a file name").to_string_lossy();
			let name = format!("{folder}/{name}");
			let source = read(&name);

			(name, source)
		})
		.collect()
}
