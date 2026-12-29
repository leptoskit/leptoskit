//! Picking a logo or a profile picture in the browser and making it the
//! small square PNG the control plane keeps ([`leptoskit_cloud::pictures`]).
//!
//! A real file input, pressed for the person by the page's button, so every
//! browser offers its own chooser (the file system access API is missing
//! from Safari and Firefox). The file is drawn on a 256-pixel canvas and
//! read back as a PNG: a logo whole, on clear padding; a person's picture
//! cropped to its middle square. That makes a JPEG, a WebP, an SVG or a
//! large photo into the PNG the server takes, and leaves a photo's
//! metadata behind. Off the browser, nothing happens.

use crate::components::Subject;

/// The largest file read, in bytes: anything bigger is refused before it's
/// decoded.
pub const MAX_SOURCE_BYTES: f64 = 10.0 * 1024.0 * 1024.0;

/// What the chooser accepts.
pub const ACCEPT: &str = "image/png,image/jpeg,image/webp,image/svg+xml";

/// Said when the file isn't a picture the browser can draw.
pub const NOT_A_PICTURE: &str =
	"That file isn't a picture this browser can read. Choose a PNG, JPEG, WebP or SVG file.";

/// Said when the file is over [`MAX_SOURCE_BYTES`].
pub const TOO_BIG: &str = "That file is over 10 MB. Choose a smaller picture.";

/// What came of a file once it was chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
	/// The PNG to send, in base64.
	Png(String),
	/// What's wrong with the file, as a sentence.
	Problem(String),
}

/// The sides tried, largest first, until the PNG fits the server's limit.
pub const SIDES: [u32; 2] = [256, 128];

/// Where a picture `width` by `height` is drawn on a square canvas
/// `side` pixels across: `(source x, y, width, height)` then
/// `(canvas x, y, width, height)`. A logo is drawn whole, centred on clear
/// padding; a person's picture is cropped to its middle square.
#[must_use]
pub fn placement(subject: Subject, width: f64, height: f64, side: f64) -> ([f64; 4], [f64; 4]) {
	// An SVG without a size of its own says nothing: draw it as a square.
	let (width, height) = if width > 0.0 && height > 0.0 {
		(width, height)
	} else {
		(side, side)
	};

	match subject {
		Subject::Logo => {
			let scale = (side / width).min(side / height);
			let (drawn_width, drawn_height) = (width * scale, height * scale);
			(
				[0.0, 0.0, width, height],
				[
					(side - drawn_width) / 2.0,
					(side - drawn_height) / 2.0,
					drawn_width,
					drawn_height,
				],
			)
		}
		Subject::Person => {
			let square = width.min(height);
			(
				[
					(width - square) / 2.0,
					(height - square) / 2.0,
					square,
					square,
				],
				[0.0, 0.0, side, side],
			)
		}
	}
}

/// How many bytes `base64` carries.
#[must_use]
pub fn decoded_len(base64: &str) -> usize {
	let padding = base64
		.bytes()
		.rev()
		.take_while(|byte| *byte == b'=')
		.count();
	(base64.len() / 4 * 3).saturating_sub(padding)
}

/// Opens the browser's file chooser; once a file is chosen, `chosen` runs,
/// then `done` with what came of it.
#[cfg_attr(
	not(all(target_arch = "wasm32", feature = "hydrate")),
	expect(unused_variables, reason = "only a browser has files to choose")
)]
pub fn choose(subject: Subject, chosen: impl Fn() + 'static, done: impl Fn(Picked) + 'static) {
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	browser::choose(subject, chosen, done);
}

#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
mod browser {
	use std::cell::RefCell;
	use std::rc::Rc;

	use wasm_bindgen::JsCast as _;
	use wasm_bindgen::closure::Closure;

	use super::Picked;
	use super::Subject;

	/// The chooser's input: one at a time, put in the page so every browser
	/// opens it.
	const INPUT_ID: &str = "picture-file";

	pub(super) fn choose(
		subject: Subject,
		chosen: impl Fn() + 'static,
		done: impl Fn(Picked) + 'static,
	) {
		let Some(document) = web_sys::window().and_then(|window| window.document()) else {
			return;
		};

		// A chooser left by one closed without a choice.
		if let Some(old) = document.get_element_by_id(INPUT_ID) {
			old.remove();
		}

		let Some(input) = document
			.create_element("input")
			.ok()
			.and_then(|input| input.dyn_into::<web_sys::HtmlInputElement>().ok())
		else {
			return;
		};
		input.set_id(INPUT_ID);
		input.set_type("file");
		input.set_accept(super::ACCEPT);
		let _ = input.set_attribute("hidden", "");
		let _ = input.set_attribute("aria-hidden", "true");
		let _ = input.set_attribute("tabindex", "-1");

		if let Some(body) = document.body() {
			let _ = body.append_child(&input);
		}

		let on_change = {
			let input = input.clone();
			Closure::once_into_js(move || {
				let file = input.files().and_then(|files| files.get(0));
				input.remove();

				if let Some(file) = file {
					chosen();
					read(subject, &file, done);
				}
			})
		};
		input.set_onchange(Some(on_change.unchecked_ref()));
		input.click();
	}

