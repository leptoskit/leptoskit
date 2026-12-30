//! A screen often starts with text in the system font. Pango lists the fonts
//! it knows then, before the app's own are among them. This has a process of
//! its own, since only its first text shows that.
#![cfg(all(target_os = "linux", not(target_env = "ohos")))]

use std::path::Path;

use leptoskit_gtk::GtkTextMeasurer;
use leptoskit_native::FontWeight;
use leptoskit_native::TextMeasurer as _;
use leptoskit_native::TextStyle;
use leptoskit_native::fonts::DeclaredFamily;
use leptoskit_native::fonts::Face;
use leptoskit_native::fonts::FontFace;
use leptoskit_native::fonts::Fonts;
use leptoskit_yoga::AvailableSpace;
use leptoskit_yoga::Size;

const HAND: Face = Face {
	index: 0,
	weight: 400,
};

fn width(face: Option<Face>) -> f32 {
	let style = TextStyle {
		face,
		..TextStyle::new(24.0, FontWeight::Regular)
	};
	let available = Size {
		width: AvailableSpace::MaxContent,
		height: AvailableSpace::MaxContent,
	};

	GtkTextMeasurer::new()
		.measure("Reap the dead market", style, available)
		.width
}

#[test]
fn a_declared_face_is_found_after_text_in_the_system_font() {
	let fonts = Fonts {
		families: vec![DeclaredFamily {
			name: "hand".to_owned(),
			family: "hand".to_owned(),
			faces: vec![FontFace {
				file: "fonts/SkribbleNotoSketch-Latin.ttf".to_owned(),
				weight: [400, 400],
				italic: false,
			}],
		}],
	};
	let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/typefaces/assets");
	leptoskit_native::fonts::install(fonts, assets).expect("one set of fonts");
	// Another thread has a list of its own, which it also reads before.
	let (send, start) = std::sync::mpsc::channel();
	let other = std::thread::spawn(move || {
		let system = width(None);
		start.recv().unwrap();
		(system, width(Some(HAND)))
	});

	let system = width(None);
	let hand = width(Some(HAND));
	assert!((hand - system).abs() > 1.0, "{hand} is the system font's");

	send.send(()).unwrap();
	assert_eq!(other.join().unwrap(), (system, hand), "on another thread");
}
