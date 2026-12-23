//! What `[theme]` adds to the `<head>` of every web page.
//!
//! A page has to know the app's colours, lengths, and fonts before its first
//! paint. A web build links them into `index.html`, which only client-rendered
//! apps serve. A server-rendered app writes its own documents, so the build
//! also writes [`HEAD`], the same declarations as an HTML fragment, which
//! `leptoskit_web` puts in the `<head>` of every document it renders. They are
//! inline there: the page needs no more requests, and no more routes, before
//! it can paint.

use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use leptoskit_config::LeptoskitConfig;

/// The fragment server-rendered documents include, beside `index.html`.
/// `leptoskit_web::ShellOptions::from_env` looks for it by this name.
pub(crate) const HEAD: &str = "leptoskit-head.html";

/// Writes the theme and font stylesheets of the app at `root` into `out_dir`,
/// links them from `index.html`, and writes the fragment server-rendered
/// documents include. Removes the files of an earlier build that declared a
/// theme when this one doesn't.
pub(crate) fn write(root: &Path, config: &LeptoskitConfig, out_dir: &Path) -> Result<()> {
	crate::theme::write_web(config, out_dir)?;
	let fonts = crate::fonts::write_web(root, config, out_dir)?;
	let path = out_dir.join(HEAD);
	let head = fragment(crate::theme::stylesheet(config), fonts.as_ref());

	if head.is_empty() {
		if path.is_file() {
			std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
		}

		return Ok(());
	}

	std::fs::write(&path, head).with_context(|| format!("write {}", path.display()))
}

/// The fragment: a preload for each font the page's body text needs, one
/// `<style>` with every declaration, and the script the fonts need. A document at any path can include
/// it, so files are named from the site's root. Empty when the app declares
/// neither.
fn fragment(theme: Option<String>, fonts: Option<&crate::fonts::WebFonts>) -> String {
	let mut css = theme.unwrap_or_default();
	let mut head = String::new();

	if let Some(fonts) = fonts {
		head = fonts.preload_links("/");
		css.push_str(&fonts.css.replace("url(\"assets/", "url(\"/assets/"));
	}

	if !css.is_empty() {
		head.push_str("<style>");
		head.push_str(&css);
		head.push_str("</style>");
	}

	head.push_str(fonts.map_or("", crate::fonts::WebFonts::script));

	head
}

#[cfg(test)]
mod tests {
	use super::*;

	const DECLARED: &str = r##"
[app]
name = "head_fixture"

[theme.colors]
brand = "#e4572e"

[theme.fonts.hand]
faces = [{ file = "fonts/Hand.ttf" }]
"##;

	fn config(toml: &str) -> LeptoskitConfig {
		LeptoskitConfig::from_toml(toml, Path::new("fixture")).expect("a valid configuration")
	}

	#[test]
	fn server_rendered_documents_get_the_theme_and_the_fonts() {
		let root = tempfile::tempdir().expect("a temporary folder");
		let fonts = root.path().join("assets/fonts");
		std::fs::create_dir_all(&fonts).expect("the fonts folder");
		std::fs::write(fonts.join("Hand.ttf"), b"\0\x01\0\0 a font").expect("a font");
		let out = root.path().join("dist");
		std::fs::create_dir_all(&out).expect("the output folder");

		write(root.path(), &config(DECLARED), &out).expect("the fragment");
		assert_eq!(
			std::fs::read_to_string(out.join(HEAD)).expect("the fragment"),
			concat!(
				r#"<link rel="preload" href="/assets/fonts/Hand.ttf" as="font" type="font/ttf" crossorigin />"#,
				r"<style>:root{--brand:#e4572e;}",
				r#"@font-face{font-family:"hand";src:url("/assets/fonts/Hand.ttf") format("truetype");font-weight:400;font-style:normal;font-display:swap;}"#,
				r#":root{--hand:"hand",ui-sans-serif,system-ui,sans-serif;}</style>"#,
			)
		);

		// An app that drops its theme leaves nothing behind.
		write(root.path(), &config("[app]\nname = \"plain\"\n"), &out).expect("no fragment");
		assert!(!out.join(HEAD).exists());
	}
}
