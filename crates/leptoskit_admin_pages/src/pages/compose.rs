//! The composer: one draft, written as a document. The message on the
//! left, saved as it changes; on the right, proofs of how each device
//! shows it, with the bytes the service measured for each provider.
//!
//! Every save names the revision the page holds. When someone else saved
//! the draft since, nothing is overwritten: the page says who, and offers
//! to read it again.

use leptoskit::aria::DisclosureButton;
use leptoskit::aria::DisclosurePanel;
use leptoskit::aria::Field;
use leptoskit::native::vector::Paint;
use leptoskit::native::vector::PathData;
use leptoskit::native::vector::Stroke;
use leptoskit::native::vector::VectorPath;
use leptoskit::native::vector::VectorScaling;
use leptoskit::native::vector::ViewBox;
use leptoskit::prelude::*;
use leptoskit_reactive::GetValue as _;
use leptoskit_reactive::SetValue as _;
use leptoskit_reactive::StoredValue;

use crate::analytics::format::thousands;
use crate::components;
use crate::components::Kind;
use crate::components::Tone;
use crate::model::notifications::Badge;
use crate::model::notifications::Composer;
use crate::model::notifications::Draft;
use crate::model::notifications::Held;
use crate::model::notifications::Limits;
use crate::model::notifications::MessageFields;
use crate::model::notifications::Priority;
use crate::model::notifications::Proofs;
use crate::model::notifications::Provider;
use crate::model::notifications::Saved;
use crate::model::notifications::Sound;
use crate::model::notifications::State;
use crate::send_workings::Composing;
use crate::style;

mod audience;
mod delivery;
mod review;

/// How long the page waits after the last change before it saves.
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
const SAVE_AFTER: std::time::Duration = std::time::Duration::from_millis(800);

/// How long it waits after the last change before it measures again.
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
const MEASURE_AFTER: std::time::Duration = std::time::Duration::from_millis(400);

/// How long it waits after the audience last changed before it counts it.
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
const COUNT_AFTER: std::time::Duration = std::time::Duration::from_millis(500);

/// How long a picker waits after the last key before it asks for options.
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
const FETCH_AFTER: std::time::Duration = std::time::Duration::from_millis(250);

/// The class of every field the composer writes in.
const INPUT: &str = "w-full rounded-lg border-[1.5px] border-[var(--admin-control-line)] \
                     bg-[var(--admin-surface)] px-3 py-2 text-[15px] text-[var(--admin-ink)]";

/// Where the page's saving stands, as the status region says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Standing {
	/// Saved: `Saved 3 min ago by ada@example.com`, or just `Saved`.
	Saved(String),
	/// A change is waiting to be saved, or is being saved.
	Saving,
	/// The service refused the save, and why.
	Refused(String),
	/// The admin's server didn't answer.
	Offline(String),
	/// Someone else changed the draft: what the page says about it.
	Conflict(String),
}

impl Standing {
	/// The words the status region reads out.
	fn words(&self) -> String {
		match self {
			Self::Saved(saved) => saved.clone(),
			Self::Saving => "Saving…".to_owned(),
			Self::Refused(why) => format!("Not saved: {why}."),
			Self::Offline(why) => {
				format!(
					"Not saved: the admin's server didn't answer ({why}). Your next change tries \
					 again."
				)
			}
			Self::Conflict(said) => said.clone(),
		}
	}

	fn tone(&self) -> Tone {
		match self {
			Self::Saved(_) => Tone::Good,
			Self::Saving => Tone::Info,
			Self::Refused(_) | Self::Offline(_) => Tone::Warn,
			Self::Conflict(_) => Tone::Bad,
		}
	}
}

/// What the page says when someone else changed the draft first.
#[must_use]
pub(crate) fn conflict_words(by: &str, when: &str, did: Option<&str>) -> String {
	match did {
		Some(did) => {
			format!(
				"{by} {did} this campaign {when}, so it can't be changed any more. Your changes \
				 since then aren't saved."
			)
		}
		None => {
			format!(
				"{by} saved this draft {when}, after you opened it. Your changes since then \
				 aren't saved, and theirs weren't overwritten. Read it again to carry on from \
				 theirs."
			)
		}
	}
}

/// The composer's state on a page this crate runs: the fields, the
/// revision they were read at, and what saving and measuring have come to.
#[derive(Clone, Copy)]
pub(crate) struct Writing {
	id: StoredValue<String>,
	editable: bool,
	revision: RwSignal<u32>,
	message: RwSignal<MessageFields>,
	advanced: RwSignal<bool>,
	status: RwSignal<Standing>,
	proofs: RwSignal<Proofs>,
	/// Whether a save is on its way, and whether a change came in since
	/// it left.
	saving: StoredValue<(bool, bool)>,
	/// The same for measuring.
	measuring: StoredValue<(bool, bool)>,
	/// Saves once the person stops typing.
	save_soon: StoredValue<leptoskit::hooks::Action>,
	/// Measures once the person stops typing.
	measure_soon: StoredValue<leptoskit::hooks::Action>,
	/// The audience card's state.
	addressing: StoredValue<audience::Addressing>,
	/// The delivery card's state.
	scheduling: StoredValue<delivery::Scheduling>,
	/// The review card's state.
	reviewing: StoredValue<review::Reviewing>,
	/// The draft as the admin's server last saved it, which the Workings
	/// are drawn from.
	held: RwSignal<Held>,
	/// Who launching records.
	by: StoredValue<String>,
}

