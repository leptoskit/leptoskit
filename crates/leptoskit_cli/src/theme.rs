//! The design tokens an app declares under `[theme]`.
//!
//! Web and browser extension builds write `leptoskit-theme.css`, a `:root`
//! stylesheet defining every custom property from `[theme.colors]` and
//! `[theme.lengths]`, and link it automatically into `index.html` and every
//! generated extension page so `var(--name)` works with zero duplicated Rust
//! constants.
//!
//! Native builds write `theme.json` beside `fonts.json` and `codepush.json`;
//! iOS, Android, and macOS hosts install it process-wide via
//! `lk_theme_install` before the first guest render.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::ThemeConfig;
use serde::Serialize;

/// The manifest native hosts read beside `fonts.json`.
pub(crate) const MANIFEST: &str = "theme.json";

/// The stylesheet web and browser extension builds write beside `index.html`.
pub(crate) const STYLESHEET: &str = "leptoskit-theme.css";

#[derive(Serialize)]
struct Manifest<'a> {
	colors: BTreeMap<String, &'a str>,
	lengths: BTreeMap<String, &'a str>,
	allow_classes: &'a [String],
	allow_unknown_classes: bool,
}

/// The JSON manifest native hosts install via `lk_theme_install`. An app with
/// no `[theme]` table gets an empty manifest so bundle references always
/// resolve.
pub(crate) fn manifest(config: &LeptoskitConfig) -> Result<Vec<u8>> {
	let Some(theme) = config.theme.as_ref() else {
		return Ok(serde_json::to_vec_pretty(&Manifest {
			colors: BTreeMap::new(),
			lengths: BTreeMap::new(),
			allow_classes: &[],
			allow_unknown_classes: false,
		})?);
	};

	let colors = theme
		.colors
		.iter()
		.map(|(key, value)| (ThemeConfig::property_name(key).to_owned(), value.trim()))
		.collect();
	let lengths = theme
		.lengths
		.iter()
		.map(|(key, value)| (ThemeConfig::property_name(key).to_owned(), value.trim()))
		.collect();

	Ok(serde_json::to_vec_pretty(&Manifest {
		colors,
		lengths,
		allow_classes: &theme.allow_classes,
		allow_unknown_classes: theme.allow_unknown_classes,
	})?)
}

/// Writes `theme.json` into `folder`, beside `fonts.json`.
pub(crate) fn write_manifest(config: &LeptoskitConfig, folder: &Path) -> Result<PathBuf> {
	std::fs::create_dir_all(folder).with_context(|| format!("create {}", folder.display()))?;
	let path = folder.join(MANIFEST);
	std::fs::write(&path, manifest(config)?)
		.with_context(|| format!("write {}", path.display()))?;
	Ok(path)
}

/// The `:root` CSS stylesheet for `[theme.colors]` and `[theme.lengths]`, or
/// `None` when neither declares any token.
pub(crate) fn stylesheet(config: &LeptoskitConfig) -> Option<String> {
	let theme = config.theme.as_ref()?;
	if theme.colors.is_empty() && theme.lengths.is_empty() {
		return None;
	}

	let mut properties = BTreeMap::new();
	for (key, value) in &theme.colors {
		properties.insert(ThemeConfig::property_name(key), value.trim());
	}
	for (key, value) in &theme.lengths {
		properties.insert(ThemeConfig::property_name(key), value.trim());
	}

	let mut css = String::from(":root {\n");
	for (name, value) in properties {
		let _ = writeln!(css, "\t--{name}: {value};");
	}
	css.push_str("}\n");
	Some(css)
}

/// Writes `leptoskit-theme.css` into `out_dir` and links it from `index.html`;
/// removes a stale stylesheet when the app declares no color or length tokens.
pub(crate) fn write_web(config: &LeptoskitConfig, out_dir: &Path) -> Result<()> {
	let path = out_dir.join(STYLESHEET);

	let Some(css) = stylesheet(config) else {
		if path.is_file() {
			std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
		}
		return Ok(());
	};

	std::fs::write(&path, css).with_context(|| format!("write {}", path.display()))?;
	let index = out_dir.join("index.html");

	if index.is_file() {
		let html =
			std::fs::read_to_string(&index).with_context(|| format!("read {}", index.display()))?;
		let linked = link_stylesheet(&html);

		if linked != html {
			std::fs::write(&index, linked).with_context(|| format!("write {}", index.display()))?;
		}
	}

	Ok(())
}

