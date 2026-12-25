//! Reading a control document that a person or an agent wrote.

use serde_json::Value;
use serde_json::json;

use super::Document;
use super::Error;
use super::Step;
use super::Target;

impl Document {
	/// Reads a document from JSON, naming the step that is wrong.
	///
	/// # Errors
	///
	/// A field is unknown, missing, or of the wrong type.
	pub fn from_json(value: Value) -> Result<Self, Error> {
		let Value::Object(mut fields) = value else {
			return Err(Error::Configuration(
				"a control document is an object with a `target` and `steps`".to_owned(),
			));
		};
		let steps = match fields.remove("steps") {
			Some(Value::Array(steps)) => steps,
			None => {
				return Err(Error::Configuration(
					"a control document needs `steps`, an array of actions such as {\"action\": \
					 \"snapshot\"}"
						.to_owned(),
				));
			}
			Some(_) => {
				return Err(Error::Configuration(
					"`steps` is an array of actions such as {\"action\": \"snapshot\"}".to_owned(),
				));
			}
		};
		let steps = steps
			.into_iter()
			.enumerate()
			.map(|(index, step)| step_from_json(index, step))
			.collect::<Result<Vec<_>, _>>()?;
		let target = fields
			.remove("target")
			.ok_or_else(|| {
				Error::Configuration(
					"a control document needs a `target`, such as {\"kind\": \"ios_simulator\", \
					 \"device\": \"<UDID>\"}"
						.to_owned(),
				)
			})
			.and_then(target_from_json)?;
		fields.insert("steps".to_owned(), json!([]));
		fields.insert("target".to_owned(), json!({ "kind": target.kind }));
		let mut document: Self = serde_json::from_value(Value::Object(fields))
			.map_err(|error| Error::Configuration(error.to_string()))?;
		document.steps = steps;
		document.target = target;
		Ok(document)
	}
}

/// Reads a document's target.
///
/// # Errors
///
/// A field is unknown, missing, or of the wrong type.
pub fn target_from_json(value: Value) -> Result<Target, Error> {
	serde_json::from_value(value).map_err(|error| Error::Configuration(format!("target: {error}")))
}

fn step_from_json(index: usize, step: Value) -> Result<Step, Error> {
	let action = step
		.get("action")
		.and_then(Value::as_str)
		.map(|action| format!(" ({action})"))
		.unwrap_or_default();
	serde_json::from_value(step)
		.map_err(|error| Error::Configuration(format!("step {}{action}: {error}", index + 1)))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::control::Locator;
	use crate::native::Application;

	fn error(value: Value) -> String {
		Document::from_json(value).unwrap_err().to_string()
	}

	#[test]
	fn the_short_forms_read_like_the_long_ones() {
		let document = Document::from_json(json!({
			"target": {"kind": "ios_simulator", "device": "A", "application": "com.example.app"},
			"steps": [
				{"action": "tap", "locator": "@e3"},
				{"action": "tap", "locator": "Save"},
				{"action": "scroll", "direction": "down"},
				{"action": "back"},
			],
		}))
		.unwrap();
		assert_eq!(
			document.target.application,
			Some(Application::Identifier("com.example.app".to_owned()))
		);
		let Step::Tap { locator } = &document.steps[0] else {
			panic!("{:?}", document.steps[0]);
		};
		assert_eq!(locator, &Locator::Ref("@e3".to_owned()));
		document.validate().unwrap();
		let again = Document::from_json(serde_json::to_value(&document).unwrap()).unwrap();
		assert_eq!(again.target.application, document.target.application);
	}

	#[test]
	fn mistakes_name_their_step() {
		let target = json!({"kind": "android", "device": "A"});
		let wrong = error(json!({
			"target": target,
			"steps": [{"action": "snapshot"}, {"action": "tap", "selector": "Save"}],
		}));
		assert!(wrong.contains("step 2 (tap)"), "{wrong}");
		let unknown = error(json!({"target": target, "steps": [{"action": "click"}]}));
		assert!(
			unknown.contains("step 1 (click)") && unknown.contains("`tap`"),
			"{unknown}"
		);
		assert!(error(json!({"target": target})).contains("`steps`"));
		assert!(error(json!({"steps": []})).contains("`target`"));
		let kind = error(json!({"target": {"kind": "iphone"}, "steps": []}));
		assert!(
			kind.contains("target: ") && kind.contains("ios_simulator"),
			"{kind}"
		);
		assert!(error(json!([])).contains("object"));
	}
}
