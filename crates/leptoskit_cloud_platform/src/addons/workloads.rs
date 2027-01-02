//! In-cluster control-plane (`50-control-plane`) and worker (`60-workers`)
//! Kubernetes manifests.

use serde_json::Value;
use serde_json::json;

use super::Documents;
use super::credential_keys;
use super::object;
use super::placement;
use super::runtime_profile;
use super::server_host_cidrs;
use crate::PlatformError;
use crate::config::BuildSandboxProfile;
use crate::config::Cluster;
use crate::config::ControlPlaneConfig;
use crate::config::EdgeMode;
use crate::config::PlatformConfig;
use crate::config::Pool;
use crate::config::Registry;
use crate::config::Role;
use crate::config::WorkersConfig;

/// Namespace running the `LeptosKit` Cloud control plane and its dedicated
/// Postgres database.
pub const CONTROL_NAMESPACE: &str = "leptoskit-cloud-control";

/// Namespace running a cluster's notifications hub, when
/// `workers.notifications_image` is set.
pub const NOTIFICATIONS_NAMESPACE: &str = "leptoskit-notifications";

/// The rule in [`CONTROL_NAMESPACE`] that let every platform namespace in, on
/// every port, until [`control_plane_network_policies`] took its place.
/// Applying those leaves it on a cluster that has it.
pub(crate) const REPLACED_POLICY: &str = "platform-ingress";

/// What the cluster worker may reach.
pub(crate) const WORKER_EGRESS_POLICY: &str = "cluster-worker-egress";

/// Namespace running a cluster's analytics collector hub, when deployed.
pub const ANALYTICS_NAMESPACE: &str = "leptoskit-analytics";

/// The name the hub's Service answers on, as the cluster's `notifications`
/// facts and its worker's `--notifications-host` must give it.
pub const NOTIFICATIONS_HOST: &str = "hub.leptoskit-notifications.svc.cluster.local";

/// The port the hub serves on, and its Service's port: the edge's bridge,
/// the apps' calls and the hub's own `NetworkPolicy` all use this one.
pub const NOTIFICATIONS_PORT: u16 = 8080;

/// The `ConfigMap` that carries the control plane's price catalogue.
pub(crate) const PRICE_CATALOGUE_CONFIG_MAP: &str = "control-price-catalogue";
/// Where that `ConfigMap` is mounted into the `control` container, and the
/// catalogue file in it that `LEPTOSKIT_CLOUD_PRICE_CATALOGUE` names.
const PRICE_CATALOGUE_MOUNT: &str = "/etc/leptoskit";
const PRICE_CATALOGUE_PATH: &str = "/etc/leptoskit/catalogue.json";

/// Where the control plane finds the certificate that signs its database's.
/// Not under the catalogue's mount, which nothing can be mounted in.
const POSTGRES_CA_MOUNT: &str = "/etc/leptoskit-postgres";

/// Where a workload keeps its state, in the volume mounted on `mount`. A
/// volume's own directory belongs to root, and a worker keeps its key only in
/// one that is its own: it makes this one.
fn state_in(mount: &str) -> String {
	format!("{mount}/state")
}

/// The origin of the relay that gives shared reviews their addresses. Every
/// environment's name has a hyphen, so none can be at it.
fn relay_origin(config: &PlatformConfig) -> String {
	format!("https://relay.{}", config.apps_domain)
}

/// The relay: one replica, since a computer that shares a review is connected
/// to one, and the requests for that review have to reach the same. It runs
/// the control plane's image with no secret and no access to the database,
/// and may only reach the control plane's published keys.
fn relay_documents(
	config: &PlatformConfig,
	cp: &ControlPlaneConfig,
	platform: &Value,
	pod_security: &Value,
	security_context: &Value,
) -> Documents {
	const NAME: &str = "relay";
	let app = json!({"app": "leptoskit-cloud-relay"});
	let mut pod = platform.clone();
	pull_with(config, &mut pod);
	pod["automountServiceAccountToken"] = json!(false);
	pod["securityContext"] = pod_security.clone();
	pod["containers"] = json!([{
		"name": NAME,
		"image": cp.image,
		"args": ["relay"],
		"ports": [{"name": "http", "containerPort": 8080}],
		"env": [
			{"name": "LEPTOSKIT_CLOUD_ORIGIN", "value": config.control_origin},
			{"name": "LEPTOSKIT_CLOUD_APPS_DOMAIN", "value": config.apps_domain},
			{"name": "LEPTOSKIT_CLOUD_RELAY", "value": relay_origin(config)},
			{"name": "LEPTOSKIT_CLOUD_RELAY_KEYS", "value": format!("http://control.{CONTROL_NAMESPACE}.svc.cluster.local/oauth/jwks")},
			{"name": "LEPTOSKIT_CLOUD_BIND", "value": "0.0.0.0:8080"}
		],
		"readinessProbe": {"httpGet": {"path": "/healthz", "port": 8080}, "periodSeconds": 5},
		"livenessProbe": {"httpGet": {"path": "/healthz", "port": 8080}, "initialDelaySeconds": 15, "periodSeconds": 20},
		"resources": {
			"requests": {"cpu": "25m", "memory": "32Mi"},
			"limits": {"cpu": "1", "memory": "512Mi"}
		},
		"securityContext": security_context
	}]);
	let own = |api: &str, kind: &str, rest: Value| {
		(
			"50-control-plane",
			object(api, kind, NAME, Some(CONTROL_NAMESPACE), rest),
		)
	};
	// Exactly the names `leptoskit_relay` gives out, and its own.
	let domain = config.apps_domain.replace('.', "\\.");
	let names = format!("HostRegexp(`^(relay|r-[a-z2-7]{{20}}(-before|-after)?)\\.{domain}$`)");

	let mut route = json!({
		"entryPoints": ["web"],
		"routes": [{
			"kind": "Rule",
			"match": names,
			"priority": 1000,
			"services": [{"name": NAME, "port": 80}]
		}]
	});

	// The tunnel comes in without TLS, which ended at the edge, and a route
	// with `tls` only answers what comes in with it.
	if config.edge.mode != EdgeMode::Tunnel {
		route["entryPoints"] = json!(["websecure"]);
		route["tls"] = json!({});
	}

	vec![
		own(
			"apps/v1",
			"Deployment",
			json!({"spec": {
				"replicas": 1,
				"strategy": {"type": "Recreate"},
				"selector": {"matchLabels": app},
				"template": {"metadata": {"labels": app}, "spec": pod}
			}}),
		),
		own(
			"v1",
			"Service",
			json!({"spec": {
				"selector": app,
				"ports": [{"name": "http", "port": 80, "targetPort": 8080}]
			}}),
		),
		own(
			"networking.k8s.io/v1",
			"NetworkPolicy",
			json!({"spec": {
				"podSelector": {"matchLabels": app},
				"policyTypes": ["Egress"],
				"egress": [
					{
						"to": [{
							"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}},
							"podSelector": {"matchLabels": {"k8s-app": "kube-dns"}}
						}],
						"ports": [{"protocol": "UDP", "port": 53}, {"protocol": "TCP", "port": 53}]
					},
					{
						"to": [{"podSelector": {"matchLabels": {"app": "leptoskit-cloud-control"}}}],
						"ports": [{"protocol": "TCP", "port": 8080}]
					}
				]
			}}),
		),
		own(
			"traefik.io/v1alpha1",
			"IngressRoute",
			json!({"spec": route}),
		),
	]
}

/// Lets a pod pull the platform's own images.
fn pull_with(config: &PlatformConfig, pod: &mut Value) {
	if let Some(secret) = &config.image_pull_secret {
		pod["imagePullSecrets"] = json!([{"name": secret}]);
	}
}

/// The inventory's entry for the Secret [`pull_with`] names.
pub(super) fn pull_secret_requirement(config: &PlatformConfig, namespace: &str) -> Option<Value> {
	config.image_pull_secret.as_ref().map(|secret| {
		json!({
			"namespace": namespace,
			"name": secret,
			"keys": [".dockerconfigjson"],
			"purpose": "Pulls the platform's own images",
			"source": "operator token that may read the images",
			"createdBy": "operator"
		})
	})
}

