//! Card 2 of the composer: who a draft goes to.
//!
//! Everyone, a topic, people who match a sentence, or specific people. The
//! sentence is built from pickers fed by the service's catalogue, and its
//! condition text sits under it on a sunken well, washed mint where a change
//! wrote it. The meter under the card is the service's estimate, asked for
//! once the choice stops changing.
//!
//! What the card holds saves with the rest of the draft, but only once it is
//! a whole audience: a half-built sentence stays on the page, and the draft
//! keeps the last whole audience it had, or none.

use std::collections::BTreeMap;
use std::sync::Arc;

use leptos::prelude::GetValue as _;
use leptos::prelude::SetValue as _;
use leptos::prelude::StoredValue;
use leptos::prelude::WithValue as _;
use leptoskit::aria::ComboBox;
use leptoskit::aria::ComboBoxOption;
use leptoskit::aria::ComboBoxPick;
use leptoskit::aria::ComboBoxState;
use leptoskit::aria::DisclosureButton;
use leptoskit::aria::DisclosurePanel;
use leptoskit::aria::Field;
use leptoskit::hooks::Action;
use leptoskit::native::Color;
use leptoskit::native::FontWeight;
use leptoskit::native::TextSpan;
use leptoskit::prelude::*;
use leptoskit_notifications::SendTarget;

use super::INPUT;
use super::Standing;
use super::Writing;
use crate::audience;
use crate::audience::Problem;
use crate::components;
use crate::components::Tone;
use crate::model::notifications::AudienceFields;
use crate::model::notifications::AudienceKind;
use crate::model::notifications::Choice;
use crate::model::notifications::ChoicesOf;
use crate::model::notifications::Clause;
use crate::model::notifications::Draft;
use crate::model::notifications::Estimate;
use crate::model::notifications::Offered;
use crate::model::notifications::Op;
use crate::model::notifications::Reach;
use crate::model::notifications::Sentence;
use crate::model::notifications::Subject;
use crate::style;

/// How long a change's wash stays on the condition's text.
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
const WASH_FOR: std::time::Duration = std::time::Duration::from_millis(1200);

/// What a change wrote into the condition's text, washed mint as the
/// Workings drawer washes a changed line.
const WASH: Color = Color::rgba(0x5e, 0xf2, 0xc2, 0x45);

/// Where the parser stopped, and everything after it.
const STOPPED: Color = Color::rgba(0xff, 0x5a, 0x6e, 0x38);

/// What "everyone" means, said beside the choice.
const EVERYONE: &str = "Everyone is every person the notifications service knows: someone your \
                        app set an attribute for, who subscribed to a topic, set a notification \
                        preference, or enrolled a device. It isn't every account on your site: \
                        someone who has done none of those isn't known to the service, and \
                        doesn't get it.";

/// What a sentence of "unless" alone means, said beside "unless".
const EXCEPT: &str = "Only “unless”, with nobody added before it, is everyone except the people \
                      it names. Like everyone, sending it needs the broadcast role.";

/// The class of a picker's field inside the sentence.
const PICKER: &str = "w-[150px] rounded-lg border border-[var(--admin-line-strong)] \
                      bg-[var(--admin-surface)] px-2 py-1 text-sm text-[var(--admin-ink)]";

/// The list a picker opens.
const LIST: &str = "flex-col min-w-[220px] rounded-lg border border-[var(--admin-line-strong)] \
                    bg-[var(--admin-surface)] p-1";

/// One option in a picker's list.
const OPTION: &str = "flex-row justify-between gap-3 rounded-md px-2 py-1 text-sm \
                      text-[var(--admin-ink)] cursor-pointer";

/// The option the arrow keys are on.
const ACTIVE: &str = "bg-[var(--admin-sunken)]";

/// A small button inside the sentence.
const SMALL: &str = "rounded-md border border-[var(--admin-line-strong)] \
                     bg-[var(--admin-surface)] px-2 py-0.5 text-xs font-semibold \
                     text-[var(--admin-ink-2)] cursor-pointer";

/// Where a clause sits in a sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
	/// Clause `.1` of part `.0`.
	Part(usize, usize),
	/// Clause `.0` after "unless".
	Unless(usize),
}

impl Slot {
	/// The id of the clause's `what` picker.
	fn id(self, what: &str) -> String {
		match self {
			Self::Part(part, clause) => format!("composer-audience-p{part}c{clause}-{what}"),
			Self::Unless(clause) => format!("composer-audience-u{clause}-{what}"),
		}
	}

	/// The clause in `sentence`.
	fn of(self, sentence: &mut Sentence) -> Option<&mut Clause> {
		match self {
			Self::Part(part, clause) => sentence.parts.get_mut(part)?.get_mut(clause),
			Self::Unless(clause) => sentence.unless.get_mut(clause),
		}
	}
}

/// The audience card's state while the page is open, kept apart from the
/// message's so the composer stays small to copy.
#[derive(Clone, Copy)]
pub(super) struct Addressing {
	/// What the card holds, whole or not.
	pub(super) fields: RwSignal<AudienceFields>,
	/// The last whole audience it held: what saves, and what the draft
	/// keeps while the card holds less.
	pub(super) target: RwSignal<Option<SendTarget>>,
	/// The audience meter.
	pub(super) estimate: RwSignal<Estimate>,
	/// Whether the audience's Advanced is open.
	pub(super) more: RwSignal<bool>,
	/// Each picker's text, and whether its list is open, by its id.
	pub(super) boxes: RwSignal<BTreeMap<String, ComboBoxState>>,
	/// What each picker fetched for what was typed in it, and whether it is
	/// still fetching.
	pub(super) lists: RwSignal<BTreeMap<String, (Vec<Choice>, bool)>>,
	/// The first page of topics and attribute keys, as the page was drawn.
	pub(super) offered: StoredValue<Offered>,
	/// The picker that last asked for options, what of, and for what text.
	pub(super) fetching: StoredValue<Option<(String, ChoicesOf, String)>>,
	/// Fetches a picker's options once typing in it stops.
	pub(super) fetch_soon: StoredValue<Action>,
	/// Whether a count is on its way, and whether the audience changed
	/// since it left.
	pub(super) estimating: StoredValue<(bool, bool)>,
	/// Counts the audience once it stops changing.
	pub(super) estimate_soon: StoredValue<Action>,
	/// The condition's text before and after the last change, while that
	/// change is washed.
	pub(super) wash: RwSignal<Option<(String, String)>>,
	/// Why "Build a sentence" left the condition written by hand.
	pub(super) switched: RwSignal<Option<String>>,
	/// How many people can be named.
	pub(super) most_people: usize,
}

