//! CLDR plural categories, so a message can say "1 item" and "2 items" in
//! every language's own terms.

// The rules for places are in every build: one that never asks for them drops
// them when it is linked.
#[cfg_attr(not(feature = "intl-plurals"), allow(dead_code))]
mod cldr;
#[cfg(any(test, not(feature = "intl-plurals")))]
mod simple;

use std::fmt;

#[cfg(feature = "intl-plurals")]
use cldr::cardinal;
#[cfg(not(feature = "intl-plurals"))]
use simple::cardinal;

use crate::Locale;

/// A CLDR plural category: which form of a message a number takes.
///
/// English has `one` and `other`; Arabic uses all six; Japanese has `other`
/// alone. Every message with a plural names an `other` form, so there is
/// always something to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluralCategory {
	/// `zero`, as in Arabic and Latvian.
	Zero,
	/// `one`: the singular, in most languages that have one.
	One,
	/// `two`: the dual, as in Arabic, Hebrew, Welsh, and Slovenian.
	Two,
	/// `few`, as in the Slavic languages, Welsh, and Arabic.
	Few,
	/// `many`, as in the Slavic languages, Arabic, and French for large
	/// numbers.
	Many,
	/// `other`: the form every language has, and where every number goes
	/// that no other rule claims.
	Other,
}

impl PluralCategory {
	/// The CLDR keyword, as written in a message: `one`, `other`.
	#[must_use]
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Zero => "zero",
			Self::One => "one",
			Self::Two => "two",
			Self::Few => "few",
			Self::Many => "many",
			Self::Other => "other",
		}
	}
}

impl fmt::Display for PluralCategory {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(self.as_str())
	}
}

/// Which category a number takes in one language.
type Rule = fn(&Operands) -> PluralCategory;

/// The plural rules of one locale: for counts, or for places with
/// [`PluralRules::for_ordinals`].
///
/// The rules are CLDR's, found by the full tag first, then by language and
/// region, then by language alone: `pt-BR` uses the `pt` rules, while
/// `pt-PT` has its own. A language CLDR has no rules for puts every number
/// in [`PluralCategory::Other`].
///
/// ```
/// use leptoskit_l10n::Locale;
/// use leptoskit_l10n::PluralCategory;
/// use leptoskit_l10n::PluralRules;
///
/// let english = PluralRules::for_locale(&Locale::new("en-US")?);
/// assert_eq!(english.category(1), PluralCategory::One);
/// assert_eq!(english.category(2), PluralCategory::Other);
/// assert_eq!(english.category(1.5), PluralCategory::Other);
///
/// # #[cfg(feature = "intl-plurals")] {
/// let russian = PluralRules::for_locale(&Locale::new("ru")?);
/// assert_eq!(russian.category(21), PluralCategory::One);
/// assert_eq!(russian.category(3), PluralCategory::Few);
/// assert_eq!(russian.category(11), PluralCategory::Many);
/// # }
/// # Ok::<(), leptoskit_l10n::LocaleError>(())
/// ```
#[derive(Clone)]
pub struct PluralRules {
	locale: Locale,
	rule: Option<Rule>,
}

impl PluralRules {
	/// The cardinal rules for `locale`.
	#[must_use]
	pub fn for_locale(locale: &Locale) -> Self {
		Self {
			locale: locale.clone(),
			rule: rule(locale, cardinal),
		}
	}

	/// The rules for places in an order rather than counts, which a message
	/// with `{place, selectordinal, ...}` asks: in English, 21 is `one` for
	/// `21st`, 2 is `two`, 3 is `few`, and 11 is `other`.
	///
	/// ```
	/// use leptoskit_l10n::Locale;
	/// use leptoskit_l10n::PluralCategory;
	/// use leptoskit_l10n::PluralRules;
	///
	/// let places = PluralRules::for_ordinals(&Locale::new("en")?);
	/// assert_eq!(places.category(22), PluralCategory::Two);
	/// assert_eq!(places.category(12), PluralCategory::Other);
	/// # Ok::<(), leptoskit_l10n::LocaleError>(())
	/// ```
	#[must_use]
	pub fn for_ordinals(locale: &Locale) -> Self {
		Self {
			locale: locale.clone(),
			rule: rule(locale, cldr::ordinal),
		}
	}