/// Control-plane documents (`50-control-plane`) and their secret-inventory
/// entries. Emitted only on the edge cluster when `[control_plane]` is
/// configured.
#[expect(
	clippy::too_many_lines,
	reason = "declarative Kubernetes YAML manifests for the control plane"
)]
pub(super) fn control_plane_documents(
	config: &PlatformConfig,
	cluster: &Cluster,
	platform: &Value,
	cp: &ControlPlaneConfig,
	region: &str,
	cluster_name: &str,
) -> Result<(Documents, Vec<Value>), PlatformError> {
	let mut documents = Vec::new();
	let mut required = Vec::new();

	let (hot_secret, hot_access, hot_key) =
		credential_keys(&config.object_storage.credentials, false);
	let (backups_endpoint, _backups_region, backups_cred_ref) =
		config.object_storage.backups_store();
	let uses_cold = config.object_storage.cold.is_some();
	let (db_secret, db_access, db_key) = credential_keys(backups_cred_ref, uses_cold);
	let db_secret = cp.backup_secret.as_deref().unwrap_or(db_secret);

	let control_host = url::Url::parse(&config.control_origin)
		.ok()
		.and_then(|u| u.host_str().map(str::to_owned))
		.ok_or_else(|| PlatformError::Invalid("control_origin must contain a valid host".into()))?;

	// Dedicated CNPG cluster for control-plane metadata.
	let mut affinity = platform.clone();
	affinity["podAntiAffinityType"] = json!("preferred");
	documents.push((
		"50-control-plane",
		object(
			"postgresql.cnpg.io/v1",
			"Cluster",
			"control",
			Some(CONTROL_NAMESPACE),
			json!({
				"spec": {
					"instances": cp.db_instances,
					"postgresql": {
						"pg_hba": ["hostssl all all 0.0.0.0/0 scram-sha-256"]
					},
					"storage": {
						"size": cp.db_storage_size,
						"storageClass": config.postgres.storage_class
					},
					"affinity": affinity,
					"backup": {
						"retentionPolicy": format!("{}d", config.postgres.retention_days),
						"barmanObjectStore": {
							"destinationPath": format!("s3://{}/{region}/{cluster_name}/control", config.postgres.wal_bucket),
							"endpointURL": backups_endpoint,
							"s3Credentials": {
								"accessKeyId": {"name": db_secret, "key": db_access},
								"secretAccessKey": {"name": db_secret, "key": db_key}
							},
							"wal": {"compression": "gzip"}
						}
					}
				}
			}),
		),
	));

	documents.push((
		"50-control-plane",
		super::daily_backup(CONTROL_NAMESPACE, "control", "0 30 2 * * *"),
	));

	let mut env = vec![
		json!({"name": "LEPTOSKIT_CLOUD_ORIGIN", "value": config.control_origin}),
		json!({"name": "LEPTOSKIT_CLOUD_APPS_DOMAIN", "value": config.apps_domain}),
		json!({"name": "LEPTOSKIT_CLOUD_RELAY", "value": relay_origin(config)}),
		json!({"name": "LEPTOSKIT_CLOUD_DEFAULT_REGION", "value": config.default_region}),
		json!({"name": "LEPTOSKIT_CLOUD_BIND", "value": "0.0.0.0:8080"}),
		json!({"name": "LEPTOSKIT_CLOUD_SITE", "value": "/srv/site"}),
		json!({"name": "LEPTOSKIT_CLOUD_CLIENT_IP_HEADER", "value": cp.client_ip_header}),
		json!({"name": "LEPTOSKIT_CLOUD_S3_ENDPOINT", "value": config.object_storage.endpoint}),
		json!({"name": "LEPTOSKIT_CLOUD_S3_REGION", "value": config.object_storage.region}),
		json!({"name": "LEPTOSKIT_CLOUD_S3_SOURCES_BUCKET", "value": config.object_storage.sources}),
		json!({"name": "LEPTOSKIT_CLOUD_S3_LOGS_BUCKET", "value": config.object_storage.build_logs}),
		json!({"name": "LEPTOSKIT_CLOUD_S3_CHECKSUM_HEADERS", "value": cp.s3_checksum_headers.to_string()}),
		json!({"name": "LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID", "valueFrom": {"secretKeyRef": {"name": hot_secret, "key": hot_access}}}),
		json!({"name": "LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY", "valueFrom": {"secretKeyRef": {"name": hot_secret, "key": hot_key}}}),
		// Its database only takes TLS, with a certificate of the cluster's own.
		json!({"name": "LK_CNPG_APP_URI", "valueFrom": {"secretKeyRef": {"name": "control-app", "key": "uri"}}}),
		json!({"name": "LEPTOSKIT_CLOUD_DATABASE_URL", "value": "$(LK_CNPG_APP_URI)?sslmode=require"}),
		json!({"name": "PGSSLROOTCERT", "value": format!("{POSTGRES_CA_MOUNT}/ca.crt")}),
		json!({"name": "LEPTOSKIT_CLOUD_AUTH_KEYS", "valueFrom": {"secretKeyRef": {"name": cp.secret_name, "key": "auth-keys"}}}),
		json!({"name": "LEPTOSKIT_CLOUD_VAULT_KEYS", "valueFrom": {"secretKeyRef": {"name": cp.secret_name, "key": "vault-keys"}}}),
		json!({"name": "LEPTOSKIT_CLOUD_SMTP_URL", "valueFrom": {"secretKeyRef": {"name": cp.secret_name, "key": "smtp-url"}}}),
		json!({"name": "LEPTOSKIT_CLOUD_MAIL_FROM", "valueFrom": {"secretKeyRef": {"name": cp.secret_name, "key": "mail-from"}}}),
	];

	match &config.registry {
		Registry::Cloud {} | Registry::Zot { .. } => {
			env.push(json!({"name": "LEPTOSKIT_CLOUD_IMAGES", "value": "cloud"}));
		}
		Registry::External { host, .. } => env.extend([
			json!({"name": "LEPTOSKIT_CLOUD_IMAGES", "value": "registry"}),
			json!({"name": "LEPTOSKIT_CLOUD_REGISTRY", "value": format!("{host}/leptoskit")}),
		]),
	}

	if let Some(email) = &cp.bootstrap_operator_email {
		env.push(json!({"name": "LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL", "value": email}));
	}

	// The price catalogue the control plane refuses to start without: the
	// shipped one, or the operator's own. Only `serve` reads it, at start-up.
	let price_catalogue = cp
		.price_catalogue
		.clone()
		.unwrap_or_else(crate::pricing::default_catalogue_json);
	documents.push((
		"50-control-plane",
		object(
			"v1",
			"ConfigMap",
			PRICE_CATALOGUE_CONFIG_MAP,
			Some(CONTROL_NAMESPACE),
			json!({
				"data": {"catalogue.json": price_catalogue}
			}),
		),
	));

	let security_context = json!({
		"allowPrivilegeEscalation": false,
		"readOnlyRootFilesystem": true,
		"capabilities": {"drop": ["ALL"]}
	});
	let pod_security = json!({
		"runAsNonRoot": true,
		"runAsUser": 65532,
		"runAsGroup": 65532,
		"seccompProfile": {"type": "RuntimeDefault"}
	});

	// Without the key that is beside it in the Secret.
	let postgres_ca = json!({"name": "postgres-ca", "secret": {
		"secretName": "control-ca",
		"items": [{"key": "ca.crt", "path": "ca.crt"}]
	}});
	let postgres_ca_mount =
		json!({"name": "postgres-ca", "mountPath": POSTGRES_CA_MOUNT, "readOnly": true});

	// One-shot migration Job (idempotent; also bootstraps the initial operator
	// account when `bootstrap_operator_email` is set).
	let mut migrate_pod = platform.clone();
	pull_with(config, &mut migrate_pod);
	migrate_pod["automountServiceAccountToken"] = json!(false);
	migrate_pod["restartPolicy"] = json!("OnFailure");
	migrate_pod["securityContext"] = pod_security.clone();
	migrate_pod["volumes"] = json!([postgres_ca]);
	migrate_pod["containers"] = json!([{
		"name": "migrate",
		"image": cp.image,
		"args": ["migrate"],
		"env": env,
		"volumeMounts": [postgres_ca_mount],
		"resources": {
			"requests": {"cpu": "100m", "memory": "128Mi"},
			"limits": {"cpu": "500m", "memory": "512Mi"}
		},
		"securityContext": security_context
	}]);
	documents.push((
		"50-control-plane",
		object(
			"batch/v1",
			"Job",
			"control-migrate",
			Some(CONTROL_NAMESPACE),
			json!({
				"spec": {
					"backoffLimit": 5,
					"template": {
						"metadata": {"labels": {"app": "control-migrate"}},
						"spec": migrate_pod
					}
				}
			}),
		),
	));

	// Serving Deployment. Every replica runs the sweeper: a Deployment gives
	// its environment to all of them, and the sweeper's advisory lock lets
	// only one sweep at a time, whatever `replicas` is.
	let mut serve_env = env;
	serve_env
		.push(json!({"name": "LEPTOSKIT_CLOUD_PRICE_CATALOGUE", "value": PRICE_CATALOGUE_PATH}));
	serve_env.push(json!({"name": "LEPTOSKIT_CLOUD_SWEEPER", "value": "true"}));

	if config.scaling.invite_only {
		serve_env.push(json!({"name": "LEPTOSKIT_CLOUD_INVITE_ONLY", "value": "true"}));
	}

	if let (Some(plan), Some(days)) = (&config.scaling.trial_plan, config.scaling.trial_days) {
		serve_env.push(json!({"name": "LEPTOSKIT_CLOUD_TRIAL_PLAN", "value": plan}));
		serve_env.push(json!({"name": "LEPTOSKIT_CLOUD_TRIAL_DAYS", "value": days.to_string()}));
	}

	if let Some(max_conns) = config.scaling.control_plane_db_max_connections {
		serve_env.push(
			json!({"name": "LEPTOSKIT_CLOUD_DB_MAX_CONNECTIONS", "value": max_conns.to_string()}),
		);
	}

	if let Some(days) = config.scaling.hibernation_after_days {
		serve_env.push(
			json!({"name": "LEPTOSKIT_CLOUD_HIBERNATION_AFTER_DAYS", "value": days.to_string()}),
		);
	}

	let mut serve_pod = platform.clone();
	pull_with(config, &mut serve_pod);
	serve_pod["automountServiceAccountToken"] = json!(false);
	serve_pod["securityContext"] = pod_security.clone();
	serve_pod["volumes"] = json!([
		{"name": "price-catalogue", "configMap": {"name": PRICE_CATALOGUE_CONFIG_MAP}},
		postgres_ca
	]);
	serve_pod["containers"] = json!([{
		"name": "control",
		"image": cp.image,
		"args": ["serve"],
		"ports": [{"name": "http", "containerPort": 8080}],
		"env": serve_env,
		"volumeMounts": [
			{"name": "price-catalogue", "mountPath": PRICE_CATALOGUE_MOUNT, "readOnly": true},
			postgres_ca_mount
		],
		"readinessProbe": {"httpGet": {"path": "/readyz", "port": 8080}, "initialDelaySeconds": 5, "periodSeconds": 10},
		"livenessProbe": {"httpGet": {"path": "/healthz", "port": 8080}, "initialDelaySeconds": 15, "periodSeconds": 20},
		"resources": {
			"requests": {"cpu": "100m", "memory": "256Mi"},
			"limits": {"cpu": "1", "memory": "1Gi"}
		},
		"securityContext": security_context
	}]);
	documents.push((
		"50-control-plane",
		object(
			"apps/v1",
			"Deployment",
			"control",
			Some(CONTROL_NAMESPACE),
			json!({
				"spec": {
					"replicas": cp.replicas,
					"selector": {"matchLabels": {"app": "leptoskit-cloud-control"}},
					"template": {
						"metadata": {"labels": {"app": "leptoskit-cloud-control"}},
						"spec": serve_pod
					}
				}
			}),
		),
	));

	documents.push((
		"50-control-plane",
		object(
			"v1",
			"Service",
			"control",
			Some(CONTROL_NAMESPACE),
			json!({
				"spec": {
					"selector": {"app": "leptoskit-cloud-control"},
					"ports": [{"name": "http", "port": 80, "targetPort": 8080}]
				}
			}),
		),
	));

	documents.push((
		"50-control-plane",
		object(
			"networking.k8s.io/v1",
			"Ingress",
			"control",
			Some(CONTROL_NAMESPACE),
			json!({
				"spec": {
					"ingressClassName": "traefik",
					"rules": [{
						"host": control_host,
						"http": {
							"paths": [{
								"path": "/",
								"pathType": "Prefix",
								"backend": {
									"service": {"name": "control", "port": {"number": 80}}
								}
							}]
						}
					}]
				}
			}),
		),
	));

	documents.extend(relay_documents(
		config,
		cp,
		platform,
		&pod_security,
		&security_context,
	));

	// Secret inventory entries (must match every secret referenced above).
	required.push(json!({
		"namespace": CONTROL_NAMESPACE,
		"name": cp.secret_name,
		"keys": ["auth-keys", "vault-keys", "smtp-url", "mail-from"],
		"purpose": "Control plane session signing and vault master keys, and the mail it sends",
		"source": "operator generated random 32-byte base64url keys; the mail provider's URL and a verified sender",
		"createdBy": "operator"
	}));
	required.push(json!({
		"namespace": CONTROL_NAMESPACE,
		"name": "control-app",
		"keys": ["uri"],
		"purpose": "Control plane CNPG database connection URI",
		"source": "CNPG Cluster/control generates this; do not precreate",
		"createdBy": "cnpg"
	}));
	required.push(json!({
		"namespace": CONTROL_NAMESPACE,
		"name": "control-ca",
		"keys": ["ca.crt"],
		"purpose": "Private CA certificate signing the control plane's Postgres server",
		"source": "CNPG Cluster/control generates this; do not precreate",
		"createdBy": "cnpg"
	}));
	required.push(json!({
		"namespace": CONTROL_NAMESPACE,
		"name": hot_secret,
		"keys": [hot_access, hot_key],
		"purpose": "Control plane source archive and log S3 storage",
		"source": config.object_storage.credentials,
		"createdBy": "operator"
	}));

	if db_secret != hot_secret {
		required.push(json!({
			"namespace": CONTROL_NAMESPACE,
			"name": db_secret,
			"keys": [db_access, db_key],
			"purpose": "Control plane CNPG WAL and base backups",
			"source": backups_cred_ref,
			"createdBy": "operator"
		}));
	}

	required.extend(pull_secret_requirement(config, CONTROL_NAMESPACE));

	let _ = cluster;
	Ok((documents, required))
}

