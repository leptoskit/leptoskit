//! Mock API tests for guarded recovery of the managed Postgres trust bundle.

use std::collections::BTreeMap;

use axum::http::Method;
use serde_json::Value;
use serde_json::json;

use super::fixtures::fixture;
use super::fixtures::managed_entry;
use super::fixtures::runtime_apply_fields;
use super::fixtures::status_managed;
use super::mock_api::RecordedRequest;
use super::mock_api::Script;
use super::mock_api::TestServer;
use super::mock_api::server;
use super::*;

const DATABASE_URL: &str = "postgres://env:pw@shared-rw.database.svc:5432/env?sslmode=require";
const CERTIFICATES: &str = "certificates";

fn postgres_release() -> ReleaseSpec {
	let mut release = fixture();
	release.processes[0]
		.secret_env
		.insert("DATABASE_URL".to_owned(), "DATABASE_URL".to_owned());
	release.policy.database = Some(crate::DatabaseAccess {
		namespace: "database".to_owned(),
		port: 5432,
		pooler_port: None,
	});
	release
}

fn autoscaled_postgres_release() -> ReleaseSpec {
	let mut release = postgres_release();
	release.processes[0].scale = crate::Scale {
		min: 1,
		max: 2,
		sleep: false,
	};
	release.policy.quota = crate::Quota::for_processes(&release.processes);
	release
}

async fn database_server(script: Script) -> TestServer {
	let (mut cluster, script, task) = server(script).await;
	cluster.secrets = SecretValues::new(BTreeMap::from([
		("token".to_owned(), "secret-value".to_owned()),
		("DATABASE_URL".to_owned(), DATABASE_URL.to_owned()),
	]))
	.with_postgres_ca(CERTIFICATES);
	(cluster, script, task)
}

fn rendered_deployment(cluster: &Cluster, release: &ReleaseSpec) -> Value {
	manifests(release, &cluster.profile, &cluster.secrets)
		.expect("manifests")
		.into_iter()
		.find_map(|object| match object {
			crate::kubernetes::Object::Deployment(deployment)
				if deployment.metadata.name.as_deref() == Some("app") =>
			{
				serde_json::to_value(crate::kubernetes::Object::Deployment(deployment)).ok()
			}
			_ => None,
		})
		.expect("app deployment")
}

fn token_path(tokens: &[String]) -> Value {
	let mut value = json!({});

	for token in tokens.iter().rev() {
		let mut map = serde_json::Map::new();
		map.insert(token.clone(), value);
		value = Value::Object(map);
	}

	value
}

fn key_token(key: &str, value: &str) -> String {
	let mut map = serde_json::Map::new();
	map.insert(key.to_owned(), Value::String(value.to_owned()));
	format!("k:{}", Value::Object(map))
}

fn container_tokens(container: &str, suffix: &[String]) -> Vec<String> {
	let mut tokens = vec![
		"f:spec".to_owned(),
		"f:template".to_owned(),
		"f:spec".to_owned(),
		"f:containers".to_owned(),
		key_token("name", container),
	];
	tokens.extend(suffix.iter().cloned());
	tokens
}

fn env_value_tokens(container: &str) -> Vec<String> {
	container_tokens(
		container,
		&[
			"f:env".to_owned(),
			key_token("name", "PGSSLROOTCERT"),
			"f:value".to_owned(),
		],
	)
}

fn mount_name_tokens(container: &str, mount_path: &str) -> Vec<String> {
	container_tokens(
		container,
		&[
			"f:volumeMounts".to_owned(),
			key_token("mountPath", mount_path),
			"f:name".to_owned(),
		],
	)
}

fn volume_secret_tokens(volume: &str) -> Vec<String> {
	vec![
		"f:spec".to_owned(),
		"f:template".to_owned(),
		"f:spec".to_owned(),
		"f:volumes".to_owned(),
		key_token("name", volume),
		"f:secret".to_owned(),
		"f:secretName".to_owned(),
	]
}

fn legacy_owner(manager: &str, tokens: &[String]) -> Value {
	managed_entry(manager, "Update", None, token_path(tokens))
}

