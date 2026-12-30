//! A label without a background shows what is drawn behind it.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "pixels are read through Win32 calls")]

use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::time::Duration;

use leptoskit_native::Color;
use leptoskit_native::Element;
use leptoskit_native::NativeSurface;
use leptoskit_native::PathData;
use leptoskit_native::VectorPath;
use leptoskit_native::VectorScaling;
use leptoskit_native::ViewBox;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::Graphics::Gdi::CLR_INVALID;
use windows::Win32::Graphics::Gdi::DCX_CACHE;
use windows::Win32::Graphics::Gdi::GetDCEx;
use windows::Win32::Graphics::Gdi::GetPixel;
use windows::Win32::Graphics::Gdi::ReleaseDC;
use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;
use windows::Win32::UI::WindowsAndMessaging::GWL_STYLE;
use windows::Win32::UI::WindowsAndMessaging::GetWindowLongW;
use windows::Win32::UI::WindowsAndMessaging::SB_PAGEDOWN;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_VSCROLL;
use windows::Win32::UI::WindowsAndMessaging::WS_VSCROLL;

/// Red, green, and blue.
type Rgb = [u8; 3];

const RED: Rgb = [255, 0, 0];
const BLUE: Rgb = [0, 0, 255];

/// Held by the test whose window is on screen: a window that another one
/// covers has no pixels to read there.
static SCREEN: Mutex<()> = Mutex::new(());

struct Shown {
	window: WindowsWindow,
	surface: NativeSurface<WindowsBackend>,
	/// Let go of last, when the window is gone.
	_screen: MutexGuard<'static, ()>,
}

fn show(root: &Element) -> Shown {
	// A test that failed has closed its window all the same.
	let screen = SCREEN.lock().unwrap_or_else(PoisonError::into_inner);
	let window = WindowsWindow::new("Labels", 480, 480).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(root);
	window
		.mount(surface.backend(), surface.root().unwrap())
		.unwrap();
	window.show();
	window.pump_messages();
	Shown {
		window,
		surface,
		_screen: screen,
	}
}

impl Shown {
	fn update(&mut self, root: &Element) {
		self.surface.set_root(root);
		self.window.pump_messages();
	}

	/// The pixels on screen from (`left`, `top`) to (`right`, `bottom`), in
	/// layout units.
	fn pixels(&self, [left, top, right, bottom]: [i32; 4]) -> Vec<Rgb> {
		let scale = self.window.dpi() as f32 / 96.0;
		let device = |length: i32| (length as f32 * scale) as i32;
		// SAFETY: The window belongs to this thread, and gets its context back.
		unsafe {
			let context = GetDCEx(Some(self.window.handle()), None, DCX_CACHE);
			let pixels = (device(top)..device(bottom))
				.flat_map(|y| (device(left)..device(right)).map(move |x| (x, y)))
				.map(|(x, y)| {
					let color = GetPixel(context, x, y);
					assert_ne!(color.0, CLR_INVALID, "({x}, {y}) is not on screen");
					let [red, green, blue, _] = color.0.to_le_bytes();
					[red, green, blue]
				})
				.collect();
			ReleaseDC(Some(self.window.handle()), context);
			pixels
		}
	}

	/// Asserts that black text is drawn on `behind`, and that nothing else is
	/// in the rectangle.
	fn assert_black_on(&self, behind: Rgb, place: [i32; 4], case: &str) {
		let pixels = self.pixels(place);
		// Black text on a pure color only takes from the channels it has.
		let stray = pixels
			.iter()
			.find(|pixel| (0..3).any(|channel| pixel[channel] > behind[channel]));
		assert_eq!(stray, None, "{case}: a color that is not behind the text");
		assert_eq!(pixels[0], behind, "{case}: the corner of the label");
		assert!(
			pixels
				.iter()
				.any(|pixel| pixel.iter().all(|channel| *channel < 90)),
			"{case}: the text is drawn"
		);
	}
}

/// A drawing that fills all of the element around it.
fn filled([red, green, blue]: Rgb) -> Element {
	Vector(ViewBox::UNIT)
		.scaling(VectorScaling::Stretch)
		.path(
			VectorPath::new(PathData::parse("M0 0H1V1H0Z").unwrap())
				.fill(Color::rgba(red, green, blue, 255)),
		)
		.class("absolute inset-0")
}

fn label(words: &str) -> Element {
	Text(words).class("absolute left-4 top-4 w-32 h-12 p-2 text-lg text-black")
}

/// Where [`label`] is, in layout units, inside its edges.
const LABEL: [i32; 4] = [17, 17, 143, 63];

fn card(drawing: Element, label: Element) -> Element {
	View().class("w-full h-full bg-[#fff7e6]").child(
		View()
			.class("relative w-60 h-24")
			.child(drawing)
			.child(label),
	)
}

#[test]
fn a_label_shows_the_drawing_behind_it() {
	let mut shown = show(&card(filled(RED), label("Save")));
	shown.assert_black_on(RED, LABEL, "at first");

	shown.update(&card(filled(RED), label("Saved it")));
	shown.assert_black_on(RED, LABEL, "with a new text");

	shown.update(&card(filled(BLUE), label("Saved it")));
	shown.assert_black_on(BLUE, LABEL, "on a new drawing");

	shown.update(&card(filled(BLUE), label("")));
	assert!(
		shown.pixels(LABEL).iter().all(|pixel| *pixel == BLUE),
		"nothing is left of a text that is gone"
	);
}