fn namespace_peer(name: &str) -> Value {
	json!({"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": name}}})
}

fn namespaced_pod_peer(namespace: &str, label_key: &str, label_value: &str) -> Value {
	json!({
		"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": namespace}},
		"podSelector": {"matchLabels": {label_key: label_value}}
	})
}

fn control_plane_http_callers(config: &PlatformConfig) -> Vec<Value> {
	let mut callers = vec![
		namespaced_pod_peer("kube-system", "app.kubernetes.io/name", "traefik"),
		json!({"podSelector": {"matchLabels": {"app": "leptoskit-cloud-relay"}}}),
		namespaced_pod_peer("kube-system", "app", "leptoskit-cloud-cluster-worker"),
		namespaced_pod_peer("kube-system", "app", "leptoskit-cloud-build-worker"),
	];

	if config
		.workers
		.as_ref()
		.is_some_and(|workers| workers.notifications_image.is_some())
	{
		callers.push(namespaced_pod_peer(
			NOTIFICATIONS_NAMESPACE,
			"app",
			"leptoskit-cloud-notifications",
		));
	}

	callers.push(namespace_peer(ANALYTICS_NAMESPACE));
	callers
}

const DNS_PORT: u16 = 53;
const HTTPS_PORT: u16 = 443;
const POSTGRES_PORT: u16 = 5432;
const KUBE_API_PORT: u16 = 6443;
const CNPG_STATUS_PORT: u16 = 8000;
const CONTROL_HTTP_PORT: u16 = 8080;
const CNPG_METRICS_PORT: u16 = 9127;
const IPV4_BITS: u8 = 32;
const IPV4_POINT_TO_POINT_PREFIX: u8 = 31;

