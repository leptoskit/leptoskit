//! Ordered inline CSS style map and email-specific CSS helpers.

use std::fmt::Write as _;

/// An ordered collection of CSS property declarations (`property: value`).
///
/// Later insertions for the same property overwrite earlier ones in place,
/// preserving predictable declaration order for email clients and snapshot
/// tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StyleMap {
	entries: Vec<(String, String)>,
}

impl StyleMap {
	/// An empty style map.
	#[must_use]
	pub const fn new() -> Self {
		Self {
			entries: Vec::new(),
		}
	}

	/// Sets `property` to `value`, replacing any previous declaration for
	/// `property`.
	pub fn set(&mut self, property: impl Into<String>, value: impl Into<String>) {
		let property = property.into();
		let value = value.into();

		if let Some(existing) = self.entries.iter_mut().find(|(key, _)| key == &property) {
			existing.1 = value;
		} else {
			self.entries.push((property, value));
		}
	}

	/// Sets `property` only if it is not already present.
	pub fn set_default(&mut self, property: impl Into<String>, value: impl Into<String>) {
		let property = property.into();

		if !self.contains(&property) {
			self.entries.push((property, value.into()));
		}
	}

	/// Returns the value of `property`, if set.
	#[must_use]
	pub fn get(&self, property: &str) -> Option<&str> {
		self.entries
			.iter()
			.find(|(key, _)| key == property)
			.map(|(_, value)| value.as_str())
	}

	/// Returns `true` if `property` is present.
	#[must_use]
	pub fn contains(&self, property: &str) -> bool {
		self.entries.iter().any(|(key, _)| key == property)
	}

	/// Removes `property` and returns its value if it was present.
	pub fn remove(&mut self, property: &str) -> Option<String> {
		let position = self.entries.iter().position(|(key, _)| key == property)?;
		Some(self.entries.remove(position).1)
	}

	/// Returns `true` when there are no declarations.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	/// Iterates over `(property, value)` pairs in insertion order.
	pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
		self.entries
			.iter()
			.map(|(key, value)| (key.as_str(), value.as_str()))
	}

	/// Merges all declarations from `other` into `self` (`other` wins on
	/// conflicts).
	pub fn extend_from(&mut self, other: &Self) {
		for (key, value) in &other.entries {
			self.set(key.clone(), value.clone());
		}
	}

	/// Splits padding properties (`padding`, `padding-top`, `padding-right`,
	/// `padding-bottom`, `padding-left`) out of `self` into a separate map.
	///
	/// Email clients such as Outlook and Klaviyo ignore padding on `<table>`
	/// elements and require it on the inner `<td>`.
	#[must_use]
	pub fn split_padding(&self) -> (Self, Self) {
		let mut non_padding = Self::new();
		let mut padding = Self::new();

		for (key, value) in &self.entries {
			if key.starts_with("padding") {
				padding.set(key.clone(), value.clone());
			} else {
				non_padding.set(key.clone(), value.clone());
			}
		}

		(non_padding, padding)
	}

	/// Renders declarations as an inline CSS string (`prop:val;prop2:val2`).
	#[must_use]
	pub fn to_css(&self) -> String {
		let mut out = String::new();

		for (index, (key, value)) in self.entries.iter().enumerate() {
			if index > 0 {
				out.push(';');
			}

			let _ = write!(out, "{key}:{value}");
		}

		out
	}

	/// Renders declarations with `!important` on each rule, for `@media`
	/// overrides in `<style>`.
	#[must_use]
	pub fn to_important_css(&self) -> String {
		let mut out = String::new();

		for (key, value) in &self.entries {
			let trimmed = value.trim();

			if trimmed.ends_with("!important") {
				let _ = write!(out, "{key}:{trimmed};");
			} else {
				let _ = write!(out, "{key}:{trimmed} !important;");
			}
		}

		out
	}
}

/// Parsed pixel padding on all four edges of a [`Button`](crate::Button).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ParsedPadding {
	pub top: Option<f64>,
	pub right: Option<f64>,
	pub bottom: Option<f64>,
	pub left: Option<f64>,
}

/// Parses `padding` shorthand and longhand pixel/rem/em declarations from a
/// [`StyleMap`].
#[must_use]
pub fn parse_padding(styles: &StyleMap) -> ParsedPadding {
	let mut result = ParsedPadding::default();

	for (key, value) in styles.iter() {
		match key {
			"padding" => {
				let parts: Vec<Option<f64>> =
					value.split_whitespace().map(parse_length_px).collect();
				match parts.as_slice() {
					[Some(all)] => {
						result.top = Some(*all);
						result.right = Some(*all);
						result.bottom = Some(*all);
						result.left = Some(*all);
					}
					[Some(vertical), Some(horizontal)] => {
						result.top = Some(*vertical);
						result.bottom = Some(*vertical);
						result.right = Some(*horizontal);
						result.left = Some(*horizontal);
					}
					[Some(top), Some(horizontal), Some(bottom)] => {
						result.top = Some(*top);
						result.right = Some(*horizontal);
						result.left = Some(*horizontal);
						result.bottom = Some(*bottom);
					}
					[Some(top), Some(right), Some(bottom), Some(left)] => {
						result.top = Some(*top);
						result.right = Some(*right);
						result.bottom = Some(*bottom);
						result.left = Some(*left);
					}
					_ => {}
				}
			}
			"padding-top" => {
				if let Some(px) = parse_length_px(value) {
					result.top = Some(px);
				}
			}
			"padding-right" => {
				if let Some(px) = parse_length_px(value) {
					result.right = Some(px);
				}
			}
			"padding-bottom" => {
				if let Some(px) = parse_length_px(value) {
					result.bottom = Some(px);
				}
			}
			"padding-left" => {
				if let Some(px) = parse_length_px(value) {
					result.left = Some(px);
				}
			}
			_ => {}
		}
	}

	result
}

/// Parses a CSS length in `px`, `rem`, `em`, `pt`, or unitless `0` into pixels.
#[must_use]
pub fn parse_length_px(raw: &str) -> Option<f64> {
	let value = raw.trim();

	if value == "0" {
		return Some(0.0);
	}

	if let Some(num) = value.strip_suffix("px") {
		return num.trim().parse::<f64>().ok();
	}

	if let Some(num) = value.strip_suffix("rem") {
		return num.trim().parse::<f64>().ok().map(|n| n * 16.0);
	}

	if let Some(num) = value.strip_suffix("em") {
		return num.trim().parse::<f64>().ok().map(|n| n * 16.0);
	}

	if let Some(num) = value.strip_suffix("pt") {
		return num.trim().parse::<f64>().ok().map(|n| n * (4.0 / 3.0));
	}

	None
}

/// Converts pixels to Microsoft Word points (`px * 3 / 4`), used for Outlook's
/// `mso-text-raise`.
#[must_use]
pub fn px_to_pt(px: f64) -> f64 {
	(px * 3.0) / 4.0
}

/// Formats a floating-point CSS number cleanly without trailing `.0`.
#[must_use]
pub fn format_number(value: f64) -> String {
	let rounded = (value * 100.0).round() / 100.0;

	if (rounded - rounded.trunc()).abs() < f64::EPSILON {
		format!("{}", rounded as i64)
	} else {
		let formatted = format!("{rounded:.2}");
		formatted
			.trim_end_matches('0')
			.trim_end_matches('.')
			.to_owned()
	}
}
