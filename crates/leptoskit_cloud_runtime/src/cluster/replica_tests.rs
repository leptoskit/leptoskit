use axum::http::Method;
use serde_json::Value;
use serde_json::json;

use super::fixtures::autoscaled_fixture;
use super::fixtures::fixture;
use super::fixtures::legacy_replicas_managed;
use super::fixtures::legacy_suspended_deployment;
use super::fixtures::live_deployment;
use super::fixtures::live_deployment_with_owner;
use super::fixtures::managed_entry;
use super::fixtures::replica_owner;
use super::fixtures::runtime_apply_fields;
use super::fixtures::runtime_apply_managed;
use super::fixtures::runtime_apply_with_replicas_managed;
use super::fixtures::scale_replicas_managed;
use super::fixtures::scaled_fixture;
use super::fixtures::status_managed;
use super::mock_api::RecordedRequest;
use super::mock_api::Script;
use super::mock_api::TestServer;
use super::mock_api::server;
use super::replicas::safe_to_restore_replicas;
use super::*;

async fn live_server(live: Value) -> TestServer {
	server(Script {
		live_deployments: Some(vec![live]),
		..Default::default()
	})
	.await
}

fn deployment_patches(requests: &[RecordedRequest]) -> Vec<&RecordedRequest> {
	requests
		.iter()
		.filter(|request| request.0 == Method::PATCH && request.1.contains("/deployments/app"))
		.collect()
}

fn deployment_gets(requests: &[RecordedRequest]) -> Vec<&RecordedRequest> {
	requests
		.iter()
		.filter(|request| {
			request.0 == Method::GET
				&& request.1.starts_with("/apis/apps/v1/")
				&& request.1.contains("/deployments/app")
		})
		.collect()
}

fn force_requests(requests: &[RecordedRequest]) -> usize {
	requests
		.iter()
		.filter(|request| request.1.contains("force=true"))
		.count()
}

fn managed_entries(live: &Value) -> &[Value] {
	live["metadata"]["managedFields"]
		.as_array()
		.map(Vec::as_slice)
		.unwrap_or_default()
}

fn owns_replicas(entry: &Value) -> bool {
	entry.pointer("/fieldsV1/f:spec/f:replicas").is_some()
}

fn has_manager(live: &Value, manager: &str) -> bool {
	managed_entries(live)
		.iter()
		.any(|entry| entry["manager"] == manager)
}

fn has_replica_owner(live: &Value, manager: &str, operation: &str) -> bool {
	managed_entries(live).iter().any(|entry| {
		entry["manager"] == manager && entry["operation"] == operation && owns_replicas(entry)
	})
}

fn live_deployment_of(script: &Script) -> &Value {
	&script.live_deployments.as_ref().unwrap()[0]
}

fn without_resource_version(mut live: Value) -> Value {
	live["metadata"]
		.as_object_mut()
		.unwrap()
		.remove("resourceVersion");
	live
}

fn assert_no_force(requests: &[RecordedRequest], case: &str) {
	assert_eq!(force_requests(requests), 0, "{case}");
}

fn assert_unforced_apply(patch: &RecordedRequest) {
	assert_eq!(patch.2["content-type"], "application/apply-patch+yaml");
	assert!(!patch.1.contains("force=true"));
}

fn assert_manifest_only_payload(body: &Value) {
	assert!(body.get("status").is_none());
	assert!(body.pointer("/metadata/managedFields").is_none());
	assert!(body.pointer("/metadata/annotations").is_none());
}

fn assert_sleep_patch(patch: &RecordedRequest, resource_version: &str) {
	let (_, request_path, headers, body) = patch;
	assert!(request_path.contains("/deployments/app"));
	assert!(request_path.contains(&format!("fieldManager={SLEEP_FIELD_MANAGER}")));
	assert!(!request_path.contains("force=true"));
	assert_eq!(headers["content-type"], "application/merge-patch+json");
	assert_eq!(
		*body,
		json!({
			"metadata": {"resourceVersion": resource_version},
			"spec": {"replicas": 0}
		})
	);
}

fn assert_restore_patch(patch: &RecordedRequest, resource_version: &str, replicas: i64) {
	let (_, request_path, headers, body) = patch;
	assert!(request_path.contains(&format!("fieldManager={FIELD_MANAGER}")));
	assert!(!request_path.contains("force=true"));
	assert_eq!(headers["content-type"], "application/merge-patch+json");
	assert_eq!(body["metadata"]["resourceVersion"], resource_version);
	assert_eq!(body["spec"]["replicas"], replicas);
}

