//! In-memory Deployment apply and merge semantics for the loopback mock API.

use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::http::Uri;
use axum::response::IntoResponse;
use axum::response::Response;
use serde_json::Value;
use serde_json::json;

use super::super::fixtures::deployment;
use super::Scaler;
use super::Script;
use super::owned::container_conflicts;

const DEFAULT_REPLICAS: i64 = 1;

pub(super) fn deployment_item_name(path: &str) -> Option<&str> {
	let rest = path
		.strip_prefix("/apis/apps/v1/namespaces/")?
		.split_once("/deployments/")?
		.1;

	(!rest.is_empty() && !rest.contains('/')).then_some(rest)
}

pub(super) fn get_live_deployment(script: &Script, name: &str) -> Option<Value> {
	let mut live = script
		.live_deployments
		.as_ref()?
		.iter()
		.find(|deployment| deployment["metadata"]["name"] == name)?
		.clone();

	if let Some(resource_version) = &script.stale_get_resource_version {
		live["metadata"]["resourceVersion"] = json!(resource_version);
	}

	Some(live)
}

pub(super) fn deployment_list_items(script: &mut Script) -> Vec<Value> {
	script.polls += 1;

	if let Some(items) = list_live_deployments(script) {
		return items;
	}

	let mut only = serde_json::to_value(deployment()).expect("deployment fixture");

	match script.scaler {
		Some(Scaler::Works) => {
			only["spec"]["replicas"] = json!(script.minimums().last().copied().unwrap_or(0));
		}
		Some(Scaler::Down) => only["spec"]["replicas"] = json!(0),
		None => {}
	}

	vec![only]
}

fn list_live_deployments(script: &Script) -> Option<Vec<Value>> {
	let live = script.live_deployments.as_ref()?;
	let mut items = live.clone();

	if let Some(resource_version) = &script.stale_list_resource_version {
		for item in &mut items {
			item["metadata"]["resourceVersion"] = json!(resource_version);
		}
	}

	Some(items)
}

pub(super) fn replica_set_list_items(
	script: &Script,
	base: &Value,
	ready: bool,
) -> Option<Vec<Value>> {
	let live = script.live_deployments.as_ref()?;
	let items = live
		.iter()
		.map(|deployment| live_replica_set(deployment, base, ready))
		.collect();

	Some(items)
}

fn live_replica_set(deployment: &Value, base: &Value, ready: bool) -> Value {
	let desired = deployment
		.pointer("/spec/replicas")
		.and_then(Value::as_i64)
		.unwrap_or(DEFAULT_REPLICAS)
		.max(0);
	let available = desired * i64::from(ready);
	let mut replica_set = base.clone();

	if let Some(template) = deployment.pointer("/spec/template") {
		replica_set["spec"]["template"] = template.clone();
	}

	replica_set["status"]["replicas"] = json!(desired);
	replica_set["status"]["availableReplicas"] = json!(available);
	replica_set
}

struct PatchContext {
	apply: bool,
	manager: String,
	force: bool,
	patch_replicas: Option<i64>,
	live_replicas: i64,
}

impl PatchContext {
	fn from_request(uri: &Uri, headers: &HeaderMap, patch: &Value, live: &Value) -> Self {
		Self {
			apply: is_apply_patch(headers),
			manager: query_param(uri, "fieldManager").unwrap_or_else(|| "unknown".to_owned()),
			force: query_param(uri, "force").as_deref() == Some("true"),
			patch_replicas: patch.pointer("/spec/replicas").and_then(Value::as_i64),
			live_replicas: live
				.pointer("/spec/replicas")
				.and_then(Value::as_i64)
				.unwrap_or(DEFAULT_REPLICAS),
		}
	}

	fn changes_replicas(&self) -> bool {
		self.patch_replicas
			.is_some_and(|replicas| replicas != self.live_replicas)
	}
}

pub(super) fn patch_live_deployment(
	script: &mut Script,
	name: &str,
	uri: &Uri,
	headers: &HeaderMap,
	patch: &Value,
) -> Response {
	let conflict_causes = script.conflict_causes.clone();
	let Some(live) = live_deployment_mut(script, name) else {
		return not_found(name);
	};

	if has_stale_resource_version(live, patch) {
		return precondition_conflict(name);
	}

	let context = PatchContext::from_request(uri, headers, patch, live);

	if context.apply && !context.force {
		let causes = container_conflicts(live, patch, &context.manager);

		if !causes.is_empty() {
			return apply_conflict(name, causes);
		}
	}

	if let Some(response) = resolve_apply_replica_conflict(live, name, &context, conflict_causes) {
		return response;
	}

	record_replica_ownership(live, &context);
	merge_live_patch(live, patch);
	bump_resource_version(live);
	axum::Json(live.clone()).into_response()
}

