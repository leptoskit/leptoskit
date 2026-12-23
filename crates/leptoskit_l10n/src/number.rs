//! Numbers written the way a locale writes them.

use std::fmt;
use std::sync::LazyLock;

use crate::PluralCategory;
use crate::PluralNumber;
use crate::PluralRules;

/// How one locale writes numbers in one style, such as US dollars in German.
///
/// `leptoskit l10n` writes these from Unicode's CLDR data, for the styles
/// the app's messages use, so a message such as
/// `{total, number, ::currency/EUR}` needs no code of its own.
///
/// ```
/// use leptoskit_l10n::NumberPattern;
///
/// static DE_EUR: NumberPattern = NumberPattern {
/// 	zero: '0',
/// 	decimal: ",",
/// 	group: ".",
/// 	grouping: [3, 3, 1],
/// 	fraction: [2, 2],
/// 	scale: 0,
/// 	positive: ["", "\u{a0}€"],
/// 	negative: ["-", "\u{a0}€"],
/// };
///
/// assert_eq!(DE_EUR.format(1234567.5), "1.234.567,50\u{a0}€");
/// assert_eq!(DE_EUR.format(-3), "-3,00\u{a0}€");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumberPattern {
	/// The locale's digit zero. The other nine follow it in Unicode.
	pub zero: char,
	/// Between the whole part and the fraction.
	pub decimal: &'static str,
	/// Between groups of digits. Empty when the style does not group.
	pub group: &'static str,
	/// How many digits the last group has, how many each group before it
	/// has, and how many must stand before the first separator: Spanish
	/// writes `1234` and `12.345`.
	pub grouping: [u8; 3],
	/// The fewest and the most digits after the decimal separator.
	pub fraction: [u8; 2],
	/// How many places the number moves up before it is written: 2 for a
	/// percentage, which writes `0.25` as `25%`.
	pub scale: u8,
	/// What stands before and after a number that is not negative.
	pub positive: [&'static str; 2],
	/// What stands before and after a negative number, its sign included.
	pub negative: [&'static str; 2],
}

impl NumberPattern {
	/// Writes `number`, rounded to the digits the style shows. A half rounds
	/// away from zero, and a number that rounds to zero loses its sign.
	#[must_use]
	pub fn format(&self, number: impl PluralNumber + fmt::Display) -> String {
		self.format_written(&number.to_string())
	}

	fn format_written(&self, number: &str) -> String {
		match Decimal::parse(number) {
			Ok(mut decimal) => {
				decimal.raise(self.scale);
				decimal.round(self.fraction[1]);
				self.write(&decimal, self.fraction[0], ["", ""])
			}
			Err(unwritable) => self.enclose(unwritable.negative, unwritable.text),
		}
	}

	/// Writes a rounded number between `unit`, the words of a compact style,
	/// and the pattern's own prefix and suffix.
	fn write(&self, decimal: &Decimal, fewest: u8, unit: [&str; 2]) -> String {
		let [last, other, before] = self.grouping.map(usize::from);
		let whole = decimal.whole();
		let grouped = !self.group.is_empty() && last > 0 && whole.len() >= last + before.max(1);
		let mut text = String::from(unit[0]);

		for (index, digit) in whole.iter().enumerate() {
			let left = whole.len() - index;

			if grouped && index > 0 && left >= last && (left - last).is_multiple_of(other.max(1)) {
				text.push_str(self.group);
			}

			text.push(self.digit(*digit));
		}

		let fraction = decimal.fraction();
		let shown = fraction.len().max(usize::from(fewest));

		if shown > 0 {
			text.push_str(self.decimal);

			for index in 0..shown {
				text.push(self.digit(fraction.get(index).copied().unwrap_or(0)));
			}
		}

		text.push_str(unit[1]);
		self.enclose(decimal.negative && !decimal.is_zero(), &text)
	}

	fn enclose(&self, negative: bool, text: &str) -> String {
		let [before, after] = if negative {
			self.negative
		} else {
			self.positive
		};

		[before, text, after].concat()
	}

	fn digit(&self, digit: u8) -> char {
		digit_from(self.zero, digit)
	}
}

/// The digit `digit` in the numerals that start at `zero`.
pub(crate) fn digit_from(zero: char, digit: u8) -> char {
	char::from_u32(u32::from(zero) + u32::from(digit)).unwrap_or(zero)
}

/// How one locale shortens large numbers: `1.2K`, `3 millones`.
///
/// The number is rounded to a whole one, or to two digits when that leaves
/// only one: `1234` is `1.2K` and `12345` is `12K`.
///
/// ```
/// use leptoskit_l10n::CompactPattern;
/// use leptoskit_l10n::CompactStep;
/// use leptoskit_l10n::NumberPattern;
/// use leptoskit_l10n::PluralCategory;
///
/// static EN_COMPACT: CompactPattern = CompactPattern {
/// 	number: NumberPattern {
/// 		zero: '0',
/// 		decimal: ".",
/// 		group: ",",
/// 		grouping: [3, 3, 2],
/// 		fraction: [0, 0],
/// 		scale: 0,
/// 		positive: ["", ""],
/// 		negative: ["-", ""],
/// 	},
/// 	rounding: None,
/// 	steps: &[
/// 		CompactStep { digits: 4, shift: 3, forms: &[(PluralCategory::Other, ["", "K"])] },
/// 		CompactStep { digits: 7, shift: 6, forms: &[(PluralCategory::Other, ["", "M"])] },
/// 	],
/// 	plurals: None,
/// };
///
/// assert_eq!(EN_COMPACT.format(1234), "1.2K");
/// assert_eq!(EN_COMPACT.format(999_999), "1M");
/// ```
#[derive(Clone, Copy, Debug)]
pub struct CompactPattern {
	/// How the shortened number is written.
	pub number: NumberPattern,
	/// The fewest and the most digits after the decimal separator, for a
	/// message that asks for them.
	pub rounding: Option<[u8; 2]>,
	/// The words and letters, from the smallest numbers up.
	pub steps: &'static [CompactStep],
	/// The locale's plural rules, where its words change with the number.
	pub plurals: Option<&'static LazyLock<PluralRules>>,
}

/// The word or letter a [`CompactPattern`] writes from some size on.
#[derive(Clone, Copy, Debug)]
pub struct CompactStep {
	/// How many digits a number has where the step starts: 4 for thousands.
	pub digits: u8,
	/// How many digits the word stands for: 3 for `K`.
	pub shift: u8,
	/// What stands before and after the number, by the plural category of the
	/// shortened number. The last is [`PluralCategory::Other`]'s.
	pub forms: &'static [(PluralCategory, [&'static str; 2])],
}