async fn failed_application(
	live: Value,
	configure: impl FnOnce(&mut Script),
) -> (RuntimeError, Vec<RecordedRequest>, Value) {
	let mut script = Script {
		live_deployments: Some(vec![live]),
		..Default::default()
	};
	configure(&mut script);
	let (cluster, script, task) = server(script).await;
	let error = cluster.apply(&fixture()).await.unwrap_err();
	let (requests, live) = {
		let script = script.lock().unwrap();
		(script.requests.clone(), live_deployment_of(&script).clone())
	};
	task.abort();
	(error, requests, live)
}

async fn assert_recovery_refused(
	live: Value,
	case: &str,
	configure: impl FnOnce(&mut Script),
	expected_gets: usize,
) -> (Vec<RecordedRequest>, Value) {
	let (error, requests, live) = failed_application(live, configure).await;
	assert!(matches!(error, RuntimeError::Conflict { .. }), "{case}");
	assert_eq!(deployment_patches(&requests).len(), 1, "{case}");
	assert_eq!(deployment_gets(&requests).len(), expected_gets, "{case}");
	assert_no_force(&requests, case);
	(requests, live)
}

fn namespace_deletes(requests: &[RecordedRequest], environment: &EnvironmentRef) -> usize {
	requests
		.iter()
		.filter(|(method, path, ..)| {
			*method == Method::DELETE
				&& path
					.split('?')
					.next()
					.is_some_and(|path| path.ends_with(&environment.namespace()))
		})
		.count()
}

fn assert_sleep_cleanup(script: &Script, environment: &EnvironmentRef) {
	let requests = &script.requests;
	let deletes: Vec<&str> = requests
		.iter()
		.filter(|(method, ..)| *method == Method::DELETE)
		.map(|(_, path, ..)| path.split('?').next().unwrap_or(path.as_str()))
		.collect();

	assert!(
		deletes
			.iter()
			.any(|path| path.ends_with("/scaledobjects/app")),
		"deletes: {deletes:?}"
	);
	assert!(
		deletes
			.iter()
			.any(|path| path.ends_with("/interceptorroutes/app")),
		"deletes: {deletes:?}"
	);
	assert!(
		deletes
			.iter()
			.any(|path| path.ends_with("/horizontalpodautoscalers/app")),
		"deletes: {deletes:?}"
	);
	assert!(
		!deletes.iter().any(|path| {
			path.ends_with("/horizontalpodautoscalers/foreign")
				|| path.ends_with("/horizontalpodautoscalers/owned")
		}),
		"unrelated autoscalers must be preserved: {deletes:?}"
	);
	assert!(
		!deletes
			.iter()
			.any(|path| path.ends_with(&environment.namespace())),
		"sleep must not delete namespace: {deletes:?}"
	);

	let patches = deployment_patches(requests);
	assert_eq!(patches.len(), 1);
	assert_sleep_patch(patches[0], "1");
	let live = live_deployment_of(script);
	assert_eq!(live["spec"]["replicas"], 0);
	assert_eq!(
		live["metadata"]["annotations"]["deployment.kubernetes.io/revision"],
		"2"
	);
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
		assert_sleep_cleanup(&script, &environment);
	}

	// Hibernate mode deletes the namespace (and is idempotent on repeat).
	cluster.suspend(&environment, true).await.unwrap();
	cluster.suspend(&environment, true).await.unwrap();
	{
		let deletes = namespace_deletes(&script.lock().unwrap().requests, &environment);
		assert_eq!(deletes, 1);
	}
	task.abort();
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
	assert!(matches!(error, RuntimeError::Conflict { .. }));

	{
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 1);
		assert_eq!(patches[0].3["metadata"]["resourceVersion"], "0");

		assert_eq!(live_deployment_of(&script)["spec"]["replicas"], 1);
	}

	task.abort();

	// Missing resourceVersion metadata refuses to issue a patch at all.
	let live = without_resource_version(live_deployment(
		1,
		vec![runtime_apply_managed(), status_managed()],
	));
	let (cluster, script, task) = live_server(live).await;

	let error = cluster
		.suspend(&fixture().environment, false)
		.await
		.unwrap_err();
	assert!(matches!(error, RuntimeError::Conflict { .. }));

	assert!(deployment_patches(&script.lock().unwrap().requests).is_empty());
	task.abort();
}

