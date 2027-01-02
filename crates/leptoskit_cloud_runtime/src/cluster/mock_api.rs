//! Loopback Kubernetes API used by the cluster tests.
//!
//! `Script` controls the scripted responses and records every request so
//! tests can assert on the exact API exchange. Live Deployment semantics are
//! isolated in the `deployment` submodule. Every request is held to the role
//! the worker has in the cluster, by the `authorization` submodule.

mod authorization;
mod deployment;
mod owned;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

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
use k8s_openapi::ByteString;
use kube::Client;
use kube::Config;
use serde_json::Value;
use serde_json::json;

use super::Cluster;
use super::MANAGED;
use super::OWNER;
use super::fixtures::fixture;
use super::fixtures::pod;
use super::fixtures::set;
use crate::ClusterProfile;
use crate::SecretValues;

/// Far longer than [`READY_POLLS`] take, so that a busy machine does not fail a
/// rollout that would have become ready.
const SERVER_DEADLINE: Duration = Duration::from_secs(5);
const READY_POLLS: usize = 3;

pub(super) type RecordedRequest = (Method, String, HeaderMap, Value);
pub(super) type TestServer = (Cluster, Arc<Mutex<Script>>, tokio::task::JoinHandle<()>);

/// What scales a process that sleeps when idle.
#[derive(Clone, Copy)]
pub(super) enum Scaler {
	/// Gives it the replicas its scaled object last asked for at least.
	Works,
	/// Leaves it at none.
	Down,
}

#[derive(Default)]
pub(super) struct Script {
	pub(super) requests: Vec<RecordedRequest>,
	pub(super) code: Option<u16>,
	pub(super) reason: Option<String>,
	pub(super) prune: bool,
	pub(super) autoscalers: bool,
	pub(super) absent: bool,
	pub(super) polls: usize,
	pub(super) replica_set_polls: usize,
	/// How many requests answer 503 once the rollout has been looked at.
	pub(super) outage: usize,
	/// How many deletions answer 503.
	pub(super) failed_deletes: usize,
	/// What scales a process that sleeps when idle, when the process does.
	pub(super) scaler: Option<Scaler>,
	/// How many requests that let a process sleep answer 503.
	pub(super) failed_sleeps: usize,
	/// Path suffixes whose `DELETE` returns 404 `NotFound` (simulating absent
	/// objects cleaned up deterministically).
	pub(super) not_found_deletes: Vec<String>,
	/// How long a rollout may take, when not [`SERVER_DEADLINE`].
	pub(super) deadline: Option<Duration>,
	pub(super) custom_pods: Option<Vec<Value>>,
	pub(super) namespace_pods: BTreeMap<String, Vec<Value>>,
	pub(super) pod_logs: BTreeMap<String, String>,
	pub(super) pod_log_delays: BTreeMap<String, Duration>,
	pub(super) node_stats: BTreeMap<String, (StatusCode, Value)>,
	pub(super) live_deployments: Option<Vec<Value>>,
	pub(super) stale_get_resource_version: Option<String>,
	pub(super) stale_list_resource_version: Option<String>,
	pub(super) conflict_causes: Option<Vec<Value>>,
	/// The end of the path whose apply is refused, and what is in conflict.
	pub(super) refused: Option<(&'static str, Vec<Value>)>,
}

pub(super) async fn server(script: Script) -> TestServer {
	let deadline = script.deadline.unwrap_or(SERVER_DEADLINE);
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
		SecretValues::new(BTreeMap::from([("token".into(), "secret-value".into())])),
		deadline,
	)
	.unwrap();
	(cluster, script, task)
}

async fn handler(
	State(script): State<Arc<Mutex<Script>>>,
	method: Method,
	uri: Uri,
	headers: HeaderMap,
	body: Bytes,
) -> Response {
	let (response, delay) = {
		let mut script = script.lock().unwrap();
		let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
		script.requests.push((
			method.clone(),
			uri.to_string(),
			headers.clone(),
			value.clone(),
		));
		let delay = pod_log_delay(&script, uri.path());
		let response = authorization::refusal(&method, &uri, &headers)
			.unwrap_or_else(|| handle_scripted(&mut script, &method, &uri, &headers, &value));
		(response, delay)
	};

	if let Some(delay) = delay {
		tokio::time::sleep(delay).await;
	}

	response
}

fn handle_scripted(
	script: &mut Script,
	method: &Method,
	uri: &Uri,
	headers: &HeaderMap,
	value: &Value,
) -> Response {
	if let Some(code) = script.code {
		return scripted_failure(code);
	}

	if script.polls > 0 && script.outage > 0 {
		script.outage -= 1;

		return scripted_failure(StatusCode::SERVICE_UNAVAILABLE.as_u16());
	}

	if *method == Method::DELETE && script.failed_deletes > 0 {
		script.failed_deletes -= 1;

		return scripted_failure(StatusCode::SERVICE_UNAVAILABLE.as_u16());
	}

	if script.failed_sleeps > 0 && value["spec"]["minReplicaCount"] == 0 {
		script.failed_sleeps -= 1;

		return scripted_failure(StatusCode::SERVICE_UNAVAILABLE.as_u16());
	}

	dispatch(script, method, uri, headers, value)
}

