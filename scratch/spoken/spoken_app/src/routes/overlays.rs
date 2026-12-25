//! `/overlays`: things that open over the page.

use std::time::Duration;

use leptoskit::aria::Dialog;
use leptoskit::aria::Menu;
use leptoskit::components::toast::ToastOptions;
use leptoskit::components::toast::ToastViewport;
use leptoskit::components::toast::Toaster;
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
	let toaster = remember(Toaster::new);
	let show = move |failed: bool| {
		toaster.update(|toaster| {
			if failed {
				toaster.error("Could not save", ToastOptions::new());
			} else {
				toaster.success("Saved", ToastOptions::new().description("In your notes"));
			}
		});
		run(toaster);
	};

	let dialog = Dialog::new("discard", "Discard the draft?").description("This cannot be undone.");
	let menu = Menu::new("account", menu_open.get())
		.button(Button("Account").class(BUTTON))
		.item("Profile", move || say("profile"))
		.item("Sign out", move || say("sign out"))
		.list_class("w-48 rounded-lg border border-slate-400 bg-white p-1")
		.item_class("rounded px-3 py-2 focus-visible:bg-sky-100 text-slate-900")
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
			Tooltip("hint", "Saves a copy first", hint.get()).on_dismiss(move || hint.set(false)),
			Button("Show a toast")
				.class(BUTTON)
				.on_press(move || show(false)),
			Button("Show an error toast")
				.class(BUTTON)
				.on_press(move || show(true)),
			ToastViewport(
				&toaster.with(|toaster| toaster.state().clone()),
				std::sync::Arc::new(move |id: String| {
					toaster.update(|toaster| toaster.dismiss(Some(&id), false));
					run(toaster);
				}),
				std::sync::Arc::new(move |id: String, secondary: bool| {
					toaster.update(|toaster| toaster.act(&id, secondary));
					run(toaster);
				}),
			),
			Text("End of the page"),
		],
	)
}

/// Opens and closes the toasts in time, until all of them wait for the user.
fn run(toaster: RwSignal<Toaster>) {
	leptoskit::reactive::spawn_local(async move {
		loop {
			let now = Duration::from_millis(leptoskit::query::now_ms());
			let Some(Some(wait)) = toaster.try_update(|toaster| toaster.poll_at(now)) else {
				break;
			};
			leptoskit::query::sleep(wait).await;
		}
	});
}
