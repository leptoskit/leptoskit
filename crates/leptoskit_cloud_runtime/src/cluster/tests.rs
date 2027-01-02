use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use axum::Router;
use axum::extract::State;
use axum::http::Method;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::any;
use serde_json::Value;
use serde_json::json;

use super::fixtures::deployment;
use super::fixtures::fixture;
use super::fixtures::pod;
use super::fixtures::set;
use super::mock_api::Scaler;
use super::mock_api::Script;
use super::mock_api::server;
use super::*;

const TEST_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Each release lists the environment's objects of every kind to delete
/// what it no longer names, except volumes (never pruned) and Secrets
/// (write-only: created, patched, and deleted by deterministic name without
/// ever listing or reading Secret payloads).
#[test]
fn the_worker_may_apply_and_prune_every_kind_it_manages() {
	let (role, _) = crate::kubernetes::worker_rbac("kube-system", "leptoskit-cloud-worker");
	let rules = role.rules.unwrap();
	let allows = |group: &str, plural: &str, verb: &str| {
		rules.iter().any(|rule| {
			let names = |list: &Option<Vec<String>>, name: &str| {
				list.iter().flatten().any(|entry| entry == name)
			};
			names(&rule.api_groups, group)
				&& names(&rule.resources, plural)
				&& rule.verbs.iter().any(|entry| entry == verb)
		})
	};

	for resource in RESOURCES {
		// Volumes are never listed or deleted; Secrets are write-only (never
		// listed, read, or watched).
		let verbs: &[&str] = match resource.kind {
			"PersistentVolumeClaim" => &["create", "patch"],
			"Secret" => &["create", "patch", "delete"],
			_ => &["list", "create", "patch", "delete"],
		};

		for verb in verbs {
			assert!(
				allows(resource.group, resource.plural, verb),
				"the worker may not {verb} {}",
				resource.plural
			);
		}
	}

	for forbidden in ["get", "list", "watch", "*"] {
		assert!(
			!allows("", "secrets", forbidden),
			"the worker must not {forbidden} secrets"
		);
	}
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
			"forbidden" => matches!(error, RuntimeError::Forbidden { .. }),
			"conflict" => matches!(error, RuntimeError::Conflict { .. }),
			"unavailable" => matches!(error, RuntimeError::Unavailable),
			_ => matches!(error, RuntimeError::Other(_)),
		});
	}
}

