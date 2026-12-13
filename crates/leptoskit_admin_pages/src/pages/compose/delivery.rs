//! Card 3 of the composer: when a draft goes, when it stops showing, and a
//! test on the admin's own devices.
//!
//! The card holds a time on the wall, as a browser's date-time picker
//! writes it, and an IANA time zone picked from a combobox. Only the
//! admin's server turns them into the service's schedule, so the page
//! carries no time zone data: it checks the text's shape and its earliest
//! value, and the server refuses a time that has passed, with why.

use leptoskit::aria::ComboBox;
use leptoskit::aria::ComboBoxOption;
use leptoskit::aria::ComboBoxPick;
use leptoskit::aria::ComboBoxState;
use leptoskit::aria::Field;
use leptoskit::native::Keyboard;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit_reactive::GetValue as _;
use leptoskit_reactive::SetValue as _;
use leptoskit_reactive::StoredValue;
use leptoskit_reactive::WithValue as _;

use super::INPUT;
use super::Standing;
use super::Writing;
use crate::components;
use crate::components::Tone;
use crate::model::notifications::DeliveryFields;
use crate::model::notifications::Devices;
use crate::model::notifications::Draft;
use crate::model::notifications::TestOutcome;
use crate::model::notifications::When;
use crate::style;

/// The most zones the picker lists at once; typing narrows them.
const MOST_ZONES: usize = 40;

/// The list the zone picker opens.
const LIST: &str = "flex-col min-w-[240px] max-h-[280px] overflow-scroll rounded-lg border \
                    border-[var(--admin-line-strong)] bg-[var(--admin-surface)] p-1";

/// One zone in the list.
const OPTION: &str = "flex-row rounded-md px-2 py-1 text-sm text-[var(--admin-ink)] cursor-pointer";

/// The zone the arrow keys are on.
const ACTIVE: &str = "bg-[var(--admin-sunken)]";

/// The delivery card's state while the page is open.
#[derive(Clone, Copy)]
pub(super) struct Scheduling {
	/// What the card holds.
	pub(super) fields: RwSignal<DeliveryFields>,
	/// How many times the card changed, and the last change a save
	/// carried and the server took: the delivery saves while they differ.
	pub(super) changes: StoredValue<(u32, u32)>,
	/// The zone picker's text, and whether its list is open.
	pub(super) zone_box: RwSignal<ComboBoxState>,
	/// The zones to pick from.
	pub(super) zones: StoredValue<Vec<String>>,
	/// Why the server refused the delivery last, until it takes one.
	pub(super) problem: RwSignal<Option<String>>,
	/// The admin's own devices.
	pub(super) devices: StoredValue<Devices>,
	/// Whether a test is on its way.
	pub(super) testing: RwSignal<bool>,
	/// What the last test came to, or why it couldn't run.
	pub(super) tested: RwSignal<Option<Result<Vec<TestOutcome>, String>>>,
	/// Now, on the wall of the zone the page was drawn with: the earliest
	/// time it offers.
	pub(super) earliest: StoredValue<String>,
}

impl Scheduling {
	pub(super) fn new(draft: &Draft) -> Self {
		Self {
			fields: RwSignal::new(draft.delivery.fields.clone()),
			changes: StoredValue::new((0, 0)),
			zone_box: RwSignal::new(ComboBoxState {
				text: draft.delivery.fields.zone.clone(),
				open: false,
				active: None,
			}),
			zones: StoredValue::new(draft.delivery.zones.clone()),
			problem: RwSignal::new(draft.delivery.problem.clone()),
			devices: StoredValue::new(draft.delivery.devices.clone()),
			testing: RwSignal::new(false),
			tested: RwSignal::new(None),
			earliest: StoredValue::new(draft.delivery.now.clone()),
		}
	}
}

/// Why `fields` can't be sent to the server yet, as far as the page can
/// tell without time zone data: a time or a zone that isn't there yet, or
/// text that isn't a date and time.
pub(crate) fn unfinished(fields: &DeliveryFields, earliest: &str) -> Option<String> {
	let check = |text: &str, min: Option<&str>| Keyboard::DateTime.check(text, min, None);
	let scheduled = fields.when != When::Now;

	if scheduled {
		match check(
			fields.at.trim(),
			(fields.when == When::At).then_some(earliest),
		) {
			Ok(()) => {}
			Err(leptoskit::native::DateTimeError::Empty) => {
				return Some("Choose a date and a time.".to_owned());
			}
			Err(leptoskit::native::DateTimeError::BeforeMin) => {
				return Some("That time has passed: choose a later one.".to_owned());
			}

			Err(_) => return Some("That isn't a date and a time.".to_owned()),
		}
	}

	if (scheduled || !fields.expires.trim().is_empty()) && fields.zone.trim().is_empty() {
		return Some("Choose a time zone.".to_owned());
	}

	if !fields.expires.trim().is_empty() && check(fields.expires.trim(), None).is_err() {
		return Some("The expiry isn't a date and a time.".to_owned());
	}

	None
}

