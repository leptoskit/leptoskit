//! What a release does about fields that something else set on the cluster.

use std::collections::BTreeMap;

use axum::http::Method;
use serde_json::Value;
use serde_json::json;

use super::fixtures::fixture;
use super::fixtures::live_deployment;
use super::fixtures::managed_entry;
use super::fixtures::runtime_apply_with_replicas_managed;
use super::fixtures::status_managed;
use super::mock_api::Script;
use super::mock_api::TestServer;
use super::mock_api::server;
use super::*;

const DATABASE_URL: &str = "postgres://env:hunter2@shared-rw.database.svc:5432/env?sslmode=require";
const BY_HAND: &str = "/etc/by-hand/ca.crt";
const KEPT: &str = "app keeps the PGSSLROOTCERT certificates that `kubectl-edit` set on the cluster; LeptosKit \
	will not update them when the Postgres server's authority changes";

/// A release of an app on the shared Postgres server.
fn release() -> ReleaseSpec {
	let mut release = fixture();
	release.processes[0].secret_env =
		BTreeMap::from([("DATABASE_URL".to_owned(), "DATABASE_URL".to_owned())]);
	release.policy.database = Some(crate::DatabaseAccess {
		namespace: "database".to_owned(),
		port: 5432,
		pooler_port: None,
	});
	release
}

/// The app's Deployment from before the runtime gave apps the authority:
/// someone added it with `kubectl edit`, mounted at `directory`.
fn authority_added_by_hand(directory: &str, extra: &Value) -> Value {
	let mut container = json!({
		"f:env": {
			"k:{\"name\":\"PGSSLROOTCERT\"}": {".": {}, "f:name": {}, "f:value": {}}
		},
		"f:volumeMounts": {
			format!("k:{{\"mountPath\":\"{directory}\"}}"): {
				".": {}, "f:mountPath": {}, "f:name": {}
			}
		}
	});
	container
		.as_object_mut()
		.unwrap()
		.extend(extra.as_object().unwrap().clone());
	let mut live = live_deployment(
		1,
		vec![
			runtime_apply_with_replicas_managed(),
			managed_entry(
				"kubectl-edit",
				"Update",
				None,
				json!({"f:spec": {"f:template": {"f:spec": {
					"f:containers": {"k:{\"name\":\"app\"}": container},
					"f:volumes": {"k:{\"name\":\"by-hand\"}": {".": {}, "f:name": {}, "f:secret": {}}}
				}}}}),
			),
			status_managed(),
		],
	);
	let pod = &mut live["spec"]["template"]["spec"];
	pod["containers"][0]["env"] = json!([{"name": "PGSSLROOTCERT", "value": BY_HAND}]);
	pod["containers"][0]["volumeMounts"] = json!([{"name": "by-hand", "mountPath": directory}]);
	pod["volumes"] = json!([{"name": "by-hand", "secret": {"secretName": "by-hand"}}]);
	live
}

/// What Kubernetes records of the authority someone added to `live`.
fn by_hand_mut(live: &mut Value) -> &mut Value {
	live["metadata"]["managedFields"]
		.as_array_mut()
		.unwrap()
		.iter_mut()
		.find(|entry| entry["manager"] == "kubectl-edit")
		.unwrap()
}

async fn database_server(script: Script) -> TestServer {
	let (mut cluster, script, task) = server(script).await;
	cluster.secrets = SecretValues::new(BTreeMap::from([(
		"DATABASE_URL".to_owned(),
		DATABASE_URL.to_owned(),
	)]))
	.with_postgres_ca("certificates");
	(cluster, script, task)
}

/// The resourceVersion each apply of the Deployment was locked to.
fn locked_versions(script: &Script) -> Vec<Option<&str>> {
	script
		.requests
		.iter()
		.filter(|(method, path, ..)| *method == Method::PATCH && path.contains("/deployments/"))
		.map(|(.., patch)| patch["metadata"]["resourceVersion"].as_str())
		.collect()
}

fn forced_deployments(script: &Script) -> usize {
	script
		.requests
		.iter()
		.filter(|(method, path, ..)| {
			*method == Method::PATCH
				&& path.contains("/deployments/")
				&& path.contains("force=true")
		})
		.count()
}

