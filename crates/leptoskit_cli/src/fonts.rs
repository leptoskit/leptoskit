//! The typefaces an app declares under `[theme.fonts]`.
//!
//! Every build checks that each declared face is a font file inside the
//! app's assets folder, which the build already ships. Native builds then
//! write `fonts.json`, the manifest each host installs before its first
//! layout (the shape `leptoskit_native::fonts::Fonts` reads), and web builds
//! write `leptoskit-fonts.css`, which declares each face with `@font-face`
//! and names each family as the custom property `font-[var(--name)]` reads.
//!
//! A page must look finished in its first frame, before any font file can
//! arrive, so the stylesheet carries the Latin letters of the faces most text
//! is drawn in (see [`letters`]). For the rest, and for text in another
//! script, it declares a fallback for each face: a font the device already
//! has, scaled to the size of the app's (see [`metrics`]), so the page doesn't
//! jump when the file does arrive.

use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use leptoskit_config::FontConfig;
use leptoskit_config::FontFaceConfig;
use leptoskit_config::FontStyleConfig;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::ThemeConfig;
use serde::Serialize;

mod letters;
mod metrics;

/// The manifest native hosts read, beside the app bundle.
pub(crate) const MANIFEST: &str = "fonts.json";

/// The stylesheet web builds write beside `index.html`.
pub(crate) const STYLESHEET: &str = "leptoskit-fonts.css";

/// The weight plain text is drawn at.
const REGULAR: u16 = 400;

/// The weight bold text is drawn at.
const BOLD: u16 = 700;

/// The most letters a page carries, in bytes of WOFF2: about four faces of one
/// weight, or two variable fonts. They are part of the page, so more of them
/// would hold up its first frame on a slow connection.
const LETTERS_LIMIT: usize = 96 * 1024;

/// What a family falls back to when neither its file nor its sized fallback
/// can draw the text.
const FALLBACK: &str = "ui-sans-serif,system-ui,sans-serif";

/// As [`FALLBACK`], for a family whose characters all have one width.
const MONOSPACE_FALLBACK: &str = "ui-monospace,monospace";

#[derive(Serialize)]
struct Manifest<'a> {
	families: Vec<ManifestFamily<'a>>,
}

#[derive(Serialize)]
struct ManifestFamily<'a> {
	name: &'a str,
	family: &'a str,
	faces: Vec<ManifestFace<'a>>,
}

#[derive(Serialize)]
struct ManifestFace<'a> {
	file: &'a str,
	weight: [u16; 2],
	italic: bool,
}

/// The declared families in manifest order, by custom property name.
fn families(config: &LeptoskitConfig) -> impl Iterator<Item = (&str, &str, &FontConfig)> {
	config
		.theme
		.iter()
		.flat_map(|theme| theme.fonts.iter())
		.map(|(key, font)| {
			let name = ThemeConfig::property_name(key);
			let family = font.family.as_deref().map_or(name, str::trim);

			(name, family, font)
		})
}

/// Fails unless every declared face is a TrueType or OpenType file in the
/// app's assets folder, naming the face and where it looked.
pub(crate) fn check(root: &Path, config: &LeptoskitConfig) -> Result<()> {
	let assets = root.join(&config.build.inputs.assets);

	for (key, font) in config.theme.iter().flat_map(|theme| theme.fonts.iter()) {
		for (index, face) in font.faces.iter().enumerate() {
			check_face(&face_path(&assets, &face.file)).with_context(|| {
				format!(
					"[theme.fonts.{key}] faces[{index}] declares `{}`, which must be a font file \
					 in the app's assets folder",
					face.file
				)
			})?;
		}
	}

	Ok(())
}

/// Whether `path` is a file that starts as a TrueType or OpenType font does.
fn check_face(path: &Path) -> Result<()> {
	use std::io::Read as _;

	let mut file =
		std::fs::File::open(path).with_context(|| format!("no font file at {}", path.display()))?;
	let mut tag = [0; 4];

	file.read_exact(&mut tag)
		.with_context(|| format!("{} is too short to be a font", path.display()))?;
	anyhow::ensure!(
		matches!(&tag, b"\0\x01\0\0" | b"true" | b"OTTO"),
		"{} is not a TrueType or OpenType font (it starts {tag:02x?}); a font collection or a \
		 WOFF file renamed .ttf doesn't load on every platform",
		path.display()
	);

	Ok(())
}

