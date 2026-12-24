//! The review page in a browser: the requests, the stream of updates, and
//! the two running apps, each in a frame of its own.
//!
//! The frames are put into slots the page draws ([`slot`]). leptoskit keeps
//! what it drew, so a frame it doesn't know about stays where it is, and the
//! app in it keeps running, while the page around it changes.

use leptoskit_review::Side;

/// The id of the element a version's frame goes in.
#[must_use]
pub const fn slot(side: Side) -> &'static str {
	match side {
		Side::Before => "review-before",
		Side::After => "review-after",
	}
}

/// The part of an address that names the screen.
#[must_use]
pub fn path(route: &str) -> &str {
	let path = route.split(['?', '#']).next().unwrap_or(route);
	let path = path.trim_end_matches('/');

	if path.is_empty() { "/" } else { path }
}

/// Where a version's frame starts: its own port on the page's host, at a
/// screen of the app.
#[must_use]
pub fn address(host: &str, port: u16, route: Option<&str>) -> String {
	let route = route
		.filter(|route| route.starts_with('/') && !route.starts_with("//"))
		.unwrap_or("/");
	format!("http://{host}:{port}{route}")
}

pub use imp::ask;
pub use imp::copy;
pub use imp::settle;
pub use imp::start;

#[cfg(all(target_arch = "wasm32", feature = "web"))]
mod imp {
	use std::cell::Cell;
	use std::cell::RefCell;
	use std::collections::HashMap;

	use leptoskit_devtools_protocol::Platform;
	use leptoskit_review::Action;
	use leptoskit_review::Ask;
	use leptoskit_review::Opening;
	use leptoskit_review::Side;
	use leptoskit_review::Update;
	use wasm_bindgen::JsCast;
	use wasm_bindgen::prelude::Closure;
	use wasm_bindgen_futures::spawn_local;

	use super::super as review;
	use super::super::Phase;
	use super::address;
	use super::path;
	use super::slot;
	use crate::hub;

	/// How long an app gets to open a screen when the review asks it to,
	/// before its frame is sent there instead.
	const PATIENCE_MS: i32 = 1_200;

	/// How long to wait before asking a review that didn't answer again.
	const AGAIN_MS: i32 = 1_500;

	/// What a frame shows.
	struct Frame {
		frame: web_sys::HtmlIFrameElement,
		/// The build it loaded.
		build: Option<u32>,
	}

	thread_local! {
		static STREAM: RefCell<Option<web_sys::EventSource>> = const { RefCell::new(None) };
		static FRAMES: RefCell<HashMap<&'static str, Frame>> = RefCell::new(HashMap::new());
		static SETTLING: Cell<bool> = const { Cell::new(false) };
		static LOADING: Cell<bool> = const { Cell::new(false) };
	}

	/// Asks for the review, and follows it.
	pub fn start() {
		load();
	}

	fn load() {
		if LOADING.replace(true) {
			return;
		}

		spawn_local(async {
			let opening = hub::get::<Opening>("/api/review").await;
			LOADING.set(false);

			match opening {
				Ok(opening) => {
					let after = opening.room.entries().last().map_or(0, |entry| entry.seq);
					review::update(|model| model.open(opening));
					follow(after);
				}
				Err(error) => {
					review::update(|model| {
						model.phase = if model.phase == Phase::Opening
							|| matches!(model.phase, Phase::Refused(_))
						{
							Phase::Refused(error)
						} else {
							Phase::Lost
						};
					});
					later(AGAIN_MS, load);
				}
			}
		});
	}