#[tokio::test]
async fn a_release_keeps_the_postgres_authority_someone_gave_the_deployment() {
	for directory in ["/etc/by-hand", "/etc/leptoskit/postgres-ca"] {
		let (cluster, script, task) = database_server(Script {
			live_deployments: Some(vec![authority_added_by_hand(directory, &json!({}))]),
			..Script::default()
		})
		.await;
		let applied = cluster.apply(&release()).await;

		let script = script.lock().unwrap();
		let live = &script.live_deployments.as_ref().unwrap()[0];
		let container = &live["spec"]["template"]["spec"]["containers"][0];
		let applied = applied.unwrap_or_else(|error| panic!("{directory}: {error}"));
		assert_eq!(applied.kept, [KEPT]);
		assert!(
			container["image"]
				.as_str()
				.unwrap()
				.starts_with("example.invalid/app@"),
			"{container}"
		);
		assert_eq!(
			container["env"],
			json!([{"name": "PGSSLROOTCERT", "value": BY_HAND}]),
			"{directory}"
		);
		assert_eq!(
			container["volumeMounts"][0],
			json!({"name": "by-hand", "mountPath": directory})
		);
		assert_eq!(forced_deployments(&script), 0);
		assert_eq!(locked_versions(&script), [None, Some("1"), Some("1")]);
		task.abort();
	}
}

/// Who may have set the authority, as Kubernetes records it. Nobody can look
/// on the cluster of an app that isn't theirs, so it can't matter who did.
const OWNERS: [(&str, &str); 13] = [
	("kubectl-edit", "Update"),
	("kubectl-set", "Update"),
	("kubectl-patch", "Update"),
	("kubectl-replace", "Update"),
	("kubectl-create", "Update"),
	("kubectl-client-side-apply", "Update"),
	("kubectl", "Apply"),
	("kube", "Update"),
	("unknown", "Update"),
	// Something of LeptosKit's own that wrote without applying.
	(FIELD_MANAGER, "Update"),
	(SLEEP_FIELD_MANAGER, "Update"),
	("leptoskit-cloud-worker", "Apply"),
	("dashboard", "Update"),
];

#[tokio::test]
async fn a_release_is_applied_whoever_set_the_authority() {
	let mut releases = tokio::task::JoinSet::new();

	for (manager, operation) in OWNERS {
		releases.spawn(async move {
			let mut live = authority_added_by_hand("/etc/leptoskit/postgres-ca", &json!({}));
			let owner = by_hand_mut(&mut live);
			owner["manager"] = json!(manager);
			owner["operation"] = json!(operation);

			let (cluster, script, task) = database_server(Script {
				live_deployments: Some(vec![live]),
				..Script::default()
			})
			.await;
			let applied = cluster.apply(&release()).await;
			let applied = applied.unwrap_or_else(|error| panic!("{manager}: {error}"));

			let script = script.lock().unwrap();
			let live = &script.live_deployments.as_ref().unwrap()[0];
			let container = &live["spec"]["template"]["spec"]["containers"][0];
			assert_eq!(applied.kept, [KEPT.replace("kubectl-edit", manager)]);
			assert_eq!(container["env"][0]["value"], BY_HAND, "{manager}");
			assert_eq!(forced_deployments(&script), 0, "{manager}");
			task.abort();
		});
	}

	while let Some(released) = releases.join_next().await {
		released.unwrap();
	}
}

#[tokio::test]
async fn a_release_keeps_a_variable_that_was_set_alone() {
	let mut live = authority_added_by_hand("/etc/by-hand", &json!({}));
	let container = &mut live["spec"]["template"]["spec"]["containers"][0];
	container["volumeMounts"] = json!([]);
	live["spec"]["template"]["spec"]["volumes"] = json!([]);
	let owned = &mut by_hand_mut(&mut live)["fieldsV1"]["f:spec"]["f:template"]["f:spec"];
	owned.as_object_mut().unwrap().remove("f:volumes");
	owned["f:containers"]["k:{\"name\":\"app\"}"]
		.as_object_mut()
		.unwrap()
		.remove("f:volumeMounts");

	let (cluster, script, task) = database_server(Script {
		live_deployments: Some(vec![live]),
		..Script::default()
	})
	.await;
	let applied = cluster.apply(&release()).await.unwrap();

	let script = script.lock().unwrap();
	let live = &script.live_deployments.as_ref().unwrap()[0];
	assert_eq!(applied.kept, [KEPT]);
	assert_eq!(
		live["spec"]["template"]["spec"]["containers"][0]["env"],
		json!([{"name": "PGSSLROOTCERT", "value": BY_HAND}])
	);
	assert_eq!(forced_deployments(&script), 0);
	task.abort();
}