impl Addressing {
	pub(super) fn new(draft: &Draft) -> Self {
		let nothing: Action = Arc::new(|| ());

		Self {
			fields: RwSignal::new(draft.audience.clone()),
			target: RwSignal::new(audience::target_of(&draft.audience, draft.most_people).ok()),
			estimate: RwSignal::new(draft.estimate.clone()),
			more: RwSignal::new(false),
			boxes: RwSignal::new(BTreeMap::new()),
			lists: RwSignal::new(BTreeMap::new()),
			offered: StoredValue::new(draft.offered.clone()),
			fetching: StoredValue::new(None),
			fetch_soon: StoredValue::new(Arc::clone(&nothing)),
			estimating: StoredValue::new((false, false)),
			estimate_soon: StoredValue::new(nothing),
			wash: RwSignal::new(None),
			switched: RwSignal::new(None),
			most_people: draft.most_people,
		}
	}
}

/// The condition's text the well shows for `fields`, when they are a
/// condition.
fn shown(fields: &AudienceFields) -> Option<String> {
	if fields.kind != Some(AudienceKind::Matching) {
		return None;
	}

	Some(if fields.by_hand {
		audience::check(&fields.text).unwrap_or_else(|_| fields.text.clone())
	} else {
		audience::write(&fields.sentence).text
	})
}

impl Writing {
	/// The audience card's state.
	pub(super) fn audience(self) -> Addressing {
		self.addressing.get_value()
	}

	/// Changes the audience with `change`. A whole audience is saved once
	/// typing stops, and counted; one that isn't stays on the page.
	fn edit_audience(self, change: impl FnOnce(&mut AudienceFields)) {
		if !self.editable || matches!(self.status.get_untracked(), Standing::Conflict(_)) {
			return;
		}

		let before = self.audience().fields.with_untracked(shown);
		self.audience().fields.update(change);
		let fields = self.audience().fields.get_untracked();

		match audience::target_of(&fields, self.audience().most_people) {
			Ok(target) => {
				if self
					.audience()
					.target
					.with_untracked(|saved| saved.as_ref() != Some(&target))
				{
					self.audience().target.set(Some(target));
					self.status.set(Standing::Saving);
					(self.save_soon.get_value())();
				}

				(self.audience().estimate_soon.get_value())();
			}
			Err(_) => {
				self.audience().estimate.set(Estimate::Uncounted(
					"It's counted once the audience is whole.".to_owned(),
				));
			}
		}

		if let (Some(before), Some(after)) = (before, shown(&fields))
			&& before != after
		{
			self.wash(before, after);
		}
	}

	/// Changes the sentence's shape: pickers move, so what they held is
	/// forgotten.
	fn reshape(self, change: impl FnOnce(&mut Sentence)) {
		self.audience().boxes.set(BTreeMap::new());
		self.audience().lists.set(BTreeMap::new());
		self.edit_audience(|fields| change(&mut fields.sentence));
	}

	/// Changes the clause at `slot`.
	fn edit_clause(self, slot: Slot, change: impl FnOnce(&mut Clause)) {
		self.edit_audience(|fields| {
			if let Some(clause) = slot.of(&mut fields.sentence) {
				change(clause);
			}
		});
	}

	/// Washes what a change wrote into the condition's text, for a moment.
	fn wash(self, before: String, after: String) {
		let wash = self.audience().wash;
		#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
		let clear = {
			let now = after.clone();
			move || {
				if wash.with_untracked(|wash| wash.as_ref().is_some_and(|(_, was)| *was == now)) {
					wash.set(None);
				}
			}
		};
		wash.set(Some((before, after)));

		#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
		if leptos::prelude::set_timeout(clear, WASH_FOR).is_err() {
			wash.set(None);
		}
	}

	/// Asks the service how many people the audience reaches now, once
	/// at a time; a change while it asks asks again after.
	#[cfg_attr(
		not(all(feature = "hydrate", target_arch = "wasm32")),
		expect(dead_code, reason = "only the browser counts")
	)]
	pub(super) fn count(self) {
		let (busy, _) = self.audience().estimating.get_value();

		if busy {
			self.audience().estimating.set_value((true, true));
			return;
		}

		let Ok(target) = audience::target_of(
			&self.audience().fields.get_untracked(),
			self.audience().most_people,
		) else {
			return;
		};
		let category = self
			.message
			.with_untracked(|message| message.category.clone());
		self.audience().estimating.set_value((true, false));

		crate::spawn(async move {
			let answer = send_estimate(target.clone(), category).await;
			let (_, again) = self.audience().estimating.get_value();
			self.audience().estimating.set_value((false, false));

			if again {
				self.count();
				return;
			}

			// Only the audience the card still holds.
			let now = audience::target_of(
				&self.audience().fields.get_untracked(),
				self.audience().most_people,
			)
			.ok();

			if now.as_ref() == Some(&target) {
				self.audience().estimate.set(match answer {
					Ok(reach) => Estimate::Counted(reach),
					Err(why) => Estimate::Uncounted(why),
				});
			}
		});
	}

	/// Asks for picker `id`'s options for `prefix` once typing stops.
	fn fetch(self, id: String, of: ChoicesOf, prefix: String) {
		self.audience().lists.update(|lists| {
			lists.entry(id.clone()).or_default().1 = true;
		});
		self.audience().fetching.set_value(Some((id, of, prefix)));
		(self.audience().fetch_soon.get_value())();
	}

	/// Fetches what the last picker typed in asked for.
	#[cfg_attr(
		not(all(feature = "hydrate", target_arch = "wasm32")),
		expect(dead_code, reason = "only the browser fetches")
	)]
	pub(super) fn fetch_now(self) {
		let Some((id, of, prefix)) = self.audience().fetching.get_value() else {
			return;
		};
		self.audience().fetching.set_value(None);

		crate::spawn(async move {
			let choices = send_choices(of, prefix).await.unwrap_or_default();
			self.audience().lists.update(|lists| {
				lists.insert(id, (choices, false));
			});
		});
	}
}