/// A schedule further ahead than this many days is warned about. The
/// service refuses one past a year.
pub(crate) const FAR_AHEAD_DAYS: i64 = 30;

/// An expiry closer than this many minutes after it shows is warned about:
/// someone who doesn't look at their phone in that time never sees it.
pub(crate) const EXPIRY_MARGIN_MINUTES: i64 = 60;

/// What to warn about in `fields`, judged against `now` on the wall: a
/// schedule more than [`FAR_AHEAD_DAYS`] ahead, and an expiry less than
/// [`EXPIRY_MARGIN_MINUTES`] after it shows. Warnings don't stop a save or
/// a send.
///
/// The page has no time zone data, so it compares times on the wall:
/// `now` is on the wall of the zone the page was drawn in, so "30 days" is
/// within a day of the truth when another zone is chosen, and a clock
/// change between the two times can move the expiry's margin by an hour.
pub(crate) fn cautions(fields: &DeliveryFields, now: &str) -> Vec<String> {
	let wall = |text: &str| {
		let text = text.trim();
		chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M")
			.or_else(|_| chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S"))
			.ok()
	};
	let now = wall(now);

	let shows = match fields.when {
		When::Now => now,
		When::At | When::Local => wall(&fields.at),
	};

	let mut cautions = Vec::new();

	if fields.when != When::Now
		&& let (Some(shows), Some(now)) = (shows, now)
		&& shows - now > chrono::Duration::days(FAR_AHEAD_DAYS)
	{
		cautions.push(format!(
			"It goes more than {FAR_AHEAD_DAYS} days ahead, in {} days. Check the date: a \
			 schedule that far out is easy to forget, and the audience may change by then.",
			(shows - now).num_days()
		));
	}

	if let (Some(shows), Some(expires)) = (shows, wall(&fields.expires))
		&& expires > shows
		&& expires - shows < chrono::Duration::minutes(EXPIRY_MARGIN_MINUTES)
	{
		cautions.push(format!(
			"It expires less than an hour after it shows, {} min later: whoever doesn't look at \
			 their phone by then never sees it.",
			(expires - shows).num_minutes()
		));
	}

	cautions
}

/// When it goes, in words, as the card holds it before the server has.
fn spoken(fields: &DeliveryFields) -> String {
	let wall = |text: &str| text.trim().replacen('T', " at ", 1);

	let goes = match fields.when {
		When::Now => "Now".to_owned(),
		When::At => format!("{} ({})", wall(&fields.at), fields.zone.trim()),
		When::Local => {
			format!(
				"{} on each person's own clock ({} for people with no time zone)",
				wall(&fields.at),
				fields.zone.trim()
			)
		}
	};

	if fields.expires.trim().is_empty() {
		goes
	} else {
		format!(
			"{goes}, until {} ({})",
			wall(&fields.expires),
			fields.zone.trim()
		)
	}
}

impl Writing {
	/// The delivery card's state.
	pub(super) fn scheduling(self) -> Scheduling {
		self.scheduling.get_value()
	}

	/// Changes when it goes with `change`. A whole delivery is saved once
	/// typing stops; one that isn't stays on the page.
	fn edit_delivery(self, change: impl FnOnce(&mut DeliveryFields)) {
		if !self.editable || matches!(self.status.get_untracked(), Standing::Conflict(_)) {
			return;
		}

		let scheduling = self.scheduling();
		scheduling.fields.update(change);
		let (changes, taken) = scheduling.changes.get_value();
		scheduling.changes.set_value((changes + 1, taken));
		scheduling.tested.set(None);

		if self.delivery_to_save().is_some() {
			self.status.set(Standing::Saving);
			(self.save_soon.get_value())();
		}
	}

	/// The delivery a save carries: the card's, once it changed and is
	/// whole, with the change it was made at.
	pub(super) fn delivery_to_save(self) -> Option<(DeliveryFields, u32)> {
		let scheduling = self.scheduling();
		let (changes, taken) = scheduling.changes.get_value();
		let fields = scheduling.fields.get_untracked();

		(changes != taken && unfinished(&fields, &scheduling.earliest.get_value()).is_none())
			.then_some((fields, changes))
	}

	/// The server took the delivery as it was at change `at`.
	pub(super) fn delivery_saved(self, at: u32) {
		let scheduling = self.scheduling();
		let (changes, _) = scheduling.changes.get_value();
		scheduling.changes.set_value((changes, at));
		scheduling.problem.set(None);
	}

	/// Tests the draft, as saved, on the admin's own devices.
	fn test_now(self) {
		let scheduling = self.scheduling();

		if scheduling.testing.get_untracked() {
			return;
		}

		scheduling.testing.set(true);
		scheduling.tested.set(None);
		let id = self.id.get_value();

		crate::spawn(async move {
			let answer = send_test(id).await;
			scheduling.testing.set(false);
			scheduling.tested.set(Some(answer));
		});
	}

	/// Remembers the zone, so the next page shows a schedule on its wall.
	fn remember_zone(zone: &str) {
		crate::shell::set_cookie(&format!(
			"admin_zone={}; path=/; max-age=31536000; samesite=lax",
			zone.replace('/', "%2F")
		));
	}
}

/// Asks the admin's server to test draft `id` on the admin's own devices.
#[cfg_attr(
	not(all(feature = "hydrate", target_arch = "wasm32")),
	expect(clippy::unused_async, reason = "only a browser sends anything")
)]
async fn send_test(id: String) -> Result<Vec<TestOutcome>, String> {
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	{
		crate::live_connection();
		leptoskit::rpc::client::call(crate::ops::ComposeTest { id, device: None })
			.await
			.map_err(|error| error.message().to_owned())
	}
	#[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
	{
		let _ = id;
		Err("only a browser tests".to_owned())
	}
}

