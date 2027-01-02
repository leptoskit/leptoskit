//! Convert droidsim's view tree to the XML consumed by Android snapshot selectors.

use std::fmt::Write as _;

use serde::Deserialize;

use super::Error;

#[derive(Deserialize)]
struct Dump {
	windows: Vec<Window>,
}

#[derive(Deserialize)]
struct Window {
	root: View,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(
	clippy::struct_excessive_bools,
	reason = "dump-views supplies independent Android view flags"
)]
struct View {
	class: String,
	resource_id: Option<String>,
	id: Option<String>,
	text: Option<String>,
	content_description: Option<String>,
	bounds: [i64; 4],
	shown: bool,
	visibility: String,
	enabled: bool,
	clickable: bool,
	focused: bool,
	focusable: bool,
	#[serde(default)]
	children: Vec<View>,
}

fn escaped(value: &str) -> String {
	value
		.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('"', "&quot;")
		.replace('\n', "&#10;")
		.replace('\r', "&#13;")
		.replace('\t', "&#9;")
}

fn append(view: View, xml: &mut String) {
	if !view.shown || view.visibility != "VISIBLE" {
		return;
	}

	let [left, top, right, bottom] = view.bounds;
	write!(
		xml,
		r#"<node class="{}" resource-id="{}" text="{}" content-desc="{}" bounds="[{left},{top}][{right},{bottom}]" enabled="{}" clickable="{}" focused="{}" focusable="{}">"#,
		escaped(&view.class),
		escaped(&view.resource_id.or(view.id).unwrap_or_default()),
		escaped(&view.text.unwrap_or_default()),
		escaped(&view.content_description.unwrap_or_default()),
		view.enabled, view.clickable, view.focused, view.focusable,
	).expect("writing a String");

	for child in view.children {
		append(child, xml);
	}

	xml.push_str("</node>");
}

/// Keep physical pixel bounds and discard hidden subtrees before assigning refs.
pub(super) fn hierarchy(json: &str) -> Result<String, Error> {
	let dump: Dump = serde_json::from_str(json)?;
	let mut xml = String::from("<hierarchy>");

	for window in dump.windows {
		append(window.root, &mut xml);
	}

	xml.push_str("</hierarchy>");
	Ok(xml)
}