/// The manifest native hosts install: every declared family in key order,
/// each face's file relative to the bundled assets folder. An app that
/// declares no fonts gets an empty manifest, so hosts never look further.
pub(crate) fn manifest(config: &LeptoskitConfig) -> Result<Vec<u8>> {
	let families = families(config)
		.map(|(name, family, font)| ManifestFamily {
			name,
			family,
			faces: font
				.faces
				.iter()
				.map(|face| ManifestFace {
					file: &face.file,
					weight: face.weight.range(),
					italic: face.style == FontStyleConfig::Italic,
				})
				.collect(),
		})
		.collect();

	Ok(serde_json::to_vec_pretty(&Manifest { families })?)
}

/// Checks the declared faces and writes the manifest into `folder`, the
/// generated folder the native host bundles beside its update configuration.
pub(crate) fn write_manifest(
	root: &Path,
	config: &LeptoskitConfig,
	folder: &Path,
) -> Result<PathBuf> {
	check(root, config)?;
	std::fs::create_dir_all(folder).with_context(|| format!("create {}", folder.display()))?;
	let path = folder.join(MANIFEST);
	std::fs::write(&path, manifest(config)?)
		.with_context(|| format!("write {}", path.display()))?;

	Ok(path)
}

/// Loads the fonts a page has in it before the browser draws any text.
///
/// A browser starts reading a font when it first lays out text in it, and
/// Chromium does so on another thread, so it can draw a frame before letters
/// that came with the page are ready. Reading them as the `<head>` is parsed
/// has them ready by then. They are the faces whose characters start with
/// ASCII's (see [`letters::unicode_range`]).
///
/// Firefox needs its sized fallbacks early too. While the first family in a
/// `font-family` list is on its way, it doesn't start loading the next one,
/// even one that is already on the device: it skips to the system font, at
/// the wrong size. Other browsers load a fallback by themselves.
///
/// A font the device lacks, or that a content policy forbids, is skipped as
/// the stylesheet would skip it.
const LOAD_FONTS: &str = "<script>document.fonts.forEach(f=>{if(/^U\\+20-7E,/i.test(f.unicodeRange)\
                          ||CSS.supports(\"-moz-appearance\",\"none\")&&/ Fallback\"?$/.test(f.\
                          family))f.load().catch(()=>{})})</script>";

/// What web pages need to draw the declared fonts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct WebFonts {
	/// An `@font-face` rule per declared face, per fallback face, and per face
	/// whose letters the page carries, and a `:root` rule naming each family
	/// as its custom property. Files are under `assets/`, relative to the
	/// stylesheet.
	pub(crate) css: String,
	/// The files to preload, relative to the stylesheet as above.
	pub(crate) preload: Vec<String>,
	/// Whether any face has a fallback of its own size, or its letters in the
	/// stylesheet, for [`LOAD_FONTS`] to load.
	ready: bool,
}

impl WebFonts {
	/// A `<link rel="preload">` for each file to preload, under `prefix`. The
	/// browser reuses a preloaded font only when both requests are anonymous,
	/// even on the page's own origin, hence `crossorigin`.
	pub(crate) fn preload_links(&self, prefix: &str) -> String {
		self.preload.iter().fold(String::new(), |mut links, file| {
			let media_type = if file.to_ascii_lowercase().ends_with(".otf") {
				"font/otf"
			} else {
				"font/ttf"
			};

			let _ = write!(
				links,
				"<link rel=\"preload\" href=\"{prefix}{file}\" as=\"font\" \
					 type=\"{media_type}\" crossorigin />"
			);

			links
		})
	}

	/// The script that goes after the stylesheet, or nothing when it has
	/// nothing to load.
	pub(crate) const fn script(&self) -> &'static str {
		if self.ready { LOAD_FONTS } else { "" }
	}
}

