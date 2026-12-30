//! Text is measured and drawn in the fonts the app declares.

use gtk::pango;
use gtk::pango::prelude::*;
use leptoskit_native::FontWeight;
use leptoskit_native::TextMeasurer as _;
use leptoskit_native::TextStyle;
use leptoskit_native::fonts::DeclaredFamily;
use leptoskit_native::fonts::Face;
use leptoskit_native::fonts::FontFace;
use leptoskit_native::fonts::Fonts;
use leptoskit_yoga::AvailableSpace;
use leptoskit_yoga::Size;

use super::GtkTextMeasurer;
use super::font_with_italic;

const TEXT: &str = "Reap the dead market";
const HAND: Face = Face {
	index: 0,
	weight: 400,
};
const MISSING: Face = Face {
	index: 2,
	weight: 400,
};

/// The typefaces example's fonts, a static face and a variable one, and a
/// file that isn't there. Installed once for the process, so every test
/// installs the same ones.
fn install() {
	let family = |name: &str, file: &str, weight: [u16; 2]| DeclaredFamily {
		name: name.to_owned(),
		family: name.to_owned(),
		faces: vec![FontFace {
			file: file.to_owned(),
			weight,
			italic: false,
		}],
	};
	let fonts = Fonts {
		families: vec![
			family("hand", "fonts/SkribbleNotoSketch-Latin.ttf", [400, 400]),
			family(
				"gentle",
				"fonts/SkribbleVariableGentle-Latin.ttf",
				[300, 900],
			),
			family("missing", "fonts/Missing.ttf", [400, 400]),
		],
	};
	let assets =
		std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/typefaces/assets");

	leptoskit_native::fonts::install(fonts, assets).expect("one set of fonts");
}

fn gentle(weight: u16) -> Face {
	Face { index: 1, weight }
}

fn style(face: Option<Face>) -> TextStyle {
	TextStyle {
		face,
		..TextStyle::new(24.0, FontWeight::Regular)
	}
}

fn measured(face: Option<Face>) -> f32 {
	GtkTextMeasurer::new()
		.measure(
			TEXT,
			style(face),
			Size {
				width: AvailableSpace::MaxContent,
				height: AvailableSpace::MaxContent,
			},
		)
		.width
}

/// The font Pango draws `face` with.
fn drawn(face: Face) -> pango::FontDescription {
	let context = pangocairo::FontMap::default().create_context();

	context
		.load_font(&font_with_italic(style(Some(face)), false))
		.expect("a font")
		.describe()
}

/// How much ink `face` puts on a page.
fn ink(face: Face) -> u64 {
	use pangocairo::cairo;

	let mut surface = cairo::ImageSurface::create(cairo::Format::A8, 400, 60).unwrap();
	let page = cairo::Context::new(&surface).unwrap();
	let layout = pangocairo::functions::create_layout(&page);
	layout.set_font_description(Some(&font_with_italic(style(Some(face)), false)));
	layout.set_text(TEXT);
	pangocairo::functions::show_layout(&page, &layout);
	drop((layout, page));

	surface
		.data()
		.unwrap()
		.iter()
		.map(|coverage| u64::from(*coverage))
		.sum()
}

#[test]
fn a_declared_face_is_drawn_from_its_file() {
	install();

	assert_eq!(
		drawn(HAND).family().as_deref(),
		Some("Skribble Noto Sketch")
	);
	assert_eq!(
		drawn(gentle(400)).family().as_deref(),
		Some("SkribbleVariableGentle")
	);
}

#[test]
fn text_is_measured_in_its_declared_face() {
	install();
	let system = measured(None);

	assert!((measured(Some(HAND)) - system).abs() > 1.0);
	assert!((measured(Some(gentle(400))) - system).abs() > 1.0);
}

#[test]
fn a_variable_face_draws_each_weight() {
	install();
	let [light, regular, black] = [300, 400, 900].map(|weight| ink(gentle(weight)));

	assert!(light < regular, "light {light}, regular {regular}");
	assert!(regular < black, "regular {regular}, black {black}");
}

#[test]
fn a_missing_file_leaves_the_system_font() {
	install();

	assert_eq!(
		font_with_italic(style(Some(MISSING)), false),
		font_with_italic(style(None), false)
	);
}
