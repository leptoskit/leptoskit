//! Crashes: the list by status, and one crash whole, with resolve, ignore
//! and delete behind the confirm sheet.

use leptoskit::native::FocusRequest;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit_reactive::GetValue as _;
use leptoskit_reactive::StoredValue;

use crate::BASE;
use crate::components;
use crate::components::Kind;
use crate::components::Tone;
use crate::confirm::Ask;
use crate::confirm::Confirm;
use crate::model::crashes::Crash;
use crate::model::crashes::CrashRow;
use crate::model::crashes::Crashes;
use crate::model::crashes::Status;
use crate::style;

fn row(crash: &CrashRow) -> Element {
	let detail = View()
		.class("flex-row flex-wrap items-center gap-2")
		.child(Text(crash.detail.clone()).class(style::LABEL))
		.children(
			crash
				.reopened
				.then(|| components::status_word(Tone::Bad, "came back")),
		);

	Pressable(crash.title.clone())
		.href(crash.href.clone())
		.class("cursor-pointer rounded-lg hover:bg-[var(--admin-sunken)]")
		.test_id("crash-row")
		.child(
			View()
				.class(
					"flex-row items-center gap-3 border-b border-[var(--admin-line)] px-3 py-2.5",
				)
				.child(
					View()
						.class("min-w-0 flex-1 flex-col gap-0.5")
						.child(
							Text(crash.title.clone())
								.class(style::CODE)
								.class("truncate font-semibold"),
						)
						.child(detail),
				)
				.child(Text(crash.visits.clone()).class(
					"w-24 text-end text-[15px] tabular-nums text-[var(--admin-ink-2)] max-sm:hidden",
				))
				.child(
					Text(crash.last_seen.clone())
						.class("w-32 text-end text-[13px] text-[var(--admin-ink-3)] max-md:hidden"),
				),
		)
}

/// The list's address for `status`.
fn list_href(status: Status) -> String {
	format!("{BASE}/analytics/crashes?status={}", status.slug())
}

/// The crashes with one status.
pub(crate) fn list(crashes: &Crashes) -> Element {
	let tabs: Vec<(String, String, Option<String>)> = Status::ALL
		.iter()
		.map(|status| (status.title().to_owned(), list_href(*status), None))
		.collect();
	let selected = Status::ALL
		.iter()
		.position(|status| *status == crashes.status)
		.unwrap_or_default();
	let mut rows = View()
		.class("flex-col")
		.role(Role::List)
		.test_id("crashes")
		.children(crashes.rows.iter().map(row));

	if crashes.rows.is_empty() {
		rows = rows.child(
			Text(match crashes.status {
				Status::Open => {
					"No open crashes. One appears here once your app reports it, with \
					 client::crashes::init in the browser and report_panics on the server."
				}
				Status::Resolved => "No resolved crashes.",
				Status::Ignored => "No ignored crashes.",
			})
			.class(style::MUTED)
			.class("px-3 py-2"),
		);
	}

	let page = |label: &str, href: &Option<String>| {
		href.as_ref()
			.map(|href| components::link_button(Kind::Secondary, label, href.clone()))
	};
	let pages = View()
		.class("flex-row gap-3")
		.children(page("Previous", &crashes.previous))
		.children(page("Next", &crashes.next));

	View()
		.class("flex-col gap-5")
		.child(components::header(
			"Crashes",
			"what went wrong, grouped by cause, the latest first",
			Vec::new(),
		))
		.child(components::tabs(&tabs, selected))
		.child(
			components::card(crashes.status.title())
				.aside("visits it happened in")
				.child(rows)
				.child(pages)
				.build(),
		)
}

/// What a crash's page can do.
#[derive(Clone, Copy)]
pub(crate) struct Actions {
	id: StoredValue<String>,
	resolve: FocusRequest,
	mark: FocusRequest,
	delete: FocusRequest,
	confirm: Confirm,
	notice: RwSignal<String>,
}

impl Actions {
	pub(crate) fn new(crash: &Crash, confirm: Confirm, notice: RwSignal<String>) -> Self {
		Self {
			id: StoredValue::new(crash.id.clone()),
			resolve: FocusRequest::new(),
			mark: FocusRequest::new(),
			delete: FocusRequest::new(),
			confirm,
			notice,
		}
	}

	/// Asks which version has the fix, then resolves it. The version isn't
	/// filled in: a report can claim one there never was.
	fn resolve(self) {
		let ask = Ask::new(
			"Resolve",
			"It opens again if the version with the fix, or a newer one, crashes the same way.",
		)
		.named("Version with the fix, such as 1.4.0", "");
		self.confirm.ask(ask, Some(self.resolve), move |answer| {
			self.send(
				"status",
				&serde_json::json!({ "status": Status::Resolved, "version": answer.text.trim() }),
			);
		});
	}

	fn mark(self, status: Status) {
		self.send("status", &serde_json::json!({ "status": status }));
	}

	fn delete(self) {
		let ask = Ask::new(
			"Delete",
			"Deletes this crash and its reports for good. If it happens again, it's a new crash.",
		)
		.danger();
		self.confirm.ask(ask, Some(self.delete), move |_| {
			self.send("delete", &serde_json::json!({}));
		});
	}

