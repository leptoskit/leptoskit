use std::path::Path;

use leptoskit_config::LeptoskitConfig;
use leptoskit_native::fonts::Face;
use leptoskit_native::fonts::Fonts;

use super::MANIFEST;
use super::STYLESHEET;
use super::WebFonts;
use super::check;
use super::link_stylesheet;
use super::manifest;
use super::url_path;
use super::web;
use super::write_manifest;
use super::write_web;

/// TrueType's version tag, then enough bytes to pass for a font file.
const TRUETYPE: &[u8] = b"\0\x01\0\0 a font";
const OPENTYPE: &[u8] = b"OTTO a font";

const DECLARED: &str = r#"
[app]
name = "fonts_fixture"

[theme.fonts.hand]
family = "Skribble Noto Sketch"
faces = [
  { file = "fonts/Sketch.ttf" },
  { file = "fonts/Sketch-Italic.ttf", style = "italic" },
]

[theme.fonts.--gentle]
faces = [{ file = "fonts/Gentle 100%.otf", weight = [300, 900] }]
"#;

fn config(toml: &str) -> LeptoskitConfig {
	LeptoskitConfig::from_toml(toml, Path::new("fixture")).expect("a valid configuration")
}

fn project(files: &[(&str, &[u8])]) -> tempfile::TempDir {
	let root = tempfile::tempdir().expect("a temporary folder");

	for (file, bytes) in files {
		let path = root.path().join("assets").join(file);
		std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
		std::fs::write(path, bytes).expect("a file");
	}

	root
}

fn declared_project() -> tempfile::TempDir {
	project(&[
		("fonts/Sketch.ttf", TRUETYPE),
		("fonts/Sketch-Italic.ttf", TRUETYPE),
		("fonts/Gentle 100%.otf", OPENTYPE),
	])
}

#[test]
fn native_hosts_read_the_manifest_the_build_writes() {
	let root = declared_project();
	let generated = root.path().join(".leptoskit/mobile");
	let path = write_manifest(root.path(), &config(DECLARED), &generated).expect("a manifest");

	assert_eq!(path, generated.join(MANIFEST));

	let fonts = Fonts::from_json(&std::fs::read(path).expect("the manifest")).expect("its shape");

	// Families in key order: `--gentle` before `hand`, without the dashes.
	assert_eq!(fonts.family("gentle"), Some(0));
	assert_eq!(fonts.family("hand"), Some(1));
	assert_eq!(fonts.families[0].family, "gentle");
	assert_eq!(fonts.families[1].family, "Skribble Noto Sketch");
	assert_eq!(fonts.families[0].faces[0].file, "fonts/Gentle 100%.otf");
	assert_eq!(fonts.families[0].faces[0].weight, [300, 900]);
	assert_eq!(
		fonts.select(1, 400, true),
		Some(Face {
			index: 2,
			weight: 400
		})
	);
	assert_eq!(
		fonts.select(0, 1000, false),
		Some(Face {
			index: 0,
			weight: 900
		})
	);
}

#[test]
fn an_app_without_fonts_writes_an_empty_manifest() {
	let config = config("[app]\nname = \"plain\"\n");
	let manifest = manifest(&config).expect("a manifest");

	assert_eq!(
		Fonts::from_json(&manifest).expect("its shape"),
		Fonts::default()
	);
	assert_eq!(web(Path::new("assets"), &config).expect("no fonts"), None);
}

#[test]
fn a_missing_face_fails_the_build_naming_it() {
	let root = project(&[("fonts/Sketch.ttf", TRUETYPE)]);
	let error = check(root.path(), &config(DECLARED)).expect_err("two faces are missing");
	let message = format!("{error:#}");

	assert!(
		message.contains("[theme.fonts.--gentle] faces[0] declares `fonts/Gentle 100%.otf`"),
		"{message}"
	);
	assert!(message.contains("no font file at"), "{message}");
	assert!(
		message.contains(
			&root
				.path()
				.join("assets")
				.join("fonts")
				.display()
				.to_string(),
		),
		"{message}"
	);
	assert!(
		write_manifest(root.path(), &config(DECLARED), &root.path().join("out")).is_err(),
		"a manifest is written only for faces that exist"
	);
	assert!(!root.path().join("out").join(MANIFEST).exists());
}

