//! The screen: the postcard, the controls that change the trip, a stamp per
//! language, and a gauge of how each language counts.

use leptoskit::native::Role;
use leptoskit::native::SliderState;
use leptoskit::prelude::*;
use leptoskit::reactive::Get;
use leptoskit::reactive::Set;
use leptoskit::yoga::Direction;
use leptoskit_l10n::Locale;
use leptoskit_l10n::PluralCategory;
use leptoskit_l10n::PluralRules;

use crate::l10n::use_l10n;
use crate::trip::PLACE;
use crate::trip::Trip;

/// The languages written right to left among those the app has.
const RIGHT_TO_LEFT: [&str; 1] = ["ar"];

/// Whether `locale` is written right to left.
pub fn is_right_to_left(locale: &Locale) -> bool {
	RIGHT_TO_LEFT.contains(&locale.language())
}

/// Lays `element` and everything inside it out right to left: rows run from
/// the right, and text starts at the right edge.
///
/// Direction does not pass from a parent to its children in leptoskit yet,
/// so a right-to-left language sets it on every element of the subtree.
pub fn right_to_left(mut element: Element) -> Element {
	element.style.direction = Direction::Rtl;
	element.children = element.children.into_iter().map(right_to_left).collect();
	element
}

/// The whole screen.
#[component]
pub fn Screen(trip: Trip) -> Element {
	let l10n = use_l10n();
	let screen = View()
		.class("flex-col md:flex-row gap-6 md:gap-8 p-4 md:p-8 w-full h-full bg-amber-50")
		.child(
			View()
				.class("gap-5 md:flex-1 min-w-0")
				.child(
					Heading(1, move || l10n.app_title().to_owned())
						.class("text-3xl md:text-[34px] font-bold text-indigo-950"),
				)
				.child(Card(trip))
				.child(Controls(trip)),
		)
		.child(
			View()
				.class("gap-5 md:flex-1 min-w-0")
				.child(Stamps())
				.child(PluralGauge(trip)),
		);

	// The whole screen mirrors for a right-to-left language.
	if is_right_to_left(&l10n.locale()) {
		right_to_left(screen)
	} else {
		screen
	}
}

const CYCLE_CLASS: &str = "flex-row items-center gap-2 px-3 py-2 rounded-md bg-indigo-50 cursor-pointer hover:bg-indigo-100 active:bg-indigo-200";

/// The postcard itself. Tapping the weather or the signature changes them,
/// so every case of their selects shows.
#[component]
pub fn Card(trip: Trip) -> Element {
	let l10n = use_l10n();
	let weather = l10n.weather(trip.sky.get().key());
	let signature = l10n.sign_off(trip.traveler.get().key());

	View()
		.class("gap-3 rounded-lg bg-white p-4 sm:p-6 border border-amber-200")
		.child(
			View()
				.aria_hidden(true)
				.class("flex-row gap-1")
				.children((0..16).map(|index| {
					View().class(if index % 2 == 0 {
						"h-1 flex-1 bg-indigo-700"
					} else {
						"h-1 flex-1 bg-rose-600"
					})
				})),
		)
		.child(
			Text(move || l10n.greeting(PLACE))
				.class("font-serif text-2xl font-bold text-indigo-950"),
		)
		.child(Text(move || l10n.days_away(trip.days.get())).class("text-slate-700"))
		.child(Text(move || l10n.photos_taken(trip.photos.get())).class("text-slate-700"))
		.child(
			Pressable(weather.clone())
				.on_press(move || trip.change_sky())
				.class(CYCLE_CLASS)
				.child(Text(weather).class("flex-1 font-semibold text-indigo-900"))
				.child(Text("↻").aria_hidden(true).class("text-xl text-indigo-700")),
		)
		.child(
			Text(move || l10n.letters_waiting("you", trip.letters.get())).class("text-slate-700"),
		)
		.child(
			Pressable(signature.clone())
				.on_press(move || trip.change_traveler())
				.class(CYCLE_CLASS)
				.child(Text(signature).class("flex-1 font-semibold text-indigo-900"))
				.child(Text("↻").aria_hidden(true).class("text-xl text-indigo-700")),
		)
}

