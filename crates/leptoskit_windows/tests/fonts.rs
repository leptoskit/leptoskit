//! An app's declared fonts measure and draw its text.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "a label's font is read through Win32 calls")]

use std::path::Path;

use leptoskit_native::Element;
use leptoskit_native::FontWeight;
use leptoskit_native::NativeSurface;
use leptoskit_native::TextMeasurer as _;
use leptoskit_native::TextStyle;
use leptoskit_native::components::*;
use leptoskit_native::fonts::DeclaredFamily;
use leptoskit_native::fonts::Face;
use leptoskit_native::fonts::FontFace;
use leptoskit_native::fonts::Fonts;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsTextMeasurer;
use leptoskit_windows::WindowsWindow;
use leptoskit_yoga::AvailableSpace;
use leptoskit_yoga::Size;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::GetDC;
use windows::Win32::Graphics::Gdi::GetTextFaceW;
use windows::Win32::Graphics::Gdi::GetTextMetricsW;
use windows::Win32::Graphics::Gdi::HGDIOBJ;
use windows::Win32::Graphics::Gdi::ReleaseDC;
use windows::Win32::Graphics::Gdi::SelectObject;
use windows::Win32::Graphics::Gdi::TEXTMETRICW;
use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;
use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_GETFONT;

const TEXT: &str = "Reap the dead market";

/// The typefaces example's fonts, a static face and a variable one, and a file
/// that isn't there. Installed once for the process, so every test installs
/// the same ones.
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
	let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/typefaces/assets");

	leptoskit_native::fonts::install(fonts, assets).expect("one set of fonts");
}

fn measured(face: Option<Face>) -> f32 {
	let style = TextStyle {
		face,
		..TextStyle::new(24.0, FontWeight::Regular)
	};
	let available = Size {
		width: AvailableSpace::MaxContent,
		height: AvailableSpace::MaxContent,
	};

	WindowsTextMeasurer::new(96)
		.measure(TEXT, style, available)
		.width
}

/// The family and weight Windows draws the label of `root` with.
fn drawn(root: &Element) -> (String, i32) {
	let window = WindowsWindow::new("Fonts", 480, 240).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(root);
	window
		.mount(surface.backend(), surface.root().unwrap())
		.unwrap();
	window.pump_messages();
	let label = label(window.handle()).expect("a label");
	let mut family = [0; 64];
	let mut metrics = TEXTMETRICW::default();

	// SAFETY: The label belongs to this thread, keeps its font while it is
	// open, and gets its context back as it was.
	let length = unsafe {
		let font = SendMessageW(label, WM_GETFONT, None, None);
		let context = GetDC(Some(label));
		let previous = SelectObject(context, HGDIOBJ(font.0 as *mut _));
		let length = GetTextFaceW(context, Some(&mut family));
		let _ = GetTextMetricsW(context, &raw mut metrics);
		SelectObject(context, previous);
		ReleaseDC(Some(label), context);
		length
	};
	// The length counts the zero at the end.
	let family = String::from_utf16_lossy(&family[..length as usize - 1]);

	(family, metrics.tmWeight)
}

/// The first Win32 label inside `window`.
fn label(window: HWND) -> Option<HWND> {
	let mut last = None;

	loop {
		// SAFETY: Every window here belongs to this thread.
		let child = unsafe { FindWindowExW(Some(window), last, None, None) }.ok()?;
		let mut class = [0; 16];
		// SAFETY: As above, and the call writes no more than the buffer holds.
		let length = unsafe { GetClassNameW(child, &mut class) } as usize;

		if String::from_utf16_lossy(&class[..length]).eq_ignore_ascii_case("static") {
			return Some(child);
		}

		if let Some(found) = label(child) {
			return Some(found);
		}

		last = Some(child);
	}
}

#[test]
fn text_is_measured_in_its_declared_face() {
	install();
	let system = measured(None);

	for index in [0, 1] {
		let width = measured(Some(Face { index, weight: 400 }));
		assert!(
			(width - system).abs() > 1.0,
			"face {index} is {width} wide, and so is the system font"
		);
	}
}

#[test]
fn a_missing_file_leaves_the_system_font() {
	install();
	let missing = Face {
		index: 2,
		weight: 400,
	};

	assert!((measured(Some(missing)) - measured(None)).abs() < f32::EPSILON);
}

#[test]
fn a_label_is_drawn_from_its_declared_file() {
	install();
	let system = drawn(&Text(TEXT).class("text-2xl"));
	assert_eq!(system.0, "Segoe UI");

	// The file calls its weight 480, though the app declares it as 400.
	let hand = drawn(&Text(TEXT).class("text-2xl font-[var(--hand)]"));
	assert_eq!(hand, ("Skribble Noto Sketch".to_owned(), 480));
}

/// A family without a bold file keeps the weight of the one it has.
#[test]
fn bold_text_is_not_thickened() {
	install();
	let regular = drawn(&Text(TEXT).class("text-2xl font-[var(--hand)]"));
	let bold = drawn(&Text(TEXT).class("text-2xl font-bold font-[var(--hand)]"));

	assert_eq!(bold, regular);
}