fn live_with_owner(cluster: &Cluster, release: &ReleaseSpec, managed_fields: Vec<Value>) -> Value {
	let mut live = rendered_deployment(cluster, release);
	live["metadata"]["namespace"] = json!(release.environment.namespace());
	live["metadata"]["uid"] = json!("deployment");
	live["metadata"]["resourceVersion"] = json!("1");
	live["metadata"]["generation"] = json!(2);
	live["metadata"]["annotations"] = json!({"deployment.kubernetes.io/revision": "2"});
	live["metadata"]["managedFields"] = Value::Array(managed_fields);
	live["status"] = json!({"observedGeneration": 2});

	// The API server defaults a Secret volume's mode to 0644.
	for volume in live["spec"]["template"]["spec"]["volumes"]
		.as_array_mut()
		.expect("volumes")
	{
		if let Some(secret) = volume.get_mut("secret").and_then(Value::as_object_mut) {
			secret.insert("defaultMode".to_owned(), json!(420));
		}
	}

	live
}

fn find_item_mut<'a>(list: &'a mut Value, key: &str, value: &str) -> &'a mut Value {
	list.as_array_mut()
		.expect("list")
		.iter_mut()
		.find(|item| item[key].as_str() == Some(value))
		.unwrap_or_else(|| panic!("missing {key}={value}"))
}

fn container_mut(live: &mut Value) -> &mut Value {
	&mut live["spec"]["template"]["spec"]["containers"][0]
}

fn env_value_mut(live: &mut Value) -> &mut Value {
	&mut find_item_mut(&mut container_mut(live)["env"], "name", "PGSSLROOTCERT")["value"]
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
		.filter(|request| request.1.contains("/deployments/") && request.1.contains("force=true"))
		.count()
}

fn managed_entries(live: &Value) -> &[Value] {
	live["metadata"]["managedFields"]
		.as_array()
		.map(Vec::as_slice)
		.unwrap_or_default()
}

fn has_manager(live: &Value, manager: &str) -> bool {
	managed_entries(live)
		.iter()
		.any(|entry| entry["manager"] == manager)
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

fn assert_manifest_only_payload(body: &Value) {
	assert!(body.get("status").is_none());
	assert!(body.pointer("/metadata/managedFields").is_none());
	assert!(body.pointer("/metadata/annotations").is_none());
}

fn old_volume_live(
	cluster: &Cluster,
	release: &ReleaseSpec,
	manager: &str,
	secret_name: &str,
) -> Value {
	let mut live = live_with_owner(
		cluster,
		release,
		vec![
			managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields()),
			legacy_owner(manager, &volume_secret_tokens("leptoskit-postgres-ca")),
			status_managed(),
		],
	);
	find_item_mut(
		&mut live["spec"]["template"]["spec"]["volumes"],
		"name",
		"leptoskit-postgres-ca",
	)["secret"]["secretName"] = json!(secret_name);
	live
}

#[tokio::test]
async fn legacy_trust_bundle_ownership_is_recovered_with_a_guarded_force() {
	for (manager, secret_name) in [("kube", "db-ca"), ("unknown", "db-ca")] {
		let release = postgres_release();
		let probe = database_server(Script::default()).await;
		let live = old_volume_live(&probe.0, &release, manager, secret_name);
		probe.2.abort();

		let (cluster, script, task) = database_server(Script {
			live_deployments: Some(vec![live]),
			..Script::default()
		})
		.await;
		cluster.apply(&release).await.unwrap();

		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 3, "{manager}");
		assert!(!patches[0].1.contains("force=true"), "{manager}");
		assert_eq!(patches[0].2["content-type"], "application/apply-patch+yaml");
		assert!(patches[0].3.pointer("/metadata/resourceVersion").is_none());
		assert!(!patches[1].1.contains("force=true"), "{manager}");
		assert_eq!(patches[1].2["content-type"], "application/apply-patch+yaml");
		assert_eq!(patches[1].3["metadata"]["resourceVersion"], "1");
		assert_manifest_only_payload(&patches[1].3);

		let forced = patches[2];
		assert!(forced.1.contains("force=true"), "{manager}");
		assert!(
			forced.1.contains(&format!("fieldManager={FIELD_MANAGER}")),
			"{manager}"
		);
		assert_eq!(forced.2["content-type"], "application/apply-patch+yaml");
		assert_eq!(forced.3["metadata"]["resourceVersion"], "1");
		assert_manifest_only_payload(&forced.3);
		assert_eq!(deployment_gets(&script.requests).len(), 1, "{manager}");
		assert_eq!(force_requests(&script.requests), 1, "{manager}");

		let live = live_deployment_of(&script);
		assert_eq!(
			live.pointer("/spec/template/spec/volumes")
				.and_then(Value::as_array)
				.and_then(|volumes| volumes
					.iter()
					.find(|volume| volume["name"] == "leptoskit-postgres-ca"))
				.and_then(|volume| volume.pointer("/secret/secretName")),
			Some(&json!("postgres-ca")),
			"{manager}"
		);
		assert!(!has_manager(live, manager), "{manager}");
		task.abort();
	}
}