fn live_deployment_mut<'a>(script: &'a mut Script, name: &str) -> Option<&'a mut Value> {
	script
		.live_deployments
		.as_mut()?
		.iter_mut()
		.find(|deployment| deployment["metadata"]["name"] == name)
}

fn has_stale_resource_version(live: &Value, patch: &Value) -> bool {
	let Some(requested) = patch
		.pointer("/metadata/resourceVersion")
		.and_then(Value::as_str)
	else {
		return false;
	};

	live.pointer("/metadata/resourceVersion")
		.and_then(Value::as_str)
		!= Some(requested)
}

fn resolve_apply_replica_conflict(
	live: &mut Value,
	name: &str,
	context: &PatchContext,
	conflict_causes: Option<Vec<Value>>,
) -> Option<Response> {
	if !context.apply || !context.changes_replicas() {
		return None;
	}

	let other_owners: Vec<Value> = managed_fields(live)
		.iter()
		.filter(|entry| owns_replicas(entry) && !is_applying_manager(entry, &context.manager))
		.cloned()
		.collect();

	if other_owners.is_empty() {
		return None;
	}

	if !context.force {
		let causes =
			conflict_causes.unwrap_or_else(|| other_owners.iter().map(conflict_cause).collect());

		return Some(apply_conflict(name, causes));
	}

	let entries = managed_fields_mut(live);

	for entry in entries
		.iter_mut()
		.filter(|entry| !is_applying_manager(entry, &context.manager))
	{
		remove_replicas_ownership(entry);
	}

	drop_empty_managers(entries);
	None
}

fn record_replica_ownership(live: &mut Value, context: &PatchContext) {
	let Some(replicas) = context.patch_replicas else {
		return;
	};

	if context.apply {
		set_apply_replicas_owner(live, &context.manager);
	} else if replicas != context.live_replicas {
		set_update_replicas_owner(live, &context.manager);
	}
}

fn merge_live_patch(live: &mut Value, patch: &Value) {
	if let Some(spec) = patch.get("spec") {
		merge_value(&mut live["spec"], spec);
	}

	if let Some(labels) = patch.pointer("/metadata/labels") {
		merge_value(&mut live["metadata"]["labels"], labels);
	}
}

fn bump_resource_version(live: &mut Value) {
	let next_version = live
		.pointer("/metadata/resourceVersion")
		.and_then(Value::as_str)
		.and_then(|version| version.parse::<u64>().ok())
		.unwrap_or(0)
		+ 1;
	live["metadata"]["resourceVersion"] = json!(next_version.to_string());
}

struct FailureStatus<'a> {
	name: &'a str,
	status: StatusCode,
	reason: &'a str,
	message: &'a str,
	causes: Option<Vec<Value>>,
}

fn not_found(name: &str) -> Response {
	deployment_failure(FailureStatus {
		name,
		status: StatusCode::NOT_FOUND,
		reason: "NotFound",
		message: "deployments.apps not found",
		causes: None,
	})
}

fn precondition_conflict(name: &str) -> Response {
	conflict(
		name,
		"the object has been modified; please apply your changes to the latest version and try again",
		None,
	)
}

pub(super) fn apply_conflict(name: &str, causes: Vec<Value>) -> Response {
	conflict(
		name,
		"Apply failed with conflict: .spec.replicas",
		Some(causes),
	)
}

fn conflict(name: &str, message: &str, causes: Option<Vec<Value>>) -> Response {
	deployment_failure(FailureStatus {
		name,
		status: StatusCode::CONFLICT,
		reason: "Conflict",
		message,
		causes,
	})
}

fn deployment_failure(failure: FailureStatus<'_>) -> Response {
	let code = failure.status.as_u16();
	let mut details = json!({
		"name": failure.name,
		"group": "apps",
		"kind": "deployments"
	});

	if let Some(causes) = failure.causes {
		details["causes"] = json!(causes);
	}

	let body = json!({
		"kind": "Status",
		"apiVersion": "v1",
		"status": "Failure",
		"message": failure.message,
		"reason": failure.reason,
		"code": code,
		"details": details
	});
	(failure.status, axum::Json(body)).into_response()
}

fn is_apply_patch(headers: &HeaderMap) -> bool {
	headers
		.get("content-type")
		.and_then(|value| value.to_str().ok())
		.is_some_and(|content_type| content_type.starts_with("application/apply-patch+yaml"))
}

fn query_param(uri: &Uri, key: &str) -> Option<String> {
	uri.query()?.split('&').find_map(|pair| {
		let (name, value) = pair.split_once('=')?;

		(name == key).then(|| value.to_owned())
	})
}

pub(super) fn managed_fields(live: &Value) -> &[Value] {
	live["metadata"]["managedFields"]
		.as_array()
		.map(Vec::as_slice)
		.unwrap_or_default()
}

fn managed_fields_mut(live: &mut Value) -> &mut Vec<Value> {
	live["metadata"]["managedFields"]
		.as_array_mut()
		.expect("managedFields array")
}

