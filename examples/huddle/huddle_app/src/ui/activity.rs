//! Slow work that reports back: invitations, reminders, tips, and who's in
//! the channel.
//!
//! Each button runs a mutation that writes a row and enqueues a job in the
//! same transaction, then returns. The job updates the row as it goes, and
//! the row is in a live table, so *Sending…* turns into *Email sent* and
//! *Pending* into *Confirmed* (or *Failed*, with **Retry**) on every screen
//! showing it, without a refresh.

use huddle_api::Person;
use huddle_api::TipView;
use leptoskit::leptos::prelude::Get;
use leptoskit::leptos::prelude::GetUntracked;
use leptoskit::leptos::prelude::Set;
use leptoskit::native::Role;
use leptoskit::prelude::*;

use crate::huddle::Huddle;

const BUTTON: &str = "rounded-lg bg-slate-700 px-3 py-2 text-sm font-semibold";

#[component]
fn Section(title: &'static str, body: Element) -> Element {
	View()
		.class("gap-2 rounded-xl bg-slate-900 p-4")
		.accessibility_label(title)
		.child(Text(title).class("text-sm font-semibold text-slate-300"))
		.children(Fragment::new().with(body))
}

#[component]
pub fn Panel(huddle: &Huddle) -> Element {
	let huddle = *huddle;
	ScrollView().class("flex-1").child(
		View()
			.class("gap-3")
			.child(Section("Invite by email", Invites(&huddle)))
			.child(Section("Remind me", Reminder(&huddle)))
			.child(Section("Tip a teammate", Tips(&huddle)))
			.child(Section("People in this channel", People(&huddle))),
	)
}

#[component]
fn Invites(huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let email = huddle.invite_email.get();
	let rows: Fragment = huddle
		.invites
		.data()
		.unwrap_or_default()
		.into_iter()
		.map(|invite| {
			let status = match invite.status.as_str() {
				"sending" => "Sending…",
				"sent" => "Email sent",
				_ => "Couldn't send",
			};

			View()
				.class("flex-row gap-2 items-center")
				.child(Text(invite.email).class("flex-1 text-sm"))
				.child(
					View()
						.role(Role::Status)
						.child(Text(status).class("text-sm text-slate-300")),
				)
		})
		.collect();

	View()
		.class("gap-2")
		.child(
			View()
				.class("flex-row gap-2")
				.child(
					TextInput()
						.class("flex-1 rounded-lg bg-slate-800 px-3 py-2 text-base")
						.value(email.clone())
						.placeholder("name@example.com")
						.accessibility_label("Email address to invite")
						.on_change(move |text: &str| huddle.invite_email.set(text.to_owned())),
				)
				.child(
					Button("Invite")
						.class(BUTTON)
						.enabled(email.contains('@'))
						.on_press(move || {
							let email = huddle.invite_email.get_untracked();
							huddle.invite_email.set(String::new());
							huddle.run(huddle_api::Invite {
								channel: huddle.selected.get_untracked(),
								email,
							});
						}),
				),
		)
		.children(Fragment::new().with(rows))
		.child(
			Text("In development the email lands at /_leptoskit/mail on the server.")
				.class("text-xs text-slate-400"),
		)
}

#[component]
fn Reminder(huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let pending = huddle.reminder.is_pending();
	let set = huddle.reminder.data().is_some();
	let status = if pending {
		"Setting a reminder…"
	} else if set {
		"Reminder set: it arrives in Notices in 10 minutes, on every device."
	} else {
		"A notice about this channel, in 10 minutes."
	};

	View()
		.class("flex-row gap-2 items-center")
		.child(
			Button("Remind me in 10 minutes")
				.class(BUTTON)
				.enabled(!pending)
				.on_press(move || {
					huddle.reminder.mutate(huddle_api::RemindMe {
						channel: huddle.selected.get_untracked(),
						minutes: 10,
					});
				}),
		)
		.child(
			View()
				.role(Role::Status)
				.class("flex-1")
				.child(Text(status).class("text-sm text-slate-300")),
		)
}

fn tip_status(tip: &TipView) -> String {
	match tip.status.as_str() {
		"pending" => "Pending".to_owned(),
		"submitted" => "Submitted, waiting for confirmation".to_owned(),
		"confirmed" => "Confirmed".to_owned(),
		_ => format!("Failed: {}", tip.reason.clone().unwrap_or_default()),
	}
}