#[tokio::test]
async fn legacy_env_and_mount_ownership_on_platform_bundles_are_recovered() {
	// A platform bundle from an older directory suffix is still a coherent
	// platform bundle; only the rendered variable value conflicts.
	let release = postgres_release();
	let probe = database_server(Script::default()).await;
	let mut env_live = live_with_owner(
		&probe.0,
		&release,
		vec![
			managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields()),
			legacy_owner("kube", &env_value_tokens("app")),
			status_managed(),
		],
	);
	*env_value_mut(&mut env_live) = json!("/etc/leptoskit/postgres-ca-1/ca.crt");
	let mount = find_item_mut(
		&mut container_mut(&mut env_live)["volumeMounts"],
		"mountPath",
		"/etc/leptoskit/postgres-ca",
	);
	mount["mountPath"] = json!("/etc/leptoskit/postgres-ca-1");
	mount["name"] = json!("leptoskit-postgres-ca-1");
	let volume = find_item_mut(
		&mut env_live["spec"]["template"]["spec"]["volumes"],
		"name",
		"leptoskit-postgres-ca",
	);
	volume["name"] = json!("leptoskit-postgres-ca-1");

	let mut mount_live = live_with_owner(
		&probe.0,
		&release,
		vec![
			managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields()),
			legacy_owner(
				"unknown",
				&mount_name_tokens("app", "/etc/leptoskit/postgres-ca"),
			),
			status_managed(),
		],
	);
	let mount = find_item_mut(
		&mut container_mut(&mut mount_live)["volumeMounts"],
		"mountPath",
		"/etc/leptoskit/postgres-ca",
	);
	mount["name"] = json!("leptoskit-postgres-ca-1");
	let volume = find_item_mut(
		&mut mount_live["spec"]["template"]["spec"]["volumes"],
		"name",
		"leptoskit-postgres-ca",
	);
	volume["name"] = json!("leptoskit-postgres-ca-1");
	probe.2.abort();

	for (label, live, manager) in [("env", env_live, "kube"), ("mount", mount_live, "unknown")] {
		let (cluster, script, task) = database_server(Script {
			live_deployments: Some(vec![live]),
			..Script::default()
		})
		.await;
		cluster.apply(&release).await.unwrap();
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 3, "{label}");
		assert!(!patches[1].1.contains("force=true"), "{label}");
		assert!(patches[2].1.contains("force=true"), "{label}");
		assert_eq!(force_requests(&script.requests), 1, "{label}");

		let live = live_deployment_of(&script);
		let container = &live["spec"]["template"]["spec"]["containers"][0];
		let env = container["env"]
			.as_array()
			.unwrap()
			.iter()
			.find(|env| env["name"] == "PGSSLROOTCERT")
			.unwrap();
		assert_eq!(
			env["value"],
			json!("/etc/leptoskit/postgres-ca/ca.crt"),
			"{label}"
		);
		let mount = container["volumeMounts"]
			.as_array()
			.unwrap()
			.iter()
			.find(|mount| mount["mountPath"] == "/etc/leptoskit/postgres-ca")
			.unwrap();
		assert_eq!(mount["name"], json!("leptoskit-postgres-ca"), "{label}");
		assert!(!has_manager(live, manager), "{label}");
		drop(script);
		task.abort();
	}
}

