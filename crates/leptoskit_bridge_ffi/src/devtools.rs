//! `DevTools` for apps `leptoskit dev` launched: the hub they report to, and
//! what the hub asks them to show.
//!
//! An app reports only when its host was built with the `devtools` feature,
//! which only `leptoskit dev` turns on, and only in a debug build: like
//! [`crate::development::lk_dev_open`], a release build refuses. The hub's
//! address comes from `LEPTOSKIT_DEVTOOLS` on a desktop and in the iOS
//! Simulator, and from [`lk_devtools_hub`] on Android, which reads it from
//! the Activity's intent. The first app created after that starts the
//! process's one session, and every later app, such as a guest reloaded by
//! `leptoskit dev`, reports through it.
//!
//! The server a development guest came from can name another hub, on itself
//! (see [`leptoskit_codepush::dev::HUB_HEADER`]). That is how the LeptosKit
//! app, which nobody launched with a hub, reports what it shows while it runs
//! somebody else's guest. It is no more trusted than the launch hub: that
//! server's code is what the app runs.
//!
//! Without the feature these functions do nothing, so platform hosts link
//! the same symbols in every build.

use crate::Buffer;

/// A node the hub asked the app to highlight, for the platform to draw over.
///
/// The node may be a layout-only container the platform draws no view for,
/// and may sit in a scrolled scroll view, so the platform places the outline
/// through `anchor`: the nearest view it draws, the node's own or an
/// ancestor's. When `anchor` is `node`, the outline is the anchor's own
/// bounds; otherwise it is `width` by `height` at `anchor_x`, `anchor_y` in
/// the coordinates the anchor lays its children out in (a scroll view's
/// content, which moves as it scrolls).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct DevtoolsFrame {
	/// The node, as render transactions and events name it.
	pub node: usize,
	/// The left edge, in layout units from the root's, ignoring scrolling.
	pub x: f32,
	/// The top edge, in layout units from the root's, ignoring scrolling.
	pub y: f32,
	/// The width, in layout units.
	pub width: f32,
	/// The height, in layout units.
	pub height: f32,
	/// The drawn view to place the outline in.
	pub anchor: usize,
	/// The left edge in the anchor's child coordinates; 0 for the anchor.
	pub anchor_x: f32,
	/// The top edge in the anchor's child coordinates; 0 for the anchor.
	pub anchor_y: f32,
}

/// Points the apps created after this call at the hub `leptoskit dev` runs,
/// reporting as the app `app`. Android calls it with its intent extras before
/// creating the first app; desktops and the iOS Simulator read the
/// environment instead. Returns 0, or -1 when this build has no `DevTools`, is
/// a release build, or `url` is not a loopback hub.
///
/// # Safety
/// `url` and `app` address their declared lengths during this call, and are
/// null only when empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_devtools_hub(
	url: *const u8,
	url_len: usize,
	app: *const u8,
	app_len: usize,
) -> i32 {
	// SAFETY: The caller lends both inputs for this call.
	let (url, app) = unsafe { (text(url, url_len, MAX_NAME), text(app, app_len, MAX_NAME)) };

	match (url, app) {
		(Some(url), Some(app)) if configure(url, app) => 0,
		_ => -1,
	}
}

/// Writes the node the hub asked to highlight, with its frame, and returns
/// 1; returns 0 when nothing is highlighted or the node is not on screen,
/// and -1 for a null `out`. Any thread.
///
/// # Safety
/// `out` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_devtools_highlight(out: *mut DevtoolsFrame) -> i32 {
	if out.is_null() {
		return -1;
	}

	match highlighted() {
		Some(frame) => {
			// SAFETY: The caller lends writable output storage.
			unsafe { out.write(frame) };
			1
		}
		None => 0,
	}
}

