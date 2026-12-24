//! One locale's way of writing numbers in one style.

use proc_macro2::Literal;
use proc_macro2::TokenStream;
use quote::format_ident;
use quote::quote;
use serde_json::Value;

use super::Locale;
use super::Piece;
use super::pieces;
use super::shared;
use crate::format::Notation;
use crate::format::NumberFormat;
use crate::format::NumberStyle;
use crate::format::Symbol;

/// What a runtime `NumberPattern` holds.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pattern {
	zero: char,
	decimal: String,
	group: String,
	grouping: [u8; 3],
	fraction: [u8; 2],
	scale: u8,
	positive: [String; 2],
	negative: [String; 2],
}

/// What a runtime `CompactStep` holds.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
	digits: u8,
	shift: u8,
	/// By the name of the `PluralCategory` variant, `Other` last.
	forms: Vec<(&'static str, [String; 2])>,
}

/// The plural categories, as CLDR and as the runtime write them.
const CATEGORIES: [(&str, &str); 6] = [
	("zero", "Zero"),
	("one", "One"),
	("two", "Two"),
	("few", "Few"),
	("many", "Many"),
	("other", "Other"),
];

/// A format as the generated module holds it.
pub(crate) struct Written {
	/// The runtime type, `NumberPattern` or `CompactPattern`.
	pub ty: syn::Ident,
	/// Its value.
	pub value: TokenStream,
	/// Whether the value asks the locale's plural rules.
	pub asks_rules: bool,
}

