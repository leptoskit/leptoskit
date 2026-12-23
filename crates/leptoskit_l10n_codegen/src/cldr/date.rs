//! One locale's way of writing dates and times.
//!
//! A message asks for fields, such as `yMMMd`, and the locale decides their
//! order and what stands between them. CLDR lists the common combinations;
//! the rest follow the rules of its date pattern generator
//! (<https://unicode.org/reports/tr35/tr35-dates.html#Matching_Skeletons>):
//! the closest combination with the widths changed, and a date and a time
//! joined.

use proc_macro2::Literal;
use proc_macro2::TokenStream;
use quote::quote;
use serde_json::Value;

use super::Locale;
use super::Piece;
use super::pieces;
use super::shared;
use crate::format::DateFormat;

/// The fields of a date, then those of a time, in the order CLDR writes them
/// in the name of a combination.
const DATE_FIELDS: [char; 5] = ['y', 'Q', 'M', 'E', 'd'];
const TIME_FIELDS: [char; 4] = ['h', 'H', 'm', 's'];

/// The fields of a combination such as `yMMMd`, each with how many times its
/// letter is written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Fields(Vec<(char, usize)>);

impl Fields {
	/// Reads a combination, with letters that mean the same made one.
	fn read(written: &str, twelve_hours: bool) -> Result<Self, String> {
		let mut fields = Self::default();

		for piece in pieces(written, |character| character.is_ascii_alphabetic()) {
			let Piece::Run(letter, count) = piece else {
				return Err(format!(
					"`{written}` is not a list of date fields: write only their letters, such as \
					 `yMMMd` or `jm`"
				));
			};

			let letter = match letter {
				'L' => 'M',
				'c' | 'e' => 'E',
				'q' => 'Q',
				'Y' => 'y',
				'j' if twelve_hours => 'h',
				'j' => 'H',
				// The hours of a twelve-hour clock bring it along, and Thai its
				// era.
				'a' | 'G' => continue,
				_ => letter,
			};

			let most = match letter {
				'y' | 'd' | 'h' | 'H' | 'm' | 's' => 2,
				'M' => 5,
				'E' => 6,
				'Q' => 4,
				_ => {
					return Err(format!(
						"`{letter}` in `{written}` is not a field a message can show: use `y`, \
						 `Q`, `M`, `E`, `d`, `j`, `h`, `H`, `m`, or `s`"
					));
				}
			};

			if count > most {
				return Err(format!(
					"`{}` in `{written}` is too long: `{letter}` is written at most {most} times",
					letter.to_string().repeat(count)
				));
			}

			if fields.width(letter).is_some() {
				return Err(format!("`{written}` names `{letter}` twice"));
			}

			fields.0.push((letter, count));
		}

		if fields.0.is_empty() {
			return Err("a date needs the fields to show, such as `yMMMd` or `jm`".to_owned());
		}

		if fields.width('h').is_some() && fields.width('H').is_some() {
			return Err(format!(
				"`{written}` asks for a clock of 12 hours and one of 24: keep one, or write `j` \
				 for the one the locale reads"
			));
		}

		Ok(fields)
	}

	fn width(&self, letter: char) -> Option<usize> {
		self.0
			.iter()
			.find(|(field, _)| *field == letter)
			.map(|(_, count)| *count)
	}

	/// The fields `wanted` names.
	fn only(&self, wanted: &[char]) -> Self {
		Self(
			self.0
				.iter()
				.filter(|(letter, _)| wanted.contains(letter))
				.copied()
				.collect(),
		)
	}

	/// How far `other` is from these fields, by CLDR's measure: names of
	/// another length are near, and a number where a name belongs is far.
	/// `None` when it has other fields.
	fn distance(&self, other: &Self) -> Option<u32> {
		if self.0.len() != other.0.len() {
			return None;
		}

		self.0
			.iter()
			.map(|(letter, count)| {
				let there = other.width(*letter)?;
				Some(place(*letter, *count).abs_diff(place(*letter, there)))
			})
			.sum()
	}

	/// Whether `other` has the same fields, with names of the same length and
	/// numbers of any.
	fn is_like(&self, other: &Self) -> bool {
		self.0.len() == other.0.len()
			&& self.0.iter().all(|(letter, count)| {
				other.width(*letter).is_some_and(|there| {
					let (here, there) = (place(*letter, *count), place(*letter, there));
					here == there || here > 0 && there > 0
				})
			})
	}