#[test]
fn a_face_that_is_not_a_font_fails_the_build() {
	for (bytes, reason) in [
		(
			&b"wOF2 compressed"[..],
			"is not a TrueType or OpenType font",
		),
		(
			&b"ttcf collection"[..],
			"is not a TrueType or OpenType font",
		),
		(&b"\0\x01"[..], "is too short to be a font"),
	] {
		let root = project(&[
			("fonts/Sketch.ttf", bytes),
			("fonts/Sketch-Italic.ttf", TRUETYPE),
			("fonts/Gentle 100%.otf", OPENTYPE),
		]);
		let error = check(root.path(), &config(DECLARED)).expect_err("not a font");
		let message = format!("{error:#}");

		assert!(message.contains("[theme.fonts.hand] faces[0]"), "{message}");
		assert!(message.contains(reason), "{message}");
	}

	let root = project(&[
		("fonts/Sketch.ttf", b"true a font"),
		("fonts/Sketch-Italic.ttf", TRUETYPE),
		("fonts/Gentle 100%.otf", OPENTYPE),
	]);
	assert!(check(root.path(), &config(DECLARED)).is_ok());
}

#[test]
fn the_web_stylesheet_declares_every_face_and_names_every_family() {
	let root = declared_project();
	let fonts = web(&root.path().join("assets"), &config(DECLARED))
		.expect("readable faces")
		.expect("a stylesheet");

	// These files are too short to measure, so the families fall back to the
	// system font.
	assert_eq!(
		fonts.css,
		concat!(
			r#"@font-face{font-family:"gentle";src:url("assets/fonts/Gentle%20100%25.otf") format("opentype");font-weight:300 900;font-style:normal;font-display:swap;}"#,
			r#"@font-face{font-family:"Skribble Noto Sketch";src:url("assets/fonts/Sketch.ttf") format("truetype");font-weight:400;font-style:normal;font-display:swap;}"#,
			r#"@font-face{font-family:"Skribble Noto Sketch";src:url("assets/fonts/Sketch-Italic.ttf") format("truetype");font-weight:400;font-style:italic;font-display:swap;}"#,
			r#":root{--gentle:"gentle",ui-sans-serif,system-ui,sans-serif;--hand:"Skribble Noto Sketch",ui-sans-serif,system-ui,sans-serif;}"#,
		)
	);
	// The italic is left for the pages that use it.
	assert_eq!(
		fonts.preload,
		[
			"assets/fonts/Gentle%20100%25.otf",
			"assets/fonts/Sketch.ttf"
		]
	);
	assert_eq!(fonts.script(), "", "there is no sized fallback to load");
}

