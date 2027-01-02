//! JSON as an agent wrote it, read without guessing. A key given twice is refused,
//! because a reader that keeps the last value evaluates something the writer cannot see,
//! and every refusal says where in the document it happened.
use serde::{
	Deserialize,
	de::{
		self, DeserializeOwned, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess,
		Visitor,
	},
};
use serde_json::{Map, Number, Value};
use std::fmt;

/// What a reader refused, and the path to it, such as `profile.levels[1].segments`.
/// The path is empty when the whole document is at fault.
#[derive(Debug, PartialEq, Eq)]
pub struct Fault {
	pub path: String,
	pub message: String,
}

impl Fault {
	pub fn at(path: impl Into<String>, message: impl Into<String>) -> Self {
		Self {
			path: path.into(),
			message: message.into(),
		}
	}

	/// The same fault, seen from the document that holds this one at `prefix`.
	#[must_use]
	pub fn under(self, prefix: &str) -> Self {
		Self {
			path: join(prefix, &self.path),
			message: self.message,
		}
	}
}

/// `prefix` and `path` as one path: `steps[0]` and `profile.wear` give `steps[0].profile.wear`.
pub fn join(prefix: &str, path: &str) -> String {
	match (prefix.is_empty(), path.is_empty()) {
		(true, _) => path.to_owned(),
		(_, true) => prefix.to_owned(),
		_ if path.starts_with('[') => format!("{prefix}{path}"),
		_ => format!("{prefix}.{path}"),
	}
}

struct Strict;

/// Fails on purpose while the path tracker stands on the repeated key.
struct Repeated;

impl<'de> DeserializeSeed<'de> for Repeated {
	type Value = Value;

	fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
		IgnoredAny::deserialize(deserializer)?;
		Err(de::Error::custom("this key is given twice in one object"))
	}
}

impl<'de> DeserializeSeed<'de> for Strict {
	type Value = Value;

	fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
		deserializer.deserialize_any(self)
	}
}

impl<'de> Visitor<'de> for Strict {
	type Value = Value;

	fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
		f.write_str("a JSON value")
	}

	fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
		Ok(Value::Bool(value))
	}

	fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
		Ok(Value::Number(value.into()))
	}

	fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
		Ok(Value::Number(value.into()))
	}

	fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
		Number::from_f64(value)
			.map(Value::Number)
			.ok_or_else(|| E::custom("this number is not finite"))
	}

	fn visit_str<E>(self, value: &str) -> Result<Value, E> {
		Ok(Value::String(value.to_owned()))
	}

	fn visit_unit<E>(self) -> Result<Value, E> {
		Ok(Value::Null)
	}

	fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
		let mut found = Vec::new();

		while let Some(item) = items.next_element_seed(Self)? {
			found.push(item);
		}

		Ok(Value::Array(found))
	}

	fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Value, A::Error> {
		let mut found = Map::new();

		while let Some(key) = entries.next_key::<String>()? {
			if found.contains_key(&key) {
				entries.next_value_seed(Repeated)?;
			}

			let value = entries.next_value_seed(Self)?;
			found.insert(key, value);
		}

		Ok(Value::Object(found))
	}
}

fn path(track: &serde_path_to_error::Path) -> String {
	let text = track.to_string();

	if text == "." { String::new() } else { text }
}

/// Reads one JSON document and nothing after it.
pub fn parse(text: &str) -> Result<Value, Fault> {
	let mut reader = serde_json::Deserializer::from_str(text);
	let mut track = serde_path_to_error::Track::new();
	let value = Strict
		.deserialize(serde_path_to_error::Deserializer::new(
			&mut reader,
			&mut track,
		))
		.map_err(|error| Fault::at(path(&track.path()), error.to_string()))?;
	reader
		.end()
		.map_err(|error| Fault::at("", error.to_string()))?;
	Ok(value)
}

/// Reads a typed value. The fault names the field whose value was refused, and a field
/// that the type does not know is named as itself, not as the object that holds it.
pub fn read<T: DeserializeOwned>(value: Value) -> Result<T, Fault> {
	serde_path_to_error::deserialize(value)
		.map_err(|error| Fault::at(path(error.path()), error.inner().to_string()))
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde::Deserialize;

	#[derive(Debug, Deserialize)]
	#[serde(deny_unknown_fields)]
	struct Ring {
		#[expect(dead_code, reason = "read only to prove where a fault is reported")]
		radius: f64,
	}

	#[derive(Debug, Deserialize)]
	#[serde(deny_unknown_fields)]
	struct Shape {
		#[expect(dead_code, reason = "read only to prove where a fault is reported")]
		rings: Vec<Ring>,
	}

	#[test]
	fn a_key_given_twice_is_refused_where_it_stands() {
		let fault = parse(r#"{"rings": [{"radius": 1, "radius": 2}]}"#).expect_err("a repeat");
		assert_eq!(fault.path, "rings[0].radius");
		assert!(fault.message.contains("given twice"), "{fault:?}");
		assert_eq!(
			parse(r#"{"a": {"b": 1}, "c": {"b": 2}}"#),
			Ok(serde_json::json!({"a": {"b": 1}, "c": {"b": 2}}))
		);
		assert!(parse("{} {}").is_err(), "one document only");
	}

	#[test]
	fn a_fault_names_its_field() {
		let wrong = serde_json::json!({"rings": [{"radius": 1}, {"radius": "wide"}]});
		assert_eq!(
			read::<Shape>(wrong).expect_err("a type").path,
			"rings[1].radius"
		);
		let extra = serde_json::json!({"rings": [{"radius": 1, "radious": 2}]});
		assert_eq!(
			read::<Shape>(extra).expect_err("a typo").path,
			"rings[0].radious"
		);
		assert_eq!(
			read::<Shape>(serde_json::json!({"ring": []}))
				.expect_err("a typo")
				.path,
			"ring"
		);
		assert_eq!(join("steps[0]", "profile.wear"), "steps[0].profile.wear");
		assert_eq!(join("outputs", "[2]"), "outputs[2]");
		assert_eq!(join("", "version"), "version");
	}

	// Without the exact parser, the shortest text of a number can read back one step away,
	// so a recipe would not mean the same in every build of this tool.
	#[test]
	fn numbers_read_back_exactly() {
		let mut state = 0x9e37_79b9_7f4a_7c15_u64;

		for _ in 0..20_000 {
			// xorshift: enough to visit many mantissas, and the same ones every run.
			state ^= state << 13;
			state ^= state >> 7;
			state ^= state << 17;
			let number = f64::from_bits(state);

			if !number.is_finite() {
				continue;
			}

			let text = format!("{number:e}");
			let read = parse(&text).expect("a number");
			assert_eq!(
				read.as_f64().map(f64::to_bits),
				Some(number.to_bits()),
				"{text}"
			);
		}
	}
}
