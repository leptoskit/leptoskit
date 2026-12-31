//! Checks a tool call's arguments against the JSON Schema its tool declares.
//!
//! This covers the keywords tools describe their arguments with: `type`,
//! `enum`, `const`, `properties`, `required`, `additionalProperties`,
//! `items`, `minItems`, `maxItems`, `minimum`, `maximum`,
//! `exclusiveMinimum`, `exclusiveMaximum`, `minLength`, `maxLength`, and a
//! `$ref` into the same schema. Any other keyword is left to the handler, so
//! a schema never refuses arguments over something that was not checked.

use std::fmt::Write as _;

use serde_json::Value;

/// The first way `arguments` do not fit `schema`, written for the agent that
/// sent them to fix.
pub(crate) fn problem(schema: &Value, arguments: &Value) -> Option<String> {
	let mut checker = Checker {
		root: schema,
		path: String::new(),
	};
	checker.check(schema, arguments).err()
}

struct Checker<'a> {
	root: &'a Value,
	/// Where the value being checked is, such as `items[2].amount`.
	path: String,
}

impl<'a> Checker<'a> {
	fn check(&mut self, schema: &'a Value, value: &Value) -> Result<(), String> {
		let mut schema = schema;
		// The schemas a `$ref` led on from, so that a loop of them ends.
		let mut followed: Vec<&Value> = Vec::new();

		loop {
			if schema.as_bool() == Some(false) {
				return Err(format!("{} is not allowed", self.name()));
			}

			let Some(keywords) = schema.as_object() else {
				return Ok(());
			};

			self.check_kind(keywords, value)?;

			match value {
				Value::Object(fields) => self.check_object(keywords, fields)?,
				Value::Array(items) => self.check_array(keywords, items)?,
				Value::String(text) => self.check_text(keywords, text)?,
				Value::Number(number) => self.check_number(keywords, number)?,
				Value::Null | Value::Bool(_) => {}
			}

			let Some(target) = keywords
				.get("$ref")
				.and_then(Value::as_str)
				.and_then(|reference| reference.strip_prefix('#'))
				.and_then(|pointer| self.root.pointer(pointer))
			else {
				return Ok(());
			};

			followed.push(schema);

			if followed.iter().any(|seen| std::ptr::eq(*seen, target)) {
				return Ok(());
			}

			schema = target;
		}
	}

	fn check_kind(&self, keywords: &Keywords, value: &Value) -> Result<(), String> {
		let fits = match keywords.get("type") {
			Some(Value::String(kind)) => is_kind(value, kind),
			Some(Value::Array(kinds)) => kinds
				.iter()
				.filter_map(Value::as_str)
				.any(|kind| is_kind(value, kind)),
			_ => true,
		};

		if !fits {
			let expected = match &keywords["type"] {
				Value::Array(kinds) => kinds
					.iter()
					.filter_map(Value::as_str)
					.collect::<Vec<_>>()
					.join(" or "),
				kind => kind.as_str().unwrap_or_default().to_owned(),
			};
			return Err(format!(
				"{} must be of type {expected}, not {}",
				self.name(),
				kind_of(value)
			));
		}

		if let Some(Value::Array(choices)) = keywords.get("enum")
			&& !choices.iter().any(|choice| same(choice, value))
		{
			let choices = choices
				.iter()
				.map(Value::to_string)
				.collect::<Vec<_>>()
				.join(", ");
			return Err(format!("{} must be one of {choices}", self.name()));
		}

		match keywords.get("const") {
			Some(only) if !same(only, value) => Err(format!("{} must be {only}", self.name())),
			_ => Ok(()),
		}
	}

	fn check_object(&mut self, keywords: &'a Keywords, fields: &Keywords) -> Result<(), String> {
		if let Some(Value::Array(required)) = keywords.get("required")
			&& let Some(missing) = required
				.iter()
				.filter_map(Value::as_str)
				.find(|name| !fields.contains_key(*name))
		{
			return self.inside(Step::Field(missing), |field| {
				Err(format!("{} is required", field.name()))
			});
		}

		let properties = keywords.get("properties").and_then(Value::as_object);
		// `patternProperties` is not read, so what it might allow is not
		// refused either.
		let others = keywords
			.get("additionalProperties")
			.filter(|_| !keywords.contains_key("patternProperties"));

		for (name, value) in fields {
			let known = properties.and_then(|properties| properties.get(name));

			if let Some(schema) = known.or(others) {
				self.inside(Step::Field(name), |field| field.check(schema, value))?;
			}
		}

		Ok(())
	}

