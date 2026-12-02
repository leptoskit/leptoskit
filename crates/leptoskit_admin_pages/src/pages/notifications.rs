//! The Messaging area: the send list with its four figures, one send's
//! results, and the audiences a send is addressed to. Each reads the
//! notifications service, or says what to set when the admin isn't
//! connected to it.

use leptoskit::prelude::*;

use crate::analytics::draw;
use crate::analytics::format;
use crate::components;
use crate::components::Tone;
use crate::confirm::Ask;
use crate::confirm::Confirm;
use crate::model::notifications::Audience;
use crate::model::notifications::Audiences;
use crate::model::notifications::Catalogue;
use crate::model::notifications::Figure;
use crate::model::notifications::Figures;
use crate::model::notifications::Ledger;
use crate::model::notifications::Listing;
use crate::model::notifications::Notifications;
use crate::model::notifications::Results;
use crate::model::notifications::SendList;
use crate::model::notifications::SendRow;
use crate::model::notifications::Sent;
use crate::model::notifications::Source;
use crate::model::notifications::State;
use crate::model::notifications::Tab;
use crate::style;

/// What connects the admin to the notifications service.
const CONNECT: &str = r"# Wherever the admin runs: the main site's notifications service,
# at an address the admin can reach, and the token its server uses.
export LEPTOSKIT_SERVICE_NOTIFICATIONS_URL=http://127.0.0.1:3120
export LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN=…   # the same token as the site's server
lk admin serve --main-site https://notes.example";

/// How the app's server sends: every send it makes is listed here.
const FIRST_SEND: &str = "use leptoskit_notifications::SendSpec;
use leptoskit_notifications::SendTarget;
use leptoskit_rpc::client::call_as_app;

