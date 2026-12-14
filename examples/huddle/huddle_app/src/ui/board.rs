//! The channel's task board: three columns, and cards that move.
//!
//! leptoskit has no drag gesture yet, so each card has buttons that move it
//! up, down, or to the next column. Each press runs `move_task`, the same
//! serializable mutation a drop would: two people moving cards at once
//! both land, one on top of the other, and every screen shows the same
//! order.

use huddle_api::COLUMNS;
use huddle_api::TaskCard;
use leptoskit::prelude::*;

use crate::huddle::Huddle;

fn title(column: &str) -> &'static str {
	match column {
		"todo" => "To do",
		"doing" => "Doing",
		_ => "Done",
	}
}

#[component]
pub fn Panel(huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let cards = huddle.board.data().unwrap_or_default();
	let columns: Fragment = COLUMNS
		.iter()
		.enumerate()
		.map(|(index, column)| {
			let here: Vec<TaskCard> = cards
				.iter()
				.filter(|card| card.column == *column)
				.cloned()
				.collect();
			ColumnView(&huddle, index, &here)
		})
		.collect();
	let new_task = huddle.new_task.get();

	View()
		.class("grow gap-3")
		.child(
			View()
				.class("flex-row gap-2")
				.child(
					TextInput()
						.class(super::INPUT)
						.class("flex-1")
						.value(new_task.clone())
						.placeholder("A new card")
						.accessibility_label("New card title")
						.on_change(move |text: &str| huddle.new_task.set(text.to_owned())),
				)
				.child(
					Button("Add card")
						.class(super::ACTION)
						.enabled(!new_task.trim().is_empty())
						.on_press(move || {
							let title = huddle.new_task.get_untracked();
							huddle.new_task.set(String::new());
							huddle.run(huddle_api::AddTask {
								channel: huddle.selected.get_untracked(),
								title,
							});
						}),
				),
		)
		.child(
			View()
				.class("gap-3 md:flex-row md:items-start")
				.children(Fragment::new().with(columns)),
		)
}

#[component]
fn ColumnView(huddle: &Huddle, index: usize, cards: &[TaskCard]) -> Element {
	let huddle = *huddle;
	let column = COLUMNS[index];
	let count = cards.len();
	let rows: Fragment = cards
		.iter()
		.enumerate()
		.map(|(at, card)| CardView(&huddle, index, at, count, card))
		.collect();

	View()
		.class("md:flex-1 min-w-0 gap-3 rounded-xl bg-slate-900 p-3")
		.accessibility_label(title(column))
		.child(
			Heading(2, format!("{} · {count}", title(column)))
				.class("text-base font-semibold tabular-nums text-slate-200"),
		)
		.children(Fragment::new().with(rows))
}

#[component]
fn CardView(huddle: &Huddle, column: usize, at: usize, count: usize, card: &TaskCard) -> Element {
	let huddle = *huddle;
	let task = card.id;
	let to = move |column: usize, index: usize| {
		move || {
			huddle.run(huddle_api::MoveTask {
				task,
				column: COLUMNS[column].to_owned(),
				index: u32::try_from(index).unwrap_or(u32::MAX),
			});
		}
	};
	let name = card.title.clone();
	let button = "min-w-11 min-h-11 rounded-lg bg-slate-700 hover:bg-slate-600 text-lg";

	View()
		.class("gap-3 rounded-lg bg-slate-800 p-2 xl:p-3")
		.child(Text(card.title.clone()).class("text-base leading-normal font-medium"))
		.child(
			View()
				.class("flex-row flex-wrap gap-1")
				.children((column > 0).then(|| {
					Button("←")
						.class(button)
						.accessibility_label(format!(
							"Move {name} to {}",
							title(COLUMNS[column - 1])
						))
						.on_press(to(column - 1, usize::MAX))
				}))
				.children((at > 0).then(|| {
					Button("↑")
						.class(button)
						.accessibility_label(format!("Move {name} up"))
						.on_press(to(column, at - 1))
				}))
				.children((at + 1 < count).then(|| {
					Button("↓")
						.class(button)
						.accessibility_label(format!("Move {name} down"))
						.on_press(to(column, at + 1))
				}))
				.children((column + 1 < COLUMNS.len()).then(|| {
					Button("→")
						.class(button)
						.accessibility_label(format!(
							"Move {name} to {}",
							title(COLUMNS[column + 1])
						))
						.on_press(to(column + 1, usize::MAX))
				})),
		)
}