/// A repository font file, small enough to read in a test.
pub(super) fn repository_font(file: &str) -> Vec<u8> {
	let path = Path::new(env!("CARGO_MANIFEST_DIR"))
		.join("../..")
		.join(file);
	std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn text_keeps_its_place_when_the_font_arrives() {
	let sketch = repository_font("examples/typefaces/assets/fonts/SkribbleNotoSketch-Latin.ttf");
	let root = project(&[("Sketch.ttf", &sketch)]);
	let fonts = web(
		&root.path().join("assets"),
		&config(
			r#"
[app]
name = "sketch"

[theme.fonts.hand]
family = "Noto Sketch"
faces = [{ file = "Sketch.ttf" }]
"#,
		),
	)
	.expect("a readable face")
	.expect("a stylesheet");

	// The sizes are what fontTools reads from the same file: English text
	// is 0.5089 em wide on average, against Arial's 0.43672, and a line is
	// 1.069 em above the baseline and 0.293 em below it.
	assert!(
		fonts.css.contains(
			"font-weight:400;font-style:normal;size-adjust:116.53%;ascent-override:91.74%;\
			 descent-override:25.14%;line-gap-override:0.00%;"
		),
		"{}",
		fonts.css
	);
	assert!(
		fonts
			.css
			.contains("@font-face{font-family:\"Noto Sketch Fallback\";src:local(\"Arial\"),"),
		"{}",
		fonts.css
	);
	assert!(
		fonts.css.ends_with(
			":root{--hand:\"Noto Sketch\",\"Noto Sketch Fallback\",ui-sans-serif,system-ui,sans-serif;}"
		),
		"{}",
		fonts.css
	);
	// Browsers use the letters, and Firefox the fallback, only when they have
	// loaded before the text is drawn, so the page loads them straight after
	// the stylesheet.
	assert!(fonts.script().starts_with("<script>"));
	let page = link_stylesheet("<head></head>", &fonts);
	assert!(
		page.ends_with(&format!(
			"leptoskit-fonts.css\" />{}</head>",
			fonts.script()
		)),
		"{page}"
	);
	assert_eq!(link_stylesheet(&page, &fonts), page, "linked once");
}

#[test]
fn a_variable_font_falls_back_to_a_regular_and_a_bold_face() {
	let gentle =
		repository_font("examples/typefaces/assets/fonts/SkribbleVariableGentle-Latin.ttf");
	let rules = |weight| {
		super::metrics::fallbacks(&gentle, weight)
			.iter()
			.map(|fallback| fallback.rule("Gentle Fallback", "normal"))
			.collect::<Vec<_>>()
	};

	let both = rules([300, 1000]);
	assert_eq!(both.len(), 2, "{both:?}");
	assert!(both[0].contains("local(\"Arial\")"), "{both:?}");
	assert!(both[0].contains("font-weight:300 599;"), "{both:?}");
	assert!(both[1].contains("local(\"Arial Bold\")"), "{both:?}");
	assert!(both[1].contains("font-weight:600 1000;"), "{both:?}");

	let regular = rules([300, 500]);
	assert_eq!(regular.len(), 1, "{regular:?}");
	assert!(regular[0].contains("font-weight:300 500;"), "{regular:?}");
	let bold = rules([700, 700]);
	assert_eq!(bold.len(), 1, "{bold:?}");
	assert!(bold[0].contains("font-weight:700;"), "{bold:?}");
}

#[test]
fn a_monospace_font_falls_back_to_a_monospace_face() {
	let mono = repository_font("devtools/assets/fonts/SkribbleMonoPlayful-DevTools.ttf");
	let root = project(&[("Mono.ttf", &mono)]);
	let fonts = web(
		&root.path().join("assets"),
		&config(
			r#"
[app]
name = "mono"

[theme.fonts.code]
faces = [{ file = "Mono.ttf" }]
"#,
		),
	)
	.expect("a readable face")
	.expect("a stylesheet");

	assert!(
		fonts.css.contains("local(\"Courier New\")"),
		"{}",
		fonts.css
	);
	assert!(
		fonts
			.css
			.ends_with(":root{--code:\"code\",\"code Fallback\",ui-monospace,monospace;}"),
		"{}",
		fonts.css
	);
}

/// The web fonts of an app that declares `families` from `files`.
fn web_fonts(files: &[(&str, &[u8])], families: &str) -> WebFonts {
	web(
		&project(files).path().join("assets"),
		&config(&format!("[app]\nname = \"faces\"\n\n{families}")),
	)
	.expect("readable faces")
	.expect("a stylesheet")
}

/// The family and weight of each rule with letters in it, in order.
fn letters(css: &str) -> Vec<(&str, &str)> {
	css.split("@font-face{")
		.filter(|rule| rule.contains("src:url(data:font/woff2;base64,"))
		.map(|rule| {
			let value = |property: &str| {
				let (_, value) = rule.split_once(property).expect(property);

				value.split(';').next().expect("a value")
			};

			(value("font-family:"), value("font-weight:"))
		})
		.collect()
}

#[test]
fn pages_carry_the_letters_of_each_familys_body_and_bold_faces() {
	let sketch = repository_font("examples/typefaces/assets/fonts/SkribbleNotoSketch-Latin.ttf");
	let fonts = web_fonts(
		&[
			("Bold.ttf", &sketch),
			("Medium.ttf", &sketch),
			("Italic.ttf", &sketch),
			("Book.ttf", &sketch),
		],
		r#"[theme.fonts.body]
faces = [
  { file = "Bold.ttf", weight = 700 },
  { file = "Medium.ttf", weight = 500 },
  { file = "Italic.ttf", style = "italic" },
  { file = "Book.ttf", weight = 350 },
]
"#,
	);

	assert_eq!(
		letters(&fonts.css),
		[("\"body\"", "350"), ("\"body\"", "700")]
	);
	assert!(fonts.preload.is_empty(), "{:?}", fonts.preload);

	// The letters come after the file's own rule, so browsers look in them
	// first, and hold the text back for the moment it takes to read them.
	let file = fonts.css.find("url(\"assets/Book.ttf\")");
	let carried = fonts.css.find("url(data:");
	assert!(file.is_some() && file < carried, "{}", fonts.css);
	assert!(
		fonts
			.css
			.contains("font-style:normal;font-display:block;unicode-range:U+20-7E,U+A0-FF,"),
		"{}",
		fonts.css
	);
	// The script tells them from an app's own faces by how the range starts.
	assert!(
		fonts.script().contains(r"/^U\+20-7E,/i"),
		"{}",
		fonts.script()
	);
	// The same rules go in a `<style>`, which nothing in them may end.
	assert!(!fonts.css.contains('<'));
}

#[test]
fn a_page_carries_only_as_many_letters_as_it_has_room_for() {
	let sketch = repository_font("examples/typefaces/assets/fonts/SkribbleNotoSketch-Latin.ttf");
	let fonts = web_fonts(
		&[("Sketch.ttf", &sketch), ("Bold.ttf", &sketch)],
		r#"[theme.fonts.a]
faces = [{ file = "Sketch.ttf" }, { file = "Bold.ttf", weight = 700 }]

[theme.fonts.b]
faces = [{ file = "Sketch.ttf" }]

[theme.fonts.c]
faces = [{ file = "Sketch.ttf" }]

[theme.fonts.d]
faces = [{ file = "Bold.ttf" }]
"#,
	);

	// Three of these faces fit. The body faces come first, and the one that
	// is left out is fetched along with the page instead.
	assert_eq!(
		letters(&fonts.css),
		[("\"a\"", "400"), ("\"b\"", "400"), ("\"c\"", "400")]
	);
	assert_eq!(fonts.preload, ["assets/Bold.ttf"]);
}

#[test]
fn preload_fetches_the_whole_file_too_or_nothing() {
	let sketch = repository_font("examples/typefaces/assets/fonts/SkribbleNotoSketch-Latin.ttf");
	let family = |file: &str, extra: &str| {
		web_fonts(
			&[("Sketch.ttf", &sketch), ("Icons.ttf", TRUETYPE)],
			&format!("[theme.fonts.body]\n{extra}\nfaces = [{{ file = \"{file}\" }}]\n"),
		)
	};

	let both = family("Sketch.ttf", "preload = true");
	assert_eq!(letters(&both.css).len(), 1);
	assert_eq!(both.preload, ["assets/Sketch.ttf"]);

	let neither = family("Sketch.ttf", "preload = false");
	assert!(letters(&neither.css).is_empty());
	assert!(neither.preload.is_empty());

	// A font with no Latin letters to carry is still fetched early.
	let icons = family("Icons.ttf", "");
	assert!(letters(&icons.css).is_empty());
	assert_eq!(icons.preload, ["assets/Icons.ttf"]);
	assert_eq!(icons.script(), "", "nothing to load");
	assert!(family("Icons.ttf", "preload = false").preload.is_empty());
}

#[test]
fn web_builds_write_and_link_the_stylesheet_once() {
	let root = declared_project();
	let out = root.path().join("dist");
	std::fs::create_dir_all(&out).expect("the output folder");
	std::fs::write(
		out.join("index.html"),
		"<html><head><script type=\"module\" src=\"./pkg/app.js\"></script></head></html>",
	)
	.expect("the page");

	write_web(root.path(), &config(DECLARED), &out).expect("the stylesheet");
	write_web(root.path(), &config(DECLARED), &out).expect("the stylesheet again");

	assert!(out.join(STYLESHEET).is_file());
	assert_eq!(
		std::fs::read_to_string(out.join("index.html")).expect("the page"),
		"<html><head><script type=\"module\" src=\"./pkg/app.js\"></script><link rel=\"preload\" \
		 href=\"./assets/fonts/Gentle%20100%25.otf\" as=\"font\" type=\"font/otf\" crossorigin \
		 /><link rel=\"preload\" href=\"./assets/fonts/Sketch.ttf\" as=\"font\" type=\"font/ttf\" \
		 crossorigin /><link rel=\"stylesheet\" href=\"./leptoskit-fonts.css\" /></head></html>"
	);

	// Fonts the app no longer declares leave the build.
	write_web(root.path(), &config("[app]\nname = \"plain\"\n"), &out).expect("no stylesheet");
	assert!(!out.join(STYLESHEET).exists());
}

#[test]
fn the_stylesheet_links_from_the_root_unless_the_page_is_relative() {
	let fonts = WebFonts {
		css: String::new(),
		preload: Vec::new(),
		ready: false,
	};
	assert_eq!(
		link_stylesheet("<HEAD><!-- leptoskit-fonts.css --></HEAD>", &fonts),
		"<HEAD><!-- leptoskit-fonts.css --><link rel=\"stylesheet\" href=\"/leptoskit-fonts.css\" \
		 /></HEAD>"
	);
	assert_eq!(
		link_stylesheet("<head><base href=\"/docs/\" /></head>", &fonts),
		"<head><base href=\"/docs/\" /><link rel=\"stylesheet\" href=\"leptoskit-fonts.css\" \
		 /></head>"
	);
	assert_eq!(link_stylesheet("<body></body>", &fonts), "<body></body>");
}

#[test]
fn a_rebuild_replaces_the_links_of_the_last_one_in_place() {
	let fonts = |preload: &[&str], ready| WebFonts {
		css: String::new(),
		preload: preload.iter().map(|&file| file.to_owned()).collect(),
		ready,
	};
	let page = "<head><link rel=\"preload\" href=\"/hero.avif\" as=\"image\" crossorigin /><link \
	            rel=\"stylesheet\" href=\"/leptoskit-fonts.css\" /><link rel=\"stylesheet\" \
	            href=\"/site.css\" /></head>";
	let two = link_stylesheet(page, &fonts(&["assets/a.ttf", "assets/b.ttf"], true));

	assert_eq!(two.matches("as=\"font\"").count(), 2, "{two}");
	assert!(
		two.find("leptoskit-fonts.css") < two.find("site.css"),
		"the page's own styles stay last: {two}"
	);

	let one = link_stylesheet(&two, &fonts(&["assets/b.ttf"], true));
	assert_eq!(one.matches("as=\"font\"").count(), 1, "{one}");
	assert!(!one.contains("assets/a.ttf"), "{one}");
	assert_eq!(one.matches("<script>").count(), 1, "{one}");
	assert_eq!(link_stylesheet(&one, &fonts(&[], false)), page);
}

#[test]
fn file_names_are_escaped_as_url_paths() {
	assert_eq!(
		url_path("fonts/a b#c?d%e.ttf"),
		"fonts/a%20b%23c%3Fd%25e.ttf"
	);
	assert_eq!(url_path("a\"<b>&c.ttf"), "a%22%3Cb%3E%26c.ttf");
}