#[tokio::test]
async fn trust_recovery_fails_closed_when_the_live_state_races_or_is_incomplete() {
	let release = postgres_release();
	let probe = database_server(Script::default()).await;
	let live = old_volume_live(&probe.0, &release, "kube", "db-ca");
	probe.2.abort();

	// A stale GET resourceVersion fails the retry precondition without forcing.
	let mut stale_live = live.clone();
	stale_live["metadata"]["resourceVersion"] = json!("2");
	let (cluster, script, task) = database_server(Script {
		live_deployments: Some(vec![stale_live]),
		stale_get_resource_version: Some("1".into()),
		..Script::default()
	})
	.await;
	let error = cluster.apply(&release).await.unwrap_err();
	assert!(matches!(error, RuntimeError::Conflict));
	{
		let script = script.lock().unwrap();
		let patches = deployment_patches(&script.requests);
		assert_eq!(patches.len(), 2);
		assert!(patches.iter().all(|patch| !patch.1.contains("force=true")));
		assert_eq!(patches[1].3["metadata"]["resourceVersion"], "1");
		assert_eq!(deployment_gets(&script.requests).len(), 1);
		assert_eq!(force_requests(&script.requests), 0);
		assert_eq!(
			live_deployment_of(&script)
				.pointer("/spec/template/spec/volumes")
				.and_then(Value::as_array)
				.and_then(|volumes| volumes
					.iter()
					.find(|volume| volume["name"] == "leptoskit-postgres-ca"))
				.and_then(|volume| volume.pointer("/secret/secretName")),
			Some(&json!("db-ca"))
		);
	}
	task.abort();

	// Missing resourceVersion metadata refuses before the retry.
	let (cluster, script, task) = database_server(Script {
		live_deployments: Some(vec![without_resource_version(live)]),
		..Script::default()
	})
	.await;
	let error = cluster.apply(&release).await.unwrap_err();
	assert!(matches!(error, RuntimeError::Conflict));
	{
		let script = script.lock().unwrap();
		assert_eq!(deployment_patches(&script.requests).len(), 1);
		assert_eq!(deployment_gets(&script.requests).len(), 1);
		assert_eq!(force_requests(&script.requests), 0);
	}
	task.abort();
}

#[tokio::test]
async fn trust_recovery_refuses_user_overrides_and_foreign_or_mixed_ownership() {
	let release = postgres_release();
	let probe = database_server(Script::default()).await;

	// A hand-added authority with a coherent custom volume is never taken over,
	// even when a legacy manager owns it.
	let mut user_live = live_with_owner(
		&probe.0,
		&release,
		vec![
			managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields()),
			legacy_owner("kube", &env_value_tokens("app")),
			status_managed(),
		],
	);
	*env_value_mut(&mut user_live) = json!("/etc/by-hand/ca.crt");
	let mount = find_item_mut(
		&mut container_mut(&mut user_live)["volumeMounts"],
		"mountPath",
		"/etc/leptoskit/postgres-ca",
	);
	mount["mountPath"] = json!("/etc/by-hand");
	mount["name"] = json!("by-hand");
	let volume = find_item_mut(
		&mut user_live["spec"]["template"]["spec"]["volumes"],
		"name",
		"leptoskit-postgres-ca",
	);
	volume["name"] = json!("by-hand");
	volume["secret"]["secretName"] = json!("by-hand");

	// A custom secret on the platform path is also a user override.
	let mut custom_secret_live = live_with_owner(
		&probe.0,
		&release,
		vec![
			managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields()),
			legacy_owner("kube", &volume_secret_tokens("leptoskit-postgres-ca")),
			status_managed(),
		],
	);
	find_item_mut(
		&mut custom_secret_live["spec"]["template"]["spec"]["volumes"],
		"name",
		"leptoskit-postgres-ca",
	)["secret"]["secretName"] = json!("by-hand");

	// A foreign manager and a legacy manager sharing the same field is mixed
	// ownership and is refused.
	let mixed_live = live_with_owner(
		&probe.0,
		&release,
		vec![
			managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields()),
			legacy_owner("kube", &volume_secret_tokens("leptoskit-postgres-ca")),
			managed_entry(
				"kubectl-edit",
				"Update",
				None,
				token_path(&volume_secret_tokens("leptoskit-postgres-ca")),
			),
			status_managed(),
		],
	);
	probe.2.abort();

	for (label, live, causes) in [
		("hand-added", user_live, None),
		("custom-secret", custom_secret_live, None),
		(
			"mixed-owner",
			mixed_live,
			Some(vec![json!({
				"reason": "FieldManagerConflict",
				"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
				"field": ".spec.template.spec.volumes[name=\"leptoskit-postgres-ca\"].secret.secretName"
			})]),
		),
	] {
		let before = live.clone();
		let (cluster, script, task) = database_server(Script {
			conflict_causes: causes,
			live_deployments: Some(vec![live]),
			..Script::default()
		})
		.await;
		let error = cluster.apply(&release).await.unwrap_err();
		assert!(matches!(error, RuntimeError::Conflict), "{label}");
		let script = script.lock().unwrap();
		assert_eq!(deployment_patches(&script.requests).len(), 1, "{label}");
		assert_eq!(deployment_gets(&script.requests).len(), 1, "{label}");
		assert_eq!(force_requests(&script.requests), 0, "{label}");
		assert_eq!(live_deployment_of(&script), &before, "{label}");
		drop(script);
		task.abort();
	}

	// A legacy manager name with the wrong operation is not recoverable.
	let mut apply_live = live_with_owner(
		&probe.0,
		&release,
		vec![
			managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields()),
			managed_entry(
				"kube",
				"Apply",
				None,
				token_path(&volume_secret_tokens("leptoskit-postgres-ca")),
			),
			status_managed(),
		],
	);
	find_item_mut(
		&mut apply_live["spec"]["template"]["spec"]["volumes"],
		"name",
		"leptoskit-postgres-ca",
	)["secret"]["secretName"] = json!("db-ca");
	probe.2.abort();
	let (cluster, script, task) = database_server(Script {
		live_deployments: Some(vec![apply_live]),
		..Script::default()
	})
	.await;
	let error = cluster.apply(&release).await.unwrap_err();
	assert!(matches!(error, RuntimeError::Conflict));
	{
		let script = script.lock().unwrap();
		assert_eq!(deployment_patches(&script.requests).len(), 1);
		assert_eq!(deployment_gets(&script.requests).len(), 1);
		assert_eq!(force_requests(&script.requests), 0);
	}
	task.abort();
}

