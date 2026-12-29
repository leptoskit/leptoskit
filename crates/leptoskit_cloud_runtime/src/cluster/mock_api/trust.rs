//! In-memory field ownership conflicts and transfers for the managed Postgres
//! trust bundle in the loopback mock API.

use serde_json::Value;
use serde_json::json;

use super::deployment::PatchContext;
use crate::kubernetes::POSTGRES_CA_VARIABLE;

/// Whether `patch` applies any platform-style `PGSSLROOTCERT` variable.
pub(super) fn patch_has_postgres_trust(patch: &Value) -> bool {
	let Some(pod) = patch.pointer("/spec/template/spec") else {
		return false;
	};

	list_items(pod, "containers").iter().any(|container| {
		list_items(container, "env")
			.iter()
			.any(|env| env["name"] == POSTGRES_CA_VARIABLE)
	})
}

/// Every conflict a scripted or generated release apply reports.
pub(super) fn apply_conflicts(
	live: &Value,
	patch: &Value,
	context: &PatchContext,
	scripted_causes: Option<&[Value]>,
) -> Vec<Value> {
	if !context.apply {
		return Vec::new();
	}

	let trust_patch = patch_has_postgres_trust(patch);
	let replica_scripted = (!trust_patch).then_some(scripted_causes).flatten();
	let mut causes = super::deployment::replica_conflicts(live, context, replica_scripted);

	if trust_patch {
		let trust_causes = scripted_causes.map_or_else(
			|| trust_bundle_conflicts(live, patch, &context.manager),
			<[Value]>::to_vec,
		);
		causes.extend(trust_causes);
	}

	causes
}

/// Lists each field another manager owns on the trust bundle and has set to
/// a value that differs from `patch`.
pub(super) fn trust_bundle_conflicts(live: &Value, patch: &Value, manager: &str) -> Vec<Value> {
	let Some(patch_pod) = patch.pointer("/spec/template/spec") else {
		return Vec::new();
	};
	let Some(live_pod) = live.pointer("/spec/template/spec") else {
		return Vec::new();
	};
	let mut causes = Vec::new();

	for entry in super::deployment::managed_fields(live) {
		if super::deployment::is_applying_manager(entry, manager) {
			continue;
		}

		let fields = entry_trust_conflicts(entry, live_pod, patch_pod);

		for field in fields {
			causes.push(super::deployment::field_conflict(entry, &field));
		}
	}

	causes
}

fn entry_trust_conflicts(entry: &Value, live_pod: &Value, patch_pod: &Value) -> Vec<String> {
	let mut fields = Vec::new();

	for container in list_items(patch_pod, "containers") {
		let Some(container_name) = container["name"].as_str() else {
			continue;
		};
		let Some(live_container) = list_items(live_pod, "containers")
			.iter()
			.find(|candidate| candidate["name"].as_str() == Some(container_name))
		else {
			continue;
		};

		fields.extend(container_trust_conflicts(
			entry,
			live_container,
			container,
			container_name,
		));
	}

	for volume in list_items(patch_pod, "volumes") {
		let Some(volume_name) = volume["name"].as_str() else {
			continue;
		};
		let Some(live_volume) = list_items(live_pod, "volumes")
			.iter()
			.find(|candidate| candidate["name"].as_str() == Some(volume_name))
		else {
			continue;
		};

		fields.extend(volume_trust_conflicts(
			entry,
			live_volume,
			volume,
			volume_name,
		));
	}

	fields
}

fn container_trust_conflicts(
	entry: &Value,
	live: &Value,
	patch: &Value,
	container: &str,
) -> Vec<String> {
	let mut fields = env_trust_conflicts(entry, live, patch, container);
	let live_mounts = list_items(live, "volumeMounts");

	for mount in list_items(patch, "volumeMounts") {
		let Some(mount_path) = mount["mountPath"].as_str() else {
			continue;
		};
		let Some(live_mount) = live_mounts
			.iter()
			.find(|candidate| candidate["mountPath"].as_str() == Some(mount_path))
		else {
			continue;
		};

		fields.extend(mount_field_conflicts(
			entry, live_mount, mount, container, mount_path,
		));
	}

	fields
}