/// `html` with `leptoskit-theme.css` linked before `</head>`. Idempotent.
fn link_stylesheet(html: &str) -> String {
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
	let link = format!("<link rel=\"stylesheet\" href=\"{prefix}{STYLESHEET}\" />");

	if html.contains(&link) {
		return html.to_owned();
	}

	format!("{}{link}{}", &html[..head_end], &html[head_end..])
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use leptoskit_config::LeptoskitConfig;
	use leptoskit_native::Color;
	use leptoskit_native::Theme;
	use leptoskit_native::ThemeLength;

	use super::STYLESHEET;
	use super::link_stylesheet;
	use super::manifest;
	use super::stylesheet;
	use super::write_manifest;
	use super::write_web;

	fn config(toml: &str) -> LeptoskitConfig {
		LeptoskitConfig::from_toml(toml, Path::new("fixture")).expect("valid config")
	}

	#[test]
	fn native_theme_manifest_round_trips_into_global_theme() {
		let cfg = config(
			r##"
[app]
name = "theme_fixture"

[theme]
allow_classes = ["mc-*"]

[theme.colors]
mc-page = "#E8EEF4"
--mc-glow = "rgba(13, 148, 136, 0.35)"

[theme.lengths]
mc-radius-panel = "16px"
mc-gap-action = "1rem"
"##,
		);
		let temp = tempfile::tempdir().unwrap();
		let path = write_manifest(&cfg, temp.path()).unwrap();
		let bytes = std::fs::read(path).unwrap();
		Theme::install_global_json(&bytes).expect("install theme.json");

		assert_eq!(
			Theme::color("mc-page"),
			Some(Color::rgba(0xe8, 0xee, 0xf4, 255))
		);
		assert_eq!(
			Theme::color("--mc-glow"),
			Some(Color::rgba(13, 148, 136, 89))
		);
		assert_eq!(
			Theme::length("mc-radius-panel"),
			Some(ThemeLength::Px(16.0))
		);
		assert_eq!(Theme::length("mc-gap-action"), Some(ThemeLength::Rem(1.0)));
		assert!(Theme::is_allowed_class("mc-panel"));

		Theme::clear_global();
	}

	#[test]
	fn web_theme_stylesheet_writes_links_and_cleans_stale_file() {
		let cfg = config(
			r##"
[app]
name = "theme_web"

[theme.colors]
mc-page = "#E8EEF4"
--mc-glow = "rgba(13, 148, 136, 0.35)"

[theme.lengths]
mc-gap = "1rem"
"##,
		);
		let css = stylesheet(&cfg).expect("stylesheet");
		assert!(css.contains("--mc-page: #E8EEF4;"), "{css}");
		assert!(
			css.contains("--mc-glow: rgba(13, 148, 136, 0.35);"),
			"{css}"
		);
		assert!(css.contains("--mc-gap: 1rem;"), "{css}");

		let out = tempfile::tempdir().unwrap();
		std::fs::write(
			out.path().join("index.html"),
			"<html><head><script src=\"./pkg/app.js\"></script></head></html>",
		)
		.unwrap();
		write_web(&cfg, out.path()).unwrap();
		assert!(out.path().join(STYLESHEET).is_file());
		let html = std::fs::read_to_string(out.path().join("index.html")).unwrap();
		assert!(
			html.contains("<link rel=\"stylesheet\" href=\"./leptoskit-theme.css\" />"),
			"{html}"
		);
		// Idempotent on second write.
		assert_eq!(link_stylesheet(&html), html);

		// Clearing `[theme]` removes stale `leptoskit-theme.css`.
		let plain = config("[app]\nname = \"plain\"\n");
		assert_eq!(stylesheet(&plain), None);
		assert!(manifest(&plain).is_ok());
		write_web(&plain, out.path()).unwrap();
		assert!(!out.path().join(STYLESHEET).exists());
	}
}
