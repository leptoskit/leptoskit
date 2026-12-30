//! Calendar dates in formulas: reading `2027-03-09` and writing it the way
//! people do. There is no clock here: a document only knows the dates the
//! application shares.

use crate::expr::FormulaError;
use crate::value::Value;

const MONTHS: [&str; 12] = [
	"January",
	"February",
	"March",
	"April",
	"May",
	"June",
	"July",
	"August",
	"September",
	"October",
	"November",
	"December",
];

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// A day in the Gregorian calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Date {
	year: i64,
	month: i64,
	day: i64,
}

fn leap(year: i64) -> bool {
	year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in(year: i64, month: i64) -> i64 {
	match month {
		2 if leap(year) => 29,
		2 => 28,
		4 | 6 | 9 | 11 => 30,
		_ => 31,
	}
}

/// Reads `2027-03-09`, or a month, `2027-03`, as its first day. A time after
/// the date is left out.
fn read(text: &str) -> Option<Date> {
	let day = text.split(['T', ' ']).next()?;
	let mut parts = day.split('-');
	let year = part(parts.next()?, 4)?;
	let month = part(parts.next()?, 2)?;
	let day = match parts.next() {
		Some(day) => part(day, 2)?,
		None => 1,
	};

	(parts.next().is_none()
		&& (1..=12).contains(&month)
		&& (1..=days_in(year, month)).contains(&day))
	.then_some(Date { year, month, day })
}

fn part(text: &str, digits: usize) -> Option<i64> {
	(text.len() == digits && text.bytes().all(|byte| byte.is_ascii_digit()))
		.then(|| text.parse().ok())?
}

/// Whether `text` is a day the calendar has, written `2027-03-09`.
pub(crate) fn is_day(text: &str) -> bool {
	text.len() == 10 && read(text).is_some()
}

impl Date {
	/// Days since 1 January 1970.
	fn number(self) -> i64 {
		// Counts from March, so the leap day ends the year.
		let year = if self.month <= 2 {
			self.year - 1
		} else {
			self.year
		};
		let era = year.div_euclid(400);
		let year_of_era = year.rem_euclid(400);
		let day_of_year = (153 * ((self.month + 9) % 12) + 2) / 5 + self.day - 1;
		era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year
			- 719_468
	}

	fn weekday(self) -> &'static str {
		// 1 January 1970 was a Thursday.
		WEEKDAYS[(self.number() + 3).rem_euclid(7) as usize]
	}

	fn month_name(self) -> &'static str {
		MONTHS[(self.month - 1) as usize]
	}
}

fn date(value: &Value, function: &str) -> Result<Option<Date>, FormulaError> {
	match value {
		Value::Null => Ok(None),
		Value::Text(text) if text.is_empty() => Ok(None),
		Value::Text(text) => read(text).map(Some).ok_or_else(|| {
			FormulaError(format!(
				"`{function}` needs a date such as \"2027-03-09\", not {text:?}"
			))
		}),
		other => Err(FormulaError(format!(
			"`{function}` needs a date such as \"2027-03-09\", not a {}",
			other.kind()
		))),
	}
}

/// `date(value, style)`.
pub(crate) fn format(value: &Value, style: &Value) -> Result<Value, FormulaError> {
	let Some(date) = date(value, "date")? else {
		return Ok(Value::Null);
	};
	let short = &date.month_name()[..3];
	let Date { year, day, .. } = date;
	let style = style.to_string();

	Ok(Value::Text(match style.as_str() {
		"" | "medium" => format!("{day} {short} {year}"),
		"short" => format!("{day} {short}"),
		"weekday" => format!("{} {day} {short}", date.weekday()),
		"month" => format!("{} {year}", date.month_name()),
		"month-short" => short.to_owned(),
		"day" => day.to_string(),
		other => {
			return Err(FormulaError(format!(
				"`date` writes `medium`, `short`, `weekday`, `month`, `month-short`, or `day`, not \
				 {other:?}"
			)));
		}
	}))
}

/// `days_between(from, to)`.
pub(crate) fn between(from: &Value, to: &Value) -> Result<Value, FormulaError> {
	let (Some(from), Some(to)) = (date(from, "days_between")?, date(to, "days_between")?) else {
		return Ok(Value::Null);
	};
	Ok(Value::Number((to.number() - from.number()) as f64))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn shown(text: &str, style: &str) -> String {
		format(&Value::from(text), &Value::from(style))
			.unwrap()
			.to_string()
	}

	#[test]
	fn writes_dates_the_way_people_do() {
		assert_eq!(shown("2027-03-09", ""), "9 Mar 2027");
		assert_eq!(shown("2027-03-09", "short"), "9 Mar");
		assert_eq!(shown("2027-03-09", "weekday"), "Tue 9 Mar");
		assert_eq!(shown("2027-03-09T08:00:00Z", "month"), "March 2027");
		assert_eq!(shown("2027-03", "month-short"), "Mar");
		assert_eq!(shown("2027-03-09", "day"), "9");
		assert_eq!(
			format(&Value::Null, &Value::Null).unwrap(),
			Value::Null,
			"a missing date shows as nothing"
		);
	}

	#[test]
	fn refuses_what_is_not_a_date() {
		for text in [
			"tomorrow",
			"2027-02-29",
			"2027-13-01",
			"2027-1-1",
			"2027-03-09-01",
			"27-03-09",
		] {
			assert!(format(&Value::from(text), &Value::Null).is_err(), "{text}");
		}
		assert!(format(&Value::Number(1.0), &Value::Null).is_err());
		assert!(format(&Value::from("2027-03-09"), &Value::from("long")).is_err());
		assert!(is_day("2028-02-29"));
		assert!(!is_day("2027-02-29"));
		assert!(!is_day("2027-02"));
	}

	#[test]
	fn counts_days_across_years_and_leap_days() {
		let days = |from: &str, to: &str| between(&Value::from(from), &Value::from(to)).unwrap();
		assert_eq!(days("2027-12-31", "2028-01-01"), Value::Number(1.0));
		assert_eq!(days("2028-02-28", "2028-03-01"), Value::Number(2.0));
		assert_eq!(days("2027-03-09", "2027-03-01"), Value::Number(-8.0));
		assert_eq!(days("2000-01-01", "2400-01-01"), Value::Number(146_097.0));
		assert_eq!(
			between(&Value::Null, &Value::from("2027-03-09")).unwrap(),
			Value::Null
		);
	}
}
