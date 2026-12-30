//! Which of a pod's fields someone other than the applying manager owns
//! and has set to another value.

use serde_json::Value;

use super::deployment::field_conflict;
use super::deployment::is_applying_manager;
use super::deployment::managed_fields;

/// A list whose entries are told apart by `key` and hold a value at `value`.
struct KeyedList {
	name: &'static str,
	key: &'static str,
	value: &'static [&'static str],
}

const CONTAINER_LISTS: [KeyedList; 2] = [
	KeyedList {
		name: "env",
		key: "name",
		value: &["value"],
	},
	KeyedList {
		name: "volumeMounts",
		key: "mountPath",
		value: &["name"],
	},
];

const VOLUMES: KeyedList = KeyedList {
	name: "volumes",
	key: "name",
	value: &["secret", "secretName"],
};

const POD: &str = ".spec.template.spec";

/// The conflicts of applying `patch` to `live` as `manager`, as the API
/// server names them.
pub(super) fn pod_conflicts(live: &Value, patch: &Value, manager: &str) -> Vec<Value> {
	let mut causes = Vec::new();

	for entry in managed_fields(live) {
		if is_applying_manager(entry, manager) {
			continue;
		}

		let owned = &entry["fieldsV1"]["f:spec"]["f:template"]["f:spec"];
		let mut fields = container_conflicts(owned, pod(live), pod(patch));
		fields.extend(conflicting_entries(
			&VOLUMES,
			POD,
			owned,
			pod(live),
			pod(patch),
		));
		causes.extend(fields.iter().map(|field| field_conflict(entry, field)));
	}

	causes
}

fn pod(deployment: &Value) -> &Value {
	&deployment["spec"]["template"]["spec"]
}

fn container_conflicts(owned: &Value, live: &Value, released: &Value) -> Vec<String> {
	let (live, released) = (&live["containers"][0], &released["containers"][0]);
	let name = &released["name"];
	let path = format!("{POD}.containers[name={name}]");
	let owned = &owned["f:containers"][format!("k:{{\"name\":{name}}}")];
	let mut fields = Vec::new();

	if !owned["f:image"].is_null() && live["image"] != released["image"] {
		fields.push(format!("{path}.image"));
	}

	for list in &CONTAINER_LISTS {
		fields.extend(conflicting_entries(list, &path, owned, live, released));
	}

	fields
}

fn conflicting_entries(
	list: &KeyedList,
	path: &str,
	owned: &Value,
	live: &Value,
	released: &Value,
) -> Vec<String> {
	let KeyedList { name, key, value } = list;
	let owned = &owned[format!("f:{name}")];
	let mut entries = Vec::new();

	for item in items(released, name) {
		let id = &item[key];
		let owned = value
			.iter()
			.fold(&owned[format!("k:{{\"{key}\":{id}}}")], |owned, field| {
				&owned[format!("f:{field}")]
			});
		let wanted = at(item, value);
		let same = |live: &Value| live[key] == *id && at(live, value) == wanted;

		// What the release doesn't set can't be in conflict.
		if !wanted.is_null() && !owned.is_null() && !items(live, name).iter().any(same) {
			entries.push(format!("{path}.{name}[{key}={id}].{}", value.join(".")));
		}
	}

	entries
}

fn at<'a>(item: &'a Value, path: &[&str]) -> &'a Value {
	path.iter().fold(item, |item, field| &item[field])
}

fn items<'a>(parent: &'a Value, list: &str) -> &'a [Value] {
	parent[list]
		.as_array()
		.map(Vec::as_slice)
		.unwrap_or_default()
}