impl Writing {
	/// The draft as the page was made with it. Its Workings are drawn
	/// again into `page` as saves, measures and counts come back, with
	/// what changed marked in `workings`' open drawer.
	pub(crate) fn new(
		draft: &Draft,
		page: RwSignal<crate::model::Page>,
		workings: crate::workings::Workings,
	) -> Self {
		let nothing: leptoskit::hooks::Action = std::sync::Arc::new(|| ());
		let writing = Self {
			id: StoredValue::new(draft.id.clone()),
			editable: draft.editable,
			revision: RwSignal::new(draft.revision),
			message: RwSignal::new(draft.message.clone()),
			advanced: RwSignal::new(advanced_in_use(&draft.message)),
			status: RwSignal::new(Standing::Saved(draft.saved.clone())),
			proofs: RwSignal::new(draft.proofs.clone()),
			saving: StoredValue::new((false, false)),
			measuring: StoredValue::new((false, false)),
			save_soon: StoredValue::new(nothing.clone()),
			measure_soon: StoredValue::new(nothing),
			addressing: StoredValue::new(audience::Addressing::new(draft)),
			scheduling: StoredValue::new(delivery::Scheduling::new(draft)),
			reviewing: StoredValue::new(review::Reviewing::new()),
			held: RwSignal::new(draft.held.clone()),
			by: StoredValue::new(draft.by.clone()),
		};

		// Only the browser waits for typing to stop: the server draws the
		// page once and is done.
		#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
		{
			let clock = leptoskit::hooks::use_clock(std::time::Duration::from_millis(100));
			writing
				.save_soon
				.set_value(leptoskit::hooks::use_debounce_fn(
					clock,
					move || writing.save(),
					SAVE_AFTER,
				));
			writing
				.measure_soon
				.set_value(leptoskit::hooks::use_debounce_fn(
					clock,
					move || writing.measure(),
					MEASURE_AFTER,
				));
			writing.redraw_workings(page, workings);
			let addressing = writing.addressing.get_value();
			addressing
				.estimate_soon
				.set_value(leptoskit::hooks::use_debounce_fn(
					clock,
					move || writing.count(),
					COUNT_AFTER,
				));
			addressing
				.fetch_soon
				.set_value(leptoskit::hooks::use_debounce_fn(
					clock,
					move || writing.fetch_now(),
					FETCH_AFTER,
				));

			// The admin's own zone, until they choose one: the browser's.
			// Only a draft with no time yet takes it, since a time already
			// set was drawn on the server's clock; and only once the page
			// is hydrated, so the server's drawing stays as drawn.
			let scheduling = writing.scheduling();
			let unscheduled = scheduling.fields.with_untracked(|fields| {
				fields.when == crate::model::notifications::When::Now && fields.expires.is_empty()
			});

			if !draft.delivery.zone_chosen
				&& unscheduled
				&& let Some(zone) = delivery::browser_zone()
				&& draft.delivery.zones.contains(&zone)
			{
				leptoskit_web::set_timeout(
					move || {
						scheduling
							.fields
							.update(|fields| fields.zone.clone_from(&zone));
						scheduling
							.zone_box
							.update(|state| state.text.clone_from(&zone));
					},
					std::time::Duration::ZERO,
				);
			}
		}

		let _ = (page, workings);
		writing
	}

	/// The draft's Workings as the page holds it now.
	pub(crate) fn composing<R>(self, draw: impl FnOnce(&Composing<'_>) -> R) -> R {
		let held = self.held.get();
		let proofs = self.proofs.get();
		let estimate = self.audience().estimate.get();
		let id = self.id.get_value();
		let by = self.by.get_value();

		draw(&Composing {
			id: &id,
			// A save sets the revision, then what it saved: the Workings
			// are drawn once, from the second.
			revision: self.revision.get_untracked(),
			by: &by,
			held: &held,
			proofs: &proofs,
			estimate: &estimate,
		})
	}

	/// Draws the Workings into `page` whenever what they show changes,
	/// marking the lines that changed and saying so in the open drawer.
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	fn redraw_workings(
		self,
		page: RwSignal<crate::model::Page>,
		workings: crate::workings::Workings,
	) {
		leptoskit_reactive::Effect::new(move |_| {
			#[expect(
				clippy::redundant_closure_for_method_calls,
				reason = "the method names one lifetime, and the closure needs any"
			)]
			let mut next = self.composing(|composing| composing.drawer());
			let tab = workings.ask.get_untracked();
			let change = page.with_untracked(|page| match page {
				crate::model::Page::Composer(composer) => composer
					.drawers
					.first()
					.and_then(|before| crate::analytics::swap::mark(before, &mut next, &tab)),
				_ => None,
			});

			page.update(|page| {
				if let crate::model::Page::Composer(composer) = page {
					composer.drawers = vec![next];
				}
			});

			if let Some(change) = change
				&& workings
					.open
					.with_untracked(|open| open.as_deref() == Some(crate::send_workings::DRAWER))
			{
				workings.open_station(&format!(
					"{}|{}",
					crate::send_workings::DRAWER,
					change.station.to_lowercase()
				));
				workings.announce_change(Some(change.status()), change.line);
			}
		});
	}

	/// Changes the fields with `change`, then saves and measures once the
	/// typing stops. A draft someone else changed stays as it is.
	fn edit(self, change: impl FnOnce(&mut MessageFields)) {
		if !self.editable || matches!(self.status.get_untracked(), Standing::Conflict(_)) {
			return;
		}

		let category = self
			.message
			.with_untracked(|message| message.category.clone());
		self.message.update(change);
		self.status.set(Standing::Saving);
		(self.save_soon.get_value())();
		(self.measure_soon.get_value())();

		// Who opted out depends on the category.
		if self
			.message
			.with_untracked(|message| message.category != category)
			&& self.audience().target.with_untracked(Option::is_some)
		{
			(self.audience().estimate_soon.get_value())();
		}
	}

	/// Saves the fields over the revision the page holds. A save that
	/// finds one on its way goes after it.
	#[cfg_attr(
		not(all(feature = "hydrate", target_arch = "wasm32")),
		expect(dead_code, reason = "only the browser saves")
	)]
	fn save(self) {
		if matches!(self.status.get_untracked(), Standing::Conflict(_)) {
			return;
		}

		let (busy, _) = self.saving.get_value();

		if busy {
			self.saving.set_value((true, true));

			return;
		}

		self.saving.set_value((true, false));
		let id = self.id.get_value();
		let revision = self.revision.get_untracked();
		let message = self.message.get_untracked();
		let audience = self.audience().target.get_untracked();
		let delivery = self.delivery_to_save();
		let carried = delivery.as_ref().map(|(_, change)| *change);

		crate::spawn(async move {
			let answer = send_save(
				id,
				revision,
				message,
				audience,
				delivery.map(|(fields, _)| fields),
			)
			.await;
			let (_, again) = self.saving.get_value();
			self.saving.set_value((false, false));
			self.saved(answer, again, carried);
		});
	}

	/// What a save came to: the next revision, or why not. `carried` is
	/// the delivery's change the save carried, when it carried one.
	fn saved(self, answer: Result<Saved, String>, again: bool, carried: Option<u32>) {
		match answer {
			Ok(Saved::Saved { revision, held }) => {
				self.revision.set(revision);

				if let Some(held) = held {
					self.held.set(*held);
				}

				if let Some(change) = carried {
					self.delivery_saved(change);
				}

				if again {
					self.save();
				} else {
					self.status.set(Standing::Saved("✓ Saved".to_owned()));
				}
			}
			Ok(Saved::Conflict { by, when, did }) => {
				self.status.set(Standing::Conflict(conflict_words(
					&by,
					&when,
					did.as_deref(),
				)));
			}

			Ok(Saved::Refused(why)) if again => {
				self.refused(why);
				self.save();
			}

			Ok(Saved::Refused(why)) => self.refused(why),
			Err(why) => self.status.set(Standing::Offline(why)),
		}
	}

	/// Says why a save was refused, beside the delivery too when it was the
	/// delivery that was refused.
	fn refused(self, why: String) {
		if why.starts_with("The delivery isn't one") {
			self.scheduling().problem.set(Some(why.clone()));
		}

		self.status.set(Standing::Refused(why));
	}

	/// Asks the service to measure the fields as they are.
	#[cfg_attr(
		not(all(feature = "hydrate", target_arch = "wasm32")),
		expect(dead_code, reason = "only the browser measures")
	)]
	fn measure(self) {
		let (busy, _) = self.measuring.get_value();

		if busy {
			self.measuring.set_value((true, true));

			return;
		}

		self.measuring.set_value((true, false));
		let id = self.id.get_value();
		let message = self.message.get_untracked();

		crate::spawn(async move {
			let answer = send_preview(id, message).await;
			let (_, again) = self.measuring.get_value();
			self.measuring.set_value((false, false));

			if let Ok(proofs) = answer {
				self.proofs.set(proofs);
			}

			if again {
				self.measure();
			}
		});
	}
}