/// The browser's own time zone, when it says.
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
pub(super) fn browser_zone() -> Option<String> {
	let format = js_sys::Intl::DateTimeFormat::new(&js_sys::Array::new(), &js_sys::Object::new());
	let options = format.resolved_options();
	js_sys::Reflect::get(&options, &wasm_bindgen::JsValue::from_str("timeZone"))
		.ok()?
		.as_string()
}

/// A label over a field, with help under it.
fn labelled(id: &str, label: &str, help: Option<String>, input: Element) -> Element {
	let mut field = Field::new(format!("composer-{id}"), label);

	if let Some(help) = help {
		field = field.help(help);
	}

	let mut column = View()
		.class("flex-col gap-1.5")
		.test_id(format!("field:{id}"))
		.child(
			field
				.label_element()
				.class("text-sm font-semibold text-[var(--admin-ink-2)]"),
		)
		.child(field.wire(input));

	if let Some(help) = field.help_element() {
		column = column.child(help.class("text-xs text-[var(--admin-ink-3)]"));
	}

	column
}

/// A date-time field on the wall, bounded below by `min` when given.
fn wall_field(
	writing: Option<Writing>,
	editable: bool,
	value: &str,
	min: Option<&str>,
	set: fn(&mut DeliveryFields, String),
) -> Element {
	let mut input = TextInput()
		.keyboard(Keyboard::DateTime)
		.class(INPUT)
		.value(value.to_owned())
		.enabled(editable);

	if let Some(min) = min.filter(|min| !min.is_empty()) {
		input = input.min(min.to_owned());
	}

	match writing.filter(|_| editable) {
		Some(writing) => input.on_change(move |text| {
			let text = text.to_owned();
			writing.edit_delivery(move |fields| set(fields, text));
		}),
		None => input,
	}
}

