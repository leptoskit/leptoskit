//! `/trips`: a long list with the same button in every row, and a filter.

use leptoskit::prelude::*;
use leptoskit_router::Route;

/// Names the route `Trips`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Trips;

const PLACES: [&str; 8] = [
	"Ridge", "Harbour", "Forest", "Canyon", "Glacier", "Meadow", "Island", "Summit",
];
const KINDS: [&str; 5] = ["Walk", "Loop", "Climb", "Paddle", "Ride"];

fn all_trips() -> Vec<String> {
	KINDS
		.iter()
		.flat_map(|kind| PLACES.iter().map(move |place| format!("{place} {kind}")))
		.collect()
}

#[component]
pub fn Page() -> Element {
	let trips = remember(all_trips).get();
	let saved = remember(Vec::<String>::new);
	let filter = remember(String::new);
	let wanted = filter.get().to_lowercase();

	let mut page = View()
		.class("gap-3 p-6")
		.child(Heading(1, "Trips").class("text-3xl font-bold"))
		.child(
			Status(if saved.get().is_empty() {
				"Nothing saved yet".to_owned()
			} else {
				format!("Saved: {}", saved.get().join(", "))
			})
			.class("text-base"),
		)
		.child(Text(format!("{} trips.", trips.len())).class("text-base"))
		.child(
			TextInput()
				.aria_label("Filter trips")
				.placeholder("Filter trips")
				.class("w-full h-12 px-3 rounded-lg border border-slate-500")
				.value(filter.get())
				.on_change(move |text| filter.set(text.to_owned())),
		);

	for trip in trips
		.into_iter()
		.filter(|trip| trip.to_lowercase().contains(&wanted))
	{
		let is_saved = saved.get().contains(&trip);
		let toggled = trip.clone();
		page = page.child(
			View()
				.key(trip.clone())
				.class(
					"flex-row items-center justify-between gap-4 min-h-14 border-b border-slate-300",
				)
				.child(Text(trip).class("flex-1 py-3 text-base"))
				.child(
					Button(if is_saved { "Saved" } else { "Save" })
						.class("rounded-lg bg-indigo-700 px-4 py-2 text-white")
						.on_press(move || {
							saved.update(|all| {
								if all.contains(&toggled) {
									all.retain(|one| *one != toggled);
								} else {
									all.push(toggled.clone());
								}
							});
						}),
				),
		);
	}

	page
}