call_as_app(leptoskit_notifications::Send {
    idempotency_key: format!(\"invoice-paid-{invoice_id}\"),
    spec: SendSpec {
        category: \"billing\".into(),
        title: \"Invoice paid\".into(),
        ..SendSpec::default()
    },
    target: SendTarget::Topic(\"billing\".into()),
    validate_only: false,
})
.await?;";

/// How the app's server saves a draft, until the admin writes them.
const FIRST_DRAFT: &str = "use leptoskit_notifications::campaign::CampaignDraft;
use leptoskit_notifications::campaign::CreateCampaign;
use leptoskit_rpc::client::call_as_app;

call_as_app(CreateCampaign {
    draft: CampaignDraft {
        name: \"Spring sale\".into(),
        ..CampaignDraft::default()
    },
    by: \"ada@example.com\".into(),
})
.await?;";

/// The page's heading, the same on every state.
fn heading() -> Element {
	components::header(
		"Notifications",
		"What your app sends: to an inbox on every device, and as a push where the person has one.",
		Vec::new(),
	)
}

/// What a Messaging page shows before it's connected, when the service
/// doesn't answer, or when what it names doesn't exist; `None` once there
/// is something to show.
pub(crate) fn unready<T>(state: &State<T>, header: Element) -> Option<Element> {
	match state {
		State::NotConfigured => {
			Some(
				View()
					.class("flex-col gap-5")
					.test_id("notifications-not-configured")
					.child(header)
					.child(components::empty_state(
						"Connect the admin to your notifications",
						"The admin is its own app, so it reads your site's notifications the way \
						 your site's server does: from the notifications service, signed with the \
						 service's token. It hasn't been given either yet. Set both where the \
						 admin runs, then reload:",
						Some((CONNECT, "shell")),
						"The token is the app's: with it the admin can send to anyone, so keep it \
						 in the admin's environment, never in a page. AdminBuilder::notifications \
						 does the same from Rust.",
					)),
			)
		}
		State::Unreachable(failure) => {
			Some(
				View()
					.class("flex-col gap-5")
					.test_id("notifications-unreachable")
					.child(header)
					.child(
						components::card("The notifications service didn't answer")
							.child(components::status_word(Tone::Bad, "Not connected"))
							.child(Text(failure.clone()).class(style::BODY))
							.child(
								Text(
									"Nothing on this page is guessed, so it shows nothing until \
									 the service answers. Reload once it's back.",
								)
								.class(style::MUTED),
							)
							.build(),
					),
			)
		}
		State::Missing(message) => {
			Some(
				View()
					.class("flex-col gap-5")
					.test_id("notifications-missing")
					.child(header)
					.child(
						components::card("Not found")
							.child(Text(format!("The service says {message}.")).class(style::BODY))
							.child(components::link(
								"Back to notifications",
								format!("{}/notifications", crate::BASE),
							))
							.build(),
					),
			)
		}
		State::Connected(_) => None,
	}
}

/// What the send list's rows and its header can do: start a draft, copy
/// a campaign or a send, and archive a draft.
#[derive(Clone, Copy)]
pub(crate) struct RowActions {
	confirm: Confirm,
	notice: RwSignal<String>,
	busy: RwSignal<bool>,
}

impl RowActions {
	pub(crate) fn new(confirm: Confirm, notice: RwSignal<String>) -> Self {
		Self {
			confirm,
			notice,
			busy: RwSignal::new(false),
		}
	}

	/// Runs `call`, which answers where to go next, and goes there, or
	/// says why it couldn't.
	fn go_with(
		self,
		failed: &'static str,
		call: impl Future<Output = Result<String, String>> + 'static,
	) {
		if self.busy.get_untracked() {
			return;
		}

		self.busy.set(true);
		crate::spawn(async move {
			match call.await {
				Ok(href) => crate::go(&href),
				Err(why) => {
					self.busy.set(false);
					self.notice.set(format!("{failed} {why}"));
				}
			}
		});
	}

	/// Starts a new draft and opens it.
	fn write(self) {
		self.go_with(
			"The admin couldn't start a draft:",
			send(crate::ops::ComposeNew { audience: None }),
		);
	}

	/// Starts a new draft addressed to `audience` and opens it.
	fn write_to(self, audience: leptoskit_notifications::SendTarget) {
		self.go_with(
			"The admin couldn't start a draft:",
			send(crate::ops::ComposeNew {
				audience: Some(audience),
			}),
		);
	}

	/// Copies `source` as a new draft and opens it.
	fn duplicate(self, source: Source) {
		self.go_with(
			"The admin couldn't copy it:",
			send(crate::ops::ComposeDuplicate { source }),
		);
	}

	/// Asks, then archives the draft.
	fn archive(self, id: String, revision: u32, name: &str) {
		let ask = Ask::new(
			"Archive",
			format!(
				"Puts `{name}` away. It leaves Drafts and can't be changed or sent any more, but \
				 it can still be read and copied."
			),
		);
		self.confirm.ask(ask, None, move |_| {
			self.go_with(
				"The admin couldn't archive it:",
				send(crate::ops::ComposeArchive {
					id: id.clone(),
					revision,
				}),
			);
		});
	}
}

impl RowActions {
	/// Asks, then cancels a launched campaign's scheduled send.
	fn cancel(self, id: String, name: &str) {
		let ask = Ask::new(
			"Cancel the send",
			format!(
				"Stops `{name}` before anyone sees it: nobody gets it, and its inbox rows are \
				 withdrawn. A cancelled campaign can't be sent again, but it can be copied."
			),
		)
		.danger();
		self.confirm.ask(ask, None, move |_| {
			self.go_with(
				"The admin couldn't cancel it:",
				send(crate::ops::ComposeCancel { id: id.clone() }),
			);
		});
	}
}

/// Sends `op` to the admin's server, and answers the address it gave or
/// why not.
#[cfg_attr(
	not(all(feature = "hydrate", target_arch = "wasm32")),
	expect(clippy::unused_async, reason = "only a browser sends anything")
)]
async fn send<O>(op: O) -> Result<String, String>
where
	O: leptoskit::rpc::Operation<Output = String> + 'static,
{
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	{
		crate::live_connection();
		leptoskit::rpc::client::call(op)
			.await
			.map_err(|error| error.message().to_owned())
	}
	#[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
	{
		let _ = op;
		Err("only a browser sends anything.".to_owned())
	}
}

/// The send list: four figures, then the tabs and the showing tab's rows.
pub(crate) fn page(notifications: &Notifications, actions: Option<RowActions>) -> Element {
	if let Some(unready) = unready(&notifications.state, heading()) {
		return unready;
	}

	let State::Connected(list) = &notifications.state else {
		return heading();
	};

	let header = if list.compose {
		let mut write = Button("Write a notification")
			.class(style::BUTTON_PRIMARY)
			.test_id("write-notification");

		if let Some(actions) = actions {
			write = write.on_press(move || actions.write());
		}

		components::header(
			"Notifications",
			"What your app sends: to an inbox on every device, and as a push where the person has \
			 one.",
			vec![components::raised(write)],
		)
	} else {
		heading()
	};

	View()
		.class("flex-col gap-5")
		.test_id("notifications")
		.child(header)
		.child(tiles(&list.figures))
		.child(send_list(list, actions))
}

