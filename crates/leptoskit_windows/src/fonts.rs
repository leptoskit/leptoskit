//! The app's declared fonts, added to GDI from the files the host
//! [installed](leptoskit_native::fonts::install).
//!
//! GDI chooses a font by what its file says it is, so a declared face is
//! asked for by the family, weight, and style in its own file. Asking for
//! exactly those also keeps GDI from thickening or slanting it.
//!
//! GDI can't set a variable font's weight axis. One is drawn at the weight
//! its file starts at, whatever weight is asked for.

use std::path::Path;
use std::sync::OnceLock;

use leptoskit_native::fonts::Face;
use skrifa::FontRef;
use skrifa::MetadataProvider as _;
use skrifa::attribute::Style;
use skrifa::string::StringId;
use windows::Win32::Graphics::Gdi::AddFontResourceExW;
use windows::Win32::Graphics::Gdi::FR_PRIVATE;
use windows::Win32::Graphics::Gdi::LF_FACESIZE;
use windows::core::HSTRING;

/// What to ask GDI for to draw one declared file.
#[derive(Debug, PartialEq)]
pub(crate) struct DeclaredFont {
	pub family: HSTRING,
	pub weight: i32,
	pub italic: bool,
}

/// The font that draws `face`, or `None` when its file cannot be loaded.
///
/// The first call adds every declared file to GDI, for this process alone.
pub(crate) fn declared(face: Face) -> Option<&'static DeclaredFont> {
	static FILES: OnceLock<Vec<Option<DeclaredFont>>> = OnceLock::new();

	FILES
		.get_or_init(add_all)
		.get(usize::from(face.index))?
		.as_ref()
}

/// Adds every declared file, in the order of the faces' positions.
fn add_all() -> Vec<Option<DeclaredFont>> {
	let Some(fonts) = leptoskit_native::fonts::installed() else {
		return Vec::new();
	};

	(0..)
		.zip(fonts.faces())
		.map(|(index, face)| {
			let path = leptoskit_native::fonts::path(index)?;

			add(&path)
				.inspect_err(|reason| {
					eprintln!(
						"leptoskit: the font {} can't be loaded from {}, so its text is drawn in \
						 the system font: {reason}",
						face.file,
						path.display()
					);
				})
				.ok()
		})
		.collect()
}

fn add(path: &Path) -> Result<DeclaredFont, String> {
	let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
	let font = describe(&bytes)?;

	// SAFETY: The path is a terminated string that outlives the call.
	let added = unsafe { AddFontResourceExW(&HSTRING::from(path), FR_PRIVATE, None) };

	if added == 0 {
		return Err("Windows refused it".to_owned());
	}

	Ok(font)
}

/// What the font in `bytes` says it is, in the terms GDI finds it by.
fn describe(bytes: &[u8]) -> Result<DeclaredFont, String> {
	let font = FontRef::new(bytes).map_err(|error| error.to_string())?;
	let family = font
		.localized_strings(StringId::FAMILY_NAME)
		.english_or_first()
		.ok_or("it has no family name")?
		.to_string();
	let family = HSTRING::from(family);

	// GDI keeps the name and the zero after it in this many units.
	if family.len() >= LF_FACESIZE as usize {
		return Err(format!(
			"its family name, {family}, has more than the {} characters Windows allows",
			LF_FACESIZE - 1
		));
	}

	let attributes = font.attributes();

	Ok(DeclaredFont {
		family,
		weight: attributes.weight.value().round() as i32,
		italic: attributes.style != Style::Normal,
	})
}