/// Sends a save to the admin's server.
#[cfg_attr(
	not(all(feature = "hydrate", target_arch = "wasm32")),
	expect(clippy::unused_async, reason = "only a browser sends anything")
)]
async fn send_save(
	id: String,
	revision: u32,
	message: MessageFields,
	audience: Option<leptoskit_notifications::SendTarget>,
	delivery: Option<crate::model::notifications::DeliveryFields>,
) -> Result<Saved, String> {
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	{
		crate::live_connection();
		leptoskit::rpc::client::call(crate::ops::ComposeSave {
			id,
			revision,
			message,
			audience,
			delivery,
		})
		.await
		.map_err(|error| error.message().to_owned())
	}
	#[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
	{
		let _ = (id, revision, message, audience, delivery);
		Err("only a browser saves".to_owned())
	}
}

/// Asks the admin's server to measure a message.
#[cfg_attr(
	not(all(feature = "hydrate", target_arch = "wasm32")),
	expect(clippy::unused_async, reason = "only a browser sends anything")
)]
async fn send_preview(id: String, message: MessageFields) -> Result<Proofs, String> {
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	{
		crate::live_connection();
		leptoskit::rpc::client::call(crate::ops::ComposePreview { id, message })
			.await
			.map_err(|error| error.message().to_owned())
	}
	#[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
	{
		let _ = (id, message);
		Err("only a browser measures".to_owned())
	}
}

/// Whether anything under Advanced is set, so it opens by itself.
fn advanced_in_use(message: &MessageFields) -> bool {
	message.sound != Sound::Platform
		|| message.badge != Badge::Leave
		|| message.priority != Priority::Platform
		|| message.silent
		|| !message.data.trim().is_empty()
		|| !message.collapse_key.trim().is_empty()
		|| !message.push_ttl.trim().is_empty()
		|| !message.channel.trim().is_empty()
}

/// The host of an `https` address: `notes.example` for
/// `https://ada@notes.example:443/x`.
fn host_of(url: &str) -> Option<&str> {
	let rest = url.strip_prefix("https://")?;
	let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
	let host = authority.rsplit('@').next().unwrap_or(authority);
	let host = host.split(':').next().unwrap_or(host);

	(!host.is_empty()).then_some(host)
}

/// What to say about a link: nothing, a warning, or why it won't do.
#[must_use]
pub(crate) fn link_note(link: &str, app_host: Option<&str>) -> Option<(Tone, String)> {
	let link = link.trim();

	if link.is_empty() || link.starts_with('/') && !link.starts_with("//") {
		return None;
	}

	let Some(host) = host_of(link) else {
		return Some((
			Tone::Bad,
			"A link is an https address or a path that starts with /.".to_owned(),
		));
	};

	match app_host {
		Some(app) if host.eq_ignore_ascii_case(app) => None,
		Some(app) => Some((
			Tone::Warn,
			format!(
				"This link leaves {app}: a tap opens {host}. The web receiver only opens \
					 links on your own site."
			),
		)),
		None => None,
	}
}

/// Why `data` won't do, when it won't: it is a JSON object or nothing.
#[must_use]
pub(crate) fn data_problem(data: &str, limit: usize) -> Option<String> {
	let data = data.trim();

	if data.is_empty() {
		return None;
	}

	if data.len() > limit {
		return Some(format!(
			"data is at most {} bytes.",
			thousands(limit as u64)
		));
	}

	match serde_json::from_str::<serde_json::Value>(data) {
		Ok(serde_json::Value::Object(_)) => None,
		Ok(_) => Some("data is a JSON object, such as {\"order\": \"42\"}.".to_owned()),
		Err(error) => Some(format!("This isn't JSON yet: {error}.")),
	}
}

/// Why a number typed into `field` won't do, when it won't.
fn number_problem(text: &str, most: u32, what: &str) -> Option<String> {
	let text = text.trim();

	if text.is_empty() {
		return None;
	}

	match text.parse::<u32>() {
		Ok(value) if value <= most => None,
		_ => Some(format!(
			"{what} is a whole number from 0 to {}. It isn't saved until it is.",
			thousands(u64::from(most))
		)),
	}
}

/// What a silent message carries that only a shown one can: the service
/// refuses these at launch.
#[must_use]
pub(crate) fn shown_only(message: &MessageFields) -> Vec<&'static str> {
	let mut fields = Vec::new();

	if !message.image.trim().is_empty() {
		fields.push("the image");
	}

	if message.sound != Sound::Platform {
		fields.push("the sound");
	}

	if !message.link.trim().is_empty() {
		fields.push("the link");
	}

	if !message.channel.trim().is_empty() {
		fields.push("the Android channel");
	}

	fields
}

