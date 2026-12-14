//! A channel's messages, who's typing, and the composer.
//!
//! A message you send shows at once, greyed, and turns solid when the live
//! list holds the server's row with the same key: you read your own write,
//! and nothing flickers back. If it fails, it stays greyed with **Retry**,
//! which sends the same key again, so it's stored once however many times
//! it reaches the server.

use leptoskit::native::Role;
use leptoskit::prelude::*;

use crate::huddle::Huddle;
use crate::huddle::Pending;
use crate::ui::Avatar;

#[component]
pub fn Panel(huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let messages = huddle.messages.data().unwrap_or_default();
	let pending = huddle.pending_here(&messages);
	let channel = huddle
		.open_channel()
		.map(|card| card.name)
		.unwrap_or_default();
	let draft = huddle.draft.get();
	let typing = huddle.room.typing_line();
	let empty = messages.is_empty() && pending.is_empty();
	let rows: Fragment = messages
		.into_iter()
		.map(|message| {
			View()
				.class("flex-row gap-3 items-start")
				.child(Avatar::builder().name(&message.author).build())
				.child(
					View()
						.class("flex-1 min-w-0 gap-0.5")
						.child(Text(message.author).class("text-sm font-semibold text-indigo-200"))
						.child(Text(message.body).class("text-base leading-normal")),
				)
		})
		.collect();

	let waiting: Fragment = pending
		.into_iter()
		.map(|message| PendingRow(&huddle, message))
		.collect();

	View()
		.class("flex-1 gap-2")
		.child(
			ScrollView()
				.class("flex-1 min-h-52 sm:min-h-80 rounded-xl bg-slate-900 p-3 sm:p-5")
				.child(
					View()
						.class("gap-4")
						.children(
							empty.then(|| {
								Text("No messages yet. Say hello.").class("text-slate-400")
							}),
						)
						.children(Fragment::new().with(rows).with(waiting)),
				),
		)
		.child(
			View()
				.role(Role::Status)
				.child(Text(typing.unwrap_or_default()).class("text-sm text-slate-300 min-h-5")),
		)
		.child(
			View()
				.class("flex-row gap-2")
				.child(
					TextInput()
						.class(super::INPUT)
						.class("flex-1")
						.value(draft.clone())
						.placeholder(format!("Message #{channel}"))
						.accessibility_label(format!("Message #{channel}"))
						.test_id("composer")
						.on_change(move |text: &str| {
							huddle.draft.set(text.to_owned());

							if text.is_empty() {
								huddle.room.stopped_typing();
							} else {
								huddle.room.typing();
							}
						}),
				)
				.child(
					Button("Send")
						.class(super::ACTION)
						.enabled(!draft.trim().is_empty())
						.test_id("send")
						.on_press(move || huddle.send()),
				),
		)
}

/// A message on its way, greyed: *Sending…*, or *Not sent* with Retry.
#[component]
fn PendingRow(huddle: &Huddle, message: Pending) -> Element {
	let huddle = *huddle;
	let key = message.client_key.clone();
	let state = if message.failed {
		"Not sent"
	} else {
		"Sending…"
	};

	View()
		.class("flex-row gap-3 items-start")
		.aria_busy(!message.failed)
		.child(Avatar(
			&huddle
				.me
				.data()
				.flatten()
				.map(|me| me.name)
				.unwrap_or_default(),
		))
		.child(
			View()
				.class("flex-1 min-w-0 gap-0.5")
				.child(
					Text(state)
						.class("text-sm font-semibold")
						.class(if message.failed {
							"text-rose-300"
						} else {
							"text-slate-300"
						}),
				)
				.child(Text(message.body).class("text-base leading-normal text-slate-300")),
		)
		.children(message.failed.then(|| {
			Button("Retry")
				.class(super::BUTTON)
				.accessibility_label("Send this message again")
				.on_press(move || huddle.resend(&key))
		}))
}
