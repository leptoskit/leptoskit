//! What lets a release update the cluster it is rolled out to (`70-updates`
//! manifests).
//!
//! A release's own identity is told apart from the cluster's administrators:
//! it may read [`UPDATE_TEMPLATE`], start a Job that is an exact copy of it,
//! and read how it went. What it wants is in that Job's annotations, a release
//! and four image digests, and the Job checks them. So the access that changes
//! the cluster stays in the cluster, and no copy of it is given away.

use serde_json::Value;
use serde_json::json;

use super::Documents;
use super::object;
use crate::config::PlatformConfig;
use crate::config::UpdatesConfig;

/// Namespace the updates run in.
pub(crate) const UPDATES_NAMESPACE: &str = "leptoskit-platform";

/// The suspended `CronJob` a release copies its Job from: it never runs by
/// itself.
pub(crate) const UPDATE_TEMPLATE: &str = "platform-update";

/// The `ConfigMap` that keeps the cluster's platform declaration.
pub(crate) const PLATFORM_CONFIG_MAP: &str = "platform-config";

/// The service account updates run as.
const UPDATER: &str = "platform-updater";

/// Where the declaration is mounted, and its key in the `ConfigMap`.
const CONFIG_MOUNT: &str = "/etc/leptoskit";
const CONFIG_KEY: &str = "platform.toml";

/// The declaration itself, as its author wrote it.
pub(crate) fn platform_config_document(declaration: &str) -> Value {
	object(
		"v1",
		"ConfigMap",
		PLATFORM_CONFIG_MAP,
		Some(UPDATES_NAMESPACE),
		json!({"data": {CONFIG_KEY: declaration}}),
	)
}

/// The Job that begins an update, in the image the cluster runs now.
fn update_job(image: &str, cluster: &str, pull_secret: Option<&str>, platform: &Value) -> Value {
	let mut pod = platform.clone();
	pod["serviceAccountName"] = json!(UPDATER);
	pod["restartPolicy"] = json!("Never");
	pod["securityContext"] = json!({
		"runAsNonRoot": true,
		"runAsUser": 65532,
		"runAsGroup": 65532,
		"seccompProfile": {"type": "RuntimeDefault"}
	});
	pod["volumes"] = json!([
		{"name": "config", "configMap": {"name": PLATFORM_CONFIG_MAP}},
		{"name": "tmp", "emptyDir": {"sizeLimit": "64Mi"}}
	]);
	pod["containers"] = json!([{
		"name": "update",
		"image": image,
		"command": ["leptoskit-cloud-platform"],
		"args": ["begin-update", "--cluster", cluster, "--config", format!("{CONFIG_MOUNT}/{CONFIG_KEY}")],
		"env": [
			{"name": "HOME", "value": "/tmp"},
			{"name": "UPDATE_JOB", "valueFrom": {"fieldRef": {"fieldPath": "metadata.labels['batch.kubernetes.io/job-name']"}}}
		],
		"volumeMounts": [
			{"name": "config", "mountPath": CONFIG_MOUNT, "readOnly": true},
			{"name": "tmp", "mountPath": "/tmp"}
		],
		"resources": {
			"requests": {"cpu": "50m", "memory": "64Mi"},
			"limits": {"cpu": "500m", "memory": "256Mi"}
		},
		"securityContext": {
			"allowPrivilegeEscalation": false,
			"readOnlyRootFilesystem": true,
			"capabilities": {"drop": ["ALL"]}
		}
	}]);

	if let Some(secret) = pull_secret {
		pod["imagePullSecrets"] = json!([{"name": secret}]);
	}

	json!({
		"spec": {
			"backoffLimit": 0,
			"ttlSecondsAfterFinished": 7 * 24 * 60 * 60,
			"template": {"spec": pod}
		}
	})
}

