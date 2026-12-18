use std::sync::Arc;
use std::sync::Mutex;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::Uri;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::any;
use serde_json::Value;
use serde_json::json;

use super::*;

fn fixture() -> ReleaseSpec {
	serde_json::from_value(json!({
		"environment": {
			"organization":{"slug":"org","id":"00000000-0000-0000-0000-000000000001"},
			"project":{"slug":"app","id":"00000000-0000-0000-0000-000000000002"},
			"environment":{"slug":"test","id":"00000000-0000-0000-0000-000000000003"}
		},"deployment":1,
		"processes":[{"name":"app","kind":"app","image":{"repository":"example.invalid/app","digest":format!("sha256:{}", "a".repeat(64))},"command":[],"args":[],"port":8080,"probes":{"ready":"/","live":"/"},"env":{},"secret_env":{"TOKEN":"token"},"resources":{"cpu_request_millis":100,"cpu_limit_millis":500,"memory_mib":128},"scale":{"min":1,"max":1,"sleep":false},"volumes":[]}],
		"routes":[],"policy":{"runtime_class":null,"egress":"none","quota":{"cpu_millis":1000,"memory_mib":256,"pods":2,"storage_gib":0},"database":null}
	})).unwrap()
}

fn deployment() -> Deployment {
	serde_json::from_value(json!({"metadata":{"name":"app","uid":"deployment","generation":2,"annotations":{"deployment.kubernetes.io/revision":"2"}},"spec":{"replicas":1,"selector":{"matchLabels":{"app":"app"}},"template":{"metadata":{"labels":{"app":"app"}},"spec":{"containers":[{"name":"app","image":"app@sha256:a"}]}}},"status":{"observedGeneration":2}})).unwrap()
}

fn set(ready: bool) -> ReplicaSet {
	let mut set: ReplicaSet = serde_json::from_value(json!({"metadata":{"name":"app-new","uid":"set","ownerReferences":[{"apiVersion":"apps/v1","kind":"Deployment","name":"app","uid":"deployment"}],"annotations":{"deployment.kubernetes.io/revision":"2"}},"spec":{"replicas":1,"selector":{"matchLabels":{"app":"app"}}},"status":{"replicas":1,"availableReplicas":i32::from(ready)}})).unwrap();
	set.spec.as_mut().unwrap().template = Some(deployment().spec.unwrap().template);
	set
}

fn pod(reason: Option<&str>) -> Pod {
	let mut value = json!({"metadata":{"name":"app-pod","labels":{"app.kubernetes.io/name":"app",MANAGED:OWNER},"ownerReferences":[{"apiVersion":"apps/v1","kind":"ReplicaSet","name":"app-new","uid":"set"}]},"status":{"containerStatuses":[{"name":"app","image":"app","imageID":"containerd://sha256:abc","ready":true,"restartCount":3,"state":{"running":{"startedAt":"2026-01-01T00:00:00Z"}},"lastState":{"terminated":{"exitCode":137,"reason":"OOMKilled","finishedAt":"2026-01-01T00:00:00Z"}}}]}});

	if let Some(reason) = reason {
		if matches!(reason, "Unschedulable" | "ReadinessProbeFailed") {
			value["status"]["conditions"] = json!([{"type":if reason=="Unschedulable" {"PodScheduled"} else {"Ready"},"status":"False","reason":reason,"message":"precise diagnostic"}]);
		} else {
			value["status"]["containerStatuses"][0]["state"] =
				json!({"waiting":{"reason":reason,"message":"container start failed"}});
		}
	}

	serde_json::from_value(value).unwrap()
}

fn managed_entry(
	manager: &str,
	operation: &str,
	subresource: Option<&str>,
	fields: Value,
) -> Value {
	let mut entry = json!({
		"manager": manager,
		"operation": operation,
		"apiVersion": "apps/v1",
		"fieldsType": "FieldsV1",
	});
	entry["fieldsV1"] = fields;

	if let Some(subresource) = subresource {
		entry["subresource"] = json!(subresource);
	}

	entry
}

fn runtime_apply_fields() -> Value {
	json!({"f:spec":{"f:selector":{},"f:template":{}},"f:metadata":{"f:labels":{}}})
}

fn runtime_apply_managed() -> Value {
	managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields())
}

fn runtime_apply_with_replicas_managed() -> Value {
	managed_entry(
		FIELD_MANAGER,
		"Apply",
		None,
		json!({"f:spec":{"f:replicas":{},"f:selector":{},"f:template":{}},"f:metadata":{"f:labels":{}}}),
	)
}

fn replicas_fields() -> Value {
	json!({"f:spec":{"f:replicas":{}}})
}

fn replica_owner(manager: &str, operation: &str, subresource: Option<&str>) -> Value {
	managed_entry(manager, operation, subresource, replicas_fields())
}

fn legacy_replicas_managed() -> Value {
	replica_owner("kube", "Update", None)
}

fn scale_replicas_managed() -> Value {
	replica_owner("kube-controller-manager", "Update", Some("scale"))
}

fn status_managed() -> Value {
	managed_entry(
		"kube-controller-manager",
		"Update",
		Some("status"),
		json!({"f:status":{}}),
	)
}

fn live_deployment(replicas: i64, managed_fields: Vec<Value>) -> Value {
	let mut value = serde_json::to_value(deployment()).unwrap();

	value["metadata"]["namespace"] = json!(fixture().environment.namespace());
	value["metadata"]["resourceVersion"] = json!("1");
	value["metadata"]["labels"] = json!({MANAGED: OWNER});
	value["metadata"]["managedFields"] = Value::Array(managed_fields);
	value["spec"]["replicas"] = json!(replicas);
	value
}

fn legacy_suspended_deployment() -> Value {
	live_deployment(
		0,
		vec![
			runtime_apply_managed(),
			replica_owner("kube", "Update", None),
			status_managed(),
		],
	)
}

fn autoscaled_fixture() -> ReleaseSpec {
	let mut spec = fixture();

	spec.processes[0].scale = crate::Scale {
		min: 1,
		max: 2,
		sleep: false,
	};
	spec.policy.quota = crate::Quota::for_processes(&spec.processes);
	spec
}

#[test]
fn observations_use_current_set_pods_and_retained_oom_evidence() {
	let mut old = set(true);
	old.metadata
		.annotations
		.as_mut()
		.unwrap()
		.insert("deployment.kubernetes.io/revision".into(), "1".into());
	let actual = observe_process(
		&deployment(),
		&[old, set(false)],
		&[pod(Some("CrashLoopBackOff"))],
	);
	assert_eq!(actual.ready_replicas, 0);
	assert_eq!(actual.observed_restarts, 3);
	assert_eq!(actual.last_oom_kill, Some(1_767_225_600_000));
	assert_eq!(actual.image, "containerd://sha256:abc");
	assert!(
		matches!(actual.state, ProcessState::Failed { reason } if reason.contains("CrashLoopBackOff") && reason.contains("137"))
	);

	let actual = observe_process(&deployment(), &[set(true)], &[pod(None)]);
	assert_eq!(actual.state, ProcessState::Ready);
	let mut sleeping = deployment();
	sleeping.spec.as_mut().unwrap().replicas = Some(0);
	assert_eq!(
		observe_process(&sleeping, &[], &[]).state,
		ProcessState::Sleeping
	);
	assert_eq!(
		observe_process(&deployment(), &[set(false)], &[]).observed_restarts,
		0
	);
}

#[test]
fn old_template_and_unobserved_generation_cannot_complete_a_rollout() {
	let mut old = set(true);
	old.spec
		.as_mut()
		.unwrap()
		.template
		.as_mut()
		.unwrap()
		.spec
		.as_mut()
		.unwrap()
		.containers[0]
		.image = Some("old-image".into());
	assert_eq!(
		observe_process(&deployment(), &[old], &[pod(None)]).state,
		ProcessState::Pending
	);
	let mut deployment = deployment();
	deployment.metadata.generation = Some(3);
	assert_eq!(
		observe_process(&deployment, &[set(true)], &[pod(None)]).state,
		ProcessState::Pending
	);
}

#[test]
fn scheduler_and_readiness_conditions_are_preserved() {
	for (kind, reason) in [
		("PodScheduled", "Unschedulable"),
		("Ready", "ReadinessProbeFailed"),
	] {
		let mut pod = pod(None);
		pod.status.as_mut().unwrap().conditions = Some(
			serde_json::from_value(
				json!([{"type":kind,"status":"False","reason":reason,"message":"precise diagnostic"}]),
			)
			.unwrap(),
		);
		assert!(
			matches!(observe_process(&deployment(), &[set(false)], &[pod]).state, ProcessState::Failed { reason: actual } if actual.contains(reason) && actual.contains("precise diagnostic"))
		);
	}
}