fn control_db_ingress_policy() -> (&'static str, Value) {
	(
		"10-policies",
		object(
			"networking.k8s.io/v1",
			"NetworkPolicy",
			"control-db-ingress",
			Some(CONTROL_NAMESPACE),
			json!({"spec": {
				"podSelector": {"matchLabels": {"cnpg.io/cluster": "control"}},
				"policyTypes": ["Ingress"],
				"ingress": [
					{
						"from": [
							{"podSelector": {"matchLabels": {"app": "leptoskit-cloud-control"}}},
							{"podSelector": {"matchLabels": {"app": "control-migrate"}}}
						],
						"ports": [{"protocol": "TCP", "port": POSTGRES_PORT}]
					},
					{
						"from": [{"podSelector": {"matchLabels": {"cnpg.io/cluster": "control"}}}],
						"ports": [
							{"protocol": "TCP", "port": POSTGRES_PORT},
							{"protocol": "TCP", "port": CNPG_STATUS_PORT}
						]
					},
					{
						"from": [namespace_peer("cnpg-system")],
						"ports": [
							{"protocol": "TCP", "port": POSTGRES_PORT},
							{"protocol": "TCP", "port": CNPG_STATUS_PORT},
							{"protocol": "TCP", "port": CNPG_METRICS_PORT}
						]
					}
				]
			}}),
		),
	)
}

/// Dedicated `NetworkPolicy` manifests isolating `leptoskit-cloud-control`
/// from the shared platform namespace peer group:
///
/// - `default-deny-ingress`: denies all ingress to `leptoskit-cloud-control`
///   pods by default.
/// - `control-ingress`: permits TCP 8080 to `Deployment/control` only from
///   Traefik, `relay`, `cluster-worker`, `build-worker`, and hosted platform
///   hubs (`leptoskit-notifications` when enabled, `leptoskit-analytics`).
/// - `relay-ingress`: permits TCP 8080 to `Deployment/relay` only from
///   Traefik.
/// - `control-db-ingress`: permits TCP 5432 to CNPG `Cluster/control` only
///   from `Deployment/control`, `Job/control-migrate`, intra-cluster CNPG
///   replication pods (TCP 5432/8000), and the `cnpg-system` operator
///   (TCP 5432/8000/9127) — blocking `kube-system`, `cluster-worker`,
///   `build-worker`, `relay`, `database`, and tenants.
/// - `kube-system/control-dns`: permits DNS (UDP/TCP 53) from
///   `leptoskit-cloud-control` to `kube-dns`.
pub(super) fn control_plane_network_policies(config: &PlatformConfig) -> Documents {
	vec![
		(
			"10-policies",
			object(
				"networking.k8s.io/v1",
				"NetworkPolicy",
				"default-deny-ingress",
				Some(CONTROL_NAMESPACE),
				json!({"spec": {"podSelector": {}, "policyTypes": ["Ingress"]}}),
			),
		),
		(
			"10-policies",
			object(
				"networking.k8s.io/v1",
				"NetworkPolicy",
				"control-ingress",
				Some(CONTROL_NAMESPACE),
				json!({"spec": {
					"podSelector": {"matchLabels": {"app": "leptoskit-cloud-control"}},
					"policyTypes": ["Ingress"],
					"ingress": [{
						"from": control_plane_http_callers(config),
						"ports": [{"protocol": "TCP", "port": CONTROL_HTTP_PORT}]
					}]
				}}),
			),
		),
		(
			"10-policies",
			object(
				"networking.k8s.io/v1",
				"NetworkPolicy",
				"relay-ingress",
				Some(CONTROL_NAMESPACE),
				json!({"spec": {
					"podSelector": {"matchLabels": {"app": "leptoskit-cloud-relay"}},
					"policyTypes": ["Ingress"],
					"ingress": [{
						"from": [namespaced_pod_peer("kube-system", "app.kubernetes.io/name", "traefik")],
						"ports": [{"protocol": "TCP", "port": CONTROL_HTTP_PORT}]
					}]
				}}),
			),
		),
		control_db_ingress_policy(),
		(
			"10-policies",
			object(
				"networking.k8s.io/v1",
				"NetworkPolicy",
				"control-dns",
				Some("kube-system"),
				json!({"spec": {
					"podSelector": {"matchLabels": {"k8s-app": "kube-dns"}},
					"policyTypes": ["Ingress"],
					"ingress": [{
						"from": [namespace_peer(CONTROL_NAMESPACE)],
						"ports": [
							{"protocol": "UDP", "port": DNS_PORT},
							{"protocol": "TCP", "port": DNS_PORT}
						]
					}]
				}}),
			),
		),
	]
}