impl Script {
	/// The least replicas each applied scaled object asked for, in order.
	pub(super) fn minimums(&self) -> Vec<i64> {
		self.requests
			.iter()
			.filter(|request| request.0 == Method::PATCH)
			.filter_map(|request| request.3["spec"]["minReplicaCount"].as_i64())
			.collect()
	}
}

fn scripted_failure(code: u16) -> Response {
	let status = StatusCode::from_u16(code).unwrap();
	let body = json!({
		"kind": "Status",
		"apiVersion": "v1",
		"status": "Failure",
		"message": "secret-value",
		"reason": "failure",
		"code": code
	});
	(status, axum::Json(body)).into_response()
}

fn dispatch(
	script: &mut Script,
	method: &Method,
	uri: &Uri,
	headers: &HeaderMap,
	patch: &Value,
) -> Response {
	if let Some(response) = deployment_route(script, method, uri, headers, patch) {
		return response;
	}

	if *method == Method::PATCH {
		if let Some((path, causes)) = &script.refused
			&& uri.path().ends_with(path)
		{
			return deployment::apply_conflict(path, causes.clone());
		}

		if refuses_secret(script, uri, headers, patch) {
			return scripted_failure(StatusCode::CONFLICT.as_u16());
		}

		return axum::Json(patch.clone()).into_response();
	}

	route_response(script, method, uri.path())
}

/// Whether the API server refuses to apply `patch` to a Secret: a merge has
/// written other values since the last apply, so they are the merge's, and only
/// a forced apply takes them over.
fn refuses_secret(script: &Script, uri: &Uri, headers: &HeaderMap, patch: &Value) -> bool {
	let forced = uri
		.query()
		.is_some_and(|query| query.contains("force=true"));

	if !uri.path().contains("/secrets/") || forced || !applies(headers) {
		return false;
	}

	// The last request is this one.
	let earlier = &script.requests[..script.requests.len() - 1];

	earlier
		.iter()
		.rev()
		.find(|(method, address, ..)| {
			*method == Method::PATCH && address.split('?').next() == Some(uri.path())
		})
		.filter(|(_, _, headers, _)| !applies(headers))
		.and_then(|(.., merged)| merged["stringData"].as_object())
		.is_some_and(|merged| {
			merged.iter().any(|(key, value)| {
				let value = value.as_str().unwrap_or_default().as_bytes().to_vec();

				patch["data"][key] != json!(ByteString(value))
			})
		})
}

fn applies(headers: &HeaderMap) -> bool {
	headers
		.get("content-type")
		.is_some_and(|kind| kind == "application/apply-patch+yaml")
}

fn deployment_route(
	script: &mut Script,
	method: &Method,
	uri: &Uri,
	headers: &HeaderMap,
	patch: &Value,
) -> Option<Response> {
	script.live_deployments.as_ref()?;

	let name = deployment::deployment_item_name(uri.path())?;

	if *method == Method::PATCH {
		return Some(deployment::patch_live_deployment(
			script, name, uri, headers, patch,
		));
	}

	if *method == Method::GET {
		return Some(live_deployment_response(script, name));
	}

	None
}

fn route_response(script: &mut Script, method: &Method, path: &str) -> Response {
	if let Some(response) = node_stats_response(script, path) {
		return response;
	}

	if *method == Method::DELETE {
		return delete_response(script, path);
	}

	if path.ends_with("/log") {
		return log_response(script, path);
	}

	namespace_response(script, path).unwrap_or_else(|| list_response(script, path))
}

fn log_pod_name(path: &str) -> Option<&str> {
	path.strip_suffix("/log")
		.and_then(|rest| rest.rsplit('/').next())
}

fn pod_log_delay(script: &Script, path: &str) -> Option<Duration> {
	let pod_name = log_pod_name(path)?;
	script.pod_log_delays.get(pod_name).copied()
}

fn log_response(script: &Script, path: &str) -> Response {
	if let Some(pod_name) = log_pod_name(path)
		&& let Some(body) = script.pod_logs.get(pod_name)
	{
		return body.clone().into_response();
	}

	"2026-01-01T00:00:01Z newest secret-value\n2026-01-01T00:00:00Z older\n".into_response()
}

fn live_deployment_response(script: &Script, name: &str) -> Response {
	match deployment::get_live_deployment(script, name) {
		Some(live) => axum::Json(live).into_response(),
		None => (
			StatusCode::NOT_FOUND,
			axum::Json(json!({
				"kind": "Status",
				"apiVersion": "v1",
				"code": StatusCode::NOT_FOUND.as_u16(),
				"reason": "NotFound",
				"message": "not found",
				"status": "Failure"
			})),
		)
			.into_response(),
	}
}

fn node_stats_response(script: &Script, path: &str) -> Option<Response> {
	let node = path
		.strip_prefix("/api/v1/nodes/")
		.and_then(|rest| rest.strip_suffix("/proxy/stats/summary"))?;

	let response = match script.node_stats.get(node) {
		Some((status, payload)) => (*status, axum::Json(payload.clone())).into_response(),
		None => (
			StatusCode::NOT_FOUND,
			axum::Json(json!({
				"kind": "Status",
				"apiVersion": "v1",
				"code": StatusCode::NOT_FOUND.as_u16(),
				"status": "Failure"
			})),
		)
			.into_response(),
	};

	Some(response)
}