#[test]
fn prune_uses_listed_kind_and_protects_claims_unlabelled_and_controller_owned_objects() {
	let object = |name: &str, labels: Value, owner_references: Option<Value>| {
		let mut value = json!({"metadata":{"name":name,"labels":labels}});
		if let Some(owner_references) = owner_references {
			value["metadata"]["ownerReferences"] = owner_references;
		}
		serde_json::from_value::<DynamicObject>(value).unwrap()
	};
	let managed = || json!({MANAGED:OWNER});
	let controller_owned = || {
		Some(json!([
			{"apiVersion":"keda.sh/v1alpha1","kind":"ScaledObject","name":"app","uid":"scaler"}
		]))
	};
	let desired = BTreeSet::from([("Deployment".into(), "app".into())]);

	// List items omit kind/apiVersion as the real API returns them, and each
	// call receives one homogeneous resource list.
	let services = vec![
		object("removed", managed(), None),
		object("desired-service", managed(), None),
		object("foreign-owner", json!({MANAGED:"other"}), None),
		object("unlabelled", json!({}), None),
		object("controller-owned", managed(), controller_owned()),
	];
	let services_desired = BTreeSet::from([("Service".into(), "desired-service".into())]);
	assert_eq!(
		prune_set("Service", &services, &services_desired),
		["removed"]
	);

	let deployments = vec![object("app", managed(), None)];
	assert!(prune_set("Deployment", &deployments, &desired).is_empty());

	let claims = vec![object("data", managed(), None)];
	assert!(prune_set("PersistentVolumeClaim", &claims, &desired).is_empty());

	let clusters = vec![object("database", managed(), None)];
	assert!(prune_set("Cluster", &clusters, &desired).is_empty());

	let secrets = vec![object("operator", json!({}), None)];
	assert!(prune_set("Secret", &secrets, &desired).is_empty());

	let autoscalers = vec![
		object("stale", managed(), None),
		object("child", managed(), controller_owned()),
		object("foreign", json!({MANAGED:"other"}), None),
	];
	assert_eq!(
		prune_set("HorizontalPodAutoscaler", &autoscalers, &desired),
		["stale"]
	);

	let typed = |kind: &str, name: &str| {
		serde_json::from_value::<DynamicObject>(json!({
			"apiVersion":"v1",
			"kind":kind,
			"metadata":{"name":name,"labels":{MANAGED:OWNER}}
		}))
		.unwrap()
	};
	let mixed = vec![
		typed("Service", "typed-removed"),
		typed("Deployment", "mismatch"),
	];
	assert_eq!(prune_set("Service", &mixed, &desired), ["typed-removed"]);
}

#[test]
fn errors_discard_api_bodies() {
	for (code, expected) in [
		(403, "forbidden"),
		(409, "conflict"),
		(503, "unavailable"),
		(422, "other"),
	] {
		let error = api_error(kube::Error::Api(Box::new(
			serde_json::from_value(
				json!({"code":code,"message":"secret-value","reason":"secret-value","status":"Failure"}),
			)
			.unwrap(),
		)));
		assert!(!error.to_string().contains("secret-value"));
		assert!(match expected {
			"forbidden" => matches!(error, RuntimeError::Forbidden),
			"conflict" => matches!(error, RuntimeError::Conflict),
			"unavailable" => matches!(error, RuntimeError::Unavailable),
			_ => matches!(error, RuntimeError::Other(_)),
		});
	}
}

#[test]
fn logs_are_sorted_and_bounded() {
	let line = |at_millis| LogLine {
		process: "app".into(),
		pod: Some("pod".into()),
		at_millis,
		message: "hello".into(),
	};
	let lines = bound_logs(vec![line(1), line(3), line(2)], 2, LOG_BYTES);
	assert_eq!(
		lines.iter().map(|line| line.at_millis).collect::<Vec<_>>(),
		[3, 2]
	);
	assert_eq!(bound_logs(vec![line(1)], 1, 1), []);
}

#[derive(Default)]
struct Script {
	requests: Vec<(Method, String, HeaderMap, Value)>,
	code: Option<u16>,
	reason: Option<String>,
	prune: bool,
	autoscalers: bool,
	absent: bool,
	polls: usize,
	custom_pods: Option<Vec<Value>>,
	node_stats: std::collections::BTreeMap<String, (StatusCode, Value)>,
	live_deployments: Option<Vec<Value>>,
	stale_get_resource_version: Option<String>,
	stale_list_resource_version: Option<String>,
	conflict_causes: Option<Vec<Value>>,
}

fn query_param(uri: &Uri, key: &str) -> Option<String> {
	uri.query()?.split('&').find_map(|pair| {
		let (name, value) = pair.split_once('=')?;

		(name == key).then(|| value.to_owned())
	})
}

fn deployment_item_name(path: &str) -> Option<&str> {
	let rest = path
		.strip_prefix("/apis/apps/v1/namespaces/")?
		.split_once("/deployments/")?
		.1;

	(!rest.is_empty() && !rest.contains('/')).then_some(rest)
}

fn owns_replicas(entry: &Value) -> bool {
	entry.pointer("/fieldsV1/f:spec/f:replicas").is_some()
}

fn is_applying_manager(entry: &Value, manager: &str) -> bool {
	entry["manager"] == manager
		&& entry["operation"] == "Apply"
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

fn set_apply_replicas_owner(live: &mut Value, manager: &str) {
	let entries = live["metadata"]["managedFields"]
		.as_array_mut()
		.expect("managedFields array");

	if let Some(entry) = entries
		.iter_mut()
		.find(|entry| is_applying_manager(entry, manager))
	{
		add_replicas_field(entry);
	} else {
		entries.push(json!({
			"manager": manager,
			"operation": "Apply",
			"apiVersion": "apps/v1",
			"fieldsType": "FieldsV1",
			"fieldsV1": {"f:spec": {"f:replicas": {}}},
		}));
	}
}

fn set_update_replicas_owner(live: &mut Value, manager: &str) {
	let entries = live["metadata"]["managedFields"]
		.as_array_mut()
		.expect("managedFields array");

	for entry in entries.iter_mut() {
		remove_replicas_ownership(entry);
	}
	drop_empty_managers(entries);

	if let Some(entry) = entries.iter_mut().find(|entry| {
		entry["manager"] == manager
			&& entry["operation"] == "Update"
			&& entry
				.get("subresource")
				.and_then(Value::as_str)
				.is_none_or(str::is_empty)
	}) {
		add_replicas_field(entry);
	} else {
		entries.push(json!({
			"manager": manager,
			"operation": "Update",
			"apiVersion": "apps/v1",
			"fieldsType": "FieldsV1",
			"fieldsV1": {"f:spec": {"f:replicas": {}}},
		}));
	}
}

fn merge_value(target: &mut Value, patch: &Value) {
	match (target, patch) {
		(Value::Object(target), Value::Object(patch)) => {
			for (key, value) in patch {
				if value.is_null() {
					target.remove(key);
				} else {
					merge_value(
						target.entry(key.clone()).or_insert_with(|| json!({})),
						value,
					);
				}
			}
		}
		(target, patch) => *target = patch.clone(),
	}
}

fn conflict_cause(entry: &Value) -> Value {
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
		"field": ".spec.replicas",
	})
}

fn patch_live_deployment(
	script: &mut Script,
	name: &str,
	uri: &Uri,
	headers: &HeaderMap,
	patch: &Value,
) -> Response {
	let conflict_causes = script.conflict_causes.clone();
	let status_response =
		|code: u16, reason: &str, message: &str, causes: Option<Vec<Value>>| -> Response {
			let mut details = json!({"name": name, "group": "apps", "kind": "deployments"});

			if let Some(causes) = causes {
				details["causes"] = json!(causes);
			}

			(
				StatusCode::from_u16(code).unwrap(),
				axum::Json(json!({
					"kind": "Status",
					"apiVersion": "v1",
					"status": "Failure",
					"message": message,
					"reason": reason,
					"code": code,
					"details": details,
				})),
			)
				.into_response()
		};
	let Some(live) = script.live_deployments.as_mut().and_then(|live| {
		live.iter_mut()
			.find(|deployment| deployment["metadata"]["name"] == name)
	}) else {
		return status_response(404, "NotFound", "deployments.apps not found", None);
	};

	if let Some(resource_version) = patch
		.pointer("/metadata/resourceVersion")
		.and_then(Value::as_str)
		&& live
			.pointer("/metadata/resourceVersion")
			.and_then(Value::as_str)
			!= Some(resource_version)
	{
		return status_response(
			409,
			"Conflict",
			"the object has been modified; please apply your changes to the latest version and try again",
			None,
		);
	}

	let apply = headers
		.get("content-type")
		.and_then(|value| value.to_str().ok())
		.is_some_and(|content_type| content_type.starts_with("application/apply-patch+yaml"));
	let manager = query_param(uri, "fieldManager").unwrap_or_else(|| "unknown".to_owned());
	let force = query_param(uri, "force").as_deref() == Some("true");
	let patch_replicas = patch.pointer("/spec/replicas").and_then(Value::as_i64);
	let live_replicas = live
		.pointer("/spec/replicas")
		.and_then(Value::as_i64)
		.unwrap_or(1);
	let entries = live["metadata"]["managedFields"]
		.as_array()
		.cloned()
		.unwrap_or_default();

	if apply
		&& let Some(replicas) = patch_replicas
		&& replicas != live_replicas
	{
		let other_owners: Vec<Value> = entries
			.iter()
			.filter(|entry| owns_replicas(entry) && !is_applying_manager(entry, &manager))
			.cloned()
			.collect();

		if !other_owners.is_empty() {
			if !force {
				let causes = conflict_causes
					.unwrap_or_else(|| other_owners.iter().map(conflict_cause).collect());

				return status_response(
					409,
					"Conflict",
					"Apply failed with conflict: .spec.replicas",
					Some(causes),
				);
			}
			let entries = live["metadata"]["managedFields"]
				.as_array_mut()
				.expect("managedFields array");

			for entry in entries.iter_mut() {
				if !is_applying_manager(entry, &manager) {
					remove_replicas_ownership(entry);
				}
			}
			drop_empty_managers(entries);
		}
	}

	if let Some(replicas) = patch_replicas {
		if apply {
			set_apply_replicas_owner(live, &manager);
		} else if replicas != live_replicas {
			set_update_replicas_owner(live, &manager);
		}
	}

	if let Some(spec) = patch.get("spec") {
		merge_value(&mut live["spec"], spec);
	}
	if let Some(labels) = patch.pointer("/metadata/labels") {
		merge_value(&mut live["metadata"]["labels"], labels);
	}
	let next_version = live
		.pointer("/metadata/resourceVersion")
		.and_then(Value::as_str)
		.and_then(|version| version.parse::<u64>().ok())
		.unwrap_or(0)
		+ 1;
	live["metadata"]["resourceVersion"] = json!(next_version.to_string());

	axum::Json(live.clone()).into_response()
}