/// Asks the admin's server how many people `target` reaches.
#[cfg_attr(
	not(all(feature = "hydrate", target_arch = "wasm32")),
	expect(clippy::unused_async, reason = "only a browser sends anything")
)]
async fn send_estimate(target: SendTarget, category: String) -> Result<Reach, String> {
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	{
		crate::live_connection();
		leptoskit::rpc::client::call(crate::ops::ComposeEstimate { target, category })
			.await
			.map_err(|error| error.message().to_owned())
	}
	#[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
	{
		let _ = (target, category);
		Err("only a browser counts".to_owned())
	}
}

/// Asks the admin's server what a picker offers.
#[cfg_attr(
	not(all(feature = "hydrate", target_arch = "wasm32")),
	expect(clippy::unused_async, reason = "only a browser sends anything")
)]
async fn send_choices(of: ChoicesOf, prefix: String) -> Result<Vec<Choice>, String> {
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	{
		crate::live_connection();
		leptoskit::rpc::client::call(crate::ops::ComposeChoices { of, prefix })
			.await
			.map_err(|error| error.message().to_owned())
	}
	#[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
	{
		let _ = (of, prefix);
		Err("only a browser fetches".to_owned())
	}
}

/// Card 2: who it goes to, and how many people that is.
pub(super) fn card(draft: &Draft, writing: Option<Writing>) -> Element {
	let fields = writing.map_or_else(
		|| draft.audience.clone(),
		|writing| writing.audience().fields.get(),
	);
	let estimate = writing.map_or_else(
		|| draft.estimate.clone(),
		|writing| writing.audience().estimate.get(),
	);
	let card = components::card("2 · Audience")
		.station(crate::send_workings::DRAWER, "Address", "SendTarget")
		.test_id("composer-audience");

	let Some(writing) = writing.filter(|_| draft.editable) else {
		return card
			.children(read_only(&fields))
			.child(meter(&estimate))
			.build();
	};

	let more = writing.audience().more.get() || fields.kind == Some(AudienceKind::People);
	let mut card = card.child(kinds(writing, &fields)).child(
		DisclosureButton("composer-audience-more", "Advanced", more, move |open| {
			writing.audience().more.set(open);
		})
		.class(style::BUTTON_QUIET)
		.class("self-start")
		.test_id("audience-more"),
	);
	card = card.child(
		DisclosurePanel("composer-audience-more", more)
			.class("flex-col gap-2 border-l-2 border-[var(--admin-line)] pl-4")
			.test_id("audience-more-panel")
			.child(
				Button("Specific people")
					.aria_pressed(fields.kind == Some(AudienceKind::People))
					.class(if fields.kind == Some(AudienceKind::People) {
						style::BUTTON_PRIMARY
					} else {
						style::BUTTON_SECONDARY
					})
					.class("self-start")
					.test_id("audience:people")
					.on_press(move || {
						writing.edit_audience(|fields| fields.kind = Some(AudienceKind::People));
					}),
			)
			.child(
				Text(format!(
					"Up to {} people, named by the ids your app gives them in the service.",
					crate::analytics::format::thousands(draft.most_people as u64)
				))
				.class(style::MUTED),
			),
	);

	card = match fields.kind {
		None => card.child(
			Text("Choose who it goes to. Nothing is sent from here yet.").class(style::MUTED),
		),
		Some(AudienceKind::Everyone) => card.child(
			Text(EVERYONE)
				.class(style::SECONDARY)
				.test_id("everyone-note"),
		),
		Some(AudienceKind::Topic) => card.child(topic(writing, &fields)),
		Some(AudienceKind::Matching) => card.children(matching(writing, &fields)),
		Some(AudienceKind::People) => card.child(people(writing, draft, &fields)),
	};

	card = card.child(meter(&estimate));

	if let Err(why) = audience::target_of(&fields, draft.most_people)
		&& fields.kind.is_some()
	{
		let keeps = writing
			.audience()
			.target
			.with(|target| audience::words(target.as_ref()));
		card = card.child(
			Text(format!(
				"Not saved yet: {why} Until it is, the draft keeps {keeps}."
			))
			.class(style::MUTED)
			.test_id("audience-kept"),
		);
	}

	card.build()
}