/// The web fonts of the app whose files are in the `assets` folder, or `None`
/// when it declares none.
///
/// Each family is named with its fallback after it, so text keeps its place
/// when the family's file arrives. A file whose size can't be read gets no
/// fallback of its own and falls back to the system font.
///
/// The letters of each family's body and bold faces follow, as far as
/// [`LETTERS_LIMIT`] allows. A body face whose letters the page can't carry
/// is preloaded instead.
pub(crate) fn web(assets: &Path, config: &LeptoskitConfig) -> Result<Option<WebFonts>> {
	let mut css = String::new();
	let mut variables = String::new();
	let mut ready = false;

	for (name, family, font) in families(config) {
		let mut fallback_rules = String::new();
		let mut monospace = false;

		for face in &font.faces {
			let weight = face.weight.range();
			let style = css_style(face.style);
			// The configuration accepts only TrueType and OpenType files.
			let format = face
				.format()
				.map(|format| format!(" format(\"{format}\")"))
				.unwrap_or_default();
			let _ = write!(
				css,
				"@font-face{{font-family:\"{family}\";src:url(\"assets/{}\"){format};\
				 font-weight:{};font-style:{style};font-display:swap;}}",
				url_path(&face.file),
				css_weight(weight),
			);

			let path = face_path(assets, &face.file);
			let bytes = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;

			for fallback in metrics::fallbacks(&bytes, weight) {
				monospace |= fallback.monospace;
				fallback_rules.push_str(&fallback.rule(&format!("{family} Fallback"), style));
			}
		}

		let _ = write!(variables, "--{name}:\"{family}\",");

		if !fallback_rules.is_empty() {
			ready = true;
			let _ = write!(variables, "\"{family} Fallback\",");
		}

		variables.push_str(if monospace {
			MONOSPACE_FALLBACK
		} else {
			FALLBACK
		});

		variables.push(';');
		css.push_str(&fallback_rules);
	}

	if variables.is_empty() {
		return Ok(None);
	}

	let (letters, preload) = first_paint(assets, config)?;
	ready |= !letters.is_empty();
	css.push_str(&letters);
	let _ = write!(css, ":root{{{variables}}}");

	Ok(Some(WebFonts {
		css,
		preload,
		ready,
	}))
}

/// The rules with the letters pages carry, and the files they preload.
///
/// Every family's body face comes before any bold face, so a second typeface
/// has its letters before the first one has two weights.
fn first_paint(assets: &Path, config: &LeptoskitConfig) -> Result<(String, Vec<String>)> {
	let mut rules = String::new();
	let mut preload = Vec::new();
	let mut room = LETTERS_LIMIT;

	for weight in [REGULAR, BOLD] {
		for (_, family, font) in families(config).filter(|(.., font)| font.preload != Some(false)) {
			let Some(face) = face_nearest(font, weight) else {
				continue;
			};
			let body = weight == REGULAR;

			// One face draws both, unless the family has a bold one.
			if !body && face_nearest(font, REGULAR) == Some(face) {
				continue;
			}

			let path = face_path(assets, &face.file);
			let bytes = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
			let letters = letters::latin(&bytes).filter(|letters| letters.len() <= room);

			if body && (letters.is_none() || font.preload == Some(true)) {
				let file = format!("assets/{}", url_path(&face.file));

				if !preload.contains(&file) {
					preload.push(file);
				}
			}

			if let Some(letters) = letters {
				room -= letters.len();
				rules.push_str(&letters_rule(family, face, &letters));
			}
		}
	}

	Ok((rules, preload))
}

/// An `@font-face` rule that draws `face`'s Latin letters from the `letters`
/// in it.
///
/// The rule has the weight and style of the face's own rule and comes after
/// it, which makes the two one face: these letters first, and the file for
/// any other character, or when a content policy forbids `data:` fonts. The
/// letters have nothing to wait for on the network, so `font-display` holds
/// text back until they are read, rather than draw it in the fallback.
fn letters_rule(family: &str, face: &FontFaceConfig, letters: &[u8]) -> String {
	format!(
		"@font-face{{font-family:\"{family}\";src:url(data:font/woff2;base64,{}) \
		 format(\"woff2\");font-weight:{};font-style:{};font-display:block;unicode-range:{};}}",
		STANDARD.encode(letters),
		css_weight(face.weight.range()),
		css_style(face.style),
		letters::unicode_range(),
	)
}

/// The face text of `weight` is drawn in: the upright one that has that
/// weight, or the nearest thing the family has.
fn face_nearest(font: &FontConfig, weight: u16) -> Option<&FontFaceConfig> {
	font.faces.iter().min_by_key(|face| {
		let [min, max] = face.weight.range();

		(
			face.style == FontStyleConfig::Italic,
			weight.clamp(min, max).abs_diff(weight),
		)
	})
}

