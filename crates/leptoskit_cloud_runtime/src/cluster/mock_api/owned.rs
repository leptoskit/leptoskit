//! Which of a container's fields someone other than the applying manager owns
//! and has set to another value.

use serde_json::Value;

use super::deployment::field_conflict;
use super::deployment::is_applying_manager;
use super::deployment::managed_fields;

/// A list whose entries are told apart by `key` and hold a `value`.
struct KeyedList {
	name: &'static str,
	key: &'static str,
	value: &'static str,
}

const KEYED_LISTS: [KeyedList; 2] = [
	KeyedList {
		name: "env",
		key: "name",
		value: "value",
	},
	KeyedList {
		name: "volumeMounts",
		key: "mountPath",
		value: "name",
	},
];

/// The conflicts of applying `patch` to `live` as `manager`, as the API
/// server names them.
pub(super) fn container_conflicts(live: &Value, patch: &Value, manager: &str) -> Vec<Value> {
	let mut causes = Vec::new();

	for entry in managed_fields(live) {
		if is_applying_manager(entry, manager) {
			continue;
		}

		let fields = conflicting_fields(entry, container(live), container(patch));
		causes.extend(fields.iter().map(|field| field_conflict(entry, field)));
	}

	causes
}

fn container(deployment: &Value) -> &Value {
	&deployment["spec"]["template"]["spec"]["containers"][0]
}

fn conflicting_fields(entry: &Value, live: &Value, released: &Value) -> Vec<String> {
	let name = &released["name"];
	let path = format!(".spec.template.spec.containers[name={name}]");
	let pod = &entry["fieldsV1"]["f:spec"]["f:template"]["f:spec"];
	let owned = &pod["f:containers"][format!("k:{{\"name\":{name}}}")];
	let mut fields = Vec::new();

	if !owned["f:image"].is_null() && live["image"] != released["image"] {
		fields.push(format!("{path}.image"));
	}

	for list in &KEYED_LISTS {
		let entries = conflicting_entries(list, owned, live, released);
		fields.extend(entries.iter().map(|entry| format!("{path}.{entry}")));
	}

	fields
}

fn conflicting_entries(
	list: &KeyedList,
	owned: &Value,
	live: &Value,
	released: &Value,
) -> Vec<String> {
	let KeyedList { name, key, value } = list;
	let owned = &owned[format!("f:{name}")];
	let mut entries = Vec::new();

	for item in items(released, name) {
		let id = &item[key];
		let owned = &owned[format!("k:{{\"{key}\":{id}}}")][format!("f:{value}")];
		let same = |live: &Value| live[key] == *id && live[value] == item[value];

		if !owned.is_null() && !items(live, name).iter().any(same) {
			entries.push(format!("{name}[{key}={id}].{value}"));
		}
	}

	entries
}

fn items<'a>(container: &'a Value, list: &str) -> &'a [Value] {
	container[list]
		.as_array()
		.map(Vec::as_slice)
		.unwrap_or_default()
}
