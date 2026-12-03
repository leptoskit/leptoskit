//! The bell: `use_inbox`'s notices, newest first, on every device the
//! person has open at once.
//!
//! A notice can carry an action, which names a mutation and its arguments.
//! A failed tip's notice carries **Retry**, which runs `retry_tip` as the
//! person tapping it.

use huddle_api::RetryTip;
use leptoskit::leptos::prelude::WithValue;
use leptoskit::prelude::*;
use leptoskit_rpc::InboxNotice;

use crate::huddle::Huddle;

#[component]
pub fn Panel(huddle: &Huddle) -> Element {
	let huddle = *huddle;
	let notices = huddle
		.inbox
		.with_value(|inbox| inbox.notices.data())
		.map(|inbox| inbox.notices)
		.unwrap_or_default();
	let empty = notices.is_empty();
	let rows: Fragment = notices
		.into_iter()
		.map(|notice| Row(&huddle, &notice))
		.collect();

	View()
		.class("gap-2 p-4 bg-slate-900")
		.accessibility_label("Notices")
		.child(
			View()
				.class("flex-row items-center gap-2")
				.child(Text("Notices").class("flex-1 text-sm font-semibold"))
				.child(
					Button("Mark all read")
						.class("rounded-lg bg-slate-700 px-3 py-1 text-sm")
						.on_press(move || {
							huddle
								.inbox
								.with_value(leptoskit_rpc::client::InboxHandle::mark_all_read);
						}),
				),
		)
		.children(empty.then(|| {
			Text("Nothing yet. Invites, reminders, and tips report here.")
				.class("text-sm text-slate-400")
		}))
		.children(Fragment::new().with(rows))
}

#[component]
fn Row(huddle: &Huddle, notice: &InboxNotice) -> Element {
	let huddle = *huddle;
	let id = notice.id.clone();
	let action = notice.notice.action.clone().and_then(|action| {
		let retry = action.decode::<RetryTip>()?;
		let label = action.label;
		let id = id.clone();
		Some(
			Button(label)
				.class("rounded-lg bg-indigo-500 px-3 py-1 text-sm font-semibold")
				.on_press(move || {
					huddle.inbox.with_value(|inbox| inbox.mark_read(id.clone()));
					huddle.run(retry.clone());
				}),
		)
	});
	let weight = if notice.read {
		"text-sm"
	} else {
		"text-sm font-bold"
	};

	View()
		.class("flex-row gap-2 items-start rounded-lg bg-slate-800 p-3")
		.child(
			View()
				.class("flex-1 gap-0.5")
				.child(Text(notice.notice.title.clone()).class(weight))
				.children(
					(!notice.notice.body.is_empty())
						.then(|| Text(notice.notice.body.clone()).class("text-sm text-slate-300")),
				),
		)
		.children(Fragment::new().with(action))
		.children((!notice.read).then(|| {
			Button("Read")
				.class("rounded-lg bg-slate-700 px-3 py-1 text-sm")
				.accessibility_label(format!("Mark “{}” read", notice.notice.title))
				.on_press(move || huddle.inbox.with_value(|inbox| inbox.mark_read(id.clone())))
		}))
}
