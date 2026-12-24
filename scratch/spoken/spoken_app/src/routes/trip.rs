//! `/trip`: a page in English or in Arabic.

use leptoskit::native::components::ComponentLabels;
use leptoskit::native::components::provide_component_labels;
use leptoskit::prelude::*;
use leptoskit_l10n::DateTime;
use leptoskit_l10n::Locale;
use leptoskit_router::Route;

use crate::components::BUTTON;
use crate::components::FIELD;
use crate::l10n::L10n;

/// Names the route `Trip`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Trip;

/// The same page in two languages, one of them from right to left.
#[component]
pub fn Page() -> Element {
	let l10n = remember(|| L10n::new(&[Locale::new("en").expect("a language tag")])).get();
	let days = remember(|| 3_i64);
	let alerts = remember(|| false);
	let booked = remember(|| false);
	let note = remember(String::new);
	let number = remember(|| 1_usize);
	let english = l10n.locale().language() == "en";
	provide_component_labels(move || ComponentLabels {
		previous: l10n.previous().to_owned(),
		next: l10n.next().to_owned(),
		pagination: l10n.pages().to_owned(),
		..ComponentLabels::default()
	});

	View()
		.direction(l10n.locale().direction())
		.class("gap-5 p-5 bg-white text-slate-900")
		.child(Heading(1, l10n.title()).class("text-3xl font-bold"))
		.child(
			Button(l10n.switch_language())
				.class(BUTTON)
				.on_press(move || {
					let next = if english { "ar" } else { "en" };
					l10n.set_locale(&Locale::new(next).expect("a language tag"));
				}),
		)
		.child(Text(l10n.greeting("Ada")))
		.child(Text(l10n.days(days.get())))
		.child(Text(
			l10n.leaves(DateTime::new(2026, 12, 24).expect("a real day")),
		))
		.child(Text(l10n.price(1234.5)))
		.child(
			Slider(
				SliderState::new(0.0, 12.0, days.get() as f64, Some(1.0))
					.expect("the days stay inside their range"),
			)
			.aria_label(l10n.days_label())
			.class("w-full h-12")
			.on_value_change(move |value| days.set(value.round() as i64)),
		)
		.child(Text(l10n.note()).id("note-label"))
		.child(
			TextInput()
				.id("note")
				.aria_labelled_by(["note-label"])
				.placeholder(l10n.note_hint())
				.value(note.get())
				.class(FIELD)
				.on_change(move |text| note.set(text.to_owned())),
		)
		.child(
			Switch(alerts.get())
				.aria_label(l10n.alerts())
				.on_toggle(move |on| alerts.set(on)),
		)
		.child(Pagination(number.get(), 3, move |next| number.set(next)))
		.child(
			Button(l10n.book())
				.class(BUTTON)
				.on_press(move || booked.set(true)),
		)
		.child(Status(if booked.get() {
			l10n.booked()
		} else {
			l10n.not_booked()
		}))
}
