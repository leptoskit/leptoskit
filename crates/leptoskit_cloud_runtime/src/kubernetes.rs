//! Kubernetes manifests for one release.
//!
//! [`manifests`] turns a [`ReleaseSpec`] into the objects a cluster needs,
//! in one deterministic order: the same spec, the same cluster profile, and
//! the same secret values always produce the same bytes, so an apply can be
//! planned, shown, and repeated. The generator is pure — no clocks, no
//! randomness, no cluster access. What the cluster cannot honor is refused
//! here, before anything is applied.
//!
//! The objects are typed: built-in kinds come from `k8s-openapi`, and the
//! KEDA HTTP add-on's custom resource is a small local struct, since the
//! cluster installs the CRD itself.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::Path;

use k8s_openapi::ByteString;
use k8s_openapi::api::admissionregistration::v1 as admission;
use k8s_openapi::api::apps::v1 as apps;
use k8s_openapi::api::autoscaling::v2 as autoscaling;
use k8s_openapi::api::core::v1 as core;
use k8s_openapi::api::networking::v1 as networking;
use k8s_openapi::api::policy::v1 as policy;
use k8s_openapi::api::rbac::v1 as rbac;
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1 as meta;
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;

use crate::spec::ConfidentialTee;
use crate::spec::DEDICATED_POOLER_CPU_LIMIT_MILLIS;
use crate::spec::DEDICATED_POOLER_CPU_REQUEST_MILLIS;
use crate::spec::DEDICATED_POOLER_MEMORY_MIB;
use crate::spec::DatabaseAccess;
use crate::spec::DedicatedDatabase;
use crate::spec::Egress;
use crate::spec::PlatformService;
use crate::spec::Policy;
use crate::spec::Process;
use crate::spec::ReleaseSpec;
use crate::spec::Route;
use crate::spec::SpecError;
use crate::spec::Tls;
use crate::spec::Volume;

/// The standard label Kubernetes' own tooling reads a workload's name from.
/// It selects every object of one process.
const NAME_LABEL: &str = "app.kubernetes.io/name";

/// The label naming who built these objects.
const MANAGED_BY_LABEL: &str = "app.kubernetes.io/managed-by";

/// The value of [`MANAGED_BY_LABEL`], so an operator can find and keep or
/// delete everything `LeptosKit` Cloud built.
const MANAGED_BY: &str = "leptoskit-cloud";

/// The prefix of this crate's own labels: organisation, project,
/// environment, and deployment number.
const LEPTOSKIT_LABEL_PREFIX: &str = "leptoskit.cloud/";

/// The label Kubernetes records a namespace's own name in, which
/// `NetworkPolicy` objects use to name other namespaces without a second
/// lookup.
const NAMESPACE_NAME_LABEL: &str = "kubernetes.io/metadata.name";

/// The name of the one service account every pod of the environment runs
/// as, with no token mounted.
const SERVICE_ACCOUNT: &str = "app";

/// The emptyDir that gives a read-only-root container a writable `/tmp`.
const TMP_VOLUME: &str = "tmp";

/// What a release does with the objects of a kind: it applies the ones it
/// names, which takes `create` as well as `patch` for one that isn't there
/// yet, and lists the others to delete them.
const MANAGE: &[&str] = &["list", "create", "patch", "delete"];

/// Write-only lifecycle for Kubernetes `Secret`s: the worker creates, patches,
/// and deletes deterministic Secret names in managed tenant namespaces without
/// ever reading (`get`, `list`, or `watch`) Secret payloads across the cluster.
const WRITE_ONLY_SECRETS: &[&str] = &["create", "patch", "delete"];

/// An API group, its resources, and what the worker may do with them.
type WorkerRule = (
	&'static str,
	&'static [&'static str],
	&'static [&'static str],
);

/// Every permission the cluster worker has.
const WORKER_RULES: &[WorkerRule] = &[
	("", &["namespaces"], &["get", "create", "patch", "delete"]),
	(
		"",
		&[
			"resourcequotas",
			"limitranges",
			"serviceaccounts",
			"services",
		],
		MANAGE,
	),
	("", &["secrets"], WRITE_ONLY_SECRETS),
	("", &["persistentvolumeclaims"], &["create", "patch"]),
	("", &["pods"], &["list"]),
	("", &["pods/log"], &["get"]),
	("", &["nodes/proxy", "nodes/stats"], &["get"]),
	(
		"traefik.io",
		&["middlewares", "ingressroutes", "ingressroutetcps"],
		MANAGE,
	),
	(
		"apps",
		&["deployments"],
		&["get", "list", "create", "patch", "delete"],
	),
	("apps", &["replicasets"], &["list"]),
	(
		"networking.k8s.io",
		&["networkpolicies", "ingresses"],
		MANAGE,
	),
	("autoscaling", &["horizontalpodautoscalers"], MANAGE),
	("http.keda.sh", &["interceptorroutes"], MANAGE),
	("keda.sh", &["scaledobjects"], MANAGE),
	("policy", &["poddisruptionbudgets"], MANAGE),
	("postgresql.cnpg.io", &["clusters", "poolers"], MANAGE),
];

fn policy_rule((group, resources, verbs): &WorkerRule) -> rbac::PolicyRule {
	let owned = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();

	rbac::PolicyRule {
		api_groups: Some(owned(&[group])),
		resources: Some(owned(resources)),
		verbs: owned(verbs),
		..Default::default()
	}
}

/// Permissions used by the cluster adapter, without exec, watch, wildcard
/// resources, role delegation, or any Secret read (`get`, `list`, `watch`)
/// operations.
/// `secrets` is strictly write-only (`create`, `patch`, `delete`) so a
/// compromised cluster worker can never read Secret data from control-plane,
/// database, or tenant namespaces, while [`worker_admission_policy`] confines
/// mutations to `lk-<20 hex>` tenant namespaces. Restrict the worker's job
/// authorization separately. Existing namespaces can instead bind this role
/// per tenant, but namespace creation/deletion still requires separate
/// cluster-scoped authorization.
#[must_use]
pub fn worker_rbac(
	namespace: &str,
	service_account: &str,
) -> (rbac::ClusterRole, rbac::ClusterRoleBinding) {
	let name = "leptoskit-cloud-runtime";
	let permissions = rbac::ClusterRole {
		metadata: meta::ObjectMeta {
			name: Some(name.to_owned()),
			..Default::default()
		},
		rules: Some(WORKER_RULES.iter().map(policy_rule).collect()),
		..Default::default()
	};
	let binding = rbac::ClusterRoleBinding {
		metadata: meta::ObjectMeta {
			name: Some(name.to_owned()),
			..Default::default()
		},
		role_ref: rbac::RoleRef {
			api_group: Some("rbac.authorization.k8s.io".to_owned()),
			kind: "ClusterRole".to_owned(),
			name: name.to_owned(),
		},
		subjects: Some(vec![rbac::Subject {
			kind: "ServiceAccount".to_owned(),
			name: service_account.to_owned(),
			namespace: Some(namespace.to_owned()),
			api_group: None,
		}]),
	};
	(permissions, binding)
}

/// Admission policy restricting the cluster worker's mutations to tenant
/// namespaces named `lk-*`.
/// Kubernetes RBAC cannot restrict a `ClusterRole` to namespaces created in the
/// future. This `ValidatingAdmissionPolicy` + binding denies any create,
/// update, or delete (including subresources) sent by
/// `system:serviceaccount:<namespace>:<service_account>` outside
/// `lk-<20 hex>` tenant namespaces, and guarantees that any created or updated
/// tenant namespace preserves `pod-security.kubernetes.io/enforce=restricted`
/// and `app.kubernetes.io/managed-by=leptoskit-cloud`.
///
/// # Panics
///
/// Panics if `namespace` or `service_account` is not a valid Kubernetes DNS
/// label (`[a-z0-9-]`, 1..=63 chars), preventing malformed CEL interpolation.
#[must_use]
pub fn worker_admission_policy(
	namespace: &str,
	service_account: &str,
) -> (
	admission::ValidatingAdmissionPolicy,
	admission::ValidatingAdmissionPolicyBinding,
) {
	assert!(
		is_dns_label(namespace),
		"worker_admission_policy namespace must be a valid DNS label: {namespace:?}"
	);
	assert!(
		is_dns_label(service_account),
		"worker_admission_policy service_account must be a valid DNS label: {service_account:?}"
	);
	let name = "leptoskit-cloud-worker-scope";
	let subject = format!("system:serviceaccount:{namespace}:{service_account}");
	let policy = admission::ValidatingAdmissionPolicy {
		metadata: meta::ObjectMeta {
			name: Some(name.to_owned()),
			..Default::default()
		},
		spec: Some(admission::ValidatingAdmissionPolicySpec {
			failure_policy: Some("Fail".to_owned()),
			match_conditions: Some(vec![admission::MatchCondition {
				name: "is-cloud-worker".to_owned(),
				expression: format!("request.userInfo.username == '{subject}'"),
			}]),
			match_constraints: Some(admission::MatchResources {
				resource_rules: Some(vec![admission::NamedRuleWithOperations {
					api_groups: Some(vec!["*".to_owned()]),
					api_versions: Some(vec!["*".to_owned()]),
					operations: Some(vec![
						"CREATE".to_owned(),
						"UPDATE".to_owned(),
						"DELETE".to_owned(),
					]),
					resources: Some(vec!["*/*".to_owned()]),
					resource_names: None,
					scope: Some("*".to_owned()),
				}]),
				..Default::default()
			}),
			validations: Some(vec![
				admission::Validation {
					expression: "(request.kind.group == '' && request.kind.kind == 'Namespace' && \
					             request.name.matches('^lk-[0-9a-f]{20}$')) || (request.namespace \
					             != '' && request.namespace.matches('^lk-[0-9a-f]{20}$'))"
						.to_owned(),
					message: Some(
						"leptoskit-cloud-worker may only mutate lk-<20 hex> tenant namespaces"
							.to_owned(),
					),
					..Default::default()
				},
				admission::Validation {
					expression: "!(request.kind.group == '' && request.kind.kind == 'Namespace' \
					             && request.operation != 'DELETE') || \
					             (has(object.metadata.labels) && \
					             'pod-security.kubernetes.io/enforce' in object.metadata.labels \
					             && object.metadata.labels['pod-security.kubernetes.io/enforce'] \
					             == 'restricted' && 'app.kubernetes.io/managed-by' in \
					             object.metadata.labels && \
					             object.metadata.labels['app.kubernetes.io/managed-by'] == \
					             'leptoskit-cloud')"
						.to_owned(),
					message: Some(
						"tenant namespaces must enforce restricted Pod Security and \
						 app.kubernetes.io/managed-by=leptoskit-cloud"
							.to_owned(),
					),
					..Default::default()
				},
			]),
			..Default::default()
		}),
		status: None,
	};
	let binding = admission::ValidatingAdmissionPolicyBinding {
		metadata: meta::ObjectMeta {
			name: Some(name.to_owned()),
			..Default::default()
		},
		spec: admission::ValidatingAdmissionPolicyBindingSpec {
			policy_name: name.to_owned(),
			validation_actions: vec!["Deny".to_owned()],
			match_resources: None,
			param_ref: None,
		},
	};
	(policy, binding)
}

/// A cluster-level `ValidatingAdmissionPolicy` enforcing verified deployment
/// invariants inside one tenant `namespace`:
///
/// 1. Every container and initContainer image must match one of the exact
///    digest-pinned `allowed_images` (`<repo>@sha256:<64 lowercase hex>`).
/// 2. Pods may never request `hostNetwork`, `hostPID`, or `hostIPC`.
/// 3. Containers and initContainers may never enable `privileged` or
///    `allowPrivilegeEscalation`.
///
/// # Panics
///
/// Panics if `namespace` is not a valid DNS label, if `allowed_images` is
/// empty, or if any image entry is not a clean digest-pinned reference.
#[must_use]
pub fn verified_release_admission_policy(
	namespace: &str,
	allowed_images: &[String],
) -> (
	admission::ValidatingAdmissionPolicy,
	admission::ValidatingAdmissionPolicyBinding,
) {
	assert!(
		is_dns_label(namespace),
		"verified_release_admission_policy namespace must be a valid DNS label: {namespace:?}"
	);
	assert!(
		!allowed_images.is_empty(),
		"verified_release_admission_policy requires at least one digest-pinned image"
	);

	for image in allowed_images {
		assert!(
			is_safe_pinned_image(image),
			"verified_release_admission_policy image must be a clean @sha256:<64 hex> reference: \
			 {image:?}"
		);
	}

	let name = format!("leptoskit-verified-release-{namespace}");
	let image_list = allowed_images
		.iter()
		.map(|image| format!("'{image}'"))
		.collect::<Vec<_>>()
		.join(", ");
	let pinned_expr = format!(
		"object.spec.containers.all(c, c.image in [{image_list}]) && \
		 (!has(object.spec.initContainers) || \
		 object.spec.initContainers.all(c, c.image in [{image_list}]))"
	);

	let policy = admission::ValidatingAdmissionPolicy {
		metadata: meta::ObjectMeta {
			name: Some(name.clone()),
			..Default::default()
		},
		spec: Some(admission::ValidatingAdmissionPolicySpec {
			failure_policy: Some("Fail".to_owned()),
			match_conditions: Some(vec![admission::MatchCondition {
				name: "in-verified-namespace".to_owned(),
				expression: format!("request.namespace == '{namespace}'"),
			}]),
			match_constraints: Some(admission::MatchResources {
				resource_rules: Some(vec![admission::NamedRuleWithOperations {
					api_groups: Some(vec![String::new()]),
					api_versions: Some(vec!["v1".to_owned()]),
					operations: Some(vec!["CREATE".to_owned(), "UPDATE".to_owned()]),
					resources: Some(vec!["pods".to_owned()]),
					resource_names: None,
					scope: Some("Namespaced".to_owned()),
				}]),
				..Default::default()
			}),
			validations: Some(vec![
				admission::Validation {
					expression: pinned_expr,
					message: Some(
						"verified namespace pods must run only attested digest-pinned images"
							.to_owned(),
					),
					..Default::default()
				},
				admission::Validation {
					expression: "!(has(object.spec.hostNetwork) && object.spec.hostNetwork) && \
					             !(has(object.spec.hostPID) && object.spec.hostPID) && \
					             !(has(object.spec.hostIPC) && object.spec.hostIPC)"
						.to_owned(),
					message: Some(
						"verified namespace pods must not share hostNetwork, hostPID, or hostIPC"
							.to_owned(),
					),
					..Default::default()
				},
				admission::Validation {
					expression: "object.spec.containers.all(c, !has(c.securityContext) || \
					             (!(has(c.securityContext.privileged) && \
					             c.securityContext.privileged) && \
					             !(has(c.securityContext.allowPrivilegeEscalation) && \
					             c.securityContext.allowPrivilegeEscalation))) && \
					             (!has(object.spec.initContainers) || \
					             object.spec.initContainers.all(c, !has(c.securityContext) || \
					             (!(has(c.securityContext.privileged) && \
					             c.securityContext.privileged) && \
					             !(has(c.securityContext.allowPrivilegeEscalation) && \
					             c.securityContext.allowPrivilegeEscalation))))"
						.to_owned(),
					message: Some(
						"verified namespace containers must not run privileged or allow privilege \
						 escalation"
							.to_owned(),
					),
					..Default::default()
				},
			]),
			..Default::default()
		}),
		status: None,
	};

	let binding = admission::ValidatingAdmissionPolicyBinding {
		metadata: meta::ObjectMeta {
			name: Some(name.clone()),
			..Default::default()
		},
		spec: admission::ValidatingAdmissionPolicyBindingSpec {
			policy_name: name,
			validation_actions: vec!["Deny".to_owned()],
			match_resources: None,
			param_ref: None,
		},
	};

	(policy, binding)
}