impl Locale {
	/// `format` as an expression of the runtime crate. `plural_rules` is the
	/// static with the locale's plural rules.
	pub(crate) fn number(
		&self,
		format: &NumberFormat,
		runtime: &TokenStream,
		plural_rules: &syn::Ident,
	) -> Written {
		let mut pattern = self.pattern(format);

		if format.notation == Notation::Plain {
			return Written {
				ty: format_ident!("NumberPattern"),
				value: pattern.tokens(runtime),
				asks_rules: false,
			};
		}

		// A shortened number is grouped only from five digits on.
		pattern.grouping[2] = pattern.grouping[2].max(2);
		let steps = self.steps(format.notation);
		let asks_rules = steps.iter().any(|step| step.forms.len() > 1);
		let plurals = if asks_rules {
			quote!(Some(&#plural_rules))
		} else {
			quote!(None)
		};
		let rounding = if let Some([fewest, most]) = format.fraction {
			let (fewest, most) = (number(fewest), number(most));
			quote!(Some([#fewest, #most]))
		} else {
			quote!(None)
		};

		let number = pattern.tokens(runtime);
		let steps = steps.iter().map(|step| step.tokens(runtime));

		Written {
			ty: format_ident!("CompactPattern"),
			value: quote! {
				#runtime::CompactPattern {
					number: #number,
					rounding: #rounding,
					steps: &[#(#steps),*],
					plurals: #plurals,
				}
			},
			asks_rules,
		}
	}

	fn pattern(&self, format: &NumberFormat) -> Pattern {
		let key = match format.style {
			NumberStyle::Decimal => "decimalPattern",
			NumberStyle::Percent => "percentPattern",
			NumberStyle::Currency { .. } => "currencyPattern",
		};

		let written = self.text(key);
		let (positive, negative) = split_signs(written);
		let layout = Layout::parse(positive);
		let own = matches!(format.style, NumberStyle::Currency { .. });
		let separator = |plain: &str, currency: &str| {
			own.then(|| self.get_text(currency))
				.flatten()
				.unwrap_or_else(|| self.text(plain))
				.to_owned()
		};
		let mut grouping = layout.grouping;
		grouping[2] = self.values["minimumGrouping"]
			.as_u64()
			.and_then(|digits| u8::try_from(digits).ok())
			.unwrap_or(1);

		let symbol = match &format.style {
			NumberStyle::Currency { code, shown } => self.symbol(code, shown),
			NumberStyle::Decimal | NumberStyle::Percent => String::new(),
		};

		let around = |written: &str, sign: &str| {
			let (before, after) = split_number(written);
			[
				format!("{sign}{}", self.affix(before, &symbol, Side::Before)),
				self.affix(after, &symbol, Side::After),
			]
		};

		Pattern {
			zero: self.zero(),
			decimal: separator("decimal", "currencyDecimal"),

			group: if format.grouped && grouping[0] > 0 {
				separator("group", "currencyGroup")
			} else {
				String::new()
			},

			grouping,
			fraction: format.fraction.unwrap_or_else(|| match &format.style {
				NumberStyle::Currency { code, .. } => {
					let digits = currency_digits(code);
					[digits, digits]
				}
				_ => layout.fraction,
			}),

			scale: format.scale,
			positive: around(positive, ""),

			negative: match negative {
				// The pattern says where its sign goes.
				Some(negative) => around(negative, ""),
				None => around(positive, self.text("minus")),
			},
		}
	}

	/// The text before or after the number, with its signs filled in.
	fn affix(&self, written: &str, symbol: &str, side: Side) -> String {
		let pieces = pieces(written, |character| matches!(character, '¤' | '%' | '-'));
		let mut affix = String::new();

		for (index, piece) in pieces.iter().enumerate() {
			match piece {
				Piece::Text(text) => affix.push_str(text),
				Piece::Run('%', _) => affix.push_str(self.text("percent")),
				Piece::Run('-', _) => affix.push_str(self.text("minus")),
				Piece::Run(..) => {
					// CLDR's spacing rule: a letter never touches the number,
					// so `$5` but `CHF 5`.
					let touches = match side {
						Side::Before => index + 1 == pieces.len(),
						Side::After => index == 0,
					};
					let edge = match side {
						Side::Before => symbol.chars().next_back(),
						Side::After => symbol.chars().next(),
					};

					let space = touches && edge.is_some_and(|edge| !is_currency_sign(edge));

					if space && side == Side::After {
						affix.push('\u{a0}');
					}

					affix.push_str(symbol);
					if space && side == Side::Before {
						affix.push('\u{a0}');
					}
				}
			}
		}

		affix
	}

	fn symbol(&self, code: &str, shown: &Symbol) -> String {
		let short = || self.get_text(&format!("${code}")).unwrap_or(code);

		match shown {
			Symbol::Text(symbol) => symbol.clone(),
			Symbol::Code => code.to_owned(),
			Symbol::Short => short().to_owned(),
			Symbol::Narrow => self
				.get_text(&format!("${code}-narrow"))
				.unwrap_or_else(short)
				.to_owned(),
		}
	}

	/// The words for thousands, millions, and so on, one step for each run of
	/// sizes that share a word.
	fn steps(&self, notation: Notation) -> Vec<Step> {
		let key = if notation == Notation::CompactLong {
			"compact-long"
		} else {
			"compact-short"
		};

		let patterns = self.values[key]
			.as_array()
			.expect("every locale has compact patterns");
		let mut steps: Vec<Step> = Vec::new();

		for (index, pattern) in patterns.iter().enumerate() {
			let digits = index as u8 + 4;
			let step = self.step(digits, pattern);

			let unchanged = match steps.last() {
				Some(last) => last.shift == step.shift && last.forms == step.forms,
				// Numbers no word shortens are written whole.
				None => step.shift == 0 && step.forms.iter().all(|(_, unit)| is_empty(unit)),
			};

			if !unchanged {
				steps.push(step);
			}
		}

		steps
	}

	fn step(&self, digits: u8, pattern: &Value) -> Step {
		let other = match pattern {
			Value::Object(forms) => &forms["other"],
			_ => pattern,
		}
		.as_str()
		.expect("a compact pattern is text");
		let zeros = pieces(other, |character| character == '0')
			.iter()
			.find_map(|piece| match piece {
				Piece::Run(_, count) => u8::try_from(*count).ok(),
				Piece::Text(_) => None,
			})
			.unwrap_or(1);
		let unit = |written: &str| {
			// Swahili writes a pattern of its own for negative numbers, only to
			// put the sign after the word.
			let (before, after) = split_number(split_signs(written).0);
			[
				self.affix(before, "", Side::Before),
				self.affix(after, "", Side::After),
			]
		};

		let other = unit(other);
		// `0` alone means the number is not shortened at this size.
		let shift = if is_empty(&other) { 0 } else { digits - zeros };
		let mut forms: Vec<(&'static str, [String; 2])> = Vec::new();

		if let Value::Object(written) = pattern {
			for (keyword, variant) in &CATEGORIES[..5] {
				if let Some(form) = written.get(*keyword).and_then(Value::as_str) {
					forms.push((variant, unit(form)));
				}
			}

			forms.retain(|(_, form)| *form != other);
		}

		forms.push(("Other", other));

		Step {
			digits,
			shift,
			forms,
		}
	}
}

/// Which side of the number a sign stands on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
	Before,
	After,
}

fn is_empty(unit: &[String; 2]) -> bool {
	unit.iter().all(String::is_empty)
}

/// How many digits follow the separator in amounts of a currency.
fn currency_digits(code: &str) -> u8 {
	shared("currencyDigits")
		.get(code)
		.and_then(Value::as_u64)
		.and_then(|digits| u8::try_from(digits).ok())
		.unwrap_or(2)
}

/// Whether a character is a currency's sign, which may touch the number.
fn is_currency_sign(character: char) -> bool {
	matches!(
		character,
		'$' | '\u{a2}'..='\u{a5}'
			| '\u{58f}'
			| '\u{60b}'
			| '\u{7fe}'
			| '\u{7ff}'
			| '\u{9f2}'
			| '\u{9f3}'
			| '\u{9fb}'
			| '\u{af1}'
			| '\u{bf9}'
			| '\u{e3f}'
			| '\u{17db}'
			| '\u{20a0}'..='\u{20cf}'
			| '\u{a838}'
			| '\u{fdfc}'
			| '\u{fe69}'
			| '\u{ff04}'
			| '\u{ffe0}'
			| '\u{ffe1}'
			| '\u{ffe5}'
			| '\u{ffe6}'
	)
}

/// The pattern for numbers, and the one for negative numbers where the
/// locale writes them apart.
fn split_signs(pattern: &str) -> (&str, Option<&str>) {
	match unquoted(pattern, |character| character == ';').next() {
		Some(index) => (&pattern[..index], Some(&pattern[index + 1..])),
		None => (pattern, None),
	}
}

/// What stands before and after the digits of a pattern.
fn split_number(pattern: &str) -> (&str, &str) {
	let mut digits = unquoted(pattern, is_number_sign);
	let Some(first) = digits.next() else {
		return (pattern, "");
	};
	let end = digits.fold(first + 1, |end, index| end + usize::from(index == end));
	(&pattern[..first], &pattern[end..])
}

fn is_number_sign(character: char) -> bool {
	matches!(character, '#' | '0' | ',' | '.')
}

/// Where the characters `wanted` names stand outside quotes.
fn unquoted(pattern: &str, wanted: impl Fn(char) -> bool) -> impl Iterator<Item = usize> {
	let mut quoted = false;
	pattern
		.char_indices()
		.filter(move |(_, character)| {
			quoted ^= *character == '\'';
			!quoted && wanted(*character)
		})
		.map(|(index, _)| index)
}

/// How a pattern such as `#,##0.00` lays its digits out.
struct Layout {
	grouping: [u8; 3],
	fraction: [u8; 2],
}

impl Layout {
	fn parse(pattern: &str) -> Self {
		let (before, after) = split_number(pattern);
		let digits = &pattern[before.len()..pattern.len() - after.len()];
		let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
		let mut groups = whole.rsplit(',').map(|group| group.len() as u8);
		let last = groups.next().unwrap_or(0);
		let mut outer = groups.collect::<Vec<_>>();
		// The outermost group is only as long as the pattern shows it.
		outer.pop();
		let last = if whole.contains(',') { last } else { 0 };

		Self {
			grouping: [last, outer.first().copied().unwrap_or(last), 1],
			fraction: [fraction.matches('0').count() as u8, fraction.len() as u8],
		}
	}
}

fn number(value: u8) -> Literal {
	Literal::u8_unsuffixed(value)
}

impl Pattern {
	fn tokens(&self, runtime: &TokenStream) -> TokenStream {
		let Self {
			zero,
			decimal,
			group,
			positive: [positive_before, positive_after],
			negative: [negative_before, negative_after],
			..
		} = self;
		let grouping = self.grouping.map(number);
		let fraction = self.fraction.map(number);
		let scale = number(self.scale);

		quote! {
			#runtime::NumberPattern {
				zero: #zero,
				decimal: #decimal,
				group: #group,
				grouping: [#(#grouping),*],
				fraction: [#(#fraction),*],
				scale: #scale,
				positive: [#positive_before, #positive_after],
				negative: [#negative_before, #negative_after],
			}
		}
	}
}

impl Step {
	fn tokens(&self, runtime: &TokenStream) -> TokenStream {
		let (digits, shift) = (number(self.digits), number(self.shift));
		let forms = self.forms.iter().map(|(category, [before, after])| {
			let category = format_ident!("{category}");
			quote!((#runtime::PluralCategory::#category, [#before, #after]))
		});

		quote! {
			#runtime::CompactStep {
				digits: #digits,
				shift: #shift,
				forms: &[#(#forms),*],
			}
		}
	}
}