async fn handler(
	State(script): State<Arc<Mutex<Script>>>,
	method: Method,
	uri: Uri,
	headers: HeaderMap,
	body: Bytes,
) -> Response {
	let mut script = script.lock().unwrap();
	let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
	script.requests.push((
		method.clone(),
		uri.to_string(),
		headers.clone(),
		value.clone(),
	));
	let response = |value: Value| axum::Json(value).into_response();

	if let Some(code) = script.code {
		return (StatusCode::from_u16(code).unwrap(), axum::Json(json!({"kind":"Status","apiVersion":"v1","status":"Failure","message":"secret-value","reason":"failure","code":code}))).into_response();
	}

	let path = uri.path();
	if let Some(name) = deployment_item_name(path) {
		if method == Method::PATCH && script.live_deployments.is_some() {
			return patch_live_deployment(&mut script, name, &uri, &headers, &value);
		}
		if method == Method::GET && script.live_deployments.is_some() {
			let Some(mut live) = script
				.live_deployments
				.as_ref()
				.and_then(|live| {
					live.iter()
						.find(|deployment| deployment["metadata"]["name"] == name)
				})
				.cloned()
			else {
				return (
					StatusCode::NOT_FOUND,
					axum::Json(json!({"kind":"Status","apiVersion":"v1","code":404,"reason":"NotFound","message":"not found","status":"Failure"})),
				)
					.into_response();
			};
			if let Some(resource_version) = &script.stale_get_resource_version {
				live["metadata"]["resourceVersion"] = json!(resource_version);
			}
			return response(live);
		}
	}

	if method == Method::PATCH {
		return response(value);
	}

	if let Some(rest) = path.strip_prefix("/api/v1/nodes/")
		&& let Some(node) = rest.strip_suffix("/proxy/stats/summary")
	{
		if let Some((status, payload)) = script.node_stats.get(node) {
			return (*status, axum::Json(payload.clone())).into_response();
		}
		return (
			StatusCode::NOT_FOUND,
			axum::Json(json!({"kind":"Status","apiVersion":"v1","code":404,"status":"Failure"})),
		)
			.into_response();
	}

	if method == Method::DELETE {
		if path.ends_with(&fixture().environment.namespace()) {
			script.absent = true;
		}

		return response(json!({"kind":"Status","apiVersion":"v1","status":"Success"}));
	}

	if path.ends_with("/log") {
		return "2026-01-01T00:00:01Z newest secret-value\n2026-01-01T00:00:00Z older\n"
			.into_response();
	}

	if path.ends_with(&fixture().environment.namespace()) {
		if script.absent {
			return (StatusCode::NOT_FOUND, axum::Json(json!({"kind":"Status","apiVersion":"v1","code":404,"reason":"NotFound","message":"gone","status":"Failure"}))).into_response();
		}
		return response(
			json!({"kind":"Namespace","apiVersion":"v1","metadata":{"name":fixture().environment.namespace()}}),
		);
	}
	let items = if path.ends_with("/deployments") {
		script.polls += 1;
		if let Some(live) = &script.live_deployments {
			let mut items = live.clone();
			if let Some(resource_version) = &script.stale_list_resource_version {
				for item in &mut items {
					item["metadata"]["resourceVersion"] = json!(resource_version);
				}
			}
			items
		} else {
			vec![serde_json::to_value(deployment()).unwrap()]
		}
	} else if path.ends_with("/replicasets") {
		let ready = script.reason.is_none() && script.polls >= 3;
		if let Some(live) = &script.live_deployments {
			live.iter()
				.map(|deployment| {
					let desired = deployment
						.pointer("/spec/replicas")
						.and_then(Value::as_i64)
						.unwrap_or(1)
						.max(0);
					let mut replica_set = serde_json::to_value(set(ready)).unwrap();
					if let Some(template) = deployment.pointer("/spec/template") {
						replica_set["spec"]["template"] = template.clone();
					}
					replica_set["status"]["replicas"] = json!(desired);
					replica_set["status"]["availableReplicas"] =
						json!(if ready { desired } else { 0 });
					replica_set
				})
				.collect()
		} else {
			vec![serde_json::to_value(set(ready)).unwrap()]
		}
	} else if path.ends_with("/pods") {
		if let Some(custom) = &script.custom_pods {
			custom.clone()
		} else {
			vec![serde_json::to_value(pod(script.reason.as_deref())).unwrap()]
		}
	} else if path.ends_with("/services") && script.prune {
		vec![
			json!({"metadata":{"name":"removed","labels":{MANAGED:OWNER}}}),
			json!({"metadata":{"name":"foreign","labels":{MANAGED:"other"}}}),
			json!({"metadata":{"name":"owned","labels":{MANAGED:OWNER},"ownerReferences":[{"apiVersion":"keda.sh/v1alpha1","kind":"ScaledObject","name":"app","uid":"scaler"}]}}),
		]
	} else if path.ends_with("/persistentvolumeclaims") && script.prune {
		vec![json!({"metadata":{"name":"data","labels":{MANAGED:OWNER}}})]
	} else if (path.ends_with("/scaledobjects") || path.ends_with("/interceptorroutes"))
		&& script.autoscalers
	{
		vec![json!({"metadata":{"name":"app","labels":{MANAGED:OWNER}}})]
	} else if path.ends_with("/horizontalpodautoscalers") && script.autoscalers {
		vec![
			json!({"metadata":{"name":"app","labels":{MANAGED:OWNER}}}),
			json!({"metadata":{"name":"foreign","labels":{MANAGED:"other"}}}),
			json!({"metadata":{"name":"owned","labels":{MANAGED:OWNER},"ownerReferences":[{"apiVersion":"keda.sh/v1alpha1","kind":"ScaledObject","name":"app","uid":"scaler"}]}}),
		]
	} else {
		vec![]
	};

	response(json!({"kind":"List","apiVersion":"v1","metadata":{},"items":items}))
}

async fn server(script: Script) -> (Cluster, Arc<Mutex<Script>>, tokio::task::JoinHandle<()>) {
	let script = Arc::new(Mutex::new(script));
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	let app = Router::new()
		.fallback(any(handler))
		.with_state(script.clone());
	let task = tokio::spawn(async move {
		axum::serve(listener, app).await.unwrap();
	});
	let mut config = Config::new(format!("http://{address}").parse().unwrap());
	config.default_retry = false;
	let client = Client::try_from(config).unwrap();

	let cluster = Cluster::new(
		client,
		ClusterProfile::platform_defaults(),
		SecretValues::new(std::collections::BTreeMap::from([(
			"token".into(),
			"secret-value".into(),
		)])),
		Duration::from_millis(700),
	)
	.unwrap();
	(cluster, script, task)
}

#[tokio::test]
async fn apply_uses_ssa_in_order_prunes_and_waits_for_new_set() {
	let (cluster, script, task) = server(Script {
		prune: true,
		..Default::default()
	})
	.await;
	cluster.apply(&fixture()).await.unwrap();
	let script = script.lock().unwrap();
	let patches: Vec<_> = script
		.requests
		.iter()
		.filter(|request| request.0 == Method::PATCH)
		.collect();
	assert!(patches[0].1.starts_with("/api/v1/namespaces/lk-"));
	let secret = patches
		.iter()
		.position(|request| request.1.contains("/secrets/"))
		.unwrap();
	let deployment = patches
		.iter()
		.position(|request| request.1.contains("/deployments/"))
		.unwrap();
	assert!(secret < deployment);

	for (method, path, headers, body) in &script.requests {
		assert!(!path.contains("secret-value"));
		assert!(!body.to_string().contains("secret-value"));

		if body["kind"] != "Secret" {
			assert!(!body.to_string().contains("c2VjcmV0LXZhbHVl"));
		}

		if *method == Method::PATCH {
			assert_eq!(headers["content-type"], "application/apply-patch+yaml");
			assert!(path.contains(&format!("fieldManager={FIELD_MANAGER}")));
		}
	}

	assert!(
		script.requests.iter().any(|request| {
			request.0 == Method::DELETE
				&& request
					.1
					.split('?')
					.next()
					.is_some_and(|path| path.ends_with("/services/removed"))
		}),
		"requests: {:?}",
		script
			.requests
			.iter()
			.map(|request| (&request.0, &request.1))
			.collect::<Vec<_>>()
	);
	assert!(
		!script.requests.iter().any(|request| {
			request.0 == Method::DELETE
				&& request.1.split('?').next().is_some_and(|path| {
					path.ends_with("/services/foreign")
						|| path.ends_with("/services/owned")
						|| path.ends_with("/persistentvolumeclaims/data")
				})
		}),
		"unrelated owners and PVCs must be preserved: {:?}",
		script
			.requests
			.iter()
			.map(|request| (&request.0, &request.1))
			.collect::<Vec<_>>()
	);

	assert!(script.polls >= 2);
	task.abort();
}

