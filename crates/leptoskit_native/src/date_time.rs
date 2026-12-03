//! The text of date and time fields: a [`Keyboard::Date`], [`Keyboard::Time`],
//! or [`Keyboard::DateTime`] field's value is the ISO 8601 text a browser's
//! own picker produces, and the same text everywhere else.
//!
//! Well-formed values of one kind have a fixed width, so they sort as text
//! in the order of the dates and times they name, and a bound is checked by
//! comparing text. There is no time zone here: a date-time is the time on
//! the wall, and the app pairs it with a zone it picks separately.

use crate::Keyboard;

/// Why a date or time field's text isn't a value it takes, from
/// [`Keyboard::check`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DateTimeError {
	/// The field is empty. A browser also reports an empty value while a
	/// person has filled in only part of its picker.
	Empty,
	/// The text isn't in the kind's format, or names a day the calendar
	/// doesn't have, such as `2026-02-29`, or a time such as `24:00`.
	Malformed,
	/// The value is earlier than the field's `min`.
	BeforeMin,
	/// The value is later than the field's `max`.
	AfterMax,
}

impl Keyboard {
	/// The ISO 8601 shape a date or time field's value takes, which other
	/// platforms show as the field's placeholder: `YYYY-MM-DD`, `HH:MM`, or
	/// `YYYY-MM-DDTHH:MM`. `None` for every other keyboard.
	///
	/// ```
	/// use leptoskit_native::Keyboard;
	///
	/// assert_eq!(
	/// 	Keyboard::DateTime.date_time_format(),
	/// 	Some("YYYY-MM-DDTHH:MM")
	/// );
	/// assert_eq!(Keyboard::Email.date_time_format(), None);
	/// ```
	#[must_use]
	pub const fn date_time_format(self) -> Option<&'static str> {
		match self {
			Self::Date => Some("YYYY-MM-DD"),
			Self::Time => Some("HH:MM"),
			Self::DateTime => Some("YYYY-MM-DDTHH:MM"),
			Self::Text
			| Self::Email
			| Self::Number
			| Self::Decimal
			| Self::Phone
			| Self::Url
			| Self::Search => None,
		}
	}

	/// Checks a field's text the way a browser checks a date or time input:
	/// its shape, a day the calendar has, and the inclusive `min` and `max`.
	/// A bound that isn't in the kind's shape is ignored, as a browser
	/// ignores it; bounds never wrap past midnight. Every other keyboard
	/// takes any text.
	///
	/// Run it on every platform: a browser's picker keeps a person inside
	/// the bounds, but text typed into it, and every other platform's text
	/// field, can hold anything.
	///
	/// ```
	/// use leptoskit_native::DateTimeError;
	/// use leptoskit_native::Keyboard;
	///
	/// let min = Some("2026-12-02T09:00");
	///
	/// assert_eq!(
	/// 	Keyboard::DateTime.check("2026-12-24T18:30", min, None),
	/// 	Ok(())
	/// );
	/// assert_eq!(
	/// 	Keyboard::DateTime.check("2026-12-01T18:30", min, None),
	/// 	Err(DateTimeError::BeforeMin),
	/// );
	/// assert_eq!(
	/// 	Keyboard::Date.check("2026-02-29", None, None),
	/// 	Err(DateTimeError::Malformed),
	/// );
	/// ```
	///
	/// # Errors
	///
	/// The first of [`DateTimeError::Empty`], [`DateTimeError::Malformed`],
	/// [`DateTimeError::BeforeMin`], and [`DateTimeError::AfterMax`] that
	/// applies.
	pub fn check(
		self,
		text: &str,
		min: Option<&str>,
		max: Option<&str>,
	) -> Result<(), DateTimeError> {
		if self.date_time_format().is_none() {
			return Ok(());
		}

		if text.is_empty() {
			return Err(DateTimeError::Empty);
		}

		if !self.is_well_formed(text) {
			return Err(DateTimeError::Malformed);
		}

		if min.is_some_and(|min| self.is_well_formed(min) && text < min) {
			return Err(DateTimeError::BeforeMin);
		}

		if max.is_some_and(|max| self.is_well_formed(max) && text > max) {
			return Err(DateTimeError::AfterMax);
		}

		Ok(())
	}

	/// Whether `text` is a value of this date or time kind. `false` for
	/// every other keyboard.
	pub(crate) fn is_well_formed(self, text: &str) -> bool {
		let text = text.as_bytes();

		match self {
			Self::Date => is_date(text),
			Self::Time => is_time(text),
			Self::DateTime => {
				text.len() == 16 && text[10] == b'T' && is_date(&text[..10]) && is_time(&text[11..])
			}
			Self::Text
			| Self::Email
			| Self::Number
			| Self::Decimal
			| Self::Phone
			| Self::Url
			| Self::Search => false,
		}
	}
}

/// `YYYY-MM-DD`, a day the proleptic Gregorian calendar has, from year 1.
fn is_date(text: &[u8]) -> bool {
	let [y0, y1, y2, y3, b'-', m0, m1, b'-', d0, d1] = *text else {
		return false;
	};
	let (Some(year), Some(month), Some(day)) = (
		number(&[y0, y1, y2, y3]),
		number(&[m0, m1]),
		number(&[d0, d1]),
	) else {
		return false;
	};

	year >= 1 && (1..=12).contains(&month) && (1..=days_in(year, month)).contains(&day)
}

/// `HH:MM` on a 24-hour clock.
fn is_time(text: &[u8]) -> bool {
	let [h0, h1, b':', m0, m1] = *text else {
		return false;
	};

	number(&[h0, h1]).is_some_and(|hour| hour < 24)
		&& number(&[m0, m1]).is_some_and(|minute| minute < 60)
}

/// The number ASCII digits spell, or `None` for anything else.
fn number(digits: &[u8]) -> Option<u32> {
	digits.iter().try_fold(0, |total: u32, digit| {
		digit
			.is_ascii_digit()
			.then(|| total * 10 + u32::from(digit - b'0'))
	})
}

const fn days_in(year: u32, month: u32) -> u32 {
	match month {
		2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
			29
		}
		2 => 28,
		4 | 6 | 9 | 11 => 30,
		_ => 31,
	}
}