/// What a silent message's author is warned of, naming what it still
/// holds that it can't carry.
fn silent_warning(message: &MessageFields) -> String {
	let mut warning = "Nothing is shown: your app's code receives data and decides. Browsers need \
	                   every push to show something, so Web Push devices are skipped, and no \
	                   inbox row is written."
		.to_owned();
	let mut shown = shown_only(message);

	if let Some(last) = shown.pop() {
		let listed = if shown.is_empty() {
			last.to_owned()
		} else {
			format!("{} and {last}", shown.join(", "))
		};

		warning += " Clear ";
		warning += &listed;
		warning += " before it's launched: a silent message can't carry them.";
	}

	warning
}

/// `text`, cut to about `most` characters for a proof.
fn clip(text: &str, most: usize) -> String {
	if text.chars().count() <= most {
		return text.to_owned();
	}

	let mut clipped: String = text.chars().take(most.saturating_sub(1)).collect();
	clipped.truncate(clipped.trim_end().len());
	clipped.push('…');
	clipped
}

/// The composer, or what the page says when there's no draft to write.
pub(crate) fn page(composer: &Composer, writing: Option<Writing>) -> Element {
	let State::Connected(draft) = &composer.state else {
		return super::notifications::unready(
			&composer.state,
			components::header(&composer.title, "A draft.", Vec::new()),
		)
		.unwrap_or_else(|| components::header(&composer.title, "A draft.", Vec::new()));
	};

	let message = writing.map_or_else(|| draft.message.clone(), |writing| writing.message.get());
	let status = writing.map_or_else(
		|| Standing::Saved(draft.saved.clone()),
		|writing| writing.status.get(),
	);
	let proofs = writing.map_or_else(|| draft.proofs.clone(), |writing| writing.proofs.get());
	let open = writing.map_or_else(
		|| advanced_in_use(&draft.message),
		|writing| writing.advanced.get(),
	);
	let title = if message.name.trim().is_empty() {
		"Untitled notification".to_owned()
	} else {
		message.name.clone()
	};
	let subtitle = if draft.editable {
		"A draft. It saves as you write, and is sent only from its review."
	} else {
		"A draft. Your account can read drafts but not change them; the main site gives the roles \
		 that can."
	};

	let mut saved = View().class("flex-row flex-wrap items-center gap-3").child(
		Status(status.words())
			.class("text-[15px] font-semibold")
			.class(status.tone().text())
			.test_id("save-status"),
	);

	if matches!(status, Standing::Conflict(_)) {
		saved = saved.child(
			components::link_button(Kind::Secondary, "Read it again", draft.edit.clone())
				.test_id("reload-draft"),
		);
	}

	View()
		.class("flex-col gap-5")
		.test_id("composer")
		.child(components::header(
			&title,
			subtitle,
			vec![components::link("All drafts", draft.back.clone())],
		))
		.child(saved)
		.child(
			View()
				.class("flex-row items-start gap-5 max-xl:flex-col")
				.child(margin_rail(vec![
					message_card(draft, &message, open, writing),
					audience::card(draft, writing),
					delivery::card(draft, writing),
					review::card(draft, writing),
				]))
				.child(
					View()
						.class("w-[380px] shrink-0 flex-col gap-4 max-xl:w-full")
						.child(proofs_card(draft, &message, &proofs)),
				),
		)
}

/// Draws with the draft's Workings: as the page holds it, or as it was
/// drawn.
pub(crate) fn composing<R>(
	draft: &Draft,
	writing: Option<Writing>,
	draw: impl FnOnce(&Composing<'_>) -> R,
) -> R {
	match writing {
		Some(writing) => writing.composing(draw),
		None => draw(&Composing {
			id: &draft.id,
			revision: draft.revision,
			by: &draft.by,
			held: &draft.held,
			proofs: &draft.proofs,
			estimate: &draft.estimate,
		}),
	}
}

/// The cards, down a margin rail that echoes the Workings rail: a mint dot
/// beside each card, joined by the line. Phones have no margin for it.
fn margin_rail(cards: Vec<Element>) -> Element {
	let count = cards.len();
	let mut column = View()
		.class("min-w-0 flex-1 flex-col max-xl:w-full")
		.test_id("margin-rail");

	for (index, card) in cards.into_iter().enumerate() {
		let line = match index {
			0 => "absolute left-[6px] top-6 bottom-0 w-0.5 bg-[var(--admin-mint)]",

			last if last + 1 == count => {
				"absolute left-[6px] top-0 h-6 w-0.5 bg-[var(--admin-mint)]"
			}

			_ => "absolute left-[6px] top-0 bottom-0 w-0.5 bg-[var(--admin-mint)]",
		};

		column = column.child(
			View()
				.class("flex-row gap-3")
				.child(
					View()
						.class("relative w-3.5 shrink-0 max-sm:hidden")
						.aria_hidden(true)
						.child(View().class(line))
						.child(View().class(
							"absolute left-0 top-[18px] h-3.5 w-3.5 rounded-full border-[3px] \
							 border-[var(--admin-mint)] bg-[var(--admin-surface)]",
						)),
				)
				.child(
					View()
						.class("min-w-0 flex-1 flex-col")
						.class(if index + 1 == count { "" } else { "pb-5" })
						.child(card),
				),
		);
	}

	column
}

/// A setter of one of the message's text fields.
type Put = fn(&mut MessageFields, String);

/// A labelled field: its label, the input, its help, a byte counter, and
/// what's wrong or worth knowing about what it holds.
struct Labelled<'a> {
	id: &'a str,
	label: &'a str,
	help: Option<String>,
	counter: Option<(usize, usize)>,
	note: Option<(Tone, String)>,
}