#[tokio::test]
async fn first_apply_does_not_prune_desired_objects() {
	let (cluster, script, task) = server(Script::default()).await;
	let spec = fixture();
	cluster.apply(&spec).await.unwrap();
	let script = script.lock().unwrap();
	assert!(
		!script
			.requests
			.iter()
			.any(|request| request.0 == Method::DELETE)
	);
	let kinds: Vec<_> = script
		.requests
		.iter()
		.filter(|request| request.0 == Method::PATCH)
		.map(|request| request.3["kind"].as_str().unwrap())
		.collect();
	let objects = manifests(&spec, &cluster.profile, &cluster.secrets).unwrap();
	assert_eq!(
		kinds,
		objects
			.iter()
			.map(crate::kubernetes::Object::kind)
			.collect::<Vec<_>>()
	);

	assert!(script.polls >= 3);
	task.abort();
}

#[tokio::test]
async fn status_logs_destroy_and_already_absent_destroy() {
	let (cluster, script, task) = server(Script::default()).await;
	let environment = fixture().environment;
	let observed = cluster.status(&environment).await.unwrap();
	assert_eq!(observed.processes[0].observed_restarts, 3);
	assert!(observed.processes[0].last_oom_kill.is_some());
	let logs = cluster
		.logs(
			&environment,
			&LogQuery {
				limit: Some(1),
				..Default::default()
			},
		)
		.await
		.unwrap();
	assert_eq!(logs.len(), 1);
	assert_eq!(logs[0].pod.as_deref(), Some("app-pod"));

	assert_eq!(logs[0].message, "newest [redacted]");
	cluster.destroy(&environment).await.unwrap();
	cluster.destroy(&environment).await.unwrap();
	assert_eq!(
		script
			.lock()
			.unwrap()
			.requests
			.iter()
			.filter(|request| request.0 == Method::DELETE)
			.count(),
		1
	);
	task.abort();
}

#[tokio::test]
async fn rollout_failures_name_process_and_real_reason() {
	for reason in [
		"ImagePullBackOff",
		"CrashLoopBackOff",
		"Unschedulable",
		"ReadinessProbeFailed",
	] {
		let (cluster, _, task) = server(Script {
			reason: Some(reason.into()),
			..Default::default()
		})
		.await;
		assert!(
			matches!(cluster.apply(&fixture()).await,Err(RuntimeError::NotReady { process, reason: actual }) if process=="app" && actual.contains(reason))
		);
		task.abort();
	}
}

#[tokio::test]
async fn api_outage_and_forbidden_are_typed() {
	for code in [503, 403] {
		let (cluster, _, task) = server(Script {
			code: Some(code),
			..Default::default()
		})
		.await;
		let error = cluster.apply(&fixture()).await.unwrap_err();
		assert!(matches!(
			(code, error),
			(503, RuntimeError::Unavailable) | (403, RuntimeError::Forbidden)
		));
		task.abort();
	}
}

#[tokio::test]
async fn suspend_sleep_scales_deployments_and_removes_autoscalers_while_hibernate_deletes_namespace()
 {
	let live = live_deployment(1, vec![runtime_apply_managed(), status_managed()]);
	let (cluster, script, task) = server(Script {
		autoscalers: true,
		live_deployments: Some(vec![live]),
		..Default::default()
	})
	.await;
	let environment = fixture().environment;

	// Sleep mode removes KEDA/HPA autoscalers and scales Deployments to 0,
	// without deleting the Namespace, Secrets, PVCs, or Services.
	cluster.suspend(&environment, false).await.unwrap();
	{
		let script = script.lock().unwrap();
		let requests = &script.requests;
		let deletes: Vec<&str> = requests
			.iter()
			.filter(|(method, ..)| *method == Method::DELETE)
			.map(|(_, path, ..)| path.split('?').next().unwrap_or(path.as_str()))
			.collect();
		assert!(
			deletes.iter().any(|p| p.ends_with("/scaledobjects/app")),
			"deletes: {deletes:?}"
		);
		assert!(
			deletes
				.iter()
				.any(|p| p.ends_with("/interceptorroutes/app")),
			"deletes: {deletes:?}"
		);
		assert!(
			deletes
				.iter()
				.any(|p| p.ends_with("/horizontalpodautoscalers/app")),
			"deletes: {deletes:?}"
		);
		assert!(
			!deletes.iter().any(|p| {
				p.ends_with("/horizontalpodautoscalers/foreign")
					|| p.ends_with("/horizontalpodautoscalers/owned")
			}),
			"unrelated autoscalers must be preserved: {deletes:?}"
		);
		assert!(
			!deletes
				.iter()
				.any(|p| p.ends_with(&environment.namespace())),
			"sleep must not delete namespace: {deletes:?}"
		);

		let patches: Vec<_> = requests
			.iter()
			.filter(|(method, ..)| *method == Method::PATCH)
			.collect();
		assert_eq!(patches.len(), 1);
		let (_, path, headers, body) = patches[0];
		assert!(path.contains("/deployments/app"));
		assert!(path.contains(&format!("fieldManager={SLEEP_FIELD_MANAGER}")));
		assert!(!path.contains("force=true"));
		assert_eq!(headers["content-type"], "application/merge-patch+json");
		assert_eq!(
			*body,
			json!({"metadata": {"resourceVersion": "1"}, "spec": {"replicas": 0}})
		);
		let live = &script.live_deployments.as_ref().unwrap()[0];
		assert_eq!(live["spec"]["replicas"], 0);
		assert_eq!(
			live["metadata"]["annotations"]["deployment.kubernetes.io/revision"],
			"2"
		);
	}

	// Hibernate mode deletes the namespace (and is idempotent on repeat).
	cluster.suspend(&environment, true).await.unwrap();
	cluster.suspend(&environment, true).await.unwrap();
	{
		let requests = &script.lock().unwrap().requests;
		let ns_deletes = requests
			.iter()
			.filter(|(method, path, ..)| {
				*method == Method::DELETE
					&& path
						.split('?')
						.next()
						.is_some_and(|p| p.ends_with(&environment.namespace()))
			})
			.count();
		assert_eq!(ns_deletes, 1);
	}
	task.abort();
}

fn deployment_patches(
	requests: &[(Method, String, HeaderMap, Value)],
) -> Vec<&(Method, String, HeaderMap, Value)> {
	requests
		.iter()
		.filter(|request| request.0 == Method::PATCH && request.1.contains("/deployments/app"))
		.collect()
}

fn deployment_gets(
	requests: &[(Method, String, HeaderMap, Value)],
) -> Vec<&(Method, String, HeaderMap, Value)> {
	requests
		.iter()
		.filter(|request| {
			request.0 == Method::GET
				&& request.1.starts_with("/apis/apps/v1/")
				&& request.1.contains("/deployments/app")
		})
		.collect()
}

async fn failed_application(
	live: Value,
	configure: impl FnOnce(&mut Script),
) -> (RuntimeError, Vec<(Method, String, HeaderMap, Value)>, Value) {
	let mut script = Script {
		live_deployments: Some(vec![live]),
		..Default::default()
	};
	configure(&mut script);
	let (cluster, script, task) = server(script).await;
	let error = cluster.apply(&fixture()).await.unwrap_err();
	let (requests, live) = {
		let script = script.lock().unwrap();
		(
			script.requests.clone(),
			script.live_deployments.as_ref().unwrap()[0].clone(),
		)
	};
	task.abort();
	(error, requests, live)
}

