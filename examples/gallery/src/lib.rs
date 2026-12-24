//! A gallery of screens built from leptoskit primitives and Tailwind classes.
//!
//! The screens are platform-independent: they lay out under the headless
//! backend in tests, with native widgets on macOS, iOS, Android, Windows, and
//! Linux, and in the browser through the optional `gallery-web` binary. Every
//! host renders the same screen functions.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::PoisonError;
use std::sync::RwLock;
use std::sync::atomic::AtomicI32;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit_native::Element;

pub mod assets;
#[cfg(not(target_arch = "wasm32"))]
pub mod native;
pub mod screens;
pub mod ui;

/// The terminal host: shared screens in an interactive cell grid. The loop
/// needs a real terminal, so it stays off the wasm builds.
#[cfg(not(target_arch = "wasm32"))]
pub mod tui;

/// The desktop host: AppKit on macOS, GTK 4 on Linux, and Win32 on Windows.
#[cfg(target_os = "macos")]
#[path = "desktop/appkit.rs"]
pub mod desktop;
/// The desktop host: AppKit on macOS, GTK 4 on Linux, and Win32 on Windows.
#[cfg(target_os = "linux")]
#[path = "desktop/gtk.rs"]
pub mod desktop;
/// The desktop host: AppKit on macOS, GTK 4 on Linux, and Win32 on Windows.
#[cfg(target_os = "windows")]
#[path = "desktop/windows.rs"]
pub mod desktop;

#[cfg(target_os = "android")]
mod android;

pub use assets::Assets;

/// The viewport of a phone screen, in points.
pub const PHONE: (f32, f32) = (390.0, 844.0);

/// The viewport of a desktop screen, in points.
pub const DESKTOP: (f32, f32) = (1200.0, 800.0);

/// The state screens render from, shared with their event handlers.
#[derive(Clone)]
pub struct ScreenState {
	/// The counter screen's count.
	pub count: Arc<AtomicI32>,
	/// The names of the switches that are on.
	pub switches: Arc<RwLock<BTreeSet<&'static str>>>,
	/// The images screens show.
	pub assets: Assets,
	volume: Arc<RwLock<f64>>,
	density: Arc<AtomicI32>,
	range: Arc<AtomicUsize>,
	password: Arc<RwLock<String>>,
	drafts: Arc<RwLock<BTreeMap<&'static str, String>>>,
	submissions: Arc<AtomicUsize>,
	page: Arc<AtomicUsize>,
	accordion: Arc<RwLock<Option<usize>>>,
	on_change: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for ScreenState {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("ScreenState")
			.field("count", &self.count)
			.field("switches", &self.switches)
			.field("assets", &self.assets)
			.finish_non_exhaustive()
	}
}

impl ScreenState {
	/// The count the counter screen starts at.
	pub const INITIAL_COUNT: i32 = 12;
	/// The dashboard's range the revenue chart starts on: the last of
	/// `7 days`, `30 days`, and `12 months`.
	pub const INITIAL_RANGE: usize = 2;

	/// Fresh state over a set of assets.
	pub fn new(assets: Assets) -> Self {
		Self {
			count: Arc::new(AtomicI32::new(Self::INITIAL_COUNT)),
			switches: Arc::new(RwLock::new(BTreeSet::from([
				"Haptics",
				"Wi-Fi",
				"Bluetooth",
				"repo_core",
			]))),
			assets,
			volume: Arc::new(RwLock::new(64.0)),
			density: Arc::new(AtomicI32::new(0)),
			range: Arc::new(AtomicUsize::new(Self::INITIAL_RANGE)),
			password: Arc::new(RwLock::new(String::new())),
			drafts: Arc::new(RwLock::new(BTreeMap::new())),
			submissions: Arc::new(AtomicUsize::new(0)),
			page: Arc::new(AtomicUsize::new(1)),
			accordion: Arc::new(RwLock::new(Some(0))),
			on_change: None,
		}
	}

	/// Notifies a reactive host after a screen's state changes.
	#[must_use]
	pub fn on_change(mut self, notify: impl Fn() + Send + Sync + 'static) -> Self {
		self.on_change = Some(Arc::new(notify));
		self
	}

	fn notify(&self) {
		if let Some(notify) = &self.on_change {
			notify();
		}
	}

