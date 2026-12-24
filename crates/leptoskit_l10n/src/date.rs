//! Dates and times, and the way a locale writes them.

use std::fmt;

use crate::number::digit_from;

/// A date and a time of day, as a clock on the wall shows them: the value a
/// message such as `{when, date, medium}` takes.
///
/// It holds no time zone. Work out the local time first, with
/// [`DateTime::from_unix_seconds`] and the user's offset from UTC, or with
/// `chrono`, whose dates and times convert into this with the `chrono`
/// feature on. Dates are Gregorian in every locale.
///
/// ```
/// use leptoskit_l10n::DateTime;
///
/// let date = DateTime::new(2026, 12, 23).unwrap();
/// assert_eq!(date.at(15, 5, 0).unwrap().to_string(), "2026-12-23T15:05:00");
/// assert_eq!(DateTime::new(2026, 2, 29), None);
///
/// // One hour ahead of UTC, as in Berlin in winter.
/// let berlin = DateTime::from_unix_seconds(1_798_038_300, 3600);
/// assert_eq!(berlin.to_string(), "2026-12-23T16:05:00");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime {
	year: i32,
	month: u8,
	day: u8,
	hour: u8,
	minute: u8,
	second: u8,
}

impl DateTime {
	/// Midnight on a date, with `month` and `day` counted from 1. `None` when
	/// the calendar has no such day.
	#[must_use]
	pub const fn new(year: i32, month: u8, day: u8) -> Option<Self> {
		if month < 1 || month > 12 || day < 1 || day > days_in_month(year, month) {
			return None;
		}

		Some(Self {
			year,
			month,
			day,
			hour: 0,
			minute: 0,
			second: 0,
		})
	}

	/// The same day at a time of day, on a 24-hour clock. `None` when a clock
	/// never shows it.
	#[must_use]
	pub const fn at(self, hour: u8, minute: u8, second: u8) -> Option<Self> {
		if hour > 23 || minute > 59 || second > 59 {
			return None;
		}

		Some(Self {
			hour,
			minute,
			second,
			..self
		})
	}

	/// The date and time `seconds` after the start of 1970 in UTC, on a clock
	/// `utc_offset` seconds ahead of UTC.
	#[must_use]
	pub const fn from_unix_seconds(seconds: i64, utc_offset: i32) -> Self {
		const DAY: i64 = 24 * 60 * 60;
		let local = seconds.saturating_add(utc_offset as i64);
		let second = local.rem_euclid(DAY);

		// Howard Hinnant's `civil_from_days`, which counts years from March,
		// so that a leap day is the last of its year:
		// https://howardhinnant.github.io/date_algorithms.html
		let days = local.div_euclid(DAY) + 719_468;
		let era = days.div_euclid(146_097);
		let day_of_era = days.rem_euclid(146_097);
		let year_of_era =
			(day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
		let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
		let shifted = (5 * day_of_year + 2) / 153;
		let month = if shifted < 10 {
			shifted + 3
		} else {
			shifted - 9
		};

		let year = year_of_era + era * 400 + (month <= 2) as i64;

		Self {
			year: if year > i32::MAX as i64 {
				i32::MAX
			} else if year < i32::MIN as i64 {
				i32::MIN
			} else {
				year as i32
			},

			month: month as u8,
			day: (day_of_year - (153 * shifted + 2) / 5 + 1) as u8,
			hour: (second / 3600) as u8,
			minute: (second / 60 % 60) as u8,
			second: (second % 60) as u8,
		}
	}

	/// The year.
	#[must_use]
	pub const fn year(self) -> i32 {
		self.year
	}

	/// The month, from 1 to 12.
	#[must_use]
	pub const fn month(self) -> u8 {
		self.month
	}

	/// The day of the month, from 1.
	#[must_use]
	pub const fn day(self) -> u8 {
		self.day
	}

	/// The hour, from 0 to 23.
	#[must_use]
	pub const fn hour(self) -> u8 {
		self.hour
	}

	/// The minute, from 0 to 59.
	#[must_use]
	pub const fn minute(self) -> u8 {
		self.minute
	}

	/// The second, from 0 to 59.
	#[must_use]
	pub const fn second(self) -> u8 {
		self.second
	}

	/// The day of the week, from 0 for Sunday to 6 for Saturday.
	#[must_use]
	pub const fn weekday(self) -> u8 {
		// Tomohiko Sakamoto's method.
		const SHIFTS: [i64; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
		let year = self.year as i64 - (self.month < 3) as i64;
		let days = year + year.div_euclid(4) - year.div_euclid(100)
			+ year.div_euclid(400)
			+ SHIFTS[self.month as usize - 1]
			+ self.day as i64;
		days.rem_euclid(7) as u8
	}
}

const fn days_in_month(year: i32, month: u8) -> u8 {
	match month {
		2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
		2 => 28,
		4 | 6 | 9 | 11 => 30,
		_ => 31,
	}
}

/// ISO 8601, such as `2026-12-23T15:05:00`.
impl fmt::Display for DateTime {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			formatter,
			"{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
			self.year, self.month, self.day, self.hour, self.minute, self.second
		)
	}
}

