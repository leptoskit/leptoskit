//! `/`: things to read.

use leptoskit::native::Current;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::components::BUTTON;
use crate::components::last_action;
use crate::components::page;
use crate::components::section;

/// Names the route `Home` instead of `Index`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Home;

/// Text, headings, pictures, links and live text.
#[component]
pub fn Page() -> Element {
	let last = last_action();
	let saved = remember(|| 0_u32);
	let failed = remember(|| 0_u32);
	let broken = remember(|| false);

	page(
		"Reading",
		last,
		[
			Button("Break")
				.class(if broken.get() { "focus:bg-sky-100" } else { BUTTON })
				.on_press(move || broken.set(true)),
			Text(
				"A plain paragraph with enough words to wrap over two or three lines on a phone, so that it is read as one piece.",
			),
			section("Pictures"),
			Image("asset://kite.png")
				.aria_label("A red kite over the sea")
				.class("w-24 h-16 bg-rose-600"),
			Image("asset://kite.png")
				.aria_hidden(true)
				.class("w-24 h-4 bg-slate-300"),
			section("Links"),
			Link("Read the guide", "https://leptoskit.dev/docs/"),
			Text("You are on step 2").aria_current(Current::Step),
			section("Grouped"),
			View()
				.role(Role::Group)
				.aria_label("Weather in Oslo")
				.class("gap-1 p-3 border border-slate-300")
				.child(Text("Snow"))
				.child(Text("Minus 4 degrees")),
			Text("Decorative stars").aria_hidden(true),
			section("Spoken by itself"),
			Button("Save").class(BUTTON).on_press(move || {
				saved.update(|n| *n += 1);
				last.set("save".to_owned());
			}),
			Status(move || match saved.get() {
				0 => "Nothing saved yet".to_owned(),
				n => format!("Saved {n} times"),
			}),
			Button("Fail").class(BUTTON).on_press(move || {
				failed.update(|n| *n += 1);
				last.set("fail".to_owned());
			}),
			Alert(move || match failed.get() {
				0 => "No problem yet".to_owned(),
				n => format!("Connection lost {n} times"),
			}),
		],
	)
}