	fn check_array(&mut self, keywords: &'a Keywords, items: &[Value]) -> Result<(), String> {
		self.check_count(keywords, ["minItems", "maxItems"], items.len(), "items")?;

		// Items that `prefixItems` describes one by one are left alone.
		if let Some(schema) = keywords.get("items")
			&& !keywords.contains_key("prefixItems")
		{
			for (index, item) in items.iter().enumerate() {
				self.inside(Step::Item(index), |field| field.check(schema, item))?;
			}
		}

		Ok(())
	}

	fn check_text(&self, keywords: &Keywords, text: &str) -> Result<(), String> {
		// Counting characters reads the whole text, so only when asked to.
		if !keywords.contains_key("minLength") && !keywords.contains_key("maxLength") {
			return Ok(());
		}

		self.check_count(
			keywords,
			["minLength", "maxLength"],
			text.chars().count(),
			"characters",
		)
	}

	fn check_count(
		&self,
		keywords: &Keywords,
		[least, most]: [&str; 2],
		count: usize,
		noun: &str,
	) -> Result<(), String> {
		let limit = |keyword: &str| {
			keywords
				.get(keyword)
				.and_then(Value::as_u64)
				.map(|limit| usize::try_from(limit).unwrap_or(usize::MAX))
		};

		match (limit(least), limit(most)) {
			(Some(least), _) if count < least => Err(format!(
				"{} must have at least {least} {noun}, not {count}",
				self.name()
			)),
			(_, Some(most)) if count > most => Err(format!(
				"{} must have at most {most} {noun}, not {count}",
				self.name()
			)),
			_ => Ok(()),
		}
	}

	fn check_number(&self, keywords: &Keywords, number: &serde_json::Number) -> Result<(), String> {
		let Some(value) = number.as_f64() else {
			return Ok(());
		};
		let rules: [(&str, &str, Compare); 4] = [
			("minimum", "at least", f64::ge),
			("maximum", "at most", f64::le),
			("exclusiveMinimum", "more than", f64::gt),
			("exclusiveMaximum", "less than", f64::lt),
		];

		for (keyword, words, holds) in rules {
			if let Some(limit) = keywords.get(keyword)
				&& let Some(bound) = limit.as_f64()
				&& !holds(&value, &bound)
			{
				return Err(format!(
					"{} must be {words} {limit}, not {number}",
					self.name()
				));
			}
		}

		Ok(())
	}

	/// Runs `check` one step further into the arguments.
	fn inside(
		&mut self,
		step: Step<'_>,
		check: impl FnOnce(&mut Self) -> Result<(), String>,
	) -> Result<(), String> {
		let length = self.path.len();

		match step {
			Step::Field(name) if length == 0 => self.path.push_str(name),
			Step::Field(name) => {
				self.path.push('.');
				self.path.push_str(name);
			}
			Step::Item(index) => {
				let _ = write!(self.path, "[{index}]");
			}
		}

		let result = check(self);
		self.path.truncate(length);
		result
	}

	fn name(&self) -> String {
		if self.path.is_empty() {
			"the arguments".to_owned()
		} else {
			format!("`{}`", self.path)
		}
	}
}

type Keywords = serde_json::Map<String, Value>;
type Compare = fn(&f64, &f64) -> bool;

#[derive(Clone, Copy)]
enum Step<'a> {
	Field(&'a str),
	Item(usize),
}

fn is_kind(value: &Value, kind: &str) -> bool {
	match kind {
		"null" => value.is_null(),
		"boolean" => value.is_boolean(),
		"string" => value.is_string(),
		"array" => value.is_array(),
		"object" => value.is_object(),
		"number" => value.is_number(),
		// `2.0` is an integer in JSON Schema.
		"integer" => value.as_f64().is_some_and(|number| number.fract() == 0.0),
		_ => true,
	}
}

fn kind_of(value: &Value) -> &'static str {
	match value {
		Value::Null => "null",
		Value::Bool(_) => "boolean",
		Value::Number(_) => "number",
		Value::String(_) => "string",
		Value::Array(_) => "array",
		Value::Object(_) => "object",
	}
}