	/// The combination as CLDR writes it.
	fn name(&self) -> String {
		self.0
			.iter()
			.map(|(letter, count)| letter.to_string().repeat(*count))
			.collect()
	}
}

/// Where a width stands among a field's others: numbers on one side, and on
/// the other, far away, names from narrow to wide.
fn place(letter: char, count: usize) -> i32 {
	match (letter, count) {
		('E', 1 | 2) | ('M' | 'Q' | 'E', 3) => -259,
		('M' | 'Q' | 'E', 4) => -260,
		('M' | 'Q' | 'E', 5) => -257,
		('E', 6) => -258,
		_ => 256 + i32::from(count == 2),
	}
}

/// Whether the fields of a combination are ones a message can show, and ones
/// some locale can put in order.
pub(crate) fn check_fields(written: &str) -> Result<(), String> {
	let fields = Fields::read(written, false)?;
	let root = Locale::find("en").expect("the data has English");
	root.combination(&fields).map(drop).ok_or_else(|| {
		format!(
			"no locale says how to write `{written}` together: add the fields between, such as the \
			 month between a year and a day"
		)
	})
}

/// Whether a pattern has only fields a message can show.
pub(crate) fn check_pattern(pattern: &str) -> Result<(), String> {
	// Two quotes side by side are one in the text, so a pair either way.
	if !pattern.matches('\'').count().is_multiple_of(2) {
		return Err(format!(
			"the pattern `{pattern}` opens a quote that never closes"
		));
	}

	for piece in pieces(pattern, |character| character.is_ascii_alphabetic()) {
		if let Piece::Run(letter, count) = piece
			&& !is_known(letter, count)
		{
			return Err(format!(
				"`{}` in the pattern `{pattern}` is not a date field; put text between `'`",
				letter.to_string().repeat(count)
			));
		}
	}

	Ok(())
}

/// Whether [`Locale::part`] writes `letter` written `count` times.
fn is_known(letter: char, count: usize) -> bool {
	match letter {
		'M' | 'L' => count <= 5,
		'E' | 'c' => count <= 6,
		'y' | 'Q' | 'q' => count <= 4,
		'd' | 'h' | 'H' | 'K' | 'm' | 's' => count <= 2,
		'a' | 'B' => count == 1,
		_ => false,
	}
}