/// `weight` as `font-weight` in an `@font-face` rule.
fn css_weight([min, max]: [u16; 2]) -> String {
	if min == max {
		min.to_string()
	} else {
		format!("{min} {max}")
	}
}

/// `style` as `font-style` in an `@font-face` rule.
fn css_style(style: FontStyleConfig) -> &'static str {
	match style {
		FontStyleConfig::Normal => "normal",
		FontStyleConfig::Italic => "italic",
	}
}

/// Where a declared face's file is.
fn face_path(assets: &Path, file: &str) -> PathBuf {
	file.split('/')
		.fold(assets.to_owned(), |path, segment| path.join(segment))
}

/// `file` as a URL path: the characters that end a path or start an escape
/// are escaped, and so are the ones that would end the CSS string or HTML
/// attribute the path is written in.
fn url_path(file: &str) -> String {
	let mut path = String::with_capacity(file.len());

	for ch in file.chars() {
		match ch {
			'%' => path.push_str("%25"),
			'#' => path.push_str("%23"),
			'?' => path.push_str("%3F"),
			' ' => path.push_str("%20"),
			'"' => path.push_str("%22"),
			'&' => path.push_str("%26"),
			'<' => path.push_str("%3C"),
			'>' => path.push_str("%3E"),
			'\\' => path.push_str("%5C"),
			_ => path.push(ch),
		}
	}

	path
}

/// Checks the declared faces and writes the web stylesheet into `out_dir`,
/// linking it from `index.html` with its preloads; removes a stylesheet an
/// earlier build wrote when the app declares no fonts any more.
pub(crate) fn write_web(
	root: &Path,
	config: &LeptoskitConfig,
	out_dir: &Path,
) -> Result<Option<WebFonts>> {
	check(root, config)?;
	let path = out_dir.join(STYLESHEET);

	let Some(fonts) = web(&root.join(&config.build.inputs.assets), config)? else {
		if path.is_file() {
			std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
		}

		return Ok(None);
	};

	std::fs::write(&path, &fonts.css).with_context(|| format!("write {}", path.display()))?;
	let index = out_dir.join("index.html");

	if index.is_file() {
		let html =
			std::fs::read_to_string(&index).with_context(|| format!("read {}", index.display()))?;
		let linked = link_stylesheet(&html, &fonts);

		if linked != html {
			std::fs::write(&index, linked).with_context(|| format!("write {}", index.display()))?;
		}
	}

	Ok(Some(fonts))
}

/// `html` with the preloads, the font stylesheet, and its script before
/// `</head>`: against the page's `<base>` when it has one, beside the page
/// when it loads its bundle relatively (`./pkg/`), and from the site's root
/// otherwise, as the bundle's preloads are. A page that already links the
/// stylesheet keeps it in the same place, with the preloads brought up to
/// date.
fn link_stylesheet(html: &str, fonts: &WebFonts) -> String {
	let lower = html.to_ascii_lowercase();

	let Some(head_end) = lower.find("</head>") else {
		return html.to_owned();
	};

	let prefix = if lower.contains("<base ") {
		""
	} else if html.contains("./pkg/") {
		"./"
	} else {
		"/"
	};

	let stylesheet = format!("<link rel=\"stylesheet\" href=\"{prefix}{STYLESHEET}\" />");
	let links = format!(
		"{}{stylesheet}{}",
		fonts.preload_links(prefix),
		fonts.script()
	);

	let Some((before, after)) = html.split_once(&stylesheet) else {
		return format!("{}{links}{}", &html[..head_end], &html[head_end..]);
	};

	let after = after.strip_prefix(LOAD_FONTS).unwrap_or(after);

	format!("{}{links}{after}", without_preloads(before))
}

/// `html` without the font preloads it ends with: the ones an earlier build
/// wrote before the stylesheet, which may name fonts the app no longer has.
fn without_preloads(html: &str) -> &str {
	let mut rest = html;

	while let Some(start) = rest.rfind("<link rel=\"preload\"") {
		let link = &rest[start..];

		if !link.ends_with(" crossorigin />")
			|| !link.contains(" as=\"font\" ")
			|| link.matches('<').count() > 1
		{
			break;
		}

		rest = &rest[..start];
	}

	rest
}

#[cfg(test)]
mod tests;