fn assert_resumed_after_sleep(script: &Script) {
	let patches = deployment_patches(&script.requests);
	assert_eq!(patches.len(), 4);
	assert_unforced_apply(patches[1]);
	assert_eq!(patches[2].2["content-type"], "application/apply-patch+yaml");
	assert!(
		patches[2]
			.1
			.contains(&format!("fieldManager={FIELD_MANAGER}"))
	);
	assert!(!patches[2].1.contains("force=true"));
	assert_eq!(patches[2].3["metadata"]["resourceVersion"], "2");

	let forced = patches[3];
	assert!(forced.1.contains(&format!("fieldManager={FIELD_MANAGER}")));
	assert!(forced.1.contains("force=true"));
	assert_eq!(forced.2["content-type"], "application/apply-patch+yaml");
	assert_eq!(forced.3["metadata"]["resourceVersion"], "2");
	assert_eq!(forced.3["spec"]["replicas"], 1);
	assert_manifest_only_payload(&forced.3);

	let live = live_deployment_of(script);
	assert_eq!(live["spec"]["replicas"], 1);
	assert_eq!(live["metadata"]["resourceVersion"], "3");
	assert!(has_replica_owner(live, FIELD_MANAGER, "Apply"));
	assert!(!has_manager(live, SLEEP_FIELD_MANAGER));
	assert_eq!(force_requests(&script.requests), 1);
}

#[tokio::test]
async fn suspend_then_resume_keeps_pinned_deployment_replicas_owned_for_apply() {
	let live = live_deployment(
		1,
		vec![runtime_apply_with_replicas_managed(), status_managed()],
	);
	let (cluster, script, task) = live_server(live).await;
	let environment = fixture().environment;

	cluster.suspend(&environment, false).await.unwrap();
	{
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 1);
		assert_sleep_patch(patches[0], "1");

		let live = live_deployment_of(&script);
		assert_eq!(live["spec"]["replicas"], 0);
		assert_eq!(live["metadata"]["resourceVersion"], "2");
	}

	cluster.apply(&fixture()).await.unwrap();
	let script = script.lock().unwrap();
	assert_resumed_after_sleep(&script);
	task.abort();
}

fn assert_autoscaled_resume(script: &Script) {
	let patches = deployment_patches(&script.requests);
	assert_eq!(patches.len(), 3);
	assert_unforced_apply(patches[1]);
	assert!(
		patches[1]
			.1
			.contains(&format!("fieldManager={FIELD_MANAGER}"))
	);
	assert!(patches[1].3.pointer("/spec/replicas").is_none());
	assert_restore_patch(patches[2], "3", 1);

	let live = live_deployment_of(script);
	assert_eq!(live["spec"]["replicas"], 1);
	assert!(has_replica_owner(live, FIELD_MANAGER, "Update"));
	assert!(
		script.requests.iter().any(|request| {
			request.0 == Method::PATCH && request.3["kind"] == "HorizontalPodAutoscaler"
		}),
		"autoscaled resume must reapply the HPA"
	);
}

fn assert_scaled_autoscaled_update(script: &Script) {
	let patches = deployment_patches(&script.requests);
	assert_eq!(patches.len(), 4);
	assert_unforced_apply(patches[3]);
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
	assert_eq!(live_deployment_of(script)["spec"]["replicas"], 1);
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
	let (cluster, script, task) = live_server(live).await;
	let environment = fixture().environment;

	cluster.suspend(&environment, false).await.unwrap();
	{
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 1);
		assert_sleep_patch(patches[0], "1");

		let live = live_deployment_of(&script);
		assert_eq!(live["spec"]["replicas"], 0);
		assert!(
			managed_entries(live)
				.iter()
				.all(|entry| entry.get("subresource").and_then(Value::as_str) != Some("scale"))
		);
	}

	cluster.apply(&autoscaled_fixture()).await.unwrap();
	{
		let script = script.lock().unwrap();
		assert_autoscaled_resume(&script);
	}

	// A later autoscaled scale change applies the new HPA without another
	// replica restore while the live count is above zero.
	cluster.apply(&scaled_fixture(2, 3)).await.unwrap();
	let script = script.lock().unwrap();
	assert_scaled_autoscaled_update(&script);
	task.abort();
}