impl Labelled<'_> {
	fn build(self, input: Element) -> Element {
		let mut field = Field::new(format!("composer-{}", self.id), self.label);

		if let Some(help) = &self.help {
			field = field.help(help.clone());
		}

		let over = self.counter.is_some_and(|(used, most)| used > most);

		if let Some((Tone::Bad, problem)) = &self.note {
			field = field.error(problem.clone());
		}

		let mut top = View()
			.class("flex-row flex-wrap items-end justify-between gap-2")
			.child(
				field
					.label_element()
					.class("text-[15px] font-semibold text-[var(--admin-ink-2)]"),
			);

		if let Some((used, most)) = self.counter {
			top = top.child(
				Text(format!(
					"{} / {} bytes",
					thousands(used as u64),
					thousands(most as u64)
				))
				.class("text-[13px] font-medium tabular-nums")
				.class(if over {
					Tone::Bad.text()
				} else {
					"text-[var(--admin-ink-3)]"
				})
				.test_id(format!("counter:{}", self.id)),
			);
		}

		let mut column = View()
			.class("flex-col gap-1.5")
			.test_id(format!("field:{}", self.id))
			.child(top)
			.child(field.wire(input));

		if let Some(help) = field.help_element() {
			column = column.child(help.class("text-[13px] text-[var(--admin-ink-3)]"));
		}

		match (&self.note, field.error_element()) {
			(Some((Tone::Bad, _)), Some(error)) => {
				column = column.child(
					error
						.class("text-[13px] font-semibold")
						.class(Tone::Bad.text()),
				);
			}
			(Some((tone, note)), _) => {
				column = column.child(
					components::status_word(*tone, note.clone())
						.test_id(format!("note:{}", self.id)),
				);
			}
			(None, _) => {}
		}

		if over && let Some((_, most)) = self.counter {
			column = column.child(
				Text(format!(
					"Over the service's {} bytes: it won't launch like this.",
					thousands(most as u64)
				))
				.class("text-[13px] font-semibold")
				.class(Tone::Bad.text()),
			);
		}

		column
	}
}

/// A text field for one of the message's fields.
fn input(writing: Option<Writing>, editable: bool, value: &str, set: Put, lines: bool) -> Element {
	let field = if lines {
		TextArea().class("min-h-[96px]")
	} else {
		TextInput()
	};

	let field = field.class(INPUT).value(value.to_owned()).enabled(editable);

	match writing {
		Some(writing) if editable => field.on_change(move |text| {
			let text = text.to_owned();
			writing.edit(move |message| set(message, text));
		}),

		_ => field,
	}
}

/// A setter of one of the message's choices, by its place.
type Choose = fn(&mut MessageFields, usize);

/// One choice of several, as radio buttons.
fn choice(
	writing: Option<Writing>,
	editable: bool,
	id: &str,
	label: &str,
	options: &[&str],
	selected: usize,
	choose: Choose,
) -> Element {
	let mut group = leptoskit::aria::RadioGroup::new(
		format!("composer-{id}"),
		options.iter().map(|option| (*option).to_owned()),
		Some(selected),
	);

	for (index, option) in options.iter().enumerate() {
		group = group.option(
			index,
			View()
				.class("flex-row items-center gap-2 rounded-lg px-2 py-1 cursor-pointer")
				.child(
					View()
						.class(if index == selected {
							style::RADIO_CHOSEN
						} else {
							style::RADIO
						})
						.aria_hidden(true),
				)
				.child(Text((*option).to_owned()).class("text-[15px] text-[var(--admin-ink)]")),
		);
	}

	if let Some(writing) = writing.filter(|_| editable) {
		group = group.on_change(move |index| writing.edit(move |message| choose(message, index)));
	}

	View()
		.class("flex-col gap-1")
		.test_id(format!("field:{id}"))
		.child(Text(label.to_owned()).class("text-[15px] font-semibold text-[var(--admin-ink-2)]"))
		.child(
			Element::from(group)
				.aria_label(label.to_owned())
				.class("flex-row flex-wrap gap-x-2"),
		)
}

/// Card 1: the message.
fn message_card(
	draft: &Draft,
	message: &MessageFields,
	open: bool,
	writing: Option<Writing>,
) -> Element {
	let limits: &Limits = &draft.limits;
	let editable = draft.editable;
	let text = |set: Put, value: &str| input(writing, editable, value, set, false);

	let name = Labelled {
		id: "name",
		label: "Internal name",
		help: Some("Only the people writing it see this.".to_owned()),
		counter: Some((message.name.len(), limits.name)),
		note: message
			.name
			.trim()
			.is_empty()
			.then(|| (Tone::Bad, "A draft needs a name to save.".to_owned())),
	}
	.build(text(|m, v| m.name = v, &message.name));
	let category = Labelled {
		id: "category",
		label: "Category",
		help: Some(
			"What people opt out of, such as marketing or billing. Someone who opted out of it \
			 won't get this."
				.to_owned(),
		),
		counter: Some((message.category.len(), limits.category)),
		note: None,
	}
	.build(text(|m, v| m.category = v, &message.category));
	let title = Labelled {
		id: "title",
		label: "Title",
		help: None,
		counter: Some((message.title.len(), limits.title)),
		note: None,
	}
	.build(text(|m, v| m.title = v, &message.title));
	let body = Labelled {
		id: "body",
		label: "Body",
		help: Some("Limits are in bytes, not letters: é is two, and most emoji four.".to_owned()),
		counter: Some((message.body.len(), limits.body)),
		note: None,
	}
	.build(input(
		writing,
		editable,
		&message.body,
		|m, v| m.body = v,
		true,
	));
	let image_problem = {
		let image = message.image.trim();
		(!image.is_empty() && host_of(image).is_none())
			.then(|| (Tone::Bad, "An image is an https address.".to_owned()))
	};
	let image = Labelled {
		id: "image",
		label: "Image",
		help: Some(
			"An https address. iOS shows it only when your app has a Notification Service \
			 Extension; Android and the web show it as it is."
				.to_owned(),
		),
		counter: Some((message.image.len(), limits.url)),
		note: image_problem,
	}
	.build(text(|m, v| m.image = v, &message.image));
	let link = Labelled {
		id: "link",
		label: "Link",
		help: Some(
			"Where a tap goes: a path in your app, such as /orders/42, or an https address."
				.to_owned(),
		),
		counter: Some((message.link.len(), limits.url)),
		note: link_note(&message.link, draft.app_host.as_deref()),
	}
	.build(text(|m, v| m.link = v, &message.link));

	let toggle = writing.map(|writing| writing.advanced);
	let button = DisclosureButton("composer-advanced", "Advanced", open, move |open| {
		if let Some(advanced) = toggle {
			advanced.set(open);
		}
	})
	.class(style::BUTTON_QUIET)
	.class("self-start")
	.test_id("advanced");

	components::card("1 · Message")
		.station(crate::send_workings::DRAWER, "Write", "SendSpec")
		.test_id("composer-message")
		.child(name)
		.child(category)
		.child(title)
		.child(body)
		.child(image)
		.child(link)
		.child(button)
		.child(
			DisclosurePanel("composer-advanced", open)
				.class("flex-col gap-4 border-l-2 border-[var(--admin-line)] pl-4")
				.test_id("advanced-panel")
				.children(advanced(draft, message, writing)),
		)
		.build()
}