	/// Applies every update from here on. When the stream ends, the review is
	/// asked for again as a whole, which can't miss anything.
	fn follow(after: u64) {
		let address = format!("/api/review/stream?after={after}");
		let Ok(source) = web_sys::EventSource::new(&address) else {
			review::problem("This browser can't follow the review.");
			return;
		};
		let failed = Closure::<dyn FnMut()>::new(|| {
			STREAM.with_borrow_mut(|stream| {
				if let Some(stream) = stream.take() {
					stream.close();
				}
			});
			review::update(|model| model.phase = Phase::Lost);
			later(AGAIN_MS, load);
		});
		source.set_onerror(Some(failed.as_ref().unchecked_ref()));
		failed.forget();

		let message =
			Closure::<dyn FnMut(web_sys::MessageEvent)>::new(|event: web_sys::MessageEvent| {
				let update = event
					.data()
					.as_string()
					.and_then(|data| serde_json::from_str::<Update>(&data).ok());

				if let Some(update) = update {
					receive(update);
				}
			});
		source.set_onmessage(Some(message.as_ref().unchecked_ref()));
		message.forget();

		STREAM.with_borrow_mut(|stream| {
			if let Some(old) = stream.replace(source) {
				old.close();
			}
		});
	}

	fn receive(update: Update) {
		let moves = matches!(
			&update,
			Update::Entry { entry } if matches!(entry.action, Action::Go { .. })
		);

		if !review::update(|model| model.receive(update)) {
			load();
		} else if moves {
			later(PATIENCE_MS, take_there);
		}
	}

	/// Opens the stop's screen in the frames of apps that can't be asked to:
	/// they report nothing, or don't say which screen they are on.
	fn take_there() {
		review::peek(|model| {
			let Some(route) = model.room.stop().and_then(|stop| stop.route.as_deref()) else {
				return;
			};

			for side in Side::ALL {
				let mut copies = model
					.live
					.devices
					.iter()
					.filter(|device| device.side == side && device.platform == Platform::Web)
					.peekable();
				let listens = copies.peek().is_some()
					&& copies.all(|device| {
						device.navigates || device.route.as_deref().map(path) == Some(path(route))
					});

				if !listens {
					send(model, side, Some(route));
				}
			}
		});
	}

	/// Opens a screen in a version's frame, loading the app again.
	fn send(model: &review::Model, side: Side, route: Option<&str>) {
		let Some(host) = web_sys::window().and_then(|window| window.location().hostname().ok())
		else {
			return;
		};
		let address = address(&host, model.links.ports.of(side), route);
		FRAMES.with_borrow(|frames| {
			if let Some(frame) = frames.get(side.name()) {
				frame.frame.set_src(&address);
			}
		});
	}

	/// Sends something to the review.
	pub fn ask(ask: Ask) {
		spawn_local(async move {
			if let Err(error) = hub::post("/api/review/ask", &ask).await {
				review::problem(format!("That didn't reach the review: {error}"));
			}
		});
	}

	/// Copies text to the clipboard.
	pub fn copy(text: &str) {
		let Some(window) = web_sys::window() else {
			return;
		};
		// Only a page on this computer, or over HTTPS, has a clipboard.
		if !window.is_secure_context() {
			review::problem("This browser only copies on a secure page. Select the link instead.");
			return;
		}
		let written = window.navigator().clipboard().write_text(text);
		spawn_local(async move {
			if wasm_bindgen_futures::JsFuture::from(written).await.is_err() {
				review::problem("The browser didn't copy it. Select the link instead.");
			}
		});
	}

	/// Puts the frames where the page now has room for them, once it drew.
	pub fn settle() {
		if SETTLING.replace(true) {
			return;
		}

		later(0, || {
			SETTLING.set(false);
			frames();
		});
	}