#[test]
fn a_refused_call_names_what_the_role_lacks_and_nothing_else() {
	const USER: &str = "User \"system:serviceaccount:kube-system:leptoskit-cloud-worker\"";

	for (code, message, expected) in [
		(
			403,
			format!(
				"deployments.apps \"secret-value\" is forbidden: {USER} cannot get resource \
				 \"deployments\" in API group \"apps\" in the namespace \"secret-value\""
			),
			"the worker's role does not allow it to get `deployments` in `apps`",
		),
		(
			403,
			format!(
				"pods \"secret-value\" is forbidden: {USER} cannot get resource \"pods/log\" in \
				 API group \"\" in the namespace \"secret-value\""
			),
			"the worker's role does not allow it to get `pods/log`",
		),
		(
			403,
			"services \"secret-value\" is forbidden: exceeded quota: secret-value".to_owned(),
			"it would go over the environment's quota",
		),
		(
			403,
			"a webhook cannot get resource \"secret value\" in API group \"\"".to_owned(),
			"the cluster does not allow it",
		),
		(
			401,
			"secret-value".to_owned(),
			"the cluster did not accept the worker's credentials",
		),
	] {
		let status = json!({"code": code, "message": message, "status": "Failure"});
		let error = api_error(kube::Error::Api(Box::new(
			serde_json::from_value(status).unwrap(),
		)));

		assert_eq!(
			error.to_string(),
			format!(
				"the runtime refused the call: {expected}. Contact LeptosKit Cloud support with \
				 this message"
			)
		);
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
			.any(|request| request.0 == Method::GET && request.1.contains("/secrets")),
		"apply must never GET or LIST secrets"
	);
	let deleted_paths: Vec<&str> = script
		.requests
		.iter()
		.filter(|request| request.0 == Method::DELETE)
		.map(|request| request.1.split('?').next().unwrap())
		.collect();
	// Only unused fixed secret names may be deterministically deleted; no
	// desired object (including `app-secrets`) may be pruned.
	let ns = spec.environment.namespace();
	let expected_fixed = [
		format!("/api/v1/namespaces/{ns}/secrets/db-credentials"),
		format!("/api/v1/namespaces/{ns}/secrets/image-pull"),
		format!("/api/v1/namespaces/{ns}/secrets/postgres-ca"),
	];
	let expected_refs: Vec<&str> = expected_fixed.iter().map(String::as_str).collect();
	assert_eq!(deleted_paths, expected_refs);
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

fn fixture_live_deployment(
	namespace: &str,
	name: &str,
	labels: Value,
	owner_references: Option<Value>,
) -> Value {
	let mut value = serde_json::to_value(deployment()).expect("deployment value");
	value["metadata"]["name"] = json!(name);
	value["metadata"]["namespace"] = json!(namespace);
	value["metadata"]["resourceVersion"] = json!("1");
	value["metadata"]["labels"] = labels;
	value["metadata"]["managedFields"] = json!([
		fixtures::runtime_apply_managed(),
		fixtures::status_managed(),
	]);

	if let Some(owners) = owner_references {
		value["metadata"]["ownerReferences"] = owners;
	}

	value
}

#[tokio::test]
async fn prune_deletes_removed_process_and_fixed_secrets_without_listing_secrets() {
	let mut spec = fixture();
	let mut plain = spec.processes[0].clone();
	plain.name = "plain".to_owned();
	plain.kind = crate::ProcessKind::Service;
	plain.secret_env.clear();
	spec.processes.push(plain);
	spec.policy.quota = crate::Quota::for_processes(&spec.processes);

	let ns = spec.environment.namespace();
	let live_deployments = vec![
		fixture_live_deployment(&ns, "app", json!({MANAGED: OWNER}), None),
		fixture_live_deployment(&ns, "plain", json!({MANAGED: OWNER}), None),
		fixture_live_deployment(&ns, "old-worker", json!({MANAGED: OWNER}), None),
		fixture_live_deployment(&ns, "foreign-app", json!({MANAGED: "other"}), None),
		fixture_live_deployment(
			&ns,
			"owned-app",
			json!({MANAGED: OWNER}),
			Some(json!([{
				"apiVersion": "apps/v1",
				"kind": "Controller",
				"name": "parent",
				"uid": "parent-uid"
			}])),
		),
	];

	let (cluster, script, task) = server(Script {
		live_deployments: Some(live_deployments),
		not_found_deletes: vec![
			"/secrets/postgres-ca".to_owned(),
			"/secrets/image-pull".to_owned(),
			"/secrets/plain-secrets".to_owned(),
		],
		..Default::default()
	})
	.await;

	cluster.apply(&spec).await.unwrap();

	let script = script.lock().unwrap();
	assert!(
		!script
			.requests
			.iter()
			.any(|(method, path, ..)| *method == Method::GET && path.contains("/secrets")),
		"must issue zero GET requests to /secrets"
	);

	let deleted_paths: Vec<&str> = script
		.requests
		.iter()
		.filter(|(method, ..)| *method == Method::DELETE)
		.map(|(_, path, ..)| path.split('?').next().unwrap())
		.collect();

	for expected in [
		format!("/api/v1/namespaces/{ns}/secrets/old-worker-secrets"),
		format!("/api/v1/namespaces/{ns}/secrets/plain-secrets"),
		format!("/api/v1/namespaces/{ns}/secrets/db-credentials"),
		format!("/api/v1/namespaces/{ns}/secrets/postgres-ca"),
		format!("/api/v1/namespaces/{ns}/secrets/image-pull"),
		format!("/apis/apps/v1/namespaces/{ns}/deployments/old-worker"),
	] {
		assert!(
			deleted_paths.contains(&expected.as_str()),
			"missing expected delete {expected} in {deleted_paths:?}"
		);
	}

	let secret_pos = deleted_paths
		.iter()
		.position(|p| p.ends_with("/secrets/old-worker-secrets"))
		.unwrap();
	let deploy_pos = deleted_paths
		.iter()
		.position(|p| p.ends_with("/deployments/old-worker"))
		.unwrap();
	assert!(secret_pos < deploy_pos);

	for preserved in [
		"/secrets/app-secrets",
		"/secrets/foreign-app-secrets",
		"/secrets/owned-app-secrets",
	] {
		assert!(
			!deleted_paths.iter().any(|p| p.ends_with(preserved)),
			"must not delete {preserved}: {deleted_paths:?}"
		);
	}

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
async fn a_renewed_postgres_authority_changes_only_a_secret_that_is_there() {
	let environment = fixture().environment;

	for (code, renewed) in [(None, true), (Some(404), true), (Some(403), false)] {
		let (cluster, script, task) = server(Script {
			code,
			..Script::default()
		})
		.await;
		let answer = cluster.renew_postgres_ca(&environment, "renewed").await;
		assert_eq!(answer.is_ok(), renewed, "{code:?}: {answer:?}");

		let requests = script.lock().unwrap().requests.clone();
		assert_eq!(requests.len(), 1);
		let (method, uri, headers, body) = &requests[0];
		assert_eq!(method, Method::PATCH);
		assert_eq!(
			uri.trim_end_matches('?'),
			format!(
				"/api/v1/namespaces/{}/secrets/postgres-ca",
				environment.namespace()
			)
		);
		// A merge, which never creates: server-side apply would.
		assert_eq!(headers["content-type"], "application/merge-patch+json");
		assert_eq!(body, &json!({"stringData": {"ca.crt": "renewed"}}));
		task.abort();
	}
}

#[tokio::test]
async fn a_release_after_a_renewal_may_bring_another_authority() {
	let mut release = fixture();
	release.processes[0].secret_env =
		BTreeMap::from([("DATABASE_URL".to_owned(), "DATABASE_URL".to_owned())]);
	release.policy.database = Some(crate::DatabaseAccess {
		namespace: "database".to_owned(),
		port: 5432,
		pooler_port: None,
	});
	let values = |certificates: &str| {
		SecretValues::new(BTreeMap::from([(
			"DATABASE_URL".to_owned(),
			"postgres://env:pw@shared-rw.database.svc:5432/env?sslmode=require".to_owned(),
		)]))
		.with_postgres_ca(certificates)
	};
	let (mut cluster, script, task) = server(Script::default()).await;

	cluster.secrets = values("first");
	cluster.apply(&release).await.unwrap();
	cluster
		.renew_postgres_ca(&release.environment, "renewed")
		.await
		.unwrap();
	cluster.secrets = values("renewed again");
	cluster.apply(&release).await.unwrap();

	// The authority alone is taken over. A conflict anywhere else is news.
	let requests = script.lock().unwrap().requests.clone();
	let forced: Vec<_> = requests
		.iter()
		.filter(|request| request.1.contains("force=true"))
		.map(|request| request.1.split('?').next().unwrap())
		.collect();
	let authority = format!(
		"/api/v1/namespaces/{}/secrets/postgres-ca",
		release.environment.namespace()
	);
	assert_eq!(forced, [authority.as_str(), authority.as_str()]);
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
			// It waits for all of it.
			deadline: Some(Duration::from_millis(700)),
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
async fn an_image_whose_user_cannot_be_checked_fails_at_once_and_says_what_to_write() {
	let (cluster, _, task) = server(Script {
		reason: Some("CreateContainerConfigError: container has runAsNonRoot".into()),
		deadline: Some(Duration::from_secs(60)),
		..Default::default()
	})
	.await;
	let error = tokio::time::timeout(Duration::from_secs(20), cluster.apply(&fixture()))
		.await
		.expect("it waited for its deadline")
		.unwrap_err();

	assert!(
		matches!(&error, RuntimeError::NotReady { process, reason }
			if process == "app" && reason.contains("`USER 10001`") && reason.contains("runAsNonRoot")),
		"{error}"
	);
	task.abort();
}

/// The names a script's requests asked to delete.
fn deletes(script: &Script) -> Vec<&str> {
	script
		.requests
		.iter()
		.filter(|request| request.0 == Method::DELETE)
		.filter_map(|request| request.1.split('?').next())
		.filter_map(|path| path.rsplit('/').next())
		.collect()
}

#[tokio::test]
async fn a_release_that_never_becomes_ready_deletes_nothing_the_last_one_serves_with() {
	let (cluster, script, task) = server(Script {
		prune: true,
		reason: Some("CrashLoopBackOff".into()),
		..Default::default()
	})
	.await;

	cluster.apply(&fixture()).await.unwrap_err();
	assert_eq!(deletes(&script.lock().unwrap()), Vec::<&str>::new());
	task.abort();
}

#[tokio::test]
async fn a_dropped_autoscaler_goes_before_the_wait_only_from_a_process_the_release_keeps() {
	let (cluster, script, task) = server(Script {
		autoscalers: true,
		reason: Some("CrashLoopBackOff".into()),
		..Default::default()
	})
	.await;
	let kept = fixture();
	cluster.apply(&kept).await.unwrap_err();
	assert!(deletes(&script.lock().unwrap()).contains(&"app"));

	script.lock().unwrap().requests.clear();
	let mut renamed = fixture();
	renamed.processes[0].name = "web".to_owned();
	cluster.apply(&renamed).await.unwrap_err();
	assert_eq!(deletes(&script.lock().unwrap()), Vec::<&str>::new());
	task.abort();
}

#[tokio::test]
async fn an_api_server_that_stops_answering_for_a_moment_does_not_end_the_rollout() {
	let (cluster, script, task) = server(Script {
		outage: 2,
		deadline: Some(Duration::from_secs(5)),
		..Default::default()
	})
	.await;

	cluster.apply(&fixture()).await.unwrap();
	assert_eq!(script.lock().unwrap().outage, 0);
	task.abort();
}

#[tokio::test]
async fn a_dropped_request_while_cleaning_up_does_not_fail_a_release_that_serves() {
	let (cluster, script, task) = server(Script {
		prune: true,
		failed_deletes: 1,
		deadline: Some(Duration::from_secs(5)),
		..Default::default()
	})
	.await;

	cluster.apply(&fixture()).await.unwrap();
	assert_eq!(script.lock().unwrap().failed_deletes, 0);
	task.abort();
}

/// The fixture's app, on a plan where it sleeps when idle.
fn sleeper() -> ReleaseSpec {
	let mut spec = fixture();
	spec.processes[0].scale = crate::Scale {
		min: 0,
		max: 3,
		sleep: true,
	};
	spec.routes = vec![crate::Route {
		hostname: "app.example.com".to_owned(),
		path_prefix: "/".to_owned(),
		process: "app".to_owned(),
		strip_cookies: false,
		tls: crate::Tls::Wildcard,
	}];
	spec.policy.quota = crate::Quota::for_processes(&spec.processes);
	spec
}

#[tokio::test]
async fn a_process_that_sleeps_is_started_before_its_release_is_live() {
	let (cluster, script, task) = server(Script {
		scaler: Some(Scaler::Works),
		failed_sleeps: 1,
		deadline: Some(Duration::from_secs(5)),
		..Default::default()
	})
	.await;

	cluster.apply(&sleeper()).await.unwrap();
	let script = script.lock().unwrap();
	assert!(script.polls >= 3, "it was waited for");
	assert_eq!(
		script.minimums(),
		[1, 0, 0],
		"started, then let sleep, which the API server didn't take at first"
	);
	let sleeps = script
		.requests
		.iter()
		.rfind(|request| request.3["kind"] == "ScaledObject")
		.unwrap();
	assert_eq!(sleeps.3["spec"]["maxReplicaCount"], 3);
	task.abort();
}

#[tokio::test]
async fn a_version_that_cannot_start_fails_its_release_and_is_not_kept_awake() {
	let (cluster, script, task) = server(Script {
		scaler: Some(Scaler::Works),
		reason: Some("CrashLoopBackOff".into()),
		..Default::default()
	})
	.await;

	assert!(matches!(
		cluster.apply(&sleeper()).await,
		Err(RuntimeError::NotReady { process, reason })
			if process == "app" && reason.contains("CrashLoopBackOff")
	));
	assert_eq!(script.lock().unwrap().minimums(), [1, 0]);
	task.abort();
}

#[tokio::test]
async fn a_process_nothing_starts_is_not_called_live() {
	let (cluster, script, task) = server(Script {
		scaler: Some(Scaler::Down),
		..Default::default()
	})
	.await;

	assert!(matches!(
		cluster.apply(&sleeper()).await,
		Err(RuntimeError::NotReady { reason, .. }) if reason == "the cluster has not started it"
	));
	assert_eq!(script.lock().unwrap().minimums(), [1, 0]);
	task.abort();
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
			(503, RuntimeError::Unavailable) | (403, RuntimeError::Forbidden { .. })
		));
		task.abort();
	}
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
	let mut node_stats = BTreeMap::new();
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
		let mut node_stats = BTreeMap::new();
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

	let mut node_stats = BTreeMap::new();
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
	cluster.begin_scrape_tick();
	let observed = cluster.status(&environment).await.unwrap();
	assert_eq!(observed.egress_bytes, Some(300_000));

	// When Prometheus returns 500, Cluster gracefully falls back to kubelet
	// summary proxy.
	*prom_state.lock().unwrap() = (StatusCode::INTERNAL_SERVER_ERROR, "oops".to_owned());
	cluster.begin_scrape_tick();
	let observed = cluster.status(&environment).await.unwrap();
	assert_eq!(observed.egress_bytes, Some(42_000));

	prom_task.abort();
	api_task.abort();
}