/// What Advanced holds: sound, badge, priority, silent data, data,
/// collapse key, push lifetime, and the Android channel.
fn advanced(draft: &Draft, message: &MessageFields, writing: Option<Writing>) -> Vec<Element> {
	let limits = &draft.limits;
	let editable = draft.editable;
	let text = |set: Put, value: &str| input(writing, editable, value, set, false);
	let mut fields = Vec::new();

	fields.push(choice(
		writing,
		editable,
		"kind",
		"What it is",
		&["A notification", "A silent data message"],
		usize::from(message.silent),
		|m, index| m.silent = index == 1,
	));

	if message.silent {
		fields.push(
			components::status_word(Tone::Warn, silent_warning(message)).test_id("silent-warning"),
		);
	}

	fields.push(choice(
		writing,
		editable,
		"sound",
		"Sound",
		&[
			"The platform decides",
			"The default sound",
			"No sound",
			"One of your app's",
		],
		match message.sound {
			Sound::Platform => 0,
			Sound::Default => 1,
			Sound::Silent => 2,
			Sound::Named => 3,
		},
		|m, index| {
			m.sound = [Sound::Platform, Sound::Default, Sound::Silent, Sound::Named][index.min(3)];
		},
	));

	if message.sound == Sound::Named {
		fields.push(
			Labelled {
				id: "sound-name",
				label: "Sound's name",
				help: Some(
					"chime.aiff on Apple platforms, the raw resource name on Android.".to_owned(),
				),
				counter: Some((message.sound_name.len(), limits.sound)),
				note: None,
			}
			.build(text(|m, v| m.sound_name = v, &message.sound_name)),
		);
	}

	fields.push(choice(
		writing,
		editable,
		"badge",
		"Badge",
		&["Leave it", "A number", "Their unread count"],
		match message.badge {
			Badge::Leave => 0,
			Badge::Number => 1,
			Badge::Unread => 2,
		},
		|m, index| m.badge = [Badge::Leave, Badge::Number, Badge::Unread][index.min(2)],
	));

	if message.badge == Badge::Number {
		fields.push(
			Labelled {
				id: "badge-number",
				label: "Badge number",
				help: Some("0 clears it.".to_owned()),
				counter: None,
				note: number_problem(&message.badge_number, u32::MAX, "A badge")
					.map(|problem| (Tone::Bad, problem)),
			}
			.build(text(|m, v| m.badge_number = v, &message.badge_number)),
		);
	}

	fields.push(choice(
		writing,
		editable,
		"priority",
		"Priority",
		&[
			"Each platform's default",
			"High: wake the device now",
			"Normal: save battery",
		],
		match message.priority {
			Priority::Platform => 0,
			Priority::High => 1,
			Priority::Normal => 2,
		},
		|m, index| {
			m.priority = [Priority::Platform, Priority::High, Priority::Normal][index.min(2)];
		},
	));

	fields.extend(delivery_hints(draft, message, writing));

	fields
}

/// Advanced's typed fields: data, collapse key, push lifetime, and the
/// Android channel.
fn delivery_hints(
	draft: &Draft,
	message: &MessageFields,
	writing: Option<Writing>,
) -> Vec<Element> {
	let limits = &draft.limits;
	let editable = draft.editable;
	let text = |set: Put, value: &str| input(writing, editable, value, set, false);
	let mut fields = Vec::new();

	fields.push(
		Labelled {
			id: "data",
			label: "Data",
			help: Some(
				"A JSON object your app's code receives with it, such as {\"order\": \"42\"}."
					.to_owned(),
			),
			counter: Some((message.data.trim().len(), limits.data)),
			note: data_problem(&message.data, limits.data).map(|problem| (Tone::Bad, problem)),
		}
		.build(input(
			writing,
			editable,
			&message.data,
			|m, v| m.data = v,
			true,
		)),
	);
	fields.push(
		Labelled {
			id: "collapse-key",
			label: "Collapse key",
			help: Some(
				"A later push with the same key replaces this one if a device hasn't shown it \
				 yet. Letters, digits, - and _."
					.to_owned(),
			),
			counter: Some((message.collapse_key.len(), limits.collapse_key)),
			note: None,
		}
		.build(text(|m, v| m.collapse_key = v, &message.collapse_key)),
	);
	fields.push(
		Labelled {
			id: "push-ttl",
			label: "Push lifetime, in seconds",
			help: Some(format!(
				"How long a provider may hold the push for a device it can't reach, up to {} (28 \
				 days). 0 is now or never. Empty leaves it to the expiry and each provider.",
				thousands(u64::from(limits.push_ttl))
			)),
			counter: None,
			note: number_problem(&message.push_ttl, limits.push_ttl, "A push lifetime")
				.map(|problem| (Tone::Bad, problem)),
		}
		.build(text(|m, v| m.push_ttl = v, &message.push_ttl)),
	);
	fields.push(
		Labelled {
			id: "channel",
			label: "Android channel",
			help: Some(
				"The id your app gave the channel when it configured it. A channel the device \
				 doesn't have falls back to your app's default."
					.to_owned(),
			),
			counter: Some((message.channel.len(), limits.channel)),
			note: None,
		}
		.build(text(|m, v| m.channel = v, &message.channel)),
	);

	fields
}