fn env_trust_conflicts(entry: &Value, live: &Value, patch: &Value, container: &str) -> Vec<String> {
	let Some(patch_variable) = list_items(patch, "env")
		.iter()
		.find(|env| env["name"] == POSTGRES_CA_VARIABLE)
	else {
		return Vec::new();
	};
	let Some(live_value) = list_items(live, "env")
		.iter()
		.find(|env| env["name"] == POSTGRES_CA_VARIABLE)
		.and_then(|env| env.get("value"))
	else {
		return Vec::new();
	};

	if patch_variable.get("value") == Some(live_value)
		|| !entry_owns(entry, &env_tokens(container, "value"))
	{
		return Vec::new();
	}

	vec![format!(
		".spec.template.spec.containers[name={}].env[name={}].value",
		quoted(container),
		quoted(POSTGRES_CA_VARIABLE)
	)]
}

fn mount_field_conflicts(
	entry: &Value,
	live: &Value,
	patch: &Value,
	container: &str,
	mount_path: &str,
) -> Vec<String> {
	let mut fields = Vec::new();

	for field in ["name", "readOnly"] {
		if patch.get(field) == live.get(field) {
			continue;
		}

		let tokens = container_tokens(
			container,
			&[
				"f:volumeMounts".to_owned(),
				key_token("mountPath", mount_path),
				format!("f:{field}"),
			],
		);

		if entry_owns(entry, &tokens) {
			fields.push(format!(
				".spec.template.spec.containers[name={}].volumeMounts[mountPath={}].{field}",
				quoted(container),
				quoted(mount_path)
			));
		}
	}

	fields
}

fn volume_trust_conflicts(entry: &Value, live: &Value, patch: &Value, volume: &str) -> Vec<String> {
	let mut fields = Vec::new();

	if patch.pointer("/secret/secretName") != live.pointer("/secret/secretName") {
		let tokens = volume_tokens(volume, &["f:secret".to_owned(), "f:secretName".to_owned()]);

		if entry_owns(entry, &tokens) {
			fields.push(format!(
				".spec.template.spec.volumes[name={}].secret.secretName",
				quoted(volume)
			));
		}
	}

	if patch.pointer("/secret/items") != live.pointer("/secret/items") {
		let tokens = volume_tokens(volume, &["f:secret".to_owned(), "f:items".to_owned()]);

		if entry_owns(entry, &tokens) {
			fields.push(format!(
				".spec.template.spec.volumes[name={}].secret.items",
				quoted(volume)
			));
		}
	}

	fields
}

/// Moves ownership of the patched trust bundle fields to the applying manager
/// and drops managers that owned nothing else.
pub(super) fn transfer_trust_ownership(live: &mut Value, patch: &Value, manager: &str) {
	if !patch_has_postgres_trust(patch) {
		return;
	}

	let paths = trust_ownership_paths(patch);

	if paths.is_empty() {
		return;
	}

	remove_ownership_from_others(live, &paths, manager);
	add_ownership_to_applying(live, &paths, manager);
}

fn trust_ownership_paths(patch: &Value) -> Vec<Vec<String>> {
	let Some(pod) = patch.pointer("/spec/template/spec") else {
		return Vec::new();
	};
	let mut paths = Vec::new();

	for container in list_items(pod, "containers") {
		let Some(container_name) = container["name"].as_str() else {
			continue;
		};

		paths.extend(container_ownership_paths(container, container_name));
	}

	for volume in list_items(pod, "volumes") {
		if let Some(volume_name) = volume["name"].as_str() {
			paths.push(volume_tokens(volume_name, &[]));
		}
	}

	paths
}

fn container_ownership_paths(container: &Value, container_name: &str) -> Vec<Vec<String>> {
	let mut paths = Vec::new();

	if list_items(container, "env")
		.iter()
		.any(|env| env["name"] == POSTGRES_CA_VARIABLE)
	{
		paths.push(container_tokens(
			container_name,
			&["f:env".to_owned(), key_token("name", POSTGRES_CA_VARIABLE)],
		));
	}

	for mount in list_items(container, "volumeMounts") {
		if let Some(mount_path) = mount["mountPath"].as_str() {
			paths.push(container_tokens(
				container_name,
				&[
					"f:volumeMounts".to_owned(),
					key_token("mountPath", mount_path),
				],
			));
		}
	}

	paths
}