/// What else the hub asked the app to draw over itself, as JSON, or nothing.
/// A review outlines what a change did to a screen this way:
///
/// ```json
/// {"outlines": [{"node": 4, "anchor": 4, "left": 0, "top": 0, "width": 80, "height": 20,
///   "label": "New", "tone": "added"}],
///  "panel": {"caption": "Step 2 of 3", "title": "The new button", "text": "It is green now.",
///   "choices": [{"id": "after", "label": "After", "strong": true}],
///   "field": "What should be different?", "buttons": [{"id": "send", "label": "Send"}]}}
/// ```
///
/// `node`, `anchor`, and the frame are as in [`DevtoolsFrame`], with `left`
/// and `top` in the anchor's child coordinates. `tone` is `look`, `added`,
/// `removed`, or `changed`. Only elements on the screen are in the list.
///
/// The panel is a card for whoever holds the phone, and every part of it can
/// be left out. A platform gives what was pressed on it to
/// [`lk_devtools_press`]. The caller releases the buffer. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn lk_devtools_overlay() -> Buffer {
	Buffer::new(overlay().unwrap_or_default().into())
}

/// Whether the hub is waiting for a tap to pick a node (1) or not (0). The
/// next press goes to the hub instead of the app. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn lk_devtools_picking() -> i32 {
	i32::from(picking())
}

/// Whether this process reports to a hub (1) or not (0), so a platform runs
/// its highlight overlay only then. It turns 1 once the first app is created
/// with a hub to report to, and stays. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn lk_devtools_active() -> i32 {
	i32::from(active())
}

/// Picks the node under a tap while the hub waits for one, and returns 1:
/// the tap is the hub's and must not reach the app. Returns 0 when the hub
/// is not picking. `view` is the drawn view the tap landed in and `(x, y)`
/// the point in the coordinates it lays its children out in (a scroll view's
/// content), so the platform can hit-test natively and leave scrolling and
/// layout-only containers to the runtime, which finds the deepest node
/// there. Any thread.
#[unsafe(no_mangle)]
pub extern "C" fn lk_devtools_pick(view: usize, x: f32, y: f32) -> i32 {
	i32::from(x.is_finite() && y.is_finite() && pick(view, x, y))
}

/// Tells the hub that somebody pressed the panel's button with the id
/// `button`, and what the panel's field had in it, if it has one. Returns 1
/// when there is a hub to tell. Any thread.
///
/// # Safety
/// `button` addresses `button_len` readable bytes of UTF-8 for this call, and
/// `written` addresses `written_len`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_devtools_press(
	button: *const u8,
	button_len: usize,
	written: *const u8,
	written_len: usize,
) -> i32 {
	// SAFETY: The caller lends both inputs for this call.
	let pressed =
		unsafe { text(button, button_len, MAX_NAME).zip(text(written, written_len, MAX_WRITTEN)) };
	i32::from(pressed.is_some_and(|(button, written)| press(button, written)))
}

/// The longest address or name a platform gives, in bytes.
const MAX_NAME: usize = 4096;

/// The most somebody can write in a panel at once, in bytes.
const MAX_WRITTEN: usize = 64 * 1024;

/// Borrows UTF-8 input of `most` bytes or fewer.
///
/// # Safety
/// `data` addresses `len` readable bytes, and is null only when `len` is 0.
unsafe fn text<'a>(data: *const u8, len: usize, most: usize) -> Option<&'a str> {
	// SAFETY: The caller lends the bounded input for this call.
	let bytes = unsafe { crate::development::input(data, len, most) }.ok()?;
	std::str::from_utf8(bytes).ok()
}

#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
use agent::active;
#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
use agent::configure;
#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
use agent::highlighted;
#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
use agent::overlay;
#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
use agent::pick;
#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
use agent::picking;
#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
use agent::press;
#[cfg(all(
	feature = "devtools",
	feature = "dev-reload",
	not(target_arch = "wasm32")
))]
pub(crate) use agent::served_by;
#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
pub(crate) use agent::source;

#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
mod agent {
	use std::sync::Mutex;
	use std::sync::OnceLock;
	use std::sync::PoisonError;