/// Worker documents (`60-workers`) and their secret-inventory entries.
#[expect(
	clippy::too_many_lines,
	reason = "declarative Kubernetes YAML manifests for cluster and build workers"
)]
pub(super) fn worker_documents(
	config: &PlatformConfig,
	cluster: &Cluster,
	platform: &Value,
	workers: &WorkersConfig,
	worker_name: &str,
	primary_edge: bool,
) -> Result<(Documents, Vec<Value>), PlatformError> {
	let mut documents = Vec::new();
	let mut required = Vec::new();

	documents.push(cluster_worker_policy(config, cluster, primary_edge));

	let profile = runtime_profile(config, cluster);
	let profile_json = serde_json::to_string_pretty(&profile)?;

	// ServiceAccount bound by `10-worker-rbac` and constrained by the
	// `ValidatingAdmissionPolicy` to `lk-*` tenant namespaces.
	documents.push((
		"60-workers",
		object(
			"v1",
			"ServiceAccount",
			"leptoskit-cloud-worker",
			Some("kube-system"),
			json!({}),
		),
	));

	// Serialized ClusterProfile mounted into the cluster worker pod.
	documents.push((
		"60-workers",
		object(
			"v1",
			"ConfigMap",
			"cluster-profile",
			Some("kube-system"),
			json!({"data": {"profile.json": profile_json}}),
		),
	));

	let cluster_replicas = config.scaling.cluster_worker_replicas.unwrap_or(1);

	if cluster_replicas == 1 {
		// Persistent state PVC for cluster worker identity + job markers.
		documents.push((
			"60-workers",
			object(
				"v1",
				"PersistentVolumeClaim",
				"cluster-worker-state",
				Some("kube-system"),
				json!({
					"spec": {
						"accessModes": ["ReadWriteOnce"],
						"storageClassName": config.postgres.storage_class,
						"resources": {"requests": {"storage": "1Gi"}}
					}
				}),
			),
		));
	}

	let mut cluster_pod = platform.clone();
	pull_with(config, &mut cluster_pod);
	cluster_pod["serviceAccountName"] = json!("leptoskit-cloud-worker");
	cluster_pod["securityContext"] = json!({
		"runAsNonRoot": true,
		"runAsUser": 65532,
		"runAsGroup": 65532,
		"fsGroup": 65532,
		"seccompProfile": {"type": "RuntimeDefault"}
	});
	let mut cluster_volumes = vec![
		json!({"name": "profile", "configMap": {"name": "cluster-profile"}}),
		json!({"name": "postgres-ca", "secret": {"secretName": "cluster-worker-postgres-ca"}}),
		json!({"name": "tmp", "emptyDir": {"sizeLimit": "128Mi"}}),
	];
	let mut cluster_mounts = vec![
		json!({"name": "state", "mountPath": WORKER_STATE}),
		json!({"name": "profile", "mountPath": "/etc/leptoskit/profile.json", "subPath": "profile.json", "readOnly": true}),
		json!({"name": "postgres-ca", "mountPath": "/etc/leptoskit/postgres-ca", "readOnly": true}),
		json!({"name": "tmp", "mountPath": "/tmp"}),
	];

	if cluster_replicas == 1 {
		cluster_volumes.insert(
			0,
			json!({"name": "state", "persistentVolumeClaim": {"claimName": "cluster-worker-state"}}),
		);
	}

	let mut cluster_args = vec![
		"run".to_owned(),
		"--state".to_owned(),
		state_in(WORKER_STATE),
		"--profile-json".to_owned(),
		"/etc/leptoskit/profile.json".to_owned(),
		"--reconcile-on-start".to_owned(),
		"--runtime-class".to_owned(),
		config.isolation.runtime_class.clone(),
		"--postgres-namespace".to_owned(),
		"database".to_owned(),
		"--postgres-ca".to_owned(),
		"/etc/leptoskit/postgres-ca/ca.crt".to_owned(),
		"--postgres-storage-limit-mib".to_owned(),
		config.postgres.tenant_storage_limit_mib.to_string(),
		"--status-interval-seconds".to_owned(),
		workers.status_interval_seconds.to_string(),
	];

	if workers.notifications_image.is_some() {
		// The worker refuses a release that bridges to anything but this
		// hub, and makes each tenant's database in a release.
		cluster_args.extend([
			"--notifications-namespace".to_owned(),
			NOTIFICATIONS_NAMESPACE.to_owned(),
			"--notifications-host".to_owned(),
			NOTIFICATIONS_HOST.to_owned(),
			"--notifications-port".to_owned(),
			NOTIFICATIONS_PORT.to_string(),
		]);
	}

	let mut cluster_env = vec![
		json!({"name": "LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL", "valueFrom": {"secretKeyRef": {"name": "cluster-worker-postgres", "key": "uri"}}}),
	];
	let mut shard_required = Vec::new();

	for shard in 2..=config.postgres.shards {
		let shard_name = format!("shared-{shard}");
		let env_name = format!("LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL_SHARED_{shard}");
		let secret_name = format!("cluster-worker-postgres-{shard_name}");
		let ca_secret_name = format!("cluster-worker-postgres-ca-{shard_name}");
		let ca_volume_name = format!("postgres-ca-{shard_name}");
		let ca_mount_path = format!("/etc/leptoskit/postgres-ca-{shard_name}");

		cluster_volumes.push(json!({
			"name": ca_volume_name,
			"secret": {"secretName": ca_secret_name}
		}));
		cluster_mounts.push(json!({
			"name": ca_volume_name,
			"mountPath": ca_mount_path,
			"readOnly": true
		}));
		cluster_args.extend([
			"--postgres-shard".to_owned(),
			shard_name.clone(),
			"--postgres-shard-ca".to_owned(),
			format!("{shard_name}={ca_mount_path}/ca.crt"),
		]);
		cluster_env.push(json!({
			"name": env_name,
			"valueFrom": {"secretKeyRef": {"name": secret_name, "key": "uri"}}
		}));
		shard_required.push(json!({
			"namespace": "kube-system",
			"name": secret_name,
			"keys": ["uri"],
			"purpose": format!("Shared CNPG shard `{shard_name}` superuser connection URI"),
			"source": format!("copied from database/{shard_name}-superuser secret"),
			"createdBy": "operator"
		}));
		shard_required.push(json!({
			"namespace": "kube-system",
			"name": ca_secret_name,
			"keys": ["ca.crt"],
			"purpose": format!("Private CA certificate signing shared CNPG shard `{shard_name}`"),
			"source": format!("copied from database/{shard_name}-ca secret"),
			"copyOf": {"namespace": "database", "name": format!("{shard_name}-ca")},
			"createdBy": "operator"
		}));
	}

	if let Some(concurrency) = config.scaling.cluster_worker_concurrency {
		cluster_env.push(
			json!({"name": "LEPTOSKIT_CLOUD_WORKER_CONCURRENCY", "value": concurrency.to_string()}),
		);
	}

	cluster_pod["volumes"] = Value::Array(cluster_volumes);
	cluster_pod["containers"] = json!([{
		"name": "cluster-worker",
		"image": workers.cluster_image,
		"args": cluster_args,
		"env": cluster_env,
		"volumeMounts": cluster_mounts,
		"resources": {
			"requests": {"cpu": "100m", "memory": "128Mi"},
			"limits": {"cpu": "500m", "memory": "512Mi"}
		},
		"securityContext": {
			"allowPrivilegeEscalation": false,
			"readOnlyRootFilesystem": true,
			"capabilities": {"drop": ["ALL"]}
		}
	}]);

	if cluster_replicas == 1 {
		documents.push((
			"60-workers",
			object(
				"apps/v1",
				"Deployment",
				"cluster-worker",
				Some("kube-system"),
				json!({
					"spec": {
						"replicas": 1,
						"strategy": {"type": "Recreate"},
						"selector": {"matchLabels": {"app": "leptoskit-cloud-cluster-worker"}},
						"template": {
							"metadata": {"labels": {"app": "leptoskit-cloud-cluster-worker"}},
							"spec": cluster_pod
						}
					}
				}),
			),
		));
	} else {
		documents.push((
			"60-workers",
			object(
				"v1",
				"Service",
				"cluster-worker",
				Some("kube-system"),
				json!({
					"spec": {
						"clusterIP": "None",
						"selector": {"app": "leptoskit-cloud-cluster-worker"}
					}
				}),
			),
		));
		documents.push((
			"60-workers",
			object(
				"apps/v1",
				"StatefulSet",
				"cluster-worker",
				Some("kube-system"),
				json!({
					"spec": {
						"serviceName": "cluster-worker",
						"replicas": cluster_replicas,
						"selector": {"matchLabels": {"app": "leptoskit-cloud-cluster-worker"}},
						"template": {
							"metadata": {"labels": {"app": "leptoskit-cloud-cluster-worker"}},
							"spec": cluster_pod
						},
						"volumeClaimTemplates": [{
							"metadata": {"name": "state"},
							"spec": {
								"accessModes": ["ReadWriteOnce"],
								"storageClassName": config.postgres.storage_class,
								"resources": {"requests": {"storage": "1Gi"}}
							}
						}]
					}
				}),
			),
		));
	}

	required.push(json!({
		"namespace": "kube-system",
		"name": "cluster-worker-postgres",
		"keys": ["uri"],
		"purpose": "Shared CNPG superuser connection URI for tenant database provisioning",
		"source": "copied from database/shared-superuser secret",
		"createdBy": "operator"
	}));
	required.push(json!({
		"namespace": "kube-system",
		"name": "cluster-worker-postgres-ca",
		"keys": ["ca.crt"],
		"purpose": "Private CA certificate signing the shared CNPG Postgres server",
		"source": "copied from database/shared-ca secret",
		"copyOf": {"namespace": "database", "name": "shared-ca"},
		"createdBy": "operator"
	}));
	required.extend(shard_required);
	required.extend(pull_secret_requirement(config, "kube-system"));

	if let Some(image) = &workers.notifications_image {
		let (hub_docs, hub_secrets) = notifications_documents(config, platform, image, worker_name);
		documents.extend(hub_docs);
		required.extend(hub_secrets);
	}

	let has_build_pool = cluster.nodes.values().any(|n| n.pool() == Pool::Build);

	if let Some(build_image) = &workers.build_image
		&& (has_build_pool || workers.allow_build_on_shared_node)
	{
		let build_replicas = config.scaling.build_worker_replicas.unwrap_or(1);

		documents.push(build_worker_policy(config, cluster));

		if build_replicas == 1 {
			documents.push((
				"60-workers",
				object(
					"v1",
					"PersistentVolumeClaim",
					"build-worker-state",
					Some("kube-system"),
					json!({
						"spec": {
							"accessModes": ["ReadWriteOnce"],
							"storageClassName": config.postgres.storage_class,
							"resources": {"requests": {"storage": "1Gi"}}
						}
					}),
				),
			));
			documents.push((
				"60-workers",
				object(
					"v1",
					"PersistentVolumeClaim",
					"build-worker-cache",
					Some("kube-system"),
					json!({
						"spec": {
							"accessModes": ["ReadWriteOnce"],
							"storageClassName": config.postgres.storage_class,
							"resources": {"requests": {"storage": workers.build_cache_size}}
						}
					}),
				),
			));
		}

		// Rootless `BuildKit` runs a build's steps in a container of its own,
		// beside the worker that holds the credentials.
		let apart = config.scaling.build_sandbox_profile == BuildSandboxProfile::RootlessBuildkit;
		let mut build_pod = placement(cluster, Pool::Build);
		pull_with(config, &mut build_pod);
		build_pod["automountServiceAccountToken"] = json!(false);
		build_pod["securityContext"] = json!({
			"runAsNonRoot": true,
			"runAsUser": 1000,
			"runAsGroup": 1000,
			"fsGroup": 1000,
			"seccompProfile": {"type": "RuntimeDefault"}
		});

		// Each build's source and image, until the image is handed over: apart
		// from the worker's state, so that a build can't fill the disk it is on.
		let mut volumes =
			vec![json!({"name": "workspace", "emptyDir": {"sizeLimit": BUILD_WORKSPACE_LIMIT}})];

		if build_replicas == 1 {
			volumes.extend([
				json!({"name": "state", "persistentVolumeClaim": {"claimName": "build-worker-state"}}),
				json!({"name": "cache", "persistentVolumeClaim": {"claimName": "build-worker-cache"}}),
			]);
		}

		let mut build_args = vec![
			"run".to_owned(),
			"--state".to_owned(),
			state_in(WORKER_STATE),
			"--workspace".to_owned(),
			format!("{BUILD_WORKSPACE}/work"),
		];

		if apart {
			build_args.extend(
				["--build-arg", "--daemon", "--build-arg", BUILD_SOCKET].map(str::to_owned),
			);
		} else {
			build_args.extend(["--build-cache-dir", BUILD_CACHE].map(str::to_owned));
		}

		if matches!(config.registry, Registry::Zot { .. }) {
			build_args.push("--build-arg".to_owned());
			build_args.push("--insecure-registry".to_owned());
		}

		let shared = if apart {
			json!({"name": "sockets", "mountPath": BUILD_SOCKETS})
		} else {
			json!({"name": "cache", "mountPath": BUILD_CACHE})
		};
		let mut build_container = json!({
			"name": "build-worker",
			"image": build_image,
			"args": build_args,
			"securityContext": {
				"allowPrivilegeEscalation": false,
				"capabilities": {"drop": ["ALL"]}
			},
			"volumeMounts": [
				{"name": "state", "mountPath": WORKER_STATE},
				{"name": "workspace", "mountPath": BUILD_WORKSPACE},
				shared
			],
			"resources": build_resources()
		});

		if apart {
			// The pod is in a user namespace of its own, whose ids are
			// nobody's on the node.
			build_pod["hostUsers"] = json!(false);
			build_pod["initContainers"] = json!([build_daemon(build_image)]);
			volumes.push(json!({"name": "sockets", "emptyDir": {"sizeLimit": "64Mi"}}));
			build_container["resources"] = json!({
				"requests": {"cpu": "100m", "memory": "256Mi"},
				"limits": {"cpu": "2", "memory": "2Gi"}
			});
		}

		build_pod["volumes"] = Value::Array(volumes);

		let mut build_env: Vec<Value> = Vec::new();
		// A profile must configure a real mechanism, never just a label:
		// validation refuses `external-microvm` (no runner ships with the
		// build-worker image), `hardened-container`'s pod hardening is
		// delivered here, and the worker itself refuses to start when a pod
		// claims a profile it cannot honour (worker `validate_build_sandbox`).
		match config.scaling.build_sandbox_profile {
			BuildSandboxProfile::RootlessBuildkit => {
				build_env.push(json!({
					"name": "LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE",
					"value": "rootless-buildkit"
				}));
			}
			BuildSandboxProfile::HardenedContainer => {
				build_env.push(json!({
					"name": "LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE",
					"value": "hardened-container"
				}));
			}
			BuildSandboxProfile::ExternalMicroVm => {
				build_env.push(json!({
					"name": "LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE",
					"value": "external-microvm"
				}));
			}
		}

		build_env.push(json!({
			"name": "LEPTOSKIT_CLOUD_WEB_ASSETS_BUCKET",
			"value": config.object_storage.web_assets
		}));

		if let Some(public_url) = &config.object_storage.web_assets_public_url {
			let (hot_secret, hot_access, hot_key) =
				credential_keys(&config.object_storage.credentials, false);
			build_env.extend([
				json!({"name": "LEPTOSKIT_CLOUD_WEB_ASSETS_PUBLIC_URL", "value": public_url}),
				json!({"name": "LEPTOSKIT_BUILD_WEB_ASSETS_S3_BUCKET", "value": config.object_storage.web_assets}),
				json!({"name": "LEPTOSKIT_BUILD_WEB_ASSETS_S3_ENDPOINT", "value": config.object_storage.endpoint}),
				json!({"name": "LEPTOSKIT_BUILD_WEB_ASSETS_S3_REGION", "value": config.object_storage.region}),
				json!({"name": "LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID", "valueFrom": {"secretKeyRef": {"name": hot_secret, "key": hot_access}}}),
				json!({"name": "LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY", "valueFrom": {"secretKeyRef": {"name": hot_secret, "key": hot_key}}}),
			]);
			required.push(json!({
				"namespace": "kube-system",
				"name": hot_secret,
				"keys": [hot_access, hot_key],
				"purpose": "Build worker static web asset S3/R2 uploads",
				"source": config.object_storage.credentials,
				"createdBy": "operator"
			}));
		}

		build_container["env"] = Value::Array(build_env);
		build_pod["containers"] = Value::Array(vec![build_container]);

		if build_replicas == 1 {
			documents.push((
				"60-workers",
				object(
					"apps/v1",
					"Deployment",
					"build-worker",
					Some("kube-system"),
					json!({
						"spec": {
							"replicas": 1,
							"strategy": {"type": "Recreate"},
							"selector": {"matchLabels": {"app": "leptoskit-cloud-build-worker"}},
							"template": {
								"metadata": {"labels": {"app": "leptoskit-cloud-build-worker"}},
								"spec": build_pod
							}
						}
					}),
				),
			));
		} else {
			documents.push((
				"60-workers",
				object(
					"v1",
					"Service",
					"build-worker",
					Some("kube-system"),
					json!({
						"spec": {
							"clusterIP": "None",
							"selector": {"app": "leptoskit-cloud-build-worker"}
						}
					}),
				),
			));
			documents.push((
				"60-workers",
				object(
					"apps/v1",
					"StatefulSet",
					"build-worker",
					Some("kube-system"),
					json!({
						"spec": {
							"serviceName": "build-worker",
							"replicas": build_replicas,
							"selector": {"matchLabels": {"app": "leptoskit-cloud-build-worker"}},
							"template": {
								"metadata": {"labels": {"app": "leptoskit-cloud-build-worker"}},
								"spec": build_pod
							},
							"volumeClaimTemplates": [
								{
									"metadata": {"name": "state"},
									"spec": {
										"accessModes": ["ReadWriteOnce"],
										"storageClassName": config.postgres.storage_class,
										"resources": {"requests": {"storage": "1Gi"}}
									}
								},
								{
									"metadata": {"name": "cache"},
									"spec": {
										"accessModes": ["ReadWriteOnce"],
										"storageClassName": config.postgres.storage_class,
										"resources": {"requests": {"storage": workers.build_cache_size}}
									}
								}
							]
						}
					}),
				),
			));
		}
	}

	Ok((documents, required))
}

