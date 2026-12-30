//! The app's declared fonts, added to Fontconfig from the files the host
//! [installed](leptoskit_native::fonts::install).
//!
//! Pango and GTK's stylesheets both choose a font by what its file says it
//! is, so a declared face is asked for by the family, weight, and style in
//! its own file. Asking for exactly those also keeps Fontconfig from
//! thickening or slanting it.

use std::cell::Cell;
use std::ffi::CStr;
use std::ffi::CString;
use std::ffi::c_char;
use std::ffi::c_int;
use std::ffi::c_uint;
use std::ffi::c_void;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::sync::OnceLock;

use gtk::glib::prelude::*;
use gtk::glib::translate::FromGlib as _;
use gtk::glib::translate::IntoGlib as _;
use gtk::glib::translate::from_glib_full;
use gtk::pango;
use leptoskit_native::fonts::Face;

/// What draws the characters a declared font lacks.
const FALLBACK: &str = "Sans";

/// What to ask Pango for to draw `face`, without a size, or `None` when its
/// file cannot be loaded.
///
/// The first call adds every declared file to Fontconfig, for the process.
/// Pango copies Fontconfig's list for each thread that draws text, the first
/// time it does, so the first call on a thread has it read the list again.
#[allow(unsafe_code)]
pub(crate) fn declared(face: Face) -> Option<pango::FontDescription> {
	static FILES: OnceLock<Vec<Option<pango::FontDescription>>> = OnceLock::new();

	thread_local! {
		static KNOWN: Cell<bool> = const { Cell::new(false) };
	}

	let files = FILES.get_or_init(add_all);

	if !KNOWN.replace(true) {
		read_list_again();
	}

	let mut font = files.get(usize::from(face.index))?.clone()?;
	let declared = leptoskit_native::fonts::installed()?.face(face.index)?;

	// Fontconfig sets the weight axis of a variable font to the weight asked
	// for.
	if declared.is_variable() {
		// SAFETY: Pango's weights are numbers, and it takes any of them.
		font.set_weight(unsafe { pango::Weight::from_glib(i32::from(face.weight)) });
	}

	Some(font)
}

/// The stylesheet's words for the family, weight, width, and style of `font`,
/// so a control draws the font its text was measured in.
pub(crate) fn css(font: &pango::FontDescription) -> String {
	let families = font.family().unwrap_or_default();
	let families: Vec<_> = families
		.split(',')
		.map(|family| format!("{:?}", family.trim()))
		.collect();
	let slant = match font.style() {
		pango::Style::Italic => "italic",
		pango::Style::Oblique => "oblique",
		_ => "normal",
	};
	let width = match font.stretch() {
		pango::Stretch::UltraCondensed => "ultra-condensed",
		pango::Stretch::ExtraCondensed => "extra-condensed",
		pango::Stretch::Condensed => "condensed",
		pango::Stretch::SemiCondensed => "semi-condensed",
		pango::Stretch::SemiExpanded => "semi-expanded",
		pango::Stretch::Expanded => "expanded",
		pango::Stretch::ExtraExpanded => "extra-expanded",
		pango::Stretch::UltraExpanded => "ultra-expanded",
		_ => "normal",
	};

	format!(
		"font-family: {}; font-weight: {}; font-stretch: {width}; font-style: {slant}",
		families.join(", "),
		font.weight().into_glib()
	)
}

/// Has this thread's Pango look at Fontconfig's list again, for text it drew
/// before the declared files were in it.
#[allow(unsafe_code)]
fn read_list_again() {
	let map = pangocairo::FontMap::default();
	let uses_fontconfig = gtk::glib::Type::from_name("PangoFcFontMap")
		.is_some_and(|fontconfig| map.type_().is_a(fontconfig));

	if uses_fontconfig && let Some(changed) = symbol(c"pango_fc_font_map_config_changed") {
		// SAFETY: Pango 1.38 and later export this name with this signature,
		// and the map is of the type it takes.
		unsafe {
			let changed = std::mem::transmute::<*mut c_void, ConfigChanged>(changed);
			changed(map.as_ptr());
		}
	}
}

/// A function of the libraries GTK has loaded.
#[allow(unsafe_code)]
fn symbol(name: &CStr) -> Option<*mut c_void> {
	// SAFETY: The name is a C string, and GTK's libraries stay loaded for as
	// long as the process runs.
	let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
	(!symbol.is_null()).then_some(symbol)
}

