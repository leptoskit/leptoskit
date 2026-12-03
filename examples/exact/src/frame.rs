//! The phone frame every Exact example shares.

use leptoskit::prelude::*;

/// A phone-sized column with the example's name.
#[component]
pub fn Frame(title: &'static str, children: Children) -> Element {
	View()
		.class("w-[390px] h-[844px] bg-slate-50")
		.child(
			View()
				.class("gap-1 px-4 pt-4 pb-3 bg-white")
				.child(Text("leptoskit · exact").class("text-xs font-semibold text-indigo-600"))
				.child(Heading(1, title).class("text-2xl font-bold text-slate-900")),
		)
		.child(
			ScrollView()
				.class("flex-1")
				.child(View().class("gap-3 p-4").children(children)),
		)
}

/// A tappable choice whose label is its own text.
#[component]
pub fn Choice(label: &'static str, on_press: impl Fn() + Send + Sync + 'static) -> Element {
	Button(label)
		.class("px-3 py-2 rounded-lg bg-indigo-500 text-sm font-semibold text-white")
		.on_press(on_press)
}

/// Body copy under a frame.
#[component]
pub fn Note(text: &'static str) -> Element {
	Text(text).class("text-sm text-slate-600")
}

/// A white card of stacked children.
#[component]
pub fn Card() -> Element {
	View().class("gap-2 rounded-xl bg-white p-4")
}