#[cfg(feature = "chrono")]
mod from_chrono {
	use chrono::Datelike;
	use chrono::Timelike;

	use super::DateTime;

	/// Midnight at the start of the day.
	impl From<chrono::NaiveDate> for DateTime {
		fn from(date: chrono::NaiveDate) -> Self {
			Self {
				year: date.year(),
				month: date.month() as u8,
				day: date.day() as u8,
				hour: 0,
				minute: 0,
				second: 0,
			}
		}
	}

	impl From<chrono::NaiveDateTime> for DateTime {
		fn from(moment: chrono::NaiveDateTime) -> Self {
			Self {
				hour: moment.hour() as u8,
				minute: moment.minute() as u8,
				second: moment.second() as u8,
				..moment.date().into()
			}
		}
	}

	/// The local time in the value's own time zone: convert with
	/// `with_timezone` first to show another one.
	impl<Zone: chrono::TimeZone> From<chrono::DateTime<Zone>> for DateTime {
		fn from(moment: chrono::DateTime<Zone>) -> Self {
			moment.naive_local().into()
		}
	}
}

/// How one locale writes a date, a time, or both, such as
/// `December 23, 2026` in English.
///
/// `leptoskit l10n` writes these from Unicode's CLDR data, for the formats
/// the app's messages use.
///
/// ```
/// use leptoskit_l10n::DatePart;
/// use leptoskit_l10n::DatePattern;
/// use leptoskit_l10n::DateTime;
///
/// static EN_SHORT: DatePattern = DatePattern {
/// 	zero: '0',
/// 	parts: &[
/// 		DatePart::Month(1),
/// 		DatePart::Text("/"),
/// 		DatePart::Day(1),
/// 		DatePart::Text("/"),
/// 		DatePart::YearOfCentury,
/// 	],
/// };
///
/// assert_eq!(EN_SHORT.format(DateTime::new(2026, 12, 3).unwrap()), "12/3/26");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DatePattern {
	/// The locale's digit zero. The other nine follow it in Unicode.
	pub zero: char,
	/// The pieces, in the order they are written.
	pub parts: &'static [DatePart],
}

/// One piece of a [`DatePattern`]. A number says how many digits to fill
/// with zeros: `Day(2)` writes the third as `03`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatePart {
	/// Text between the values.
	Text(&'static str),
	/// The year.
	Year(u8),
	/// The last two digits of the year.
	YearOfCentury,
	/// The quarter, from 1 to 4.
	Quarter(u8),
	/// The quarter's name.
	QuarterName(&'static [&'static str; 4]),
	/// The month, from 1 to 12.
	Month(u8),
	/// The month's name.
	MonthName(&'static [&'static str; 12]),
	/// The day of the month.
	Day(u8),
	/// The name of the day of the week, Sunday first.
	Weekday(&'static [&'static str; 7]),
	/// The hour, from 0 to 23.
	Hour24(u8),
	/// The hour, from 1 to 12.
	Hour12(u8),
	/// The hour, from 0 to 11.
	HourFromZero(u8),
	/// The minute.
	Minute(u8),
	/// The second.
	Second(u8),
	/// Before noon, or after.
	DayHalf(&'static [&'static str; 2]),
	/// The part of the day, such as "in the morning", for each hour.
	DayPart(&'static [&'static str; 24]),
}