/// The time zone picker: the IANA zones, narrowed by what is typed.
fn zone_picker(writing: Writing, fields: &DeliveryFields) -> Element {
	let id = "composer-zone".to_owned();
	let scheduling = writing.scheduling();
	let state = scheduling.zone_box.get();
	// Until someone types, every zone is offered, the list scrolling;
	// typing narrows it to the names that hold the text.
	let typed = state.text.trim().to_lowercase();
	let narrowing = !typed.is_empty() && state.text.trim() != fields.zone;
	let shown: Vec<String> = scheduling.zones.with_value(|zones| {
		zones
			.iter()
			.filter(|zone| !narrowing || zone.to_lowercase().contains(&typed))
			.take(if narrowing { MOST_ZONES } else { usize::MAX })
			.cloned()
			.collect()
	});
	let picked = {
		let shown = shown.clone();
		move |pick: ComboBoxPick| {
			let zone = match pick {
				ComboBoxPick::Option(index) => shown.get(index).cloned(),
				ComboBoxPick::Custom(_) => None,
			};

			if let Some(zone) = zone {
				Writing::remember_zone(&zone);
				scheduling.zone_box.set(ComboBoxState {
					text: zone.clone(),
					open: false,
					active: None,
				});
				writing.edit_delivery(move |fields| fields.zone = zone);
			}
		}
	};
	let field = Field::new(id.clone(), "Time zone").help(match fields.when {
		When::Local => {
			"Where people the service knows no time zone for are taken to be. The expiry is on \
			 this zone's clock too."
				.to_owned()
		}
		_ => "The clock the time and the expiry are on.".to_owned(),
	});

	let combobox: Element = ComboBox::new(id, state)
		.field(field.clone())
		.input(
			TextInput()
				.class(INPUT)
				.placeholder("Europe/London".to_owned()),
		)
		.options(shown.into_iter().map(ComboBoxOption::new))
		.filter(false)
		.allow_custom(false)
		.empty_text("No time zone has that name")
		.list_class(LIST)
		.option_class(OPTION)
		.active_class(ACTIVE)
		.on_change(move |next| scheduling.zone_box.set(next))
		.on_pick(picked)
		.into();
	let mut column = View()
		.class("flex-col gap-1.5")
		.test_id("field:zone")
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

/// Card 3: when it goes, when it stops showing, and a test.
pub(super) fn card(draft: &Draft, writing: Option<Writing>) -> Element {
	let fields = writing.map_or_else(
		|| draft.delivery.fields.clone(),
		|writing| writing.scheduling().fields.get(),
	);
	let problem = writing.map_or_else(
		|| draft.delivery.problem.clone(),
		|writing| writing.scheduling().problem.get(),
	);
	let changed = writing.is_some_and(|writing| {
		let (changes, taken) = writing.scheduling().changes.get_value();
		changes != taken
	});
	let card = components::card("3 · Delivery")
		.station(crate::send_workings::DRAWER, "Deliver", "launch_campaign")
		.test_id("composer-delivery");
	let editable = draft.editable && writing.is_some();

	let Some(writing) = writing.filter(|_| draft.editable) else {
		let mut card = card.child(
			Text(format!("Goes: {}", draft.delivery.words))
				.class(style::SECONDARY)
				.test_id("delivery-words"),
		);

		if let Some(problem) = &problem {
			card = card.child(
				components::status_word(Tone::Bad, problem.clone()).test_id("delivery-problem"),
			);
		} else {
			card = card.children(caution_words(&fields, &draft.delivery.now));
		}

		return card.build();
	};

	let options = ["Now", "At a time", "On each person's clock"];
	let whens = [When::Now, When::At, When::Local];
	let selected = whens
		.iter()
		.position(|when| *when == fields.when)
		.unwrap_or(0);
	let mut group = leptoskit::aria::RadioGroup::new(
		"composer-when",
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
		writing.edit_delivery(move |fields| fields.when = whens[index.min(2)]);
	});

	let mut card = card.child(
		View()
			.class("flex-col gap-1")
			.test_id("field:when")
			.child(Text("When").class("text-sm font-semibold text-[var(--admin-ink-2)]"))
			.child(
				Element::from(group)
					.aria_label("When")
					.class("flex-row flex-wrap gap-x-2"),
			),
	);

	if fields.when != When::Now {
		let help = match fields.when {
			When::Local => {
				"Nine in the morning reaches Auckland most of a day before Honolulu. Someone whose \
				 time has already passed gets it at once."
			}
			_ => "Everyone gets it at this moment.",
		};

		card = card.child(labelled(
			"at",
			"Date and time",
			Some(help.to_owned()),
			wall_field(
				Some(writing),
				editable,
				&fields.at,
				(fields.when == When::At).then_some(draft.delivery.now.as_str()),
				|fields, text| fields.at = text,
			),
		));
	}

	if fields.when != When::Now || !fields.expires.trim().is_empty() {
		card = card.child(zone_picker(writing, &fields));
	}

	card = card.child(labelled(
		"expires",
		"Expires",
		Some(
			"When it stops showing, in the inbox and on devices that haven't shown it yet. Empty: \
			 it stays until read."
				.to_owned(),
		),
		wall_field(
			Some(writing),
			editable,
			&fields.expires,
			None,
			|fields, text| fields.expires = text,
		),
	));

	let words = if changed {
		spoken(&fields)
	} else {
		draft.delivery.words.clone()
	};

	card = card.child(
		Text(format!("Goes: {words}"))
			.class(style::SECONDARY)
			.test_id("delivery-words"),
	);

	if let Some(why) = unfinished(&fields, &draft.delivery.now) {
		card = card.child(
			Text(format!(
				"Not saved yet: {why} Until it is, the draft keeps {}.",
				draft.delivery.words.to_lowercase()
			))
			.class(style::MUTED)
			.test_id("delivery-kept"),
		);
	} else if let Some(problem) = &problem {
		card = card
			.child(components::status_word(Tone::Bad, problem.clone()).test_id("delivery-problem"));
	} else {
		card = card.children(caution_words(&fields, &draft.delivery.now));
	}

	card.child(tests(writing)).build()
}

