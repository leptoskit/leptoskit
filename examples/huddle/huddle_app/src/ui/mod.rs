//! The signed-in screens, as `view!` markup over [`Huddle`]'s queries.
//!
//! Wide screens put the sidebar beside the channel; phones stack them.
//! Every control has a label a screen reader says, and the status lines
//! (typing, sending, a job's progress) are live regions.

mod activity;
mod bell;
mod board;
mod chat;
mod sidebar;

use leptoskit::leptos::prelude::Get;
use leptoskit::leptos::prelude::GetUntracked;
use leptoskit::leptos::prelude::Set;
use leptoskit::leptos::prelude::Update;
use leptoskit::leptos::prelude::WithValue;
use leptoskit::native::Role;
use leptoskit::prelude::*;

use crate::Shell;
use crate::huddle::Huddle;
use crate::huddle::Tab;

/// A small round badge with someone's initials.
#[component]
pub fn Avatar(name: &str) -> Element {
	let initials: String = name
		.split_whitespace()
		.filter_map(|word| word.chars().next())
		.take(2)
		.flat_map(char::to_uppercase)
		.collect();

	View()
		.class("w-8 h-8 rounded-[16px] bg-indigo-500 items-center justify-center")
		.accessibility_label(name.to_owned())
		.child(Text(initials).class("text-xs font-semibold text-white"))
}

/// The whole signed-in interface.
#[component]
pub fn Screen(shell: &Shell, huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let shell = *shell;

	let body = match huddle.tab.get() {
		Tab::Chat => chat::Panel::builder().huddle(&huddle).build(),
		Tab::Board => board::Panel::builder().huddle(&huddle).build(),
		Tab::Activity => activity::Panel::builder().huddle(&huddle).build(),
	};

	View()
		.class("min-h-screen bg-slate-950 text-white")
		.child(TopBar(&shell, &huddle))
		.children(
			huddle
				.show_inbox
				.get()
				.then(|| bell::Panel::builder().huddle(&huddle).build()),
		)
		.child(
			View()
				.class("flex-1 flex-col lg:flex-row")
				.child(
					sidebar::Panel::builder()
						.huddle(&huddle)
						.build()
						.into_view(),
				)
				.child(
					View()
						.class("flex-1 min-w-0 p-4 gap-3")
						.child(ChannelHeader(&huddle))
						.children(Fragment::new().with(body)),
				),
		)
}

/// The app's name, who's in the open channel right now, the bell, and the
/// signed-in person.
#[component]
fn TopBar(shell: &Shell, huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let shell = *shell;
	let here = huddle.room.here();
	let count = here.len();
	let unread = huddle
		.inbox
		.with_value(leptoskit_rpc::client::InboxHandle::unread);
	let bell = if unread == 0 {
		"Notices".to_owned()
	} else {
		format!("Notices ({unread})")
	};

	let me = huddle
		.me
		.data()
		.flatten()
		.map(|me| me.name)
		.unwrap_or_default();
	let sign_in = shell.sign_in;

	View()
		.class("flex-row items-center gap-3 px-4 py-3 bg-slate-900")
		.child(Text("Huddle").class("text-xl font-bold"))
		.child(
			View()
				.class("flex-row items-center gap-1 flex-1")
				.accessibility_label(format!("{count} here now"))
				.children(
					here.iter()
						.map(|person| Avatar(&person.name))
						.collect::<Fragment>(),
				),
		)
		.child(
			Button(bell)
				.class("rounded-lg bg-slate-700 px-3 py-2 text-sm font-semibold")
				.accessibility_label(if unread == 0 {
					"Notices, none unread".to_owned()
				} else {
					format!("Notices, {unread} unread")
				})
				.aria_expanded(huddle.show_inbox.get())
				.test_id("bell")
				.on_press(move || huddle.show_inbox.update(|open| *open = !*open)),
		)
		.child(Text(me).class("text-sm text-slate-300"))
		.child(
			Button("Sign out")
				.class("rounded-lg bg-slate-700 px-3 py-2 text-sm font-semibold")
				.on_press(move || sign_in.sign_out()),
		)
}

/// `#general`, its pinned summary, and the tabs.
#[component]
fn ChannelHeader(huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let Some(channel) = huddle.open_channel() else {
		return View()
			.role(Role::Status)
			.child(Text("Loading your channels…").class("text-slate-300"));
	};
	let tab = huddle.tab.get();
	let tab_button = move |label: &'static str, which: Tab| {
		Button(label)
			.class(if tab == which {
				"rounded-lg bg-indigo-500 px-3 py-2 text-sm font-semibold"
			} else {
				"rounded-lg bg-slate-800 px-3 py-2 text-sm font-semibold"
			})
			.aria_pressed(tab == which)
			.on_press(move || huddle.tab.set(which))
	};
	let summarizing = huddle.summarize.is_pending();

	View()
		.class("gap-2")
		.child(
			View()
				.class("flex-row items-center gap-3 flex-wrap")
				.child(Text(format!("#{}", channel.name)).class("text-2xl font-bold"))
				.children(
					channel.private.then(|| {
						Text("Private").class("text-xs rounded-lg bg-slate-700 px-2 py-0.5")
					}),
				)
				.child(View().class("flex-1"))
				.child(tab_button("Chat", Tab::Chat))
				.child(tab_button("Board", Tab::Board))
				.child(tab_button("Activity", Tab::Activity)),
		)
		.child(
			View()
				.class("flex-row items-center gap-2 flex-wrap")
				.child(
					Button(if summarizing {
						"Summarizing…"
					} else {
						"Summarize this channel"
					})
					.class("rounded-lg bg-slate-800 px-3 py-2 text-sm")
					.enabled(!summarizing)
					.aria_busy(summarizing)
					.on_press(move || {
						huddle.summarize.mutate(huddle_api::SummarizeChannel {
							channel: huddle.selected.get_untracked(),
						});
					}),
				)
				.children(channel.summary.map(|summary| {
					Text(summary)
						.class("flex-1 text-sm text-slate-300")
						.accessibility_label("Pinned summary")
				})),
		)
		.children(huddle.problem.get().map(|problem| {
			View()
				.role(Role::Alert)
				.child(Text(problem).class("text-sm text-rose-300"))
		}))
}