/// Whether two values are equal as JSON Schema compares them: `1` is `1.0`.
fn same(left: &Value, right: &Value) -> bool {
	left == right || (left.is_number() && right.is_number() && left.as_f64() == right.as_f64())
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn transfer() -> Value {
		json!({
			"type": "object",
			"properties": {
				"amount": { "type": "number", "exclusiveMinimum": 0, "maximum": 500 },
				"months": { "type": "integer", "minimum": 1 },
				"note": { "type": ["string", "null"], "maxLength": 5 },
				"kind": { "enum": ["once", "monthly", 3] },
				"version": { "const": 2 },
				"notify": { "type": "boolean" },
				"splits": {
					"type": "array",
					"minItems": 1,
					"items": { "$ref": "#/$defs/Split" }
				},
				"labels": { "type": "object", "additionalProperties": { "type": "string" } }
			},
			"required": ["amount"],
			"additionalProperties": false,
			"$defs": {
				"Split": {
					"type": "object",
					"properties": { "to": { "type": "string", "minLength": 1 } },
					"required": ["to"]
				}
			}
		})
	}

	#[test]
	fn accepts_arguments_that_fit() {
		for arguments in [
			json!({ "amount": 500 }),
			json!({ "amount": 0.5, "months": 2.0, "note": null, "kind": 3.0 }),
			json!({ "amount": 1, "months": u64::MAX, "version": 2.0, "notify": true }),
			// Five characters, though more bytes.
			json!({ "amount": 1, "note": "éèêëē", "kind": "once" }),
			json!({ "amount": 1, "splits": [{ "to": "rent", "more": 1 }], "labels": { "a": "b" } }),
		] {
			assert_eq!(problem(&transfer(), &arguments), None, "{arguments}");
		}
	}

	#[test]
	fn names_the_first_problem_and_where_it_is() {
		for (arguments, expected) in [
			(json!([]), "the arguments must be of type object, not array"),
			(json!({}), "`amount` is required"),
			(
				json!({ "amount": "12" }),
				"`amount` must be of type number, not string",
			),
			(
				json!({ "amount": 0 }),
				"`amount` must be more than 0, not 0",
			),
			(
				json!({ "amount": 501 }),
				"`amount` must be at most 500, not 501",
			),
			(
				json!({ "amount": 1, "months": 1.5 }),
				"`months` must be of type integer, not number",
			),
			(
				json!({ "amount": 1, "months": 0 }),
				"`months` must be at least 1, not 0",
			),
			(
				json!({ "amount": 1, "note": 4 }),
				"`note` must be of type string or null, not number",
			),
			(
				json!({ "amount": 1, "note": "too long" }),
				"`note` must have at most 5 characters, not 8",
			),
			(
				json!({ "amount": 1, "kind": "yearly" }),
				"`kind` must be one of \"once\", \"monthly\", 3",
			),
			(json!({ "amount": 1, "version": 1 }), "`version` must be 2"),
			(
				json!({ "amount": 1, "notify": "yes" }),
				"`notify` must be of type boolean, not string",
			),
			(
				json!({ "amount": 1, "splits": { "to": "rent" } }),
				"`splits` must be of type array, not object",
			),
			(
				json!({ "amount": 1, "splits": [] }),
				"`splits` must have at least 1 items, not 0",
			),
			(
				json!({ "amount": 1, "splits": [{ "to": "rent" }, { "to": "" }] }),
				"`splits[1].to` must have at least 1 characters, not 0",
			),
			(
				json!({ "amount": 1, "splits": [{}] }),
				"`splits[0].to` is required",
			),
			(
				json!({ "amount": 1, "labels": { "a": 1 } }),
				"`labels.a` must be of type string, not number",
			),
			(
				json!({ "amount": 1, "ammount": 2 }),
				"`ammount` is not allowed",
			),
		] {
			assert_eq!(
				problem(&transfer(), &arguments).as_deref(),
				Some(expected),
				"{arguments}"
			);
		}
	}

	#[test]
	fn leaves_what_it_does_not_check_to_the_handler() {
		for schema in [
			json!({ "properties": { "x": { "type": "url", "pattern": "^a", "format": "email" } } }),
			json!({ "patternProperties": { "^x": {} }, "additionalProperties": false }),
			json!({ "properties": { "x": { "$ref": "https://example.com/other.json" } } }),
			json!(true),
		] {
			assert_eq!(problem(&schema, &json!({ "x": "b" })), None, "{schema}");
		}
	}

	#[test]
	fn references_that_lead_to_themselves_end() {
		let looped = json!({ "$ref": "#" });
		assert_eq!(problem(&looped, &json!({ "x": 1 })), None);

		let tree = json!({
			"type": "object",
			"properties": { "child": { "$ref": "#" }, "name": { "type": "string" } }
		});
		assert_eq!(
			problem(&tree, &json!({ "child": { "child": { "name": 1 } } })).as_deref(),
			Some("`child.child.name` must be of type string, not number")
		);
	}
}