	/// Draws `file` and makes the PNG, then says what came of it.
	fn read(subject: Subject, file: &web_sys::File, done: impl Fn(Picked) + 'static) {
		if file.size() > super::MAX_SOURCE_BYTES {
			done(Picked::Problem(super::TOO_BIG.to_owned()));
			return;
		}

		let (Ok(url), Ok(image)) = (
			web_sys::Url::create_object_url_with_blob(file),
			web_sys::HtmlImageElement::new(),
		) else {
			done(Picked::Problem(super::NOT_A_PICTURE.to_owned()));
			return;
		};

		// Whichever of the two comes first says what happened.
		let done = Rc::new(RefCell::new(Some(done)));
		let on_load = {
			let done = Rc::clone(&done);
			let image = image.clone();
			let url = url.clone();
			Closure::<dyn FnMut()>::new(move || {
				let _ = web_sys::Url::revoke_object_url(&url);
				if let Some(done) = done.borrow_mut().take() {
					done(drawn(subject, &image));
				}
			})
		};
		let on_error = {
			let done = Rc::clone(&done);
			let url = url.clone();
			Closure::<dyn FnMut()>::new(move || {
				let _ = web_sys::Url::revoke_object_url(&url);
				if let Some(done) = done.borrow_mut().take() {
					done(Picked::Problem(super::NOT_A_PICTURE.to_owned()));
				}
			})
		};
		image.set_onload(Some(on_load.as_ref().unchecked_ref()));
		image.set_onerror(Some(on_error.as_ref().unchecked_ref()));
		// Each runs at most once, for the one picture.
		on_load.forget();
		on_error.forget();
		image.set_src(&url);
	}

	/// The PNG of `image`, at the largest of [`super::SIDES`] that fits.
	fn drawn(subject: Subject, image: &web_sys::HtmlImageElement) -> Picked {
		let failed = || Picked::Problem(super::NOT_A_PICTURE.to_owned());

		for side in super::SIDES {
			let Some(png) = png_at(subject, image, side) else {
				return failed();
			};

			if super::decoded_len(&png) <= leptoskit_cloud::pictures::MAX_BYTES {
				return Picked::Png(png);
			}
		}

		Picked::Problem(
			"That picture has too much detail to keep small. Try a simpler one.".to_owned(),
		)
	}

	/// `image` drawn `side` pixels across, as a PNG in base64.
	fn png_at(subject: Subject, image: &web_sys::HtmlImageElement, side: u32) -> Option<String> {
		let document = web_sys::window()?.document()?;
		let canvas = document
			.create_element("canvas")
			.ok()?
			.dyn_into::<web_sys::HtmlCanvasElement>()
			.ok()?;
		canvas.set_width(side);
		canvas.set_height(side);
		let context = canvas
			.get_context("2d")
			.ok()??
			.dyn_into::<web_sys::CanvasRenderingContext2d>()
			.ok()?;
		context.set_image_smoothing_enabled(true);
		let ([sx, sy, sw, sh], [dx, dy, dw, dh]) = super::placement(
			subject,
			f64::from(image.natural_width()),
			f64::from(image.natural_height()),
			f64::from(side),
		);
		context
			.draw_image_with_html_image_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
				image, sx, sy, sw, sh, dx, dy, dw, dh,
			)
			.ok()?;
		let url = canvas.to_data_url_with_type("image/png").ok()?;
		url.strip_prefix("data:image/png;base64,")
			.map(str::to_owned)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_logo_is_drawn_whole_on_clear_padding() {
		assert_eq!(
			placement(Subject::Logo, 400.0, 200.0, 256.0),
			([0.0, 0.0, 400.0, 200.0], [0.0, 64.0, 256.0, 128.0])
		);
		assert_eq!(
			placement(Subject::Logo, 50.0, 100.0, 256.0),
			([0.0, 0.0, 50.0, 100.0], [64.0, 0.0, 128.0, 256.0])
		);
	}

	#[test]
	fn a_persons_picture_is_cropped_to_its_middle() {
		assert_eq!(
			placement(Subject::Person, 400.0, 200.0, 256.0),
			([100.0, 0.0, 200.0, 200.0], [0.0, 0.0, 256.0, 256.0])
		);
		assert_eq!(
			placement(Subject::Person, 300.0, 900.0, 128.0),
			([0.0, 300.0, 300.0, 300.0], [0.0, 0.0, 128.0, 128.0])
		);
	}

	#[test]
	fn an_svg_without_a_size_is_drawn_as_a_square() {
		assert_eq!(
			placement(Subject::Logo, 0.0, 0.0, 256.0),
			([0.0, 0.0, 256.0, 256.0], [0.0, 0.0, 256.0, 256.0])
		);
	}

	#[test]
	fn base64_says_how_much_it_carries() {
		assert_eq!(decoded_len("AAAA"), 3);
		assert_eq!(decoded_len("AAA="), 2);
		assert_eq!(decoded_len("AA=="), 1);
	}
}