	/// A handler that adjusts the count, keeping it nonnegative.
	pub fn adjust_count(&self, delta: i32) -> impl Fn() + Send + Sync + 'static {
		let state = self.clone();
		move || {
			let _ = state
				.count
				.try_update(Ordering::SeqCst, Ordering::SeqCst, |value| {
					Some(value.saturating_add(delta).max(0))
				});
			state.notify();
		}
	}

	/// A handler that resets the count.
	pub fn reset_count(&self) -> impl Fn() + Send + Sync + 'static {
		let state = self.clone();
		move || {
			state.count.store(0, Ordering::SeqCst);
			state.notify();
		}
	}

	/// The current count.
	pub fn count(&self) -> i32 {
		self.count.load(Ordering::SeqCst)
	}

	/// Whether the named switch is on.
	pub fn is_on(&self, switch: &str) -> bool {
		// Writers only insert or remove whole names, so a poisoned set is
		// still a valid set.
		self.switches
			.read()
			.unwrap_or_else(PoisonError::into_inner)
			.contains(switch)
	}

	/// A handler that flips the named switch.
	pub fn toggle(&self, switch: &'static str) -> impl Fn() + Send + Sync + 'static {
		let state = self.clone();
		move || {
			let mut switches = state
				.switches
				.write()
				.unwrap_or_else(PoisonError::into_inner);

			if !switches.remove(switch) {
				switches.insert(switch);
			}

			drop(switches);
			state.notify();
		}
	}

	/// A controlled handler for a named boolean setting.
	pub fn set_switch(&self, switch: &'static str) -> impl Fn(bool) + Send + Sync + 'static {
		let state = self.clone();
		move |checked| {
			let mut switches = state
				.switches
				.write()
				.unwrap_or_else(PoisonError::into_inner);

			if checked {
				switches.insert(switch);
			} else {
				switches.remove(switch);
			}

			drop(switches);
			state.notify();
		}
	}

	/// The component demo's current volume.
	pub fn volume(&self) -> f64 {
		*self.volume.read().unwrap_or_else(PoisonError::into_inner)
	}

	/// Accepts a validated slider proposal and notifies the host.
	pub fn set_volume(&self) -> impl Fn(f64) + Send + Sync + 'static {
		let state = self.clone();
		move |value| {
			*state.volume.write().unwrap_or_else(PoisonError::into_inner) = value;
			state.notify();
		}
	}

	/// The selected density option in the component demo.
	pub fn density(&self) -> i32 {
		self.density.load(Ordering::SeqCst)
	}

	/// Selects an option when its radio control proposes activation.
	pub fn select_density(&self, option: i32) -> impl Fn(bool) + Send + Sync + 'static {
		let state = self.clone();
		move |checked| {
			if checked {
				state.density.store(option, Ordering::SeqCst);
				state.notify();
			}
		}
	}

	/// The index of the dashboard's selected range.
	pub fn range(&self) -> usize {
		self.range.load(Ordering::SeqCst)
	}

	/// A handler that selects the dashboard's range at `index`.
	pub fn select_range(&self, index: usize) -> impl Fn() + Send + Sync + 'static {
		let state = self.clone();
		move || {
			state.range.store(index, Ordering::SeqCst);
			state.notify();
		}
	}

	/// What the reader has typed into the text field `field` names.
	pub fn draft(&self, field: &str) -> String {
		self.drafts
			.read()
			.unwrap_or_else(PoisonError::into_inner)
			.get(field)
			.cloned()
			.unwrap_or_default()
	}

	/// Accepts an edit to the text field `field` names. Text fields are
	/// controlled, so one without this handler keeps its value.
	pub fn set_draft(&self, field: &'static str) -> impl Fn(&str) + Send + Sync + 'static {
		let state = self.clone();
		move |value| {
			state
				.drafts
				.write()
				.unwrap_or_else(PoisonError::into_inner)
				.insert(field, value.to_owned());
			state.notify();
		}
	}

	/// The component demo's application-owned password value.
	pub fn password(&self) -> String {
		self.password
			.read()
			.unwrap_or_else(PoisonError::into_inner)
			.clone()
	}

	/// Accepts a password edit without including its content in Debug output.
	pub fn set_password(&self) -> impl Fn(&str) + Send + Sync + 'static {
		let state = self.clone();
		move |value| {
			value.clone_into(
				&mut state
					.password
					.write()
					.unwrap_or_else(PoisonError::into_inner),
			);
			state.notify();
		}
	}

	/// Returns the draft for `field`, or `default` when not yet edited.
	pub fn draft_or(&self, field: &str, default: &str) -> String {
		self.drafts
			.read()
			.unwrap_or_else(PoisonError::into_inner)
			.get(field)
			.cloned()
			.unwrap_or_else(|| default.to_owned())
	}

	/// Number of times the forms studio form was submitted.
	pub fn submissions(&self) -> usize {
		self.submissions.load(Ordering::SeqCst)
	}

	/// Records a form submission and notifies the host.
	pub fn record_submission(&self) -> impl Fn() + Send + Sync + 'static {
		let state = self.clone();
		move || {
			state.submissions.fetch_add(1, Ordering::SeqCst);
			state.notify();
		}
	}

	/// Selects or deselects all demo repository checkboxes together.
	pub fn set_all_repos(&self) -> impl Fn(bool) + Send + Sync + 'static {
		let state = self.clone();
		move |checked| {
			let mut switches = state
				.switches
				.write()
				.unwrap_or_else(PoisonError::into_inner);

			for key in ["repo_core", "repo_web"] {
				if checked {
					switches.insert(key);
				} else {
					switches.remove(key);
				}
			}

			drop(switches);
			state.notify();
		}
	}

	/// Current 1-based page on the navigation studio screen.
	pub fn page(&self) -> usize {
		self.page.load(Ordering::SeqCst)
	}

	/// Updates the current page on the navigation studio screen.
	pub fn set_page(&self) -> impl Fn(usize) + Send + Sync + 'static {
		let state = self.clone();
		move |next| {
			state.page.store(next, Ordering::SeqCst);
			state.notify();
		}
	}

	/// Currently open accordion index on the navigation studio screen.
	pub fn accordion(&self) -> Option<usize> {
		*self
			.accordion
			.read()
			.unwrap_or_else(PoisonError::into_inner)
	}

	/// Updates the open accordion section.
	pub fn set_accordion(&self) -> impl Fn(Option<usize>) + Send + Sync + 'static {
		let state = self.clone();
		move |next| {
			*state
				.accordion
				.write()
				.unwrap_or_else(PoisonError::into_inner) = next;
			state.notify();
		}
	}
}