impl DatePattern {
	/// Writes `date`.
	#[must_use]
	pub fn format(&self, date: DateTime) -> String {
		let mut text = String::new();

		for part in self.parts {
			match *part {
				DatePart::Text(literal) => text.push_str(literal),
				DatePart::Year(width) => self.number(&mut text, date.year, width),
				DatePart::YearOfCentury => {
					self.number(&mut text, date.year.rem_euclid(100), 2);
				}
				DatePart::Quarter(width) => {
					self.number(&mut text, i32::from(date.month.div_ceil(3)), width);
				}
				DatePart::QuarterName(names) => push_name(&mut text, names, (date.month - 1) / 3),
				DatePart::Month(width) => self.number(&mut text, i32::from(date.month), width),
				DatePart::MonthName(names) => push_name(&mut text, names, date.month - 1),
				DatePart::Day(width) => self.number(&mut text, i32::from(date.day), width),
				DatePart::Weekday(names) => push_name(&mut text, names, date.weekday()),
				DatePart::Hour24(width) => self.number(&mut text, i32::from(date.hour), width),
				DatePart::Hour12(width) => {
					self.number(&mut text, i32::from((date.hour + 11) % 12 + 1), width);
				}
				DatePart::HourFromZero(width) => {
					self.number(&mut text, i32::from(date.hour % 12), width);
				}
				DatePart::Minute(width) => self.number(&mut text, i32::from(date.minute), width),
				DatePart::Second(width) => self.number(&mut text, i32::from(date.second), width),
				DatePart::DayHalf(names) => push_name(&mut text, names, date.hour / 12),
				DatePart::DayPart(names) => push_name(&mut text, names, date.hour),
			}
		}

		text
	}

	/// Writes `number` in the locale's digits, with zeros in front up to
	/// `width`.
	fn number(&self, text: &mut String, number: i32, width: u8) {
		for written in format!("{number:0width$}", width = usize::from(width)).chars() {
			text.push(match written.to_digit(10) {
				Some(digit) => digit_from(self.zero, digit as u8),
				None => written,
			});
		}
	}
}

fn push_name(text: &mut String, names: &[&str], index: u8) {
	text.push_str(names[usize::from(index)]);
}

#[cfg(test)]
mod tests {
	use super::*;

	fn date(year: i32, month: u8, day: u8) -> DateTime {
		DateTime::new(year, month, day).unwrap()
	}

	#[test]
	fn only_days_and_times_that_exist() {
		assert!(DateTime::new(2024, 2, 29).is_some());
		assert!(DateTime::new(2000, 2, 29).is_some());
		assert!(DateTime::new(1900, 2, 29).is_none());
		assert!(DateTime::new(2026, 0, 1).is_none());
		assert!(DateTime::new(2026, 13, 1).is_none());
		assert!(DateTime::new(2026, 4, 31).is_none());
		assert!(DateTime::new(2026, 4, 0).is_none());
		assert!(date(2026, 1, 1).at(23, 59, 59).is_some());

		assert!(date(2026, 1, 1).at(24, 0, 0).is_none());
		assert!(date(2026, 1, 1).at(0, 60, 0).is_none());
		assert!(date(2026, 1, 1).at(0, 0, 60).is_none());
	}

	#[test]
	fn unix_seconds_count_from_1970_both_ways() {
		let at = |seconds, offset| DateTime::from_unix_seconds(seconds, offset).to_string();
		assert_eq!(at(0, 0), "1970-01-01T00:00:00");
		assert_eq!(at(-1, 0), "1969-12-31T23:59:59");
		assert_eq!(at(951_782_400, 0), "2000-02-29T00:00:00");
		assert_eq!(at(4_107_542_400, 0), "2100-03-01T00:00:00");
		// Newfoundland, three and a half hours behind.
		assert_eq!(at(0, -12_600), "1969-12-31T20:30:00");
		assert_eq!(at(-62_135_596_800, 0), "0001-01-01T00:00:00");
		assert_eq!(
			DateTime::from_unix_seconds(i64::MAX, i32::MAX).year(),
			i32::MAX
		);

		assert_eq!(
			DateTime::from_unix_seconds(i64::MIN, i32::MIN).year(),
			i32::MIN
		);
	}