/// The proofs: how each device shows it, drawn in ink and paper, each with
/// the bytes the service measured.
fn proofs_card(draft: &Draft, message: &MessageFields, proofs: &Proofs) -> Element {
	let mut card = components::card("Proofs")
		.aside("approximate")
		.station(crate::send_workings::DRAWER, "Deliver", "preview_push")
		.test_id("proofs")
		.child(
			Text(
				"Drawn on paper, not by each device: where lines break is approximate. The bytes \
				 are the service's own, measured by the code that sends.",
			)
			.class(style::MUTED),
		);

	if let Some(why) = &proofs.unmeasured {
		card = card.child(
			Text(format!("Not measured yet: {why}."))
				.class(style::MUTED)
				.test_id("unmeasured"),
		);
	}

	card.child(proof(
		"iOS lock screen",
		"proof:ios",
		if message.silent {
			silent()
		} else {
			ios(draft, message)
		},
		meter(proofs, Provider::Apns),
	))
	.child(proof(
		"Android shade",
		"proof:android",
		if message.silent {
			silent()
		} else {
			android(draft, message)
		},
		meter(proofs, Provider::Fcm),
	))
	.child(proof(
		"Web and macOS banner",
		"proof:web",
		if message.silent {
			dashed("Not sent: browsers need every push to show something.")
		} else {
			banner(draft, message)
		},
		meter(proofs, Provider::WebPush),
	))
	.child(proof(
		"Inbox row",
		"proof:inbox",
		if message.silent {
			dashed("No inbox row: a silent message writes none.")
		} else {
			inbox(message)
		},
		Text("The inbox keeps the whole message, on every device.").class(style::LABEL),
	))
	.build()
}

/// One proof: what it is, the drawing, and its meter.
fn proof(label: &str, id: &str, drawing: Element, meter: Element) -> Element {
	View()
		.class("flex-col gap-2")
		.test_id(id)
		.child(Text(label.to_owned()).class("text-[15px] font-semibold text-[var(--admin-ink-2)]"))
		.child(drawing)
		.child(meter)
}

/// What stands where a silent message would show.
fn silent() -> Element {
	dashed("Nothing shown — your app's code receives `data`.")
}

/// A box drawn with a dashed outline. Classes have no dashed border, so
/// the outline is a rectangle stretched over the box; its stroke is fixed,
/// so the dashes stay even whatever the box's shape.
fn dashed(text: &str) -> Element {
	let mut outline = Vector(ViewBox::new(0.0, 0.0, 100.0, 100.0).expect("a valid view box"))
		.class("absolute inset-px text-[var(--admin-line-strong)]")
		.scaling(VectorScaling::Stretch)
		.aria_hidden(true);

	if let (Ok(edge), Ok(stroke)) = (
		PathData::parse("M0 0H100V100H0Z"),
		Stroke::new(Paint::CurrentColor, 2.0).and_then(|stroke| stroke.dashes(&[6.0, 4.0], 0.0)),
	) {
		outline = outline.path(VectorPath::new(edge).stroke(stroke));
	}

	View()
		.class("relative px-4 py-5 items-center")
		.test_id("proof-silent")
		.child(outline)
		.child(components::prose(text).class(style::SECONDARY))
}

/// The app's icon, as a square of ink with its first letter.
fn icon(app: &str, size: &str) -> Element {
	Text(
		components::initials(app)
			.chars()
			.next()
			.map(String::from)
			.unwrap_or_default(),
	)
	.class(size)
	.class(
		"shrink-0 rounded-lg bg-[var(--admin-ink)] text-center text-[13px] font-semibold \
		 text-[var(--admin-paper)]",
	)
	.aria_hidden(true)
}

/// Where an image would show.
fn picture(size: &str) -> Element {
	Text("image").class(size).class(
		"shrink-0 rounded-md border border-[var(--admin-line-strong)] bg-[var(--admin-sunken)] \
		 text-center text-[13px] text-[var(--admin-ink-3)]",
	)
}

fn title_or_placeholder(message: &MessageFields, most: usize) -> Element {
	if message.title.trim().is_empty() {
		Text("No title yet").class("text-[15px] font-semibold text-[var(--admin-ink-3)]")
	} else {
		Text(clip(&message.title, most)).class("text-[15px] font-semibold text-[var(--admin-ink)]")
	}
}

fn ios(draft: &Draft, message: &MessageFields) -> Element {
	let mut bubble = View()
		.class(
			"flex-row items-start gap-2.5 rounded-xl border border-[var(--admin-line-strong)] \
			 bg-[var(--admin-surface)] p-2.5",
		)
		.child(icon(&draft.app, "h-8 w-8 leading-8"))
		.child(
			View()
				.class("min-w-0 flex-1 flex-col gap-0.5")
				.child(
					View()
						.class("flex-row justify-between gap-2")
						.child(Text(clip(&draft.app, 24)).class(style::LABEL))
						.child(Text("now").class(style::LABEL)),
				)
				.child(title_or_placeholder(message, 60))
				.child(
					Text(clip(&message.body, 178)).class("text-[15px] text-[var(--admin-ink-2)]"),
				),
		);

	if !message.image.trim().is_empty() {
		bubble = bubble.child(picture("h-10 w-10 leading-10"));
	}

	View()
		.class(
			"flex-col gap-3 rounded-2xl border border-[var(--admin-line-strong)] \
			 bg-[var(--admin-sunken)] p-3",
		)
		.child(
			Text("9:41")
				.class("text-center text-2xl font-semibold text-[var(--admin-ink)]")
				.aria_hidden(true),
		)
		.child(bubble)
}

fn android(draft: &Draft, message: &MessageFields) -> Element {
	let mut row = View().class("flex-row items-start gap-2").child(
		View()
			.class("min-w-0 flex-1 flex-col gap-0.5")
			.child(title_or_placeholder(message, 45))
			.child(Text(clip(&message.body, 50)).class("text-[15px] text-[var(--admin-ink-2)]")),
	);

	if !message.image.trim().is_empty() {
		row = row.child(picture("h-10 w-10 leading-10"));
	}

	View()
		.class(
			"flex-col gap-1.5 rounded-xl border border-[var(--admin-line-strong)] \
			 bg-[var(--admin-surface)] p-3",
		)
		.child(
			View()
				.class("flex-row items-center gap-1.5")
				.child(icon(
					&draft.app,
					"h-4 w-4 leading-4 rounded-full text-[12px]",
				))
				.child(Text(format!("{} · now", clip(&draft.app, 24))).class(style::LABEL)),
		)
		.child(row)
}

fn banner(draft: &Draft, message: &MessageFields) -> Element {
	let site = draft.app_host.clone().unwrap_or_else(|| draft.app.clone());

	View()
		.class(
			"flex-row items-start gap-3 rounded-lg border border-[var(--admin-line-strong)] \
			 bg-[var(--admin-surface)] p-3",
		)
		.child(icon(&draft.app, "h-9 w-9 leading-9"))
		.child(
			View()
				.class("min-w-0 flex-1 flex-col gap-0.5")
				.child(title_or_placeholder(message, 50))
				.child(
					Text(clip(&message.body, 120)).class("text-[15px] text-[var(--admin-ink-2)]"),
				)
				.child(Text(site).class(style::LABEL)),
		)
}