fn remove_ownership_from_others(live: &mut Value, paths: &[Vec<String>], manager: &str) {
	let entries = super::deployment::managed_fields_mut(live);

	for entry in entries
		.iter_mut()
		.filter(|entry| !super::deployment::is_applying_manager(entry, manager))
	{
		for path in paths {
			remove_token_path(&mut entry["fieldsV1"], path);
		}
	}

	super::deployment::drop_empty_managers(entries);
}

fn add_ownership_to_applying(live: &mut Value, paths: &[Vec<String>], manager: &str) {
	let entries = super::deployment::managed_fields_mut(live);

	if let Some(entry) = entries
		.iter_mut()
		.find(|entry| super::deployment::is_applying_manager(entry, manager))
	{
		if !entry["fieldsV1"].is_object() {
			entry["fieldsV1"] = json!({});
		}

		for path in paths {
			set_token_path(&mut entry["fieldsV1"], path);
		}

		return;
	}

	let mut fields = json!({});

	for path in paths {
		set_token_path(&mut fields, path);
	}

	entries.push(json!({
		"manager": manager,
		"operation": "Apply",
		"apiVersion": "apps/v1",
		"fieldsType": "FieldsV1",
		"fieldsV1": fields
	}));
}

fn list_items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
	value
		.get(key)
		.and_then(Value::as_array)
		.map(Vec::as_slice)
		.unwrap_or_default()
}

fn quoted(value: &str) -> String {
	serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
}

fn key_token(key: &str, value: &str) -> String {
	let mut map = serde_json::Map::new();
	map.insert(key.to_owned(), Value::String(value.to_owned()));
	format!("k:{}", Value::Object(map))
}

fn container_tokens(container: &str, suffix: &[String]) -> Vec<String> {
	let mut tokens: Vec<String> = vec![
		"f:spec".to_owned(),
		"f:template".to_owned(),
		"f:spec".to_owned(),
		"f:containers".to_owned(),
		key_token("name", container),
	];
	tokens.extend(suffix.iter().cloned());
	tokens
}

fn env_tokens(container: &str, field: &str) -> Vec<String> {
	container_tokens(
		container,
		&[
			"f:env".to_owned(),
			key_token("name", POSTGRES_CA_VARIABLE),
			format!("f:{field}"),
		],
	)
}

fn volume_tokens(volume: &str, suffix: &[String]) -> Vec<String> {
	let mut tokens = vec![
		"f:spec".to_owned(),
		"f:template".to_owned(),
		"f:spec".to_owned(),
		"f:volumes".to_owned(),
		key_token("name", volume),
	];
	tokens.extend(suffix.iter().cloned());
	tokens
}

fn entry_owns(entry: &Value, tokens: &[String]) -> bool {
	let mut node = &entry["fieldsV1"];

	for (index, token) in tokens.iter().enumerate() {
		if index > 0 && node.as_object().is_some_and(serde_json::Map::is_empty) {
			return true;
		}

		let Some(next) = node.as_object().and_then(|object| object.get(token)) else {
			return false;
		};

		node = next;
	}

	node.is_object()
}

fn remove_token_path(node: &mut Value, path: &[String]) -> bool {
	let Some(path_first) = path.first() else {
		return false;
	};
	let Some(map) = node.as_object_mut() else {
		return false;
	};

	if path.len() == 1 {
		map.remove(path_first);

		return map.is_empty();
	}

	let Some(child) = map.get_mut(path_first) else {
		return false;
	};

	if remove_token_path(child, &path[1..]) {
		map.remove(path_first);
	}

	map.is_empty()
}

fn set_token_path(node: &mut Value, path: &[String]) {
	let Some(path_first) = path.first() else {
		return;
	};

	if !node.is_object() {
		*node = json!({});
	}

	let Some(map) = node.as_object_mut() else {
		return;
	};

	if path.len() == 1 {
		map.entry(path_first.clone()).or_insert_with(|| json!({}));

		return;
	}

	let child = map.entry(path_first.clone()).or_insert_with(|| json!({}));

	if !child.is_object() {
		*child = json!({});
	}

	set_token_path(child, &path[1..]);
}