/// The three audiences everyone sees, as radio buttons.
fn kinds(writing: Writing, fields: &AudienceFields) -> Element {
	let options = ["Everyone", "A topic", "People who match…"];
	let kinds = [
		AudienceKind::Everyone,
		AudienceKind::Topic,
		AudienceKind::Matching,
	];
	let selected = kinds.iter().position(|kind| fields.kind == Some(*kind));
	let mut group = leptoskit::aria::RadioGroup::new(
		"composer-audience-kind",
		options.iter().map(|option| (*option).to_owned()),
		selected,
	);

	for (index, option) in options.iter().enumerate() {
		group = group.option(
			index,
			View()
				.class("flex-row items-center gap-2 rounded-lg px-2 py-1 cursor-pointer")
				.child(
					View()
						.class(if Some(index) == selected {
							"h-4 w-4 shrink-0 rounded-full border-[5px] border-[var(--admin-ink)]"
						} else {
							"h-4 w-4 shrink-0 rounded-full border-2 \
							 border-[var(--admin-line-strong)]"
						})
						.aria_hidden(true),
				)
				.child(Text((*option).to_owned()).class("text-sm text-[var(--admin-ink)]")),
		);
	}

	group = group.on_change(move |index| {
		writing.edit_audience(|fields| fields.kind = kinds.get(index).copied());
	});

	View()
		.class("flex-col gap-1")
		.test_id("field:audience")
		.child(Text("Who it goes to").class("text-sm font-semibold text-[var(--admin-ink-2)]"))
		.child(
			Element::from(group)
				.aria_label("Who it goes to")
				.class("flex-row flex-wrap gap-x-2"),
		)
}

/// What a picker does with typed text that names none of its options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Typed {
	/// Nothing: only an option can be picked.
	Options,
	/// It can be picked as it is.
	Custom,
	/// It is the value as it is typed, without picking it.
	Live,
}

/// A picker: a combobox over `options`, whose state lives in the
/// composer while the page is open.
struct Picker {
	id: String,
	/// What it asks for: `Topic`, `Value`.
	label: String,
	/// What it holds, shown until someone types.
	value: String,
	options: Vec<Choice>,
	/// Whether the options are still on their way.
	loading: bool,
	/// Whether the list narrows to what is typed itself, rather than the
	/// service narrowing it.
	filter: bool,
	/// What typed text that names no option comes to.
	typed: Typed,
	/// Where to ask for the options of what is typed.
	fetch: Option<ChoicesOf>,
	/// What the list says when it is empty.
	empty: &'static str,
}

impl Picker {
	fn new(id: String, label: &str, value: &str, options: Vec<Choice>) -> Self {
		Self {
			id,
			label: label.to_owned(),
			value: value.to_owned(),
			options,
			loading: false,
			filter: true,
			typed: Typed::Options,
			fetch: None,
			empty: "No matches",
		}
	}

	/// The combobox, which calls `pick` with what was picked: an option's
	/// label, or typed text where that is allowed.
	fn build(
		self,
		writing: Writing,
		pick: impl Fn(String) + Clone + Send + Sync + 'static,
	) -> Element {
		let state = writing
			.audience()
			.boxes
			.with(|boxes| boxes.get(&self.id).cloned())
			.unwrap_or_else(|| ComboBoxState {
				text: self.value.clone(),
				open: false,
				active: None,
			});
		let labels: Vec<(String, bool)> = self
			.options
			.iter()
			.map(|choice| (choice.label.clone(), choice.targetable))
			.collect();
		let options = self.options.into_iter().map(|choice| {
			let option = ComboBoxOption::new(choice.label);

			if choice.targetable {
				option.detail(choice.detail)
			} else {
				option.detail("Can't be targeted").disabled(true)
			}
		});
		let placeholder = self.label.to_lowercase();
		let (id, fetch, live) = (
			self.id.clone(),
			self.fetch.clone(),
			self.typed == Typed::Live,
		);
		let changed = {
			let (id, fetch) = (id.clone(), fetch.clone());
			move |next: ComboBoxState| {
				let opened = next.open
					&& !writing
						.audience()
						.boxes
						.with_untracked(|boxes| boxes.get(&id).is_some_and(|state| state.open));
				let unasked = writing
					.audience()
					.lists
					.with_untracked(|lists| !lists.contains_key(&id));

				if opened
					&& unasked && let Some(of) = fetch.clone()
				{
					writing.fetch(id.clone(), of, String::new());
				}

				writing.audience().boxes.update(|boxes| {
					boxes.insert(id.clone(), next);
				});
			}
		};
		let typed = {
			let (id, labels, pick) = (id.clone(), labels.clone(), pick.clone());
			move |text: &str| {
				if let Some(of) = fetch.clone() {
					writing.fetch(id.clone(), of, text.to_owned());
				}

				let named = labels
					.iter()
					.any(|(label, targetable)| *targetable && label == text);

				if live || named {
					pick(text.to_owned());
				}
			}
		};
		let picked = move |picked: ComboBoxPick| match picked {
			ComboBoxPick::Option(index) => {
				if let Some((label, _)) = labels.get(index) {
					pick(label.clone());
				}
			}
			ComboBoxPick::Custom(text) => pick(text),
		};

		ComboBox::new(id, state)
			.input(
				TextInput()
					.class(PICKER)
					.aria_label(self.label)
					.placeholder(placeholder),
			)
			.options(options)
			.filter(self.filter)
			.allow_custom(self.typed != Typed::Options)
			.loading(self.loading)
			.empty_text(self.empty)
			.list_class(LIST)
			.option_class(OPTION)
			.active_class(ACTIVE)
			.on_change(changed)
			.on_input(typed)
			.on_pick(picked)
			.into()
	}
}