#[tokio::test]
async fn trust_recovery_rejects_unrelated_malformed_and_mixed_conflicts() {
	let release = postgres_release();
	let probe = database_server(Script::default()).await;
	let live = old_volume_live(&probe.0, &release, "kube", "db-ca");
	probe.2.abort();

	let allowed = json!({
		"reason": "FieldManagerConflict",
		"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
		"field": ".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value"
	});

	for (label, causes, expected_gets) in [
		(
			"unrelated field",
			vec![
				allowed.clone(),
				json!({
					"reason": "FieldManagerConflict",
					"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
					"field": ".spec.template.spec.containers[name=\"app\"].image"
				}),
			],
			0,
		),
		(
			"wrong container",
			vec![json!({
				"reason": "FieldManagerConflict",
				"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
				"field": ".spec.template.spec.containers[name=\"other\"].env[name=\"PGSSLROOTCERT\"].value"
			})],
			0,
		),
		(
			"malformed empty field",
			vec![json!({
				"reason": "FieldManagerConflict",
				"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
				"field": ""
			})],
			0,
		),
		(
			"malformed reason",
			vec![json!({
				"reason": "Other",
				"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
				"field": ".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value"
			})],
			0,
		),
		(
			"malformed manager",
			vec![json!({
				"reason": "FieldManagerConflict",
				"message": "conflict with kube using apps/v1 at 2026-01-01T00:00:00Z",
				"field": ".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value"
			})],
			0,
		),
		(
			"subresource conflict",
			vec![json!({
				"reason": "FieldManagerConflict",
				"message": "conflict with \"kube-controller-manager\" with subresource \"scale\" using apps/v1",
				"field": ".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value"
			})],
			0,
		),
		(
			"mixed trust and replica",
			vec![
				allowed.clone(),
				json!({
					"reason": "FieldManagerConflict",
					"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
					"field": ".spec.replicas"
				}),
			],
			0,
		),
		("missing ownership", vec![allowed], 1),
	] {
		let mut live = live.clone();

		if label == "missing ownership" {
			live["metadata"]["managedFields"] = json!([
				managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields()),
				status_managed()
			]);
		}

		let before = live.clone();
		let (cluster, script, task) = database_server(Script {
			conflict_causes: Some(causes),
			live_deployments: Some(vec![live]),
			..Script::default()
		})
		.await;
		let error = cluster.apply(&release).await.unwrap_err();
		assert!(matches!(error, RuntimeError::Conflict), "{label}");
		let script = script.lock().unwrap();
		assert_eq!(deployment_patches(&script.requests).len(), 1, "{label}");
		assert_eq!(
			deployment_gets(&script.requests).len(),
			expected_gets,
			"{label}"
		);
		assert_eq!(force_requests(&script.requests), 0, "{label}");
		assert_eq!(live_deployment_of(&script), &before, "{label}");
		drop(script);
		task.abort();
	}
}

