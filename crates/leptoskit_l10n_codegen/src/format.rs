//! The formats a message can ask for: ICU's, written in the message
//! (`{total, number, ::currency/EUR}`), and Flutter's, written in the
//! template's `@key` entry (`"format": "simpleCurrency"`).

use std::fmt;

use serde_json::Map;
use serde_json::Value;

/// How a placeholder is written.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Format {
	Number(NumberFormat),
	Date(DateFormat),
}

/// How a number is written.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct NumberFormat {
	pub style: NumberStyle,
	pub notation: Notation,
	/// The fewest and the most digits after the separator, where the message
	/// says. The locale or the currency decides otherwise.
	pub fraction: Option<[u8; 2]>,
	/// How many places the number moves up first: 2 for a fraction shown as a
	/// percentage.
	pub scale: u8,
	pub grouped: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NumberStyle {
	Decimal,
	Percent,
	Currency { code: String, shown: Symbol },
}

/// How a currency is named.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Symbol {
	/// The symbol that tells it from others: `US$` in Canada.
	Short,
	/// The shortest symbol: `$` everywhere.
	Narrow,
	/// The code: `USD`.
	Code,
	/// The text the template gives.
	Text(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Notation {
	Plain,
	/// `1.2K`
	CompactShort,
	/// `1.2 thousand`
	CompactLong,
}

/// How a date is written.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DateFormat {
	/// The locale's own date, at one of four lengths.
	Date(&'static str),
	/// The locale's own time, at one of two lengths.
	Time(&'static str),
	/// The fields to show, which the locale puts in order: `yMMMd`. More than
	/// one is a date and a time, side by side.
	Fields(Vec<String>),
	/// A pattern every locale follows as written: `yyyy-MM-dd`.
	Pattern(String),
}

impl NumberFormat {
	pub(crate) fn decimal() -> Self {
		Self {
			style: NumberStyle::Decimal,
			notation: Notation::Plain,
			fraction: None,
			scale: 0,
			grouped: true,
		}
	}

	/// Whether the style is about parts of a whole, so that a placeholder
	/// that does not say its type is a `num`.
	pub(crate) fn shows_fractions(&self) -> bool {
		self.style != NumberStyle::Decimal || self.fraction.is_some_and(|[_, most]| most > 0)
	}

	/// `{n, number, <style>}`, without the `::`.
	fn parse(style: &str) -> Result<Self, String> {
		let mut format = Self::decimal();

		match style {
			"" => return Ok(format),
			"integer" => {
				format.fraction = Some([0, 0]);
				return Ok(format);
			}
			"percent" => {
				format.style = NumberStyle::Percent;
				format.scale = 2;
				return Ok(format);
			}
			"currency" => {
				return Err("`currency` needs to know which one: write `::currency/USD`".to_owned());
			}
			_ => {}
		}

		let Some(skeleton) = style.strip_prefix("::") else {
			return Err(format!(
				"`{style}` is not a number style: use `integer`, `percent`, or a skeleton such as \
				 `::currency/USD` or `::.00`"
			));
		};
		let mut shown = None;

		for token in skeleton.split_whitespace() {
			match token {
				"percent" | "%" => format.style = NumberStyle::Percent,
				"%x100" => {
					format.style = NumberStyle::Percent;
					format.scale = 2;
				}
				"scale/100" => format.scale = 2,
				"compact-short" | "K" => format.notation = Notation::CompactShort,
				"compact-long" | "KK" => format.notation = Notation::CompactLong,
				"precision-integer" | "." => format.fraction = Some([0, 0]),
				"group-off" | ",_" => format.grouped = false,
				"unit-width-short" => shown = Some(Symbol::Short),
				"unit-width-narrow" => shown = Some(Symbol::Narrow),
				"unit-width-iso-code" => shown = Some(Symbol::Code),

				_ if token.starts_with('.') => format.fraction = Some(precision(token)?),
				_ => {
					let Some(code) = token.strip_prefix("currency/") else {
						return Err(format!(
							"`{token}` is not supported in a number skeleton: use `currency/USD`, \
							 `percent`, `scale/100`, `compact-short`, `compact-long`, `group-off`, \
							 `unit-width-narrow`, `unit-width-iso-code`, or digits such as `.00`"
						));
					};
					format.style = NumberStyle::Currency {
						code: code.to_owned(),
						shown: Symbol::Short,
					};
				}
			}
		}

		if let Some(symbol) = shown {
			let NumberStyle::Currency { shown, .. } = &mut format.style else {
				return Err(format!(
					"`{style}` says how to name a unit but names none: add `currency/USD`"
				));
			};
			*shown = symbol;
		}

		format.check()
	}

	/// Flutter's `"format"` for a number, with its `"optionalParameters"`.
	fn from_arb(name: &str, parameters: &Map<String, Value>) -> Result<Self, String> {
		let mut format = Self::decimal();
		let mut allowed: &[&str] = &[];
		let digits = parameter(parameters, "decimalDigits", |value| {
			value.as_u64().and_then(|digits| u8::try_from(digits).ok())
		})?;
		let text =
			|key: &str| parameter(parameters, key, |value| value.as_str().map(str::to_owned));
		let exactly = digits.map(|digits| [digits, digits]);
		let currency = |short: Symbol| -> Result<NumberStyle, String> {
			let code = text("name")?;

			let shown = match (text("symbol")?, &code) {
				(Some(symbol), _) => Symbol::Text(symbol),
				(None, Some(_)) => short,
				(None, None) => {
					return Err(format!(
						"`{name}` needs to know which currency: add `\"optionalParameters\": {{ \
						 \"name\": \"USD\" }}`"
					));
				}
			};

			Ok(NumberStyle::Currency {
				// Without a code there is still a symbol, and two digits.
				code: code.unwrap_or_default(),
				shown,
			})
		};

		match name {
			"decimalPattern" => {}
			"decimalPatternDigits" => {
				allowed = &["decimalDigits"];
				format.fraction = exactly;
			}
			"percentPattern" => {
				format.style = NumberStyle::Percent;
				format.scale = 2;
			}
			"decimalPercentPattern" => {
				allowed = &["decimalDigits"];
				format.style = NumberStyle::Percent;
				format.scale = 2;
				format.fraction = exactly;
			}
			"currency" | "simpleCurrency" => {
				allowed = &["name", "symbol", "decimalDigits"];
				format.style = currency(if name == "currency" {
					Symbol::Code
				} else {
					Symbol::Narrow
				})?;

				format.fraction = exactly;
			}
			"compact" => format.notation = Notation::CompactShort,
			"compactLong" => format.notation = Notation::CompactLong,
			"compactCurrency" | "compactSimpleCurrency" => {
				allowed = &["name", "symbol", "decimalDigits"];
				format.notation = Notation::CompactShort;
				format.style = currency(if name == "compactCurrency" {
					Symbol::Code
				} else {
					Symbol::Narrow
				})?;

				format.fraction = exactly;
			}
			_ => {
				return Err(format!(
					"`{name}` is not a number format: use decimalPattern, decimalPatternDigits, \
					 percentPattern, decimalPercentPattern, currency, simpleCurrency, compact, \
					 compactLong, compactCurrency, or compactSimpleCurrency"
				));
			}
		}

		if let Some(unused) = parameters
			.keys()
			.find(|key| !allowed.contains(&key.as_str()))
		{
			return Err(format!("`{name}` does not take the parameter `{unused}`"));
		}

		format.check()
	}

	/// The format, when its parts make sense together.
	fn check(self) -> Result<Self, String> {
		if let NumberStyle::Currency { code, shown } = &self.style
			&& !matches!(shown, Symbol::Text(_) if code.is_empty())
			&& !crate::cldr::has_currency(code)
		{
			return Err(format!(
				"`{code}` is not a currency: use an ISO 4217 code, such as `USD` or `EUR`"
			));
		}

		if self.style == NumberStyle::Percent && self.notation != Notation::Plain {
			return Err("a percentage cannot be compact too".to_owned());
		}

		Ok(self)
	}
}

/// `.00`, `.##`, or `.0#`: the fewest and the most digits.
fn precision(token: &str) -> Result<[u8; 2], String> {
	let digits = token.trim_start_matches('.');
	let fewest = digits.len() - digits.trim_start_matches('0').len();
	let rest = &digits[fewest..];

	if token.len() - digits.len() != 1
		|| !rest.chars().all(|digit| digit == '#')
		|| digits.len() > 20
	{
		return Err(format!(
			"`{token}` is not a number of digits: write `0` for a digit that always shows, then \
			 `#` for one that may, such as `.00` or `.0#`"
		));
	}

	Ok([fewest as u8, digits.len() as u8])
}

/// One of Flutter's `"optionalParameters"`.
fn parameter<T>(
	parameters: &Map<String, Value>,
	key: &str,
	read: impl Fn(&Value) -> Option<T>,
) -> Result<Option<T>, String> {
	parameters
		.get(key)
		.map(|value| read(value).ok_or_else(|| format!("`{key}` cannot be `{value}`")))
		.transpose()
}

impl DateFormat {
	/// `{when, date, <style>}`, or `time` instead of `date`.
	fn parse(kind: &str, style: &str) -> Result<Self, String> {
		if let Some(fields) = style.strip_prefix("::") {
			return Self::fields(vec![fields.trim().to_owned()]);
		}

		let known = |styles: &[&'static str]| {
			// Without a style, ICU writes the medium one.
			let style = if style.is_empty() { "medium" } else { style };
			styles.iter().copied().find(|known| *known == style)
		};

		if kind == "date" {
			return known(&["short", "medium", "long", "full"])
				.map(Self::Date)
				.ok_or_else(|| {
					format!(
						"`{style}` is not a date style: use `short`, `medium`, `long`, `full`, or \
						 the fields to show, such as `::yMMMd`"
					)
				});
		}

		known(&["short", "medium"]).map(Self::Time).ok_or_else(|| {
			if matches!(style, "long" | "full") {
				format!(
					"a `{style}` time names a time zone, which a `DateTime` does not hold: use \
					 `short` or `medium`"
				)
			} else {
				format!(
					"`{style}` is not a time style: use `short`, `medium`, or the fields to show, \
					 such as `::jm`"
				)
			}
		})
	}

	/// Flutter's `"format"` for a date.
	fn from_arb(format: &str, custom: bool) -> Result<Self, String> {
		if custom {
			crate::cldr::check_date_pattern(format)?;

			return Ok(Self::Pattern(format.to_owned()));
		}

		Self::fields(
			format
				.split('+')
				.map(|fields| fields.trim().to_owned())
				.collect(),
		)
	}

	fn fields(fields: Vec<String>) -> Result<Self, String> {
		for one in &fields {
			crate::cldr::check_date_fields(one)?;
		}

		Ok(Self::Fields(fields))
	}
}

impl Format {
	/// The format of `{name, <kind>, <style>}`. `None` when no format has
	/// that kind.
	pub(crate) fn parse(kind: &str, style: &str) -> Option<Result<Self, String>> {
		match kind {
			"number" => Some(NumberFormat::parse(style).map(Self::Number)),
			"date" | "time" => Some(DateFormat::parse(kind, style).map(Self::Date)),
			_ => None,
		}
	}

	/// The format an `@key` entry gives a placeholder, for a number or for a
	/// date. `None` when it gives none.
	pub(crate) fn from_arb(
		spec: &Map<String, Value>,
		is_date: bool,
	) -> Result<Option<Self>, String> {
		let Some(name) = spec.get("format") else {
			return Ok(None);
		};
		let name = name.as_str().ok_or("its `format` must be a string")?;

		if is_date {
			let custom = match spec.get("isCustomDateFormat") {
				None => false,
				Some(Value::Bool(custom)) => *custom,
				// Flutter writes it as a string.
				Some(Value::String(custom)) if custom == "true" => true,

				Some(Value::String(custom)) if custom == "false" => false,
				Some(_) => return Err("its `isCustomDateFormat` must be true or false".to_owned()),
			};

			return DateFormat::from_arb(name, custom).map(|format| Some(Self::Date(format)));
		}

		let none = Map::new();

		let parameters = match spec.get("optionalParameters") {
			None => &none,
			Some(Value::Object(parameters)) => parameters,
			Some(_) => return Err("its `optionalParameters` must be an object".to_owned()),
		};

		NumberFormat::from_arb(name, parameters).map(|format| Some(Self::Number(format)))
	}

	/// The words that name the format in the generated module, in capitals.
	pub(crate) fn name(&self) -> String {
		let mut words = Vec::new();

		match self {
			Self::Number(format) => {
				match format.notation {
					Notation::Plain => {}
					Notation::CompactShort => words.push("COMPACT".to_owned()),
					Notation::CompactLong => words.push("COMPACT_LONG".to_owned()),
				}
				match &format.style {
					NumberStyle::Decimal if words.is_empty() => words.push("NUMBER".to_owned()),
					NumberStyle::Decimal => {}
					NumberStyle::Percent => words.push("PERCENT".to_owned()),

					NumberStyle::Currency { code, .. } if code.is_empty() => {
						words.push("CURRENCY".to_owned());
					}

					NumberStyle::Currency { code, .. } => words.push(code.to_ascii_uppercase()),
				}
			}
			Self::Date(DateFormat::Date(style)) => {
				words.push("DATE".to_owned());
				words.push(style.to_ascii_uppercase());
			}
			Self::Date(DateFormat::Time(style)) => {
				words.push("TIME".to_owned());
				words.push(style.to_ascii_uppercase());
			}
			Self::Date(DateFormat::Fields(fields)) => {
				words.push("DATE".to_owned());
				words.extend(fields.iter().map(|fields| fields.to_ascii_uppercase()));
			}
			Self::Date(DateFormat::Pattern(_)) => words.push("DATE_PATTERN".to_owned()),
		}

		words.join("_")
	}
}

/// The format as a message writes it, after the placeholder's name.
impl fmt::Display for Format {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Number(format) => write!(formatter, "{format}"),
			Self::Date(DateFormat::Date(style)) => write!(formatter, "date, {style}"),
			Self::Date(DateFormat::Time(style)) => write!(formatter, "time, {style}"),
			Self::Date(DateFormat::Fields(fields)) => {
				write!(formatter, "date, ::{}", fields.join("+"))
			}
			Self::Date(DateFormat::Pattern(pattern)) => write!(formatter, "date, {pattern}"),
		}
	}
}