/// The topic picker, for "A topic".
fn topic(writing: Writing, fields: &AudienceFields) -> Element {
	let id = "composer-audience-topic".to_owned();
	let field = Field::new(id.clone(), "Topic").help(
		"Only topics someone is subscribed to are listed: a topic nobody holds doesn't exist yet.",
	);
	let (options, loading) = topics(writing, &id);
	let mut picker = Picker::new(id, "Topic", &fields.topic, options);
	picker.loading = loading;
	picker.filter = false;
	picker.fetch = Some(ChoicesOf::Topics);
	let combobox = picker.build(writing, move |topic| {
		writing.edit_audience(|fields| fields.topic = topic);
	});
	let mut column = View()
		.class("flex-col gap-1.5")
		.test_id("field:topic")
		.child(
			field
				.label_element()
				.class("text-sm font-semibold text-[var(--admin-ink-2)]"),
		)
		.child(combobox);

	if let Some(help) = field.help_element() {
		column = column.child(help.class("text-xs text-[var(--admin-ink-3)]"));
	}

	column
}

/// The topics a topic picker offers: what it fetched for its text, or the
/// first page.
fn topics(writing: Writing, id: &str) -> (Vec<Choice>, bool) {
	writing
		.audience()
		.lists
		.with(|lists| lists.get(id).cloned())
		.unwrap_or_else(|| {
			(
				writing
					.audience()
					.offered
					.with_value(|offered| offered.topics.clone()),
				false,
			)
		})
}

/// "People who match…": the sentence, or the condition by hand, and its
/// text on a well.
fn matching(writing: Writing, fields: &AudienceFields) -> Vec<Element> {
	let mut out = Vec::new();
	let by_hand = fields.by_hand;
	let mode = |label: &'static str, pressed: bool, hand: bool, id: &'static str| {
		Button(label)
			.aria_pressed(pressed)
			.class(if pressed {
				style::BUTTON_PRIMARY
			} else {
				style::BUTTON_SECONDARY
			})
			.test_id(id)
			.on_press(move || {
				if hand {
					writing.switch_to_hand();
				} else {
					writing.switch_to_sentence();
				}
			})
	};

	out.push(
		View()
			.class("flex-row flex-wrap gap-2")
			.aria_label("How the condition is written")
			.role(leptoskit::native::Role::Group)
			.child(mode(
				"Build a sentence",
				!by_hand,
				false,
				"audience:sentence",
			))
			.child(mode("Write it yourself", by_hand, true, "audience:by-hand")),
	);

	if let Some(note) = writing.audience().switched.get() {
		out.push(components::status_word(Tone::Warn, note).test_id("audience-switched"));
	}

	let (text, problem) = if by_hand {
		let id = "composer-audience-text";
		let field = Field::new(id, "Condition").help(
			"The grammar the service reads: 'news.sports' in topics, user.plan == 'pro', \
			 device.platform == 'apns', has(user.beta), with &&, ||, ! and brackets.",
		);
		let area = TextArea()
			.class(INPUT)
			.class("min-h-[96px] font-[var(--admin-font-mono)]")
			.value(fields.text.clone())
			.on_change(move |text| {
				let text = text.to_owned();
				writing.edit_audience(move |fields| fields.text = text);
			});
		let mut column = View()
			.class("flex-col gap-1.5")
			.test_id("field:condition")
			.child(
				field
					.label_element()
					.class("text-sm font-semibold text-[var(--admin-ink-2)]"),
			)
			.child(field.wire(area));

		if let Some(help) = field.help_element() {
			column = column.child(help.class("text-xs text-[var(--admin-ink-3)]"));
		}

		out.push(column);

		match audience::check(&fields.text) {
			Ok(text) => (text, None),
			Err(problem) => (fields.text.clone(), Some(problem)),
		}
	} else {
		out.push(sentence(writing, &fields.sentence));
		let written = audience::write(&fields.sentence);
		(written.text, written.problem)
	};

	let wash = writing.audience().wash.with(|wash| {
		wash.as_ref()
			.filter(|(_, after)| *after == text)
			.and_then(|(before, after)| audience::changed(before, after))
	});
	out.push(well(&text, problem.as_ref(), wash));

	if let Some(problem) = problem {
		out.push(
			Text(problem.words())
				.class("text-xs font-semibold")
				.class(if problem.offset.is_some() {
					Tone::Bad.text()
				} else {
					"text-[var(--admin-ink-3)]"
				})
				.test_id("condition-problem"),
		);
	}

	out
}

impl Writing {
	/// Writes the sentence out as text, to carry on by hand.
	fn switch_to_hand(self) {
		self.audience().switched.set(None);
		self.edit_audience(|fields| {
			let written = audience::write(&fields.sentence);

			if !fields.sentence.parts.is_empty() || !fields.sentence.unless.is_empty() {
				fields.text = written.text;
			}

			fields.by_hand = true;
		});
	}

	/// Reads the text back into a sentence, when the builder can show it;
	/// otherwise says why it stays written by hand.
	fn switch_to_sentence(self) {
		let text = self
			.audience()
			.fields
			.with_untracked(|fields| fields.text.clone());

		if text.trim().is_empty() {
			self.audience().switched.set(None);
			self.edit_audience(|fields| fields.by_hand = false);
			return;
		}

		let read = audience::read(&text);

		match read.as_ref().ok().and_then(audience::sentence_of) {
			Some(sentence) => {
				self.audience().switched.set(None);
				self.audience().boxes.set(BTreeMap::new());
				self.audience().lists.set(BTreeMap::new());
				self.edit_audience(|fields| {
					fields.sentence = sentence;
					fields.by_hand = false;
				});
			}
			None if read.is_err() => {
				self.audience().switched.set(Some(
					"This doesn't parse yet, so it can't become a sentence. Fix it here first."
						.to_owned(),
				));
			}
			None => {
				self.audience().switched.set(Some(
					"This condition doesn't fit the sentence: it nests a group inside a group, or \
					 negates something other than a last “unless”. It stays written by hand."
						.to_owned(),
				));
			}
		}
	}
}