#[tokio::test]
async fn sleep_requires_resource_version_precondition_and_fails_closed() {
	// A stale listed resourceVersion fails the patch and leaves replicas up.
	let live = live_deployment(1, vec![runtime_apply_managed(), status_managed()]);
	let (cluster, script, task) = server(Script {
		live_deployments: Some(vec![live]),
		stale_list_resource_version: Some("0".into()),
		..Default::default()
	})
	.await;
	let error = cluster
		.suspend(&fixture().environment, false)
		.await
		.unwrap_err();
	assert!(matches!(error, RuntimeError::Conflict));
	{
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 1);
		assert_eq!(patches[0].3["metadata"]["resourceVersion"], "0");
		let live = &script.live_deployments.as_ref().unwrap()[0];
		assert_eq!(live["spec"]["replicas"], 1);
	}
	task.abort();

	// Missing resourceVersion metadata refuses to issue a patch at all.
	let mut live = live_deployment(1, vec![runtime_apply_managed(), status_managed()]);
	live["metadata"]
		.as_object_mut()
		.unwrap()
		.remove("resourceVersion");
	let (cluster, script, task) = server(Script {
		live_deployments: Some(vec![live]),
		..Default::default()
	})
	.await;
	let error = cluster
		.suspend(&fixture().environment, false)
		.await
		.unwrap_err();
	assert!(matches!(error, RuntimeError::Conflict));
	assert!(deployment_patches(&script.lock().unwrap().requests).is_empty());
	task.abort();
}

#[tokio::test]
async fn suspend_then_resume_keeps_pinned_deployment_replicas_owned_for_apply() {
	let live = live_deployment(
		1,
		vec![runtime_apply_with_replicas_managed(), status_managed()],
	);
	let (cluster, script, task) = server(Script {
		live_deployments: Some(vec![live]),
		..Default::default()
	})
	.await;
	let environment = fixture().environment;

	cluster.suspend(&environment, false).await.unwrap();
	{
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 1);
		let (_, path, headers, body) = patches[0];
		assert!(path.contains(&format!("fieldManager={SLEEP_FIELD_MANAGER}")));
		assert!(!path.contains("force=true"));
		assert_eq!(headers["content-type"], "application/merge-patch+json");
		assert_eq!(
			*body,
			json!({"metadata": {"resourceVersion": "1"}, "spec": {"replicas": 0}})
		);
		let live = &script.live_deployments.as_ref().unwrap()[0];
		assert_eq!(live["spec"]["replicas"], 0);
		assert_eq!(live["metadata"]["resourceVersion"], "2");
	}

	cluster.apply(&fixture()).await.unwrap();
	let script = script.lock().unwrap();
	let patches = deployment_patches(&script.requests);
	assert_eq!(patches.len(), 4);
	assert_eq!(patches[1].2["content-type"], "application/apply-patch+yaml");
	assert!(!patches[1].1.contains("force=true"));
	assert_eq!(patches[2].2["content-type"], "application/apply-patch+yaml");
	assert!(
		patches[2]
			.1
			.contains(&format!("fieldManager={FIELD_MANAGER}"))
	);
	assert!(!patches[2].1.contains("force=true"));
	assert_eq!(patches[2].3["metadata"]["resourceVersion"], "2");
	let (_, path, headers, body) = patches[3];
	assert!(path.contains(&format!("fieldManager={FIELD_MANAGER}")));
	assert!(path.contains("force=true"));
	assert_eq!(headers["content-type"], "application/apply-patch+yaml");
	assert_eq!(body["metadata"]["resourceVersion"], "2");
	assert_eq!(body["spec"]["replicas"], 1);
	assert!(body.get("status").is_none());
	assert!(body.pointer("/metadata/managedFields").is_none());
	assert!(body.pointer("/metadata/annotations").is_none());
	let live = &script.live_deployments.as_ref().unwrap()[0];
	assert_eq!(live["spec"]["replicas"], 1);
	assert_eq!(live["metadata"]["resourceVersion"], "3");
	let entries = live["metadata"]["managedFields"].as_array().unwrap();
	assert!(entries.iter().any(|entry| {
		entry["manager"] == FIELD_MANAGER && entry["operation"] == "Apply" && owns_replicas(entry)
	}));
	assert!(
		entries
			.iter()
			.all(|entry| entry["manager"] != SLEEP_FIELD_MANAGER)
	);
	assert_eq!(
		script
			.requests
			.iter()
			.filter(|request| request.1.contains("force=true"))
			.count(),
		1
	);
	task.abort();
}

#[tokio::test]
async fn autoscaled_suspend_then_resume_recovers_from_zero() {
	let live = live_deployment(
		1,
		vec![
			runtime_apply_managed(),
			scale_replicas_managed(),
			status_managed(),
		],
	);
	let (cluster, script, task) = server(Script {
		live_deployments: Some(vec![live]),
		..Default::default()
	})
	.await;
	let environment = fixture().environment;

	cluster.suspend(&environment, false).await.unwrap();
	{
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 1);
		let (_, path, headers, body) = patches[0];
		assert!(path.contains(&format!("fieldManager={SLEEP_FIELD_MANAGER}")));
		assert!(!path.contains("force=true"));
		assert_eq!(headers["content-type"], "application/merge-patch+json");
		assert_eq!(
			*body,
			json!({"metadata": {"resourceVersion": "1"}, "spec": {"replicas": 0}})
		);
		let live = &script.live_deployments.as_ref().unwrap()[0];
		assert_eq!(live["spec"]["replicas"], 0);
		assert!(
			live["metadata"]["managedFields"]
				.as_array()
				.unwrap()
				.iter()
				.all(|entry| entry.get("subresource").and_then(Value::as_str) != Some("scale"))
		);
	}

	cluster.apply(&autoscaled_fixture()).await.unwrap();
	{
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 3);
		assert_eq!(patches[1].2["content-type"], "application/apply-patch+yaml");
		assert!(
			patches[1]
				.1
				.contains(&format!("fieldManager={FIELD_MANAGER}"))
		);
		assert!(!patches[1].1.contains("force=true"));
		assert!(patches[1].3.pointer("/spec/replicas").is_none());
		let (_, path, headers, body) = patches[2];
		assert!(path.contains(&format!("fieldManager={FIELD_MANAGER}")));
		assert!(!path.contains("force=true"));
		assert_eq!(headers["content-type"], "application/merge-patch+json");
		assert_eq!(body["metadata"]["resourceVersion"], "3");
		assert_eq!(body["spec"]["replicas"], 1);
		let live = &script.live_deployments.as_ref().unwrap()[0];
		assert_eq!(live["spec"]["replicas"], 1);
		assert!(
			live["metadata"]["managedFields"]
				.as_array()
				.unwrap()
				.iter()
				.any(|entry| {
					entry["manager"] == FIELD_MANAGER
						&& entry["operation"] == "Update"
						&& owns_replicas(entry)
				})
		);
		assert!(
			script.requests.iter().any(|request| {
				request.0 == Method::PATCH && request.3["kind"] == "HorizontalPodAutoscaler"
			}),
			"autoscaled resume must reapply the HPA"
		);
	}

	// A later autoscaled scale change applies the new HPA without another
	// replica restore while the live count is above zero.
	let mut scaled = autoscaled_fixture();
	scaled.processes[0].scale = crate::Scale {
		min: 2,
		max: 3,
		sleep: false,
	};
	scaled.policy.quota = crate::Quota::for_processes(&scaled.processes);
	cluster.apply(&scaled).await.unwrap();
	let script = script.lock().unwrap();
	let patches = deployment_patches(&script.requests);
	assert_eq!(patches.len(), 4);
	assert_eq!(patches[3].2["content-type"], "application/apply-patch+yaml");
	assert!(!patches[3].1.contains("force=true"));
	assert!(patches[3].3.pointer("/spec/replicas").is_none());
	assert!(
		script.requests.iter().any(|request| {
			request.0 == Method::PATCH
				&& request.3["kind"] == "HorizontalPodAutoscaler"
				&& request.3.pointer("/spec/minReplicas") == Some(&json!(2))
				&& request.3.pointer("/spec/maxReplicas") == Some(&json!(3))
		}),
		"scale change must update the HPA"
	);
	let live = &script.live_deployments.as_ref().unwrap()[0];
	assert_eq!(live["spec"]["replicas"], 1);
	task.abort();
}

#[tokio::test]
async fn legacy_autoscaled_resume_recovers_from_zero() {
	for manager in ["kube", "unknown"] {
		let live = live_deployment(
			0,
			vec![
				runtime_apply_managed(),
				replica_owner(manager, "Update", None),
				status_managed(),
			],
		);
		let (cluster, script, task) = server(Script {
			live_deployments: Some(vec![live]),
			..Default::default()
		})
		.await;

		cluster.apply(&autoscaled_fixture()).await.unwrap();
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 2);
		assert_eq!(patches[0].2["content-type"], "application/apply-patch+yaml");
		assert!(patches[0].3.pointer("/spec/replicas").is_none());
		assert!(!patches[0].1.contains("force=true"));
		let (_, path, headers, body) = patches[1];
		assert!(path.contains(&format!("fieldManager={FIELD_MANAGER}")));
		assert!(!path.contains("force=true"));
		assert_eq!(headers["content-type"], "application/merge-patch+json");
		assert_eq!(body["metadata"]["resourceVersion"], "2");
		assert_eq!(body["spec"]["replicas"], 1);
		let live = &script.live_deployments.as_ref().unwrap()[0];
		assert_eq!(live["spec"]["replicas"], 1);
		assert!(
			live["metadata"]["managedFields"]
				.as_array()
				.unwrap()
				.iter()
				.all(|entry| entry["manager"] != manager)
		);
		assert!(
			live["metadata"]["managedFields"]
				.as_array()
				.unwrap()
				.iter()
				.any(|entry| {
					entry["manager"] == FIELD_MANAGER
						&& entry["operation"] == "Update"
						&& owns_replicas(entry)
				})
		);
		task.abort();
	}
}

