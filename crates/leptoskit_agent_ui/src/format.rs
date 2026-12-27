//! How a component writes its numbers.

use crate::currency::Currency;
use crate::expr::display;
use crate::expr::grouped;
use crate::registry::Context;
use crate::registry::Prop;
use crate::registry::Props;
use crate::value::Value;
use crate::value::format_number;

/// The way a component's `format` prop asks for numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Format {
	/// A plain number, with decimals only when it has some.
	Number,
	/// A fraction as a percentage.
	Percent,
	/// An amount: in the application's currency when it set one, otherwise
	/// with the document's own `symbol`.
	Money(Currency),
}

impl Format {
	/// The format `props` ask for.
	pub(crate) fn of(props: &Props, cx: &Context) -> Self {
		match props.text_or("format", "number").as_str() {
			"money" => Self::Money(currency(props, cx)),
			"percent" => Self::Percent,
			_ => Self::Number,
		}
	}

	pub(crate) fn shown(&self, number: f64) -> String {
		match self {
			Self::Money(currency) => currency.format(number),
			Self::Percent => format!("{}%", grouped(number * 100.0, 0)),
			Self::Number => {
				let places = if (number * 100.0).round() % 100.0 == 0.0 {
					0
				} else {
					2
				};

				grouped(number, places)
			}
		}
	}

	/// A value in a component, formatted when it is a number.
	pub(crate) fn value(&self, value: &Value) -> String {
		match value {
			Value::Number(number) => self.shown(*number),
			other => display(other),
		}
	}

	/// A short form for axis labels and the values on bars: `$255`, `1.2K`,
	/// `$3M`.
	pub(crate) fn compact(&self, value: f64) -> String {
		let magnitude = value.abs();
		let (scaled, suffix) = if magnitude >= 1e9 {
			(value / 1e9, "B")
		} else if magnitude >= 1e6 {
			(value / 1e6, "M")
		} else if magnitude >= 1e3 {
			(value / 1e3, "K")
		} else if magnitude >= 100.0 {
			return self.shown(value.round());
		} else {
			return self.shown(value);
		};

		let number = format_number((scaled * 10.0).round() / 10.0);

		match self {
			Self::Money(currency) => {
				let sign = if value < 0.0 { "-" } else { "" };
				let digits = number.trim_start_matches('-');
				format!("{sign}{}{digits}{suffix}", currency.symbol())
			}
			Self::Number | Self::Percent => format!("{number}{suffix}"),
		}
	}
}

/// The currency amounts show in: the application's, or the document's
/// `symbol`.
pub(crate) fn currency(props: &Props, cx: &Context) -> Currency {
	cx.currency()
		.cloned()
		.unwrap_or_else(|| Currency::new(props.text_or("symbol", "$")))
}

/// The `format` prop.
pub(crate) fn format_prop() -> Prop {
	Prop::text(
		"format",
		crate::doc_str!("How numbers show: `number`, `money`, or `percent` (of a fraction)."),
	)
	.default(crate::doc_str!("number"))
	.one_of(["number", "money", "percent"])
}

/// The `symbol` prop: the currency `format="money"` shows.
pub(crate) fn symbol_prop() -> Prop {
	Prop::text(
		"symbol",
		crate::doc_str!("The currency symbol `money` shows, such as `£` or `€`."),
	)
	.default(crate::doc_str!("$"))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn money(symbol: &str) -> Format {
		Format::Money(Currency::new(symbol))
	}

	#[test]
	fn compacts_axis_values() {
		assert_eq!(Format::Number.compact(950.0), "950");
		assert_eq!(Format::Number.compact(1200.0), "1.2K");
		assert_eq!(money("£").compact(255.2), "£255");
		assert_eq!(money("£").compact(-145.6), "-£146");
		assert_eq!(money("£").compact(14.6), "£14.60");
		assert_eq!(money("$").compact(2_500_000.0), "$2.5M");
		assert_eq!(money("$").compact(-1500.0), "-$1.5K");
		assert_eq!(money("£").compact(2_500_000.0), "£2.5M");

		assert_eq!(money("€").compact(-1500.0), "-€1.5K");
		assert_eq!(Format::Percent.compact(0.25), "25%");
	}
}