/// The namespace, the updater and what a release may do with it.
pub(super) fn documents(
	config: &PlatformConfig,
	updates: &UpdatesConfig,
	image: &str,
	cluster: &str,
	platform: &Value,
) -> Documents {
	let release_user = &updates.release_user;
	let mut namespace = object("v1", "Namespace", UPDATES_NAMESPACE, None, json!({}));
	// Setting a node up takes a privileged pod.
	namespace["metadata"]["labels"] = json!({
		"pod-security.kubernetes.io/enforce": "privileged",
		"pod-security.kubernetes.io/enforce-version": "v1.35"
	});
	let subject = json!({
		"apiGroup": "rbac.authorization.k8s.io",
		"kind": "User",
		"name": release_user
	});

	vec![
		("00-namespaces", namespace),
		(
			"10-policies",
			object(
				"networking.k8s.io/v1",
				"NetworkPolicy",
				"no-ingress",
				Some(UPDATES_NAMESPACE),
				json!({"spec": {"podSelector": {}, "policyTypes": ["Ingress"]}}),
			),
		),
		(
			"70-updates",
			object(
				"v1",
				"ServiceAccount",
				UPDATER,
				Some(UPDATES_NAMESPACE),
				json!({}),
			),
		),
		(
			"70-updates",
			object(
				"rbac.authorization.k8s.io/v1",
				"ClusterRoleBinding",
				"leptoskit-platform-updater",
				None,
				json!({
					"subjects": [{"kind": "ServiceAccount", "name": UPDATER, "namespace": UPDATES_NAMESPACE}],
					"roleRef": {"apiGroup": "rbac.authorization.k8s.io", "kind": "ClusterRole", "name": "cluster-admin"}
				}),
			),
		),
		(
			"70-updates",
			object(
				"batch/v1",
				"CronJob",
				UPDATE_TEMPLATE,
				Some(UPDATES_NAMESPACE),
				json!({"spec": {
					"schedule": "0 0 1 1 *",
					"suspend": true,
					"jobTemplate": update_job(image, cluster, config.image_pull_secret.as_deref(), platform)
				}}),
			),
		),
		// Before the release's identity may start any Job, so that there is
		// no moment in which it may start one of its own.
		("70-updates", start_policy(release_user)),
		("70-updates", start_policy_binding()),
		(
			"70-updates",
			object(
				"rbac.authorization.k8s.io/v1",
				"Role",
				"leptoskit-release-updates",
				Some(UPDATES_NAMESPACE),
				json!({"rules": [
					{"apiGroups": ["batch"], "resources": ["cronjobs"], "resourceNames": [UPDATE_TEMPLATE], "verbs": ["get"]},
					{"apiGroups": ["batch"], "resources": ["jobs"], "verbs": ["get", "list", "watch", "create"]},
					{"apiGroups": [""], "resources": ["pods"], "verbs": ["get", "list", "watch"]},
					{"apiGroups": [""], "resources": ["pods/log"], "verbs": ["get"]}
				]}),
			),
		),
		(
			"70-updates",
			object(
				"rbac.authorization.k8s.io/v1",
				"RoleBinding",
				"leptoskit-release-updates",
				Some(UPDATES_NAMESPACE),
				json!({
					"subjects": [subject],
					"roleRef": {"apiGroup": "rbac.authorization.k8s.io", "kind": "Role", "name": "leptoskit-release-updates"}
				}),
			),
		),
	]
}

/// Holds a release's Jobs to the template, field for field: what it may set
/// is the Job's name, labels and annotations.
fn start_policy(release_user: &str) -> Value {
	let validations: Vec<Value> = [
		"object.spec.template.spec == params.spec.jobTemplate.spec.template.spec",
		"!has(object.spec.template.metadata.annotations)",
		// The ones Kubernetes gives every Job's pods.
		"!has(object.spec.template.metadata.labels) || object.spec.template.metadata.labels.all(name, name in ['batch.kubernetes.io/controller-uid', 'batch.kubernetes.io/job-name', 'controller-uid', 'job-name'])",
		"object.spec.parallelism == 1 && object.spec.completions == 1",
	]
	.into_iter()
	.map(|expression| {
		json!({
			"expression": expression,
			"message": format!("a release may only start a copy of CronJob/{UPDATE_TEMPLATE}")
		})
	})
	.collect();

	object(
		"admissionregistration.k8s.io/v1",
		"ValidatingAdmissionPolicy",
		"leptoskit-release-updates",
		None,
		json!({"spec": {
			"failurePolicy": "Fail",
			"paramKind": {"apiVersion": "batch/v1", "kind": "CronJob"},
			"matchConstraints": {
				"matchPolicy": "Equivalent",
				"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": UPDATES_NAMESPACE}},
				"objectSelector": {},
				"resourceRules": [{
					"apiGroups": ["batch"],
					"apiVersions": ["v1"],
					"operations": ["CREATE", "UPDATE"],
					"resources": ["jobs"],
					"scope": "*"
				}]
			},
			"matchConditions": [{
				"name": "by-a-release",
				"expression": format!("request.userInfo.username == '{release_user}'")
			}],
			"validations": validations
		}}),
	)
}

fn start_policy_binding() -> Value {
	object(
		"admissionregistration.k8s.io/v1",
		"ValidatingAdmissionPolicyBinding",
		"leptoskit-release-updates",
		None,
		json!({"spec": {
			"policyName": "leptoskit-release-updates",
			"validationActions": ["Deny"],
			"paramRef": {
				"name": UPDATE_TEMPLATE,
				"namespace": UPDATES_NAMESPACE,
				"parameterNotFoundAction": "Deny"
			}
		}}),
	)
}
