//! Numbers, money, and dates as nine languages write them, through the module
//! `leptoskit l10n` writes.
//!
//! `fixtures/formats/expected.txt` is what `Intl.NumberFormat` and
//! `Intl.DateTimeFormat` answer for the same values in Node 22, whose ICU
//! reads the same Unicode data. Rewrite it only from there.
//!
//! Node changes one thing on purpose: where Unicode puts a narrow no-break
//! space before "PM", it writes a plain one.

use std::fmt::Write;
use std::path::Path;

use leptoskit_l10n::DateTime;
use leptoskit_l10n::Translations;

#[allow(dead_code, reason = "no component reads these messages")]
#[path = "fixtures/formats/l10n.rs"]
mod l10n;

use l10n::Messages;

const NUMBERS: [f64; 4] = [0.0, 1234.5, -9_876_543.21, 0.256];

/// A way to write a number, by the name it has in `expected.txt`.
type Number = (&'static str, fn(&dyn Messages, f64) -> String);
/// A way to write a moment, by the name it has in `expected.txt`.
type Moment = (&'static str, fn(&dyn Messages, DateTime) -> String);

const NUMBER_MESSAGES: [Number; 7] = [
	("number", |messages, n| messages.number(n)),
	("euros", |messages, n| messages.euros(n)),
	("dollars", |messages, n| messages.dollars(n)),
	("yen", |messages, n| messages.yen(n)),
	("percent", |messages, n| messages.percent(n)),
	("short", |messages, n| messages.short(n)),
	("long", |messages, n| messages.long(n)),
];

const DATE_MESSAGES: [Moment; 5] = [
	("day", |messages, when| messages.day(when)),
	("full_day", |messages, when| messages.full_day(when)),
	("short_day", |messages, when| messages.short_day(when)),
	("clock", |messages, when| messages.clock(when)),
	("moment", |messages, when| messages.moment(when)),
];

#[test]
fn nine_languages_write_numbers_and_dates_as_icu_does() {
	let moments = [
		DateTime::new(2026, 12, 23).unwrap().at(15, 5, 9).unwrap(),
		DateTime::new(2024, 2, 29).unwrap().at(0, 30, 0).unwrap(),
	];
	let mut written = String::new();

	for tag in l10n::AppTranslations::supported_locales() {
		let messages = l10n::AppTranslations::messages(tag);
		let _ = writeln!(written, "# {tag}");

		for (name, message) in NUMBER_MESSAGES {
			let values = NUMBERS.map(|number| message(messages, number));
			let _ = writeln!(written, "{name}: {}", values.join(" | "));
		}

		for (name, message) in DATE_MESSAGES {
			let values = moments.map(|moment| message(messages, moment).replace('\u{202f}', " "));

			let _ = writeln!(written, "{name}: {}", values.join(" | "));
		}
	}

	pretty(&written, include_str!("fixtures/formats/expected.txt"));
}

/// Fails on the first line that differs, with its invisible marks spelled
/// out.
fn pretty(written: &str, expected: &str) {
	for (index, (written, expected)) in written.lines().zip(expected.lines()).enumerate() {
		assert_eq!(
			written.escape_unicode().to_string(),
			expected.escape_unicode().to_string(),
			"line {}: wrote {written:?}, expected {expected:?}",
			index + 1
		);
	}

	assert_eq!(written.lines().count(), expected.lines().count());
}

#[test]
fn the_committed_module_is_what_the_generator_writes() {
	let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/formats");
	let generated = leptoskit_l10n_codegen::generate(&fixtures.join("locales"), "en")
		.expect("the fixture files are valid");
	assert_eq!(
		leptoskit_l10n_codegen::status(&fixtures.join("l10n.rs"), &generated).unwrap(),
		leptoskit_l10n_codegen::Status::Current,
		"tests/fixtures/formats/l10n.rs is out of date; regenerate it"
	);
}
