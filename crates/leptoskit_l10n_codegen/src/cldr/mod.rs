//! The number and date formats of every locale, from Unicode's CLDR.
//!
//! `data.jsonl` is written by `examples/update_cldr.rs`. Its first line holds
//! what the locales share; each other line is one locale, with only what
//! differs from the locale it inherits from. The data is under the Unicode
//! License; see `LICENSE` beside it.

mod date;
mod number;

use serde_json::Map;
use serde_json::Value;
use std::sync::LazyLock;

use unic_langid::LanguageIdentifier;

pub(crate) use date::check_fields as check_date_fields;
pub(crate) use date::check_pattern as check_date_pattern;

static DATA: &str = include_str!("data.jsonl");

/// What no single locale owns.
static SHARED: LazyLock<Map<String, Value>> = LazyLock::new(|| {
	let line = DATA.lines().next().expect("the data has a first line");
	parse(line)
});

/// The locale every other one inherits from in the end.
const ROOT: &str = "und";

fn parse(line: &str) -> Map<String, Value> {
	match serde_json::from_str(line) {
		Ok(Value::Object(object)) => object,
		_ => unreachable!("`update_cldr` writes an object on every line"),
	}
}

/// The shared table `name`.
fn shared(name: &str) -> &'static Map<String, Value> {
	SHARED[name].as_object().expect("the table is an object")
}

/// What `tag` says differently from the locale it inherits from.
fn own(tag: &str) -> Option<Map<String, Value>> {
	let start = format!("{{\"{tag}\":");
	let line = DATA.lines().skip(1).find(|line| line.starts_with(&start))?;

	match parse(line).remove(tag) {
		Some(Value::Object(own)) => Some(own),
		_ => unreachable!("`update_cldr` writes an object for every locale"),
	}
}

/// Whether `code` is a currency's ISO 4217 code.
pub(crate) fn has_currency(code: &str) -> bool {
	static ENGLISH: LazyLock<Locale> =
		LazyLock::new(|| Locale::find("en").expect("the data has English"));
	code.len() == 3 && ENGLISH.values.contains_key(&format!("${code}"))
}

/// Everything one locale says about writing numbers and dates.
#[derive(Debug)]
pub(crate) struct Locale {
	/// The language, for the parts of its day.
	language: String,
	/// Whether the region reads a clock of twelve hours.
	twelve_hours: bool,
	values: Map<String, Value>,
}

impl Locale {
	/// The formats of `tag`: its own, else those of its language. `None` for
	/// a language CLDR has no data for.
	pub(crate) fn find(tag: &str) -> Option<Self> {
		let id: LanguageIdentifier = tag.parse().ok()?;

		let language = match id.language.as_str() {
			// Codes that were replaced, which platforms still report.
			"iw" => "he",
			"in" => "id",
			"ji" => "yi",
			"mo" => "ro",
			"tl" => "fil",
			language => language,
		};

		let region = id.region.as_ref().map(unic_langid::subtags::Region::as_str);
		let script = id
			.script
			.as_ref()
			.map(unic_langid::subtags::Script::as_str)
			.or_else(|| {
				// Taiwan writes Chinese in its traditional script.
				shared("scripts")
					.get(&format!("{language}-{}", region?))
					.and_then(Value::as_str)
			});

		let mut candidates = Vec::new();

		if let Some(script) = script {
			candidates.extend(region.map(|region| format!("{language}-{script}-{region}")));
			candidates.push(format!("{language}-{script}"));
		}

		candidates.extend(region.map(|region| format!("{language}-{region}")));
		candidates.push(language.to_owned());

		let (found, own_values) = candidates
			.into_iter()
			.find_map(|candidate| own(&candidate).map(|values| (candidate, values)))?;
		let regions = shared("regions");
		let region = region.or_else(|| {
			regions
				.get(&found)
				.or_else(|| regions.get(language))?
				.as_str()
		});

		Some(Self {
			twelve_hours: twelve_hours(language, region),
			language: language.to_owned(),
			values: inherit(&found, own_values),
		})
	}

	fn text(&self, key: &str) -> &str {
		self.get_text(key)
			.unwrap_or_else(|| panic!("every locale has `{key}`"))
	}

	fn get_text(&self, key: &str) -> Option<&str> {
		self.values.get(key).and_then(Value::as_str)
	}

	/// The names under `key`, such as the twelve months.
	fn names(&self, key: &str) -> Vec<&str> {
		self.values
			.get(key)
			.and_then(Value::as_array)
			.unwrap_or_else(|| panic!("every locale has `{key}`"))
			.iter()
			.filter_map(Value::as_str)
			.collect()
	}

	/// The locale's digit zero.
	fn zero(&self) -> char {
		self.text("zero").chars().next().unwrap_or('0')
	}
}

/// `own_values` over everything the locales above `tag` say.
fn inherit(tag: &str, own_values: Map<String, Value>) -> Map<String, Value> {
	let mut chain = vec![own_values];
	let mut current = tag.to_owned();

	while current != ROOT {
		let (parent, values) = above(&current);
		chain.push(values);
		current = parent;
	}

	let mut merged = Map::new();

	for values in chain.into_iter().rev() {
		for (key, value) in values {
			if value.is_null() {
				merged.remove(&key);
			} else {
				merged.insert(key, value);
			}
		}
	}

	merged
}