/// Where a worker's state volume is mounted.
const WORKER_STATE: &str = "/var/lib/leptoskit-worker";

/// Where the notifications hub's state volume is mounted.
const NOTIFICATIONS_STATE: &str = "/var/lib/leptoskit-notifications";

/// The directory the build worker and its daemon share, for sockets alone.
const BUILD_SOCKETS: &str = "/run/leptoskit-build";

/// Where the daemon takes builds.
const BUILD_SOCKET: &str = "/run/leptoskit-build/builds.sock";

/// Where the worker unpacks a build's source and keeps its image until it is
/// handed over.
const BUILD_WORKSPACE: &str = "/var/lib/leptoskit-build";

/// The most of the node's disk that takes: the largest image the cloud
/// stores, 8 GiB, beside its source.
const BUILD_WORKSPACE_LIMIT: &str = "12Gi";

/// Where the projects' build caches are mounted.
const BUILD_CACHE: &str = "/var/cache/leptoskit-build";

/// What a build gets of its node.
fn build_resources() -> Value {
	json!({
		"requests": {"cpu": "500m", "memory": "1Gi"},
		"limits": {"cpu": "4", "memory": "8Gi"}
	})
}

/// The container that runs the builds: the projects' caches are its only
/// volume, and it is given no key, credential or service account token.
///
/// It runs without a seccomp or `AppArmor` profile, since rootless `BuildKit`
/// mounts layers inside a user namespace, which the defaults refuse. With a
/// whole `/proc`, which Kubernetes allows only in a pod that has a user
/// namespace, `BuildKit` gives each step processes of its own.
///
/// As an init container that keeps running it starts before the worker and
/// stops after it, so a worker that finishes the job in hand still has it.
fn build_daemon(image: &str) -> Value {
	json!({
		"name": "build-daemon",
		"image": image,
		"restartPolicy": "Always",
		"args": ["serve-builds", "--socket", BUILD_SOCKET, "--cache-dir", BUILD_CACHE],
		"securityContext": {
			"procMount": "Unmasked",
			"seccompProfile": {"type": "Unconfined"},
			"appArmorProfile": {"type": "Unconfined"}
		},
		"startupProbe": {
			"exec": {"command": ["test", "-S", BUILD_SOCKET]},
			"periodSeconds": 1,
			"failureThreshold": 60
		},
		"volumeMounts": [
			{"name": "cache", "mountPath": BUILD_CACHE},
			{"name": "sockets", "mountPath": BUILD_SOCKETS}
		],
		"resources": build_resources()
	})
}