/// Sliders for the numbers the plurals count.
#[component]
pub fn Controls(trip: Trip) -> Element {
	let l10n = use_l10n();
	View()
		.class("gap-3")
		.child(Counter(
			l10n.days_label(),
			trip.days.get(),
			60.0,
			move |days| {
				trip.days.set(days);
			},
		))
		.child(Counter(
			l10n.photos_label(),
			trip.photos.get(),
			120.0,
			move |photos| {
				trip.photos.set(photos);
			},
		))
}

/// One labelled slider over whole numbers from zero to `max`.
#[component]
fn Counter(
	label: &str,
	value: i64,
	max: f64,
	on_change: impl Fn(i64) + Send + Sync + 'static,
) -> Element {
	let state = SliderState::new(0.0, max, value as f64, Some(1.0))
		.expect("the counts stay on their whole-number grid");
	View()
		.class("gap-1")
		.child(Text(format!("{label}: {value}")).class("text-base font-semibold text-slate-800"))
		.child(
			Slider(state)
				.aria_label(label)
				.class("w-full")
				.on_value_change(move |value| on_change(value.round() as i64)),
		)
}

/// A stamp per language the app has, labelled with its tag, the one in use
/// pressed. Pressing one switches every message on screen.
#[component]
pub fn Stamps() -> Element {
	let l10n = use_l10n();
	let current = l10n.locale();
	let stamps = l10n.supported_locales().iter().map(|locale| {
		let chosen = *locale == current;
		let choice = locale.clone();
		Button(locale.to_string())
			.aria_pressed(chosen)
			.on_press(move || l10n.set_locale(&choice))
			.class(if chosen {
				"rounded-md px-3 h-11 min-w-11 font-bold bg-indigo-800 text-white active:bg-indigo-950"
			} else {
				"rounded-md px-3 h-11 min-w-11 font-semibold bg-white text-indigo-900 border border-indigo-300 hover:bg-indigo-50 active:bg-indigo-100"
			})
	});

	View()
		.class("gap-2")
		.child(
			Text(move || l10n.language_label().to_owned())
				.class("text-base font-semibold text-slate-800"),
		)
		.child(
			View()
				.class("flex-row flex-wrap gap-2")
				.role(Role::Group)
				.aria_label(l10n.language_label())
				.children(stamps.collect::<Vec<_>>()),
		)
}

/// How every language counts the days: the CLDR plural category each picks
/// for the same number, side by side. Drag the days and watch Polish move
/// from one to few to many while Japanese never leaves other.
#[component]
pub fn PluralGauge(trip: Trip) -> Element {
	let l10n = use_l10n();
	let days = trip.days.get();
	let rows = l10n.supported_locales().iter().map(move |locale| {
		let category = PluralRules::for_locale(locale).category(days);
		// The chip is a view around its text: native labels draw their text
		// from their own edge, ignoring padding.
		View()
			.role(Role::Row)
			.class("flex-row items-center gap-3")
			.child(
				Text(locale.to_string())
					.role(Role::Cell)
					.class("flex-1 font-semibold text-slate-800"),
			)
			.child(
				View()
					.role(Role::Cell)
					.class("w-24 items-center rounded-md py-2")
					.class(category_class(category))
					.child(Text(category.as_str()).class("font-semibold")),
			)
	});

	View()
		.class("gap-4 rounded-lg bg-white p-4 sm:p-6 border border-amber-200")
		.child(
			Text(move || l10n.plural_title(&trip.days.get().to_string()))
				.class("text-xl font-bold text-indigo-950"),
		)
		.child(
			View()
				.class("gap-2")
				.role(Role::Table)
				.aria_label("Plural forms")
				.children(rows.collect::<Vec<_>>()),
		)
}

/// A chip colour per plural category, so the gauge reads at a glance.
fn category_class(category: PluralCategory) -> &'static str {
	match category {
		PluralCategory::Zero => "bg-slate-200 text-slate-800",
		PluralCategory::One => "bg-emerald-200 text-emerald-900",
		PluralCategory::Two => "bg-sky-200 text-sky-900",
		PluralCategory::Few => "bg-amber-200 text-amber-900",
		PluralCategory::Many => "bg-rose-200 text-rose-900",
		PluralCategory::Other => "bg-indigo-100 text-indigo-900",
	}
}