	fn frames() {
		let Some(document) = web_sys::window().and_then(|window| window.document()) else {
			return;
		};

		for side in Side::ALL {
			let Some(slot) = document.get_element_by_id(slot(side)) else {
				continue;
			};
			let frame = FRAMES.with_borrow_mut(|frames| {
				if let Some(frame) = frames.get(side.name()) {
					return Some(frame.frame.clone());
				}

				let frame = make(&document, side)?;
				frames.insert(
					side.name(),
					Frame {
						frame: frame.clone(),
						build: None,
					},
				);
				Some(frame)
			});
			let Some(frame) = frame else { continue };

			// A slot the page drew again is empty. Moving a frame loads it
			// again, so it is only moved when it has to be.
			if frame.parent_element().as_ref() != Some(&slot) {
				let _ = slot.append_child(&frame);
			}

			review::peek(|model| {
				// The app that isn't in sight keeps its place and its size,
				// so the versions can be compared, but takes no focus.
				let sight = if model.shows(side) {
					"visible"
				} else {
					"hidden"
				};
				let _ = frame.style().set_property("visibility", sight);
				let build = model.room.build(side);
				let loaded = FRAMES.with_borrow_mut(|frames| {
					let frame = frames.get_mut(side.name())?;
					(build.runs() && frame.build != Some(build.number))
						.then(|| frame.build.replace(build.number))
				});

				if let Some(earlier) = loaded {
					let stop = || model.room.stop()?.route.as_deref();
					// The page opens at the stop's screen, and a new build
					// opens where the last one was.
					let route = if earlier.is_none() {
						stop()
					} else {
						model.route(side).or_else(stop)
					};
					send(model, side, route);
				}
			});
		}
	}

	fn make(document: &web_sys::Document, side: Side) -> Option<web_sys::HtmlIFrameElement> {
		let frame: web_sys::HtmlIFrameElement =
			document.create_element("iframe").ok()?.dyn_into().ok()?;
		frame.set_title(match side {
			Side::Before => "The app before the change",
			Side::After => "The app after the change",
		});
		let _ = frame.set_attribute(
			"allow",
			"clipboard-read; clipboard-write; fullscreen; geolocation; camera; microphone",
		);
		let style = frame.style();

		for (property, value) in [
			("position", "absolute"),
			("inset", "0"),
			("width", "100%"),
			("height", "100%"),
			("border", "0"),
			("background", "#fff"),
		] {
			let _ = style.set_property(property, value);
		}

		Some(frame)
	}

	/// Runs something after a pause.
	fn later(pause_ms: i32, run: impl FnOnce() + 'static) {
		if let Some(window) = web_sys::window() {
			let run = Closure::once_into_js(run);
			let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
				run.unchecked_ref(),
				pause_ms,
			);
		}
	}
}

#[cfg(not(all(target_arch = "wasm32", feature = "web")))]
mod imp {
	use std::cell::RefCell;

	use leptoskit_review::Ask;

	thread_local! {
		static ASKED: RefCell<Vec<Ask>> = const { RefCell::new(Vec::new()) };
	}

	/// Does nothing outside a browser.
	pub fn start() {}

	/// Keeps what was asked, for tests.
	pub fn ask(ask: Ask) {
		ASKED.with_borrow_mut(|asked| asked.push(ask));
	}

	/// Does nothing outside a browser.
	pub fn copy(_text: &str) {}

	/// Does nothing outside a browser.
	pub fn settle() {}

	/// What the page asked of the review since the last call.
	#[must_use]
	pub fn take_asked() -> Vec<Ask> {
		ASKED.take()
	}
}

#[cfg(not(all(target_arch = "wasm32", feature = "web")))]
pub use imp::take_asked;

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_frame_opens_a_screen_on_its_own_port() {
		assert_eq!(
			address("192.168.1.20", 7351, Some("/settings?tab=1")),
			"http://192.168.1.20:7351/settings?tab=1"
		);
		assert_eq!(address("localhost", 7352, None), "http://localhost:7352/");
		assert_eq!(
			address("localhost", 7352, Some("//elsewhere.example")),
			"http://localhost:7352/"
		);
	}

	#[test]
	fn a_screen_is_its_path() {
		assert_eq!(path("/settings/?tab=1#top"), "/settings");
		assert_eq!(path("/"), "/");
	}
}