	#[test]
	fn weekdays_count_from_sunday() {
		assert_eq!(date(1970, 1, 1).weekday(), 4);
		assert_eq!(date(2026, 12, 23).weekday(), 3);
		assert_eq!(date(2024, 2, 29).weekday(), 4);
		assert_eq!(date(2023, 1, 1).weekday(), 0);
		// Every day of 400 years follows the one before it.
		let mut previous = DateTime::from_unix_seconds(0, 0);

		for day in 1..146_097_i64 {
			let next = DateTime::from_unix_seconds(day * 86_400, 0);
			assert_eq!(next.weekday(), (previous.weekday() + 1) % 7, "{next}");

			assert!(next > previous);
			assert_eq!(date(next.year(), next.month(), next.day()), next);
			previous = next;
		}
	}

	#[test]
	fn every_part_reads_its_value() {
		const DAYS: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
		const MONTHS: [&str; 12] = [
			"1", "2", "March", "4", "5", "6", "7", "8", "9", "10", "11", "D",
		];
		const HALVES: [&str; 2] = ["AM", "PM"];
		const PARTS: [&str; 24] = {
			let mut parts = ["day"; 24];
			parts[0] = "night";
			parts
		};
		let write =
			|parts: &'static [DatePart], date| DatePattern { zero: '0', parts }.format(date);
		let early = date(2026, 3, 7).at(0, 4, 9).unwrap();
		let late = date(987, 12, 31).at(12, 45, 10).unwrap();

		for (parts, in_early, in_late) in [
			(&[DatePart::Year(1)][..], "2026", "987"),
			(&[DatePart::Year(4)], "2026", "0987"),
			(&[DatePart::YearOfCentury], "26", "87"),
			(&[DatePart::Quarter(1)], "1", "4"),
			(&[DatePart::QuarterName(&["a", "b", "c", "d"])], "a", "d"),
			(&[DatePart::Month(1)], "3", "12"),
			(&[DatePart::Month(2)], "03", "12"),
			(&[DatePart::MonthName(&MONTHS)], "March", "D"),
			(&[DatePart::Day(1)], "7", "31"),
			(&[DatePart::Day(2)], "07", "31"),
			(&[DatePart::Weekday(&DAYS)], "Sa", "Mo"),
			(&[DatePart::Hour24(2)], "00", "12"),
			(&[DatePart::Hour12(1)], "12", "12"),
			(&[DatePart::HourFromZero(1)], "0", "0"),
			(&[DatePart::Minute(2)], "04", "45"),
			(&[DatePart::Second(1)], "9", "10"),
			(&[DatePart::DayHalf(&HALVES)], "AM", "PM"),
			(&[DatePart::DayPart(&PARTS)], "night", "day"),
			(&[DatePart::Text("at "), DatePart::Day(1)], "at 7", "at 31"),
		] {
			assert_eq!(write(parts, early), in_early, "{parts:?}");
			assert_eq!(write(parts, late), in_late, "{parts:?}");
		}
	}

	#[test]
	fn digits_are_the_locales_own() {
		let arabic = DatePattern {
			zero: '\u{660}',
			parts: &[DatePart::Year(1), DatePart::Text("/"), DatePart::Month(2)],
		};
		assert_eq!(arabic.format(date(2026, 3, 1)), "٢٠٢٦/٠٣");
	}

	#[cfg(feature = "chrono")]
	#[test]
	fn chrono_values_convert_as_their_own_clock_shows_them() {
		let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
		assert_eq!(DateTime::from(day), date(2026, 12, 23));
		let moment = day.and_hms_opt(15, 5, 9).unwrap();
		let expected = date(2026, 12, 23).at(15, 5, 9).unwrap();
		assert_eq!(DateTime::from(moment), expected);
		let zone = chrono::FixedOffset::east_opt(3600).unwrap();
		let there = moment.and_utc().with_timezone(&zone);
		assert_eq!(DateTime::from(there), expected.date_at(16));
	}

	#[cfg(feature = "chrono")]
	impl DateTime {
		fn date_at(self, hour: u8) -> Self {
			Self { hour, ..self }
		}
	}
}