impl fmt::Display for NumberFormat {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		if *self == Self::decimal() {
			return formatter.write_str("number");
		}

		let mut tokens = Vec::new();

		match self.notation {
			Notation::Plain => {}
			Notation::CompactShort => tokens.push("compact-short".to_owned()),
			Notation::CompactLong => tokens.push("compact-long".to_owned()),
		}

		match &self.style {
			NumberStyle::Decimal => {}
			NumberStyle::Percent => tokens.push("percent".to_owned()),
			NumberStyle::Currency { code, shown } => {
				tokens.push(format!("currency/{code}"));
				match shown {
					Symbol::Short => {}
					Symbol::Narrow => tokens.push("unit-width-narrow".to_owned()),
					Symbol::Code => tokens.push("unit-width-iso-code".to_owned()),
					Symbol::Text(symbol) => tokens.push(format!("as `{symbol}`")),
				}
			}
		}

		if self.scale > 0 {
			tokens.push("scale/100".to_owned());
		}

		if !self.grouped {
			tokens.push("group-off".to_owned());
		}

		if let Some([fewest, most]) = self.fraction {
			tokens.push(format!(
				".{}{}",
				"0".repeat(usize::from(fewest)),
				"#".repeat(usize::from(most.saturating_sub(fewest)))
			));
		}

		write!(formatter, "number, ::{}", tokens.join(" "))
	}
}
