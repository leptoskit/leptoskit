//! The phone frame every Exact example shares.

use leptoskit::prelude::*;

/// A phone-sized column with the example's name.
#[component]
pub fn Frame(title: &'static str, children: Children) -> Element {
	View()
		.id("exact-frame")
		.class("w-[390px] max-w-full h-[844px] bg-slate-50 overflow-hidden")
		.child(
			View()
				.class("gap-2 px-4 py-5 bg-white border-b border-slate-200")
				.child(
					View()
						.class("flex-row items-center gap-2")
						.child(
							View()
								.class("flex-row gap-1 items-end")
								.aria_hidden(true)
								.child(View().class("w-2 h-3 bg-indigo-600"))
								.child(View().class("w-2 h-4 bg-orange-400")),
						)
						.child(
							Text("leptoskit · exact")
								.class("text-sm font-semibold text-indigo-700"),
						),
				)
				.child(Heading(1, title).class("text-3xl font-bold text-slate-900")),
		)
		.child(
			ScrollView()
				.class("flex-1 min-h-0")
				.child(View().class("gap-4 p-4").children(children)),
		)
}

/// A tappable choice whose label is its own text.
#[component]
pub fn Choice(label: &'static str, on_press: impl Fn() + Send + Sync + 'static) -> Element {
	Button(label)
		.class("min-h-11 px-4 py-2 rounded-lg bg-indigo-700 text-sm font-semibold text-white")
		.on_press(on_press)
}

/// Mutually exclusive choices, with a pressed state for the active item.
#[component]
pub fn Choices(labels: &[&'static str], selected: RwSignal<usize>) -> Element {
	let current = selected.get();
	let buttons = labels.iter().enumerate().map(|(index, &label)| {
		let active = index == current;
		let colors = if active {
			"bg-indigo-100 border-indigo-600 text-indigo-900"
		} else {
			"bg-white border-slate-300 text-slate-700"
		};

		Button(label)
			.class(format!(
				"min-h-11 px-3 py-2 rounded-lg border text-sm font-semibold {colors}"
			))
			.aria_pressed(active)
			.on_press(move || selected.set(index))
	});
	View()
		.class("flex-row flex-wrap gap-2")
		.children(buttons.collect::<Fragment>())
}

/// Body copy under a frame.
#[component]
pub fn Note(text: &'static str) -> Element {
	Text(text).class("text-[15px] leading-normal text-slate-600")
}

/// A white card of stacked children.
#[component]
pub fn Card() -> Element {
	View().class("gap-3 rounded-xl border border-slate-200 bg-white p-4")
}