/// The sentence: "People" and its parts, then "unless" and what rules
/// people out, with buttons that add to it. With nothing but "unless", it
/// starts with "Everyone".
fn sentence(writing: Writing, sentence: &Sentence) -> Element {
	let join = sentence.join;
	let head = if sentence.parts.is_empty() && !sentence.unless.is_empty() {
		"Everyone"
	} else {
		"People"
	};
	let mut lines = View()
		.class("flex-col gap-2")
		.test_id("sentence")
		.child(Text(head).class("text-sm font-semibold text-[var(--admin-ink)]"));

	for (index, part) in sentence.parts.iter().enumerate() {
		let mut line = View()
			.class("flex-row flex-wrap items-center gap-2")
			.test_id(format!("part:{index}"));

		if index > 0 {
			line = line.child(
				Button(join.word())
					.aria_label(format!(
						"Join the parts with “{}” instead of “{}”",
						join.other().word(),
						join.word()
					))
					.class(SMALL)
					.test_id("join")
					.on_press(move || {
						writing.reshape(|sentence| sentence.join = sentence.join.other());
					}),
			);
		}

		let mut group = View().class(if part.len() > 1 {
			"flex-row flex-wrap items-center gap-2 rounded-lg border border-[var(--admin-line)] \
			 px-2 py-1"
		} else {
			"flex-row flex-wrap items-center gap-2"
		});

		for (at, clause) in part.iter().enumerate() {
			if at > 0 {
				group = group.child(Text(join.other().word()).class(style::LABEL));
			}

			group = group.child(clause_row(writing, Slot::Part(index, at), clause));
		}

		let subject = part
			.last()
			.map_or(Subject::Attribute, |clause| clause.subject);
		line = line.child(group).child(
			Button(format!("+ {}", join.other().word()))
				.aria_label(format!(
					"Add another clause to this part, joined by “{}”",
					join.other().word()
				))
				.class(SMALL)
				.test_id("alternative")
				.on_press(move || {
					writing.reshape(|sentence| {
						if let Some(part) = sentence.parts.get_mut(index) {
							part.push(Clause::new(subject));
						}
					});
				}),
		);
		lines = lines.child(line);
	}

	lines = lines.child(adders(
		writing,
		if sentence.parts.is_empty() {
			"Who:"
		} else {
			"Add:"
		},
		false,
	));

	if !sentence.unless.is_empty() {
		let mut line = View()
			.class("flex-row flex-wrap items-center gap-2")
			.test_id("unless")
			.child(Text("unless").class("text-sm font-semibold text-[var(--admin-ink)]"));

		for (at, clause) in sentence.unless.iter().enumerate() {
			if at > 0 {
				line = line.child(Text("or").class(style::LABEL));
			}

			line = line.child(clause_row(writing, Slot::Unless(at), clause));
		}

		lines = lines.child(line);
	}

	lines
		.child(adders(writing, "Unless:", true))
		.child(Text(EXCEPT).class(style::LABEL).test_id("except-note"))
}

/// The buttons that add a clause about each subject: to the parts, or to
/// "unless".
fn adders(writing: Writing, label: &str, unless: bool) -> Element {
	let mut row = View()
		.class("flex-row flex-wrap items-center gap-2")
		.test_id(if unless { "add-unless" } else { "add-part" })
		.child(Text(label.to_owned()).class(style::LABEL));

	for (subject, words) in [
		(Subject::Topic, "subscribed to a topic"),
		(Subject::Attribute, "an attribute"),
		(Subject::Device, "a device detail"),
	] {
		row = row.child(Button(format!("+ {words}")).class(SMALL).on_press(move || {
			writing.reshape(|sentence| {
				if unless {
					sentence.unless.push(Clause::new(subject));
				} else {
					sentence.parts.push(vec![Clause::new(subject)]);
				}
			});
		}));
	}

	row
}

/// One clause: its words, its pickers, and a button that removes it.
fn clause_row(writing: Writing, slot: Slot, clause: &Clause) -> Element {
	let mut row = View()
		.class("flex-row flex-wrap items-center gap-1.5")
		.test_id("clause");

	match clause.subject {
		Subject::Topic => {
			let id = slot.id("topic");
			let (options, loading) = topics(writing, &id);
			let mut picker = Picker::new(id, "Topic", &clause.key, options);
			picker.loading = loading;
			picker.filter = false;
			picker.fetch = Some(ChoicesOf::Topics);
			row = row
				.child(Text("subscribed to").class(style::SECONDARY))
				.child(picker.build(writing, move |topic| {
					writing.edit_clause(slot, |clause| clause.key = topic);
				}));
		}
		Subject::Attribute | Subject::Device => {
			row = row.children(predicate(writing, slot, clause));
		}
	}

	row.child(
		Button("×")
			.aria_label("Remove this clause")
			.class("rounded-md px-1.5 text-sm text-[var(--admin-ink-3)] cursor-pointer")
			.test_id("remove-clause")
			.on_press(move || {
				writing.reshape(|sentence| match slot {
					Slot::Part(part, at) => {
						if let Some(clauses) = sentence.parts.get_mut(part) {
							if at < clauses.len() {
								clauses.remove(at);
							}

							if clauses.is_empty() {
								sentence.parts.remove(part);
							}
						}
					}
					Slot::Unless(at) => {
						if at < sentence.unless.len() {
							sentence.unless.remove(at);
						}
					}
				});
			}),
	)
}