#[test]
fn every_field_of_the_authority_can_be_left_alone() {
	let secrets = SecretValues::new(BTreeMap::from([(
		"DATABASE_URL".to_owned(),
		DATABASE_URL.to_owned(),
	)]))
	.with_postgres_ca("certificates");
	let manifest = manifests(&release(), &ClusterProfile::platform_defaults(), &secrets)
		.unwrap()
		.into_iter()
		.find(|object| object.kind() == "Deployment")
		.map(|object| serde_json::to_value(object).unwrap())
		.unwrap();
	let left_alone = |fields: &[&str]| {
		let causes: Vec<Value> = fields
			.iter()
			.map(|field| {
				json!({
					"reason": "FieldManagerConflict",
					"message": "conflict with \"unknown\" using apps/v1",
					"field": format!(".spec.template.spec.{field}")
				})
			})
			.collect();
		let status = serde_json::from_value(json!({"code": 409, "details": {"causes": causes}}));
		conflicts::without_authority(&manifest, &status.unwrap())
			.map(|without| without.manifest["spec"]["template"]["spec"].clone())
	};
	let volume = "volumes[name=\"leptoskit-postgres-ca\"]";
	let mount = "containers[name=\"app\"].volumeMounts[mountPath=\"/etc/leptoskit/postgres-ca\"]";
	let variable = "containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value";

	for field in [
		"secret",
		"secret.secretName",
		"secret.items",
		"secret.defaultMode",
	] {
		let pod = left_alone(&[&format!("{volume}.{field}")]).unwrap();
		let volumes = pod["volumes"].as_array().unwrap();
		assert!(
			volumes.contains(&json!({"name": "leptoskit-postgres-ca"})),
			"{field}: {pod}"
		);
	}

	for field in ["name", "readOnly", "subPath"] {
		let pod = left_alone(&[&format!("{mount}.{field}")]).unwrap();
		let mounts = pod["containers"][0]["volumeMounts"].as_array().unwrap();
		assert!(
			mounts.contains(&json!({"mountPath": "/etc/leptoskit/postgres-ca"})),
			"{field}: {pod}"
		);
	}

	let all = [
		variable,
		&format!("{mount}.name"),
		&format!("{volume}.secret.secretName"),
	];
	assert!(left_alone(&all).is_some());

	// Anything beside it is the release's to set.
	for other in [
		"containers[name=\"app\"].image",
		"volumes[name=\"data\"].secret",
	] {
		assert!(left_alone(&[variable, other]).is_none(), "{other}");
	}
}

#[tokio::test]
async fn a_release_keeps_the_certificates_volume_someone_set_under_the_same_name() {
	let volume = json!({"name": "leptoskit-postgres-ca", "secret": {"secretName": "by-hand"}});
	let mount = json!({
		"name": "leptoskit-postgres-ca",
		"mountPath": "/etc/leptoskit/postgres-ca",
		"readOnly": true
	});
	let mut live = authority_added_by_hand("/etc/leptoskit/postgres-ca", &json!({}));
	let pod = &mut live["spec"]["template"]["spec"];
	pod["containers"][0]["env"][0]["value"] = json!("/etc/leptoskit/postgres-ca/ca.crt");
	pod["containers"][0]["volumeMounts"] = json!([mount]);
	pod["volumes"] = json!([volume]);
	by_hand_mut(&mut live)["fieldsV1"]["f:spec"]["f:template"]["f:spec"]["f:volumes"] = json!({
		"k:{\"name\":\"leptoskit-postgres-ca\"}": {
			".": {}, "f:name": {}, "f:secret": {"f:secretName": {}}
		}
	});

	let (cluster, script, task) = database_server(Script {
		live_deployments: Some(vec![live]),
		..Script::default()
	})
	.await;
	let applied = cluster.apply(&release()).await.unwrap();

	let script = script.lock().unwrap();
	let live = &script.live_deployments.as_ref().unwrap()[0];
	let pod = &live["spec"]["template"]["spec"];
	assert_eq!(applied.kept, [KEPT]);
	assert_eq!(pod["volumes"][0], volume);
	assert_eq!(pod["containers"][0]["volumeMounts"][0], mount);
	assert_eq!(forced_deployments(&script), 0);
	assert_eq!(locked_versions(&script), [None, Some("1"), Some("1")]);
	task.abort();
}