/// The cautions for `fields`, each as a warning.
fn caution_words(fields: &DeliveryFields, now: &str) -> Vec<Element> {
	cautions(fields, now)
		.into_iter()
		.map(|caution| components::status_word(Tone::Warn, caution).test_id("delivery-caution"))
		.collect()
}

/// A test on the admin's own devices: the devices, the button, and how
/// each push ended.
fn tests(writing: Writing) -> Element {
	let scheduling = writing.scheduling();
	let devices = scheduling.devices.get_value();
	let testing = scheduling.testing.get();
	let saving = !matches!(writing.status.get(), Standing::Saved(_));
	let mut section = View()
		.class("flex-col gap-2 border-t border-[var(--admin-line)] pt-3")
		.test_id("composer-test")
		.child(
			Heading(4, "Test on my devices").class("text-sm font-semibold text-[var(--admin-ink)]"),
		)
		.child(
			Text(
				"Pushes the draft as it's saved to your own devices now, whatever its schedule. \
				 Nobody else gets it, no inbox row is written, and the campaign's trail records \
				 it.",
			)
			.class(style::MUTED),
		);

	for device in &devices.devices {
		section = section.child(
			View()
				.class("flex-row flex-wrap items-center gap-x-3 gap-y-0.5")
				.test_id(format!("device:{}", device.label))
				.child(
					Text(device.label.clone())
						.class("text-sm font-semibold text-[var(--admin-ink)]"),
				)
				.child(Text(device.detail.clone()).class(style::MUTED))
				.child(if device.live {
					components::status_word(Tone::Good, "Reachable")
				} else {
					components::status_word(Tone::Warn, "Gone")
				}),
		);
	}

	if let Some(note) = &devices.note {
		section = section.child(
			Text(note.clone())
				.class(style::MUTED)
				.test_id("devices-note"),
		);
	}

	let live = devices.devices.iter().any(|device| device.live);
	section = section.child(
		Button(if testing {
			"Testing…"
		} else {
			"Test on my devices"
		})
		.class(style::BUTTON_SECONDARY)
		.class("self-start")
		.enabled(live && !testing && !saving)
		.test_id("test-send")
		.on_press(move || writing.test_now()),
	);

	if saving && live {
		section =
			section.child(Text("It tests what's saved, once saving finishes.").class(style::MUTED));
	}

	match scheduling.tested.get() {
		None => {}
		Some(Err(why)) => {
			section = section.child(
				components::status_word(Tone::Bad, format!("Not tested: {why}"))
					.test_id("test-failed"),
			);
		}
		Some(Ok(outcomes)) => {
			let mut list = View()
				.role(Role::Status)
				.class("flex-col gap-1")
				.test_id("test-outcomes");

			if outcomes.is_empty() {
				list = list.child(Text("No device took part.").class(style::MUTED));
			}

			for outcome in outcomes {
				list = list.child(
					View()
						.class("flex-col gap-0.5")
						.child(components::status_word(
							outcome.tone,
							format!("{}: {}", outcome.device, outcome.word),
						))
						.child(Text(outcome.words).class(style::MUTED)),
				);
			}

			section = section.child(list);
		}
	}

	section
}

#[cfg(test)]
mod tests {
	use super::*;

	fn fields(when: When, at: &str, zone: &str, expires: &str) -> DeliveryFields {
		DeliveryFields {
			when,
			at: at.to_owned(),
			zone: zone.to_owned(),
			expires: expires.to_owned(),
		}
	}