/// The four figures, four across on a wide screen, two on a tablet, and
/// one above another on a phone.
fn tiles(figures: &Figures) -> Element {
	View()
		.class("grid grid-cols-4 gap-4 max-lg:grid-cols-2 max-sm:grid-cols-1")
		.test_id("notification-figures")
		.child(tile("reach", &figures.reach))
		.child(tile("push", &figures.push))
		.child(tile("sent-this-week", &figures.sent_this_week))
		.child(tile("read-rate", &figures.read_rate))
}

fn tile(id: &str, figure: &Figure) -> Element {
	let mut card = components::card(figure.label.clone());

	if !figure.value.is_empty() {
		card = card.child(
			Text(figure.value.clone())
				.class(style::HERO_NUMBER)
				.test_id("stat-value"),
		);
	}

	if !figure.parts.is_empty() {
		let mut parts = View().class("flex-col gap-1").test_id("stat-parts");

		for part in &figure.parts {
			let mut row = View()
				.class("flex-row items-center gap-2")
				.child(
					Text(part.label.clone())
						.class("min-w-0 flex-1 truncate text-sm text-[var(--admin-ink-2)]"),
				)
				.child(
					Text(part.value.clone())
						.class("text-lg font-semibold tabular-nums text-[var(--admin-ink)]"),
				);

			if let Some(note) = &part.note {
				row = row.child(Text(note.clone()).class(style::LABEL));
			}

			parts = parts.child(row);
		}

		card = card.child(parts);
	}

	card.child(Text(figure.detail.clone()).class("text-[13px] text-[var(--admin-ink-3)]"))
		.build()
		.test_id(format!("stat:{id}"))
}

/// The tabs and the showing tab's rows, or what fills an empty tab.
fn send_list(list: &SendList, actions: Option<RowActions>) -> Element {
	let selected = list
		.tabs
		.iter()
		.position(|link| link.tab == list.tab)
		.unwrap_or_default();
	let tabs = components::tabs(
		&list
			.tabs
			.iter()
			.map(|link| {
				(
					link.tab.label().to_owned(),
					link.href.clone(),
					link.count.clone(),
				)
			})
			.collect::<Vec<_>>(),
		selected,
	)
	.aria_label("Sends");
	let mut body = View()
		.class("flex-col gap-3")
		.test_id(format!("send-list:{}", list.tab.param()))
		.child(tabs);

	if list.rows.is_empty() && list.newest.is_none() {
		return body.child(empty_tab(list.tab));
	}

	if list.tab == Tab::Server {
		body = body.child(components::margin_note(
			"notifications-server",
			"Each of these came from your server's call_as_app(Send { … }), named by its \
			 idempotency key. A retry with the same key counts once.",
		));
	}

	let mut rows = View().class("flex-col");

	for row in &list.rows {
		rows = rows.child(send_row(row, list.compose, actions));
	}

	body = body.child(rows);
	let mut pages = View().class("flex-row flex-wrap items-center gap-4");

	if let Some(newest) = &list.newest {
		pages = pages.child(components::link("← Newest", newest.clone()).test_id("newest"));
	}

	if let Some(older) = &list.older {
		pages = pages.child(components::link("Older →", older.clone()).test_id("older"));
	}

	body = body.child(pages);

	if let Some(note) = &list.note {
		body = body.child(Text(note.clone()).class(style::MUTED));
	}

	body
}