fn delete_response(script: &mut Script, path: &str) -> Response {
	if script
		.not_found_deletes
		.iter()
		.any(|suffix| path.ends_with(suffix))
	{
		return (
			StatusCode::NOT_FOUND,
			axum::Json(json!({
				"kind": "Status",
				"apiVersion": "v1",
				"code": StatusCode::NOT_FOUND.as_u16(),
				"reason": "NotFound",
				"message": "not found",
				"status": "Failure"
			})),
		)
			.into_response();
	}

	if path.ends_with(&fixture().environment.namespace()) {
		script.absent = true;
	}

	axum::Json(json!({"kind": "Status", "apiVersion": "v1", "status": "Success"})).into_response()
}

fn namespace_response(script: &Script, path: &str) -> Option<Response> {
	let namespace = fixture().environment.namespace();

	if !path.ends_with(&namespace) {
		return None;
	}

	let response = if script.absent {
		(
			StatusCode::NOT_FOUND,
			axum::Json(json!({
				"kind": "Status",
				"apiVersion": "v1",
				"code": StatusCode::NOT_FOUND.as_u16(),
				"reason": "NotFound",
				"message": "gone",
				"status": "Failure"
			})),
		)
			.into_response()
	} else {
		axum::Json(json!({
			"kind": "Namespace",
			"apiVersion": "v1",
			"metadata": {"name": namespace}
		}))
		.into_response()
	};

	Some(response)
}

fn list_response(script: &mut Script, path: &str) -> Response {
	let items = list_items(script, path);
	axum::Json(json!({"kind": "List", "apiVersion": "v1", "metadata": {}, "items": items}))
		.into_response()
}

fn list_items(script: &mut Script, path: &str) -> Vec<Value> {
	if path.ends_with("/deployments") {
		return deployment::deployment_list_items(script);
	}

	if path.ends_with("/replicasets") {
		return replica_set_list_items(script);
	}

	if path.ends_with("/pods") {
		return pod_list_items(script, path);
	}

	if script.prune
		&& let Some(items) = pruned_list_items(path)
	{
		return items;
	}

	if script.autoscalers
		&& let Some(items) = autoscaler_list_items(path)
	{
		return items;
	}

	Vec::new()
}

fn replica_set_list_items(script: &mut Script) -> Vec<Value> {
	script.replica_set_polls += 1;
	let ready = script.reason.is_none() && script.replica_set_polls >= READY_POLLS;
	let base = serde_json::to_value(set(ready)).expect("replica set fixture");
	deployment::replica_set_list_items(script, &base, ready).unwrap_or_else(|| vec![base])
}

fn pod_list_items(script: &Script, path: &str) -> Vec<Value> {
	if let Some(namespace) = path
		.strip_prefix("/api/v1/namespaces/")
		.and_then(|rest| rest.strip_suffix("/pods"))
		&& let Some(pods) = script.namespace_pods.get(namespace)
	{
		return pods.clone();
	}

	if let Some(custom) = &script.custom_pods {
		return custom.clone();
	}

	vec![serde_json::to_value(pod(script.reason.as_deref())).expect("pod fixture")]
}

fn pruned_list_items(path: &str) -> Option<Vec<Value>> {
	if path.ends_with("/services") {
		return Some(vec![
			json!({"metadata": {"name": "removed", "labels": {MANAGED: OWNER}}}),
			json!({"metadata": {"name": "foreign", "labels": {MANAGED: "other"}}}),
			json!({"metadata": {
				"name": "owned",
				"labels": {MANAGED: OWNER},
				"ownerReferences": [{
					"apiVersion": "keda.sh/v1alpha1",
					"kind": "ScaledObject",
					"name": "app",
					"uid": "scaler"
				}]
			}}),
		]);
	}

	if path.ends_with("/persistentvolumeclaims") {
		return Some(vec![
			json!({"metadata": {"name": "data", "labels": {MANAGED: OWNER}}}),
		]);
	}

	None
}

fn autoscaler_list_items(path: &str) -> Option<Vec<Value>> {
	if path.ends_with("/scaledobjects") || path.ends_with("/interceptorroutes") {
		return Some(vec![
			json!({"metadata": {"name": "app", "labels": {MANAGED: OWNER}}}),
		]);
	}

	if path.ends_with("/horizontalpodautoscalers") {
		return Some(vec![
			json!({"metadata": {"name": "app", "labels": {MANAGED: OWNER}}}),
			json!({"metadata": {"name": "foreign", "labels": {MANAGED: "other"}}}),
			json!({"metadata": {
				"name": "owned",
				"labels": {MANAGED: OWNER},
				"ownerReferences": [{
					"apiVersion": "keda.sh/v1alpha1",
					"kind": "ScaledObject",
					"name": "app",
					"uid": "scaler"
				}]
			}}),
		]);
	}

	None
}