impl Locale {
	/// `format` as a `DatePattern` of the runtime crate.
	pub(crate) fn date(&self, format: &DateFormat, runtime: &TokenStream) -> TokenStream {
		let pattern = self.date_pattern(format);
		let zero = self.zero();
		let parts = pieces(&pattern, |character| character.is_ascii_alphabetic())
			.into_iter()
			.map(|piece| match piece {
				Piece::Text(text) => quote!(#runtime::DatePart::Text(#text)),
				Piece::Run(letter, count) => {
					let part = self.part(letter, count);
					quote!(#runtime::DatePart::#part)
				}
			});

		quote! {
			#runtime::DatePattern {
				zero: #zero,
				parts: &[#(#parts),*],
			}
		}
	}

	/// The CLDR pattern of `format`, such as `MMM d, y`.
	pub(crate) fn date_pattern(&self, format: &DateFormat) -> String {
		match format {
			DateFormat::Date(style) => self.text(&format!("date-{style}")).to_owned(),
			DateFormat::Time(style) => self.text(&format!("time-{style}")).to_owned(),
			DateFormat::Pattern(pattern) => pattern.clone(),
			DateFormat::Fields(combinations) => {
				let mut patterns = combinations.iter().map(|written| {
					let fields =
						Fields::read(written, self.twelve_hours).expect("the fields were checked");
					let pattern = self
						.combination(&fields)
						.or_else(|| {
							// English has every combination that was checked.
							Self::find("en")?.combination(&fields)
						})
						.expect("the fields were checked");
					(fields, pattern)
				});
				let (fields, first) = patterns.next().expect("there is at least one");
				patterns.fold(first, |date, (_, time)| self.join(&fields, &date, &time))
			}
		}
	}

	/// The pattern for `fields`: the locale's own, one with other widths, or
	/// a date and a time joined.
	fn combination(&self, fields: &Fields) -> Option<String> {
		if let Some(pattern) = self.closest(fields) {
			return Some(pattern);
		}

		let date = fields.only(&DATE_FIELDS);
		let time = fields.only(&TIME_FIELDS);

		if date.0.is_empty() || time.0.is_empty() {
			// One field needs no order.
			return (fields.0.len() == 1).then(|| fields.name());
		}

		let joined = self.join(&date, &self.combination(&date)?, &self.combination(&time)?);
		Some(joined)
	}

	/// The pattern with these fields whose widths are closest, with its widths
	/// changed to these. The locale's own dates and times count too, where no
	/// listed pattern has the same fields and names.
	fn closest(&self, fields: &Fields) -> Option<String> {
		let listed: Vec<(Fields, &str)> = self
			.values
			.iter()
			.filter_map(|(key, pattern)| {
				let fields = Fields::read(key.strip_prefix('~')?, false).ok()?;
				Some((fields, pattern.as_str()?))
			})
			.collect();
		let styles = self.values.iter().filter_map(|(key, pattern)| {
			let is_style = key.starts_with("date-") || key.starts_with("time-");
			let pattern = pattern.as_str().filter(|_| is_style)?;
			let letters = letters(pattern);
			let fields = Fields::read(&letters, false).ok()?;
			if listed.iter().any(|(listed, _)| listed.is_like(&fields)) {
				return None;
			}

			// Names in the form that stands alone are a last resort.
			let alone = if letters.contains(['c', 'L']) { 32 } else { 0 };
			Some((alone, true, fields, pattern))
		});
		let (distance, is_style, there, pattern) = styles
			.chain(
				listed
					.iter()
					.map(|(fields, pattern)| (0, false, fields.clone(), *pattern)),
			)
			.filter_map(|(more, is_style, there, pattern)| {
				Some((fields.distance(&there)? + more, is_style, there, pattern))
			})
			.min_by_key(|(distance, ..)| *distance)?;

		if distance == 0 {
			return Some(pattern.to_owned());
		}

		let mut changed = String::new();

		for piece in pieces(pattern, |character| character.is_ascii_alphabetic()) {
			match piece {
				Piece::Text(text) => changed.push_str(&quoted(&text)),
				Piece::Run(letter, count) => {
					let width = changed_width(letter, count, fields, &there, is_style);
					changed.extend(std::iter::repeat_n(letter, width));
				}
			}
		}

		Some(changed)
	}

	/// A date and a time side by side, closer together the shorter the date.
	fn join(&self, date_fields: &Fields, date: &str, time: &str) -> String {
		let width = match (date_fields.width('M'), date_fields.width('E')) {
			(Some(4), Some(_)) => "full",
			(Some(4), None) => "long",
			(Some(3), _) => "medium",
			_ => "short",
		};

		self.text(&format!("both-{width}"))
			.replace("{1}", date)
			.replace("{0}", time)
	}

	/// One field of a pattern as a variant of the runtime's `DatePart`.
	fn part(&self, letter: char, count: usize) -> TokenStream {
		let width = Literal::usize_unsuffixed(count);
		let names = |shortest: usize| {
			let key = letter.to_string().repeat(count.max(shortest));
			let names = self.names(&key);
			quote!(&[#(#names),*])
		};

		match (letter, count) {
			('y' | 'Y', 2) => quote!(YearOfCentury),
			// A few locales write the year of the week, `Y`, where they mean
			// the year.
			('y' | 'Y', _) => quote!(Year(#width)),
			('Q' | 'q', 1 | 2) => quote!(Quarter(#width)),
			('Q' | 'q', _) => {
				let names = names(3);
				quote!(QuarterName(#names))
			}
			('M' | 'L', 1 | 2) => quote!(Month(#width)),
			('M' | 'L', _) => {
				let names = names(3);
				quote!(MonthName(#names))
			}
			('d', _) => quote!(Day(#width)),
			('E' | 'c', _) => {
				let names = names(3);
				quote!(Weekday(#names))
			}
			('H', _) => quote!(Hour24(#width)),
			('h', _) => quote!(Hour12(#width)),
			('K', _) => quote!(HourFromZero(#width)),
			('m', _) => quote!(Minute(#width)),
			('s', _) => quote!(Second(#width)),
			('a', _) => {
				let names = names(1);
				quote!(DayHalf(#names))
			}
			('B', _) => {
				let names = self.parts_of_the_day();
				quote!(DayPart(&[#(#names),*]))
			}
			('G', _) => {
				let era = self.text("G");
				quote!(Text(#era))
			}
			_ => unreachable!("`{letter}` is not a field any kept pattern has"),
		}
	}

	/// What each hour's part of the day is called.
	fn parts_of_the_day(&self) -> Vec<&str> {
		let hours = shared("dayPeriods")
			.get(&self.language)
			.and_then(Value::as_str);
		let names = self.values.get("B").and_then(Value::as_object);
		let halves = self.names("a");

		(0..24)
			.map(|hour| {
				hours
					.and_then(|hours| names?.get(hours.split(' ').nth(hour)?)?.as_str())
					.unwrap_or(halves[hour / 12])
			})
			.collect()
	}
}

/// The width a field of a listed pattern gets when a message asks for the
/// same fields at other widths.
fn changed_width(
	letter: char,
	count: usize,
	wanted: &Fields,
	listed: &Fields,
	is_style: bool,
) -> usize {
	let field = match letter {
		'L' => 'M',
		'c' => 'E',
		'q' => 'Q',
		'Y' => 'y',
		_ => letter,
	};

	// The locale decides how many digits a time has.
	if TIME_FIELDS.contains(&field) {
		return count;
	}

	let Some(width) = wanted.width(field) else {
		return count;
	};
	let is_name = |width| matches!(field, 'M' | 'Q') && width > 2 || field == 'E';

	if !is_style && (listed.width(field) == Some(width) || is_name(count) != is_name(width)) {
		return count;
	}

	if field == 'E' { width.max(3) } else { width }
}

/// The field letters of a pattern, without the text between them.
fn letters(pattern: &str) -> String {
	pieces(pattern, |character| character.is_ascii_alphabetic())
		.into_iter()
		.filter_map(|piece| match piece {
			Piece::Run(letter, count) => Some(letter.to_string().repeat(count)),
			Piece::Text(_) => None,
		})
		.collect()
}

/// Text as a pattern writes it.
fn quoted(text: &str) -> String {
	let text = text.replace('\'', "''");

	if text.contains(|character: char| character.is_ascii_alphabetic()) {
		format!("'{text}'")
	} else {
		text
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn pattern(tag: &str, fields: &str) -> String {
		let fields = fields.split('+').map(str::to_owned).collect();
		Locale::find(tag)
			.unwrap()
			.date_pattern(&DateFormat::Fields(fields))
	}

	#[test]
	fn a_locale_puts_the_fields_in_its_own_order() {
		for (tag, fields, expected) in [
			("en", "yMMMd", "MMM d, y"),
			("en-GB", "yMMMd", "d MMM y"),
			("de", "yMMMMEEEEd", "EEEE, d. MMMM y"),
			("ja", "yMd", "y/M/d"),
			// No pattern has these widths, so the closest one stretches.
			("en", "yMMdd", "MM/dd/y"),
			("de", "yMMMMd", "d. MMMM y"),
			// `j` is the clock the region reads.
			("en", "jm", "h:mm\u{202f}a"),
			("en-GB", "jm", "HH:mm"),
			("fr-CA", "jm", "HH 'h' mm"),
			// `H` and `h` ask for one.
			("en", "Hm", "HH:mm"),
			("de", "hm", "h:mm\u{202f}a"),
			// A date and a time in one skeleton, and beside each other.
			("en", "yMMMMdjm", "MMMM d, y 'at' h:mm\u{202f}a"),
			("en", "yMMMd+jm", "MMM d, y, h:mm\u{202f}a"),
			// A month alone is not the one inside a date.
			("pl", "MMMM", "LLLL"),
			("pl", "MMMMd", "d MMMM"),
		] {
			assert_eq!(pattern(tag, fields), expected, "{fields} in {tag}");
		}
	}

	#[test]
	fn a_pattern_has_only_fields_a_message_can_show() {
		assert_eq!(check_pattern("yyyy-MM-dd 'at' HH:mm"), Ok(()));
		assert_eq!(check_pattern("h 'o''clock'"), Ok(()));
		assert_eq!(
			check_pattern("yyyy 'at"),
			Err("the pattern `yyyy 'at` opens a quote that never closes".to_owned())
		);
		assert!(check_pattern("HH:mm zzzz").unwrap_err().contains("`zzzz`"));
		assert!(check_pattern("yyyyy").unwrap_err().contains("`yyyyy`"));
	}

	#[test]
	fn fields_are_checked_before_a_locale_reads_them() {
		assert_eq!(check_fields("yMMMMEEEEd"), Ok(()));
		assert!(check_fields("").is_err());
		assert!(check_fields("yyMMMd").is_ok());
		assert!(check_fields("yMMMMw").unwrap_err().contains("`w`"));
	}
}
