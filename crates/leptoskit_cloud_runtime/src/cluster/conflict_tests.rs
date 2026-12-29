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
fn authority_added_by_hand(directory: &str, extra: Value) -> Value {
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

async fn database_server(script: Script) -> TestServer {
	let (mut cluster, script, task) = server(script).await;
	cluster.secrets = SecretValues::new(BTreeMap::from([(
		"DATABASE_URL".to_owned(),
		DATABASE_URL.to_owned(),
	)]))
	.with_postgres_ca("certificates");
	(cluster, script, task)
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
			live_deployments: Some(vec![authority_added_by_hand(directory, json!({}))]),
			..Script::default()
		})
		.await;
		let applied = cluster.apply(&release()).await;

		let script = script.lock().unwrap();
		let live = &script.live_deployments.as_ref().unwrap()[0];
		let container = &live["spec"]["template"]["spec"]["containers"][0];
		applied.unwrap_or_else(|error| panic!("{directory}: {error}"));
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
		task.abort();
	}
}