	use leptoskit_devtools::Outline;
	use leptoskit_devtools::Reporter;
	use leptoskit_devtools::Source;
	use leptoskit_devtools_protocol::APP_ENV;
	use leptoskit_devtools_protocol::Capability;
	use leptoskit_devtools_protocol::HUB_ENV;
	use leptoskit_devtools_protocol::Hello;
	use leptoskit_devtools_protocol::Panel;
	use leptoskit_devtools_protocol::Platform;
	use leptoskit_devtools_protocol::Tone;
	use serde::Serialize;

	use super::DevtoolsFrame;

	/// What a platform draws over the app, as `lk_devtools_overlay` says.
	#[derive(Serialize)]
	struct Overlay {
		outlines: Vec<Placed>,
		#[serde(skip_serializing_if = "Option::is_none")]
		panel: Option<Panel>,
	}

	/// An outline of an element that is on the screen.
	#[derive(Serialize)]
	struct Placed {
		node: u64,
		anchor: u64,
		left: f32,
		top: f32,
		width: f32,
		height: f32,
		label: String,
		tone: Tone,
	}

	impl Placed {
		fn new(outline: Outline) -> Option<Self> {
			let (node, _) = outline.at.node?;
			let (anchor, frame) = outline.at.anchor?;
			Some(Self {
				node,
				anchor,
				left: frame.x,
				top: frame.y,
				width: frame.width,
				height: frame.height,
				label: outline.label,
				tone: outline.tone,
			})
		}
	}

	/// The hub and app name a platform host passed, which replace the
	/// environment's.
	static CONFIGURED: Mutex<Option<(String, String)>> = Mutex::new(None);

	/// The hub that the server of the newest development guest named.
	#[cfg(feature = "dev-reload")]
	static SERVED: Mutex<Option<String>> = Mutex::new(None);

	/// The hub this process was launched with, and the app's name.
	static LAUNCHED: OnceLock<Option<(String, String)>> = OnceLock::new();

	/// The process's report, which the first app created with a hub to report
	/// to starts.
	static REPORTER: OnceLock<Reporter> = OnceLock::new();

	pub(super) fn configure(url: &str, app: &str) -> bool {
		if !cfg!(debug_assertions) || leptoskit_devtools::loopback_hub(url).is_none() {
			return false;
		}

		*CONFIGURED.lock().unwrap_or_else(PoisonError::into_inner) =
			Some((url.to_owned(), app.to_owned()));
		true
	}

	/// Notes the hub that the server of the guest about to run named.
	#[cfg(feature = "dev-reload")]
	pub(crate) fn served_by(hub: Option<&str>) {
		*SERVED.lock().unwrap_or_else(PoisonError::into_inner) = hub.map(str::to_owned);
	}

	/// The report of the app being created, when there is a hub for it.
	pub(crate) fn source() -> Option<Source> {
		let launched = LAUNCHED.get_or_init(launched).as_ref();
		#[cfg(feature = "dev-reload")]
		let served = SERVED
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.clone();
		#[cfg(not(feature = "dev-reload"))]
		let served = None;
		let hub = served.or_else(|| launched.map(|(hub, _)| hub.clone()))?;

		if REPORTER.get().is_none() {
			let app = launched.map_or("app", |(_, app)| app);
			// Apps are created on one thread, so nobody else starts one.
			let _ = REPORTER.set(start(&hub, app)?);
		}

		running().map(|reporter| reporter.source_to(&hub))
	}

	pub(super) fn highlighted() -> Option<DevtoolsFrame> {
		let highlight = running()?.highlight()?;
		let (node, frame) = highlight.node?;
		let (anchor, within) = highlight.anchor?;
		Some(DevtoolsFrame {
			node: usize::try_from(node).ok()?,
			x: frame.x,
			y: frame.y,
			width: frame.width,
			height: frame.height,
			anchor: usize::try_from(anchor).ok()?,
			anchor_x: within.x,
			anchor_y: within.y,
		})
	}

	pub(super) fn overlay() -> Option<String> {
		let reporter = running()?;
		let overlay = Overlay {
			outlines: reporter
				.outlines()
				.into_iter()
				.filter_map(Placed::new)
				.collect(),
			panel: reporter.panel(),
		};
		(!overlay.outlines.is_empty() || overlay.panel.is_some())
			.then(|| serde_json::to_string(&overlay).ok())
			.flatten()
	}

