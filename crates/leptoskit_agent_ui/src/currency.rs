//! How an application writes amounts of money.

use crate::expr::grouped;

/// The currency an application's documents show amounts in.
///
/// Without one, documents write dollars and choose their own symbol with the
/// `symbol` prop. An application that knows the user's currency sets it with
/// [`AgentUi::currency`](crate::AgentUi::currency): every `format="money"`
/// and `money()` then writes that currency, whatever symbol the document
/// names, so a document can never label pounds as dollars.
///
/// Amounts are in the currency's main unit, pounds rather than pence, and
/// round to its decimals when they show.
///
/// ```
/// use leptoskit_agent_ui::AgentUi;
/// use leptoskit_agent_ui::Currency;
///
/// let ui = AgentUi::new().currency(Currency::new("£").code("GBP"));
/// # let _ = ui;
/// assert_eq!(Currency::new("¥").decimals(0).format(-1200.0), "-¥1,200");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Currency {
	symbol: String,
	code: String,
	decimals: u8,
}

impl Currency {
	/// A currency written with `symbol` before the amount, and two decimals.
	pub fn new(symbol: impl Into<String>) -> Self {
		Self {
			symbol: symbol.into(),
			code: String::new(),
			decimals: 2,
		}
	}

	/// The ISO 4217 code, such as `GBP`, which the language reference names.
	#[must_use]
	pub fn code(mut self, code: impl Into<String>) -> Self {
		self.code = code.into();
		self
	}

	/// How many decimals an amount has: 2 for most currencies, 0 for yen. At
	/// most 6.
	#[must_use]
	pub fn decimals(mut self, decimals: u8) -> Self {
		self.decimals = decimals.min(6);
		self
	}

	/// The symbol amounts start with.
	pub fn symbol(&self) -> &str {
		&self.symbol
	}

	/// An amount as someone would type it: all its decimals and no symbol.
	pub(crate) fn typed(&self, amount: f64) -> String {
		format!("{amount:.*}", usize::from(self.decimals))
	}

	/// An amount as documents show it, without decimals when it is whole.
	pub fn format(&self, amount: f64) -> String {
		if !amount.is_finite() {
			return "—".to_owned();
		}

		let scale = 10_f64.powi(i32::from(self.decimals));
		let units = (amount * scale).round();
		let places = if units % scale == 0.0 {
			0
		} else {
			usize::from(self.decimals)
		};
		let text = grouped(units.abs() / scale, places);
		let sign = if units < 0.0 { "-" } else { "" };
		format!("{sign}{}{text}", self.symbol)
	}

	/// What the language reference says about amounts.
	#[cfg(feature = "reference")]
	pub(crate) fn describe(&self) -> String {
		if self.code.is_empty() {
			format!("`{}`", self.symbol)
		} else {
			format!("{} (`{}`)", self.code, self.symbol)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn writes_amounts_in_the_currencys_own_decimals() {
		let pounds = Currency::new("£");
		assert_eq!(pounds.format(1800.0), "£1,800");
		assert_eq!(pounds.format(1800.5), "£1,800.50");
		assert_eq!(pounds.format(-0.001), "£0");
		assert_eq!(pounds.format(-42.35), "-£42.35");
		assert_eq!(pounds.format(f64::NAN), "—");

		assert_eq!(Currency::new("¥").decimals(0).format(1200.4), "¥1,200");
		assert_eq!(Currency::new("KD").decimals(3).format(1.5), "KD1.500");
	}

	#[test]
	fn amounts_made_of_whole_minor_units_show_exactly() {
		// Every amount an application holds as whole minor units survives the
		// trip through a document's number and back to text.
		let pounds = Currency::new("£");
		for minor in [1_i64, 7, 29, 57, 101, 999, 123_456_789, 90_071_992_547_409] {
			let shown = pounds.format(minor as f64 / 100.0).replace([',', '£'], "");
			let (whole, pence) = shown.split_once('.').unwrap_or((&shown, "00"));
			assert_eq!(
				whole.parse::<i64>().unwrap() * 100 + pence.parse::<i64>().unwrap(),
				minor
			);
		}
	}
}