impl CompactPattern {
	/// Writes `number` shortened.
	#[must_use]
	pub fn format(&self, number: impl PluralNumber + fmt::Display) -> String {
		self.format_written(&number.to_string())
	}

	fn format_written(&self, number: &str) -> String {
		let exact = match Decimal::parse(number) {
			Ok(decimal) => decimal,
			Err(unwritable) => {
				return self.number.enclose(unwritable.negative, unwritable.text);
			}
		};

		let step = self.step(exact.whole_digits());
		let mut decimal = self.shorten(&exact, step);
		// Rounding can carry into the next step: 999,999 is `1M`, not `1000K`.
		let shift = step.map_or(0, |step| usize::from(step.shift));
		let carried = self.step(decimal.whole_digits() + shift);
		let step = if carried.map(|step| step.digits) == step.map(|step| step.digits) {
			step
		} else {
			decimal = self.shorten(&exact, carried);
			carried
		};

		let unit = step.map_or(["", ""], |step| self.unit(step, &decimal));
		let fewest = self.rounding.map_or(0, |[fewest, _]| fewest);
		self.number.write(&decimal, fewest, unit)
	}

	fn step(&self, digits: usize) -> Option<&'static CompactStep> {
		self.steps
			.iter()
			.rev()
			.find(|step| usize::from(step.digits) <= digits)
	}

	fn shorten(&self, exact: &Decimal, step: Option<&CompactStep>) -> Decimal {
		let mut decimal = exact.clone();
		decimal.lower(step.map_or(0, |step| step.shift));

		match self.rounding {
			Some([_, most]) => decimal.round(most),
			None => decimal.round_compact(),
		}

		decimal
	}

	fn unit(&self, step: &CompactStep, decimal: &Decimal) -> [&'static str; 2] {
		let category = match (self.plurals, step.forms) {
			(Some(rules), [_, _, ..]) => rules.category(decimal.to_f64()),
			_ => PluralCategory::Other,
		};

		step.forms
			.iter()
			.find(|(form, _)| *form == category)
			.or_else(|| step.forms.last())
			.map_or(["", ""], |(_, unit)| *unit)
	}
}

/// A number as decimal digits, which round the way people round: `1.005` to
/// two digits is `1.01`, though the nearest float is a little below it.
#[derive(Clone, Debug)]
struct Decimal {
	negative: bool,
	/// The digits, without zeros in front.
	digits: Vec<u8>,
	/// How many of them stand before the decimal separator. Below zero, that
	/// many zeros follow the separator first.
	point: isize,
}

/// A number no digits can write.
struct Unwritable {
	negative: bool,
	text: &'static str,
}