/// First usable IPv4 address in `service_cidr` (Kubernetes' `kubernetes`
/// Service `ClusterIP`, e.g. `10.43.0.0/16` -> `10.43.0.1/32`), falling back to
/// `service_cidr` if it cannot be parsed as a host-bearing IPv4 prefix.
fn kubernetes_api_service_cidr(service_cidr: &str) -> String {
	let Some((addr, prefix)) = service_cidr.split_once('/') else {
		return service_cidr.to_owned();
	};
	let (Ok(ip), Ok(prefix)) = (addr.parse::<std::net::Ipv4Addr>(), prefix.parse::<u8>()) else {
		return service_cidr.to_owned();
	};

	if prefix >= IPV4_POINT_TO_POINT_PREFIX {
		return service_cidr.to_owned();
	}

	let mask = if prefix == 0 {
		0
	} else {
		u32::MAX << (IPV4_BITS - prefix)
	};

	let first = std::net::Ipv4Addr::from((u32::from(ip) & mask) | 1);
	format!("{first}/{IPV4_BITS}")
}

/// Explicit least-privilege egress `NetworkPolicy` for `cluster-worker`.
///
/// Permits only what the cluster worker actually connects to:
/// - cluster DNS (`kube-system` / `kube-dns`, UDP/TCP 53),
/// - the Kubernetes API server (`kubernetes` service IP TCP 443 and server
///   node CIDRs TCP 6443),
/// - managed shared Postgres (`database` namespace, TCP 5432),
/// - the in-cluster control plane (`leptoskit-cloud-control`,
///   `app=leptoskit-cloud-control`, TCP 8080 on the primary edge cluster), and
/// - public HTTPS (TCP 443, outside `blocked_egress_cidrs`) for the external
///   control plane origin, object-storage database backups, and external
///   registries (plus TCP 6443 when cloud servers advertise a dynamic public
///   address to mixed existing agents).
fn cluster_worker_policy(
	config: &PlatformConfig,
	cluster: &Cluster,
	primary_edge: bool,
) -> (&'static str, Value) {
	let dns = namespaced_pod_peer("kube-system", "k8s-app", "kube-dns");
	let blocked = runtime_profile(config, cluster).blocked_egress_cidrs;
	let api_service_cidr = kubernetes_api_service_cidr(&cluster.service_cidr);
	let mut egress = vec![
		json!({
			"to": [dns],
			"ports": [
				{"protocol": "UDP", "port": DNS_PORT},
				{"protocol": "TCP", "port": DNS_PORT}
			]
		}),
		json!({
			"to": [{"ipBlock": {"cidr": api_service_cidr}}],
			"ports": [{"protocol": "TCP", "port": HTTPS_PORT}]
		}),
	];

	let api_servers: Vec<Value> = server_host_cidrs(cluster)
		.into_iter()
		.map(|cidr| json!({"ipBlock": {"cidr": cidr}}))
		.collect();

	if !api_servers.is_empty() {
		egress.push(json!({
			"to": api_servers,
			"ports": [{"protocol": "TCP", "port": KUBE_API_PORT}]
		}));
	}

	egress.push(json!({
		"to": [namespace_peer("database")],
		"ports": [{"protocol": "TCP", "port": POSTGRES_PORT}]
	}));

	if primary_edge && config.control_plane.is_some() {
		let control = namespaced_pod_peer(CONTROL_NAMESPACE, "app", "leptoskit-cloud-control");
		egress.push(json!({
			"to": [control],
			"ports": [{"protocol": "TCP", "port": CONTROL_HTTP_PORT}]
		}));
	}

	let mixed_cloud_servers = cluster
		.nodes
		.values()
		.any(|node| node.role() == Role::Server && node.cloud())
		&& cluster.nodes.values().any(|node| !node.cloud());
	let mut internet_ports = vec![json!({"protocol": "TCP", "port": HTTPS_PORT})];

	if mixed_cloud_servers {
		internet_ports.push(json!({"protocol": "TCP", "port": KUBE_API_PORT}));
	}

	egress.push(json!({
		"to": [{"ipBlock": {"cidr": "0.0.0.0/0", "except": blocked}}],
		"ports": internet_ports
	}));

	(
		"10-policies",
		object(
			"networking.k8s.io/v1",
			"NetworkPolicy",
			WORKER_EGRESS_POLICY,
			Some("kube-system"),
			json!({"spec": {
				"podSelector": {"matchLabels": {"app": "leptoskit-cloud-cluster-worker"}},
				"policyTypes": ["Egress"],
				"egress": egress
			}}),
		),
	)
}

/// What a build may reach. Its steps run an organisation's own code in the
/// build worker's network, and that pod is in a platform namespace, which the
/// others admit: without this a step could knock on the platform's databases
/// and operators, and on the cloud's metadata address, which the same
/// organisation's running app can't. It gets what a running app gets, the
/// internet outside the blocked ranges, plus the two the worker itself needs:
/// the registry it pushes to, and a control plane in the same cluster.
fn build_worker_policy(config: &PlatformConfig, cluster: &Cluster) -> (&'static str, Value) {
	let namespace = |name: &str| json!({"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": name}}});
	let mut dns = namespace("kube-system");
	dns["podSelector"] = json!({"matchLabels": {"k8s-app": "kube-dns"}});
	let mut control = namespace(CONTROL_NAMESPACE);
	control["podSelector"] = json!({"matchLabels": {"app": "leptoskit-cloud-control"}});
	let blocked = runtime_profile(config, cluster).blocked_egress_cidrs;
	let mut egress = vec![
		json!({"to": [dns], "ports": [{"protocol": "UDP", "port": 53}, {"protocol": "TCP", "port": 53}]}),
		json!({"to": [{"ipBlock": {"cidr": "0.0.0.0/0", "except": blocked}}]}),
		json!({"to": [control], "ports": [{"protocol": "TCP", "port": 8080}]}),
	];

	if matches!(config.registry, Registry::Zot { .. }) {
		egress.push(
			json!({"to": [namespace("registry")], "ports": [{"protocol": "TCP", "port": 5000}]}),
		);
	}

	(
		"10-policies",
		object(
			"networking.k8s.io/v1",
			"NetworkPolicy",
			"build-worker-egress",
			Some("kube-system"),
			json!({"spec": {
				"podSelector": {"matchLabels": {"app": "leptoskit-cloud-build-worker"}},
				"policyTypes": ["Egress"],
				"egress": egress
			}}),
		),
	)
}