#[tokio::test]
async fn legacy_suspended_deployment_resumes_once_with_guarded_replica_recovery() {
	let (cluster, script, task) = server(Script {
		live_deployments: Some(vec![legacy_suspended_deployment()]),
		..Default::default()
	})
	.await;

	cluster.apply(&fixture()).await.unwrap();
	{
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 3);
		assert!(!patches[0].1.contains("force=true"));
		assert_eq!(patches[0].2["content-type"], "application/apply-patch+yaml");
		assert!(!patches[1].1.contains("force=true"));
		assert!(
			patches[1]
				.1
				.contains(&format!("fieldManager={FIELD_MANAGER}"))
		);
		assert_eq!(patches[1].2["content-type"], "application/apply-patch+yaml");
		assert_eq!(patches[1].3["metadata"]["resourceVersion"], "1");
		let (_, path, headers, body) = patches[2];
		assert!(path.contains(&format!("fieldManager={FIELD_MANAGER}")));
		assert!(path.contains("force=true"));
		assert_eq!(headers["content-type"], "application/apply-patch+yaml");
		assert_eq!(body["metadata"]["resourceVersion"], "1");
		assert_eq!(body["spec"]["replicas"], 1);
		assert!(body.get("status").is_none());
		assert!(body.pointer("/metadata/managedFields").is_none());
		assert!(body.pointer("/metadata/annotations").is_none());
		assert_eq!(deployment_gets(&script.requests).len(), 1);
		let forced: Vec<_> = script
			.requests
			.iter()
			.filter(|request| request.1.contains("force=true"))
			.collect();
		assert_eq!(forced.len(), 1);
		let live = &script.live_deployments.as_ref().unwrap()[0];
		assert_eq!(live["spec"]["replicas"], 1);
		assert_eq!(live["metadata"]["resourceVersion"], "2");
		assert!(
			live["metadata"]["managedFields"]
				.as_array()
				.unwrap()
				.iter()
				.all(|entry| entry["manager"] != "kube")
		);
		assert!(
			live["metadata"]["managedFields"]
				.as_array()
				.unwrap()
				.iter()
				.any(|entry| {
					entry["manager"] == FIELD_MANAGER
						&& entry["operation"] == "Apply"
						&& owns_replicas(entry)
				})
		);
	}

	let mut scaled = fixture();
	scaled.processes[0].scale = crate::Scale {
		min: 2,
		max: 2,
		sleep: false,
	};
	scaled.policy.quota = crate::Quota::for_processes(&scaled.processes);
	cluster.apply(&scaled).await.unwrap();
	let script = script.lock().unwrap();
	let patches = deployment_patches(&script.requests);
	assert_eq!(patches.len(), 4);
	assert!(!patches[3].1.contains("force=true"));
	assert_eq!(patches[3].2["content-type"], "application/apply-patch+yaml");
	assert_eq!(patches[3].3["spec"]["replicas"], 2);
	let live = &script.live_deployments.as_ref().unwrap()[0];
	assert_eq!(live["spec"]["replicas"], 2);
	assert!(
		live["metadata"]["managedFields"]
			.as_array()
			.unwrap()
			.iter()
			.any(|entry| {
				entry["manager"] == FIELD_MANAGER
					&& entry["operation"] == "Apply"
					&& owns_replicas(entry)
			})
	);
	task.abort();
}

#[tokio::test]
async fn recovery_rejects_races_foreign_owners_nonzero_scale_and_unrelated_conflicts() {
	// A stale GET resourceVersion fails the retry precondition and never forces.
	let mut live = legacy_suspended_deployment();
	live["metadata"]["resourceVersion"] = json!("2");
	let (error, requests, live) = failed_application(live, |script| {
		script.stale_get_resource_version = Some("1".into());
	})
	.await;
	assert!(matches!(error, RuntimeError::Conflict));
	assert_eq!(live["spec"]["replicas"], 0);
	let patches = deployment_patches(&requests);
	assert_eq!(patches.len(), 2);
	assert!(!patches[0].1.contains("force=true"));
	assert!(!patches[1].1.contains("force=true"));
	assert_eq!(patches[1].3["metadata"]["resourceVersion"], "1");
	assert!(
		requests
			.iter()
			.all(|request| !request.1.contains("force=true"))
	);
	assert!(
		live["metadata"]["managedFields"]
			.as_array()
			.unwrap()
			.iter()
			.any(|entry| entry["manager"] == "kube" && owns_replicas(entry))
	);

	// The label must belong to this runtime.
	let mut live = legacy_suspended_deployment();
	live["metadata"]["labels"][MANAGED] = json!("foreign");
	let (error, requests, live) = failed_application(live, |_| {}).await;
	assert!(matches!(error, RuntimeError::Conflict));
	assert_eq!(live["spec"]["replicas"], 0);
	let patches = deployment_patches(&requests);
	assert_eq!(patches.len(), 1);
	assert!(!patches[0].1.contains("force=true"));

	// A controller owner is foreign ownership.
	let mut live = legacy_suspended_deployment();
	live["metadata"]["ownerReferences"] = json!([
		{"apiVersion": "apps/v1", "kind": "Deployment", "name": "other", "uid": "other"}
	]);
	let (error, requests, live) = failed_application(live, |_| {}).await;
	assert!(matches!(error, RuntimeError::Conflict));
	assert_eq!(live["spec"]["replicas"], 0);
	let patches = deployment_patches(&requests);
	assert_eq!(patches.len(), 1);
	assert!(!patches[0].1.contains("force=true"));

	// Only a deployment actually suspended at zero is recovered.
	let mut live = legacy_suspended_deployment();
	live["spec"]["replicas"] = json!(2);
	let (error, requests, live) = failed_application(live, |_| {}).await;
	assert!(matches!(error, RuntimeError::Conflict));
	assert_eq!(live["spec"]["replicas"], 2);
	let patches = deployment_patches(&requests);
	assert_eq!(patches.len(), 1);
	assert!(!patches[0].1.contains("force=true"));

	// Any conflict outside .spec.replicas is left for the operator.
	let (error, requests, live) = failed_application(legacy_suspended_deployment(), |script| {
		script.conflict_causes = Some(vec![
			json!({
				"reason": "FieldManagerConflict",
				"message": "conflict with \"kube\" using apps/v1",
				"field": ".spec.replicas",
			}),
			json!({
				"reason": "FieldManagerConflict",
				"message": "conflict with \"other\" using apps/v1",
				"field": ".spec.template.spec.containers[0].image",
			}),
		]);
	})
	.await;
	assert!(matches!(error, RuntimeError::Conflict));
	assert_eq!(live["spec"]["replicas"], 0);
	assert_eq!(deployment_patches(&requests).len(), 1);
	assert!(deployment_gets(&requests).is_empty());

	// A scale-subresource conflict names its subresource and is refused before GET.
	let live = live_deployment(
		0,
		vec![
			runtime_apply_managed(),
			scale_replicas_managed(),
			status_managed(),
		],
	);
	let (error, requests, live) = failed_application(live, |_| {}).await;
	assert!(matches!(error, RuntimeError::Conflict));
	assert_eq!(live["spec"]["replicas"], 0);
	assert_eq!(deployment_patches(&requests).len(), 1);
	assert!(deployment_gets(&requests).is_empty());

	// A scale-owned deployment with an otherwise plain conflict is refused after GET.
	let live = live_deployment(
		0,
		vec![
			runtime_apply_managed(),
			scale_replicas_managed(),
			status_managed(),
		],
	);
	let (error, requests, live) = failed_application(live, |script| {
		script.conflict_causes = Some(vec![json!({
			"reason": "FieldManagerConflict",
			"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
			"field": ".spec.replicas",
		})]);
	})
	.await;
	assert!(matches!(error, RuntimeError::Conflict));
	assert_eq!(live["spec"]["replicas"], 0);
	assert_eq!(deployment_patches(&requests).len(), 1);
	assert_eq!(deployment_gets(&requests).len(), 1);

	// Missing resourceVersion metadata is refused after GET without forcing.
	let mut live = legacy_suspended_deployment();
	live["metadata"]
		.as_object_mut()
		.unwrap()
		.remove("resourceVersion");
	let (error, requests, live) = failed_application(live, |_| {}).await;
	assert!(matches!(error, RuntimeError::Conflict));
	assert_eq!(live["spec"]["replicas"], 0);
	assert_eq!(deployment_patches(&requests).len(), 1);
	assert_eq!(deployment_gets(&requests).len(), 1);
	assert!(
		requests
			.iter()
			.all(|request| !request.1.contains("force=true"))
	);
}