impl Decimal {
	/// Reads a number as Rust writes it: a float has the fewest digits that
	/// read back as the same one, and never an exponent.
	fn parse(written: &str) -> Result<Self, Unwritable> {
		let (negative, written) = match written.strip_prefix('-') {
			Some(rest) => (true, rest),
			None => (false, written),
		};

		if !written.starts_with(|first: char| first.is_ascii_digit()) {
			let text = if written == "NaN" { "NaN" } else { "∞" };

			return Err(Unwritable { negative, text });
		}

		let (whole, fraction) = written.split_once('.').unwrap_or((written, ""));
		let mut decimal = Self {
			negative,
			digits: whole
				.bytes()
				.chain(fraction.bytes())
				.map(|digit| digit - b'0')
				.collect(),
			point: whole.len().cast_signed(),
		};
		decimal.tidy();
		Ok(decimal)
	}

	/// Drops the zeros in front, and those after the last digit that counts.
	fn tidy(&mut self) {
		let leading = self.digits.iter().take_while(|digit| **digit == 0).count();
		self.digits.drain(..leading);
		self.point -= leading.cast_signed();

		while self.digits.last() == Some(&0) {
			self.digits.pop();
		}

		if self.digits.is_empty() {
			self.point = 0;
		}
	}

	fn is_zero(&self) -> bool {
		self.digits.is_empty()
	}

	/// Multiplies by ten, `places` times.
	fn raise(&mut self, places: u8) {
		if !self.is_zero() {
			self.point += isize::from(places);
		}
	}

	/// Divides by ten, `places` times.
	fn lower(&mut self, places: u8) {
		if !self.is_zero() {
			self.point -= isize::from(places);
		}
	}

	/// Rounds to `places` digits after the separator.
	fn round(&mut self, places: u8) {
		self.keep(self.point + isize::from(places));
	}

	/// Rounds to a whole number, or to two digits when that says more.
	fn round_compact(&mut self) {
		self.keep(self.point.max(2));
	}

	/// Rounds to the first `count` digits.
	fn keep(&mut self, count: isize) {
		let Ok(count) = usize::try_from(count) else {
			self.digits.clear();
			self.tidy();

			return;
		};

		let Some(next) = self.digits.get(count).copied() else {
			return;
		};
		self.digits.truncate(count);

		if next >= 5 {
			if let Some(last) = self.digits.iter().rposition(|digit| *digit != 9) {
				self.digits.truncate(last + 1);
				self.digits[last] += 1;
			} else {
				self.digits = vec![1];
				self.point += 1;
			}
		}

		self.tidy();
	}

	/// How many digits the whole part has: none for `0.5`.
	fn whole_digits(&self) -> usize {
		usize::try_from(self.point).unwrap_or(0)
	}

	/// The digits before the separator, at least one.
	fn whole(&self) -> Vec<u8> {
		match self.whole_digits() {
			0 => vec![0],
			count => (0..count)
				.map(|index| self.digits.get(index).copied().unwrap_or(0))
				.collect(),
		}
	}

	/// The digits after the separator.
	fn fraction(&self) -> Vec<u8> {
		let zeros = usize::try_from(-self.point).unwrap_or(0);
		let digits = self.digits.get(self.whole_digits()..).unwrap_or(&[]);
		std::iter::repeat_n(0, zeros)
			.chain(digits.iter().copied())
			.collect()
	}