#[component]
fn Tips(huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let me = huddle.my_id();
	let amount = huddle.tip_amount.get();
	let coins: i64 = amount.trim().parse().unwrap_or(0);
	let teammates: Fragment = huddle
		.members
		.data()
		.unwrap_or_default()
		.into_iter()
		.filter(|person| Some(person.id) != me)
		.map(|person| {
			let to = person.id;
			Button(format!("Tip {}", person.name))
				.class(BUTTON)
				.enabled((1..=1000).contains(&coins))
				.accessibility_label(format!("Tip {} {coins} coins", person.name))
				.on_press(move || huddle.run(huddle_api::SendTip { to, amount: coins }))
		})
		.collect();
	let rows: Fragment = huddle
		.tips
		.data()
		.unwrap_or_default()
		.into_iter()
		.map(|tip| {
			let sent = Some(tip.from_id) == me;
			let line = if sent {
				format!("{} coins to {}", tip.amount, tip.to)
			} else {
				format!("{} coins from {}", tip.amount, tip.from)
			};

			let id = tip.id;
			let retry = (sent && tip.status == "failed").then(|| {
				Button("Retry")
					.class(BUTTON)
					.accessibility_label(format!("Retry the tip to {}", tip.to))
					.on_press(move || huddle.run(huddle_api::RetryTip { tip: id }))
			});
			View()
				.class("flex-row gap-2 items-center flex-wrap")
				.child(Text(line).class("flex-1 text-sm"))
				.child(
					View()
						.role(Role::Status)
						.child(Text(tip_status(&tip)).class("text-sm text-slate-300")),
				)
				.children(Fragment::new().with(retry))
		})
		.collect();

	View()
		.class("gap-2")
		.child(
			Text("Coins are pretend, and settle through a simulated service inside the server: it takes a couple of seconds and declines some tips, so you can see each state.")
				.class("text-xs text-slate-400"),
		)
		.child(
			View()
				.class("flex-row gap-2 items-center flex-wrap")
				.child(
					TextInput()
						.class("w-16 rounded-lg bg-slate-800 px-3 py-2 text-base")
						.value(amount.clone())
						.accessibility_label("Coins to tip")
						.on_change(move |text: &str| huddle.tip_amount.set(text.to_owned())),
				)
				.children(Fragment::new().with(teammates)),
		)
		.children(Fragment::new().with(rows))
}

#[component]
fn People(huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let owned = huddle.open_channel().is_some_and(|card| card.owned);
	let me = huddle.me.data().flatten();
	let admin = me.as_ref().is_some_and(|me| me.is_admin);
	let my_id = me.map(|me| me.id);
	let members = huddle.members.data().unwrap_or_default();
	let everyone = huddle.people.data().unwrap_or_default();
	let channel = huddle.selected.get();

	let rows: Fragment = everyone
		.into_iter()
		.filter(|person| owned || members.iter().any(|member| member.id == person.id))
		.map(|person: Person| {
			let user = person.id;
			let member = members.iter().any(|member| member.id == user);
			let mine = Some(user) == my_id;
			let membership = (owned && !mine).then(|| {
				if member {
					Button("Remove")
						.class(BUTTON)
						.accessibility_label(format!("Remove {} from this channel", person.name))
						.on_press(move || huddle.run(huddle_api::RemoveMember { channel, user }))
				} else {
					Button("Add")
						.class(BUTTON)
						.accessibility_label(format!("Add {} to this channel", person.name))
						.on_press(move || huddle.run(huddle_api::AddMember { channel, user }))
				}
			});
			let sign_out = (admin && !mine).then(|| {
				Button("Sign out everywhere")
					.class("rounded-lg bg-rose-700 px-3 py-2 text-sm font-semibold")
					.accessibility_label(format!("Sign {} out everywhere", person.name))
					.on_press(move || {
						huddle
							.sign_out_everywhere
							.mutate(huddle_api::SignOutEverywhere { user });
					})
			});
			View()
				.class("flex-row gap-2 items-center flex-wrap")
				.child(
					crate::ui::Avatar::builder()
						.name(&person.name)
						.build()
						.into_view(),
				)
				.child(
					Text(if member {
						person.name.clone()
					} else {
						format!("{} (not in this channel)", person.name)
					})
					.class("flex-1 text-sm"),
				)
				.children(Fragment::new().with(membership).with(sign_out))
		})
		.collect();

	View()
		.class("gap-2")
		.children(owned.then(|| {
			Text("You made this channel, so you decide who's in it. Someone you add sees it in their sidebar at once; someone you remove stops seeing it.")
				.class("text-xs text-slate-400")
		}))
		.children(Fragment::new().with(rows))
}
