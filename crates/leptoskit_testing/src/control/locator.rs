//! The forms a document may write a [`Locator`] in.
//!
//! The object form names its strategy. The string forms are what a person or
//! an agent reaches for first: `"@e3"` for a snapshot ref, and any other
//! string for visible text.

use serde::Deserialize;
use serde::Deserializer;
use serde::de::Error as _;
use serde_json::Value;

use super::Locator;

const HELP: &str = "a locator is \"@e3\" for a snapshot ref, any other string for visible text, or \
                    {\"by\": \"text\", \"value\": \"Save\"}, where `by` is one of \
                    accessibility_id, text, id, css, xpath, ref";

/// The object form of a locator, which is also what documents serialize to.
#[derive(Deserialize)]
#[serde(
	tag = "by",
	content = "value",
	rename_all = "snake_case",
	deny_unknown_fields
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
enum LocatorObject {
	/// Accessibility identifier, `AutomationId`, Android content description,
	/// or on the web `aria-label`/`data-testid`.
	AccessibilityId(String),
	/// Visible text or accessible name.
	Text(String),
	/// Native resource or HTML element id.
	Id(String),
	/// A CSS selector; web targets only.
	Css(String),
	/// An explicit `XPath` into the native tree or the DOM.
	Xpath(String),
	/// A ref from the last `snapshot` step: `"e3"`, `"@e3"`, or pinned to
	/// that snapshot as `"e3@<hash>"`.
	Ref(String),
}

impl From<LocatorObject> for Locator {
	fn from(object: LocatorObject) -> Self {
		match object {
			LocatorObject::AccessibilityId(value) => Self::AccessibilityId(value),
			LocatorObject::Text(value) => Self::Text(value),
			LocatorObject::Id(value) => Self::Id(value),
			LocatorObject::Css(value) => Self::Css(value),
			LocatorObject::Xpath(value) => Self::Xpath(value),
			LocatorObject::Ref(value) => Self::Ref(value),
		}
	}
}

impl<'de> Deserialize<'de> for Locator {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		match Value::deserialize(deserializer)? {
			Value::String(text) => Ok(Self::from_short(&text)),
			Value::Object(mut object) => {
				// `{"ref": "@e3"}` names the strategy as clearly as
				// `{"by": "ref", "value": "@e3"}` does.
				if object.len() == 1
					&& let Some((by, value)) = object.iter().next()
					&& by != "by" && by != "value"
				{
					object = serde_json::Map::from_iter([
						("by".to_owned(), Value::String(by.clone())),
						("value".to_owned(), value.clone()),
					]);
				}

				serde_json::from_value::<LocatorObject>(Value::Object(object))
					.map(Self::from)
					.map_err(|error| D::Error::custom(format!("{error}; {HELP}")))
			}
			_ => Err(D::Error::custom(HELP)),
		}
	}
}

impl Locator {
	/// Reads the short form: `@e3` is a snapshot ref, anything else is
	/// visible text.
	#[must_use]
	pub fn from_short(text: &str) -> Self {
		let id = text
			.strip_prefix('@')
			.map(|rest| rest.split_once('@').map_or(rest, |(id, _)| id));
		let is_ref = id
			.and_then(|id| id.strip_prefix('e'))
			.is_some_and(|digits| {
				!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
			});

		if is_ref {
			Self::Ref(text.to_owned())
		} else {
			Self::Text(text.to_owned())
		}
	}
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Locator {
	fn schema_name() -> std::borrow::Cow<'static, str> {
		"Locator".into()
	}

	fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
		let mut object = LocatorObject::json_schema(generator);
		object.remove("description");
		schemars::json_schema!({
			"description": "What to act on. A string: `@e3` is a ref from the last snapshot, any \
				other string is visible text. Or an object that names its strategy.",
			"anyOf": [{ "type": "string" }, object],
		})
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn read(value: Value) -> Result<Locator, String> {
		serde_json::from_value(value).map_err(|error| error.to_string())
	}

	#[test]
	fn strings_are_refs_or_visible_text() {
		assert_eq!(read(json!("@e3")), Ok(Locator::Ref("@e3".to_owned())));
		assert_eq!(
			read(json!("@e12@7c3a91e04b12")),
			Ok(Locator::Ref("@e12@7c3a91e04b12".to_owned()))
		);
		// Without the sign it could be a label, and so could a handle.
		for text in ["e3", "Save", "@example", "@e", "@e3x"] {
			assert_eq!(read(json!(text)), Ok(Locator::Text(text.to_owned())));
		}
	}

	#[test]
	fn objects_name_their_strategy_and_round_trip() {
		for locator in [
			Locator::AccessibilityId("save".to_owned()),
			Locator::Text("Save".to_owned()),
			Locator::Id("save".to_owned()),
			Locator::Css("#save".to_owned()),
			Locator::Xpath("//button".to_owned()),
			Locator::Ref("e3".to_owned()),
		] {
			let written = serde_json::to_value(&locator).unwrap();
			assert!(written["by"].is_string(), "{written}");
			assert_eq!(read(written), Ok(locator));
		}
	}

	#[test]
	fn the_strategy_can_be_the_key() {
		assert_eq!(
			read(json!({"ref": "@e4"})),
			Ok(Locator::Ref("@e4".to_owned()))
		);
		assert_eq!(
			read(json!({"text": "Save"})),
			Ok(Locator::Text("Save".to_owned()))
		);
		assert!(read(json!({"by": "text"})).is_err());
	}

	#[test]
	fn a_wrong_locator_says_what_a_right_one_looks_like() {
		for wrong in [
			json!({"kind": "ref", "value": "e2"}),
			json!({"by": "label", "value": "Save"}),
			json!({"label": "Save"}),
			json!(3),
		] {
			let error = read(wrong).unwrap_err();
			assert!(error.contains("\"@e3\" for a snapshot ref"), "{error}");
			assert!(error.contains("accessibility_id, text, id"), "{error}");
		}
	}
}