#[tokio::test]
async fn a_change_while_the_authority_is_kept_refuses_the_release() {
	let error = refused(
		&release(),
		Script {
			live_deployments: Some(vec![authority_added_by_hand("/etc/by-hand", &json!({}))]),
			// It has changed again by the time the runtime writes.
			stale_get_resource_version: Some("0".to_owned()),
			..Script::default()
		},
	)
	.await;
	assert_eq!(
		error,
		"Deployment/app is in conflict: it was changed while the release was applied; deploy again"
	);
}

async fn refused(release: &ReleaseSpec, script: Script) -> String {
	let before = script.live_deployments.clone();
	let (cluster, script, task) = database_server(script).await;
	let error = cluster.apply(release).await.unwrap_err();
	assert!(matches!(error, RuntimeError::Conflict { .. }), "{error}");

	let script = script.lock().unwrap();
	assert_eq!(script.live_deployments, before);
	assert_eq!(forced_deployments(&script), 0);
	task.abort();
	error.to_string()
}

#[tokio::test]
async fn a_change_the_release_would_undo_refuses_it_and_is_named() {
	let live = authority_added_by_hand("/etc/by-hand", &json!({"f:image": {}}));
	let error = refused(
		&release(),
		Script {
			live_deployments: Some(vec![live]),
			..Script::default()
		},
	)
	.await;
	assert_eq!(
		error,
		"Deployment/app is in conflict: something else has set fields that this release sets too. \
		 Contact LeptosKit Cloud support with this message: \
		 `.spec.template.spec.containers[name=\"app\"].image` belongs to `kubectl-edit`, \
		 `.spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value` belongs \
		 to `kubectl-edit`"
	);
}

#[tokio::test]
async fn an_authority_of_the_releases_own_does_not_give_way() {
	let mut release = release();
	release.processes[0]
		.env
		.insert("PGSSLROOTCERT".to_owned(), "/app/ca.crt".to_owned());
	let error = refused(
		&release,
		Script {
			live_deployments: Some(vec![authority_added_by_hand("/etc/by-hand", &json!({}))]),
			..Script::default()
		},
	)
	.await;
	assert!(
		error.contains("env[name=\"PGSSLROOTCERT\"].value"),
		"{error}"
	);
}

#[tokio::test]
async fn a_conflict_on_any_object_names_it_and_never_what_is_in_it() {
	let error = refused(
		&release(),
		Script {
			refused: Some((
				"/secrets/app-secrets",
				vec![json!({
					"reason": "FieldManagerConflict",
					"message": "conflict with \"kubectl-patch\" using v1 at 2026-01-01T00:00:00Z",
					"field": ".data.DATABASE_URL"
				})],
			)),
			..Script::default()
		},
	)
	.await;
	assert!(
		error.starts_with("Secret/app-secrets is in conflict")
			&& error.contains("`.data.DATABASE_URL` belongs to `kubectl-patch`"),
		"{error}"
	);
	assert!(!error.contains("hunter2"), "{error}");
}

#[test]
fn a_conflict_says_who_scales_leaves_out_values_and_stays_short() {
	let cause = |field: &str, message: &str| json!({"reason": "FieldManagerConflict", "field": field, "message": message});
	let error = |causes: Vec<Value>| {
		let status = serde_json::from_value(json!({
			"status": "Failure",
			"message": "secret-value",
			"reason": "Conflict",
			"code": 409,
			"details": {"causes": causes}
		}))
		.unwrap();
		write_error("Deployment", "app", kube::Error::Api(Box::new(status))).to_string()
	};

	assert!(
		error(vec![cause(
			".spec.replicas",
			"conflict with \"kube-controller-manager\" with subresource \"scale\" using apps/v1",
		)])
		.contains("`.spec.replicas` belongs to `kube-controller-manager` (scale)")
	);

	let set = error(vec![cause(
		".metadata.finalizers[=\"secret-value\"]",
		"secret-value",
	)]);
	assert!(
		set.contains("`.metadata.finalizers[…]` belongs to something else"),
		"{set}"
	);
	assert!(!set.contains("secret-value"));

	let many = error(vec![cause(".spec.x", "conflict with \"other\""); 7]);
	assert_eq!(many.matches("`.spec.x`").count(), 5, "{many}");
	assert!(many.contains("and 2 more"), "{many}");
	assert!(many.find("Contact LeptosKit Cloud support") < many.find("`.spec.x`"));

	// Without a field, it is only that the object changed since it was read.
	assert_eq!(
		error(Vec::new()),
		"Deployment/app is in conflict: it was changed while the release was applied; deploy again"
	);
}
