//! Card 4 of the composer: what will happen, and the button that does it.
//!
//! The card lists the message, the audience in words with the meter's last
//! count, when it goes, and who may send it, then the typed call the launch
//! makes. Its button counts the whole audience on the admin's server first
//! and asks through the confirm sheet: for a broadcast, with the count to
//! type. The admin's server checks everything again when the sheet is
//! confirmed, and a broadcast without a fresh sign-in is sent to the main
//! site to sign in, and back here.

use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit_reactive::GetValue as _;
use leptoskit_reactive::StoredValue;

use super::Standing;
use super::Writing;
use crate::audience;
use crate::components;
use crate::components::Tone;
use crate::confirm::Ask;
use crate::confirm::Confirm;
use crate::model::notifications::Checked;
use crate::model::notifications::Draft;
use crate::model::notifications::Estimate;
use crate::model::notifications::Launched;
use crate::model::notifications::When;
use crate::style;

/// The review card's state while the page is open.
#[derive(Clone, Copy)]
pub(super) struct Reviewing {
	/// Whether a count or a launch is on its way.
	pub(super) busy: RwSignal<bool>,
	/// What the last press came to, when it didn't leave the page.
	pub(super) said: RwSignal<Option<(Tone, String)>>,
	/// The sheet the launch asks through.
	pub(super) confirm: StoredValue<Option<Confirm>>,
}

impl Reviewing {
	pub(super) fn new() -> Self {
		Self {
			busy: RwSignal::new(false),
			said: RwSignal::new(None),
			confirm: StoredValue::new(Confirm::current()),
		}
	}
}

/// What a refusal of the launch says, when it is the admin's server
/// sending the person to sign in again: where to.
#[must_use]
pub(crate) fn fresh_sign_in(said: &str) -> Option<String> {
	let value: serde_json::Value = serde_json::from_str(said).ok()?;

	(value["error"] == "fresh_sign_in")
		.then(|| value["sign_in"].as_str().map(str::to_owned))
		.flatten()
}

impl Writing {
	/// The review card's state.
	pub(super) fn reviewing(self) -> Reviewing {
		self.reviewing.get_value()
	}

	/// Counts the whole audience, then asks through the sheet before
	/// sending.
	fn review(self) {
		let reviewing = self.reviewing();

		if reviewing.busy.get_untracked() {
			return;
		}

		if !matches!(self.status.get_untracked(), Standing::Saved(_)) {
			reviewing.said.set(Some((
				Tone::Warn,
				"Wait for the draft to save: what's sent is what's saved.".to_owned(),
			)));

			return;
		}

		reviewing.busy.set(true);
		reviewing.said.set(None);
		let id = self.id.get_value();

		crate::spawn(async move {
			let answer = send_check(id).await;
			reviewing.busy.set(false);

			match answer {
				Ok(checked) => self.ask(checked),
				Err(why) => reviewing.said.set(Some((Tone::Bad, why))),
			}
		});
	}

	/// Asks through the sheet, with the count to type for a broadcast.
	fn ask(self, checked: Checked) {
		let reviewing = self.reviewing();
		let Some(confirm) = reviewing.confirm.get_value() else {
			return;
		};
		let Checked {
			people: counted,
			sentence: mut explanation,
			button,
			broadcast,
			confirm: count,
		} = checked;

		if broadcast {
			explanation.push_str(
				" It's a broadcast: the admin asks you to type the count, and to have signed in \
				 at the main site within five minutes.",
			);
		}

		let mut ask = Ask::new(button, explanation).danger();

		if let Some(count) = count {
			ask = ask.typed(format!("Type {count} to confirm"), count);
		}

		confirm.ask(ask, None, move |answer| {
			self.launch(counted, answer.text);
		});
	}

	/// Sends it, and opens its results.
	fn launch(self, counted: u32, confirmation: String) {
		let reviewing = self.reviewing();
		reviewing.busy.set(true);
		reviewing
			.said
			.set(Some((Tone::Info, "Sending…".to_owned())));
		let id = self.id.get_value();
		let revision = self.revision.get_untracked();

		crate::spawn(async move {
			match send_launch(id, revision, counted, confirmation).await {
				Ok(launched) => {
					reviewing
						.said
						.set(Some((Tone::Good, format!("✓ {}", launched.words))));
					crate::go(&launched.href);
				}
				Err(why) => {
					reviewing.busy.set(false);

					match fresh_sign_in(&why) {
						Some(sign_in) => {
							reviewing.said.set(Some((
								Tone::Info,
								"Sign in again at the main site, then send it.".to_owned(),
							)));
							crate::go(&sign_in);
						}
						None => reviewing.said.set(Some((Tone::Bad, why))),
					}
				}
			}
		});
	}
}

/// Asks the admin's server for the whole count.
#[cfg_attr(
	not(all(feature = "hydrate", target_arch = "wasm32")),
	expect(clippy::unused_async, reason = "only a browser sends anything")
)]
async fn send_check(id: String) -> Result<Checked, String> {
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	{
		crate::live_connection();
		leptoskit::rpc::client::call(crate::ops::ComposeCheck { id })
			.await
			.map_err(|error| error.message().to_owned())
	}
	#[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
	{
		let _ = id;
		Err("only a browser counts".to_owned())
	}
}

/// Asks the admin's server to send it.
#[cfg_attr(
	not(all(feature = "hydrate", target_arch = "wasm32")),
	expect(clippy::unused_async, reason = "only a browser sends anything")
)]
async fn send_launch(
	id: String,
	revision: u32,
	counted: u32,
	confirmation: String,
) -> Result<Launched, String> {
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	{
		crate::live_connection();
		leptoskit::rpc::client::call(crate::ops::ComposeLaunch {
			id,
			revision,
			counted,
			confirmation,
		})
		.await
		.map_err(|error| error.message().to_owned())
	}
	#[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
	{
		let _ = (id, revision, counted, confirmation);
		Err("only a browser sends".to_owned())
	}
}