fn environment_with_id(id: u128, slug: &str) -> EnvironmentRef {
	let mut env = fixture().environment;
	env.environment.id = uuid::Uuid::from_u128(id);
	env.environment.slug = slug.to_owned();
	env
}

struct CountingPromState {
	hits: AtomicUsize,
	body: Mutex<String>,
	delay: Duration,
}

async fn spawn_counting_prometheus(
	initial_body: String,
	delay: Duration,
) -> (String, Arc<CountingPromState>, tokio::task::JoinHandle<()>) {
	let state = Arc::new(CountingPromState {
		hits: AtomicUsize::new(0),
		body: Mutex::new(initial_body),
		delay,
	});
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let app = Router::new()
		.fallback(any(
			|State(state): State<Arc<CountingPromState>>| async move {
				state.hits.fetch_add(1, Ordering::SeqCst);
				let body = state.body.lock().unwrap().clone();
				if !state.delay.is_zero() {
					tokio::time::sleep(state.delay).await;
				}
				(StatusCode::OK, body).into_response()
			},
		))
		.with_state(Arc::clone(&state));
	let task = tokio::spawn(async move {
		axum::serve(listener, app).await.unwrap();
	});
	(format!("http://{addr}/metrics"), state, task)
}

#[tokio::test]
async fn prometheus_scrape_cache_coalesces_concurrent_environments_and_refreshes_next_tick() {
	let alpha = environment_with_id(10, "alpha");
	let beta = environment_with_id(11, "beta");
	let gamma = environment_with_id(12, "gamma");
	let ns_alpha = alpha.namespace();
	let ns_beta = beta.namespace();
	let ns_gamma = gamma.namespace();

	let tick_one_body = format!(
		"unrelated_cluster_metric{{foo=\"bar\"}} 123\n\
		 container_network_transmit_bytes_total{{namespace=\"{ns_alpha}\",pod=\"app-0\",interface=\"eth0\"}} 1000\n\
		 container_network_transmit_bytes_total{{namespace=\"{ns_alpha}\",pod=\"app-1\",interface=\"eth0\"}} 500\n\
		 container_network_transmit_bytes_total{{namespace=\"{ns_beta}\",pod=\"app-0\",interface=\"eth0\"}} 2500\n\
		 traefik_service_bytes_total{{service=\"{ns_gamma}-app-8080@kubernetes\",direction=\"out\"}} 700\n"
	);
	let (prom_url, prom_state, prom_task) =
		spawn_counting_prometheus(tick_one_body, Duration::from_millis(25)).await;
	let (cluster, _, api_task) = server(Script::default()).await;
	let cluster = cluster.with_egress_metrics_url(prom_url);

	// Observing 3 environments concurrently in one tick triggers only 1 HTTP
	// scrape of the cluster-wide Prometheus endpoint.
	let (obs_alpha, obs_beta, obs_gamma) = tokio::try_join!(
		cluster.status(&alpha),
		cluster.status(&beta),
		cluster.status(&gamma),
	)
	.unwrap();
	assert_eq!(obs_alpha.egress_bytes, Some(1_500));
	assert_eq!(obs_beta.egress_bytes, Some(2_500));
	assert_eq!(obs_gamma.egress_bytes, Some(700));
	assert_eq!(prom_state.hits.load(Ordering::SeqCst), 1);

	// Before invalidation, the cached snapshot continues serving without
	// another HTTP request.
	*prom_state.body.lock().unwrap() = format!(
		"container_network_transmit_bytes_total{{namespace=\"{ns_alpha}\",pod=\"app-0\",interface=\"eth0\"}} 4000\n\
		 container_network_transmit_bytes_total{{namespace=\"{ns_beta}\",pod=\"app-0\",interface=\"eth0\"}} 6000\n\
		 traefik_service_bytes_total{{service=\"{ns_gamma}-app-8080@kubernetes\",direction=\"out\"}} 900\n"
	);
	assert_eq!(
		cluster.status(&alpha).await.unwrap().egress_bytes,
		Some(1_500)
	);
	assert_eq!(prom_state.hits.load(Ordering::SeqCst), 1);

	// Advancing to the next scrape tick invalidates the cache and refreshes
	// once for all 3 environments.
	cluster.begin_scrape_tick();
	let (obs_alpha, obs_beta, obs_gamma) = tokio::try_join!(
		cluster.status(&alpha),
		cluster.status(&beta),
		cluster.status(&gamma),
	)
	.unwrap();
	assert_eq!(obs_alpha.egress_bytes, Some(4_000));
	assert_eq!(obs_beta.egress_bytes, Some(6_000));
	assert_eq!(obs_gamma.egress_bytes, Some(900));
	assert_eq!(prom_state.hits.load(Ordering::SeqCst), 2);

	prom_task.abort();
	api_task.abort();
}