	/// The number again, to ask for its plural category.
	fn to_f64(&self) -> f64 {
		let mut text = String::new();

		for digit in self.whole() {
			text.push(digit_from('0', digit));
		}

		text.push('.');

		for digit in self.fraction() {
			text.push(digit_from('0', digit));
		}

		text.push('0');
		text.parse().unwrap_or(f64::NAN)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const ENGLISH: NumberPattern = NumberPattern {
		zero: '0',
		decimal: ".",
		group: ",",
		grouping: [3, 3, 1],
		fraction: [0, 3],
		scale: 0,
		positive: ["", ""],
		negative: ["-", ""],
	};

	fn rounded(number: f64, places: u8) -> String {
		NumberPattern {
			fraction: [0, places],
			..ENGLISH
		}
		.format(number)
	}

	#[test]
	fn whole_numbers_of_every_type_are_grouped() {
		assert_eq!(ENGLISH.format(0), "0");
		assert_eq!(ENGLISH.format(999_u16), "999");
		assert_eq!(ENGLISH.format(1000_u32), "1,000");
		assert_eq!(ENGLISH.format(-1_234_567), "-1,234,567");
		assert_eq!(ENGLISH.format(i64::MIN), "-9,223,372,036,854,775,808");
		assert_eq!(ENGLISH.format(u64::MAX), "18,446,744,073,709,551,615");
		assert_eq!(ENGLISH.format(1e21), "1,000,000,000,000,000,000,000");
	}

	#[test]
	fn fractions_round_half_away_from_zero_on_the_digits_as_written() {
		assert_eq!(rounded(1.005, 2), "1.01");
		assert_eq!(rounded(-1.005, 2), "-1.01");
		assert_eq!(rounded(2.5, 0), "3");
		assert_eq!(rounded(999.995, 2), "1,000");
		assert_eq!(rounded(0.05, 1), "0.1");
		assert_eq!(rounded(0.04, 1), "0");
		assert_eq!(rounded(0.000_123, 6), "0.000123");
		assert_eq!(rounded(f64::MIN_POSITIVE, 3), "0");

		assert_eq!(ENGLISH.format(0.1_f32), "0.1");
		assert_eq!(ENGLISH.format(1234.5678), "1,234.568");
	}

	#[test]
	fn a_number_that_rounds_to_zero_loses_its_sign() {
		assert_eq!(rounded(-0.0, 0), "0");
		assert_eq!(rounded(-0.4, 0), "0");
		assert_eq!(rounded(-0.5, 0), "-1");
	}

	#[test]
	fn numbers_without_digits_keep_their_sign() {
		assert_eq!(ENGLISH.format(f64::NAN), "NaN");
		assert_eq!(ENGLISH.format(f64::INFINITY), "∞");
		assert_eq!(ENGLISH.format(f64::NEG_INFINITY), "-∞");
	}

	#[test]
	fn fewest_digits_groups_and_numerals_follow_the_pattern() {
		let taka = NumberPattern {
			zero: '\u{9e6}',
			grouping: [3, 2, 1],
			fraction: [2, 2],
			positive: ["", "৳"],
			..ENGLISH
		};
		assert_eq!(taka.format(1_234_567), "১২,৩৪,৫৬৭.০০৳");

		let polish = NumberPattern {
			decimal: ",",
			group: "\u{a0}",
			grouping: [3, 3, 2],
			..ENGLISH
		};
		assert_eq!(polish.format(1234.5), "1234,5");
		assert_eq!(polish.format(12345), "12\u{a0}345");

		let ungrouped = NumberPattern {
			group: "",
			..ENGLISH
		};
		assert_eq!(ungrouped.format(1_234_567), "1234567");
	}

	#[test]
	fn a_percentage_moves_the_number_up_first() {
		let percent = NumberPattern {
			fraction: [0, 1],
			scale: 2,
			positive: ["", "%"],
			negative: ["-", "%"],
			..ENGLISH
		};
		assert_eq!(percent.format(0.256), "25.6%");
		assert_eq!(percent.format(-0.5), "-50%");
		assert_eq!(percent.format(1), "100%");
		assert_eq!(percent.format(0.0), "0%");
	}

	static ENGLISH_RULES: LazyLock<PluralRules> =
		LazyLock::new(|| PluralRules::for_locale(&crate::Locale::new("en").unwrap()));

	const COMPACT: CompactPattern = CompactPattern {
		number: NumberPattern {
			grouping: [3, 3, 2],
			..ENGLISH
		},
		rounding: None,
		steps: &[
			CompactStep {
				digits: 4,
				shift: 3,
				forms: &[
					(PluralCategory::One, ["", " grand"]),
					(PluralCategory::Other, ["", " grands"]),
				],
			},
			CompactStep {
				digits: 7,
				shift: 6,
				forms: &[(PluralCategory::Other, ["", "M"])],
			},
		],
		plurals: Some(&ENGLISH_RULES),
	};

	#[test]
	fn compact_numbers_keep_two_digits_at_most_after_shortening() {
		assert_eq!(COMPACT.format(0), "0");
		assert_eq!(COMPACT.format(999), "999");
		assert_eq!(COMPACT.format(1000), "1 grand");
		assert_eq!(COMPACT.format(1049), "1 grand");
		assert_eq!(COMPACT.format(1234), "1.2 grands");
		assert_eq!(COMPACT.format(12_345), "12 grands");
		assert_eq!(COMPACT.format(-1500), "-1.5 grands");
		assert_eq!(COMPACT.format(0.0123), "0.012");

		assert_eq!(COMPACT.format(f64::INFINITY), "∞");
	}

	#[test]
	fn compact_numbers_carry_into_the_next_step() {
		assert_eq!(COMPACT.format(999.5), "1 grand");
		assert_eq!(COMPACT.format(999_499), "999 grands");
		assert_eq!(COMPACT.format(999_500), "1M");
		assert_eq!(COMPACT.format(1_234_000_000_i64), "1234M");
		assert_eq!(COMPACT.format(12_340_000_000_i64), "12,340M");
	}

	#[test]
	fn a_compact_style_can_ask_for_its_digits() {
		let exact = CompactPattern {
			rounding: Some([1, 2]),
			..COMPACT
		};
		assert_eq!(exact.format(1234), "1.23 grands");
		assert_eq!(exact.format(2000), "2.0 grands");
		assert_eq!(exact.format(999_999), "1.0M");
	}
}