/// One screen of the gallery.
#[derive(Debug, Clone, Copy)]
pub struct Screen {
	/// The command-line name and file stem.
	pub slug: &'static str,
	/// The human-readable title, used as the window title.
	pub title: &'static str,
	/// The viewport, in points.
	pub viewport: (f32, f32),
	/// Builds the element tree from the current state.
	pub build: fn(&ScreenState) -> Element,
}

impl Screen {
	/// The element tree for the current state.
	pub fn render(&self, state: &ScreenState) -> Element {
		(self.build)(state)
	}
}

/// Every screen, in gallery order.
pub const SCREENS: [Screen; 11] = [
	Screen {
		slug: "counter",
		title: "Counter",
		viewport: PHONE,
		build: screens::counter::Screen,
	},
	Screen {
		slug: "profile",
		title: "Profile",
		viewport: PHONE,
		build: screens::profile::Screen,
	},
	Screen {
		slug: "settings",
		title: "Settings",
		viewport: PHONE,
		build: screens::settings::Screen,
	},
	Screen {
		slug: "photos",
		title: "Photos",
		viewport: PHONE,
		build: screens::photos::Screen,
	},
	Screen {
		slug: "chat",
		title: "Chat",
		viewport: PHONE,
		build: screens::chat::Screen,
	},
	Screen {
		slug: "dashboard",
		title: "Dashboard",
		viewport: DESKTOP,
		build: screens::dashboard::Screen,
	},
	Screen {
		slug: "components",
		title: "Components",
		viewport: DESKTOP,
		build: screens::components::Screen,
	},
	Screen {
		slug: "forms",
		title: "Forms",
		viewport: DESKTOP,
		build: screens::forms::Screen,
	},
	Screen {
		slug: "overlays",
		title: "Overlays",
		viewport: DESKTOP,
		build: screens::overlays::Screen,
	},
	Screen {
		slug: "navigation",
		title: "Navigation",
		viewport: DESKTOP,
		build: screens::navigation::Screen,
	},
	Screen {
		slug: "content",
		title: "Content",
		viewport: DESKTOP,
		build: screens::content::Screen,
	},
];

/// The screen with the given slug.
pub fn find_screen(slug: &str) -> Option<&'static Screen> {
	SCREENS.iter().find(|screen| screen.slug == slug)
}