#[tokio::test]
async fn prometheus_scrape_cache_refreshes_after_ttl_expiry() {
	let alpha = environment_with_id(20, "alpha");
	let ns_alpha = alpha.namespace();
	let (prom_url, prom_state, prom_task) = spawn_counting_prometheus(
		format!("leptoskit_egress_bytes_total{{namespace=\"{ns_alpha}\"}} 1000\n"),
		Duration::ZERO,
	)
	.await;
	let (cluster, _, api_task) = server(Script::default()).await;
	let cluster = cluster
		.with_egress_metrics_url(prom_url)
		.with_egress_scrape_cache_ttl(Duration::from_millis(40));

	assert_eq!(
		cluster.status(&alpha).await.unwrap().egress_bytes,
		Some(1_000)
	);
	assert_eq!(prom_state.hits.load(Ordering::SeqCst), 1);

	*prom_state.body.lock().unwrap() =
		format!("leptoskit_egress_bytes_total{{namespace=\"{ns_alpha}\"}} 2500\n");
	tokio::time::sleep(Duration::from_millis(60)).await;

	assert_eq!(
		cluster.status(&alpha).await.unwrap().egress_bytes,
		Some(2_500)
	);
	assert_eq!(prom_state.hits.load(Ordering::SeqCst), 2);

	prom_task.abort();
	api_task.abort();
}