	/// The locale the rules are for.
	#[must_use]
	pub fn locale(&self) -> &Locale {
		&self.locale
	}

	/// The category `number` takes.
	#[must_use]
	pub fn category(&self, number: impl PluralNumber) -> PluralCategory {
		number.category(self)
	}

	fn select(&self, number: Option<Operands>) -> PluralCategory {
		match (self.rule, number) {
			(Some(rule), Some(number)) => rule(&number),
			_ => PluralCategory::Other,
		}
	}
}

/// The rule for `locale`'s language in its region, or else for its language.
fn rule(locale: &Locale, find: fn(&str) -> Option<Rule>) -> Option<Rule> {
	let language = locale.language();

	locale
		.region()
		.and_then(|region| find(&format!("{language}-{region}")))
		.or_else(|| find(language))
}

/// What CLDR's rules ask about a number, under the names they use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Operands {
	/// The number, when it is whole. Rules compare it with whole numbers
	/// only, so a fraction matches none.
	n: Option<u64>,
	/// The digits before the decimal point.
	i: u64,
	/// How many digits follow the decimal point.
	v: usize,
	/// The digits after the decimal point.
	f: u64,
	/// The digits after the decimal point, without the zeros at the end.
	t: u64,
}

impl Operands {
	fn whole(number: u64) -> Self {
		Self {
			n: Some(number),
			i: number,
			v: 0,
			f: 0,
			t: 0,
		}
	}

	/// The operands of a number written with a point and no sign, such as
	/// `1.50`. Something that is not a number has none.
	fn read(written: &str) -> Option<Self> {
		let (whole, fraction) = written.split_once('.').unwrap_or((written, ""));
		let i = digits(whole)?;
		let f = if fraction.is_empty() {
			0
		} else {
			digits(fraction)?
		};

		let t = digits(fraction.trim_end_matches('0')).unwrap_or(0);

		Some(Self {
			n: (t == 0).then_some(i),
			i,
			v: fraction.len(),
			f,
			t,
		})
	}
}

/// The value of a run of digits. Rules look at no more than the last six, and
/// at whether the number is small, so a longer run keeps its last eighteen
/// behind a one.
fn digits(run: &str) -> Option<u64> {
	const KEPT: usize = 18;

	if run.is_empty() || !run.bytes().all(|digit| digit.is_ascii_digit()) {
		return None;
	}

	let cut = run.len().saturating_sub(KEPT);
	let value: u64 = run[cut..].parse().ok()?;
	let longer = run[..cut].bytes().any(|digit| digit != b'0');

	Some(value + if longer { 10_u64.pow(KEPT as u32) } else { 0 })
}

impl fmt::Debug for PluralRules {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("PluralRules")
			.field("locale", &self.locale)
			.field("known", &self.rule.is_some())
			.finish()
	}
}

mod sealed {
	pub trait Sealed {}
}

/// A number plural rules can place in a category: any integer, or a float.
///
/// Rules look at the absolute value, so `-1` is `one` in English just as `1`
/// is. Floats count by their shortest decimal form: `1.0` is `one` and `1.5`
/// is `other`. A float that is not a number is `other`.
pub trait PluralNumber: sealed::Sealed + Copy {
	#[doc(hidden)]
	fn category(self, rules: &PluralRules) -> PluralCategory;
}

macro_rules! unsigned_plural_numbers {
	($($ty:ty),*) => {$(
		impl sealed::Sealed for $ty {}

		impl PluralNumber for $ty {
			fn category(self, rules: &PluralRules) -> PluralCategory {
				rules.select(Some(Operands::whole(u64::from(self))))
			}
		}
	)*};
}

macro_rules! signed_plural_numbers {
	($($ty:ty),*) => {$(
		impl sealed::Sealed for $ty {}

		impl PluralNumber for $ty {
			fn category(self, rules: &PluralRules) -> PluralCategory {
				rules.select(Some(Operands::whole(u64::from(self.unsigned_abs()))))
			}
		}
	)*};
}