#[test]
fn a_button_drawn_as_a_vector_shows_through_its_label() {
	let button = |disabled: bool| {
		View().class("w-full h-full bg-[#fff7e6]").child(
			Pressable("Save")
				.class("relative w-60 h-24")
				.enabled(!disabled)
				.on_press(|| {})
				.child(filled(RED))
				.child(label("Save")),
		)
	};
	let mut shown = show(&button(false));
	shown.assert_black_on(RED, LABEL, "enabled");

	// Windows draws the text of a disabled label in gray.
	shown.update(&button(true));
	let pixels = shown.pixels(LABEL);
	assert_eq!(pixels[0], RED, "the corner of a disabled label");
	assert!(
		!pixels.contains(&[0xff, 0xf7, 0xe6]),
		"a disabled label has no page color"
	);
}

#[test]
fn a_label_shows_all_that_is_behind_it() {
	// The left half is a view, and the right one a drawing in a view.
	let shown = show(
		&View()
			.class("w-full h-full bg-white")
			.child(View().class("absolute left-0 top-0 w-20 h-24 bg-[#ff0000]"))
			.child(
				View()
					.class("absolute left-20 top-0 w-40 h-24")
					.child(filled(BLUE)),
			)
			.child(label("")),
	);
	let row = shown.pixels([18, 40, 142, 41]);
	assert_eq!(row.first(), Some(&RED));
	assert_eq!(row.last(), Some(&BLUE));
	assert!(!row.contains(&[255; 3]), "no page shows: {row:?}");
}

#[test]
fn a_label_shows_a_faded_drawing_behind_it() {
	let shown = show(&card(filled(RED).opacity(0.5), label("")));
	// Half of the red, and half of the page. Windows blends the drawing itself
	// on screen only, so there is no pixel of it to compare with.
	let faded = [255, 123, 115];

	for pixel in shown.pixels(LABEL) {
		assert!(
			(0..3).all(|channel| pixel[channel].abs_diff(faded[channel]) <= 2),
			"{pixel:?} is not {faded:?}"
		);
	}
}

#[test]
fn a_label_shows_the_picture_behind_it() {
	let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("behind-a-label.png");
	image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255]))
		.save(&file)
		.unwrap();
	let source = file.to_str().unwrap();
	// One that has no room yet isn't painted, here or there.
	let empty = Image(source).class("absolute left-8 top-8 w-0 h-0");
	let picture = Image(source).class("absolute inset-0");
	let shown = show(&card(
		View().class("absolute inset-0").child(picture).child(empty),
		label("Save"),
	));

	shown.assert_black_on(BLUE, LABEL, "over a picture");
}

#[test]
fn a_label_over_a_spinner_turns_with_it() {
	// Its dots go around in a ring of 65, partly under the label.
	let spinner = ActivityIndicator(true).class("absolute left-0 top-0 w-60 h-24");
	let shown = show(&card(spinner, label("")));
	let first = shown.pixels(LABEL);

	assert!(first.iter().any(|pixel| *pixel != first[0]), "it shows");
	assert!(
		(0..100).any(|_| {
			std::thread::sleep(Duration::from_millis(20));
			shown.window.pump_messages();
			shown.pixels(LABEL) != first
		}),
		"the piece behind the label moves too"
	);
}

/// Only what shows of a long label is painted, and it has to be the right part.
#[test]
fn a_long_label_in_a_page_shows_what_is_behind_each_part() {
	let shown = show(
		&View().class("w-full h-full bg-white").child(
			ScrollView().class("absolute left-0 top-0 w-60 h-24").child(
				View()
					.class("relative w-40 h-[288px]")
					.child(View().class("absolute left-0 top-0 w-40 h-36 bg-[#ff0000]"))
					.child(View().class("absolute left-0 top-36 w-40 h-36 bg-[#0000ff]"))
					.child(Text("").class("absolute left-4 top-0 w-32 h-[288px]")),
			),
		),
	);
	let is = |color: Rgb, place, case: &str| {
		let stray = shown
			.pixels(place)
			.into_iter()
			.find(|pixel| *pixel != color);
		assert_eq!(stray, None, "{case}");
	};
	is(RED, [18, 2, 140, 94], "before it scrolls");

	scroll_down(&shown);
	is(RED, [18, 2, 140, 46], "above the edge between the colors");
	is(BLUE, [18, 50, 140, 94], "below it");
}

/// Scrolls the only page in the window by what shows of it.
fn scroll_down(shown: &Shown) {
	let page = page(shown.window.handle()).expect("the page has a scroll bar");
	// SAFETY: The page belongs to this thread.
	unsafe {
		SendMessageW(
			page,
			WM_VSCROLL,
			Some(WPARAM(SB_PAGEDOWN.0 as usize)),
			Some(LPARAM(0)),
		);
	}
	shown.window.pump_messages();
}

#[test]
fn a_label_over_a_page_follows_its_scrolling() {
	let shown = show(
		&View()
			.class("w-full h-full bg-white")
			.child(
				ScrollView().class("absolute left-0 top-0 w-60 h-24").child(
					View()
						.class("w-40")
						.child(View().class("relative h-24").child(filled(RED)))
						.child(View().class("relative h-24").child(filled(BLUE))),
				),
			)
			.child(label("Title")),
	);
	shown.assert_black_on(RED, LABEL, "before it scrolls");

	scroll_down(&shown);
	shown.assert_black_on(BLUE, LABEL, "after it scrolled");
}

/// The window with a vertical scroll bar inside another.
fn page(window: HWND) -> Option<HWND> {
	let mut last = None;

	loop {
		// SAFETY: Every window here belongs to this thread.
		let child = unsafe { FindWindowExW(Some(window), last, None, None) }.ok()?;
		// SAFETY: As above.
		let style = unsafe { GetWindowLongW(child, GWL_STYLE) } as u32;

		if style & WS_VSCROLL.0 != 0 {
			return Some(child);
		}

		if let Some(found) = page(child) {
			return Some(found);
		}

		last = Some(child);
	}
}