	/// Posts `body` to one of the crash's actions, then shows where the
	/// answer leads, or why it failed.
	fn send(self, action: &str, body: &serde_json::Value) {
		let path = format!(
			"{BASE}/api/analytics/crashes/{}/{action}",
			self.id.get_value()
		);
		let body = body.to_string();

		crate::spawn(async move {
			let answer = crate::post_json(&path, &body).await;
			let href = answer
				.as_ref()
				.filter(|(ok, _)| *ok)
				.and_then(|(_, data)| data["href"].as_str().map(str::to_owned));

			if let Some(href) = href {
				crate::go(&href);
				return;
			}

			self.notice.set(
				answer
					.and_then(|(_, data)| data["message"].as_str().map(str::to_owned))
					.unwrap_or_else(|| {
						"The admin couldn't change this crash. Nothing changed.".to_owned()
					}),
			);
		});
	}
}

fn buttons(crash: &Crash, actions: Option<Actions>) -> Element {
	let mut row = View().class("flex-row flex-wrap gap-2");

	if crash.status == Status::Open {
		let mut resolve = Button("Resolve")
			.class(Kind::Secondary.class_name())
			.aria_description("Marks it fixed, once you name the version with the fix.")
			.test_id("crash-resolve");

		if let Some(actions) = actions {
			resolve = resolve
				.focus_on(actions.resolve)
				.on_press(move || actions.resolve());
		}

		row = row.child(resolve);
	}

	let (label, next, about) = if crash.status == Status::Open {
		(
			"Ignore",
			Status::Ignored,
			"Keeps counting it, and leaves it out of the open crashes.",
		)
	} else {
		(
			"Open again",
			Status::Open,
			"Puts it back with the open crashes.",
		)
	};
	let mut mark = Button(label)
		.class(Kind::Secondary.class_name())
		.aria_description(about)
		.test_id("crash-mark");
	let mut delete = Button("Delete")
		.class(Kind::Danger.class_name())
		.aria_description("Deletes this crash and its reports for good.")
		.test_id("crash-delete");

	if let Some(actions) = actions {
		mark = mark
			.focus_on(actions.mark)
			.on_press(move || actions.mark(next));
		delete = delete
			.focus_on(actions.delete)
			.on_press(move || actions.delete());
	}

	row.child(mark).child(delete)
}

/// One crash.
pub(crate) fn crash(crash: &Crash, actions: Option<Actions>) -> Element {
	let facts = View()
		.class("flex-col")
		.test_id("crash-facts")
		.children(crash.facts.iter().map(|(name, value)| {
			View()
				.class("flex-row gap-3 border-b border-[var(--admin-line)] py-1.5")
				.child(
					Text(name.clone())
						.class("w-32 shrink-0")
						.class(style::LABEL),
				)
				.child(
					Text(value.clone()).class("min-w-0 flex-1 text-[15px] text-[var(--admin-ink)]"),
				)
		}));
	let mut frames = View()
		.class("flex-col overflow-x-scroll")
		.test_id("crash-frames")
		.children(crash.frames.iter().map(|frame| {
			View()
				.class("flex-row items-center gap-3 border-b border-[var(--admin-line)] py-1.5")
				.child(
					Text(frame.name.clone())
						.class(style::CODE)
						.class("shrink-0"),
				)
				.child(Text(frame.place.clone()).class(style::LABEL))
		}));

	if crash.frames.is_empty() {
		frames = frames.child(
			Text("The report has no stack. A server's says only which line panicked.")
				.class(style::MUTED),
		);
	}

	let reports =
		View()
			.class("flex-col")
			.test_id("crash-reports")
			.children(crash.reports.iter().map(|report| {
				View()
					.class("flex-row items-start gap-3 border-b border-[var(--admin-line)] py-2")
					.child(
						Text(report.when.clone()).class(
							"w-32 shrink-0 text-[13px] tabular-nums text-[var(--admin-ink-3)]",
						),
					)
					.child(
						Text(report.line.clone())
							.class("min-w-0 flex-1 text-[13px] text-[var(--admin-ink-2)]"),
					)
					.children(
						report
							.times
							.as_ref()
							.map(|times| Text(times.clone()).class(style::LABEL)),
					)
			}));
	let profile = View()
		.class("flex-row flex-wrap items-center gap-4")
		.child(
			View()
				.class("min-w-[14rem] flex-1 flex-col gap-1 max-sm:basis-full")
				.child(
					Heading(1, crash.title.clone())
						.class(style::PAGE_TITLE)
						.class("truncate"),
				)
				.child(Text(crash.summary.clone()).class(style::SECONDARY)),
		)
		.child(buttons(crash, actions));

	View()
		.class("flex-col gap-5")
		.child(components::link("← Crashes", list_href(crash.status)))
		.child(profile)
		.child(
			View()
				.class("grid grid-cols-3 gap-4 max-lg:grid-cols-1")
				.test_id("grid-main")
				.child(
					View()
						.class("col-span-2 flex-col gap-4 max-lg:col-span-1")
						.child(
							components::card("Stack")
								.aside("the newest report, innermost first")
								.child(frames)
								.build(),
						)
						.child(
							components::card("Reports")
								.aside("newest first")
								.child(reports)
								.build(),
						),
				)
				.child(
					components::card("About")
						.workings("crash", "crash_issues")
						.child(facts)
						.build(),
				),
		)
}