/// What an empty tab teaches: what would be here, and what puts it here.
fn empty_tab(tab: Tab) -> Element {
	match tab {
		Tab::Drafts => {
			components::empty_state(
				"No drafts yet",
				"A draft is a notification someone is still writing: saved in the service, \
				 changed as often as it takes, tried on a phone, and then launched once. Writing \
				 one here comes next; until then your server can save one:",
				Some((FIRST_DRAFT, "Rust")),
				"Every save names the revision it was made from, so two people can't overwrite \
				 each other.",
			)
		}
		Tab::Scheduled => {
			components::empty_state(
				"Nothing scheduled",
				"A campaign launched with a time still ahead waits here until its time comes. \
				 Until then it can be cancelled, and nobody sees a thing.",
				None,
				"Give a draft's spec a visible_at, or a local_time for each person's own clock, \
				 before it's launched.",
			)
		}
		Tab::Sent => {
			components::empty_state(
				"No campaigns sent yet",
				"Once a campaign is launched and its time comes, it moves here with what became \
				 of it: who it reached, who read it, and where each push went.",
				None,
				"What your server sends itself is under From your server.",
			)
		}
		Tab::Server => {
			components::empty_state(
				"Your server hasn't sent anything yet",
				"Everything your app's server sends with the service's token is listed here, by \
				 its idempotency key, with who it reached and how much of it was read. Send one:",
				Some((FIRST_SEND, "Rust")),
				"A stable idempotency key makes a retry count once.",
			)
		}
	}
}

/// An audience in words, with a topic or condition set in mono.
fn audience(audience: &Audience) -> Element {
	let mut row = View()
		.class("min-w-0 flex-row flex-wrap items-center gap-1.5")
		.child(Text(audience.words.clone()).class("text-sm text-[var(--admin-ink-2)]"));

	if let Some(code) = &audience.code {
		row = row.child(components::code(code.clone()));
	}

	row
}

/// A row's actions, for someone who may write: Duplicate on anything,
/// and Archive on a draft.
fn row_actions(row: &SendRow, actions: Option<RowActions>) -> Element {
	let mut duplicate = Button("Duplicate")
		.class(style::BUTTON_QUIET)
		.aria_label(format!("Duplicate {}", row.name))
		.test_id("row:duplicate");

	if let Some(actions) = actions {
		let source = row.source.clone();
		duplicate = duplicate.on_press(move || actions.duplicate(source.clone()));
	}

	let mut buttons = View()
		.class("flex-row items-center gap-1 px-2")
		.child(duplicate);

	if let Source::Campaign {
		id,
		revision,
		draft: true,
	} = &row.source
	{
		let mut archive = Button("Archive")
			.class(style::BUTTON_QUIET)
			.aria_label(format!("Archive {}", row.name))
			.test_id("row:archive");

		if let Some(actions) = actions {
			let (id, revision, name) = (id.clone(), *revision, row.name.clone());
			archive = archive.on_press(move || actions.archive(id.clone(), revision, &name));
		}

		buttons = buttons.child(archive);
	}

	buttons
}

/// One row: two lines on a phone, one across on a wide screen, and its
/// actions beside it for someone who may write.
fn send_row(row: &SendRow, compose: bool, actions: Option<RowActions>) -> Element {
	let link = send_link(row);

	if !compose {
		return link;
	}

	View()
		.class("flex-row items-center max-sm:flex-col max-sm:items-start")
		.child(View().class("min-w-0 flex-1 max-sm:w-full").child(link))
		.child(row_actions(row, actions))
}

/// A row's link to its results, or to a draft's composer.
fn send_link(row: &SendRow) -> Element {
	let (tone, word) = &row.status;
	let name = if row.key {
		Text(row.name.clone())
			.class("min-w-0 truncate font-mono text-sm font-semibold text-[var(--admin-ink)]")
	} else {
		Text(row.name.clone())
			.class("min-w-0 truncate text-sm font-semibold text-[var(--admin-ink)]")
	};

	Pressable(row.name.clone())
		.href(row.href.clone())
		.class("cursor-pointer rounded-lg hover:bg-[var(--admin-sunken)]")
		.test_id("send-row")
		.child(
			View()
				.class(
					"flex-row flex-wrap items-center gap-x-4 gap-y-1 border-b \
					 border-[var(--admin-line)] px-3 py-2.5",
				)
				.child(
					View()
						.class("w-24 shrink-0")
						.child(components::status_word(*tone, word.clone())),
				)
				.child(
					View()
						.class("min-w-[12rem] flex-1 flex-col gap-0.5")
						.child(name)
						.child(Text(row.title.clone()).class(style::LABEL)),
				)
				.child(
					View()
						.class("w-48 max-sm:w-auto")
						.child(audience(&row.audience)),
				)
				.child(
					View()
						.class(
							"flex-row flex-wrap items-center gap-x-3 text-xs \
							 text-[var(--admin-ink-3)]",
						)
						.child(Text(row.when.clone()))
						.child(Text(row.delivered.clone()).class("tabular-nums"))
						.child(Text(row.read.clone()).class("tabular-nums"))
						.child(Text(format!("by {}", row.by))),
				),
		)
}