/// The locale `tag` inherits from, and what it says itself: the one CLDR
/// names, else the tag without its last subtag.
fn above(tag: &str) -> (String, Map<String, Value>) {
	if let Some(named) = shared("parents").get(tag).and_then(Value::as_str)
		&& let Some(values) = own(named)
	{
		return (named.to_owned(), values);
	}

	let mut shorter = tag;

	while let Some((rest, _)) = shorter.rsplit_once('-') {
		if let Some(values) = own(rest) {
			return (rest.to_owned(), values);
		}

		shorter = rest;
	}

	(
		ROOT.to_owned(),
		own(ROOT).expect("the data has the root locale"),
	)
}

/// Whether a region reads a clock of twelve hours, in a language.
fn twelve_hours(language: &str, region: Option<&str>) -> bool {
	let region = region.unwrap_or("001");

	if let Some(clock) = shared("hours")
		.get(&format!("{language}-{region}"))
		.and_then(Value::as_str)
	{
		return clock == "h";
	}

	SHARED["twelveHours"]
		.as_str()
		.is_some_and(|regions| regions.split(' ').any(|other| other == region))
}

/// The pieces of a CLDR pattern: runs of text, with its quotes resolved, and
/// runs of one unquoted letter or sign.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
	Text(String),
	/// The character, and how many times it is written.
	Run(char, usize),
}

/// Splits a pattern, with `is_special` naming the characters that mean
/// something outside quotes.
fn pieces(pattern: &str, is_special: impl Fn(char) -> bool) -> Vec<Piece> {
	let mut pieces: Vec<Piece> = Vec::new();
	let mut quoted = false;
	let mut characters = pattern.chars().peekable();

	while let Some(character) = characters.next() {
		if character == '\'' {
			if characters.next_if_eq(&'\'').is_some() {
				push_text(&mut pieces, '\'');
			} else {
				quoted = !quoted;
			}
		} else if quoted || !is_special(character) {
			push_text(&mut pieces, character);
		} else if let Some(Piece::Run(last, count)) = pieces.last_mut()
			&& *last == character
		{
			*count += 1;
		} else {
			pieces.push(Piece::Run(character, 1));
		}
	}

	pieces
}

fn push_text(pieces: &mut Vec<Piece>, character: char) {
	if let Some(Piece::Text(text)) = pieces.last_mut() {
		text.push(character);
	} else {
		pieces.push(Piece::Text(character.to_string()));
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_tag_finds_the_closest_locale() {
		let decimal = |tag: &str| {
			let locale = Locale::find(tag).unwrap();
			(locale.text("decimal").to_owned(), locale.twelve_hours)
		};
		assert_eq!(decimal("en"), (".".to_owned(), true));
		assert_eq!(decimal("en-US-posix"), (".".to_owned(), true));
		assert_eq!(decimal("en-GB"), (".".to_owned(), false));
		assert_eq!(decimal("de"), (",".to_owned(), false));
		// A region without data of its own still reads its own clock.
		assert_eq!(decimal("de-US"), (",".to_owned(), true));
		assert_eq!(decimal("es"), (",".to_owned(), false));
		assert_eq!(decimal("es-MX"), (".".to_owned(), true));

		assert_eq!(decimal("pt-BR"), decimal("pt"));
		assert!(Locale::find("xx").is_none());
		assert_eq!(decimal("iw"), decimal("he"));
	}

	#[test]
	fn chinese_follows_the_script_its_region_writes() {
		let month = |tag: &str| Locale::find(tag).unwrap().text("time-short").to_owned();
		assert_eq!(month("zh-TW"), month("zh-Hant"));
		assert_ne!(month("zh-CN"), month("zh-Hant"));
		assert_eq!(month("zh-Hans-SG"), month("zh-SG"));
	}

	#[test]
	fn every_locale_inherits_all_it_leaves_out() {
		for line in DATA.lines().skip(1) {
			let (tag, _) = parse(line).into_iter().next().unwrap();
			let Some(locale) = Locale::find(&tag) else {
				panic!("{tag} is not found");
			};
			for key in [
				"zero",
				"decimalPattern",
				"currencyPattern",
				"date-full",
				"both-short",
			] {
				assert!(!locale.text(key).is_empty(), "{tag} has no {key}");
			}
			assert_eq!(locale.names("MMMM").len(), 12, "{tag}");
			assert_eq!(locale.names("EEEE").len(), 7, "{tag}");
			assert_eq!(
				locale.values["compact-long"].as_array().unwrap().len(),
				12,
				"{tag}"
			);
		}
	}

	#[test]
	fn quotes_hold_letters_that_are_text() {
		assert_eq!(
			pieces("d 'de' MMMM h''m", |character| character
				.is_ascii_alphabetic()),
			[
				Piece::Run('d', 1),
				Piece::Text(" de ".to_owned()),
				Piece::Run('M', 4),
				Piece::Text(" ".to_owned()),
				Piece::Run('h', 1),
				Piece::Text("'".to_owned()),
				Piece::Run('m', 1),
			]
		);
	}
}