	pub(super) fn picking() -> bool {
		running().is_some_and(Reporter::picking)
	}

	pub(super) fn active() -> bool {
		running().is_some()
	}

	pub(super) fn pick(view: usize, x: f32, y: f32) -> bool {
		running().is_some_and(|reporter| reporter.tap(view as u64, x, y))
	}

	pub(super) fn press(button: &str, written: &str) -> bool {
		running()
			.inspect(|reporter| reporter.press(button, written))
			.is_some()
	}

	/// The process's report, if one started; never starts one.
	fn running() -> Option<&'static Reporter> {
		REPORTER.get()
	}

	/// The hub `leptoskit dev` launched this process with.
	fn launched() -> Option<(String, String)> {
		let configured = CONFIGURED
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.clone();
		let (url, app) = configured.or_else(|| {
			let url = std::env::var(HUB_ENV).ok()?;
			let app = std::env::var(APP_ENV).unwrap_or_else(|_| "app".to_owned());
			Some((url, app))
		})?;

		if !cfg!(debug_assertions) {
			eprintln!("leptoskit devtools: only debug builds report to a hub; ignoring {HUB_ENV}");

			return None;
		}

		let Some(hub) = leptoskit_devtools::loopback_hub(&url) else {
			eprintln!("leptoskit devtools: {url:?} is not a loopback hub, so nothing is reported");

			return None;
		};
		Some((hub.to_owned(), app))
	}

	fn start(hub: &str, app: &str) -> Option<Reporter> {
		let platform = platform();
		// On a computer the guide is in a window beside the app.
		let panel =
			matches!(platform, Platform::Ios | Platform::Android).then_some(Capability::Panel);
		let hello = Hello::new(
			app,
			platform,
			// The iOS Simulator names the device it simulates.
			std::env::var("SIMULATOR_DEVICE_NAME").ok(),
			[
				Capability::Tree,
				Capability::Commits,
				Capability::Calls,
				Capability::Picking,
				Capability::Annotations,
				Capability::Profiling,
			]
			.into_iter()
			.chain(panel),
		);
		// Each app's guest reports its own values through the `DevTools`
		// plugin, and says what it feeds before the session opens.
		Reporter::with_guests(hub, hello)
			.inspect_err(|error| eprintln!("leptoskit devtools: cannot start reporting: {error}"))
			.ok()
	}

	fn platform() -> Platform {
		if cfg!(target_os = "ios") {
			Platform::Ios
		} else if cfg!(target_os = "android") {
			Platform::Android
		} else if cfg!(target_os = "macos") {
			Platform::Macos
		} else if cfg!(target_os = "windows") {
			Platform::Windows
		} else {
			Platform::Linux
		}
	}
}

#[cfg(not(all(feature = "devtools", not(target_arch = "wasm32"))))]
fn configure(_: &str, _: &str) -> bool {
	false
}

#[cfg(not(all(feature = "devtools", not(target_arch = "wasm32"))))]
fn highlighted() -> Option<DevtoolsFrame> {
	None
}

#[cfg(not(all(feature = "devtools", not(target_arch = "wasm32"))))]
fn overlay() -> Option<String> {
	None
}

#[cfg(not(all(feature = "devtools", not(target_arch = "wasm32"))))]
fn picking() -> bool {
	false
}

#[cfg(not(all(feature = "devtools", not(target_arch = "wasm32"))))]
fn active() -> bool {
	false
}

#[cfg(not(all(feature = "devtools", not(target_arch = "wasm32"))))]
fn pick(_: usize, _: f32, _: f32) -> bool {
	false
}

#[cfg(all(
	feature = "dev-reload",
	not(all(feature = "devtools", not(target_arch = "wasm32")))
))]
pub(crate) fn served_by(_: Option<&str>) {}

#[cfg(not(all(feature = "devtools", not(target_arch = "wasm32"))))]
fn press(_: &str, _: &str) -> bool {
	false
}