/// One send's results.
pub(crate) fn results(results: &Results, actions: Option<RowActions>) -> Element {
	let State::Connected(ledger) = &results.state else {
		return unready(
			&results.state,
			components::header(&results.title, "A send's results.", Vec::new()),
		)
		.unwrap_or_else(heading);
	};

	let mut buttons = vec![
		components::link_button(
			components::Kind::Secondary,
			"Refresh",
			ledger.refresh.clone(),
		),
		components::link("All notifications", ledger.back.clone()),
	];

	if let Some(id) = &ledger.cancel {
		let mut cancel = Button("Cancel")
			.class(style::BUTTON_DANGER)
			.test_id("cancel-send");

		if let Some(actions) = actions {
			let (id, title) = (id.clone(), results.title.clone());
			cancel = cancel
				.enabled(!actions.busy.get())
				.on_press(move || actions.cancel(id.clone(), &title));
		}

		buttons.insert(0, cancel);
	}

	let header = components::header(&results.title, &ledger.byline, buttons);
	let (tone, word) = &ledger.status;
	let mut page = View()
		.class("flex-col gap-5")
		.test_id("results")
		.child(header)
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-3")
				.child(components::status_word(*tone, word.clone()))
				.child(match &ledger.key {
					Some(key) => components::code(key.clone()),
					None => Text("No send yet").class(style::MUTED),
				}),
		)
		.child(message(ledger));

	match (&ledger.sent, &ledger.pending) {
		(Some(sent), _) => page = page.child(sent_cards(sent)),
		(None, Some(pending)) => {
			page = page.child(
				components::card("Nothing to count yet")
					.test_id("results-pending")
					.child(components::prose(pending))
					.build(),
			);
		}
		(None, None) => {}
	}

	if !ledger.events.is_empty() {
		let mut trail = View().class("flex-col").test_id("campaign-events");

		for event in &ledger.events {
			trail = trail.child(
				View()
					.class(
						"flex-row flex-wrap items-end gap-x-3 gap-y-0.5 border-b \
						 border-[var(--admin-line)] py-2",
					)
					.child(
						Text(event.word.clone())
							.class("w-24 text-sm font-semibold text-[var(--admin-ink)]"),
					)
					.child(
						Text(format!("by {}", event.by)).class("text-sm text-[var(--admin-ink-2)]"),
					)
					.child(Text(event.when.clone()).class(style::LABEL))
					.child(Text(event.detail.clone()).class(style::MUTED)),
			);
		}

		page = page.child(
			components::card("What was done")
				.aside("oldest first")
				.child(trail)
				.build(),
		);
	}

	page
}

/// The message as it was written, and to whom.
fn message(ledger: &Ledger) -> Element {
	let message = &ledger.message;

	components::card("The message")
		.aside(message.kind.clone())
		.test_id("results-message")
		.child(
			Text(if message.title.is_empty() {
				"(no title yet)".to_owned()
			} else {
				message.title.clone()
			})
			.class("text-base font-semibold text-[var(--admin-ink)]"),
		)
		.child(Text(message.body.clone()).class(style::BODY))
		.child(
			View()
				.class("grid grid-cols-3 gap-4 max-sm:grid-cols-1")
				.child(components::fact("To", audience(&message.audience)))
				.child(components::fact(
					"Category",
					if message.category.is_empty() {
						Text("none yet").class(style::MUTED)
					} else {
						components::code(message.category.clone())
					},
				))
				.child(components::fact(
					"When",
					Text(message.schedule.clone()).class(style::BODY),
				)),
		)
		.build()
}