/// The screen a page's query string names with `screen`, as in
/// `?screen=chat`: the browser client then shows that screen alone.
///
/// ```
/// assert_eq!(
/// 	gallery::screen_in_query("?screen=chat").map(|screen| screen.title),
/// 	Some("Chat")
/// );
/// assert!(gallery::screen_in_query("?screen=missing").is_none());
/// assert!(gallery::screen_in_query("").is_none());
/// ```
pub fn screen_in_query(query: &str) -> Option<&'static Screen> {
	query
		.trim_start_matches('?')
		.split('&')
		.find_map(|pair| pair.strip_prefix("screen="))
		.and_then(find_screen)
}

/// Mounts the gallery when the browser loads the wasm module: a picker of
/// every screen above the selected one, with working controls. A page whose
/// query string names a screen, such as `?screen=chat`, shows that screen
/// alone and filling the page, the way the documentation plays it. `leptoskit
/// dev` builds it with the `csr` feature.
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	use leptoskit::prelude::Button;
	use leptoskit::prelude::Fragment;
	use leptoskit::prelude::Get;
	use leptoskit::prelude::Heading;
	use leptoskit::prelude::RwSignal;
	use leptoskit::prelude::Set;
	use leptoskit::prelude::Text;
	use leptoskit::prelude::Update;
	use leptoskit::prelude::View;
	use leptoskit_native::Role;

	use crate::Assets;
	use crate::SCREENS;
	use crate::ScreenState;
	use crate::screen_in_query;

	let assets = Assets::for_browser().expect("the gallery artwork fits the BMP format");
	let named = web_sys::window()
		.and_then(|window| window.location().search().ok())
		.and_then(|query| screen_in_query(&query));

	if let Some(screen) = named {
		let revision = RwSignal::new(0_u64);
		let state =
			ScreenState::new(assets).on_change(move || revision.update(|value| *value += 1));
		leptoskit::web::mount_element_to_body(move || {
			let _ = revision.get();
			web_preview(screen, &state)
		})
		.forget();

		return;
	}

	let revision = RwSignal::new(0_u64);
	let selected = RwSignal::new(0_usize);
	let state = ScreenState::new(assets).on_change(move || revision.update(|value| *value += 1));
	leptoskit::web::mount_element_to_body(move || {
		let _ = revision.get();
		let selected_index = selected.get();
		let screen = &SCREENS[selected_index];
		let picker = View()
			.id("gallery-picker")
			.role(Role::Group)
			.aria_label("Choose a screen")
			.class("flex-row flex-wrap gap-2")
			.children(
				SCREENS
					.iter()
					.enumerate()
					.map(|(index, screen)| {
						Button(screen.title)
							.aria_pressed(index == selected_index)
							.class("min-h-11 px-3 py-3 rounded-lg text-sm font-semibold")
							.class(if index == selected_index {
								"bg-teal-200 text-slate-950"
							} else {
								"bg-slate-800 text-white"
							})
							.on_press(move || selected.set(index))
					})
					.collect::<Fragment>(),
			);
		let preview = web_preview(screen, &state);
		View()
			.class("min-h-screen bg-slate-200 gap-4 lg:gap-6 items-center pb-safe-offset-6")
			.child(
				View()
					.class("w-full bg-slate-900 items-center px-3 lg:px-6 pt-safe-offset-4 pb-4")
					.child(
						View()
							.class("w-full max-w-[1200px] gap-3")
							.child(
								View()
									.class("flex-row flex-wrap items-center justify-between gap-2")
									.child(
										Heading(1, "leptoskit gallery")
											.class("text-xl font-bold text-white"),
									)
									.child(
										Text(format!("{} / {}", selected_index + 1, SCREENS.len()))
											.class("text-sm font-semibold text-teal-200"),
									),
							)
							.child(picker),
					),
			)
			.child(preview)
	})
	.forget();
}

/// Constrains the browser preview to its host so phone-sized controls remain
/// reachable.
#[cfg(feature = "web")]
pub fn web_preview(screen: &Screen, state: &ScreenState) -> Element {
	use leptoskit::prelude::*;
	use leptoskit::yoga::Dimension;
	View()
		.class("max-w-full")
		.with_style(|style| {
			style.width = Dimension::Points(screen.viewport.0);
			style.height = Dimension::Points(screen.viewport.1);
		})
		.child(screen.render(state))
}
