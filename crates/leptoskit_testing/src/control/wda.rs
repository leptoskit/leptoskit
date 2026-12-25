//! An iPhone's accessibility tree, read the quick way.
//!
//! `WebDriverAgent` writes the same tree as XML or as JSON, and the JSON takes
//! it a fifth of the time: half a second instead of three for a full screen.
//! What it says is put into the XML's shape here, which is what the rest of
//! this module reads.

use std::fmt::Write as _;

use serde_json::Value;
use serde_json::json;

use super::ControlDriver;
use super::Error;

/// Attributes that `WebDriverAgent` works out for each element by itself, and
/// that say nothing about most screens.
const SLOW: &str = "visible,accessible,hittable";

/// The same, but with whether each element can be seen.
const SLOW_BUT_VISIBLE: &str = "accessible,hittable";

/// Attributes, by their names in the JSON and in the XML.
const TEXTS: [(&str, &str); 6] = [
	("rawIdentifier", "identifier"),
	("name", "name"),
	("label", "label"),
	("value", "value"),
	("placeholderValue", "placeholderValue"),
	("traits", "traits"),
];
// `isFocused` is about hardware keyboards and remotes, and true of everything
// on a web page.
const FLAGS: [(&str, &str); 3] = [
	("isEnabled", "enabled"),
	("isVisible", "visible"),
	("isSelected", "selected"),
];

/// Reads the screen, as XML.
///
/// # Errors
///
/// The driver fails, or is too old to answer in JSON.
pub(super) fn tree(driver: &dyn ControlDriver, tells_visible: bool) -> Result<String, Error> {
	let excluded = if tells_visible {
		SLOW_BUT_VISIBLE
	} else {
		SLOW
	};
	let tree = driver.execute(
		"mobile: source",
		&json!({"format": "json", "excludedAttributes": excluded}),
	)?;

	if tree.get("type").is_none() {
		return Err(Error::Response(
			"the accessibility tree is not JSON".to_owned(),
		));
	}

	let mut xml = String::from("<AppiumAUT>");
	write_element(&mut xml, &tree);
	xml.push_str("</AppiumAUT>");
	Ok(xml)
}

fn write_element(xml: &mut String, node: &Value) {
	let kind = match node.get("type").and_then(Value::as_str) {
		Some(kind) if !kind.is_empty() && kind.chars().all(|one| one.is_ascii_alphanumeric()) => {
			kind
		}
		_ => "Other",
	};
	let _ = write!(xml, "<XCUIElementType{kind} type=\"XCUIElementType{kind}\"");

	for (key, attribute) in TEXTS {
		match node.get(key) {
			None | Some(Value::Null) => {}
			Some(Value::String(text)) => write_attribute(xml, attribute, text),
			Some(other) => write_attribute(xml, attribute, &other.to_string()),
		}
	}

	for (key, attribute) in FLAGS {
		let flag = match node.get(key) {
			Some(Value::Bool(flag)) => *flag,
			Some(Value::String(flag)) => matches!(flag.as_str(), "1" | "true"),
			Some(Value::Number(flag)) => flag.as_i64() == Some(1),
			_ => continue,
		};
		write_attribute(xml, attribute, if flag { "true" } else { "false" });
	}

	if let Some(rect) = node.get("rect") {
		for side in ["x", "y", "width", "height"] {
			if let Some(length) = rect.get(side).filter(|length| length.is_number()) {
				write_attribute(xml, side, &length.to_string());
			}
		}
	}

	xml.push('>');
	for child in node
		.get("children")
		.and_then(Value::as_array)
		.into_iter()
		.flatten()
	{
		write_element(xml, child);
	}
	let _ = write!(xml, "</XCUIElementType{kind}>");
}

fn write_attribute(xml: &mut String, name: &str, text: &str) {
	let _ = write!(xml, " {name}=\"");

	for letter in text.chars() {
		match letter {
			'&' => xml.push_str("&amp;"),
			'<' => xml.push_str("&lt;"),
			'>' => xml.push_str("&gt;"),
			'"' => xml.push_str("&quot;"),
			'\n' => xml.push_str("&#10;"),
			'\t' => xml.push_str("&#9;"),
			'\r' => xml.push_str("&#13;"),
			// XML has no way to write these.
			'\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => xml.push(' '),
			_ => xml.push(letter),
		}
	}

	xml.push('"');
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::control::snapshot::SnapshotOptions;
	use crate::control::snapshot::render_snapshot;

	#[test]
	fn the_json_tree_prints_like_the_xml_one() {
		let tree = json!({
			"type": "Application", "name": "Demo", "label": "Demo", "value": null,
			"isEnabled": "1", "traits": "",
			"rect": {"x": 0, "y": 0, "width": 402, "height": 874},
			"children": [
				{
					"type": "Button", "name": "BackButton", "label": "A \"quoted\" <b> & \u{1}\nmore",
					"value": null, "isEnabled": "0", "traits": "Button",
					"rect": {"x": 16, "y": 61, "width": 44, "height": 45},
				},
				{
					"type": "Slider", "name": null, "label": "Volume", "value": "50%",
					"isEnabled": "1", "traits": "Adjustable",
					"rect": {"x": 16, "y": 161, "width": 300, "height": 30},
				},
				{
					"type": "TextField", "rawIdentifier": "notes", "name": "notes", "label": "", "value": "Notes",
					"placeholderValue": "Notes", "isEnabled": "1", "traits": "",
					"rect": {"x": 16, "y": 261, "width": 300, "height": 30},
				},
			],
		});
		let mut xml = String::new();
		write_element(&mut xml, &tree);

		let shown = render_snapshot(&xml, &SnapshotOptions::default()).unwrap();
		let lines: Vec<&str> = shown.output.lines().collect();
		assert!(lines[0].starts_with("screen 402x874 "), "{}", shown.output);
		assert_eq!(
			lines[1..],
			[
				r#"@e1 button "A \"quoted\" <b> & more" id=BackButton disabled"#,
				r#"@e2 slider "Volume" value="50%""#,
				r#"@e3 textfield "Notes" id=notes"#,
			]
		);
	}
}