macro_rules! float_plural_numbers {
	($($ty:ty),*) => {$(
		impl sealed::Sealed for $ty {}

		impl PluralNumber for $ty {
			fn category(self, rules: &PluralRules) -> PluralCategory {
				rules.select(Operands::read(&self.abs().to_string()))
			}
		}
	)*};
}

unsigned_plural_numbers!(u8, u16, u32, u64);
signed_plural_numbers!(i8, i16, i32, i64);
float_plural_numbers!(f32, f64);

impl sealed::Sealed for usize {}

impl PluralNumber for usize {
	fn category(self, rules: &PluralRules) -> PluralCategory {
		rules.select(Some(Operands::whole(self as u64)))
	}
}

impl sealed::Sealed for isize {}

impl PluralNumber for isize {
	fn category(self, rules: &PluralRules) -> PluralCategory {
		rules.select(Some(Operands::whole(self.unsigned_abs() as u64)))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn rules(tag: &str) -> PluralRules {
		PluralRules::for_locale(&Locale::new(tag).unwrap())
	}

	#[test]
	fn every_category_has_a_keyword() {
		let all = [
			PluralCategory::Zero,
			PluralCategory::One,
			PluralCategory::Two,
			PluralCategory::Few,
			PluralCategory::Many,
			PluralCategory::Other,
		];
		let keywords: Vec<String> = all.iter().map(ToString::to_string).collect();
		assert_eq!(keywords, ["zero", "one", "two", "few", "many", "other"]);
	}

	#[cfg(feature = "intl-plurals")]
	#[test]
	fn arabic_uses_all_six_categories() {
		let arabic = rules("ar");
		assert_eq!(arabic.category(0), PluralCategory::Zero);
		assert_eq!(arabic.category(1), PluralCategory::One);
		assert_eq!(arabic.category(2), PluralCategory::Two);
		assert_eq!(arabic.category(3), PluralCategory::Few);
		assert_eq!(arabic.category(11), PluralCategory::Many);
		assert_eq!(arabic.category(100), PluralCategory::Other);
	}

	/// CLDR lists numbers for every category of every language, written with
	/// as many decimals as they show.
	#[cfg(feature = "intl-plurals")]
	#[test]
	fn every_sample_cldr_lists_takes_its_category() {
		let mut checked = 0;

		for line in include_str!("plural/samples.txt").lines() {
			let mut words = line.split(' ');
			let (kind, tag, category) = (
				words.next().unwrap(),
				words.next().unwrap(),
				words.next().unwrap(),
			);
			let locale = Locale::new(tag).unwrap();
			let rules = if kind == "ordinal" {
				PluralRules::for_ordinals(&locale)
			} else {
				PluralRules::for_locale(&locale)
			};

			for sample in words.filter(|word| !word.is_empty()) {
				let (first, last) = sample.split_once('~').unwrap_or((sample, sample));

				for number in [first, last] {
					let found = rules.select(Operands::read(number));
					assert_eq!(found.as_str(), category, "{number} as a {kind} in {tag}");
					checked += 1;
				}
			}
		}

		assert!(checked > 10_000, "only {checked} samples");
	}

	/// The rules an app without the table counts by are CLDR's.
	#[cfg(feature = "intl-plurals")]
	#[test]
	fn the_simple_rules_agree_with_cldr() {
		for line in include_str!("plural/samples.txt").lines() {
			let mut words = line.split(' ');
			let (kind, tag) = (words.next().unwrap(), words.next().unwrap());
			let Some(simple) = simple::cardinal(tag).filter(|_| kind == "cardinal") else {
				continue;
			};
			let cldr = cardinal(tag).unwrap();

			for number in words.skip(1).flat_map(|sample| sample.split('~')) {
				// A number in Rust has no zeros after its last digit.
				if let Ok(number) = number.parse::<f64>() {
					let number = Operands::read(&number.to_string()).unwrap();
					assert_eq!(simple(&number), cldr(&number), "{number:?} in {tag}");
				}
			}
		}
	}

	#[cfg(feature = "intl-plurals")]
	#[test]
	fn fractions_and_long_numbers_keep_what_rules_ask() {
		// A language that looks at the last digit looks at whole numbers.
		assert_eq!(rules("be").category(21), PluralCategory::One);
		assert_eq!(rules("be").category(1.2), PluralCategory::Other);
		assert_eq!(rules("lt").category(2.5), PluralCategory::Many);
		assert_eq!(rules("is").category(1.1), PluralCategory::One);
		assert_eq!(rules("is").category(1.2), PluralCategory::Other);

		assert_eq!(rules("en").category(1e300), PluralCategory::Other);
		assert_eq!(rules("fr").category(1e21), PluralCategory::Many);
		assert_eq!(rules("ru").category(u64::MAX), PluralCategory::Many);
		assert_eq!(Operands::read("1.50").unwrap().f, 50);
		assert_eq!(Operands::read("1.50").unwrap().t, 5);
		assert_eq!(Operands::read("inf"), None);
		assert_eq!(Operands::read("1."), Operands::read("1"));
	}

	#[test]
	fn ordinals_have_rules_of_their_own() {
		let places = PluralRules::for_ordinals(&Locale::new("en-GB").unwrap());
		assert_eq!(places.category(1), PluralCategory::One);
		assert_eq!(places.category(2), PluralCategory::Two);
		assert_eq!(places.category(3), PluralCategory::Few);
		assert_eq!(places.category(4), PluralCategory::Other);
		assert_eq!(places.category(11), PluralCategory::Other);
		assert_eq!(places.category(121), PluralCategory::One);
		let german = PluralRules::for_ordinals(&Locale::new("de").unwrap());

		assert_eq!(german.category(1), PluralCategory::Other);
	}

	#[test]
	fn regions_scripts_and_unknown_languages_fall_back_in_order() {
		assert_eq!(rules("pt").category(0), PluralCategory::One);
		assert_eq!(rules("pt-BR").category(0), PluralCategory::One);
		assert_eq!(rules("pt-PT").category(0), PluralCategory::Other);
		assert_eq!(rules("zh-Hant-TW").category(1), PluralCategory::Other);
		#[cfg(feature = "intl-plurals")]
		assert_eq!(rules("ru-Cyrl-RU").category(1), PluralCategory::One);
		let unknown = rules("xx");
		assert_eq!(unknown.category(1), PluralCategory::Other);

		assert_eq!(unknown.locale(), &Locale::new("xx").unwrap());

		assert_eq!(
			format!("{unknown:?}"),
			"PluralRules { locale: Locale(\"xx\"), known: false }"
		);
		assert!(format!("{:?}", rules("en")).ends_with("known: true }"));
	}

	#[test]
	fn every_number_type_counts_by_its_absolute_value() {
		let english = rules("en");
		assert_eq!(english.category(1_u8), PluralCategory::One);
		assert_eq!(english.category(1_u16), PluralCategory::One);
		assert_eq!(english.category(1_u32), PluralCategory::One);
		assert_eq!(english.category(1_u64), PluralCategory::One);
		assert_eq!(english.category(1_usize), PluralCategory::One);
		assert_eq!(english.category(-1_i8), PluralCategory::One);
		assert_eq!(english.category(-1_i16), PluralCategory::One);

		assert_eq!(english.category(-1_i32), PluralCategory::One);
		assert_eq!(english.category(i64::MIN), PluralCategory::Other);
		assert_eq!(english.category(-1_isize), PluralCategory::One);
		assert_eq!(english.category(1.0_f32), PluralCategory::One);
		assert_eq!(english.category(-1.0_f64), PluralCategory::One);
		assert_eq!(english.category(1.5_f64), PluralCategory::Other);
		assert_eq!(english.category(f64::NAN), PluralCategory::Other);
		assert_eq!(english.category(f64::INFINITY), PluralCategory::Other);

		assert_eq!(rules("fr").category(1.5), PluralCategory::One);
	}
}
