//! The observatory's state and its one screen.

use std::sync::Arc;

use leptoskit::prelude::*;
use leptoskit::reactive::ArcTrigger;
use leptoskit::reactive::Notify;
use leptoskit::reactive::Track;
use leptoskit::table::TableState;
use parking_lot::RwLock;

use crate::catalogue;
use crate::log;
use crate::log::LogEvent;
use crate::log::SkyLog;
use crate::sky;

/// The desktop viewport the screen is laid out for.
pub const VIEWPORT: (f32, f32) = (1280.0, 820.0);

/// Everything the screen shows that the person can change.
#[derive(Debug)]
struct State {
	catalogue: TableState,
	log: SkyLog,
}

/// The observatory: a star catalogue beside a year's sky log.
///
/// It is a handle — cloning it shares the state — so the screen's event
/// handlers can hold it and a host can render it again after each event. A
/// reactive closure that renders it, such as `move ||
/// leptoskit::web::render(observatory.render())` in the browser, renders
/// again on its own:
///
/// ```
/// use observatory_example::Observatory;
///
/// let observatory = Observatory::new();
/// let screen = observatory.render();
/// assert_eq!(screen.children.len(), 2);
/// assert!(observatory.log_count() > 14_000);
/// ```
#[derive(Debug, Clone)]
pub struct Observatory {
	state: Arc<RwLock<State>>,
	changed: ArcTrigger,
}

impl Default for Observatory {
	fn default() -> Self {
		Self::new()
	}
}

impl Observatory {
	/// The observatory over the generated sky.
	pub fn new() -> Self {
		Self {
			state: Arc::new(RwLock::new(State {
				catalogue: catalogue::initial_state(),
				log: SkyLog::new(sky::observations()),
			})),
			changed: ArcTrigger::new(),
		}
	}

	/// The catalogue's current table state.
	pub fn catalogue_state(&self) -> TableState {
		self.state.read().catalogue.clone()
	}

	/// How many observations the log shows for the selected night.
	pub fn log_count(&self) -> usize {
		self.state.read().log.shown_count()
	}

	/// The night the log shows, or `None` for every night.
	pub fn night(&self) -> Option<u16> {
		self.state.read().log.night()
	}

	/// Applies an event to the log, as its controls do.
	pub fn log_event(&self, event: LogEvent) {
		self.state.write().log.apply(event);
		self.changed.notify();
	}

	/// The whole screen for the current state.
	///
	/// # Panics
	/// Panics if a log row's size estimate is not positive, which the fixed
	/// row heights rule out.
	pub fn render(&self) -> Element {
		self.changed.track();
		let state = self.state.read();
		let on_catalogue = {
			let observatory = self.clone();
			move |next| {
				observatory.state.write().catalogue = next;
				observatory.changed.notify();
			}
		};
		let on_log = {
			let observatory = self.clone();
			move |event| observatory.log_event(event)
		};

		View()
			.class("flex-col gap-5 p-4 sm:p-6 w-full max-w-[668px] xl:max-w-[1280px] xl:h-full mx-auto bg-slate-950")
			.child(Header())
			// Top-aligned, so the catalogue keeps its own height beside
			// the taller log.
			.child(
				View()
					.class("flex-col xl:flex-row items-start gap-6")
					.child(
						catalogue::Catalogue::builder()
							.state(&state.catalogue)
							.on_change(on_catalogue)
							.build()
							.into_view(),
					)
					.child(SkyLogView(&state.log, on_log)),
			)
	}
}

#[component]
fn Header() -> Element {
	View()
		.class("gap-1")
		.child(Heading(1, "Observatory").class("text-[34px] font-bold text-slate-100"))
		.child(Text("A year of observations across 44 bright stars.").class("text-slate-300"))
}

/// The log section: where the log is, the ribbon of nights, the log, and
/// the live record button.
#[component]
fn SkyLogView(
	log: &SkyLog,
	on_event: impl Fn(LogEvent) + Clone + Send + Sync + 'static,
) -> Element {
	let count = grouped(log.shown_count());

	let showing = match log.night() {
		Some(night) => format!("Night {night} · {count} observations"),
		None => format!("Every night · {count} observations"),
	};

	let position = log.first_in_view().map_or_else(
		|| "Nothing logged".to_owned(),
		|observation| format!("At night {}, {}", observation.night, observation.time()),
	);

	let select_all = {
		let on_event = on_event.clone();
		move || on_event(LogEvent::SelectNight(None))
	};
	let record = {
		let on_event = on_event.clone();
		move || on_event(LogEvent::Record)
	};

	View()
		.class("gap-3 w-full max-w-[560px]")
		.child(Heading(2, "Sky log").class("text-2xl font-bold text-sky-200"))
		.child(
			View()
				.class("flex-row flex-wrap gap-2 items-center")
				.child(Text(showing).class("w-full sm:w-auto sm:flex-1 text-sm font-semibold text-slate-200"))
				.child(
					Button("All nights")
						.class("h-10 px-3 rounded-lg bg-slate-800 text-sm text-slate-200 hover:bg-slate-700 active:bg-slate-600")
						.enabled(log.night().is_some())
						.on_press(select_all),
				)
				.child(
					Button("Record an observation")
						.class("h-10 px-3 rounded-lg bg-sky-300 text-sm font-semibold text-slate-950 hover:bg-sky-200 active:bg-sky-400")
						.on_press(record),
				),
		)
		.child(log::ribbon(log, on_event.clone()).expect("night cards have a fixed size"))
		.child(
			View()
				.class("flex-row items-center justify-between gap-2")
				.child(Text(position).class("text-sm tabular-nums text-slate-300"))
				.child(Text("Seeing").class("text-sm font-semibold text-amber-300")),
		)
		.child(log::log_list(log, on_event).expect("row sizes are fixed and positive"))
}

/// A count with thousands separated, as `20,151`.
pub fn grouped(count: usize) -> String {
	let digits = count.to_string();
	let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);

	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index).is_multiple_of(3) {
			grouped.push(',');
		}

		grouped.push(digit);
	}

	grouped
}