fn owns_replicas(entry: &Value) -> bool {
	entry.pointer("/fieldsV1/f:spec/f:replicas").is_some()
}

pub(super) fn is_applying_manager(entry: &Value, manager: &str) -> bool {
	entry_matches(entry, manager, "Apply")
}

fn is_updating_manager(entry: &Value, manager: &str) -> bool {
	entry_matches(entry, manager, "Update")
}

fn entry_matches(entry: &Value, manager: &str, operation: &str) -> bool {
	entry["manager"] == manager
		&& entry["operation"] == operation
		&& entry
			.get("subresource")
			.and_then(Value::as_str)
			.is_none_or(str::is_empty)
}

fn remove_replicas_ownership(entry: &mut Value) {
	let Some(fields) = entry.get_mut("fieldsV1").and_then(Value::as_object_mut) else {
		return;
	};
	let Some(spec) = fields.get_mut("f:spec").and_then(Value::as_object_mut) else {
		return;
	};

	spec.remove("f:replicas");

	if spec.is_empty() {
		fields.remove("f:spec");
	}
}

fn drop_empty_managers(entries: &mut Vec<Value>) {
	entries.retain(|entry| {
		entry
			.get("fieldsV1")
			.and_then(Value::as_object)
			.is_some_and(|fields| !fields.is_empty())
	});
}

fn add_replicas_field(entry: &mut Value) {
	let fields = entry["fieldsV1"].as_object_mut().expect("fieldsV1 object");
	let spec = fields.entry("f:spec").or_insert_with(|| json!({}));

	spec["f:replicas"] = json!({});
}

fn push_replica_owner(entries: &mut Vec<Value>, manager: &str, operation: &str) {
	entries.push(json!({
		"manager": manager,
		"operation": operation,
		"apiVersion": "apps/v1",
		"fieldsType": "FieldsV1",
		"fieldsV1": {"f:spec": {"f:replicas": {}}}
	}));
}

fn set_apply_replicas_owner(live: &mut Value, manager: &str) {
	let entries = managed_fields_mut(live);

	if let Some(entry) = entries
		.iter_mut()
		.find(|entry| is_applying_manager(entry, manager))
	{
		add_replicas_field(entry);

		return;
	}

	push_replica_owner(entries, manager, "Apply");
}

fn set_update_replicas_owner(live: &mut Value, manager: &str) {
	let entries = managed_fields_mut(live);

	for entry in entries.iter_mut() {
		remove_replicas_ownership(entry);
	}

	drop_empty_managers(&mut *entries);

	if let Some(entry) = entries
		.iter_mut()
		.find(|entry| is_updating_manager(entry, manager))
	{
		add_replicas_field(entry);

		return;
	}

	push_replica_owner(entries, manager, "Update");
}

fn merge_value(target: &mut Value, patch: &Value) {
	match (target, patch) {
		(Value::Object(target), Value::Object(patch)) => {
			for (key, value) in patch {
				merge_object_entry(target, key, value);
			}
		}
		(Value::Array(target), Value::Array(patch)) if patch.iter().all(is_keyed) => {
			merge_keyed(target, patch);
		}
		(target, patch) => *target = patch.clone(),
	}
}

fn list_key(item: &Value) -> Option<&Value> {
	item.get("mountPath").or_else(|| item.get("name"))
}

fn is_keyed(item: &Value) -> bool {
	list_key(item).is_some()
}

/// Merges lists whose entries have a key of their own by it.
fn merge_keyed(target: &mut Vec<Value>, patch: &[Value]) {
	for item in patch {
		let existing = target
			.iter_mut()
			.find(|existing| list_key(existing) == list_key(item));

		match existing {
			Some(existing) => merge_value(existing, item),
			None => target.push(item.clone()),
		}
	}
}

fn merge_object_entry(target: &mut serde_json::Map<String, Value>, key: &str, patch: &Value) {
	if patch.is_null() {
		target.remove(key);

		return;
	}

	merge_value(
		target.entry(key.to_owned()).or_insert_with(|| json!({})),
		patch,
	);
}

fn conflict_cause(entry: &Value) -> Value {
	field_conflict(entry, ".spec.replicas")
}

pub(super) fn field_conflict(entry: &Value, field: &str) -> Value {
	let manager = entry["manager"].as_str().unwrap_or("unknown");
	let subresource = entry
		.get("subresource")
		.and_then(Value::as_str)
		.filter(|value| !value.is_empty());

	let message = match subresource {
		Some(subresource) => format!(
			"conflict with {manager:?} with subresource {subresource:?} using apps/v1 at 2026-01-01T00:00:00Z"
		),
		None => format!("conflict with {manager:?} using apps/v1 at 2026-01-01T00:00:00Z"),
	};

	json!({
		"reason": "FieldManagerConflict",
		"message": message,
		"field": field
	})
}
