//! Hello, the todo from Exact's guide, and Shelf.

use leptoskit::prelude::*;

use crate::frame::Card;
use crate::frame::Choice;
use crate::frame::Frame;
use crate::frame::Note;

/// The screen `exact new` starts from: a greeting and a counter.
#[component]
pub fn Hello() -> Element {
	let taps = remember(|| 0_u32);
	let count = taps.get();
	let tap = move || taps.update(|value| *value += 1);
	Frame::builder()
		.title("Hello")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("One tree of components, the same screen Exact's starter opens.")
						.build(),
				)
				.with(
					Card()
						.child(Text(format!("Taps: {count}")).class("text-base text-slate-900"))
						.child(
							Choice::builder()
								.label("Say hello")
								.on_press(tap)
								.build()
								.into_view(),
						),
				),
		)
		.build()
}

/// The todo from Exact's guide: add, finish, and delete stay in one list.
#[component]
pub fn Todo() -> Element {
	let items = remember(|| vec![Task::new(1, "Buy milk"), Task::new(2, "Walk the dog")]);
	let next = remember(|| 3_u32);
	let tasks = items.get();
	let left = tasks.iter().filter(|task| !task.done).count();
	let add = move || {
		let id = next.get();
		next.set(id + 1);
		items.update(|tasks| tasks.push(Task::new(id, "Write a postcard")));
	};
	Frame::builder()
		.title("Todo")
		.children(
			Fragment::new()
				.with(Text(format!("{left} left")).class("text-base font-semibold text-slate-900"))
				.with(Choice::builder().label("Add").on_press(add).build())
				.with(
					tasks
						.into_iter()
						.map(|task| {
							let toggle = move || {
								items.update(|tasks| {
									if let Some(found) =
										tasks.iter_mut().find(|item| item.id == task.id)
									{
										found.done = !found.done;
									}
								});
							};
							let remove = move || {
								items.update(|tasks| tasks.retain(|item| item.id != task.id));
							};
							TaskRow(task, toggle, remove)
						})
						.collect::<Fragment>(),
				),
		)
		.build()
}

/// A recipe shelf that leaves colour and type to the platform frame.
#[component]
pub fn Shelf() -> Element {
	let picked = remember(|| 0_usize);
	let index = picked.get();
	let recipes = [
		("Tomato noodles", "Garlic, tomatoes, noodles"),
		("Citrus salad", "Orange, fennel, olive oil"),
		("Night broth", "Ginger, scallion, pepper"),
	];
	Frame::builder()
		.title("Shelf")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Recipes, with no colour and no font size of their own.")
						.build(),
				)
				.with(
					View()
						.class("flex-row flex-wrap gap-2")
						.child(
							Choice::builder()
								.label("Tomato noodles")
								.on_press(move || picked.set(0))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Citrus salad")
								.on_press(move || picked.set(1))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Night broth")
								.on_press(move || picked.set(2))
								.build()
								.into_view(),
						),
				)
				.with(
					Card()
						.child(
							Text(recipes[index].0).class("text-base font-semibold text-slate-900"),
						)
						.child(Text(recipes[index].1).class("text-sm text-slate-600")),
				),
		)
		.build()
}

#[derive(Clone, Copy)]
struct Task {
	id: u32,
	title: &'static str,
	done: bool,
}

impl Task {
	fn new(id: u32, title: &'static str) -> Self {
		Self {
			id,
			title,
			done: false,
		}
	}
}

#[component]
fn TaskRow(
	task: Task,
	on_toggle: impl Fn() + Send + Sync + 'static,
	on_remove: impl Fn() + Send + Sync + 'static,
) -> Element {
	let mark = if task.done { "Done" } else { "Open" };
	Card()
		.child(Text(task.title).class("text-sm text-slate-900"))
		.child(
			View()
				.class("flex-row gap-2")
				.child(
					Choice::builder()
						.label(mark)
						.on_press(on_toggle)
						.build()
						.into_view(),
				)
				.child(
					Choice::builder()
						.label("Delete")
						.on_press(on_remove)
						.build()
						.into_view(),
				),
		)
}