/// Adds every declared file, in the order of the faces' positions.
fn add_all() -> Vec<Option<pango::FontDescription>> {
	let Some(fonts) = leptoskit_native::fonts::installed() else {
		return Vec::new();
	};
	let fontconfig = Fontconfig::load();

	(0..)
		.zip(fonts.faces())
		.map(|(index, face)| {
			let path = leptoskit_native::fonts::path(index)?;
			let font = fontconfig
				.as_ref()
				.and_then(|fontconfig| fontconfig.add(&path));

			if font.is_none() {
				eprintln!(
					"leptoskit: the font {} can't be loaded from {}, so its text is drawn in the \
					 system font",
					face.file,
					path.display()
				);
			}

			font
		})
		.collect()
}

/// `FcConfigAppFontAddFile`: the configuration, or null for the current one,
/// and the file's path. Not zero when it was added.
type AddFile = unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int;
/// `FcFreeTypeQuery`: the file's path, the font's position in the file, an
/// unused pointer, and where to write how many fonts the file holds.
type Query = unsafe extern "C" fn(*const c_char, c_uint, *mut c_void, *mut c_int) -> *mut Pattern;
/// `pango_fc_font_description_from_pattern`: the pattern, and whether to
/// take a size from it.
type Describe = unsafe extern "C" fn(*mut Pattern, c_int) -> *mut pango::ffi::PangoFontDescription;
/// `pango_fc_font_map_config_changed`: the font map.
type ConfigChanged = unsafe extern "C" fn(*mut pango::ffi::PangoFontMap);
/// `FcPatternDestroy`.
type Destroy = unsafe extern "C" fn(*mut Pattern);

/// Fontconfig's `FcPattern`: what a font says it is.
type Pattern = c_void;

/// The functions Pango draws GTK's text with, found in the libraries it has
/// loaded. Pango has one of its own only since 1.56.
struct Fontconfig {
	add_file: AddFile,
	query: Query,
	describe: Describe,
	destroy: Destroy,
}

impl Fontconfig {
	/// `None` when GTK draws text with something else.
	#[allow(unsafe_code)]
	fn load() -> Option<Self> {
		// SAFETY: Fontconfig 2 and Pango 1 export these names with these
		// signatures, and nothing else does.
		unsafe {
			Some(Self {
				add_file: std::mem::transmute::<*mut c_void, AddFile>(symbol(
					c"FcConfigAppFontAddFile",
				)?),
				query: std::mem::transmute::<*mut c_void, Query>(symbol(c"FcFreeTypeQuery")?),
				describe: std::mem::transmute::<*mut c_void, Describe>(symbol(
					c"pango_fc_font_description_from_pattern",
				)?),
				destroy: std::mem::transmute::<*mut c_void, Destroy>(symbol(c"FcPatternDestroy")?),
			})
		}
	}

	/// Adds the font at `path` to the ones this process draws with, and says
	/// what to ask Pango for to get it.
	#[allow(unsafe_code)]
	fn add(&self, path: &Path) -> Option<pango::FontDescription> {
		let path = CString::new(path.as_os_str().as_bytes()).ok()?;
		let mut count = 0;

		// SAFETY: The path outlives every call. Fontconfig returns null or a
		// pattern this function owns, and Pango a description it owns, which
		// copies what it needs from the pattern.
		let mut font: pango::FontDescription = unsafe {
			let pattern = (self.query)(path.as_ptr(), 0, std::ptr::null_mut(), &raw mut count);

			if pattern.is_null() {
				return None;
			}

			let font = (self.describe)(pattern, 0);
			(self.destroy)(pattern);

			if (self.add_file)(std::ptr::null_mut(), path.as_ptr()) == 0 {
				return None;
			}

			from_glib_full(font)
		};
		let family = font.family()?;
		font.set_family(&format!("{family},{FALLBACK}"));

		Some(font)
	}
}

#[cfg(test)]
mod tests {
	use gtk::pango;

	/// GTK draws buttons and fields from a stylesheet, so it has to name the
	/// font their text was measured in.
	#[test]
	fn a_stylesheet_names_the_family_weight_width_and_style() {
		let css = |font| super::css(&pango::FontDescription::from_string(font));

		assert_eq!(
			css("Skribble Gentle,Sans Bold Italic"),
			"font-family: \"Skribble Gentle\", \"Sans\"; font-weight: 700; font-stretch: normal; \
			 font-style: italic"
		);
		assert_eq!(
			css("Sans Semi-Condensed"),
			"font-family: \"Sans\"; font-weight: 400; font-stretch: semi-condensed; \
			 font-style: normal"
		);
		assert_eq!(
			css("Sans"),
			"font-family: \"Sans\"; font-weight: 400; font-stretch: normal; font-style: normal"
		);
	}
}