/// One line of the manifest: what, and its value.
fn line(label: &str, id: &str, value: String) -> Element {
	View()
		.class("flex-row flex-wrap gap-x-3 gap-y-0.5 border-b border-[var(--admin-line)] py-1.5")
		.test_id(format!("review:{id}"))
		.child(
			Text(label.to_owned()).class("w-[96px] shrink-0 text-[15px] text-[var(--admin-ink-3)]"),
		)
		.child(Text(value).class("min-w-0 flex-1 text-[15px] text-[var(--admin-ink)]"))
}

/// The Workings in five lines, one per station.
fn workings_summary(lines: &[(&'static str, String)]) -> Element {
	let mut list = View()
		.class("flex-col gap-1 rounded-lg border border-[var(--admin-line-strong)] px-3 py-2")
		.test_id("review:workings")
		.child(Text("Workings").class(style::LABEL));

	for (station, line) in lines {
		list =
			list.child(
				View()
					.class("flex-row flex-wrap gap-x-3 gap-y-0.5")
					.test_id(format!(
						"review-workings:{}",
						station.to_lowercase().replace(' ', "-")
					))
					.child(Text((*station).to_owned()).class(
						"w-[72px] shrink-0 text-[15px] font-semibold text-[var(--admin-ink)]",
					))
					.child(
						components::prose(line)
							.class("min-w-0 flex-1 text-[15px] text-[var(--admin-ink-2)]"),
					),
			);
	}

	list
}

/// Card 4: the manifest, the Workings in five lines, the send as Rust,
/// and the button.
pub(super) fn card(draft: &Draft, writing: Option<Writing>) -> Element {
	let message = writing.map_or_else(|| draft.message.clone(), |writing| writing.message.get());
	let target = writing.map_or_else(
		|| audience::target_of(&draft.audience, draft.most_people).ok(),
		|writing| writing.audience().target.get(),
	);
	let estimate = writing.map_or_else(
		|| draft.estimate.clone(),
		|writing| writing.audience().estimate.get(),
	);
	let fields = writing.map_or_else(
		|| draft.delivery.fields.clone(),
		|writing| writing.scheduling().fields.get(),
	);
	let problem = writing.map_or_else(
		|| draft.delivery.problem.clone(),
		|writing| writing.scheduling().problem.get(),
	);
	let (summary, rust) = super::composing(draft, writing, |composing| {
		(composing.summary(), composing.rust())
	});
	let title = if message.title.trim().is_empty() {
		"No title yet".to_owned()
	} else {
		message.title.clone()
	};

	let mut who = audience::words(target.as_ref());

	if let Estimate::Counted(reach) = &estimate {
		who = format!("{who}: {}", reach.people.to_lowercase());
	}

	let when = match fields.when {
		When::Now if fields.expires.trim().is_empty() => "Now, as soon as it's sent".to_owned(),
		_ => draft.delivery.words.clone(),
	};

	let mut card = components::card("4 · Review")
		.station(crate::send_workings::DRAWER, "Check", "check_send")
		.test_id("composer-review")
		.child(line("Message", "message", title))
		.child(line("Audience", "audience", who))
		.child(line("When", "when", when))
		.child(line("Who may", "who-may", draft.sending.words.clone()))
		.child(workings_summary(&summary))
		.child(
			View()
				.class("flex-col gap-1")
				.test_id("review:call")
				.child(Text("The send launching makes, as the app's Rust").class(style::LABEL))
				.child(match &rust {
					Some(rust) => components::paper_code(rust, "Rust"),
					None => Text("Choose who it goes to first: the call needs an audience.")
						.class(style::MUTED),
				})
				.child(
					Text(
						"As saved. The key is this revision's: pressing twice, or a retry, sends \
						 once. Saving again makes a new revision, which the admin counts again \
						 before sending.",
					)
					.class(style::MUTED),
				),
		);

	if let Some(problem) = &problem {
		card = card
			.child(components::status_word(Tone::Bad, problem.clone()).test_id("review-problem"));
	}

	if !draft.editable || !draft.sending.may_send {
		return card.build();
	}

	let scheduled = fields.when != When::Now;
	let mut button = Button(if scheduled {
		"Review and schedule"
	} else {
		"Review and send"
	})
	.class(style::BUTTON_PRIMARY)
	.class("self-start")
	.test_id("review-send")
	.enabled(target.is_some() && problem.is_none());

	if let Some(writing) = writing {
		let busy = writing.reviewing().busy.get();
		button = button.enabled(target.is_some() && problem.is_none() && !busy);
		button = button.on_press(move || writing.review());
	}

	card = card.child(button);

	if target.is_none() {
		card = card.child(Text("Choose who it goes to first.").class(style::MUTED));
	}

	if let Some((tone, said)) = writing.and_then(|writing| writing.reviewing().said.get()) {
		card = card.child(
			View()
				.role(Role::Status)
				.test_id("review-said")
				.child(components::status_word(tone, said)),
		);
	}

	card.build()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_refusal_that_asks_for_a_fresh_sign_in_says_where() {
		assert_eq!(
			fresh_sign_in(
				r#"{"error":"fresh_sign_in","sign_in":"/_leptoskit/admin/sign-in/fresh?return_to=/x"}"#
			)
			.as_deref(),
			Some("/_leptoskit/admin/sign-in/fresh?return_to=/x")
		);
		assert_eq!(fresh_sign_in("Your account can't send notifications"), None);
		assert_eq!(fresh_sign_in(r#"{"error":"other"}"#), None);
	}
}