#[tokio::test]
async fn kubelet_scrape_cache_fetches_each_node_once_per_tick_and_refreshes_on_invalidation() {
	let alpha = environment_with_id(30, "alpha");
	let beta = environment_with_id(31, "beta");
	let gamma = environment_with_id(32, "gamma");
	let ns_alpha = alpha.namespace();
	let ns_beta = beta.namespace();
	let ns_gamma = gamma.namespace();

	let mut namespace_pods = BTreeMap::new();
	namespace_pods.insert(
		ns_alpha.clone(),
		vec![
			scheduled_pod("alpha-0", Some("node-a")),
			scheduled_pod("alpha-1", Some("node-b")),
		],
	);
	namespace_pods.insert(
		ns_beta.clone(),
		vec![scheduled_pod("beta-0", Some("node-a"))],
	);
	namespace_pods.insert(
		ns_gamma.clone(),
		vec![scheduled_pod("gamma-0", Some("node-b"))],
	);

	let mut node_stats = BTreeMap::new();
	node_stats.insert(
		"node-a".to_owned(),
		(
			StatusCode::OK,
			json!({
				"pods": [
					{"podRef": {"name": "alpha-0", "namespace": ns_alpha}, "network": {"txBytes": 1_000}},
					{"podRef": {"name": "beta-0", "namespace": ns_beta}, "network": {"txBytes": 2_000}}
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
					{"podRef": {"name": "alpha-1", "namespace": ns_alpha}, "network": {"txBytes": 300}},
					{"podRef": {"name": "gamma-0", "namespace": ns_gamma}, "network": {"txBytes": 4_000}}
				]
			}),
		),
	);

	let (cluster, script, api_task) = server(Script {
		namespace_pods,
		node_stats,
		..Default::default()
	})
	.await;

	let count_node_proxy = |node: &str| {
		let target = format!("/api/v1/nodes/{node}/proxy/stats/summary");
		script
			.lock()
			.unwrap()
			.requests
			.iter()
			.filter(|(_, path, ..)| path == &target)
			.count()
	};

	let (obs_alpha, obs_beta, obs_gamma) = tokio::try_join!(
		cluster.status(&alpha),
		cluster.status(&beta),
		cluster.status(&gamma),
	)
	.unwrap();
	assert_eq!(obs_alpha.egress_bytes, Some(1_300));
	assert_eq!(obs_beta.egress_bytes, Some(2_000));
	assert_eq!(obs_gamma.egress_bytes, Some(4_000));
	assert_eq!(count_node_proxy("node-a"), 1);
	assert_eq!(count_node_proxy("node-b"), 1);

	// Update kubelet stats and begin a fresh scrape tick.
	{
		let mut guard = script.lock().unwrap();
		guard.node_stats.insert(
			"node-a".to_owned(),
			(
				StatusCode::OK,
				json!({
					"pods": [
						{"podRef": {"name": "alpha-0", "namespace": ns_alpha}, "network": {"txBytes": 5_000}},
						{"podRef": {"name": "beta-0", "namespace": ns_beta}, "network": {"txBytes": 6_000}}
					]
				}),
			),
		);
		guard.node_stats.insert(
			"node-b".to_owned(),
			(
				StatusCode::OK,
				json!({
					"pods": [
						{"podRef": {"name": "alpha-1", "namespace": ns_alpha}, "network": {"txBytes": 700}},
						{"podRef": {"name": "gamma-0", "namespace": ns_gamma}, "network": {"txBytes": 8_000}}
					]
				}),
			),
		);
	}
	cluster.begin_scrape_tick();

	let (obs_alpha, obs_beta, obs_gamma) = tokio::try_join!(
		cluster.status(&alpha),
		cluster.status(&beta),
		cluster.status(&gamma),
	)
	.unwrap();
	assert_eq!(obs_alpha.egress_bytes, Some(5_700));
	assert_eq!(obs_beta.egress_bytes, Some(6_000));
	assert_eq!(obs_gamma.egress_bytes, Some(8_000));
	assert_eq!(count_node_proxy("node-a"), 2);
	assert_eq!(count_node_proxy("node-b"), 2);

	api_task.abort();
}

