use serde_json::Value;
use serde_json::json;

use super::*;

const IMAGE_DIGEST_REPEAT: usize = 64;
const FIXTURE_PORT: u32 = 8080;
const CPU_LIMIT_MILLIS: u32 = 500;
const MEMORY_MIB: u32 = 128;
const MEMORY_QUOTA_MIB: u32 = 256;
const OOM_KILLED_EXIT_CODE: i32 = 137;

pub(super) fn fixture() -> ReleaseSpec {
	serde_json::from_value(json!({
		"environment": {
			"organization": {"slug": "org", "id": "00000000-0000-0000-0000-000000000001"},
			"project": {"slug": "app", "id": "00000000-0000-0000-0000-000000000002"},
			"environment": {"slug": "test", "id": "00000000-0000-0000-0000-000000000003"}
		},
		"deployment": 1,
		"processes": [{
			"name": "app",
			"kind": "app",
			"image": {
				"repository": "example.invalid/app",
				"digest": format!("sha256:{}", "a".repeat(IMAGE_DIGEST_REPEAT))
			},
			"command": [],
			"args": [],
			"port": FIXTURE_PORT,
			"probes": {"ready": "/", "live": "/"},
			"env": {},
			"secret_env": {"TOKEN": "token"},
			"resources": {
				"cpu_request_millis": 100,
				"cpu_limit_millis": CPU_LIMIT_MILLIS,
				"memory_mib": MEMORY_MIB
			},
			"scale": {"min": 1, "max": 1, "sleep": false},
			"volumes": []
		}],
		"routes": [],
		"policy": {
			"runtime_class": null,
			"egress": "none",
			"quota": {
				"cpu_millis": 1000,
				"memory_mib": MEMORY_QUOTA_MIB,
				"pods": 2,
				"storage_gib": 0
			},
			"database": null
		}
	}))
	.expect("release fixture")
}

pub(super) fn deployment() -> Deployment {
	serde_json::from_value(json!({
		"metadata": {
			"name": "app",
			"uid": "deployment",
			"generation": 2,
			"annotations": {"deployment.kubernetes.io/revision": "2"}
		},
		"spec": {
			"replicas": 1,
			"selector": {"matchLabels": {"app": "app"}},
			"template": {
				"metadata": {"labels": {"app": "app"}},
				"spec": {"containers": [{"name": "app", "image": "app@sha256:a"}]}
			}
		},
		"status": {"observedGeneration": 2}
	}))
	.expect("deployment fixture")
}

pub(super) fn set(ready: bool) -> ReplicaSet {
	let mut set: ReplicaSet = serde_json::from_value(json!({
		"metadata": {
			"name": "app-new",
			"uid": "set",
			"ownerReferences": [{
				"apiVersion": "apps/v1",
				"kind": "Deployment",
				"name": "app",
				"uid": "deployment"
			}],
			"annotations": {"deployment.kubernetes.io/revision": "2"}
		},
		"spec": {"replicas": 1, "selector": {"matchLabels": {"app": "app"}}},
		"status": {"replicas": 1, "availableReplicas": i32::from(ready)}
	}))
	.expect("replica set fixture");
	set.spec.as_mut().unwrap().template = Some(deployment().spec.unwrap().template);
	set
}

pub(super) fn pod(reason: Option<&str>) -> Pod {
	let mut value = json!({
		"metadata": {
			"name": "app-pod",
			"labels": {"app.kubernetes.io/name": "app", MANAGED: OWNER},
			"ownerReferences": [{
				"apiVersion": "apps/v1",
				"kind": "ReplicaSet",
				"name": "app-new",
				"uid": "set"
			}]
		},
		"status": {
			"containerStatuses": [{
				"name": "app",
				"image": "app",
				"imageID": "containerd://sha256:abc",
				"ready": true,
				"restartCount": 3,
				"state": {"running": {"startedAt": "2026-01-01T00:00:00Z"}},
				"lastState": {"terminated": {
					"exitCode": OOM_KILLED_EXIT_CODE,
					"reason": "OOMKilled",
					"finishedAt": "2026-01-01T00:00:00Z"
				}}
			}]
		}
	});

	if let Some(reason) = reason {
		apply_pod_reason(&mut value, reason);
	}

	serde_json::from_value(value).expect("pod fixture")
}