#[tokio::test]
async fn repeated_conflict_must_match_verified_field_and_manager_before_force() {
	let release = postgres_release();
	let probe = database_server(Script::default()).await;
	let mut live = live_with_owner(
		&probe.0,
		&release,
		vec![
			managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields()),
			legacy_owner("kube", &env_value_tokens("app")),
			status_managed(),
		],
	);
	*env_value_mut(&mut live) = json!("/etc/leptoskit/postgres-ca-1/ca.crt");
	let mount = find_item_mut(
		&mut container_mut(&mut live)["volumeMounts"],
		"mountPath",
		"/etc/leptoskit/postgres-ca",
	);
	mount["mountPath"] = json!("/etc/leptoskit/postgres-ca-1");
	mount["name"] = json!("leptoskit-postgres-ca-1");
	let volume = find_item_mut(
		&mut live["spec"]["template"]["spec"]["volumes"],
		"name",
		"leptoskit-postgres-ca",
	);
	volume["name"] = json!("leptoskit-postgres-ca-1");
	probe.2.abort();

	let first = json!({
		"reason": "FieldManagerConflict",
		"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
		"field": ".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value"
	});
	let cases = [
		(
			"changed field",
			json!({
				"reason": "FieldManagerConflict",
				"message": "conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
				"field": ".spec.template.spec.volumes[name=\"leptoskit-postgres-ca\"].secret.secretName"
			}),
		),
		(
			"changed manager",
			json!({
				"reason": "FieldManagerConflict",
				"message": "conflict with \"unknown\" using apps/v1 at 2026-01-01T00:00:00Z",
				"field": ".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value"
			}),
		),
	];

	for (label, second) in cases {
		let before = live.clone();
		let (cluster, script, task) = database_server(Script {
			live_deployments: Some(vec![live.clone()]),
			conflict_cause_rounds: Some(vec![vec![first.clone()], vec![second]]),
			..Script::default()
		})
		.await;
		let error = cluster.apply(&release).await.unwrap_err();
		assert!(matches!(error, RuntimeError::Conflict), "{label}");
		let script = script.lock().unwrap();
		assert_eq!(deployment_patches(&script.requests).len(), 2, "{label}");
		assert_eq!(deployment_gets(&script.requests).len(), 1, "{label}");
		assert_eq!(force_requests(&script.requests), 0, "{label}");
		assert_eq!(live_deployment_of(&script), &before, "{label}");
		drop(script);
		task.abort();
	}
}

#[tokio::test]
async fn trust_recovery_preserves_autoscaling() {
	let release = autoscaled_postgres_release();
	let probe = database_server(Script::default()).await;
	let mut live = live_with_owner(
		&probe.0,
		&release,
		vec![
			managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields()),
			legacy_owner("kube", &volume_secret_tokens("leptoskit-postgres-ca")),
			legacy_owner("kube", &["f:spec".to_owned(), "f:replicas".to_owned()]),
			status_managed(),
		],
	);
	find_item_mut(
		&mut live["spec"]["template"]["spec"]["volumes"],
		"name",
		"leptoskit-postgres-ca",
	)["secret"]["secretName"] = json!("db-ca");
	// Render without a pin: the autoscaler owns the live count and it is down.
	live["spec"].as_object_mut().unwrap().remove("replicas");
	live["spec"]["replicas"] = json!(0);
	probe.2.abort();

	let (cluster, script, task) = database_server(Script {
		live_deployments: Some(vec![live]),
		..Script::default()
	})
	.await;
	cluster.apply(&release).await.unwrap();
	let script = script.lock().unwrap();
	let patches = deployment_patches(&script.requests);

	// Initial conflict, guarded retry conflict, guarded force, then the
	// autoscaled restore patch.
	assert_eq!(patches.len(), 4);
	assert!(!patches[0].1.contains("force=true"));
	assert!(!patches[1].1.contains("force=true"));
	assert!(patches[2].1.contains("force=true"));
	assert_eq!(patches[3].2["content-type"], "application/merge-patch+json");
	assert_eq!(patches[3].3["spec"]["replicas"], 1);
	assert_eq!(patches[3].3["metadata"]["resourceVersion"], "2");
	assert_eq!(force_requests(&script.requests), 1);
	assert!(
		script.requests.iter().any(|request| {
			request.0 == Method::PATCH
				&& request.3["kind"] == "HorizontalPodAutoscaler"
				&& request.3["spec"]["minReplicas"] == 1
				&& request.3["spec"]["maxReplicas"] == 2
		}),
		"autoscaled recovery must reapply the HPA"
	);
	let live = live_deployment_of(&script);
	assert_eq!(live["spec"]["replicas"], 1);
	assert!(!has_manager(live, "kube"));
	task.abort();
}
