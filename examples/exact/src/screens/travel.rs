//! Caltrain, Weatherlight, and the map demo.

use leptoskit::prelude::*;

use crate::frame::Card;
use crate::frame::Choice;
use crate::frame::Frame;
use crate::frame::Note;

const STATIONS: [&str; 4] = ["San Francisco", "Palo Alto", "Mountain View", "San Jose"];

/// Nearby stations, a picked stop, and the next two trains.
#[component]
pub fn Caltrain() -> Element {
	let station = remember(|| 1_usize);
	let index = station.get();
	let name = STATIONS[index];
	Frame::builder()
		.title("Caltrain")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("A departure board for the peninsula. Search is a station.")
						.build(),
				)
				.with(
					View()
						.class("flex-row flex-wrap gap-2")
						.child(
							Choice::builder()
								.label("San Francisco")
								.on_press(move || station.set(0))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Palo Alto")
								.on_press(move || station.set(1))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Mountain View")
								.on_press(move || station.set(2))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("San Jose")
								.on_press(move || station.set(3))
								.build()
								.into_view(),
						),
				)
				.with(
					Card()
						.child(
							Text(format!("{name} departures"))
								.class("text-base font-semibold text-slate-900"),
						)
						.child(Text("Northbound · 12 min").class("text-sm text-slate-700"))
						.child(Text("Southbound · 19 min").class("text-sm text-slate-700")),
				),
		)
		.build()
}

const HOURS: [(&str, &str); 4] = [
	("Morning", "Clear, 14°"),
	("Noon", "Bright, 19°"),
	("Evening", "Wind off the bay, 16°"),
	("Night", "Fog, 13°"),
];

/// Weather for a chosen hour, without a network call.
#[component]
pub fn Weatherlight() -> Element {
	let hour = remember(|| 0_usize);
	let index = hour.get();
	Frame::builder()
		.title("Weatherlight")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Oakland, for the hour you pick. The sky follows that hour.")
						.build(),
				)
				.with(
					View()
						.class("flex-row flex-wrap gap-2")
						.child(
							Choice::builder()
								.label("Morning")
								.on_press(move || hour.set(0))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Noon")
								.on_press(move || hour.set(1))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Evening")
								.on_press(move || hour.set(2))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Night")
								.on_press(move || hour.set(3))
								.build()
								.into_view(),
						),
				)
				.with(
					Card()
						.child(Text(HOURS[index].0).class("text-base font-semibold text-slate-900"))
						.child(Text(HOURS[index].1).class("text-sm text-slate-700")),
				),
		)
		.build()
}

const PINS: [&str; 3] = ["Ferry Building", "Dolores Park", "Lands End"];

/// Pins a native map would draw. This screen draws the list.
#[component]
pub fn MapDemo() -> Element {
	let pin = remember(|| 0_usize);
	let index = pin.get();
	Frame::builder()
		.title("Map demo")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("MapKit on Apple, a map on the web. Here, the same pins.")
						.build(),
				)
				.with(
					View()
						.class("h-[180px] items-center justify-center rounded-xl bg-slate-200")
						.child(Text(PINS[index]).class("text-sm font-semibold text-slate-900")),
				)
				.with(
					View()
						.class("flex-row flex-wrap gap-2")
						.child(
							Choice::builder()
								.label("Ferry Building")
								.on_press(move || pin.set(0))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Dolores Park")
								.on_press(move || pin.set(1))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Lands End")
								.on_press(move || pin.set(2))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}