/// The cluster's notifications hub: its namespace (`00-namespaces`), the
/// policies around it (`10-policies`), its state, `Deployment/hub` (or sharded
/// `StatefulSet/hub` when `scaling.notifications_shards > 1`) and `Service/hub`
/// (`60-workers`), and the one Secret it reads, the pairing code that pairs it
/// on its first start.
///
/// The hub's namespace isn't a platform namespace: the hub answers tenants
/// and the internet, so the platform's namespaces don't admit it. It is
/// admitted to the shared Postgres on 5432 and to the cluster's DNS, and
/// admits only Traefik and the apps' namespaces, on its port.
#[expect(
	clippy::too_many_lines,
	reason = "declarative Kubernetes manifests for the notifications hub"
)]
fn notifications_documents(
	config: &PlatformConfig,
	platform: &Value,
	image: &str,
	worker_name: &str,
) -> (Documents, Vec<Value>) {
	let mut documents = Vec::new();
	let shards = config.scaling.notifications_shards.unwrap_or(1);

	// The hub's pod meets `restricted`; the namespace enforces it.
	let mut namespace = object("v1", "Namespace", NOTIFICATIONS_NAMESPACE, None, json!({}));
	namespace["metadata"]["labels"] = json!({
		"pod-security.kubernetes.io/enforce": "restricted",
		"pod-security.kubernetes.io/enforce-version": "v1.35"
	});
	documents.push(("00-namespaces", namespace));

	let hub = json!({"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": NOTIFICATIONS_NAMESPACE}}});
	documents.push((
		"10-policies",
		object(
			"networking.k8s.io/v1",
			"NetworkPolicy",
			"hub-ingress",
			Some(NOTIFICATIONS_NAMESPACE),
			json!({"spec": {
				"podSelector": {},
				"policyTypes": ["Ingress"],
				"ingress": [
					{
						"from": [{
							"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}},
							"podSelector": {"matchLabels": {"app.kubernetes.io/name": "traefik"}}
						}],
						"ports": [{"protocol": "TCP", "port": NOTIFICATIONS_PORT}]
					},
					{
						"from": [{"namespaceSelector": {"matchLabels": {"app.kubernetes.io/managed-by": "leptoskit-cloud"}}}],
						"ports": [{"protocol": "TCP", "port": NOTIFICATIONS_PORT}]
					}
				]
			}}),
		),
	));
	documents.push((
		"10-policies",
		object(
			"networking.k8s.io/v1",
			"NetworkPolicy",
			"notifications-hub",
			Some("database"),
			json!({"spec": {
				"podSelector": {"matchLabels": {"cnpg.io/cluster": "shared"}},
				"policyTypes": ["Ingress"],
				"ingress": [{"from": [hub.clone()], "ports": [{"protocol": "TCP", "port": 5432}]}]
			}}),
		),
	));
	documents.push((
		"10-policies",
		object(
			"networking.k8s.io/v1",
			"NetworkPolicy",
			"notifications-dns",
			Some("kube-system"),
			json!({"spec": {
				"podSelector": {"matchLabels": {"k8s-app": "kube-dns"}},
				"policyTypes": ["Ingress"],
				"ingress": [{"from": [hub], "ports": [{"protocol": "UDP", "port": 53}, {"protocol": "TCP", "port": 53}]}]
			}}),
		),
	));

	if shards == 1 {
		documents.push((
			"60-workers",
			object(
				"v1",
				"PersistentVolumeClaim",
				"hub-state",
				Some(NOTIFICATIONS_NAMESPACE),
				json!({
					"spec": {
						"accessModes": ["ReadWriteOnce"],
						"storageClassName": config.postgres.storage_class,
						"resources": {"requests": {"storage": "1Gi"}}
					}
				}),
			),
		));
	}

	// The hub runs no tenant code and needs no Kubernetes API: it holds
	// every tenant's values on the cluster in memory, so its pod gets no
	// service-account token.
	let mut pod = platform.clone();
	pull_with(config, &mut pod);
	pod["automountServiceAccountToken"] = json!(false);
	pod["securityContext"] = json!({
		"runAsNonRoot": true,
		"runAsUser": 65532,
		"runAsGroup": 65532,
		"fsGroup": 65532,
		"seccompProfile": {"type": "RuntimeDefault"}
	});
	pod["volumes"] = if shards == 1 {
		json!([
			{"name": "state", "persistentVolumeClaim": {"claimName": "hub-state"}},
			{"name": "tmp", "emptyDir": {"sizeLimit": "64Mi"}}
		])
	} else {
		json!([
			{"name": "tmp", "emptyDir": {"sizeLimit": "64Mi"}}
		])
	};

	let mut hub_env = vec![
		json!({"name": "LEPTOSKIT_CLOUD_NOTIFICATIONS_LISTEN", "value": format!("0.0.0.0:{NOTIFICATIONS_PORT}")}),
		json!({"name": "LEPTOSKIT_CLOUD_NOTIFICATIONS_URL", "value": config.control_origin}),
		json!({"name": "LEPTOSKIT_CLOUD_NOTIFICATIONS_NAME", "value": worker_name}),
		json!({"name": "LEPTOSKIT_CLOUD_NOTIFICATIONS_PAIRING_CODE", "valueFrom": {"secretKeyRef": {"name": "hub-pairing", "key": "code", "optional": true}}}),
	];

	if shards > 1 {
		hub_env.push(
			json!({"name": "LEPTOSKIT_CLOUD_NOTIFICATIONS_SHARD_COUNT", "value": shards.to_string()}),
		);
		// The hub reads its shard index from this pod's `StatefulSet`
		// ordinal, which `leptoskit-cloud-notifications` reads from the
		// pod's `POD_NAME`.
		hub_env.push(
			json!({"name": "POD_NAME", "valueFrom": {"fieldRef": {"fieldPath": "metadata.name"}}}),
		);
	}

	pod["containers"] = json!([{
		"name": "hub",
		"image": image,
		"args": ["--state", state_in(NOTIFICATIONS_STATE)],
		"ports": [{"name": "http", "containerPort": NOTIFICATIONS_PORT}],
		"env": hub_env,
		"readinessProbe": {"httpGet": {"path": "/readyz", "port": NOTIFICATIONS_PORT}, "initialDelaySeconds": 5, "periodSeconds": 10},
		"livenessProbe": {"httpGet": {"path": "/healthz", "port": NOTIFICATIONS_PORT}, "initialDelaySeconds": 15, "periodSeconds": 20},
		"volumeMounts": [
			{"name": "state", "mountPath": NOTIFICATIONS_STATE},
			{"name": "tmp", "mountPath": "/tmp"}
		],
		"resources": {
			"requests": {"cpu": "100m", "memory": "256Mi"},
			"limits": {"cpu": "2", "memory": "2Gi"}
		},
		"securityContext": {
			"allowPrivilegeEscalation": false,
			"readOnlyRootFilesystem": true,
			"capabilities": {"drop": ["ALL"]}
		}
	}]);

	if shards == 1 {
		// One replica: its state volume is `ReadWriteOnce`, and the paired key
		// is locked by the process that holds it.
		documents.push((
			"60-workers",
			object(
				"apps/v1",
				"Deployment",
				"hub",
				Some(NOTIFICATIONS_NAMESPACE),
				json!({
					"spec": {
						"replicas": 1,
						"strategy": {"type": "Recreate"},
						"selector": {"matchLabels": {"app": "leptoskit-cloud-notifications"}},
						"template": {
							"metadata": {"labels": {"app": "leptoskit-cloud-notifications"}},
							"spec": pod
						}
					}
				}),
			),
		));
	} else {
		documents.push((
			"60-workers",
			object(
				"v1",
				"Service",
				"hub-headless",
				Some(NOTIFICATIONS_NAMESPACE),
				json!({
					"spec": {
						"clusterIP": "None",
						"selector": {"app": "leptoskit-cloud-notifications"},
						"ports": [{"name": "http", "port": NOTIFICATIONS_PORT, "targetPort": NOTIFICATIONS_PORT}]
					}
				}),
			),
		));
		documents.push((
			"60-workers",
			object(
				"apps/v1",
				"StatefulSet",
				"hub",
				Some(NOTIFICATIONS_NAMESPACE),
				json!({
					"spec": {
						"serviceName": "hub-headless",
						"replicas": shards,
						"selector": {"matchLabels": {"app": "leptoskit-cloud-notifications"}},
						"template": {
							"metadata": {"labels": {"app": "leptoskit-cloud-notifications"}},
							"spec": pod
						},
						"volumeClaimTemplates": [{
							"metadata": {"name": "state"},
							"spec": {
								"accessModes": ["ReadWriteOnce"],
								"storageClassName": config.postgres.storage_class,
								"resources": {"requests": {"storage": "1Gi"}}
							}
						}]
					}
				}),
			),
		));
	}

	documents.push((
		"60-workers",
		object(
			"v1",
			"Service",
			"hub",
			Some(NOTIFICATIONS_NAMESPACE),
			json!({
				"spec": {
					"selector": {"app": "leptoskit-cloud-notifications"},
					"ports": [{"name": "http", "port": NOTIFICATIONS_PORT, "targetPort": NOTIFICATIONS_PORT}]
				}
			}),
		),
	));

	// Every shard pairs itself with this one code, so a sharded hub's code
	// is issued with as many uses as the cluster runs shards.
	let (purpose, source) = if shards == 1 {
		(
			"One-time pairing code for the notifications hub, read only while its state is unpaired; delete it once the hub has paired".to_owned(),
			"issue_pairing for the notifications role and this cluster".to_owned(),
		)
	} else {
		(
			"Pairing code for the notifications hub; it pairs one worker per shard, read only while their state is unpaired; delete it once the hub has paired".to_owned(),
			format!(
				"issue_pairing for the notifications role and this cluster, with uses = {shards}"
			),
		)
	};

	let mut required = vec![json!({
		"namespace": NOTIFICATIONS_NAMESPACE,
		"name": "hub-pairing",
		"keys": ["code"],
		"optional": true,
		"uses": shards,
		"purpose": purpose,
		"source": source,
		"createdBy": "operator"
	})];
	required.extend(pull_secret_requirement(config, NOTIFICATIONS_NAMESPACE));

	(documents, required)
}
