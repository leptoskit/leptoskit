//! Calendar, carousel, Still, and Update Lab.

use leptoskit::prelude::*;
use leptoskit::virtual_list::Axis;
use leptoskit::virtual_list::VirtualList;
use leptoskit::virtual_list::VirtualOptions;
use leptoskit::virtual_list::Virtualizer;

use crate::frame::Card;
use crate::frame::Choice;
use crate::frame::Choices;
use crate::frame::Frame;
use crate::frame::Note;

/// A month. Pick a day and read its agenda.
#[component]
pub fn Calendar() -> Element {
	const DAYS: [&str; 3] = ["16", "17", "18"];
	let day = remember(|| 0_usize);
	let selected = DAYS[day.get()];
	Frame::builder()
		.title("Calendar")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("September 2026. Pick a day. Dragging lives in the full app.")
						.build(),
				)
				.with(Choices(&DAYS, day))
				.with(
					Card()
						.child(
							Text(["Wednesday", "Thursday", "Friday"][day.get()])
								.class("text-xl font-bold text-indigo-900"),
						)
						.child(
							Text(format!("{selected} September"))
								.class("text-sm font-semibold text-slate-900"),
						)
						.child(Text("Design review · 10:00").class(
							"bg-indigo-50 rounded-lg p-3 border-l-4 border-orange-400 text-sm text-indigo-900",
						)),
				),
		)
		.build()
}

/// Twenty-five thousand cards, with only the visible window built.
#[component]
pub fn Carousel() -> Element {
	let offset = remember(|| 0.0_f64);
	let at = offset.get();
	let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(25_000, 168.0).with_overscan(1));
	virtualizer.set_viewport(358.0);
	virtualizer.scroll_to(at);
	let follow = offset;
	let list = VirtualList(
		&virtualizer,
		Axis::Horizontal,
		move |next| follow.set(next),
		|item| card(item.index),
	)
	.expect("a fixed card width is a valid estimate");
	let advance = move || offset.set((at + 168.0).min(168.0 * 24_990.0));

	Frame::builder()
		.title("Carousel")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("25,000 cards in a horizontal list. Only the window is built.")
						.build(),
				)
				.with(
					View()
						.class("h-[120px]")
						.children(Fragment::new().with(list)),
				)
				.with(
					Choice::builder()
						.label("Next cards")
						.on_press(advance)
						.build(),
				),
		)
		.build()
}

fn card(index: usize) -> Element {
	let label = format!("Card {}", index + 1);
	View()
		.class("w-[160px] h-[96px] m-1 justify-center rounded-xl bg-white px-3")
		.child(
			View()
				.class("flex-row items-end gap-1 h-12 mb-2")
				.aria_hidden(true)
				.children(
					(0..7)
						.map(|i| {
							View().class(format!(
								"flex-1 rounded-sm h-{} {}",
								[4, 8, 6, 10, 5, 7, 3][(index + i) % 7],
								if i == index % 7 {
									"bg-orange-400"
								} else {
									"bg-indigo-600"
								}
							))
						})
						.collect::<Fragment>(),
				),
		)
		.child(Text(label).class("text-sm font-semibold text-slate-900"))
}

const RECORDS: [&str; 3] = ["North", "Harbour", "Studio"];

/// Drag-to-reorder, shown as moving a record up the list.
#[component]
pub fn Still() -> Element {
	let order = remember(|| vec![0_usize, 1, 2]);
	let ids = order.get();
	let lift = move || {
		order.update(|ids| {
			if ids.len() > 1 {
				ids.swap(0, 1);
			}
		});
	};
	Frame::builder()
		.title("Still")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Reorder, then a sheet of records. This list has three of them.")
						.build(),
				)
				.with(
					Choice::builder()
						.label("Move first down")
						.on_press(lift)
						.build(),
				)
				.with(
					ids.into_iter()
						.map(|id| {
							let name = RECORDS[id];
							Card().child(Text(name).class("text-sm text-slate-900"))
						})
						.collect::<Fragment>(),
				)
				.with(Text("100 records in the full sheet").class("text-xs text-slate-500")),
		)
		.build()
}

/// A generation counter for a live replacement.
#[component]
pub fn UpdateLab() -> Element {
	let generation = remember(|| 1_u32);
	let current = generation.get();
	Frame::builder()
		.title("Update lab")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Replace the running screen. The generation is the proof.")
						.build(),
				)
				.with(
					Card()
						.child(
							Text(format!("Generation {current}")).class("text-sm text-slate-900"),
						)
						.child(
							Choice::builder()
								.label("Replace")
								.on_press(move || generation.update(|value| *value += 1))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}
