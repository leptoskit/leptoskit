//! The signed-in screens, built over [`Huddle`]'s queries.
//!
//! Wide screens put the sidebar beside the channel; phones stack them.
//! Every control has a label a screen reader says, and the status lines
//! (typing, sending, a job's progress) are live regions.

mod activity;
mod bell;
mod board;
mod chat;
mod sidebar;

use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::reactive::WithValue;

use crate::Shell;
use crate::huddle::Huddle;
use crate::huddle::Tab;

const ACTION: &str = "min-h-11 rounded-lg bg-indigo-600 hover:bg-indigo-700 active:bg-indigo-800 \
	 px-4 py-2 text-white font-semibold";
const BUTTON: &str =
	"min-h-11 rounded-lg bg-slate-700 hover:bg-slate-600 px-3 py-2 text-sm font-semibold";
const INPUT: &str = "min-w-0 min-h-11 rounded-lg border border-slate-500 \
	 focus-visible:border-indigo-300 bg-slate-800 px-3 py-2 text-base";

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
		.class("w-8 h-8 rounded-full bg-indigo-600 items-center justify-center")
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

	ScrollView()
		.class("h-screen bg-slate-950 text-base text-white")
		.child(
			View()
				.class("w-full max-w-[1440px] min-h-screen lg:h-screen self-center")
				.child(TopBar(&shell, &huddle))
				.children(
					huddle
						.show_inbox
						.get()
						.then(|| bell::Panel::builder().huddle(&huddle).build()),
				)
				.child(
					View()
						.class("grow lg:flex-1 lg:flex-row")
						.child(sidebar::Panel::builder().huddle(&huddle).build())
						.child(
							View()
								.class("grow lg:flex-1 min-w-0 p-3 sm:p-5 xl:p-6 gap-4")
								.child(ChannelHeader(&huddle))
								.child(body),
						),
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
		.class(
			"flex-row flex-wrap items-center gap-2 sm:gap-3 px-3 sm:px-5 py-3 \
			 bg-slate-900 border-b border-slate-700",
		)
		.child(Text("Huddle").class("text-xl font-bold tracking-tight text-indigo-300"))
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-1 grow max-w-full")
				.accessibility_label(format!("{count} here now"))
				.children(
					here.iter()
						.map(|person| Avatar(&person.name))
						.collect::<Fragment>(),
				),
		)
		.child(
			Button(bell)
				.class(BUTTON)
				.accessibility_label(if unread == 0 {
					"Notices, none unread".to_owned()
				} else {
					format!("Notices, {unread} unread")
				})
				.aria_expanded(huddle.show_inbox.get())
				.test_id("bell")
				.on_press(move || huddle.show_inbox.update(|open| *open = !*open)),
		)
		.child(
			View()
				.class("flex-row max-w-full items-center gap-2")
				.child(Text(me).class("shrink text-sm text-slate-300"))
				.child(
					Button("Sign out")
						.class(BUTTON)
						.on_press(move || sign_in.sign_out()),
				),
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
			.class("min-h-11 max-sm:flex-1 rounded-lg px-3 py-2 text-sm font-semibold")
			.class(if tab == which {
				"bg-indigo-600"
			} else {
				"bg-slate-800 hover:bg-slate-700"
			})
			.aria_pressed(tab == which)
			.on_press(move || huddle.tab.set(which))
	};

	let summarizing = huddle.summarize.is_pending();

	View()
		.class("gap-2")
		.child(
			View()
				.class("gap-3 sm:flex-row sm:flex-wrap sm:items-center sm:justify-between")
				.child(
					View()
						.class("flex-row flex-wrap items-center gap-2 max-w-full")
						.child(
							Heading(1, format!("#{}", channel.name))
								.class("max-w-full text-2xl sm:text-3xl tracking-tight font-bold"),
						)
						.children(channel.private.then(|| {
							Text("Private").class("text-xs rounded-lg bg-slate-700 px-2 py-0.5")
						})),
				)
				.child(
					View()
						.class("flex-row gap-1")
						.child(tab_button("Chat", Tab::Chat))
						.child(tab_button("Board", Tab::Board))
						.child(tab_button("Activity", Tab::Activity)),
				),
		)
		.child(
			View()
				.class("gap-2 items-start sm:flex-row sm:items-center")
				.child(
					Button(if summarizing {
						"Summarizing…"
					} else {
						"Summarize this channel"
					})
					.class(
						"min-h-11 rounded-lg px-3 py-2 text-sm font-medium text-indigo-200 \
						 bg-slate-900 hover:bg-slate-800",
					)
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
						.class("sm:flex-1 text-sm leading-normal text-slate-300")
						.accessibility_label("Pinned summary")
				})),
		)
		.children(huddle.problem.get().map(|problem| {
			View()
				.role(Role::Alert)
				.child(Text(problem).class("text-sm text-rose-300"))
		}))
}