/// The fanout, the ledger in people and in devices, and reads over time.
fn sent_cards(sent: &Sent) -> Element {
	let fraction = if sent.fanout.total > 0.0 {
		sent.fanout.done / sent.fanout.total
	} else {
		1.0
	};
	let fanout = components::card("Fanout")
		.test_id("results-fanout")
		.child(
			View()
				.class("flex-row items-end justify-between gap-3")
				.child(Text("People written or skipped").class(style::SECONDARY))
				.child(
					Text(sent.fanout.text.clone())
						.class("text-sm tabular-nums text-[var(--admin-ink)]"),
				),
		)
		.child(components::bar(fraction, None))
		.child(Text(sent.fanout.detail.clone()).class(style::MUTED))
		.build();

	let steps: Vec<draw::Step> = sent
		.people
		.iter()
		.enumerate()
		.map(|(index, step)| {
			let previous = index
				.checked_sub(1)
				.and_then(|before| sent.people.get(before));
			#[expect(clippy::cast_precision_loss, reason = "people counts become shares")]
			let conversion = previous.map(|before| {
				if before.count == 0 {
					0.0
				} else {
					step.count as f64 / before.count as f64
				}
			});
			draw::Step {
				name: step.name.clone(),
				count: step.count,
				conversion,
				reached: None,
				dropped: None,
			}
		})
		.collect();
	let people = components::card("People")
		.aside("one inbox row each, on every device")
		.test_id("results-people")
		.child(draw::funnel(&steps, "h-40"))
		.child(components::prose(&sent.people_note).class(style::MUTED))
		.build();

	let mut devices = components::card("Devices")
		.aside("pushes, by platform")
		.test_id("results-devices");

	if sent.devices.is_empty() {
		devices = devices.child(
			Text(
				"No pushes: nobody it reached had a device enrolled, or this server has no push \
				 configured. Everyone it reached still has it in their inbox.",
			)
			.class(style::MUTED),
		);
	}

	for platform in &sent.devices {
		let mut states = View().class("flex-row flex-wrap items-center gap-3").child(
			Text(platform.name.clone()).class("w-20 text-sm font-semibold text-[var(--admin-ink)]"),
		);

		for (tone, word) in &platform.states {
			states = states.child(components::status_word(*tone, word.clone()));
		}

		devices = devices.child(states);

		for reason in &platform.reasons {
			devices = devices.child(
				View()
					.class("flex-col gap-0.5 pl-20 max-sm:pl-0")
					.test_id("delivery-reason")
					.child(
						View()
							.class("flex-row flex-wrap items-center gap-2")
							.child(Text(reason.count.clone()).class(
								"text-sm font-semibold tabular-nums text-[var(--admin-ink)]",
							))
							.child(components::code(reason.code.clone()))
							.child(
								Text(reason.words.clone())
									.class("text-sm text-[var(--admin-ink-2)]"),
							),
					)
					.child(Text(reason.todo.clone()).class(style::MUTED)),
			);
		}
	}

	devices = devices.child(
		Text(
			"Accepted means the provider took the push, not that anyone saw it: reads and opens \
			 are under People.",
		)
		.class(style::MUTED),
	);

	let total: u64 = sent.reads.iter().sum();
	let mut reads = components::card("Reads over time")
		.aside("by the hour after it was made")
		.test_id("results-reads");
	reads = match sent.reads.len() {
		0 => reads.child(Text("Nobody has read it yet.").class(style::MUTED)),
		1 => {
			reads.child(
				Text(if total == 1 {
					"Its one read came in the hour it was made.".to_owned()
				} else {
					format!("All {} came in the hour it was made.", reads_word(total))
				})
				.class(style::BODY),
			)
		}
		hours => {
			#[expect(clippy::cast_precision_loss, reason = "counts, drawn")]
			let values = sent.reads.iter().map(|read| *read as f64).collect();
			reads.child(draw::trend(
				&draw::Trend {
					lines: vec![draw::Line {
						name: "Reads".to_owned(),
						slot: 1,
						values,
						previous: None,
					}],
					labels: (0..hours).map(|hour| format!("{hour} h")).collect(),
					targets: Vec::new(),
					partial: false,
					format: format::number,
					aspect: "aspect-[4/1]",
				},
				&format!(
					"{} in the {hours} hours after it was made",
					reads_word(total)
				),
			))
		}
	};

	View()
		.class("flex-col gap-5")
		.child(fanout)
		.child(
			View()
				.class("grid grid-cols-2 gap-4 max-lg:grid-cols-1")
				.child(people)
				.child(devices.build()),
		)
		.child(reads.build())
}

/// `1 read`, `12 reads`.
fn reads_word(count: u64) -> String {
	if count == 1 {
		"1 read".to_owned()
	} else {
		format!("{} reads", format::thousands(count))
	}
}