/// An attribute's or a device detail's words and pickers: `whose [plan]
/// [is] [pro]`.
fn predicate(writing: Writing, slot: Slot, clause: &Clause) -> Vec<Element> {
	let device = clause.subject == Subject::Device;
	let keys: Vec<Choice> = if device {
		audience::device_keys()
			.into_iter()
			.map(|key| Choice {
				label: key.to_owned(),
				detail: String::new(),
				targetable: true,
			})
			.collect()
	} else {
		writing
			.audience()
			.offered
			.with_value(|offered| offered.keys.clone())
	};
	let key = Picker::new(
		slot.id("key"),
		if device { "Device detail" } else { "Attribute" },
		&clause.key,
		keys,
	);
	let key = key.build(writing, move |key| {
		let value = slot.id("value");
		writing.audience().boxes.update(|boxes| {
			boxes.remove(&value);
		});
		writing.audience().lists.update(|lists| {
			lists.remove(&value);
		});
		writing.edit_clause(slot, |clause| {
			if clause.key != key {
				clause.values.clear();
			}

			clause.key = key;
		});
	});
	let ops: Vec<Choice> = Op::ALL
		.iter()
		.map(|op| Choice {
			label: op.words().to_owned(),
			detail: String::new(),
			targetable: true,
		})
		.collect();
	let mut op = Picker::new(slot.id("op"), "Comparison", clause.op.words(), ops);
	op.filter = false;
	let op = op.build(writing, move |words| {
		let Some(op) = Op::ALL.into_iter().find(|op| op.words() == words) else {
			return;
		};
		writing.edit_clause(slot, |clause| {
			clause.op = op;
			let keep = op.values().min(clause.values.len());
			clause.values.truncate(keep);
		});
	});
	let mut out = vec![
		Text(if device {
			"with a device whose"
		} else {
			"whose"
		})
		.class(style::SECONDARY),
		key,
		op,
	];

	if clause.op == Op::Has {
		return out;
	}

	let many = clause.op == Op::OneOf;

	if many {
		for (index, value) in clause.values.iter().enumerate() {
			out.push(
				View()
					.class(style::CHIP)
					.test_id("value-chip")
					.child(Text(value.clone()))
					.child(
						Button("×")
							.aria_label(format!("Remove {value}"))
							.class("text-xs text-[var(--admin-ink-3)] cursor-pointer")
							.on_press(move || {
								writing.edit_clause(slot, |clause| {
									if index < clause.values.len() {
										clause.values.remove(index);
									}
								});
							}),
					),
			);
		}
	}

	out.push(value_picker(writing, slot, clause));
	out
}

/// The value picker of an attribute's or a device detail's clause: one
/// value, or another for "is one of".
fn value_picker(writing: Writing, slot: Slot, clause: &Clause) -> Element {
	let device = clause.subject == Subject::Device;
	let many = clause.op == Op::OneOf;
	let id = slot.id("value");
	let mut value = if device {
		let platform = clause.key == "platform";
		let options = if platform {
			audience::platforms()
				.into_iter()
				.map(|name| Choice {
					label: name.to_owned(),
					detail: String::new(),
					targetable: true,
				})
				.collect()
		} else {
			Vec::new()
		};
		let mut picker = Picker::new(id, "Value", "", options);
		picker.typed = if platform {
			Typed::Options
		} else {
			Typed::Custom
		};
		picker.empty = "Type a value";
		picker
	} else {
		let (options, loading) = writing
			.audience()
			.lists
			.with(|lists| lists.get(&id).cloned())
			.unwrap_or_default();
		let mut picker = Picker::new(id, "Value", "", options);
		picker.loading = loading;
		picker.filter = false;
		picker.typed = Typed::Custom;
		picker.empty = "No one holds a value like this yet";
		picker.fetch = (!clause.key.is_empty()).then(|| ChoicesOf::Values {
			key: clause.key.clone(),
		});
		picker
	};

	if !many {
		value.value = clause.values.first().cloned().unwrap_or_default();
		if value.typed == Typed::Custom {
			value.typed = Typed::Live;
		}
	}

	let picked_into = slot.id("value");
	value.build(writing, move |picked| {
		if many {
			writing.audience().boxes.update(|boxes| {
				boxes.remove(&picked_into);
			});
		}

		writing.edit_clause(slot, |clause| {
			if many {
				if !picked.is_empty() && !clause.values.contains(&picked) {
					clause.values.push(picked);
				}
			} else if picked.is_empty() {
				clause.values.clear();
			} else {
				clause.values = vec![picked];
			}
		});
	})
}

/// The condition's text on a sunken well, in mono: what a change wrote
/// washed mint, where the parser stopped marked, and Copy once it is a
/// condition.
fn well(text: &str, problem: Option<&Problem>, wash: Option<std::ops::Range<usize>>) -> Element {
	let spans = match (problem.and_then(|problem| problem.offset), wash) {
		(Some(offset), _) if offset <= text.len() && text.is_char_boundary(offset) => {
			vec![
				TextSpan::new(&text[..offset]),
				TextSpan::new(if offset == text.len() {
					" "
				} else {
					&text[offset..]
				})
				.background(STOPPED),
			]
		}
		(_, Some(range)) => {
			vec![
				TextSpan::new(&text[..range.start]),
				TextSpan::new(&text[range.clone()]).background(WASH),
				TextSpan::new(&text[range.end..]),
			]
		}
		_ => vec![TextSpan::new(text)],
	};
	let mut well = View()
		.class(
			"flex-row items-start gap-3 rounded-[10px] border border-[var(--admin-line)] \
			 bg-[var(--admin-sunken)] px-3 py-2.5",
		)
		.test_id("condition")
		.child(
			Text("")
				.spans(spans)
				.class(
					"min-w-0 flex-1 font-[var(--admin-font-mono)] text-[12.5px] leading-relaxed \
					 text-[var(--admin-ink)]",
				)
				.aria_label(format!("Condition: {text}"))
				.test_id("condition-text"),
		);

	if problem.is_none() && !text.is_empty() {
		well = well.child(copy(text));
	}

	well
}