	#[test]
	fn a_delivery_saves_once_the_page_can_tell_it_is_whole() {
		let earliest = "2026-12-02T12:00";

		assert_eq!(unfinished(&fields(When::Now, "", "", ""), earliest), None);
		assert_eq!(
			unfinished(&fields(When::At, "2026-12-24T09:00", "UTC", ""), earliest),
			None
		);
		assert_eq!(
			unfinished(&fields(When::At, "", "UTC", ""), earliest).as_deref(),
			Some("Choose a date and a time.")
		);
		assert_eq!(
			unfinished(&fields(When::At, "2026-12-01T09:00", "UTC", ""), earliest).as_deref(),
			Some("That time has passed: choose a later one.")
		);
		// A local time that has passed here may not have passed elsewhere:
		// the server decides.
		assert_eq!(
			unfinished(
				&fields(When::Local, "2026-12-01T09:00", "UTC", ""),
				earliest
			),
			None
		);
		assert_eq!(
			unfinished(&fields(When::At, "2026-12-24 09:00", "UTC", ""), earliest).as_deref(),
			Some("That isn't a date and a time.")
		);
		assert_eq!(
			unfinished(&fields(When::At, "2026-12-24T09:00", " ", ""), earliest).as_deref(),
			Some("Choose a time zone.")
		);
		assert_eq!(
			unfinished(&fields(When::Now, "", "", "2026-12-24T09:00"), earliest).as_deref(),
			Some("Choose a time zone.")
		);

		assert_eq!(
			unfinished(&fields(When::Now, "", "UTC", "soon"), earliest).as_deref(),
			Some("The expiry isn't a date and a time.")
		);
	}

	#[test]
	fn the_zone_list_is_drawn_with_classes_that_compile() {
		assert!(View().try_class(LIST).is_ok(), "{LIST}");
		assert!(View().try_class(OPTION).is_ok(), "{OPTION}");
		assert!(View().try_class(ACTIVE).is_ok(), "{ACTIVE}");
	}

	#[test]
	fn a_far_schedule_and_an_expiry_close_to_it_are_warned_about() {
		let now = "2026-12-02T12:00";
		let said = |fields: &DeliveryFields| cautions(fields, now).join("\n");

		// Nothing to say of now, or a week ahead with a day to show.
		assert_eq!(said(&fields(When::Now, "", "UTC", "")), "");
		assert_eq!(
			said(&fields(
				When::At,
				"2026-12-09T09:00",
				"UTC",
				"2026-12-10T09:00"
			)),
			""
		);
		// Thirty days and a minute ahead, at a time or on each clock.
		for when in [When::At, When::Local] {
			let far = said(&fields(when, "2027-01-01T12:01", "UTC", ""));
			assert!(far.contains("more than 30 days ahead, in 30 days"), "{far}");
		}

		assert_eq!(said(&fields(When::At, "2027-01-01T12:00", "UTC", "")), "");
		// An expiry under an hour after it shows, from a time or from now.
		let close = said(&fields(
			When::At,
			"2026-12-09T09:00",
			"UTC",
			"2026-12-09T09:45",
		));
		assert!(
			close.contains("expires less than an hour after it shows, 45 min later"),
			"{close}"
		);

		let now_close = said(&fields(When::Now, "", "UTC", "2026-12-02T12:30"));
		assert!(now_close.contains("30 min later"), "{now_close}");
		assert_eq!(
			said(&fields(
				When::At,
				"2026-12-09T09:00",
				"UTC",
				"2026-12-09T10:00"
			)),
			"",
			"an hour is enough"
		);
		// Both at once; and text that isn't a time says nothing.
		assert_eq!(
			cautions(
				&fields(When::At, "2027-02-01T09:00", "UTC", "2027-02-01T09:10"),
				now
			)
			.len(),
			2
		);
		assert_eq!(
			cautions(&fields(When::At, "soon", "UTC", "later"), now),
			Vec::<String>::new()
		);
	}

	#[test]
	fn the_card_says_when_it_goes_before_the_server_has() {
		assert_eq!(spoken(&fields(When::Now, "", "UTC", "")), "Now");
		assert_eq!(
			spoken(&fields(
				When::At,
				"2026-12-24T09:00",
				"Europe/London",
				"2026-12-25T09:00"
			)),
			"2026-12-24 at 09:00 (Europe/London), until 2026-12-25 at 09:00 (Europe/London)"
		);
		assert!(
			spoken(&fields(When::Local, "2026-12-24T09:00", "UTC", ""))
				.ends_with("on each person's own clock (UTC for people with no time zone)")
		);
	}
}