#[tokio::test]
async fn legacy_autoscaled_resume_recovers_from_zero() {
	for manager in ["kube", "unknown"] {
		let live = live_deployment_with_owner(0, manager, "Update", None);
		let (cluster, script, task) = live_server(live).await;

		cluster.apply(&autoscaled_fixture()).await.unwrap();
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 2);
		assert_unforced_apply(patches[0]);
		assert!(patches[0].3.pointer("/spec/replicas").is_none());
		assert_restore_patch(patches[1], "2", 1);

		let live = live_deployment_of(&script);
		assert_eq!(live["spec"]["replicas"], 1);
		assert!(!has_manager(live, manager));
		assert!(has_replica_owner(live, FIELD_MANAGER, "Update"));
		task.abort();
	}
}

fn assert_legacy_recovery(script: &Script) {
	let patches = deployment_patches(&script.requests);
	assert_eq!(patches.len(), 3);
	assert_unforced_apply(patches[0]);
	assert_unforced_apply(patches[1]);
	assert!(
		patches[1]
			.1
			.contains(&format!("fieldManager={FIELD_MANAGER}"))
	);
	assert_eq!(patches[1].3["metadata"]["resourceVersion"], "1");

	let forced = patches[2];
	assert!(forced.1.contains(&format!("fieldManager={FIELD_MANAGER}")));
	assert!(forced.1.contains("force=true"));
	assert_eq!(forced.2["content-type"], "application/apply-patch+yaml");
	assert_eq!(forced.3["metadata"]["resourceVersion"], "1");
	assert_eq!(forced.3["spec"]["replicas"], 1);
	assert_manifest_only_payload(&forced.3);

	assert_eq!(deployment_gets(&script.requests).len(), 1);
	assert_eq!(force_requests(&script.requests), 1);

	let live = live_deployment_of(script);
	assert_eq!(live["spec"]["replicas"], 1);
	assert_eq!(live["metadata"]["resourceVersion"], "2");
	assert!(!has_manager(live, "kube"));
	assert!(has_replica_owner(live, FIELD_MANAGER, "Apply"));
}

fn assert_legacy_scale_change(script: &Script) {
	let patches = deployment_patches(&script.requests);
	assert_eq!(patches.len(), 4);
	assert_unforced_apply(patches[3]);
	assert_eq!(patches[3].3["spec"]["replicas"], 2);
	let live = live_deployment_of(script);
	assert_eq!(live["spec"]["replicas"], 2);
	assert!(has_replica_owner(live, FIELD_MANAGER, "Apply"));
}

#[tokio::test]
async fn legacy_suspended_deployment_resumes_once_with_guarded_replica_recovery() {
	let (cluster, script, task) = live_server(legacy_suspended_deployment()).await;
	cluster.apply(&fixture()).await.unwrap();
	{
		let script = script.lock().unwrap();
		assert_legacy_recovery(&script);
	}

	cluster.apply(&scaled_fixture(2, 2)).await.unwrap();
	let script = script.lock().unwrap();
	assert_legacy_scale_change(&script);
	task.abort();
}

#[tokio::test]
async fn recovery_rejects_stale_gets_foreign_owners_and_nonzero_scale() {
	// A stale GET resourceVersion fails the retry precondition and never forces.
	let mut live = legacy_suspended_deployment();
	live["metadata"]["resourceVersion"] = json!("2");
	let (error, requests, live) = failed_application(live, |script| {
		script.stale_get_resource_version = Some("1".into());
	})
	.await;
	assert!(matches!(error, RuntimeError::Conflict { .. }));
	assert_eq!(live["spec"]["replicas"], 0);

	let patches = deployment_patches(&requests);
	assert_eq!(patches.len(), 2);
	assert!(!patches[0].1.contains("force=true"));
	assert!(!patches[1].1.contains("force=true"));
	assert_eq!(patches[1].3["metadata"]["resourceVersion"], "1");
	assert_no_force(&requests, "stale get");
	assert!(has_replica_owner(&live, "kube", "Update"));

	// The label must belong to this runtime.
	let mut live = legacy_suspended_deployment();
	live["metadata"]["labels"][MANAGED] = json!("foreign");
	let (_, live) = assert_recovery_refused(live, "foreign label", |_| {}, 1).await;
	assert_eq!(live["spec"]["replicas"], 0);

	// A controller owner is foreign ownership.
	let mut live = legacy_suspended_deployment();
	live["metadata"]["ownerReferences"] = json!([
		{"apiVersion": "apps/v1", "kind": "Deployment", "name": "other", "uid": "other"}
	]);
	let (_, live) = assert_recovery_refused(live, "controller owner", |_| {}, 1).await;
	assert_eq!(live["spec"]["replicas"], 0);

	// Only a deployment actually suspended at zero is recovered.
	let mut live = legacy_suspended_deployment();
	live["spec"]["replicas"] = json!(2);
	let (_, live) = assert_recovery_refused(live, "nonzero replicas", |_| {}, 1).await;
	assert_eq!(live["spec"]["replicas"], 2);
}

