//! The actions an application takes from a document's buttons.

use crate::registry::Prop;
use crate::value::Value;

/// An action a document's buttons may send, and the value it takes.
///
/// Its summary, fields, and example are what
/// [`AgentUi::reference`](crate::AgentUi::reference) teaches the agent, so
/// say what happens when the user presses the button, including whether the
/// application asks them to confirm.
///
/// An action takes either named fields, which a document writes as a record,
/// `value={{from: "rent", amount: 20}}`, or one value of its own.
#[derive(Debug, Clone)]
pub struct ActionSpec {
	name: String,
	summary: String,
	fields: Vec<Prop>,
	value: Option<Prop>,
	example: Option<String>,
}

impl ActionSpec {
	/// An action named `name`, which takes no value until told otherwise.
	pub fn new(name: impl Into<String>, summary: impl Into<String>) -> Self {
		Self {
			name: name.into(),
			summary: summary.into(),
			fields: Vec::new(),
			value: None,
			example: None,
		}
	}

	/// Adds a field to the record the action takes.
	#[must_use]
	pub fn field(mut self, field: Prop) -> Self {
		self.fields.push(field);
		self
	}

	/// Takes one value instead of a record, such as the text of a reply.
	#[must_use]
	pub fn value(mut self, value: Prop) -> Self {
		self.value = Some(value);
		self
	}

	/// A button that sends the action, for the language reference.
	#[must_use]
	pub fn example(mut self, example: impl Into<String>) -> Self {
		self.example = Some(example.into());
		self
	}

	/// The action's name.
	pub fn name(&self) -> &str {
		&self.name
	}

	/// What the action does.
	pub fn summary(&self) -> &str {
		&self.summary
	}

	/// The fields of the record it takes.
	pub fn fields(&self) -> &[Prop] {
		&self.fields
	}

	/// The one value it takes, when it takes no record.
	pub const fn single(&self) -> Option<&Prop> {
		self.value.as_ref()
	}

	/// The example button.
	pub fn shown_example(&self) -> Option<&str> {
		self.example.as_deref()
	}

	/// Why `value` is not one this action takes, or `Ok`. A server that
	/// receives an action checks it here too: the press came from a device.
	///
	/// # Errors
	///
	/// A message that names the field and what it takes.
	pub fn check(&self, value: &Value) -> Result<(), String> {
		if let Some(spec) = &self.value {
			return spec
				.check(value)
				.map_err(|error| format!("the action `{}`: {error}", self.name));
		}

		let empty = std::collections::BTreeMap::new();

		let given = match value {
			Value::Record(fields) => fields,
			Value::Null => &empty,
			other => {
				return Err(format!(
					"the action `{}` takes a record, value={{{{…}}}}, not {}",
					self.name,
					other.kind()
				));
			}
		};

		for name in given.keys() {
			if !self.fields.iter().any(|field| field.name() == name) {
				return Err(self.unknown_field(name));
			}
		}

		for field in &self.fields {
			field
				.check(given.get(field.name()).unwrap_or(&Value::Null))
				.map_err(|error| format!("the action `{}`: {error}", self.name))?;
		}

		Ok(())
	}

	pub(crate) fn unknown_field(&self, name: &str) -> String {
		if self.fields.is_empty() {
			return format!("the action `{}` takes no value", self.name);
		}

		let fields: Vec<String> = self
			.fields
			.iter()
			.map(|field| field.name().to_owned())
			.collect();
		format!(
			"the action `{}` has no field `{name}`; its fields are {}",
			self.name,
			crate::registry::one_of(&fields)
		)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn record(fields: &[(&str, Value)]) -> Value {
		Value::Record(
			fields
				.iter()
				.map(|(name, value)| ((*name).to_owned(), value.clone()))
				.collect(),
		)
	}

	fn move_money() -> ActionSpec {
		ActionSpec::new("move_money", "Moves money.")
			.field(Prop::text("from", "").required().max_chars(8))
			.field(Prop::number("amount", "").required().range(1.0, 100.0))
			.field(Prop::number("month", "").whole())
			.field(Prop::text("kind", "").one_of(["once", "monthly"]))
	}

	#[test]
	fn takes_a_record_with_the_fields_it_declares() {
		let action = move_money();
		let good = [("from", Value::from("rent")), ("amount", Value::from(20.0))];
		assert_eq!(action.check(&record(&good)), Ok(()));

		let with = |name: &'static str, value: Value| {
			let mut fields = good.to_vec();
			fields.retain(|(field, _)| *field != name);
			fields.push((name, value));
			action.check(&record(&fields)).unwrap_err()
		};
		assert!(with("amount", Value::from(0.5)).contains("from 1 to 100"));
		assert!(with("amount", Value::from("lots")).contains("must be a number"));
		assert!(with("amount", Value::from(f64::NAN)).contains("finite"));
		assert!(with("amount", Value::Null).contains("required"));
		assert!(with("month", Value::from(1.5)).contains("whole"));
		assert!(with("kind", Value::from("weekly")).contains("`once` or `monthly`"));
		assert!(with("from", Value::from("a long name")).contains("8 characters"));

		assert!(with("from", Value::List(Vec::new())).contains("must be text"));
		assert!(with("note", Value::from("hi")).contains("no field `note`"));
		assert!(
			action
				.check(&Value::from("rent"))
				.unwrap_err()
				.contains("record")
		);
	}

	#[test]
	fn takes_one_value_or_none() {
		let ask = ActionSpec::new("ask", "Asks.").value(Prop::text("text", "").required());
		assert_eq!(ask.check(&Value::from("More")), Ok(()));
		assert!(ask.check(&Value::Null).is_err());

		let refresh = ActionSpec::new("refresh", "Refreshes.");
		assert_eq!(refresh.check(&Value::Null), Ok(()));
		assert!(
			refresh
				.check(&record(&[("now", Value::from(true))]))
				.unwrap_err()
				.contains("takes no value")
		);
	}
}