#[tokio::test]
async fn recovery_rejects_foreign_or_incomplete_replica_ownership() {
	// Even with the runtime label set, only our sleep Update or a known legacy
	// Update may own replicas; foreign Apply and Update entries are refused.
	for (manager, operation, subresource) in [
		("other", "Update", None),
		("other", "Apply", None),
		("kube", "Apply", None),
		("kube-controller-manager", "Update", None),
		(SLEEP_FIELD_MANAGER, "Apply", None),
		(SLEEP_FIELD_MANAGER, "Update", Some("scale")),
	] {
		let live = live_deployment(
			0,
			vec![
				runtime_apply_managed(),
				replica_owner(manager, operation, subresource),
				status_managed(),
			],
		);
		assert_eq!(live["metadata"]["labels"][MANAGED], OWNER);
		let (error, requests, live) = failed_application(live, |_| {}).await;
		assert!(
			matches!(error, RuntimeError::Conflict),
			"{manager} {operation} {subresource:?}"
		);
		assert_eq!(live["spec"]["replicas"], 0);
		assert_eq!(deployment_patches(&requests).len(), 1);
		assert_eq!(
			deployment_gets(&requests).len(),
			usize::from(subresource.is_none()),
			"{manager} {operation} {subresource:?}"
		);
		assert!(
			requests
				.iter()
				.all(|request| !request.1.contains("force=true"))
		);
	}

	// A foreign owner alongside an allowed owner still blocks recovery.
	let live = live_deployment(
		0,
		vec![
			runtime_apply_managed(),
			replica_owner("kube", "Update", None),
			replica_owner("other", "Update", None),
			status_managed(),
		],
	);
	let (error, requests, _) = failed_application(live, |_| {}).await;
	assert!(matches!(error, RuntimeError::Conflict));
	assert_eq!(deployment_patches(&requests).len(), 1);
	assert_eq!(deployment_gets(&requests).len(), 1);
	assert!(
		requests
			.iter()
			.all(|request| !request.1.contains("force=true"))
	);

	// Runtime Apply must own the template; a missing template or an Update
	// entry does not qualify.
	for managed in [
		vec![
			managed_entry(
				FIELD_MANAGER,
				"Apply",
				None,
				json!({"f:spec": {"f:selector": {}}, "f:metadata": {"f:labels": {}}}),
			),
			legacy_replicas_managed(),
			status_managed(),
		],
		vec![
			managed_entry(FIELD_MANAGER, "Update", None, runtime_apply_fields()),
			legacy_replicas_managed(),
			status_managed(),
		],
	] {
		let live = live_deployment(0, managed);
		let (error, requests, live) = failed_application(live, |_| {}).await;
		assert!(matches!(error, RuntimeError::Conflict));
		assert_eq!(live["spec"]["replicas"], 0);
		assert_eq!(deployment_patches(&requests).len(), 1);
		assert_eq!(deployment_gets(&requests).len(), 1);
		assert!(
			requests
				.iter()
				.all(|request| !request.1.contains("force=true"))
		);
	}
}

#[tokio::test]
async fn autoscaled_restore_fails_closed_on_unsafe_metadata() {
	let mut controller_owned = live_deployment(
		0,
		vec![
			runtime_apply_managed(),
			legacy_replicas_managed(),
			status_managed(),
		],
	);
	controller_owned["metadata"]["ownerReferences"] = json!([
		{"apiVersion": "apps/v1", "kind": "Deployment", "name": "other", "uid": "other"}
	]);
	let cases = [
		(
			"foreign Apply replica owner",
			live_deployment(
				0,
				vec![
					runtime_apply_managed(),
					replica_owner("other", "Apply", None),
					status_managed(),
				],
			),
		),
		(
			"foreign Update replica owner",
			live_deployment(
				0,
				vec![
					runtime_apply_managed(),
					replica_owner("other", "Update", None),
					status_managed(),
				],
			),
		),
		(
			"missing runtime template ownership",
			live_deployment(
				0,
				vec![
					managed_entry(
						FIELD_MANAGER,
						"Apply",
						None,
						json!({"f:spec": {"f:selector": {}}, "f:metadata": {"f:labels": {}}}),
					),
					legacy_replicas_managed(),
					status_managed(),
				],
			),
		),
		(
			"scale owner",
			live_deployment(
				0,
				vec![
					runtime_apply_managed(),
					scale_replicas_managed(),
					status_managed(),
				],
			),
		),
		("controller owner", controller_owned),
	];

	for (case, live) in cases {
		let (cluster, script, task) = server(Script {
			live_deployments: Some(vec![live]),
			..Default::default()
		})
		.await;

		let error = cluster.apply(&autoscaled_fixture()).await.unwrap_err();
		assert!(matches!(error, RuntimeError::Conflict), "{case}");
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 1, "{case}");
		assert_eq!(patches[0].2["content-type"], "application/apply-patch+yaml");
		assert!(!patches[0].1.contains("force=true"), "{case}");
		assert!(patches[0].3.pointer("/spec/replicas").is_none(), "{case}");
		let live = &script.live_deployments.as_ref().unwrap()[0];
		assert_eq!(live["spec"]["replicas"], 0, "{case}");
		assert!(
			script
				.requests
				.iter()
				.all(|request| !request.1.contains("force=true")),
			"{case}"
		);
		task.abort();
	}
}

#[test]
fn replica_restore_checks_require_resource_version() {
	let live: Deployment =
		serde_json::from_value(legacy_suspended_deployment()).expect("suspended deployment");
	assert!(safe_to_restore_replicas(&live));

	let mut value = legacy_suspended_deployment();
	value["metadata"]
		.as_object_mut()
		.unwrap()
		.remove("resourceVersion");
	let live: Deployment = serde_json::from_value(value).expect("suspended deployment");
	assert!(!safe_to_restore_replicas(&live));
}

fn scheduled_pod(name: &str, node: Option<&str>) -> Value {
	let mut value = serde_json::to_value(pod(None)).unwrap();
	value["metadata"]["name"] = json!(name);

	if let Some(node) = node {
		value["spec"] = json!({"nodeName": node, "containers": []});
	}

	value
}

#[tokio::test]
async fn egress_bytes_sums_kubelet_summary_across_nodes_deduplicates_and_isolates_namespaces() {
	let environment = fixture().environment;
	let ns = environment.namespace();
	let mut node_stats = std::collections::BTreeMap::new();
	node_stats.insert(
		"node-a".to_owned(),
		(
			StatusCode::OK,
			json!({
				"pods": [
					{
						"podRef": {"name": "app-0", "namespace": ns},
						"network": {"txBytes": 1_500_000}
					},
					{
						"podRef": {"name": "app-1", "namespace": ns},
						// Interface-level fallback when top-level txBytes is absent.
						"network": {
							"interfaces": [
								{"name": "eth0", "txBytes": 250_000},
								{"name": "eth1", "txBytes": 50_000}
							]
						}
					},
					{
						"podRef": {"name": "other-app", "namespace": "lk-other-tenant"},
						"network": {"txBytes": 99_999_999}
					}
				]
			}),
		),
	);
	node_stats.insert(
		"node-b".to_owned(),
		(
			StatusCode::OK,
			json!({
				"pods": [
					{
						"podRef": {"name": "worker-0", "namespace": ns},
						"network": {"txBytes": 200_000}
					},
					{
						"podRef": {"name": "kube-proxy", "namespace": "kube-system"},
						"network": {"txBytes": 88_888_888}
					}
				]
			}),
		),
	);

	let (cluster, script, task) = server(Script {
		custom_pods: Some(vec![
			scheduled_pod("app-0", Some("node-a")),
			scheduled_pod("app-1", Some("node-a")),
			scheduled_pod("worker-0", Some("node-b")),
		]),
		node_stats,
		..Default::default()
	})
	.await;

	let observed = cluster.status(&environment).await.unwrap();
	assert_eq!(observed.egress_bytes, Some(2_000_000));

	// Two pods share node-a, so node-a must only be queried once.
	let proxy_paths: Vec<String> = script
		.lock()
		.unwrap()
		.requests
		.iter()
		.filter(|(_, path, ..)| path.contains("/proxy/stats/summary"))
		.map(|(_, path, ..)| path.clone())
		.collect();
	assert_eq!(
		proxy_paths,
		vec![
			"/api/v1/nodes/node-a/proxy/stats/summary".to_owned(),
			"/api/v1/nodes/node-b/proxy/stats/summary".to_owned(),
		]
	);
	task.abort();
}

#[tokio::test]
async fn egress_bytes_degrades_gracefully_to_none_on_proxy_errors_and_unscheduled_pods() {
	let environment = fixture().environment;

	// Pods without nodeName return None without calling node proxy.
	let (cluster, script, task) = server(Script {
		custom_pods: Some(vec![scheduled_pod("pending-0", None)]),
		..Default::default()
	})
	.await;
	let observed = cluster.status(&environment).await.unwrap();
	assert_eq!(observed.egress_bytes, None);
	assert!(
		!script
			.lock()
			.unwrap()
			.requests
			.iter()
			.any(|(_, path, ..)| path.contains("/proxy/stats/summary"))
	);
	task.abort();

	// 403 Forbidden and 500 Internal Server Error on node proxy never fail
	// status().
	for status in [StatusCode::FORBIDDEN, StatusCode::INTERNAL_SERVER_ERROR] {
		let mut node_stats = std::collections::BTreeMap::new();
		node_stats.insert(
			"node-a".to_owned(),
			(
				status,
				json!({"kind": "Status", "status": "Failure", "code": status.as_u16()}),
			),
		);
		let (cluster, _, task) = server(Script {
			custom_pods: Some(vec![scheduled_pod("app-0", Some("node-a"))]),
			node_stats,
			..Default::default()
		})
		.await;
		let observed = cluster.status(&environment).await.unwrap();
		assert_eq!(observed.egress_bytes, None, "status {status}");
		task.abort();
	}
}