/// Builds the `node.k8s.io/v1` `RuntimeClass` manifest for one confidential
/// computing [`ConfidentialTee`] pool.
///
/// The `RuntimeClass` pins pods onto nodes labelled `leptoskit.dev/tee=<tee>`
/// and adds a matching `NoSchedule` toleration so non-confidential workloads
/// stay off attested TEE hardware.
#[must_use]
pub fn confidential_runtime_class(tee: ConfidentialTee) -> serde_json::Value {
	let name = tee.runtime_class();
	let label = tee.node_label_value();
	serde_json::json!({
		"apiVersion": "node.k8s.io/v1",
		"kind": "RuntimeClass",
		"metadata": {
			"name": name,
			"labels": {
				MANAGED_BY_LABEL: MANAGED_BY,
				"leptoskit.dev/tee": label,
			}
		},
		"handler": name,
		"scheduling": {
			"nodeSelector": {
				"leptoskit.dev/tee": label,
			},
			"tolerations": [{
				"key": "leptoskit.dev/tee",
				"operator": "Equal",
				"value": label,
				"effect": "NoSchedule",
			}]
		}
	})
}

/// A fail-closed cluster-level `ValidatingAdmissionPolicy` blocking
/// interactive debugging channels (`pods/exec`, `pods/attach`,
/// `pods/portforward`, and `pods/ephemeralcontainers`) inside one confidential
/// tenant `namespace`.
///
/// # Panics
///
/// Panics if `namespace` is not a valid Kubernetes DNS label.
#[must_use]
pub fn confidential_exec_block_admission_policy(
	namespace: &str,
) -> (
	admission::ValidatingAdmissionPolicy,
	admission::ValidatingAdmissionPolicyBinding,
) {
	assert!(
		is_dns_label(namespace),
		"confidential_exec_block_admission_policy namespace must be a valid DNS label: \
		 {namespace:?}"
	);

	let name = format!("leptoskit-confidential-no-exec-{namespace}");
	let policy = admission::ValidatingAdmissionPolicy {
		metadata: meta::ObjectMeta {
			name: Some(name.clone()),
			..Default::default()
		},
		spec: Some(admission::ValidatingAdmissionPolicySpec {
			failure_policy: Some("Fail".to_owned()),
			match_conditions: Some(vec![admission::MatchCondition {
				name: "in-confidential-namespace".to_owned(),
				expression: format!("request.namespace == '{namespace}'"),
			}]),
			match_constraints: Some(admission::MatchResources {
				resource_rules: Some(vec![admission::NamedRuleWithOperations {
					api_groups: Some(vec![String::new()]),
					api_versions: Some(vec!["v1".to_owned()]),
					operations: Some(vec![
						"CREATE".to_owned(),
						"UPDATE".to_owned(),
						"CONNECT".to_owned(),
					]),
					resources: Some(vec![
						"pods/exec".to_owned(),
						"pods/attach".to_owned(),
						"pods/portforward".to_owned(),
						"pods/ephemeralcontainers".to_owned(),
					]),
					resource_names: None,
					scope: Some("Namespaced".to_owned()),
				}]),
				..Default::default()
			}),
			validations: Some(vec![admission::Validation {
				expression: "false".to_owned(),
				message: Some(
					"confidential tenant namespaces prohibit pods/exec, pods/attach, \
					 pods/portforward, and ephemeral containers"
						.to_owned(),
				),
				..Default::default()
			}]),
			..Default::default()
		}),
		status: None,
	};

	let binding = admission::ValidatingAdmissionPolicyBinding {
		metadata: meta::ObjectMeta {
			name: Some(name.clone()),
			..Default::default()
		},
		spec: admission::ValidatingAdmissionPolicyBindingSpec {
			policy_name: name,
			validation_actions: vec!["Deny".to_owned()],
			match_resources: None,
			param_ref: None,
		},
	};

	(policy, binding)
}

fn is_safe_pinned_image(image: &str) -> bool {
	let Some((repo, digest)) = image.split_once("@sha256:") else {
		return false;
	};
	!repo.is_empty()
		&& repo.len() <= 255
		&& repo
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'/' | b':'))
		&& digest.len() == 64
		&& digest
			.bytes()
			.all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_dns_label(name: &str) -> bool {
	!name.is_empty()
		&& name.len() <= 63
		&& name
			.bytes()
			.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
		&& !name.starts_with('-')
		&& !name.ends_with('-')
}

/// How a process's replicas are owned, decided once and read by both the
/// Deployment and the scaling stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scaling {
	/// KEDA's HTTP add-on: the process sleeps at zero and wakes on request.
	Sleeping,
	/// The horizontal pod autoscaler, on CPU use.
	Autoscaling,
	/// Nothing: the Deployment pins the release's minimum.
	Fixed,
}

/// Default size limit in MiB for the read-only-root `/tmp` `emptyDir` volume.
pub const DEFAULT_TMP_SIZE_LIMIT_MIB: u32 = 128;

const fn default_tmp_size_limit_mib() -> u32 {
	DEFAULT_TMP_SIZE_LIMIT_MIB
}

/// A Kubernetes pod toleration rendered onto tenant pods so they schedule onto
/// dedicated tenant nodes rather than control-plane or platform nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TolerationSpec {
	pub key: String,
	pub operator: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub value: Option<String>,
	pub effect: String,
}

/// What a cluster looks like to the manifest generator: which edge fronts
/// it, what certificates it can hand out, and which add-ons are installed.
/// Operator configuration, not customer data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterProfile {
	/// HTTPS origin serving this cluster's public web asset bucket.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub web_assets_public_url: Option<String>,
	/// The Ingress class the edge serves, such as `nginx`.
	pub ingress_class: String,
	/// The namespace the edge's controllers run in, the one tenant pods
	/// accept traffic from.
	pub ingress_namespace: String,
	/// The ingress controller's default certificate Secret in its own
	/// namespace. Tenant Ingress objects omit secretName; private keys are
	/// never copied.
	pub wildcard_tls_secret: Option<String>,
	/// The cert-manager cluster issuer that issues per-host certificates.
	pub cluster_issuer: Option<String>,
	/// When true (for example, Cloudflare for `SaaS`), custom domains terminate
	/// TLS at the edge and do not annotate Ingress objects with a cert-manager
	/// cluster issuer.
	#[serde(default)]
	pub edge_terminated_custom_domains: bool,
	/// The namespace the cluster's DNS resolves from.
	pub dns_namespace: String,
	/// The ranges internet egress may not reach: the cluster's pod and
	/// service CIDRs, link-local, and the private ranges.
	pub blocked_egress_cidrs: Vec<String>,
	/// The image pull secret, for registries that ask for one.
	pub image_pull_secret: Option<String>,
	/// Whether KEDA's HTTP add-on is installed, which is what lets a
	/// process sleep at `min = 0` and wake on the first request.
	pub keda_http: Option<HttpAddon>,
	/// Optional node selector applied to every tenant pod (for example,
	/// `leptoskit.dev/pool = tenant`).
	#[serde(default)]
	pub tenant_node_selector: BTreeMap<String, String>,
	/// Optional tolerations applied to every tenant pod so it schedules on
	/// tainted tenant pools without landing on control-plane nodes.
	#[serde(default)]
	pub tenant_tolerations: Vec<TolerationSpec>,
	/// Size limit in MiB for the `/tmp` `emptyDir` volume and basis for
	/// container `ephemeral-storage` bounds.
	#[serde(default = "default_tmp_size_limit_mib")]
	pub tmp_size_limit_mib: u32,
}

/// Service endpoints installed by the pinned HTTP add-on chart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpAddon {
	pub namespace: String,
	pub interceptor_service: String,
	pub interceptor_port: u16,
	pub scaler_service: String,
	pub scaler_port: u16,
	/// Labels selecting only the interceptor pods, within `namespace`.
	pub interceptor_labels: BTreeMap<String, String>,
}

impl Default for ClusterProfile {
	/// An edgeless cluster that resolves DNS in `kube-system`: every other
	/// field needs an operator's answer before a real apply, so there is no
	/// useful built-in profile.
	fn default() -> Self {
		Self {
			ingress_class: String::new(),
			web_assets_public_url: None,
			ingress_namespace: String::new(),
			wildcard_tls_secret: None,
			cluster_issuer: None,
			edge_terminated_custom_domains: false,
			dns_namespace: "kube-system".to_owned(),
			blocked_egress_cidrs: Vec::new(),
			image_pull_secret: None,
			keda_http: None,
			tenant_node_selector: BTreeMap::new(),
			tenant_tolerations: Vec::new(),
			tmp_size_limit_mib: DEFAULT_TMP_SIZE_LIMIT_MIB,
		}
	}
}

impl ClusterProfile {
	/// Defaults for `LeptosKit`'s platform: Traefik in kube-system, its default
	/// wildcard certificate, `CoreDNS`, and HTTP add-on chart 0.16.0 in keda.
	/// Operators must enable Traefik's
	/// kubernetesIngress.allowExternalNameServices.
	#[must_use]
	pub fn platform_defaults() -> Self {
		Self {
			ingress_class: "traefik".to_owned(),
			web_assets_public_url: None,
			ingress_namespace: "kube-system".to_owned(),
			wildcard_tls_secret: Some("apps-wildcard-tls".to_owned()),
			cluster_issuer: Some("apps-http01".to_owned()),
			edge_terminated_custom_domains: false,
			dns_namespace: "kube-system".to_owned(),
			image_pull_secret: None,
			blocked_egress_cidrs: crate::spec::BLOCKED_V4_CIDRS
				.iter()
				.map(|&(ip, prefix)| format!("{ip}/{prefix}"))
				.collect(),
			keda_http: Some(HttpAddon {
				namespace: "keda".to_owned(),
				interceptor_service: "keda-add-ons-http-interceptor-proxy".to_owned(),
				interceptor_port: 8080,
				scaler_service: "keda-add-ons-http-external-scaler".to_owned(),
				scaler_port: 9090,
				interceptor_labels: BTreeMap::from([
					(
						"app.kubernetes.io/name".to_owned(),
						"http-add-on".to_owned(),
					),
					(
						"app.kubernetes.io/component".to_owned(),
						"interceptor".to_owned(),
					),
				]),
			}),
			tenant_node_selector: BTreeMap::new(),
			tenant_tolerations: Vec::new(),
			tmp_size_limit_mib: DEFAULT_TMP_SIZE_LIMIT_MIB,
		}
	}

	/// Refuse missing namespace names, invalid endpoints and malformed IPv4
	/// egress ranges.
	///
	/// # Errors
	/// Returns `ManifestError::Profile` for an unusable cluster profile.
	pub fn validate(&self) -> Result<(), ManifestError> {
		if let Some(origin) = &self.web_assets_public_url
			&& !url::Url::parse(origin).is_ok_and(|url| {
				url.scheme() == "https"
					&& url.host().is_some()
					&& url.username().is_empty()
					&& url.password().is_none()
					&& url.path() == "/"
					&& url.query().is_none()
					&& url.fragment().is_none()
			}) {
			return Err(ManifestError::Profile(
				"web assets require an HTTPS origin".into(),
			));
		}
		if [
			&self.ingress_class,
			&self.ingress_namespace,
			&self.dns_namespace,
		]
		.into_iter()
		.any(|name| !is_dns_label(name))
		{
			return Err(ManifestError::Profile(
				"invalid ingress or DNS name".to_owned(),
			));
		}
		for (field, value) in [
			("image_pull_secret", self.image_pull_secret.as_deref()),
			("wildcard_tls_secret", self.wildcard_tls_secret.as_deref()),
			("cluster_issuer", self.cluster_issuer.as_deref()),
		] {
			if let Some(name) = value
				&& !is_dns_label(name)
			{
				return Err(ManifestError::Profile(format!(
					"invalid {field} name: must be a Kubernetes DNS label"
				)));
			}
		}

		if self.tmp_size_limit_mib == 0 {
			return Err(ManifestError::Profile(
				"tmp_size_limit_mib must be positive".to_owned(),
			));
		}

		if let Some(addon) = &self.keda_http
			&& ([
				&addon.namespace,
				&addon.interceptor_service,
				&addon.scaler_service,
			]
			.into_iter()
			.any(|name| !is_dns_label(name))
				|| addon.interceptor_port == 0
				|| addon.scaler_port == 0
				|| addon.interceptor_labels.is_empty())
		{
			return Err(ManifestError::Profile(
				"invalid HTTP add-on endpoint or selector".to_owned(),
			));
		}

		for cidr in &self.blocked_egress_cidrs {
			let valid = cidr.split_once('/').is_some_and(|(address, prefix)| {
				address.parse::<std::net::Ipv4Addr>().is_ok()
					&& prefix.parse::<u8>().is_ok_and(|prefix| prefix <= 32)
			});

			if !valid {
				return Err(ManifestError::Profile(
					"invalid IPv4 egress CIDR".to_owned(),
				));
			}
		}

		for (key, value) in &self.tenant_node_selector {
			if !is_label_key(key) || !is_label_value(value) {
				return Err(ManifestError::Profile(
					"invalid tenant_node_selector label key or value".to_owned(),
				));
			}
		}

		for toleration in &self.tenant_tolerations {
			validate_toleration(toleration)?;
		}

		Ok(())
	}
}