/// **Write a notification to this**, on a row of Audiences, for someone
/// who may write: a new draft addressed to `audience`. `what` names the
/// row for a screen reader, and `id` its test id.
fn write_to(
	what: &str,
	id: String,
	audience: leptoskit_notifications::SendTarget,
	actions: Option<RowActions>,
) -> Element {
	let mut button = Button("Write a notification to this")
		.class(style::BUTTON_QUIET)
		.aria_label(format!("Write a notification to {what}"))
		.test_id(id);

	if let Some(actions) = actions {
		button = button.on_press(move || actions.write_to(audience.clone()));
	}

	button
}

/// The condition that holds for whoever holds `value` for `key`, as the
/// service writes it.
fn holding(key: &str, value: &str) -> String {
	leptoskit_notifications::condition::Condition::Attribute {
		key: key.to_owned(),
		test: leptoskit_notifications::condition::Test::Equals(value.to_owned()),
	}
	.to_string()
}

/// The Audiences page. Someone who may write can start a draft from any
/// topic or value.
pub(crate) fn audiences(audiences: &Audiences, actions: Option<RowActions>) -> Element {
	let header = components::header(
		"Audiences",
		"Who a send can be addressed to: everyone, a topic's subscribers, or a condition over \
		 topics, attributes, and devices.",
		Vec::new(),
	);

	if let Some(unready) = unready(&audiences.state, header.clone()) {
		return unready;
	}

	let State::Connected(catalogue) = &audiences.state else {
		return header;
	};

	View()
		.class("flex-col gap-5")
		.test_id("audiences")
		.child(header)
		.child(registry(catalogue))
		.child(topics(
			&catalogue.topics,
			catalogue.compose.then_some(actions).map(Writer),
		))
		.child(attributes(
			&catalogue.attributes,
			catalogue.compose.then_some(actions).map(Writer),
		))
		.child(categories(&catalogue.categories))
}

/// The registry, explained.
fn registry(catalogue: &Catalogue) -> Element {
	let mut card = components::card("The registry")
		.test_id("audiences-registry")
		.child(Text(catalogue.people.clone()).class(style::HERO_NUMBER))
		.child(
			components::prose(
				"The people the service knows. Someone becomes known by an act: your server sets \
				 an attribute for them, subscribes them to a topic, they set a preference, or a \
				 device of theirs enrolls. A send to `Everyone` reaches every one of them, and a \
				 condition that could match someone holding none of its topics walks the same \
				 list.",
			)
			.class(style::SECONDARY),
		);

	if !catalogue.open_topics.is_empty() {
		let mut open = View()
			.class("flex-row flex-wrap items-center gap-2")
			.child(Text("People may subscribe themselves to").class(style::SECONDARY));

		for pattern in &catalogue.open_topics {
			open = open.child(components::code(pattern.clone()));
		}

		card = card.child(open);
	}

	card.build()
}

/// A table's head: its columns' names.
fn head(columns: &[&str]) -> Element {
	let mut row = View().class("flex-row gap-3 border-b border-[var(--admin-line)] px-3 pb-1.5");

	for (index, column) in columns.iter().enumerate() {
		row = row.child(
			Text((*column).to_owned())
				.class(style::LABEL)
				.class(if index == 0 {
					"min-w-0 flex-1"
				} else {
					"w-28 text-end max-sm:w-20"
				}),
		);
	}

	row
}

/// The links under a list: back to its first page, and on to the next.
fn list_pages<T>(listing: &Listing<T>, list: &str) -> Element {
	let mut pages = View().class("flex-row flex-wrap items-center gap-4");

	if let Some(first) = &listing.first {
		pages = pages
			.child(components::link("← First", first.clone()).test_id(format!("{list}-first")));
	}

	if let Some(more) = &listing.more {
		pages =
			pages.child(components::link("More →", more.clone()).test_id(format!("{list}-more")));
	}

	pages
}

/// That the viewer may write, and the page's actions once it runs.
#[derive(Clone, Copy)]
struct Writer(Option<RowActions>);