#[tokio::test]
async fn egress_bytes_scrapes_prometheus_metrics_and_falls_back_to_kubelet_on_error() {
	let environment = fixture().environment;
	let ns = environment.namespace();

	// Start a loopback Prometheus /metrics server whose response can be
	// toggled.
	let prom_state = Arc::new(Mutex::new((
		StatusCode::OK,
		format!(
			"# HELP container_network_transmit_bytes_total Cumulative count of bytes \
			 transmitted\n# TYPE container_network_transmit_bytes_total \
			 counter\ncontainer_network_transmit_bytes_total{{namespace=\"{ns}\",pod=\"app-0\",\
			 interface=\"eth0\"}} 1.25e6 \
			 1700000000\ncontainer_network_transmit_bytes_total{{namespace=\"{ns}\",pod=\"app-0\",\
			 interface=\"lo\"}} \
			 999999\ncontainer_network_transmit_bytes_total{{namespace=\"{ns}\",pod=\"app-1\",\
			 interface=\"eth0\"}} \
			 250000\ncontainer_network_transmit_bytes_total{{namespace=\"lk-other\",pod=\"x\",\
			 interface=\"eth0\"}} 7777777\n"
		),
	)));
	let prom_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let prom_addr = prom_listener.local_addr().unwrap();
	let prom_app = Router::new()
		.fallback(any(
			|State(state): State<Arc<Mutex<(StatusCode, String)>>>| async move {
				let (status, body) = state.lock().unwrap().clone();
				(status, body).into_response()
			},
		))
		.with_state(prom_state.clone());
	let prom_task = tokio::spawn(async move {
		axum::serve(prom_listener, prom_app).await.unwrap();
	});

	let mut node_stats = std::collections::BTreeMap::new();
	node_stats.insert(
		"node-a".to_owned(),
		(
			StatusCode::OK,
			json!({
				"pods": [{
					"podRef": {"name": "app-0", "namespace": ns},
					"network": {"txBytes": 42_000}
				}]
			}),
		),
	);
	let (cluster, _, api_task) = server(Script {
		custom_pods: Some(vec![scheduled_pod("app-0", Some("node-a"))]),
		node_stats,
		..Default::default()
	})
	.await;
	let cluster = cluster.with_egress_metrics_url(format!("http://{prom_addr}/metrics"));

	// Primary Prometheus scrape sums eth0 across matching namespace, ignores lo
	// and other namespaces.
	let observed = cluster.status(&environment).await.unwrap();
	assert_eq!(observed.egress_bytes, Some(1_500_000));

	// Traefik service metric is also supported when container/leptoskit metrics
	// are absent.
	*prom_state.lock().unwrap() = (
		StatusCode::OK,
		format!(
			"traefik_service_bytes_total{{service=\"{ns}-app-8080@kubernetes\",direction=\"out\"\
			 }} 300000\ntraefik_service_bytes_total{{service=\"{ns}-app-8080@kubernetes\",\
			 direction=\"in\"}} \
			 900000\ntraefik_service_bytes_total{{service=\"other-app-8080@kubernetes\",\
			 direction=\"out\"}} 500000\n"
		),
	);
	let observed = cluster.status(&environment).await.unwrap();
	assert_eq!(observed.egress_bytes, Some(300_000));

	// When Prometheus returns 500, Cluster gracefully falls back to kubelet
	// summary proxy.
	*prom_state.lock().unwrap() = (StatusCode::INTERNAL_SERVER_ERROR, "oops".to_owned());
	let observed = cluster.status(&environment).await.unwrap();
	assert_eq!(observed.egress_bytes, Some(42_000));

	prom_task.abort();
	api_task.abort();
}

async fn assert_processes_ready(
	cluster: &Cluster,
	environment: &EnvironmentRef,
	expected: usize,
) -> Result<(), RuntimeError> {
	let until = Instant::now() + cluster.deadline;

	loop {
		let processes = cluster.status(environment).await?.processes;
		if processes.len() == expected
			&& processes.iter().all(|process| process.ready_replicas == 1)
		{
			return Ok(());
		}
		assert!(
			Instant::now() < until,
			"processes did not become ready: {processes:?}"
		);
		tokio::time::sleep(Duration::from_millis(250)).await;
	}
}

async fn assert_suspended_release_wakes_from_zero(
	cluster: &Cluster,
	spec: &ReleaseSpec,
) -> Result<(), RuntimeError> {
	let deployments =
		Api::<Deployment>::namespaced(cluster.client.clone(), &spec.environment.namespace());
	let managed = ListParams::default().labels(SELECTOR);

	cluster.suspend(&spec.environment, false).await?;
	let suspended = deployments.list(&managed).await.map_err(api_error)?;
	assert_eq!(suspended.items.len(), 2);
	assert!(
		suspended.items.iter().all(|deployment| {
			deployment.spec.as_ref().and_then(|spec| spec.replicas) == Some(0)
		})
	);

	cluster.apply(spec).await?;
	assert_processes_ready(cluster, &spec.environment, 2).await?;

	// Reproduce the old unlabelled merge patch: it must retain labels
	// and still leave a later apply able to wake the release.
	let before = deployments.list(&managed).await.map_err(api_error)?;
	assert_eq!(before.items.len(), 2);
	let labels: std::collections::BTreeMap<_, _> = before
		.items
		.iter()
		.map(|deployment| (deployment.name_any(), deployment.metadata.labels.clone()))
		.collect();
	let zero = json!({ "spec": { "replicas": 0 } });
	for deployment in &before.items {
		deployments
			.patch(
				&deployment.name_any(),
				&PatchParams::default(),
				&Patch::Merge(&zero),
			)
			.await
			.map_err(api_error)?;
	}
	let legacy = deployments.list(&managed).await.map_err(api_error)?;
	assert_eq!(legacy.items.len(), 2);
	for deployment in &legacy.items {
		let name = deployment.name_any();
		assert_eq!(deployment.metadata.labels, labels[&name]);
		assert_eq!(
			deployment.spec.as_ref().and_then(|spec| spec.replicas),
			Some(0)
		);
	}

	cluster.apply(spec).await?;
	assert_processes_ready(cluster, &spec.environment, 2).await?;
	Ok(())
}

/// Opt in only with an explicitly named disposable cluster. Uses a small
/// multi-architecture public http-echo image, pinned by its manifest-list
/// digest.
#[tokio::test]
#[ignore = "requires LEPTOSKIT_TEST_KUBECONFIG pointing at a disposable local cluster"]
async fn real_cluster_apply_status_logs_prune_destroy() {
	let path =
		std::env::var_os("LEPTOSKIT_TEST_KUBECONFIG").expect("name an explicit test kubeconfig");
	let mut profile = ClusterProfile::platform_defaults();
	profile.keda_http = None;
	let cluster = Cluster::from_kubeconfig(
		Path::new(&path),
		profile,
		SecretValues::default(),
		Duration::from_secs(120),
	)
	.await
	.unwrap();
	let mut spec = fixture();
	spec.environment.environment.id = uuid::Uuid::now_v7();
	let app = &mut spec.processes[0];

	app.image.repository = "docker.io/hashicorp/http-echo".into();
	// https://hub.docker.com/v2/repositories/hashicorp/http-echo/tags/1.0.0
	app.image.digest =
		"sha256:fcb75f691c8b0414d670ae570240cbf95502cc18a9ba57e982ecac589760a186".into();
	app.args = vec!["-listen=:8080".into(), "-text=ready".into()];
	app.secret_env.clear();
	let mut service = app.clone();
	service.name = "removed".into();
	service.kind = crate::ProcessKind::Service;
	spec.processes.push(service);
	spec.policy.quota = crate::Quota::for_processes(&spec.processes);
	let outcome = async {
		cluster.apply(&spec).await?;
		let status = cluster.status(&spec.environment).await?;
		assert_eq!(status.processes.len(), 2);
		assert!(
			status
				.processes
				.iter()
				.all(|process| process.ready_replicas == 1)
		);
		assert_suspended_release_wakes_from_zero(&cluster, &spec).await?;
		let _logs = cluster
			.logs(&spec.environment, &LogQuery::default())
			.await?;
		spec.processes.pop();
		spec.deployment += 1;
		cluster.apply(&spec).await?;
		let deployments =
			Api::<Deployment>::namespaced(cluster.client.clone(), &spec.environment.namespace());
		assert!(
			deployments
				.get_opt("removed")
				.await
				.map_err(api_error)?
				.is_none()
		);
		let services = Api::<k8s_openapi::api::core::v1::Service>::namespaced(
			cluster.client.clone(),
			&spec.environment.namespace(),
		);
		assert!(
			services
				.get_opt("removed")
				.await
				.map_err(api_error)?
				.is_none()
		);
		Ok::<(), RuntimeError>(())
	}
	.await;
	let destroyed = cluster.destroy(&spec.environment).await;
	outcome.unwrap();
	destroyed.unwrap();
}