fn is_label_key(key: &str) -> bool {
	if key.is_empty() || key.len() > 253 + 1 + 63 {
		return false;
	}

	let name = match key.split_once('/') {
		Some((prefix, name)) => {
			if prefix.is_empty() || prefix.len() > 253 || !prefix.split('.').all(is_dns_label) {
				return false;
			}

			name
		}
		None => key,
	};

	!name.is_empty()
		&& name.len() <= 63
		&& name
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
		&& name
			.bytes()
			.next()
			.is_some_and(|b| b.is_ascii_alphanumeric())
		&& name
			.bytes()
			.last()
			.is_some_and(|b| b.is_ascii_alphanumeric())
}

fn is_label_value(value: &str) -> bool {
	value.len() <= 63
		&& (value.is_empty()
			|| (value
				.bytes()
				.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
				&& value
					.bytes()
					.next()
					.is_some_and(|b| b.is_ascii_alphanumeric())
				&& value
					.bytes()
					.last()
					.is_some_and(|b| b.is_ascii_alphanumeric())))
}

fn validate_toleration(toleration: &TolerationSpec) -> Result<(), ManifestError> {
	if !is_label_key(&toleration.key) {
		return Err(ManifestError::Profile(
			"invalid tenant_tolerations key".to_owned(),
		));
	}

	match toleration.operator.as_str() {
		"Equal" => {
			if let Some(value) = &toleration.value
				&& !is_label_value(value)
			{
				return Err(ManifestError::Profile(
					"invalid tenant_tolerations value".to_owned(),
				));
			}
		}
		"Exists" => {
			if toleration.value.is_some() {
				return Err(ManifestError::Profile(
					"tenant_tolerations with operator Exists must not set value".to_owned(),
				));
			}
		}
		_ => {
			return Err(ManifestError::Profile(
				"tenant_tolerations operator must be Equal or Exists".to_owned(),
			));
		}
	}
	if !matches!(
		toleration.effect.as_str(),
		"" | "NoSchedule" | "PreferNoSchedule" | "NoExecute"
	) {
		return Err(ManifestError::Profile(
			"tenant_tolerations effect must be NoSchedule, PreferNoSchedule, NoExecute, or empty"
				.to_owned(),
		));
	}
	Ok(())
}

/// The values behind a release spec's `secret_env` keys.
///
/// The map is deliberately not `Serialize`, so a value cannot be serialized
/// into anything but a Secret's data, and `Debug` and `Display` print
/// nothing but `[redacted]`, so no log line or error can carry one.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretValues {
	inner: BTreeMap<String, String>,
	image_pull: Option<RegistryLogin>,
	postgres_ca: Option<String>,
}

/// How a registry is signed in to, to pull a release's images.
#[derive(Clone, PartialEq, Eq)]
struct RegistryLogin {
	registry: String,
	username: String,
	password: String,
}

impl SecretValues {
	/// Values keyed the way the spec's `secret_env` names them.
	#[must_use]
	pub fn new(inner: BTreeMap<String, String>) -> Self {
		Self {
			inner,
			image_pull: None,
			postgres_ca: None,
		}
	}

	/// These values, and the login the release's pods pull their images from
	/// `registry` with: the host its images' names start with.
	#[must_use]
	pub fn with_image_pull(
		mut self,
		registry: impl Into<String>,
		username: impl Into<String>,
		password: impl Into<String>,
	) -> Self {
		self.image_pull = Some(RegistryLogin {
			registry: registry.into(),
			username: username.into(),
			password: password.into(),
		});
		self
	}

	/// These values, and `certificates`: the authorities, in PEM, that signed
	/// the certificate of the shared Postgres server the release's
	/// `DATABASE_URL` names. They are no secret, only what an app needs to
	/// check that server before it sends its password.
	#[must_use]
	pub fn with_postgres_ca(mut self, certificates: impl Into<String>) -> Self {
		self.postgres_ca = Some(certificates.into());
		self
	}

	/// The certificates [`with_postgres_ca`](Self::with_postgres_ca) added.
	#[must_use]
	pub fn postgres_ca(&self) -> Option<&str> {
		self.postgres_ca.as_deref()
	}

	/// The value one key holds, for the one place a Secret is written.
	#[must_use]
	pub fn get(&self, key: &str) -> Option<&str> {
		self.inner.get(key).map(String::as_str)
	}

	#[cfg(feature = "kube")]
	pub(crate) fn redact(&self, text: &str) -> String {
		let mut redacted = text.to_owned();

		for value in self
			.inner
			.values()
			.chain(self.image_pull.iter().map(|login| &login.password))
			.filter(|value| !value.is_empty())
		{
			redacted = redacted.replace(value, "[redacted]");
		}

		redacted
	}
}

impl std::fmt::Debug for SecretValues {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str("[redacted]")
	}
}

impl std::fmt::Display for SecretValues {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str("[redacted]")
	}
}

/// Why a release cannot be turned into manifests.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
	#[error(
		"sleeping HTTP processes require at least one route and reserve the Service name \
		 http-interceptor"
	)]
	SleepRouting,
	#[error("invalid cluster profile: {0}")]
	Profile(String),
	/// The spec is not applicable anywhere; fix it first.
	#[error("the release spec is invalid: {0}")]
	Invalid(#[from] SpecError),
	#[error(
		"the process {process:?} cannot sleep: this cluster has no HTTP scaler (`keda_http` is \
		 false), so min = 0 would take every replica away and never bring one back. Install the \
		 KEDA HTTP add-on on the cluster, or set the process's minimum to 1"
	)]
	SleepWithoutScaler { process: String },
	#[error(
		"the route {prefix:?} on {hostname} points at the process {process:?}, which strips \
		 cookies, but a plain Ingress cannot remove the app's Cookie header from requests or \
		 Set-Cookie from answers, so the process would receive every visitor's session. Make the \
		 route private, serve it from the cloud's edge, or trust the process with the app's \
		 cookies"
	)]
	StripCookies {
		hostname: String,
		prefix: String,
		process: String,
	},
	#[error(
		"no value for the secret key {key:?}, which the process {process:?} reads as \
		 {variable:?}. Give the release's secrets a value for it before applying"
	)]
	MissingSecret {
		process: String,
		variable: String,
		key: String,
	},
	#[error(
		"{hostname} asks for an issued certificate, but the cluster names no cert-manager cluster \
		 issuer (`cluster_issuer` is unset). Set one on the cluster profile, or use the wildcard \
		 certificate"
	)]
	NoIssuer { hostname: String },
	#[error(
		"{hostname} uses the wildcard certificate, but the cluster profile names no wildcard \
		 secret"
	)]
	NoWildcardSecret { hostname: String },
	#[error("the routes on {hostname} disagree about TLS: one host is served by one certificate")]
	MixedTls { hostname: String },
	#[error("the manifests could not be written as YAML: {0}")]
	Yaml(String),
}

/// One Kubernetes object of a release. Serializes to the exact JSON or YAML
/// the API server receives — `apiVersion`, `kind`, `metadata`, and the body
/// together, with no wrapper around them.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
#[expect(
	clippy::large_enum_variant,
	reason = "one enum holds whole Kubernetes objects, and a Deployment is larger than a \
	          Namespace by design"
)]
pub enum Object {
	Namespace(core::Namespace),
	ResourceQuota(core::ResourceQuota),
	LimitRange(core::LimitRange),
	NetworkPolicy(networking::NetworkPolicy),
	ServiceAccount(core::ServiceAccount),
	Secret(core::Secret),
	PersistentVolumeClaim(core::PersistentVolumeClaim),
	Deployment(apps::Deployment),
	Service(core::Service),
	HorizontalPodAutoscaler(autoscaling::HorizontalPodAutoscaler),
	PodDisruptionBudget(policy::PodDisruptionBudget),
	Ingress(networking::Ingress),
	Traefik(TraefikResource),
	InterceptorRoute(InterceptorRoute),
	ScaledObject(ScaledObject),
	CnpgCluster(CnpgCluster),
	CnpgPooler(CnpgPooler),
}

impl Object {
	/// The object's Kubernetes kind.
	#[must_use]
	pub fn kind(&self) -> &'static str {
		match self {
			Self::Namespace(_) => "Namespace",
			Self::ResourceQuota(_) => "ResourceQuota",
			Self::LimitRange(_) => "LimitRange",
			Self::NetworkPolicy(_) => "NetworkPolicy",
			Self::ServiceAccount(_) => "ServiceAccount",
			Self::Secret(_) => "Secret",
			Self::PersistentVolumeClaim(_) => "PersistentVolumeClaim",
			Self::Deployment(_) => "Deployment",
			Self::Service(_) => "Service",
			Self::HorizontalPodAutoscaler(_) => "HorizontalPodAutoscaler",
			Self::PodDisruptionBudget(_) => "PodDisruptionBudget",
			Self::Ingress(_) => "Ingress",
			Self::Traefik(resource) => resource.kind,
			Self::InterceptorRoute(_) => "InterceptorRoute",
			Self::ScaledObject(_) => "ScaledObject",
			Self::CnpgCluster(_) => "Cluster",
			Self::CnpgPooler(_) => "Pooler",
		}
	}

	/// The object's name. Every object this crate builds names itself, so
	/// this is always present for them.
	#[must_use]
	pub fn name(&self) -> Option<&str> {
		self.object_meta().name.as_deref()
	}

	/// The object's namespace. Only the Namespace object itself has none.
	#[must_use]
	pub fn namespace(&self) -> Option<&str> {
		self.object_meta().namespace.as_deref()
	}

	/// The object as one YAML document, ending in a newline.
	///
	/// # Errors
	/// [`ManifestError::Yaml`] when the object cannot be written as YAML,
	/// which the objects this crate builds never produce.
	pub fn to_yaml(&self) -> Result<String, ManifestError> {
		yaml_serde::to_string(self).map_err(|error| ManifestError::Yaml(error.to_string()))
	}

	fn object_meta(&self) -> &meta::ObjectMeta {
		match self {
			Self::Namespace(o) => &o.metadata,
			Self::ResourceQuota(o) => &o.metadata,
			Self::LimitRange(o) => &o.metadata,
			Self::NetworkPolicy(o) => &o.metadata,
			Self::ServiceAccount(o) => &o.metadata,
			Self::Secret(o) => &o.metadata,
			Self::PersistentVolumeClaim(o) => &o.metadata,
			Self::Deployment(o) => &o.metadata,
			Self::Service(o) => &o.metadata,
			Self::HorizontalPodAutoscaler(o) => &o.metadata,
			Self::PodDisruptionBudget(o) => &o.metadata,
			Self::Ingress(o) => &o.metadata,
			Self::Traefik(o) => &o.metadata,
			Self::InterceptorRoute(o) => &o.metadata,
			Self::ScaledObject(o) => &o.metadata,
			Self::CnpgCluster(o) => &o.metadata,
			Self::CnpgPooler(o) => &o.metadata,
		}
	}
}

