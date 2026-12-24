//! `/overlays`: things that open over the page.

use leptoskit::aria::Dialog;
use leptoskit::aria::Menu;
use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::components::BUTTON;
use crate::components::last_action;
use crate::components::page;

/// Names the route `Overlays`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Overlays;

/// Dialogs, sheets, menus, popovers and hints.
#[component]
pub fn Page() -> Element {
	let last = last_action();
	let asking = remember(|| false);
	let deleting = remember(|| false);
	let sheet = remember(|| false);
	let menu_open = remember(|| false);
	let details = remember(|| false);
	let hint = remember(|| false);
	let say = move |text: &str| last.set(text.to_owned());

	let dialog = Dialog::new("discard", "Discard the draft?").description("This cannot be undone.");
	let menu = Menu::new("account", menu_open.get())
		.button(Button("Account").class(BUTTON))
		.item("Profile", move || say("profile"))
		.item("Sign out", move || say("sign out"))
		.on_toggle(move |next| menu_open.set(next));

	page(
		"Opening",
		last,
		[
			Button("Discard")
				.class(BUTTON)
				.on_press(move || asking.set(true)),
			dialog
				.modal(asking.get())
				.on_dismiss(move || asking.set(false))
				.initial_focus("keep")
				.child(
					View()
						.class("gap-3 rounded-xl bg-white p-6 text-slate-900")
						.child(dialog.title_element(2))
						.children(dialog.description_element())
						.child(Button("Keep writing").id("keep").class(BUTTON).on_press(
							move || {
								asking.set(false);
								say("kept");
							},
						))
						.child(Button("Discard now").class(BUTTON).on_press(move || {
							asking.set(false);
							say("discarded");
						})),
				),
			Button("Delete account")
				.class(BUTTON)
				.on_press(move || deleting.set(true)),
			AlertDialog(
				"delete",
				"Delete the account?",
				"All notes go with it.",
				"Delete",
				"Cancel",
				deleting.get(),
				move || {
					deleting.set(false);
					say("deleted");
				},
				move || {
					deleting.set(false);
					say("not deleted");
				},
			),
			Button("Filters")
				.class(BUTTON)
				.on_press(move || sheet.set(true)),
			Sheet(
				"filters",
				"Filters",
				SheetSide::Bottom,
				sheet.get(),
				move || {
					sheet.set(false);
					say("filters closed");
				},
				Text("Only unread"),
			),
			Element::from(menu),
			Button("Details")
				.id("details")
				.class(BUTTON)
				.aria_expanded(details.get())
				.on_press(move || details.update(|open| *open = !*open)),
			Popover("details", details.get())
				.aria_label("Details")
				.on_dismiss(move || details.set(false))
				.class("bg-white border border-slate-400 p-4 rounded-lg text-slate-900")
				.child(Text("Made in 2026"))
				.child(Button("Copy").class(BUTTON).on_press(move || {
					details.set(false);
					say("copied");
				})),
			Button("Show the hint")
				.id("hint")
				.class(BUTTON)
				.on_press(move || hint.update(|open| *open = !*open)),
			Tooltip("hint", "Saves a copy first", hint.get()),
			Text("End of the page"),
		],
	)
}
