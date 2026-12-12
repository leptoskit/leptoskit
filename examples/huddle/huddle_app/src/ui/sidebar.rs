//! The channels you're in, with what's unread, and starting a new one.
//!
//! The list is the live `channels` query. A private channel appears here
//! the moment its creator adds you, and vanishes when they take you out,
//! because the table's policy, which asks about memberships, decides what
//! the query returns.

use leptoskit::prelude::*;

use crate::huddle::Huddle;

#[component]
pub fn Panel(huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let open = huddle.selected.get();
	let channels = huddle.channels.data().unwrap_or_default();
	let rows: Fragment = channels
		.into_iter()
		.map(|card| {
			let id = card.id;
			let selected = id == open;
			let label = match card.unread {
				0 => format!("#{}", card.name),
				unread => format!("#{} ({unread})", card.name),
			};
			let spoken = match card.unread {
				0 => format!("{}, channel", card.name),
				1 => format!("{}, channel, 1 unread", card.name),
				unread => format!("{}, channel, {unread} unread", card.name),
			};

			Button(label)
				.class("min-h-11 max-w-full rounded-lg px-3 py-2 text-sm text-start")
				.class(if selected {
					"bg-indigo-600 font-semibold"
				} else if card.unread > 0 {
					"bg-slate-800 font-bold hover:bg-slate-700"
				} else {
					"text-slate-300 hover:bg-slate-800"
				})
				.accessibility_label(spoken)
				.aria_pressed(selected)
				.test_id(format!("channel-{}", card.name))
				.on_press(move || huddle.selected.set(id))
		})
		.collect();
	let name = huddle.new_channel.get();

	View()
		.class("gap-2 p-3 sm:p-4 bg-slate-900 lg:w-72 lg:gap-4")
		.child(Heading(2, "CHANNELS").class("text-xs tracking-widest font-semibold text-slate-300"))
		.child(
			View()
				.class("gap-1 flex-row flex-wrap lg:flex-col lg:flex-nowrap")
				.children(Fragment::new().with(rows)),
		)
		.child(
			View()
				.class("gap-2 sm:flex-row lg:flex-col lg:pt-4 lg:border-t lg:border-slate-700")
				.child(
					TextInput()
						.class(super::INPUT)
						.class("sm:flex-1 lg:flex-none")
						.value(name.clone())
						.placeholder("new-channel")
						.accessibility_label("New channel name")
						.on_change(move |text: &str| huddle.new_channel.set(text.to_owned())),
				)
				.child(
					View()
						.class("flex-row gap-2")
						.child(
							Button("Create")
								.class(super::BUTTON)
								.class("flex-auto")
								.enabled(!name.trim().is_empty())
								.on_press(move || create(&huddle, false)),
						)
						.child(
							Button("Create private")
								.class(super::BUTTON)
								.class("flex-auto")
								.enabled(!name.trim().is_empty())
								.accessibility_label("Create a private channel")
								.on_press(move || create(&huddle, true)),
						),
				),
		)
}

fn create(huddle: &Huddle, private: bool) {
	let huddle = *huddle;
	let name = huddle.new_channel.get_untracked();
	huddle.new_channel.set(String::new());
	huddle.run(huddle_api::CreateChannel {
		name,
		private,
		members: Vec::new(),
	});
}