fn apply_pod_reason(value: &mut Value, reason: &str) {
	if matches!(reason, "Unschedulable" | "ReadinessProbeFailed") {
		let condition_type = if reason == "Unschedulable" {
			"PodScheduled"
		} else {
			"Ready"
		};

		value["status"]["conditions"] = json!([{
			"type": condition_type,
			"status": "False",
			"reason": reason,
			"message": "precise diagnostic"
		}]);

		return;
	}

	value["status"]["containerStatuses"][0]["state"] =
		json!({"waiting": {"reason": reason, "message": "container start failed"}});
}

pub(super) fn managed_entry(
	manager: &str,
	operation: &str,
	subresource: Option<&str>,
	fields: Value,
) -> Value {
	let mut entry = json!({
		"manager": manager,
		"operation": operation,
		"apiVersion": "apps/v1",
		"fieldsType": "FieldsV1"
	});
	entry["fieldsV1"] = fields;

	if let Some(subresource) = subresource {
		entry["subresource"] = json!(subresource);
	}

	entry
}

pub(super) fn runtime_apply_fields() -> Value {
	json!({
		"f:spec": {"f:selector": {}, "f:template": {}},
		"f:metadata": {"f:labels": {}}
	})
}

pub(super) fn runtime_apply_managed() -> Value {
	managed_entry(FIELD_MANAGER, "Apply", None, runtime_apply_fields())
}

pub(super) fn runtime_apply_with_replicas_managed() -> Value {
	managed_entry(
		FIELD_MANAGER,
		"Apply",
		None,
		json!({
			"f:spec": {"f:replicas": {}, "f:selector": {}, "f:template": {}},
			"f:metadata": {"f:labels": {}}
		}),
	)
}

pub(super) fn replicas_fields() -> Value {
	json!({"f:spec": {"f:replicas": {}}})
}

pub(super) fn replica_owner(manager: &str, operation: &str, subresource: Option<&str>) -> Value {
	managed_entry(manager, operation, subresource, replicas_fields())
}

pub(super) fn legacy_replicas_managed() -> Value {
	replica_owner("kube", "Update", None)
}

pub(super) fn scale_replicas_managed() -> Value {
	replica_owner("kube-controller-manager", "Update", Some("scale"))
}

pub(super) fn status_managed() -> Value {
	managed_entry(
		"kube-controller-manager",
		"Update",
		Some("status"),
		json!({"f:status": {}}),
	)
}

pub(super) fn live_deployment(replicas: i64, managed_fields: Vec<Value>) -> Value {
	let mut value = serde_json::to_value(deployment()).expect("deployment value");

	value["metadata"]["namespace"] = json!(fixture().environment.namespace());
	value["metadata"]["resourceVersion"] = json!("1");
	value["metadata"]["labels"] = json!({MANAGED: OWNER});
	value["metadata"]["managedFields"] = Value::Array(managed_fields);
	value["spec"]["replicas"] = json!(replicas);
	value
}

pub(super) fn live_deployment_with_owner(
	replicas: i64,
	manager: &str,
	operation: &str,
	subresource: Option<&str>,
) -> Value {
	live_deployment(
		replicas,
		vec![
			runtime_apply_managed(),
			replica_owner(manager, operation, subresource),
			status_managed(),
		],
	)
}

pub(super) fn legacy_suspended_deployment() -> Value {
	live_deployment_with_owner(0, "kube", "Update", None)
}

pub(super) fn scaled_fixture(min: u32, max: u32) -> ReleaseSpec {
	let mut spec = fixture();
	spec.processes[0].scale = crate::Scale {
		min,
		max,
		sleep: false,
	};
	spec.policy.quota = crate::Quota::for_processes(&spec.processes);
	spec
}

pub(super) fn autoscaled_fixture() -> ReleaseSpec {
	scaled_fixture(1, 2)
}