fn inbox(message: &MessageFields) -> Element {
	let category = if message.category.trim().is_empty() {
		"no category yet".to_owned()
	} else {
		message.category.clone()
	};

	View()
		.class(
			"flex-row items-start gap-3 rounded-lg border border-[var(--admin-line-strong)] \
			 bg-[var(--admin-surface)] px-3 py-2.5",
		)
		.child(
			View()
				.class("mt-1.5 h-2 w-2 shrink-0 rounded-full bg-[var(--admin-ink)]")
				.aria_label("Unread"),
		)
		.child(
			View()
				.class("min-w-0 flex-1 flex-col gap-0.5")
				.child(title_or_placeholder(message, 80))
				.child(
					Text(clip(&message.body, 140)).class("text-[15px] text-[var(--admin-ink-2)]"),
				)
				.child(Text(format!("{category} · just now")).class(style::LABEL)),
		)
}

/// A provider's bytes against its limit, and what was trimmed.
fn meter(proofs: &Proofs, provider: Provider) -> Element {
	let name = provider.name();
	let Some(meter) = proofs.meter(provider) else {
		return Text(format!("{name}: not measured yet."))
			.class(style::LABEL)
			.test_id(format!("meter:{}", name.to_lowercase().replace(' ', "-")));
	};
	let id = format!("meter:{}", name.to_lowercase().replace(' ', "-"));

	if let Some(skipped) = &meter.skipped {
		return Text(format!("{name}: not sent, {skipped}."))
			.class(style::LABEL)
			.test_id(id);
	}

	let fraction = if meter.limit == 0 {
		1.0
	} else {
		f64::from(meter.bytes) / f64::from(meter.limit)
	};

	let mut column = View()
		.class("flex-col gap-1")
		.test_id(id)
		.child(
			View()
				.class("flex-row justify-between gap-2")
				.child(Text(name.to_owned()).class(style::LABEL))
				.child(
					Text(format!(
						"{} of {} bytes",
						thousands(u64::from(meter.bytes)),
						thousands(u64::from(meter.limit))
					))
					.class("text-[13px] font-medium tabular-nums text-[var(--admin-ink-2)]"),
				),
		)
		.child(components::bar(fraction.min(1.0), None));

	if !meter.trimmed.is_empty() {
		column = column.child(components::status_word(
			Tone::Warn,
			format!("Trimmed to fit: {}", meter.trimmed.join(", then ")),
		));
	}

	if !meter.fits {
		column = column.child(components::status_word(
			Tone::Bad,
			format!("Too big even trimmed: nothing goes to {name}"),
		));
	}

	column
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_link_off_the_apps_own_host_is_warned_about() {
		let app = Some("notes.example");

		assert_eq!(link_note("", app), None);
		assert_eq!(link_note("/orders/42", app), None);
		assert_eq!(link_note("https://notes.example/orders", app), None);
		assert_eq!(link_note("https://NOTES.example:443/x", app), None);

		let (tone, words) = link_note("https://elsewhere.test/x", app).unwrap();
		assert_eq!(tone, Tone::Warn);
		assert!(words.contains("leaves notes.example"), "{words}");
		assert!(words.contains("elsewhere.test"), "{words}");

		// Someone else's host behind a user name is still someone else's.
		let (tone, _) = link_note("https://notes.example@elsewhere.test/", app).unwrap();
		assert_eq!(tone, Tone::Warn);

		for wrong in [
			"http://notes.example",
			"notes.example/x",
			"//elsewhere.test",
		] {
			assert_eq!(
				link_note(wrong, app).map(|(tone, _)| tone),
				Some(Tone::Bad),
				"{wrong}"
			);
		}
	}

	#[test]
	fn data_is_a_json_object_or_nothing() {
		assert_eq!(data_problem("", 4_096), None);
		assert_eq!(data_problem(" {\"order\": \"42\"} ", 4_096), None);
		assert!(data_problem("[1]", 4_096).unwrap().contains("JSON object"));
		assert!(
			data_problem("{\"order\":", 4_096)
				.unwrap()
				.contains("isn't JSON")
		);
		assert!(
			data_problem("{\"a\":\"bcdef\"}", 8)
				.unwrap()
				.contains("at most 8 bytes")
		);
	}

	#[test]
	fn numbers_are_whole_and_bounded() {
		assert_eq!(number_problem("", 10, "A badge"), None);
		assert_eq!(number_problem(" 7 ", 10, "A badge"), None);
		assert!(number_problem("11", 10, "A badge").is_some());
		assert!(number_problem("-1", 10, "A badge").is_some());
		assert!(number_problem("seven", 10, "A badge").is_some());
	}

	#[test]
	fn a_silent_message_names_what_it_cant_carry() {
		let message = MessageFields {
			silent: true,
			image: "https://notes.example/a.png".into(),
			sound: Sound::Default,
			..MessageFields::default()
		};

		assert_eq!(shown_only(&message), ["the image", "the sound"]);
		assert_eq!(shown_only(&MessageFields::default()), Vec::<&str>::new());
		assert!(
			silent_warning(&message).ends_with(
				"Clear the image and the sound before it's launched: a silent message can't carry \
				 them."
			),
			"{}",
			silent_warning(&message)
		);
		assert!(silent_warning(&MessageFields::default()).ends_with("no inbox row is written."));
	}

	#[test]
	fn a_proof_clips_long_text_and_keeps_short_text() {
		assert_eq!(clip("Half price", 20), "Half price");
		assert_eq!(clip("Half price today only", 11), "Half price…");
		assert_eq!(clip("ééééé", 3), "éé…");
	}

	#[test]
	fn a_conflict_says_who_and_that_nothing_was_overwritten() {
		let saved = conflict_words("grace@example.com", "2 min ago", None);
		assert!(
			saved.starts_with("grace@example.com saved this draft 2 min ago"),
			"{saved}"
		);
		assert!(saved.contains("weren't overwritten"), "{saved}");

		let launched = conflict_words("grace@example.com", "just now", Some("launched"));
		assert!(
			launched.contains("launched this campaign just now"),
			"{launched}"
		);
	}
}