/// KEDA's HTTP scaled object: the sleeping process's target, its replica
/// bounds, and the hosts and prefixes that wake it. The cluster installs
/// the CRD, so this is a plain serde struct, not a `k8s-openapi` type. The
/// fields are the object's body exactly as it serializes.
#[derive(Debug, Clone, Serialize)]
pub struct ScaledObject {
	#[serde(rename = "apiVersion")]
	pub api_version: &'static str,
	pub kind: &'static str,
	pub metadata: meta::ObjectMeta,
	pub spec: ScaledObjectSpec,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScaledObjectSpec {
	#[serde(rename = "scaleTargetRef")]
	pub scale_target_ref: HttpScaleTargetRef,
	#[serde(rename = "minReplicaCount")]
	pub replicas_min: u32,
	#[serde(rename = "maxReplicaCount")]
	pub replicas_max: u32,
	pub triggers: Vec<HttpTrigger>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HttpScaleTargetRef {
	pub name: String,
	#[serde(rename = "apiVersion")]
	pub api_version: &'static str,
	pub kind: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct HttpTrigger {
	#[serde(rename = "type")]
	pub kind: &'static str,
	pub metadata: BTreeMap<String, String>,
}

/// HTTP add-on 0.16 route schema:
/// <https://github.com/kedacore/http-add-on/blob/v0.16.0/config/crd/bases/http.keda.sh_interceptorroutes.yaml>
#[derive(Debug, Clone, Serialize)]
pub struct InterceptorRoute {
	#[serde(rename = "apiVersion")]
	pub api_version: &'static str,
	pub kind: &'static str,
	pub metadata: meta::ObjectMeta,
	pub spec: InterceptorRouteSpec,
}

/// Namespaced asset router or redirect middleware for an active release.
#[derive(Debug, Clone, Serialize)]
pub struct TraefikResource {
	#[serde(rename = "apiVersion")]
	pub api_version: &'static str,
	pub kind: &'static str,
	pub metadata: meta::ObjectMeta,
	pub spec: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InterceptorRouteSpec {
	pub target: HttpTarget,
	pub rules: Vec<HttpRule>,
	pub scaling_metric: HttpMetric,
}

#[derive(Debug, Clone, Serialize)]
pub struct HttpTarget {
	pub service: String,
	pub port: u16,
}

#[derive(Debug, Clone, Serialize)]
pub struct HttpRule {
	pub hosts: Vec<String>,
	pub paths: Vec<HttpPath>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HttpPath {
	pub value: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HttpMetric {
	pub concurrency: Concurrency,
}

#[derive(Debug, Clone, Serialize)]
pub struct Concurrency {
	#[serde(rename = "targetValue")]
	pub target_value: u32,
}

/// `CloudNativePG` `Cluster` (`postgresql.cnpg.io/v1`) for a tenant's
/// dedicated managed Postgres instance inside its own namespace.
#[derive(Debug, Clone, Serialize)]
pub struct CnpgCluster {
	#[serde(rename = "apiVersion")]
	pub api_version: &'static str,
	pub kind: &'static str,
	pub metadata: meta::ObjectMeta,
	pub spec: CnpgClusterSpec,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CnpgClusterSpec {
	pub instances: u16,
	pub enable_superuser_access: bool,
	pub certificates: CnpgCertificates,
	pub bootstrap: CnpgBootstrap,
	pub postgresql: CnpgPostgresqlConfig,
	pub resources: core::ResourceRequirements,
	pub storage: CnpgStorage,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub affinity: Option<CnpgAffinity>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub backup: Option<CnpgBackup>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CnpgCertificates {
	/// Names the server's certificate is good for, besides its own Services'.
	#[serde(rename = "serverAltDNSNames")]
	pub server_alt_dns_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CnpgBootstrap {
	pub initdb: CnpgInitDb,
}

#[derive(Debug, Clone, Serialize)]
pub struct CnpgInitDb {
	pub database: String,
	pub owner: String,
	pub secret: core::LocalObjectReference,
}

#[derive(Debug, Clone, Serialize)]
pub struct CnpgPostgresqlConfig {
	pub parameters: BTreeMap<String, String>,
	pub pg_hba: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CnpgStorage {
	pub size: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub storage_class: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CnpgAffinity {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub pod_anti_affinity_type: Option<&'static str>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub node_selector: Option<BTreeMap<String, String>>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub tolerations: Option<Vec<core::Toleration>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CnpgBackup {
	pub barman_object_store: CnpgBarmanObjectStore,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CnpgBarmanObjectStore {
	pub destination_path: String,
	pub wal: CnpgWalConfig,
}

#[derive(Debug, Clone, Serialize)]
pub struct CnpgWalConfig {
	pub compression: &'static str,
}

/// `CloudNativePG` `Pooler` (`postgresql.cnpg.io/v1`) running `PgBouncer` in
/// transaction mode in front of a dedicated `Cluster/db`.
#[derive(Debug, Clone, Serialize)]
pub struct CnpgPooler {
	#[serde(rename = "apiVersion")]
	pub api_version: &'static str,
	pub kind: &'static str,
	pub metadata: meta::ObjectMeta,
	pub spec: CnpgPoolerSpec,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CnpgPoolerSpec {
	pub cluster: core::LocalObjectReference,
	pub instances: u16,
	#[serde(rename = "type")]
	pub pooler_type: &'static str,
	pub pgbouncer: CnpgPgBouncer,
	pub template: CnpgPoolerTemplate,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CnpgPgBouncer {
	pub pool_mode: &'static str,
	pub parameters: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CnpgPoolerTemplate {
	pub spec: CnpgPoolerPodSpec,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CnpgPoolerPodSpec {
	pub containers: Vec<CnpgPoolerContainer>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub node_selector: Option<BTreeMap<String, String>>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub tolerations: Option<Vec<core::Toleration>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CnpgPoolerContainer {
	pub name: &'static str,
	pub resources: core::ResourceRequirements,
}

/// The Kubernetes objects of one release, in one deterministic order: the
/// namespace first, then what shapes it (quota, limit range, network), then
/// what runs in it (account, secrets, claims, dedicated database, deployments,
/// services, scaling, disruption budgets), then what fronts it (ingresses).
///
/// # Errors
/// [`ManifestError`] when the spec cannot be honored: an invalid spec, a
/// secret with no value, sleep on a cluster that cannot wake a sleeping
/// process, cookies to strip where the edge cannot, or a certificate
/// nobody can issue.
pub fn manifests(
	spec: &ReleaseSpec,
	cluster: &ClusterProfile,
	secrets: &SecretValues,
) -> Result<Vec<Object>, ManifestError> {
	spec.validate()?;
	cluster.validate()?;

	if spec.processes.iter().any(|process| process.scale.sleep)
		&& (spec
			.processes
			.iter()
			.any(|process| process.name == "http-interceptor")
			|| spec.processes.iter().any(|process| {
				process.scale.sleep
					&& !spec
						.routes
						.iter()
						.any(|route| route.process == process.name)
			})) {
		return Err(ManifestError::SleepRouting);
	}
	let namespace = spec.environment.namespace();
	let labels = labels(spec);
	let mut objects = Vec::new();
	objects.push(namespace_object(&namespace, &labels));
	objects.extend(quota_objects(spec, cluster, &namespace, &labels));
	objects.extend(network_policies(spec, cluster, &namespace, &labels));
	objects.push(service_account_object(&namespace, &labels));
	objects.extend(secret_objects(spec, secrets, &namespace, &labels)?);
	objects.extend(claim_objects(spec, &namespace, &labels));
	objects.extend(dedicated_database_objects(
		spec, cluster, &namespace, &labels,
	));
	objects.extend(deployment_objects(
		spec, cluster, secrets, &namespace, &labels,
	)?);
	objects.extend(service_objects(spec, &namespace, &labels));
	objects.extend(platform_objects(spec, &namespace, &labels));

	if spec.processes.iter().any(|process| process.scale.sleep)
		&& let Some(addon) = &cluster.keda_http
	{
		// The add-on documents an ExternalName bridge for namespace-local
		// Ingress backends: https://github.com/kedacore/http-add-on/blob/v0.16.0/examples/xkcd/templates/externalservice.yaml
		objects.push(Object::Service(core::Service {
			metadata: object_meta(Some(&namespace), "http-interceptor", &labels),
			spec: Some(core::ServiceSpec {
				type_: Some("ExternalName".to_owned()),
				external_name: Some(format!(
					"{}.{}.svc.cluster.local",
					addon.interceptor_service, addon.namespace
				)),
				ports: Some(vec![core::ServicePort {
					port: i32::from(addon.interceptor_port),
					..Default::default()
				}]),
				..Default::default()
			}),
			status: None,
		}));
	}
	objects.extend(scaling_objects(spec, cluster, &namespace, &labels)?);
	objects.extend(budget_objects(spec, &namespace, &labels));

	if spec.policy.confidential.is_some() {
		if spec.web_assets.is_some() {
			return Err(ManifestError::Profile(
				"confidential releases with TLS pass-through cannot terminate HTTPS at the \
				 gateway for web asset redirects"
					.into(),
			));
		}

		objects.extend(confidential_passthrough_routes(spec, &namespace, &labels)?);
	} else {
		objects.extend(ingress_objects(spec, cluster, &namespace, &labels)?);
	}

	if let Some(assets) = &spec.web_assets {
		let origin = cluster.web_assets_public_url.as_deref().ok_or_else(|| {
			ManifestError::Profile("no CDN origin configured for the uploaded assets".into())
		})?;
		let resource = |kind, name, body| {
			Object::Traefik(TraefikResource {
				api_version: "traefik.io/v1alpha1",
				kind,
				metadata: object_meta(Some(&namespace), name, &labels),
				spec: body,
			})
		};
		let middleware = "web-assets-cdn";
		objects.push(resource("Middleware", middleware, serde_json::json!({
			"redirectRegex": {
				"regex": format!("^https?://[^/]+/{}/(.*)$", assets.prefix.trim_start_matches('/').replace('.', "\\.")),
				"replacement": format!("{}/{}/${{1}}", origin.trim_end_matches('/'), assets.directory),
				"permanent": false,
			}
		})));
		let routes: Vec<_> = spec
			.routes
			.iter()
			.filter(|route| route.path_prefix == "/")
			.map(|route| {
				serde_json::json!({
					"match": format!("Host(`{}`) && PathPrefix(`{}/`)", route.hostname, assets.prefix),
					"kind": "Rule", "priority": 1000, "middlewares": [{"name": middleware}],
					"services": [{"name":"noop@internal","kind":"TraefikService"}]
				})
			})
			.collect();
		objects.push(resource(
			"IngressRoute",
			"web-assets-http",
			serde_json::json!({"entryPoints":["web"],"routes":routes}),
		));
		objects.push(resource(
			"IngressRoute",
			"web-assets-https",
			serde_json::json!({"entryPoints":["websecure"],"routes":routes,"tls":{}}),
		));
	}

	for object in &mut objects {
		let Object::Deployment(deployment) = object else {
			continue;
		};
		let Some(process) = spec
			.processes
			.iter()
			.find(|process| Some(&process.name) == deployment.metadata.name.as_ref())
		else {
			continue;
		};

		if secrets.image_pull.is_some()
			&& let Some(pod) = deployment
				.spec
				.as_mut()
				.and_then(|deployment| deployment.template.spec.as_mut())
		{
			// Beside the cluster's own, when it has one.
			pod.image_pull_secrets
				.get_or_insert_default()
				.push(core::LocalObjectReference {
					name: IMAGE_PULL_SECRET.to_owned(),
				});
		}

		if !process.secret_env.is_empty() {
			let checksum = secrets_checksum(process, secrets)?;

			if let Some(deployment_spec) = &mut deployment.spec {
				deployment_spec
					.template
					.metadata
					.get_or_insert_default()
					.annotations
					.get_or_insert_default()
					.insert("leptoskit.cloud/secrets-checksum".to_owned(), checksum);
			}
		}
	}

	Ok(objects)
}

/// What changes when any value `process` reads does, so that a new value
/// starts new pods.
fn secrets_checksum(process: &Process, secrets: &SecretValues) -> Result<String, ManifestError> {
	let mut checksum = Sha256::new();

	for key in process.secret_env.values() {
		let value = secrets
			.get(key)
			.ok_or_else(|| ManifestError::MissingSecret {
				process: process.name.clone(),
				key: key.clone(),
				variable: String::new(),
			})?;
		checksum.update((key.len() as u64).to_be_bytes());
		checksum.update(key);
		checksum.update((value.len() as u64).to_be_bytes());
		checksum.update(value);
	}

	Ok(format!("{:x}", checksum.finalize()))
}

/// The labels every object of the release carries: who manages it and which
/// organisation, project, environment, and deployment it serves.
fn labels(spec: &ReleaseSpec) -> BTreeMap<String, String> {
	BTreeMap::from([
		(MANAGED_BY_LABEL.to_owned(), MANAGED_BY.to_owned()),
		(
			format!("{LEPTOSKIT_LABEL_PREFIX}organization"),
			spec.environment.organization.slug.clone(),
		),
		(
			format!("{LEPTOSKIT_LABEL_PREFIX}project"),
			spec.environment.project.slug.clone(),
		),
		(
			format!("{LEPTOSKIT_LABEL_PREFIX}environment"),
			spec.environment.environment.slug.clone(),
		),
		(
			format!("{LEPTOSKIT_LABEL_PREFIX}deployment"),
			spec.deployment.to_string(),
		),
	])
}

fn object_meta(
	namespace: Option<&str>,
	name: &str,
	labels: &BTreeMap<String, String>,
) -> meta::ObjectMeta {
	meta::ObjectMeta {
		name: Some(name.to_owned()),
		namespace: namespace.map(str::to_owned),
		labels: Some(labels.clone()),
		..Default::default()
	}
}

fn quantity(value: String) -> Quantity {
	Quantity(value)
}

fn cpu_millis(millis: u32) -> Quantity {
	quantity(format!("{millis}m"))
}

fn memory_mib(mib: u32) -> Quantity {
	quantity(format!("{mib}Mi"))
}

fn storage_gib(gib: u32) -> Quantity {
	quantity(format!("{gib}Gi"))
}

/// The namespace, held to the restricted Pod Security profile at every
/// level: nothing in the environment may run privileged.
fn namespace_object(namespace: &str, labels: &BTreeMap<String, String>) -> Object {
	let mut security = labels.clone();

	for level in ["enforce", "warn", "audit"] {
		security.insert(
			format!("pod-security.kubernetes.io/{level}"),
			"restricted".to_owned(),
		);
	}

	Object::Namespace(core::Namespace {
		metadata: object_meta(None, namespace, &security),
		spec: None,
		status: None,
	})
}

/// The quota and the limit range, from the policy's numbers: what the whole
/// environment may take, and the most any one container may ask for.
fn quota_objects(
	spec: &ReleaseSpec,
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Vec<Object> {
	let quota = &spec.policy.quota;
	let ephemeral_request_mib = 64_u32.min(cluster.tmp_size_limit_mib);
	let ephemeral_limit_mib = cluster.tmp_size_limit_mib.saturating_mul(2);
	let mut objects = vec![Object::ResourceQuota(core::ResourceQuota {
		metadata: object_meta(Some(namespace), "quota", labels),
		spec: Some(core::ResourceQuotaSpec {
			hard: Some(BTreeMap::from([
				("requests.cpu".to_owned(), cpu_millis(quota.cpu_millis)),
				("limits.cpu".to_owned(), cpu_millis(quota.cpu_millis)),
				("requests.memory".to_owned(), memory_mib(quota.memory_mib)),
				("limits.memory".to_owned(), memory_mib(quota.memory_mib)),
				(
					"requests.ephemeral-storage".to_owned(),
					memory_mib(ephemeral_request_mib.saturating_mul(quota.pods)),
				),
				(
					"limits.ephemeral-storage".to_owned(),
					memory_mib(ephemeral_limit_mib.saturating_mul(quota.pods)),
				),
				("pods".to_owned(), quantity(quota.pods.to_string())),
				(
					"requests.storage".to_owned(),
					storage_gib(quota.storage_gib),
				),
			])),
			scopes: None,
			scope_selector: None,
		}),
		status: None,
	})];
	// When a dedicated CloudNativePG cluster runs in this namespace, CNPG's
	// operator-managed containers (`postgres`, `bootstrap-controller`,
	// `pgbouncer`) do not declare `ephemeral-storage` requests/limits. Supply
	// LimitRange defaults so Kubernetes's `ResourceQuota` admits them.
	let (default_limits, default_requests) = if spec.database.is_some() {
		(
			Some(BTreeMap::from([(
				"ephemeral-storage".to_owned(),
				memory_mib(ephemeral_limit_mib),
			)])),
			Some(BTreeMap::from([(
				"ephemeral-storage".to_owned(),
				memory_mib(ephemeral_request_mib),
			)])),
		)
	} else {
		(None, None)
	};

	objects.push(Object::LimitRange(core::LimitRange {
		metadata: object_meta(Some(namespace), "limits", labels),
		spec: Some(core::LimitRangeSpec {
			limits: vec![core::LimitRangeItem {
				type_: "Container".to_owned(),
				max: Some(BTreeMap::from([
					("cpu".to_owned(), cpu_millis(quota.cpu_millis)),
					("memory".to_owned(), memory_mib(quota.memory_mib)),
					(
						"ephemeral-storage".to_owned(),
						memory_mib(ephemeral_limit_mib),
					),
				])),
				min: None,
				default: default_limits,
				default_request: default_requests,
				max_limit_request_ratio: None,
			}],
		}),
	}));
	objects
}

/// Every pod of the environment starts with nothing allowed — no way in,
/// no way out — and the policies after the first one open exactly the doors
/// the release asks for, nothing more.
fn network_policies(
	spec: &ReleaseSpec,
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Vec<Object> {
	let mut policies = vec![
		network_policy(
			"default-deny",
			namespace,
			labels,
			&["Ingress", "Egress"],
			Some(Vec::new()),
			Some(Vec::new()),
		),
		network_policy(
			"allow-same-namespace",
			namespace,
			labels,
			&["Ingress", "Egress"],
			Some(vec![ingress_from_namespace_peer()]),
			Some(vec![egress_to_namespace_peer()]),
		),
	];
	policies.extend(ingress_policies(spec, cluster, namespace, labels));

	if !cluster.edge_terminated_custom_domains
		&& spec.routes.iter().any(|route| route.tls == Tls::Issued)
	{
		policies.push(acme_http01_solver_policy(cluster, namespace, labels));
	}
	policies.push(dns_policy(cluster, namespace, labels));

	if spec.policy.egress == Egress::Internet {
		if spec.policy.egress_allowlist.is_empty() {
			policies.push(internet_policy(cluster, namespace, labels));
		} else {
			policies.push(egress_allowlist_policy(
				&spec.policy.egress_allowlist,
				namespace,
				labels,
			));
		}
	}

	if let Some(database) = &spec.policy.database {
		policies.push(database_policy(database, namespace, labels));
	}

	if spec.database.is_some() {
		policies.push(dedicated_database_policy(namespace, labels));
	}

	for service in &spec.platform {
		policies.push(platform_policy(service, namespace, labels));
	}

	policies
}

fn network_policy(
	name: &str,
	namespace: &str,
	labels: &BTreeMap<String, String>,
	types: &[&str],
	ingress: Option<Vec<networking::NetworkPolicyIngressRule>>,
	egress: Option<Vec<networking::NetworkPolicyEgressRule>>,
) -> Object {
	Object::NetworkPolicy(networking::NetworkPolicy {
		metadata: object_meta(Some(namespace), name, labels),
		spec: Some(spec_for_types(types, ingress, egress)),
	})
}

fn spec_for_types(
	types: &[&str],
	ingress: Option<Vec<networking::NetworkPolicyIngressRule>>,
	egress: Option<Vec<networking::NetworkPolicyEgressRule>>,
) -> networking::NetworkPolicySpec {
	networking::NetworkPolicySpec {
		// Every pod of the namespace: the allows are additive on top of the
		// default deny.
		pod_selector: Some(meta::LabelSelector::default()),
		policy_types: Some(types.iter().map(|t| (*t).to_owned()).collect()),
		ingress,
		egress,
	}
}

/// Traffic between the environment's own pods, in both directions, on any
/// port.
fn same_namespace_peer() -> networking::NetworkPolicyPeer {
	networking::NetworkPolicyPeer {
		pod_selector: Some(meta::LabelSelector::default()),
		namespace_selector: None,
		ip_block: None,
	}
}

fn ingress_from_namespace_peer() -> networking::NetworkPolicyIngressRule {
	networking::NetworkPolicyIngressRule {
		ports: None,
		from: Some(vec![same_namespace_peer()]),
	}
}

fn egress_to_namespace_peer() -> networking::NetworkPolicyEgressRule {
	networking::NetworkPolicyEgressRule {
		ports: None,
		to: Some(vec![same_namespace_peer()]),
	}
}

fn peer_from_namespace(namespace: &str) -> networking::NetworkPolicyPeer {
	networking::NetworkPolicyPeer {
		namespace_selector: Some(meta::LabelSelector {
			match_labels: Some(BTreeMap::from([(
				NAMESPACE_NAME_LABEL.to_owned(),
				namespace.to_owned(),
			)])),
			match_expressions: None,
		}),
		pod_selector: None,
		ip_block: None,
	}
}

fn tcp_door(port: u16) -> networking::NetworkPolicyPort {
	networking::NetworkPolicyPort {
		protocol: Some("TCP".to_owned()),
		port: Some(IntOrString::Int(i32::from(port))),
		end_port: None,
	}
}

fn udp_door(port: u16) -> networking::NetworkPolicyPort {
	networking::NetworkPolicyPort {
		protocol: Some("UDP".to_owned()),
		port: Some(IntOrString::Int(i32::from(port))),
		end_port: None,
	}
}

/// One policy per routed process: the edge's namespace may reach that
/// process on its own port, and nothing else reaches it from outside. The
/// pod selector keeps each policy on its own process's pods.
fn ingress_policies(
	spec: &ReleaseSpec,
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Vec<Object> {
	let mut routed: Vec<&Process> = Vec::new();

	for route in &spec.routes {
		let Some(process) = spec.processes.iter().find(|p| p.name == route.process) else {
			// The spec was validated: a route always names a process.
			continue;
		};

		if !routed.contains(&process) {
			routed.push(process);
		}
	}

	routed
		.into_iter()
		.map(|process| ingress_policy_for(process, cluster, namespace, labels))
		.collect()
}

fn ingress_policy_for(
	process: &Process,
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Object {
	let mut policy_labels = labels.clone();
	policy_labels.insert(NAME_LABEL.to_owned(), process.name.clone());
	let from = networking::NetworkPolicyIngressRule {
		ports: Some(vec![tcp_door(process.port)]),
		from: Some(vec![if process.scale.sleep {
			let mut peer = peer_from_namespace(
				cluster
					.keda_http
					.as_ref()
					.map_or("", |addon| addon.namespace.as_str()),
			);
			peer.pod_selector = cluster.keda_http.as_ref().map(|addon| meta::LabelSelector {
				match_labels: Some(addon.interceptor_labels.clone()),
				match_expressions: None,
			});
			peer
		} else {
			peer_from_namespace(&cluster.ingress_namespace)
		}]),
	};
	Object::NetworkPolicy(networking::NetworkPolicy {
		metadata: object_meta(
			Some(namespace),
			&format!("allow-from-ingress-{}", process.name),
			&policy_labels,
		),
		spec: Some(networking::NetworkPolicySpec {
			pod_selector: Some(meta::LabelSelector {
				match_labels: Some(BTreeMap::from([(
					NAME_LABEL.to_owned(),
					process.name.clone(),
				)])),
				match_expressions: None,
			}),
			policy_types: Some(vec!["Ingress".to_owned()]),
			ingress: Some(vec![from]),
			egress: None,
		}),
	})
}

/// Allows Traefik (in `cluster.ingress_namespace`) to reach cert-manager's
/// ephemeral HTTP-01 challenge solver pods (`port 8089`) inside a tenant
/// namespace when custom domains use cert-manager rather than edge-terminated
/// TLS.
fn acme_http01_solver_policy(
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Object {
	let from = networking::NetworkPolicyIngressRule {
		ports: Some(vec![tcp_door(8089)]),
		from: Some(vec![peer_from_namespace(&cluster.ingress_namespace)]),
	};
	Object::NetworkPolicy(networking::NetworkPolicy {
		metadata: object_meta(Some(namespace), "allow-acme-http01-solver", labels),
		spec: Some(networking::NetworkPolicySpec {
			pod_selector: Some(meta::LabelSelector {
				match_labels: Some(BTreeMap::from([(
					"acme.cert-manager.io/http01-solver".to_owned(),
					"true".to_owned(),
				)])),
				match_expressions: None,
			}),
			policy_types: Some(vec!["Ingress".to_owned()]),
			ingress: Some(vec![from]),
			egress: None,
		}),
	})
}

/// DNS in the cluster's own namespace, over UDP and TCP 53. Even under
/// [`Egress::None`] the door stays open: a process with no other egress can
/// still resolve names.
fn dns_policy(
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Object {
	let to = vec![networking::NetworkPolicyEgressRule {
		to: Some(vec![peer_from_namespace(&cluster.dns_namespace)]),
		ports: Some(vec![udp_door(53), tcp_door(53)]),
	}];
	network_policy("allow-dns", namespace, labels, &["Egress"], None, Some(to))
}

/// The internet, except the ranges the cluster operator blocked: its own
/// pod and service CIDRs, link-local, and the private ranges. A cloud
/// metadata endpoint rides link-local, so a tenant pod cannot reach one.
fn internet_policy(
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Object {
	let to = vec![networking::NetworkPolicyEgressRule {
		to: Some(vec![networking::NetworkPolicyPeer {
			ip_block: Some(networking::IPBlock {
				cidr: "0.0.0.0/0".to_owned(),
				except: (!cluster.blocked_egress_cidrs.is_empty())
					.then(|| cluster.blocked_egress_cidrs.clone()),
			}),
			namespace_selector: None,
			pod_selector: None,
		}]),
		ports: None,
	}];
	network_policy(
		"allow-internet",
		namespace,
		labels,
		&["Egress"],
		None,
		Some(to),
	)
}

/// Only the public CIDR prefixes explicitly declared in
/// `Policy::egress_allowlist`, replacing open internet egress for verified
/// workloads so undeclared third-party exfiltration is blocked at the cluster
/// network layer.
fn egress_allowlist_policy(
	allowlist: &[String],
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Object {
	let peers = allowlist
		.iter()
		.map(|cidr| networking::NetworkPolicyPeer {
			ip_block: Some(networking::IPBlock {
				cidr: cidr.clone(),
				except: None,
			}),
			namespace_selector: None,
			pod_selector: None,
		})
		.collect();
	let to = vec![networking::NetworkPolicyEgressRule {
		to: Some(peers),
		ports: None,
	}];
	network_policy(
		"allow-egress-allowlist",
		namespace,
		labels,
		&["Egress"],
		None,
		Some(to),
	)
}

/// The database's namespace, on its port (and optional `PgBouncer` pooler port)
/// and nothing else.
fn database_policy(
	database: &DatabaseAccess,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Object {
	let mut ports = vec![tcp_door(database.port)];

	if let Some(pooler_port) = database.pooler_port
		&& pooler_port != database.port
	{
		ports.push(tcp_door(pooler_port));
	}
	let to = vec![networking::NetworkPolicyEgressRule {
		to: Some(vec![peer_from_namespace(&database.namespace)]),
		ports: Some(ports),
	}];
	network_policy(
		"allow-database",
		namespace,
		labels,
		&["Egress"],
		None,
		Some(to),
	)
}

/// Explicit intra-namespace TCP 5432 access between tenant pods,
/// `Pooler/db-pooler`, and `Cluster/db`, plus `cnpg-system` operator probes on
/// TCP 8000 / 9127.
fn dedicated_database_policy(namespace: &str, labels: &BTreeMap<String, String>) -> Object {
	let ingress = vec![
		networking::NetworkPolicyIngressRule {
			from: Some(vec![same_namespace_peer()]),
			ports: Some(vec![tcp_door(5432)]),
		},
		networking::NetworkPolicyIngressRule {
			from: Some(vec![peer_from_namespace("cnpg-system")]),
			ports: Some(vec![tcp_door(8000), tcp_door(9127)]),
		},
	];
	let egress = vec![networking::NetworkPolicyEgressRule {
		to: Some(vec![same_namespace_peer()]),
		ports: Some(vec![tcp_door(5432)]),
	}];
	network_policy(
		"allow-dedicated-database",
		namespace,
		labels,
		&["Ingress", "Egress"],
		Some(ingress),
		Some(egress),
	)
}

/// A platform service's namespace, on its port and nothing else: the
/// processes call it there, as the app's server calls the notifications
/// hub. The edge reaches it on its own.
fn platform_policy(
	service: &PlatformService,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Object {
	let to = vec![networking::NetworkPolicyEgressRule {
		to: Some(vec![peer_from_namespace(&service.namespace)]),
		ports: Some(vec![tcp_door(service.port)]),
	}];
	network_policy(
		&format!("allow-platform-{}", service.name),
		namespace,
		labels,
		&["Egress"],
		None,
		Some(to),
	)
}

/// A bridge in the environment's namespace to each platform service the
/// release reaches: an `ExternalName` Service, which an Ingress may name
/// as a backend, as the KEDA HTTP add-on's interceptor is named. Traefik
/// follows one only with `allowExternalNameServices` on.
fn platform_objects(
	spec: &ReleaseSpec,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Vec<Object> {
	spec.platform
		.iter()
		.map(|service| {
			Object::Service(core::Service {
				metadata: object_meta(Some(namespace), &service.name, labels),
				spec: Some(core::ServiceSpec {
					type_: Some("ExternalName".to_owned()),
					external_name: Some(service.host.clone()),
					ports: Some(vec![core::ServicePort {
						name: Some("http".to_owned()),
						port: i32::from(service.port),
						protocol: Some("TCP".to_owned()),
						..Default::default()
					}]),
					..Default::default()
				}),
				status: None,
			})
		})
		.collect()
}

/// The one service account every pod runs as. No token is mounted: nothing
/// in a tenant environment talks to the API server.
fn service_account_object(namespace: &str, labels: &BTreeMap<String, String>) -> Object {
	Object::ServiceAccount(core::ServiceAccount {
		metadata: object_meta(Some(namespace), SERVICE_ACCOUNT, labels),
		automount_service_account_token: Some(false),
		image_pull_secrets: None,
		secrets: None,
	})
}

/// The Secret holding the authority behind the release's `DATABASE_URL`, when
/// one of its processes has that address and the authority is known. A
/// dedicated server's is the one `CloudNativePG` keeps beside it.
fn postgres_ca_secret(spec: &ReleaseSpec, secrets: &SecretValues) -> Option<&'static str> {
	if !spec.processes.iter().any(trusts_postgres_ca) {
		return None;
	}

	if spec.database.is_some() {
		return Some("db-ca");
	}

	(spec.policy.database.is_some() && secrets.postgres_ca().is_some())
		.then_some(POSTGRES_CA_SECRET)
}

/// Whether `process` is given the authority: it has the database's address,
/// and names no authority of its own.
pub(crate) fn trusts_postgres_ca(process: &Process) -> bool {
	process.secret_env.contains_key("DATABASE_URL")
		&& !process.env.contains_key(POSTGRES_CA_VARIABLE)
		&& !process.secret_env.contains_key(POSTGRES_CA_VARIABLE)
}

/// Keep the usual name or directory unless the app already uses it.
fn available_ca_location(base: &str, taken: impl Fn(&str) -> bool) -> String {
	let mut candidate = base.to_owned();
	let mut suffix = 0;

	while taken(&candidate) {
		suffix += 1;
		candidate = format!("{base}-{suffix}");
	}

	candidate
}

/// Gives the processes in `objects` that have the database's address the
/// certificates of its authority, as a file that `leptoskit_db` and libpq read
/// by themselves. The whole directory is mounted, because a file mounted alone
/// never sees the authority's renewal.
fn trust_postgres_ca(spec: &ReleaseSpec, secrets: &SecretValues, objects: &mut [Object]) {
	let Some(secret) = postgres_ca_secret(spec, secrets) else {
		return;
	};

	for object in objects {
		let Object::Deployment(deployment) = object else {
			continue;
		};
		let trusts = spec.processes.iter().any(|process| {
			Some(&process.name) == deployment.metadata.name.as_ref() && trusts_postgres_ca(process)
		});
		let Some(pod) = deployment
			.spec
			.as_mut()
			.and_then(|deployment| deployment.template.spec.as_mut())
			.filter(|_| trusts)
		else {
			continue;
		};

		let volumes = pod.volumes.get_or_insert_default();
		let name = available_ca_location(POSTGRES_CA_VOLUME, |candidate| {
			volumes.iter().any(|volume| volume.name == candidate)
		});
		volumes.push(core::Volume {
			name: name.clone(),
			secret: Some(core::SecretVolumeSource {
				secret_name: Some(secret.to_owned()),
				// `CloudNativePG` keeps the authority's key in the same Secret.
				items: Some(vec![core::KeyToPath {
					key: POSTGRES_CA_KEY.to_owned(),
					path: POSTGRES_CA_KEY.to_owned(),
					mode: None,
				}]),
				..Default::default()
			}),
			..Default::default()
		});

		for container in &mut pod.containers {
			let mounts = container.volume_mounts.get_or_insert_default();
			// Below a volume of the app's, the mount would need a directory
			// made in that volume, and every numbered one is there as well.
			let usual = Path::new(POSTGRES_CA_DIRECTORY);
			let below_a_volume = mounts.iter().any(|mount| {
				let path = Path::new(&mount.mount_path);
				path != usual && usual.starts_with(path)
			});
			let base = if below_a_volume {
				POSTGRES_CA_OTHER_DIRECTORY
			} else {
				POSTGRES_CA_DIRECTORY
			};

			let directory = available_ca_location(base, |candidate| {
				mounts
					.iter()
					.any(|mount| Path::new(&mount.mount_path).starts_with(candidate))
			});
			mounts.push(core::VolumeMount {
				name: name.clone(),
				mount_path: directory.clone(),
				read_only: Some(true),
				..Default::default()
			});
			container.env.get_or_insert_default().push(core::EnvVar {
				name: POSTGRES_CA_VARIABLE.to_owned(),
				value: Some(format!("{directory}/{POSTGRES_CA_KEY}")),
				value_from: None,
			});
		}
	}
}

/// One Secret per process that reads any, plus `db-credentials` when the
/// release provisions a dedicated CNPG database — with the values
/// base64-encoded into the data, the only place a secret value ever appears.
fn secret_objects(
	spec: &ReleaseSpec,
	secrets: &SecretValues,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Result<Vec<Object>, ManifestError> {
	let mut objects = Vec::new();

	for process in &spec.processes {
		if process.secret_env.is_empty() {
			continue;
		}

		let mut data = BTreeMap::new();

		for (variable, key) in &process.secret_env {
			let value = secrets
				.get(key)
				.ok_or_else(|| ManifestError::MissingSecret {
					process: process.name.clone(),
					variable: variable.clone(),
					key: key.clone(),
				})?;
			// ByteString serializes as base64, the one form a secret value
			// ever takes outside the vault.
			data.insert(key.clone(), ByteString(value.as_bytes().to_vec()));
		}

		objects.push(Object::Secret(core::Secret {
			metadata: object_meta(Some(namespace), &secret_name(process), labels),
			type_: Some("Opaque".to_owned()),
			data: Some(data),
			immutable: None,
			string_data: None,
		}));
	}

	if let Some(db) = &spec.database {
		let password = secrets
			.get(&db.secret_key)
			.ok_or_else(|| ManifestError::MissingSecret {
				process: "db".to_owned(),
				variable: "password".to_owned(),
				key: db.secret_key.clone(),
			})?;

		let data = BTreeMap::from([
			(
				"username".to_owned(),
				ByteString(db.name.as_bytes().to_vec()),
			),
			(
				"password".to_owned(),
				ByteString(password.as_bytes().to_vec()),
			),
		]);
		objects.push(Object::Secret(core::Secret {
			metadata: object_meta(Some(namespace), DB_CREDENTIALS_SECRET, labels),
			type_: Some("kubernetes.io/basic-auth".to_owned()),
			data: Some(data),
			immutable: None,
			string_data: None,
		}));
	}

	if let Some(certificates) = secrets.postgres_ca()
		&& postgres_ca_secret(spec, secrets) == Some(POSTGRES_CA_SECRET)
	{
		objects.push(Object::Secret(core::Secret {
			metadata: object_meta(Some(namespace), POSTGRES_CA_SECRET, labels),
			type_: Some("Opaque".to_owned()),
			data: Some(BTreeMap::from([(
				POSTGRES_CA_KEY.to_owned(),
				ByteString(certificates.as_bytes().to_vec()),
			)])),
			immutable: None,
			string_data: None,
		}));
	}

	if let Some(login) = &secrets.image_pull {
		let config = serde_json::json!({
			"auths": {
				&login.registry: { "username": &login.username, "password": &login.password },
			},
		});
		objects.push(Object::Secret(core::Secret {
			metadata: object_meta(Some(namespace), IMAGE_PULL_SECRET, labels),
			type_: Some("kubernetes.io/dockerconfigjson".to_owned()),
			data: Some(BTreeMap::from([(
				".dockerconfigjson".to_owned(),
				ByteString(config.to_string().into_bytes()),
			)])),
			immutable: None,
			string_data: None,
		}));
	}

	Ok(objects)
}

fn claim_objects(
	spec: &ReleaseSpec,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Vec<Object> {
	let mut objects = Vec::new();

	for process in &spec.processes {
		for volume in &process.volumes {
			objects.push(Object::PersistentVolumeClaim(core::PersistentVolumeClaim {
				metadata: object_meta(Some(namespace), &claim_name(process, volume), labels),
				spec: Some(core::PersistentVolumeClaimSpec {
					access_modes: Some(vec!["ReadWriteOnce".to_owned()]),
					resources: Some(core::VolumeResourceRequirements {
						requests: Some(BTreeMap::from([(
							"storage".to_owned(),
							storage_gib(volume.size_gib),
						)])),
						limits: None,
					}),
					..Default::default()
				}),
				status: None,
			}));
		}
	}

	objects
}

/// The names a Service answers to within its cluster.
fn service_names(service: &str, namespace: &str) -> Vec<String> {
	vec![
		service.to_owned(),
		format!("{service}.{namespace}"),
		format!("{service}.{namespace}.svc"),
		format!("{service}.{namespace}.svc.cluster.local"),
	]
}

fn dedicated_database_objects(
	spec: &ReleaseSpec,
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Vec<Object> {
	let Some(db) = &spec.database else {
		return Vec::new();
	};
	vec![
		dedicated_cnpg_cluster(db, cluster, namespace, labels),
		dedicated_cnpg_pooler(db, cluster, namespace, labels),
	]
}

fn cluster_tolerations(cluster: &ClusterProfile) -> Option<Vec<core::Toleration>> {
	(!cluster.tenant_tolerations.is_empty()).then(|| {
		cluster
			.tenant_tolerations
			.iter()
			.map(|toleration| core::Toleration {
				key: Some(toleration.key.clone()),
				operator: Some(toleration.operator.clone()),
				value: toleration.value.clone(),
				effect: Some(toleration.effect.clone()),
				toleration_seconds: None,
			})
			.collect()
	})
}

fn dedicated_cnpg_cluster(
	db: &DedicatedDatabase,
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Object {
	let node_selector =
		(!cluster.tenant_node_selector.is_empty()).then(|| cluster.tenant_node_selector.clone());
	let tolerations = cluster_tolerations(cluster);
	let pod_anti_affinity_type = (db.instances > 1).then_some("preferred");
	let affinity =
		(pod_anti_affinity_type.is_some() || node_selector.is_some() || tolerations.is_some())
			.then_some(CnpgAffinity {
				pod_anti_affinity_type,
				node_selector,
				tolerations,
			});
	let backup = db
		.backup_bucket
		.as_ref()
		.map(|destination_path| CnpgBackup {
			barman_object_store: CnpgBarmanObjectStore {
				destination_path: destination_path.clone(),
				wal: CnpgWalConfig {
					compression: "gzip",
				},
			},
		});
	let resources = core::ResourceRequirements {
		limits: Some(BTreeMap::from([
			("cpu".to_owned(), cpu_millis(db.cpu_millis)),
			("memory".to_owned(), memory_mib(db.memory_mib)),
		])),
		requests: Some(BTreeMap::from([
			("cpu".to_owned(), cpu_millis(db.cpu_millis)),
			("memory".to_owned(), memory_mib(db.memory_mib)),
		])),
		claims: None,
	};
	Object::CnpgCluster(CnpgCluster {
		api_version: "postgresql.cnpg.io/v1",
		kind: "Cluster",
		metadata: object_meta(Some(namespace), "db", labels),
		spec: CnpgClusterSpec {
			instances: db.instances,
			enable_superuser_access: false,
			certificates: CnpgCertificates {
				// The pooler answers with the server's certificate, which
				// CloudNativePG makes for the server's own Services alone.
				server_alt_dns_names: service_names("db-pooler", namespace),
			},
			bootstrap: CnpgBootstrap {
				initdb: CnpgInitDb {
					database: db.name.clone(),
					owner: db.name.clone(),
					secret: core::LocalObjectReference {
						name: DB_CREDENTIALS_SECRET.to_owned(),
					},
				},
			},
			postgresql: CnpgPostgresqlConfig {
				parameters: BTreeMap::from([(
					"max_connections".to_owned(),
					db.max_connections.to_string(),
				)]),
				pg_hba: vec![
					"hostnossl all all 0.0.0.0/0 reject",
					"hostnossl all all ::/0 reject",
					"hostssl all all 0.0.0.0/0 scram-sha-256",
					"hostssl all all ::/0 scram-sha-256",
				],
			},
			resources,
			storage: CnpgStorage {
				size: format!("{}Gi", db.storage_gib),
				storage_class: db.storage_class.clone(),
			},
			affinity,
			backup,
		},
	})
}

fn dedicated_cnpg_pooler(
	db: &DedicatedDatabase,
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Object {
	let max_client_conn = db.max_connections.saturating_mul(4).max(200);
	let max_db_connections = (db.max_connections.saturating_mul(3) / 4).max(15);
	let default_pool_size = (max_db_connections / 2).max(10);
	let node_selector =
		(!cluster.tenant_node_selector.is_empty()).then(|| cluster.tenant_node_selector.clone());
	let tolerations = cluster_tolerations(cluster);
	let resources = core::ResourceRequirements {
		limits: Some(BTreeMap::from([
			(
				"cpu".to_owned(),
				cpu_millis(DEDICATED_POOLER_CPU_LIMIT_MILLIS),
			),
			("memory".to_owned(), memory_mib(DEDICATED_POOLER_MEMORY_MIB)),
		])),
		requests: Some(BTreeMap::from([
			(
				"cpu".to_owned(),
				cpu_millis(DEDICATED_POOLER_CPU_REQUEST_MILLIS),
			),
			("memory".to_owned(), memory_mib(DEDICATED_POOLER_MEMORY_MIB)),
		])),
		claims: None,
	};
	Object::CnpgPooler(CnpgPooler {
		api_version: "postgresql.cnpg.io/v1",
		kind: "Pooler",
		metadata: object_meta(Some(namespace), "db-pooler", labels),
		spec: CnpgPoolerSpec {
			cluster: core::LocalObjectReference {
				name: "db".to_owned(),
			},
			instances: db.pooler_instances(),
			pooler_type: "rw",
			pgbouncer: CnpgPgBouncer {
				pool_mode: "transaction",
				parameters: BTreeMap::from([
					(
						"default_pool_size".to_owned(),
						default_pool_size.to_string(),
					),
					(
						"ignore_startup_parameters".to_owned(),
						"extra_float_digits,search_path".to_owned(),
					),
					("max_client_conn".to_owned(), max_client_conn.to_string()),
					(
						"max_db_connections".to_owned(),
						max_db_connections.to_string(),
					),
				]),
			},
			template: CnpgPoolerTemplate {
				spec: CnpgPoolerPodSpec {
					containers: vec![CnpgPoolerContainer {
						name: "pgbouncer",
						resources,
					}],
					node_selector,
					tolerations,
				},
			},
		},
	})
}

fn deployment_objects(
	spec: &ReleaseSpec,
	cluster: &ClusterProfile,
	secrets: &SecretValues,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Result<Vec<Object>, ManifestError> {
	let mut objects = spec
		.processes
		.iter()
		.map(|process| deployment(spec, cluster, process, namespace, labels))
		.collect::<Result<Vec<_>, _>>()?;
	trust_postgres_ca(spec, secrets, &mut objects);
	Ok(objects)
}

fn deployment(
	spec: &ReleaseSpec,
	cluster: &ClusterProfile,
	process: &Process,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Result<Object, ManifestError> {
	let pinned = matches!(scaling_for(process, cluster)?, Scaling::Fixed);
	let mut pod_labels = labels.clone();
	pod_labels.insert(NAME_LABEL.to_owned(), process.name.clone());
	let deployment = apps::Deployment {
		metadata: object_meta(Some(namespace), &process.name, labels),
		spec: Some(apps::DeploymentSpec {
			// An autoscaler owns the count when one is running; otherwise
			// the release's minimum pins it.
			replicas: pinned.then_some(process.scale.min as i32),
			selector: meta::LabelSelector {
				match_labels: Some(BTreeMap::from([(
					NAME_LABEL.to_owned(),
					process.name.clone(),
				)])),
				match_expressions: None,
			},
			strategy: Some(deployment_strategy(process)),
			template: core::PodTemplateSpec {
				metadata: Some(meta::ObjectMeta {
					labels: Some(pod_labels),
					..Default::default()
				}),
				spec: Some(pod_spec(&spec.policy, cluster, process)),
			},
			..Default::default()
		}),
		status: None,
	};
	Ok(Object::Deployment(deployment))
}

/// Rolling updates replace pods one at a time and never stop the last
/// serving pod before its replacement is ready. A process with volumes
/// cannot roll — two replicas would mount two copies of one claim — so it
/// is replaced instead.
fn deployment_strategy(process: &Process) -> apps::DeploymentStrategy {
	if process.volumes.is_empty() {
		apps::DeploymentStrategy {
			type_: Some("RollingUpdate".to_owned()),
			rolling_update: Some(apps::RollingUpdateDeployment {
				max_unavailable: Some(IntOrString::Int(0)),
				max_surge: Some(IntOrString::Int(1)),
			}),
		}
	} else {
		apps::DeploymentStrategy {
			type_: Some("Recreate".to_owned()),
			rolling_update: None,
		}
	}
}

fn pod_spec(policy: &Policy, cluster: &ClusterProfile, process: &Process) -> core::PodSpec {
	let tolerations = (!cluster.tenant_tolerations.is_empty()).then(|| {
		cluster
			.tenant_tolerations
			.iter()
			.map(|toleration| core::Toleration {
				key: Some(toleration.key.clone()),
				operator: Some(toleration.operator.clone()),
				value: toleration.value.clone(),
				effect: Some(toleration.effect.clone()),
				toleration_seconds: None,
			})
			.collect()
	});
	core::PodSpec {
		containers: vec![container(process, cluster, policy.confidential.is_some())],
		service_account_name: Some(SERVICE_ACCOUNT.to_owned()),
		automount_service_account_token: Some(false),
		runtime_class_name: policy.runtime_class.clone(),
		image_pull_secrets: cluster
			.image_pull_secret
			.as_ref()
			.map(|name| vec![core::LocalObjectReference { name: name.clone() }]),
		node_selector: (!cluster.tenant_node_selector.is_empty())
			.then(|| cluster.tenant_node_selector.clone()),
		tolerations,
		security_context: Some(pod_security(process)),
		termination_grace_period_seconds: Some(30),
		volumes: Some(pod_volumes(process, cluster)),
		..Default::default()
	}
}

/// The pod runs as a non-root user under the runtime's default seccomp
/// filter. No user is pinned by number: that is the image's job, and
/// `runAsNonRoot` refuses an image that only offers root.
fn pod_security(process: &Process) -> core::PodSecurityContext {
	core::PodSecurityContext {
		run_as_non_root: Some(true),
		// A new claim can be root-owned. Kubernetes adds this group to
		// the image user and grants it access on supported volume drivers.
		fs_group: (!process.volumes.is_empty()).then_some(1000),
		seccomp_profile: Some(core::SeccompProfile {
			type_: "RuntimeDefault".to_owned(),
			localhost_profile: None,
		}),
		..Default::default()
	}
}

/// How long a process may take to answer its liveness path after it starts,
/// in seconds, before its container is restarted.
const STARTUP_SECONDS: i32 = 300;

fn container(process: &Process, cluster: &ClusterProfile, confidential: bool) -> core::Container {
	let startup = if confidential {
		tcp_probe(process.port, 1)
	} else {
		http_probe(&process.probes.live, process.port, 1)
	};
	let readiness = if confidential {
		tcp_probe(process.port, 5)
	} else {
		http_probe(&process.probes.ready, process.port, 5)
	};

	let liveness = if confidential {
		tcp_probe(process.port, 10)
	} else {
		http_probe(&process.probes.live, process.port, 10)
	};

	core::Container {
		name: process.name.clone(),
		image: Some(process.image.reference()),
		// An empty command or argument list keeps the image's own.
		command: (!process.command.is_empty()).then(|| process.command.clone()),
		args: (!process.args.is_empty()).then(|| process.args.clone()),
		ports: Some(vec![core::ContainerPort {
			container_port: i32::from(process.port),
			protocol: Some("TCP".to_owned()),
			..Default::default()
		}]),
		env: (!process.env.is_empty()).then(|| container_env(process)),
		env_from: container_env_from(process),
		// A server migrates its database, or restores its volume, before it
		// opens its listener. The startup probe holds the other two back
		// until it answers, so a long migration isn't killed by the liveness
		// probe halfway through, and asks every second, so a pod woken from
		// zero takes traffic as soon as it can. Five minutes fits the
		// worker's ten-minute rollout budget.
		startup_probe: Some(core::Probe {
			failure_threshold: Some(STARTUP_SECONDS),
			..startup
		}),
		readiness_probe: Some(readiness),
		liveness_probe: Some(liveness),
		resources: Some(container_resources(process, cluster)),
		security_context: Some(container_security()),
		volume_mounts: Some(container_mounts(process)),
		..Default::default()
	}
}

/// A container that cannot escalate, writes nothing to its own root, and
/// keeps no Linux capability at all.
fn container_security() -> core::SecurityContext {
	core::SecurityContext {
		allow_privilege_escalation: Some(false),
		read_only_root_filesystem: Some(true),
		capabilities: Some(core::Capabilities {
			drop: Some(vec!["ALL".to_owned()]),
			add: None,
		}),
		..Default::default()
	}
}

/// A `GET path` every `period` seconds, from the moment the container runs:
/// the startup probe decides when the others begin, so none needs a delay.
fn http_probe(path: &str, port: u16, period: i32) -> core::Probe {
	core::Probe {
		http_get: Some(core::HTTPGetAction {
			path: Some(path.to_owned()),
			port: IntOrString::Int(i32::from(port)),
			scheme: Some("HTTP".to_owned()),
			host: None,
			http_headers: None,
		}),
		period_seconds: Some(period),
		..Default::default()
	}
}

/// A TCP connect probe for confidential pods terminating RA-TLS inside the
/// enclave, avoiding plaintext HTTP probes from kubelet.
fn tcp_probe(port: u16, period: i32) -> core::Probe {
	core::Probe {
		tcp_socket: Some(core::TCPSocketAction {
			port: IntOrString::Int(i32::from(port)),
			host: None,
		}),
		period_seconds: Some(period),
		..Default::default()
	}
}

fn container_env(process: &Process) -> Vec<core::EnvVar> {
	process
		.env
		.iter()
		.map(|(name, value)| core::EnvVar {
			name: name.clone(),
			value: Some(value.clone()),
			value_from: None,
		})
		.collect()
}

/// The process's secret variables come in whole from its Secret. A missing
/// Secret stops the pod at start, which is the honest answer to a half-set
/// release.
fn container_env_from(process: &Process) -> Option<Vec<core::EnvFromSource>> {
	(!process.secret_env.is_empty()).then(|| {
		vec![core::EnvFromSource {
			prefix: None,
			config_map_ref: None,
			secret_ref: Some(core::SecretEnvSource {
				name: secret_name(process),
				optional: None,
			}),
		}]
	})
}

/// Memory's request equals its limit, so a burst never steals memory a
/// neighbour counted on.
fn container_resources(process: &Process, cluster: &ClusterProfile) -> core::ResourceRequirements {
	let ephemeral_request_mib = 64_u32.min(cluster.tmp_size_limit_mib);
	let ephemeral_limit_mib = cluster.tmp_size_limit_mib.saturating_mul(2);
	core::ResourceRequirements {
		limits: Some(BTreeMap::from([
			(
				"cpu".to_owned(),
				cpu_millis(process.resources.cpu_limit_millis),
			),
			(
				"ephemeral-storage".to_owned(),
				memory_mib(ephemeral_limit_mib),
			),
			(
				"memory".to_owned(),
				memory_mib(process.resources.memory_mib),
			),
		])),
		requests: Some(BTreeMap::from([
			(
				"cpu".to_owned(),
				cpu_millis(process.resources.cpu_request_millis),
			),
			(
				"ephemeral-storage".to_owned(),
				memory_mib(ephemeral_request_mib),
			),
			(
				"memory".to_owned(),
				memory_mib(process.resources.memory_mib),
			),
		])),
		claims: None,
	}
}

/// The read-only root gets a writable `/tmp` — unless the process mounts
/// one of its own volumes there, which then serves the same purpose.
fn container_mounts(process: &Process) -> Vec<core::VolumeMount> {
	let mut mounts = Vec::new();

	if !mounts_tmp(process) {
		mounts.push(core::VolumeMount {
			name: TMP_VOLUME.to_owned(),
			mount_path: "/tmp".to_owned(),
			..Default::default()
		});
	}

	mounts.extend(process.volumes.iter().map(|volume| core::VolumeMount {
		name: volume.name.clone(),
		mount_path: volume.mount_path.clone(),
		..Default::default()
	}));
	mounts
}

fn pod_volumes(process: &Process, cluster: &ClusterProfile) -> Vec<core::Volume> {
	let mut volumes = Vec::new();

	if !mounts_tmp(process) {
		volumes.push(core::Volume {
			name: TMP_VOLUME.to_owned(),
			empty_dir: Some(core::EmptyDirVolumeSource {
				medium: None,
				size_limit: Some(memory_mib(cluster.tmp_size_limit_mib)),
			}),
			..Default::default()
		});
	}

	volumes.extend(process.volumes.iter().map(|volume| core::Volume {
		name: volume.name.clone(),
		persistent_volume_claim: Some(core::PersistentVolumeClaimVolumeSource {
			claim_name: claim_name(process, volume),
			read_only: None,
		}),
		..Default::default()
	}));
	volumes
}

fn mounts_tmp(process: &Process) -> bool {
	process
		.volumes
		.iter()
		.any(|volume| volume.mount_path == "/tmp")
}

fn service_objects(
	spec: &ReleaseSpec,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Vec<Object> {
	let (port_name, service_port) = if spec.policy.confidential.is_some() {
		("https", 443)
	} else {
		("http", 80)
	};

	spec.processes
		.iter()
		.map(|process| {
			Object::Service(core::Service {
				metadata: object_meta(Some(namespace), &process.name, labels),
				spec: Some(core::ServiceSpec {
					type_: Some("ClusterIP".to_owned()),
					selector: Some(BTreeMap::from([(
						NAME_LABEL.to_owned(),
						process.name.clone(),
					)])),
					ports: Some(vec![core::ServicePort {
						name: Some(port_name.to_owned()),
						port: service_port,
						target_port: Some(IntOrString::Int(i32::from(process.port))),
						protocol: Some("TCP".to_owned()),
						..Default::default()
					}]),
					..Default::default()
				}),
				status: None,
			})
		})
		.collect()
}

/// Who owns each process's replicas, and what stands beside the Deployment
/// because of it: KEDA's scaled object for a sleeper, the autoscaler for an
/// elastic process, and nothing for one pinned at its minimum.
fn scaling_objects(
	spec: &ReleaseSpec,
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Result<Vec<Object>, ManifestError> {
	let mut objects = Vec::new();

	for process in &spec.processes {
		match scaling_for(process, cluster)? {
			Scaling::Sleeping => {
				if let Some(addon) = &cluster.keda_http {
					objects.extend(keda_objects(spec, process, addon, namespace, labels));
				}
			}
			Scaling::Autoscaling => objects.push(hpa_object(process, namespace, labels)),
			Scaling::Fixed => {}
		}
	}

	Ok(objects)
}

fn scaling_for(process: &Process, cluster: &ClusterProfile) -> Result<Scaling, ManifestError> {
	if process.scale.sleep {
		if cluster.keda_http.is_some() {
			Ok(Scaling::Sleeping)
		} else {
			Err(ManifestError::SleepWithoutScaler {
				process: process.name.clone(),
			})
		}
	} else if process.scale.max > process.scale.min {
		Ok(Scaling::Autoscaling)
	} else {
		Ok(Scaling::Fixed)
	}
}

fn hpa_object(process: &Process, namespace: &str, labels: &BTreeMap<String, String>) -> Object {
	Object::HorizontalPodAutoscaler(autoscaling::HorizontalPodAutoscaler {
		metadata: object_meta(Some(namespace), &process.name, labels),
		spec: autoscaling::HorizontalPodAutoscalerSpec {
			scale_target_ref: autoscaling::CrossVersionObjectReference {
				api_version: Some("apps/v1".to_owned()),
				kind: "Deployment".to_owned(),
				name: process.name.clone(),
			},
			min_replicas: Some(process.scale.min as i32),
			max_replicas: process.scale.max as i32,
			metrics: Some(vec![autoscaling::MetricSpec {
				type_: "Resource".to_owned(),
				resource: Some(autoscaling::ResourceMetricSource {
					name: "cpu".to_owned(),
					target: autoscaling::MetricTarget {
						type_: "Utilization".to_owned(),
						average_utilization: Some(70),
						average_value: None,
						value: None,
					},
				}),
				..Default::default()
			}]),
			behavior: None,
		},
		status: None,
	})
}

/// The scaled object wakes the process when one of its routes is asked
/// for: KEDA watches the edge, sees a request for the process's hosts and
/// prefixes, and scales from zero up.
fn keda_objects(
	spec: &ReleaseSpec,
	process: &Process,
	addon: &HttpAddon,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Vec<Object> {
	let routes: Vec<&Route> = spec
		.routes
		.iter()
		.filter(|route| route.process == process.name)
		.collect();
	// Separate rules preserve host/path pairs rather than their Cartesian
	// product.
	let rules = routes
		.iter()
		.map(|route| HttpRule {
			hosts: vec![route.hostname.clone()],
			paths: vec![HttpPath {
				value: route.path_prefix.clone(),
			}],
		})
		.collect();
	// ScaledObject and external-push metadata, at this exact add-on version:
	// https://github.com/kedacore/http-add-on/blob/v0.16.0/test/helpers/scaledobject.go
	let trigger = HttpTrigger {
		kind: "external-push",
		metadata: BTreeMap::from([
			("interceptorRoute".to_owned(), process.name.clone()),
			(
				"scalerAddress".to_owned(),
				format!(
					"{}.{}.svc.cluster.local:{}",
					addon.scaler_service, addon.namespace, addon.scaler_port
				),
			),
		]),
	};
	vec![
		Object::InterceptorRoute(InterceptorRoute {
			api_version: "http.keda.sh/v1beta1",
			kind: "InterceptorRoute",
			metadata: object_meta(Some(namespace), &process.name, labels),
			spec: InterceptorRouteSpec {
				target: HttpTarget {
					service: process.name.clone(),
					port: 80,
				},
				rules,
				scaling_metric: HttpMetric {
					concurrency: Concurrency { target_value: 100 },
				},
			},
		}),
		Object::ScaledObject(ScaledObject {
			api_version: "keda.sh/v1alpha1",
			kind: "ScaledObject",
			metadata: object_meta(Some(namespace), &process.name, labels),
			spec: ScaledObjectSpec {
				scale_target_ref: HttpScaleTargetRef {
					name: process.name.clone(),
					api_version: "apps/v1",
					kind: "Deployment",
				},
				replicas_min: 0,
				replicas_max: process.scale.max,
				triggers: vec![trigger],
			},
		}),
	]
}

/// A disruption budget for every process that always runs at least two:
/// one replica may go down for node work while the rest keep serving.
fn budget_objects(
	spec: &ReleaseSpec,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Vec<Object> {
	spec.processes
		.iter()
		.filter(|process| process.scale.min >= 2)
		.map(|process| {
			Object::PodDisruptionBudget(policy::PodDisruptionBudget {
				metadata: object_meta(Some(namespace), &process.name, labels),
				spec: Some(policy::PodDisruptionBudgetSpec {
					min_available: Some(IntOrString::Int(1)),
					selector: Some(meta::LabelSelector {
						match_labels: Some(BTreeMap::from([(
							NAME_LABEL.to_owned(),
							process.name.clone(),
						)])),
						match_expressions: None,
					}),
					max_unavailable: None,
					unhealthy_pod_eviction_policy: None,
				}),
				status: None,
			})
		})
		.collect()
}

/// One Traefik `IngressRouteTCP` per hostname with `tls.passthrough: true` so
/// TLS terminates directly inside the confidential enclave rather than at the
/// cluster edge gateway.
fn confidential_passthrough_routes(
	spec: &ReleaseSpec,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Result<Vec<Object>, ManifestError> {
	let mut by_host: BTreeMap<&str, Vec<&Route>> = BTreeMap::new();

	for route in &spec.routes {
		by_host
			.entry(route.hostname.as_str())
			.or_default()
			.push(route);
	}

	let mut objects = Vec::with_capacity(by_host.len());

	for (hostname, routes) in by_host {
		if let Some(strip) = routes.iter().find(|route| route.strip_cookies) {
			return Err(ManifestError::StripCookies {
				hostname: hostname.to_owned(),
				prefix: strip.path_prefix.clone(),
				process: strip.process.clone(),
			});
		}

		let target_process = routes[0].process.as_str();

		if routes.iter().any(|route| route.process != target_process) {
			return Err(ManifestError::Profile(format!(
				"confidential TLS pass-through hostname {hostname:?} cannot split paths across \
				 multiple processes; assign one hostname per enclave process"
			)));
		}

		let service_port = spec
			.platform
			.iter()
			.find(|service| service.name == target_process)
			.map_or(443_u16, |service| service.port);

		objects.push(Object::Traefik(TraefikResource {
			api_version: "traefik.io/v1alpha1",
			kind: "IngressRouteTCP",
			metadata: object_meta(Some(namespace), hostname, labels),
			spec: serde_json::json!({
				"entryPoints": ["websecure"],
				"routes": [{
					"match": format!("HostSNI(`{hostname}`)"),
					"services": [{
						"name": target_process,
						"port": service_port,
					}],
				}],
				"tls": {
					"passthrough": true,
				},
			}),
		}));
	}

	Ok(objects)
}

/// One Ingress per hostname, its paths longest prefix first, so `/api`
/// answers before `/` and a service's prefix never falls through to the
/// app.
fn ingress_objects(
	spec: &ReleaseSpec,
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Result<Vec<Object>, ManifestError> {
	let mut by_host: BTreeMap<&str, Vec<&Route>> = BTreeMap::new();

	for route in &spec.routes {
		by_host
			.entry(route.hostname.as_str())
			.or_default()
			.push(route);
	}

	by_host
		.into_iter()
		.map(|(hostname, routes)| {
			ingress(hostname, routes, spec, cluster, namespace, labels).map(Object::Ingress)
		})
		.collect()
}

fn ingress(
	hostname: &str,
	mut routes: Vec<&Route>,
	spec: &ReleaseSpec,
	cluster: &ClusterProfile,
	namespace: &str,
	labels: &BTreeMap<String, String>,
) -> Result<networking::Ingress, ManifestError> {
	let (tls, annotations) = host_tls(hostname, &routes, cluster)?;

	for route in &routes {
		if route.strip_cookies {
			return Err(ManifestError::StripCookies {
				hostname: hostname.to_owned(),
				prefix: route.path_prefix.clone(),
				process: route.process.clone(),
			});
		}
	}

	routes.sort_by_key(|route| Reverse(route.path_prefix.len()));
	let paths = routes
		.iter()
		.map(|route| {
			if let Some(service) = spec
				.platform
				.iter()
				.find(|service| service.name == route.process)
			{
				return networking::HTTPIngressPath {
					path: Some(route.path_prefix.clone()),
					path_type: "Prefix".to_owned(),
					backend: networking::IngressBackend {
						service: Some(networking::IngressServiceBackend {
							name: service.name.clone(),
							port: Some(networking::ServiceBackendPort {
								number: Some(i32::from(service.port)),
								name: None,
							}),
						}),
						resource: None,
					},
				};
			}

			networking::HTTPIngressPath {
				path: Some(route.path_prefix.clone()),
				path_type: "Prefix".to_owned(),
				backend: networking::IngressBackend {
					service: Some(networking::IngressServiceBackend {
						name: if spec
							.processes
							.iter()
							.any(|process| process.name == route.process && process.scale.sleep)
						{
							"http-interceptor".to_owned()
						} else {
							route.process.clone()
						},
						port: Some(networking::ServiceBackendPort {
							number: Some(
								if spec.processes.iter().any(|process| {
									process.name == route.process && process.scale.sleep
								}) {
									i32::from(
										cluster
											.keda_http
											.as_ref()
											.map_or(80, |addon| addon.interceptor_port),
									)
								} else {
									80
								},
							),
							name: None,
						}),
					}),
					resource: None,
				},
			}
		})
		.collect();
	Ok(networking::Ingress {
		metadata: meta::ObjectMeta {
			// A host name is already a valid object name: dots and all.
			name: Some(hostname.to_owned()),
			namespace: Some(namespace.to_owned()),
			labels: Some(labels.clone()),
			annotations,
			..Default::default()
		},
		spec: Some(networking::IngressSpec {
			ingress_class_name: Some(cluster.ingress_class.clone()),
			tls: tls.map(|entry| vec![entry]),
			rules: Some(vec![networking::IngressRule {
				host: Some(hostname.to_owned()),
				http: Some(networking::HTTPIngressRuleValue { paths }),
			}]),
			default_backend: None,
		}),
		status: None,
	})
}

/// The certificate one host is served with and the annotation that asks an
/// issuer for it.
type HostTls = (
	Option<networking::IngressTLS>,
	Option<BTreeMap<String, String>>,
);

/// The certificate one host is served with: the cluster's wildcard, or one
/// cert-manager issues, with the annotation that asks it to.
fn host_tls(
	hostname: &str,
	routes: &[&Route],
	cluster: &ClusterProfile,
) -> Result<HostTls, ManifestError> {
	let tls = routes[0].tls;

	if routes.iter().any(|route| route.tls != tls) {
		return Err(ManifestError::MixedTls {
			hostname: hostname.to_owned(),
		});
	}

	match tls {
		Tls::Wildcard => {
			let _secret = cluster.wildcard_tls_secret.as_ref().ok_or_else(|| {
				ManifestError::NoWildcardSecret {
					hostname: hostname.to_owned(),
				}
			})?;
			Ok((
				Some(networking::IngressTLS {
					hosts: Some(vec![hostname.to_owned()]),
					secret_name: None,
				}),
				None,
			))
		}
		Tls::Issued => {
			if cluster.edge_terminated_custom_domains {
				let _secret = cluster.wildcard_tls_secret.as_ref().ok_or_else(|| {
					ManifestError::NoWildcardSecret {
						hostname: hostname.to_owned(),
					}
				})?;
				return Ok((
					Some(networking::IngressTLS {
						hosts: Some(vec![hostname.to_owned()]),
						secret_name: None,
					}),
					None,
				));
			}

			let issuer =
				cluster
					.cluster_issuer
					.as_ref()
					.ok_or_else(|| ManifestError::NoIssuer {
						hostname: hostname.to_owned(),
					})?;
			Ok((
				Some(networking::IngressTLS {
					hosts: Some(vec![hostname.to_owned()]),
					secret_name: Some(format!("{hostname}-tls")),
				}),
				Some(BTreeMap::from([(
					"cert-manager.io/cluster-issuer".to_owned(),
					issuer.clone(),
				)])),
			))
		}
	}
}

/// The Secret that holds the bootstrap credentials for a tenant's dedicated
/// `CloudNativePG` database.
pub(crate) const DB_CREDENTIALS_SECRET: &str = "db-credentials";

/// The Secret that holds the login a release's images are pulled with. No
/// process's own Secret has this name: those end in `-secrets`.
pub(crate) const IMAGE_PULL_SECRET: &str = "image-pull";

/// The Secret an environment's processes read their shared Postgres server's
/// authority from.
pub(crate) const POSTGRES_CA_SECRET: &str = "postgres-ca";

/// The certificates' key in that Secret, and their file's name.
pub(crate) const POSTGRES_CA_KEY: &str = "ca.crt";

/// The volume it is mounted from. An app may name one of its own `postgres-ca`.
const POSTGRES_CA_VOLUME: &str = "leptoskit-postgres-ca";

/// Where a process finds that file, and the variable that says so.
const POSTGRES_CA_DIRECTORY: &str = "/etc/leptoskit/postgres-ca";
const POSTGRES_CA_OTHER_DIRECTORY: &str = "/leptoskit-postgres-ca";
pub(crate) const POSTGRES_CA_VARIABLE: &str = "PGSSLROOTCERT";

pub(crate) fn process_secret_name(process_name: &str) -> String {
	format!("{process_name}-secrets")
}

fn secret_name(process: &Process) -> String {
	process_secret_name(&process.name)
}

fn claim_name(process: &Process, volume: &Volume) -> String {
	format!("{}-{}", process.name, volume.name)
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeSet;

	use super::*;

	#[test]
	fn a_secret_value_prints_nothing_but_redacted() {
		let values = SecretValues::new(BTreeMap::from([
			("search-token".to_owned(), "hunter2-the-value".to_owned()),
			(
				"db-url".to_owned(),
				"postgres://test:test@db/test".to_owned(),
			),
		]));

		for printed in [format!("{values:?}"), format!("{values}")] {
			assert_eq!(printed, "[redacted]");
			assert!(!printed.contains("hunter2"), "{printed}");
			assert!(!printed.contains("postgres"), "{printed}");
			assert!(!printed.contains("search-token"), "{printed}");
		}

		let empty = SecretValues::default();
		assert_eq!(format!("{empty:?}"), "[redacted]");
	}

	#[test]
	fn a_lookup_names_the_key_it_needed() {
		let values = SecretValues::new(BTreeMap::from([("a".to_owned(), "one".to_owned())]));
		assert_eq!(values.get("a"), Some("one"));
		assert_eq!(values.get("b"), None);
	}

	#[test]
	fn worker_rbac_grants_write_only_secrets_without_read_verbs() {
		let (role, _) = worker_rbac("kube-system", "leptoskit-cloud-worker");
		let rules = role.rules.expect("ClusterRole rules");

		let secret_verbs: BTreeSet<&str> = rules
			.iter()
			.filter(|rule| {
				let api_groups = rule.api_groups.as_deref().unwrap_or_default();
				let resources = rule.resources.as_deref().unwrap_or_default();
				let matches_core = api_groups
					.iter()
					.any(|group| group.is_empty() || group == "*");
				let matches_secrets = resources
					.iter()
					.any(|resource| resource == "secrets" || resource == "*");
				matches_core && matches_secrets
			})
			.flat_map(|rule| rule.verbs.iter().map(String::as_str))
			.collect();

		for required in ["create", "patch", "delete"] {
			assert!(
				secret_verbs.contains(required),
				"worker_rbac must allow `{required}` on secrets: {secret_verbs:?}"
			);
		}

		for forbidden in ["get", "list", "watch", "*"] {
			assert!(
				!secret_verbs.contains(forbidden),
				"worker_rbac must never allow `{forbidden}` on secrets: {secret_verbs:?}"
			);
		}
	}

	#[test]
	fn platform_defaults_blocked_egress_cidrs_match_is_public_cidr() {
		let profile = ClusterProfile::platform_defaults();
		profile.validate().expect("platform defaults validate");

		let blocked: BTreeSet<&str> = profile
			.blocked_egress_cidrs
			.iter()
			.map(String::as_str)
			.collect();

		for required in [
			"0.0.0.0/8",
			"10.0.0.0/8",
			"100.64.0.0/10",
			"127.0.0.0/8",
			"169.254.0.0/16",
			"172.16.0.0/12",
			"192.168.0.0/16",
			"224.0.0.0/4",
			"240.0.0.0/4",
		] {
			assert!(
				blocked.contains(required),
				"platform_defaults().blocked_egress_cidrs missing {required}: {blocked:?}"
			);
			assert!(
				!crate::spec::is_public_cidr(required),
				"spec::is_public_cidr must also block {required}"
			);
		}

		let expected_from_spec: BTreeSet<String> = crate::spec::BLOCKED_V4_CIDRS
			.iter()
			.map(|&(ip, prefix)| format!("{ip}/{prefix}"))
			.collect();
		let actual: BTreeSet<String> = profile.blocked_egress_cidrs.iter().cloned().collect();
		assert_eq!(actual, expected_from_spec);

		for cidr in &profile.blocked_egress_cidrs {
			assert!(
				!crate::spec::is_public_cidr(cidr),
				"{cidr} is in blocked_egress_cidrs so is_public_cidr must reject it"
			);
		}

		for public in ["1.1.1.1/32", "8.8.8.8/32", "93.184.216.34/32"] {
			assert!(crate::spec::is_public_cidr(public));
			assert!(!blocked.contains(public));
		}
	}
}