#[tokio::test]
async fn status_then_logs_reuses_observed_pods_and_reads_pod_logs_deterministically() {
	let environment = environment_with_id(40, "logs");
	let ns = environment.namespace();
	let pods = (0..6)
		.map(|idx| scheduled_pod(&format!("pod-{idx}"), None))
		.collect();

	let mut pod_logs = BTreeMap::new();
	pod_logs.insert(
		"pod-0".to_owned(),
		"2026-01-01T00:00:05Z tie-zero\n2026-01-01T00:00:03Z first-same-ms\n2026-01-01T00:00:03Z second-same-ms\n"
			.to_owned(),
	);
	pod_logs.insert(
		"pod-1".to_owned(),
		"2026-01-01T00:00:05Z tie-one\n".to_owned(),
	);
	pod_logs.insert(
		"pod-2".to_owned(),
		"2026-01-01T00:00:06Z newest-two secret-value\n".to_owned(),
	);
	pod_logs.insert(
		"pod-3".to_owned(),
		"2026-01-01T00:00:04Z mid-three\n".to_owned(),
	);
	pod_logs.insert(
		"pod-4".to_owned(),
		"2026-01-01T00:00:02Z older-four\n".to_owned(),
	);
	pod_logs.insert(
		"pod-5".to_owned(),
		"2026-01-01T00:00:01Z oldest-five\n".to_owned(),
	);

	// Delay earlier pods longer than later pods so concurrent buffer_unordered
	// fetches complete out of order while final output order stays exact.
	let mut pod_log_delays = BTreeMap::new();
	pod_log_delays.insert("pod-0".to_owned(), Duration::from_millis(60));
	pod_log_delays.insert("pod-1".to_owned(), Duration::from_millis(45));
	pod_log_delays.insert("pod-2".to_owned(), Duration::from_millis(30));
	pod_log_delays.insert("pod-3".to_owned(), Duration::from_millis(15));
	pod_log_delays.insert("pod-4".to_owned(), Duration::from_millis(5));

	let (cluster, script, api_task) = server(Script {
		custom_pods: Some(pods),
		pod_logs,
		pod_log_delays,
		..Default::default()
	})
	.await;

	let pod_list_path = format!("/api/v1/namespaces/{ns}/pods");
	let count_pod_lists = || {
		script
			.lock()
			.unwrap()
			.requests
			.iter()
			.filter(|(method, path, ..)| {
				*method == Method::GET && path.split('?').next() == Some(pod_list_path.as_str())
			})
			.count()
	};

	cluster.status(&environment).await.unwrap();
	assert_eq!(count_pod_lists(), 1);

	let query = LogQuery {
		limit: Some(100),
		..Default::default()
	};
	let lines = cluster.logs(&environment, &query).await.unwrap();
	// Reused the pod list observed by `status()` without a duplicate LIST.
	assert_eq!(count_pod_lists(), 1);

	let expected = [
		("pod-2", "newest-two [redacted]"),
		("pod-0", "tie-zero"),
		("pod-1", "tie-one"),
		("pod-3", "mid-three"),
		("pod-0", "first-same-ms"),
		("pod-0", "second-same-ms"),
		("pod-4", "older-four"),
		("pod-5", "oldest-five"),
	];
	let actual: Vec<(&str, &str)> = lines
		.iter()
		.map(|line| (line.pod.as_deref().unwrap_or(""), line.message.as_str()))
		.collect();
	assert_eq!(actual, expected);

	// A subsequent standalone `logs()` call fetches a fresh pod list.
	let second = cluster.logs(&environment, &query).await.unwrap();
	assert_eq!(count_pod_lists(), 2);
	assert_eq!(second, lines);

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
		tokio::time::sleep(TEST_POLL_INTERVAL).await;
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
	let labels: BTreeMap<_, _> = before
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

/// A small multi-architecture public image, pinned by its manifest-list
/// digest.
fn run_http_echo(app: &mut crate::Process) {
	app.image.repository = "docker.io/hashicorp/http-echo".into();
	// https://hub.docker.com/v2/repositories/hashicorp/http-echo/tags/1.0.0
	app.image.digest =
		"sha256:fcb75f691c8b0414d670ae570240cbf95502cc18a9ba57e982ecac589760a186".into();
	app.args = vec!["-listen=:8080".into(), "-text=ready".into()];
	app.secret_env.clear();
}

/// Opt in only with an explicitly named disposable cluster.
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

	run_http_echo(app);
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

/// Opt in only with an explicitly named disposable cluster that runs KEDA
/// and its HTTP add-on, as `leptoskit-cloud-platform` installs them.
#[tokio::test]
#[ignore = "requires LEPTOSKIT_TEST_KUBECONFIG pointing at a disposable local cluster with KEDA"]
async fn real_cluster_with_keda_starts_a_sleeping_process_for_its_release() {
	let path =
		std::env::var_os("LEPTOSKIT_TEST_KUBECONFIG").expect("name an explicit test kubeconfig");
	let cluster = Cluster::from_kubeconfig(
		Path::new(&path),
		ClusterProfile::platform_defaults(),
		SecretValues::default(),
		Duration::from_secs(60),
	)
	.await
	.unwrap();
	let mut spec = sleeper();
	spec.environment.environment.id = uuid::Uuid::now_v7();
	run_http_echo(&mut spec.processes[0]);

	let outcome = async {
		cluster.apply(&spec).await?;
		falls_asleep(&cluster, &spec.environment).await?;

		// Asleep, it is started again for the next version, which works.
		spec.deployment += 1;
		spec.processes[0].args[1] = "-text=again".into();
		cluster.apply(&spec).await?;
		falls_asleep(&cluster, &spec.environment).await?;

		// And for the one after, which doesn't.
		spec.deployment += 1;
		spec.processes[0].args = vec!["-no-such-option".into()];
		let failed = cluster.apply(&spec).await;
		assert!(
			matches!(&failed, Err(RuntimeError::NotReady { process, .. }) if process == "app"),
			"{failed:?}"
		);
		falls_asleep(&cluster, &spec.environment).await
	}
	.await;
	let destroyed = cluster.destroy(&spec.environment).await;
	outcome.unwrap();
	destroyed.unwrap();
}

/// Waits until nothing of the environment runs any more. KEDA looks every
/// thirty seconds.
async fn falls_asleep(cluster: &Cluster, environment: &EnvironmentRef) -> Result<(), RuntimeError> {
	let until = Instant::now() + Duration::from_secs(90);

	loop {
		let processes = cluster.status(environment).await?.processes;

		if processes
			.iter()
			.all(|process| process.state == ProcessState::Sleeping)
		{
			return Ok(());
		}

		assert!(Instant::now() < until, "still awake: {processes:?}");
		tokio::time::sleep(TEST_POLL_INTERVAL).await;
	}
}