fn topics(
	listing: &Listing<crate::model::notifications::TopicRow>,
	writer: Option<Writer>,
) -> Element {
	let mut card = components::card("Topics")
		.aside("subscribers")
		.test_id("audiences-topics");

	if listing.rows.is_empty() && listing.first.is_none() {
		return card
			.child(
				components::prose(
					"Nobody is subscribed to a topic yet. Your server subscribes people with \
					 `subscribe_to_topic`, and a person may subscribe themselves to a topic the \
					 service opened for it.",
				)
				.class(style::MUTED),
			)
			.build();
	}

	card = card.child(head(&["Topic", "Subscribers"]));

	for row in &listing.rows {
		let mut name = View()
			.class("min-w-0 flex-1 flex-row flex-wrap items-center gap-2")
			.child(components::code(row.topic.clone()));

		if row.open {
			name = name.child(
				Text("open to self")
					.class(
						"rounded-full border border-[var(--admin-line-strong)] px-1.5 text-xs \
						 font-semibold text-[var(--admin-ink-2)]",
					)
					.aria_description("People may subscribe themselves to this topic."),
			);
		}

		if let Some(Writer(actions)) = writer {
			name = name.child(write_to(
				&format!("the subscribers of {}", row.topic),
				format!("write-to:topic:{}", row.topic),
				leptoskit_notifications::SendTarget::Topic(row.topic.clone()),
				actions,
			));
		}

		card = card.child(
			View()
				.class("flex-row items-center gap-3 border-b border-[var(--admin-line)] px-3 py-2")
				.test_id("topic-row")
				.child(name)
				.child(Text(row.subscribers.clone()).class(
					"w-28 text-end text-sm tabular-nums text-[var(--admin-ink)] max-sm:w-20",
				)),
		);
	}

	card.child(list_pages(listing, "topics")).build()
}

fn attributes(
	listing: &Listing<crate::model::notifications::AttributeRow>,
	writer: Option<Writer>,
) -> Element {
	let mut card = components::card("Attributes")
		.aside("people holding each")
		.test_id("audiences-attributes");

	if listing.rows.is_empty() && listing.first.is_none() {
		return card
			.child(
				components::prose(
					"Your server hasn't set an attribute for anyone yet. It does with \
					 `set_person_attributes`, and a condition asks about them as `user.<key>`.",
				)
				.class(style::MUTED),
			)
			.build();
	}

	card = card.child(head(&["Attribute", "People"]));

	for row in &listing.rows {
		let mut values = View().class("flex-row flex-wrap items-center gap-2");

		for (value, people) in &row.values {
			let mut held = View()
				.class("flex-row items-center gap-1")
				.test_id("value-row")
				.child(components::code(value.clone()))
				.child(
					Text(people.clone()).class("text-xs tabular-nums text-[var(--admin-ink-3)]"),
				);

			if let Some(Writer(actions)) = writer {
				held = held.child(write_to(
					&format!("people whose {} is {value}", row.key),
					format!("write-to:user.{}:{value}", row.key),
					leptoskit_notifications::SendTarget::Condition(holding(&row.key, value)),
					actions,
				));
			}

			values = values.child(held);
		}

		if let Some(note) = &row.values_note {
			values = values.child(Text(note.clone()).class(style::LABEL));
		}

		card = card.child(
			View()
				.class("flex-col gap-1.5 border-b border-[var(--admin-line)] px-3 py-2")
				.test_id("attribute-row")
				.child(
					View()
						.class("flex-row items-center gap-3")
						.child(
							View()
								.class("min-w-0 flex-1")
								.child(components::code(format!("user.{}", row.key))),
						)
						.child(Text(row.people.clone()).class(
							"w-28 text-end text-sm tabular-nums text-[var(--admin-ink)] \
							 max-sm:w-20",
						)),
				)
				.child(values),
		);
	}

	card.child(list_pages(listing, "attributes")).build()
}

fn categories(listing: &Listing<crate::model::notifications::CategoryRow>) -> Element {
	let mut card = components::card("Categories")
		.aside("opted out")
		.test_id("audiences-categories");

	if listing.rows.is_empty() && listing.first.is_none() {
		return card
			.child(
				Text(
					"No category yet. Every send names one, and people can opt out of each: a \
					 send skips whoever did.",
				)
				.class(style::MUTED),
			)
			.build();
	}

	card = card.child(head(&["Category", "Opted out"]));

	for row in &listing.rows {
		card = card.child(
			View()
				.class("flex-row items-center gap-3 border-b border-[var(--admin-line)] px-3 py-2")
				.test_id("category-row")
				.child(
					View()
						.class("min-w-0 flex-1 flex-col gap-0.5")
						.child(components::code(row.category.clone()))
						.child(Text(row.last_sent.clone()).class(style::LABEL)),
				)
				.child(Text(row.opted_out.clone()).class(
					"w-28 text-end text-sm tabular-nums text-[var(--admin-ink)] max-sm:w-20",
				)),
		);
	}

	card.child(list_pages(listing, "categories")).build()
}