/// Copy, through the browser's clipboard, as the Workings drawer copies.
fn copy(text: &str) -> Element {
	let workings = crate::workings::Workings::current();
	let copied = workings.is_some_and(|workings| workings.copied(text));
	let button = Button(if copied { "Copied" } else { "Copy" })
		.aria_label("Copy the condition")
		.class(
			"rounded-md border border-[var(--admin-line-strong)] bg-[var(--admin-surface)] px-2 \
			 py-0.5 text-[11px] font-semibold text-[var(--admin-ink-2)] cursor-pointer",
		)
		.test_id("copy");

	match workings {
		Some(workings) => {
			let text = text.to_owned();
			button.on_press(move || workings.copy(text.clone(), None))
		}
		None => button,
	}
}

/// Specific people: their ids, pasted.
fn people(writing: Writing, draft: &Draft, fields: &AudienceFields) -> Element {
	let id = "composer-audience-people";
	let checked = audience::people_of(&fields.people, draft.most_people);
	let mut field = Field::new(id, "People's ids").help(format!(
		"One per line, or separated by commas: the ids your app names people by in the service. \
		 Up to {}.",
		crate::analytics::format::thousands(draft.most_people as u64)
	));

	if let Err(why) = &checked
		&& !fields.people.trim().is_empty()
	{
		field = field.error(why.clone());
	}

	let area = TextArea()
		.class(INPUT)
		.class("min-h-[96px] font-[var(--admin-font-mono)]")
		.value(fields.people.clone())
		.on_change(move |text| {
			let text = text.to_owned();
			writing.edit_audience(move |fields| fields.people = text);
		});
	let mut column = View()
		.class("flex-col gap-1.5")
		.test_id("field:people")
		.child(
			field
				.label_element()
				.class("text-sm font-semibold text-[var(--admin-ink-2)]"),
		)
		.child(field.wire(area));

	if let Some(help) = field.help_element() {
		column = column.child(help.class("text-xs text-[var(--admin-ink-3)]"));
	}

	match (checked, field.error_element()) {
		(Ok(people), _) => column.child(
			Text(match people.len() {
				1 => "1 person named.".to_owned(),
				n => {
					format!(
						"{} people named.",
						crate::analytics::format::thousands(n as u64)
					)
				}
			})
			.class(style::LABEL)
			.test_id("people-count"),
		),
		(Err(_), Some(error)) => {
			column.child(error.class("text-xs font-semibold").class(Tone::Bad.text()))
		}
		(Err(_), None) => column,
	}
}

/// The audience meter: how many people, after opt-outs, with a device on
/// each platform, and what sending to it will need.
fn meter(estimate: &Estimate) -> Element {
	let mut view = View().class("flex-col gap-1.5").test_id("audience-meter");

	match estimate {
		Estimate::Uncounted(why) => {
			view = view.child(Status(why.clone()).class(style::MUTED));
		}
		Estimate::Counted(reach) => {
			let mut parts = vec![TextSpan::new(&reach.people).weight(FontWeight::Semibold)];

			if let Some(after) = &reach.after_opt_outs {
				parts.push(TextSpan::new(format!(" · {after}")));
			}

			let platforms = reach
				.platforms
				.iter()
				.map(|(platform, people)| format!("{platform} {people}"))
				.collect::<Vec<_>>()
				.join(" · ");

			// One platform's count is the count with a device: it is said
			// once, with where.
			match (&reach.devices, reach.platforms.as_slice()) {
				(None, []) => {}
				(Some(devices), [(platform, _)]) => {
					parts.push(TextSpan::new(format!(" · {devices}, on {platform}")));
				}
				(Some(devices), _) => parts.push(TextSpan::new(format!(" · {devices}"))),
				(None, _) => parts.push(TextSpan::new(format!(" · on devices: {platforms}"))),
			}

			let words: String = parts.iter().map(|span| span.text.as_str()).collect();
			view = view.child(
				Status("")
					.spans(parts)
					.aria_label(words)
					.class("text-sm tabular-nums text-[var(--admin-ink)]")
					.test_id("reach"),
			);

			if reach.devices.is_none() && reach.platforms.len() > 1 {
				view = view.child(
					Text("Someone with devices on two platforms counts on each.")
						.class(style::LABEL),
				);
			}

			if !reach.exact {
				view = view.child(
					Text(
						"The service stops counting after the first few thousand people, so each \
						 number is at least that many.",
					)
					.class(style::LABEL)
					.test_id("reach-partial"),
				);
			}

			if let Some(broadcast) = &reach.broadcast {
				view = view.child(
					components::status_word(Tone::Warn, broadcast.clone()).test_id("broadcast"),
				);
			}
		}
	}

	view
}

/// What the card says to who may only read: who it goes to, in words.
fn read_only(fields: &AudienceFields) -> Vec<Element> {
	let mut out = Vec::new();
	let words = match fields.kind {
		None => "No audience yet.".to_owned(),
		Some(AudienceKind::Everyone) => "Everyone.".to_owned(),
		Some(AudienceKind::Topic) => format!("Everyone subscribed to {}.", fields.topic),
		Some(AudienceKind::Matching)
			if matches!(
				audience::target_of(fields, usize::MAX),
				Ok(SendTarget::EveryoneExcept(_))
			) =>
		{
			"Everyone except the people the condition in brackets matches:".to_owned()
		}
		Some(AudienceKind::Matching) => "People who match this condition:".to_owned(),
		Some(AudienceKind::People) => {
			let named = fields
				.people
				.lines()
				.filter(|line| !line.trim().is_empty())
				.count();
			format!(
				"{} named {}.",
				crate::analytics::format::thousands(named as u64),
				if named == 1 { "person" } else { "people" }
			)
		}
	};
	out.push(Text(words).class(style::BODY).test_id("audience-words"));

	if fields.kind == Some(AudienceKind::Everyone) {
		out.push(Text(EVERYONE).class(style::SECONDARY));
	}

	if let Some(text) = shown(fields) {
		out.push(well(&text, None, None));
	}

	out
}