#[tokio::test]
async fn recovery_rejects_unrelated_conflicts_scale_owned_and_missing_resource_version() {
	// Any conflict outside .spec.replicas is left for the operator.
	let (_, live) = assert_recovery_refused(
		legacy_suspended_deployment(),
		"unrelated conflict",
		|script| {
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
		},
		0,
	)
	.await;
	assert_eq!(live["spec"]["replicas"], 0);

	// A scale-subresource conflict names its subresource and is refused before GET.
	let live = live_deployment(
		0,
		vec![
			runtime_apply_managed(),
			scale_replicas_managed(),
			status_managed(),
		],
	);
	let (_, live) = assert_recovery_refused(live, "scale subresource", |_| {}, 0).await;
	assert_eq!(live["spec"]["replicas"], 0);

	// A scale-owned deployment with an otherwise plain conflict is refused after GET.
	let live = live_deployment(
		0,
		vec![
			runtime_apply_managed(),
			scale_replicas_managed(),
			status_managed(),
		],
	);
	let (_, live) = assert_recovery_refused(
		live,
		"scale owner",
		|script| {
			script.conflict_causes = Some(vec![json!({
				"reason": "FieldManagerConflict",
				"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
				"field": ".spec.replicas",
			})]);
		},
		1,
	)
	.await;
	assert_eq!(live["spec"]["replicas"], 0);

	// Missing resourceVersion metadata is refused after GET without forcing.
	let live = without_resource_version(legacy_suspended_deployment());
	let (_, live) = assert_recovery_refused(live, "missing resourceVersion", |_| {}, 1).await;
	assert_eq!(live["spec"]["replicas"], 0);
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
		let case = format!("{manager} {operation} {subresource:?}");
		let live = live_deployment(
			0,
			vec![
				runtime_apply_managed(),
				replica_owner(manager, operation, subresource),
				status_managed(),
			],
		);
		assert_eq!(live["metadata"]["labels"][MANAGED], OWNER);
		let expected_gets = usize::from(subresource.is_none());
		let (_, live) = assert_recovery_refused(live, &case, |_| {}, expected_gets).await;
		assert_eq!(live["spec"]["replicas"], 0, "{case}");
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
	let (_, live) = assert_recovery_refused(live, "mixed owners", |_| {}, 1).await;
	assert_eq!(live["spec"]["replicas"], 0);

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
		let (_, live) = assert_recovery_refused(live, "template ownership", |_| {}, 1).await;
		assert_eq!(live["spec"]["replicas"], 0);
	}
}

async fn assert_unsafe_autoscaled_restore(case: &str, live: Value) {
	let (cluster, script, task) = live_server(live).await;
	let error = cluster.apply(&autoscaled_fixture()).await.unwrap_err();
	assert!(matches!(error, RuntimeError::Conflict { .. }), "{case}");

	let script = script.lock().unwrap();
	let patches = deployment_patches(&script.requests);
	assert_eq!(patches.len(), 1, "{case}");
	assert_eq!(patches[0].2["content-type"], "application/apply-patch+yaml");
	assert!(!patches[0].1.contains("force=true"), "{case}");
	assert!(patches[0].3.pointer("/spec/replicas").is_none(), "{case}");

	assert_eq!(live_deployment_of(&script)["spec"]["replicas"], 0, "{case}");
	assert_no_force(&script.requests, case);
	task.abort();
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
			live_deployment_with_owner(0, "other", "Apply", None),
		),
		(
			"foreign Update replica owner",
			live_deployment_with_owner(0, "other", "Update", None),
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
			live_deployment_with_owner(0, "kube-controller-manager", "Update", Some("scale")),
		),
		("controller owner", controller_owned),
	];

	for (case, live) in cases {
		assert_unsafe_autoscaled_restore(case, live).await;
	}
}

#[test]
fn replica_restore_checks_require_resource_version() {
	let live: Deployment =
		serde_json::from_value(legacy_suspended_deployment()).expect("suspended deployment");
	assert!(safe_to_restore_replicas(&live));

	let value = without_resource_version(legacy_suspended_deployment());
	let live: Deployment = serde_json::from_value(value).expect("suspended deployment");
	assert!(!safe_to_restore_replicas(&live));
}
