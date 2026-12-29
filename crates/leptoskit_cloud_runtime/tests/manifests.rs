//! The manifests a release builds, snapshot-tested, and the refusals a
//! plain cluster cannot get past.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::process::Command;
use std::process::Stdio;

use k8s_openapi::ByteString;
use k8s_openapi::api::core::v1 as core;
use leptoskit_cloud_runtime::ClusterProfile;
use leptoskit_cloud_runtime::DatabaseAccess;
use leptoskit_cloud_runtime::DedicatedDatabase;
use leptoskit_cloud_runtime::DedicatedDatabaseSize;
use leptoskit_cloud_runtime::Egress;
use leptoskit_cloud_runtime::EnvironmentRef;
use leptoskit_cloud_runtime::Image;
use leptoskit_cloud_runtime::ManifestError;
use leptoskit_cloud_runtime::NamedRef;
use leptoskit_cloud_runtime::Object;
use leptoskit_cloud_runtime::PlatformService;
use leptoskit_cloud_runtime::Policy;
use leptoskit_cloud_runtime::Probes;
use leptoskit_cloud_runtime::Process;
use leptoskit_cloud_runtime::ProcessKind;
use leptoskit_cloud_runtime::Quota;
use leptoskit_cloud_runtime::ReleaseSpec;
use leptoskit_cloud_runtime::Resources;
use leptoskit_cloud_runtime::Route;
use leptoskit_cloud_runtime::Scale;
use leptoskit_cloud_runtime::SecretValues;
use leptoskit_cloud_runtime::Tls;
use leptoskit_cloud_runtime::Volume;
use leptoskit_cloud_runtime::kubernetes::HttpAddon;
use leptoskit_cloud_runtime::kubernetes::ScaledObject;
use leptoskit_cloud_runtime::manifests;

/// The digest of the word `test`, in the form a release names.
const DIGEST: &str = "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

fn id(number: u64) -> uuid::Uuid {
	format!("00000000-0000-0000-0000-{number:012x}")
		.parse()
		.expect("a fixture id")
}

fn named(slug: &str, number: u64) -> NamedRef {
	NamedRef {
		slug: slug.to_owned(),
		id: id(number),
	}
}

fn environment() -> EnvironmentRef {
	EnvironmentRef {
		organization: named("acme", 1),
		project: named("notes", 2),
		environment: named("production", 3),
	}
}

fn image(repository: &str) -> Image {
	Image {
		repository: repository.to_owned(),
		digest: DIGEST.to_owned(),
	}
}

/// Size xs: the hobby app's share.
fn resources_xs() -> Resources {
	Resources {
		cpu_request_millis: 100,
		cpu_limit_millis: 500,
		memory_mib: 128,
	}
}

/// Size s.
fn resources_s() -> Resources {
	Resources {
		cpu_request_millis: 250,
		cpu_limit_millis: 1000,
		memory_mib: 256,
	}
}

/// Size m.
fn resources_m() -> Resources {
	Resources {
		cpu_request_millis: 500,
		cpu_limit_millis: 2000,
		memory_mib: 512,
	}
}

/// A cluster with the edge, the wildcard, and an issuer: what the cloud's
/// own clusters look like.
fn cluster() -> ClusterProfile {
	ClusterProfile {
		web_assets_public_url: None,
		ingress_class: "traefik".to_owned(),
		ingress_namespace: "kube-system".to_owned(),
		wildcard_tls_secret: Some("apps-wildcard-tls".to_owned()),
		cluster_issuer: Some("apps".to_owned()),
		dns_namespace: "kube-system".to_owned(),
		blocked_egress_cidrs: vec![
			"10.0.0.0/8".to_owned(),
			"169.254.0.0/16".to_owned(),
			"192.168.0.0/16".to_owned(),
		],
		image_pull_secret: None,
		edge_terminated_custom_domains: false,
		keda_http: Some(HttpAddon {
			namespace: "keda".to_owned(),
			interceptor_service: "keda-add-ons-http-interceptor-proxy".to_owned(),
			interceptor_port: 8080,
			scaler_service: "keda-add-ons-http-external-scaler".to_owned(),
			scaler_port: 9090,
			interceptor_labels: BTreeMap::from([
				(
					"app.kubernetes.io/component".to_owned(),
					"interceptor".to_owned(),
				),
				(
					"app.kubernetes.io/name".to_owned(),
					"http-add-on".to_owned(),
				),
			]),
		}),
		tenant_node_selector: BTreeMap::new(),
		tenant_tolerations: Vec::new(),
		tmp_size_limit_mib: leptoskit_cloud_runtime::kubernetes::DEFAULT_TMP_SIZE_LIMIT_MIB,
	}
}

/// A minimal app: size xs, sleeping when idle, the shared wildcard
/// certificate, KEDA's HTTP add-on on the cluster.
fn minimal_sleeping_app() -> (ReleaseSpec, ClusterProfile, SecretValues) {
	let spec = ReleaseSpec {
		web_assets: None,
		platform: Vec::new(),
		database: None,
		environment: environment(),
		deployment: 1,
		processes: vec![Process {
			name: "app".to_owned(),
			kind: ProcessKind::App,
			image: image("ghcr.io/acme/notes"),
			command: vec!["/app/server".to_owned()],
			args: vec![],
			port: 8080,
			probes: Probes {
				ready: "/readyz".to_owned(),
				live: "/healthz".to_owned(),
			},
			env: BTreeMap::from([("RUST_LOG".to_owned(), "info".to_owned())]),
			secret_env: BTreeMap::new(),
			resources: resources_xs(),
			scale: Scale {
				min: 0,
				max: 1,
				sleep: true,
			},
			volumes: vec![],
		}],
		routes: vec![Route {
			hostname: "notes.leptoskit.app".to_owned(),
			path_prefix: "/".to_owned(),
			process: "app".to_owned(),
			strip_cookies: false,
			tls: Tls::Wildcard,
		}],
		policy: Policy {
			runtime_class: Some("gvisor".to_owned()),
			confidential: None,
			egress: Egress::Internet,
			egress_allowlist: Vec::new(),
			quota: Quota {
				cpu_millis: 1000,
				memory_mib: 256,
				pods: 2,
				storage_gib: 1,
			},
			database: None,
		},
	};
	(spec, cluster(), SecretValues::default())
}

/// An always-on app with two services: a public search service on a custom
/// domain cert-manager issues for, and a private file service with a
/// volume. The app autoscales from two to five.
fn app_with_services() -> (ReleaseSpec, ClusterProfile, SecretValues) {
	let spec = ReleaseSpec {
		web_assets: None,
		platform: Vec::new(),
		database: None,
		environment: environment(),
		deployment: 2,
		processes: vec![
			Process {
				name: "app".to_owned(),
				kind: ProcessKind::App,
				image: image("ghcr.io/acme/notes"),
				command: vec!["/app/server".to_owned()],
				args: vec![],
				port: 8080,
				probes: Probes {
					ready: "/readyz".to_owned(),
					live: "/healthz".to_owned(),
				},
				env: BTreeMap::new(),
				secret_env: BTreeMap::new(),
				resources: resources_s(),
				scale: Scale {
					min: 2,
					max: 5,
					sleep: false,
				},
				volumes: vec![],
			},
			Process {
				name: "search".to_owned(),
				kind: ProcessKind::Service,
				image: image("ghcr.io/acme/search"),
				command: vec!["/app/services/search".to_owned()],
				args: vec!["--port".to_owned(), "3110".to_owned()],
				port: 3110,
				probes: Probes {
					ready: "/readyz".to_owned(),
					live: "/healthz".to_owned(),
				},
				env: BTreeMap::from([("SEARCH_MODE".to_owned(), "full".to_owned())]),
				secret_env: BTreeMap::from([(
					"SEARCH_TOKEN".to_owned(),
					"search-token".to_owned(),
				)]),
				resources: resources_m(),
				scale: Scale {
					min: 1,
					max: 2,
					sleep: false,
				},
				volumes: vec![],
			},
			Process {
				name: "files".to_owned(),
				kind: ProcessKind::Service,
				image: image("ghcr.io/acme/files"),
				command: vec!["/app/services/files".to_owned()],
				args: vec![],
				port: 3111,
				probes: Probes {
					ready: "/readyz".to_owned(),
					live: "/healthz".to_owned(),
				},
				env: BTreeMap::new(),
				secret_env: BTreeMap::new(),
				resources: resources_m(),
				scale: Scale {
					min: 1,
					max: 1,
					sleep: false,
				},
				volumes: vec![Volume {
					name: "data".to_owned(),
					mount_path: "/srv/files".to_owned(),
					size_gib: 5,
				}],
			},
		],
		routes: vec![
			Route {
				hostname: "notes.acme.dev".to_owned(),
				path_prefix: "/".to_owned(),
				process: "app".to_owned(),
				strip_cookies: false,
				tls: Tls::Wildcard,
			},
			Route {
				hostname: "notes.acme.dev".to_owned(),
				path_prefix: "/docs".to_owned(),
				process: "app".to_owned(),
				strip_cookies: false,
				tls: Tls::Wildcard,
			},
			Route {
				hostname: "search.acme.dev".to_owned(),
				path_prefix: "/_leptoskit/services/search/".to_owned(),
				process: "search".to_owned(),
				strip_cookies: false,
				tls: Tls::Issued,
			},
		],
		policy: Policy {
			runtime_class: Some("gvisor".to_owned()),
			confidential: None,
			egress: Egress::Internet,
			egress_allowlist: Vec::new(),
			quota: Quota {
				cpu_millis: 14000,
				memory_mib: 4096,
				pods: 12,
				storage_gib: 10,
			},
			database: Some(DatabaseAccess {
				namespace: "database".to_owned(),
				port: 5432,
				pooler_port: None,
			}),
		},
	};
	let secrets = SecretValues::new(BTreeMap::from([(
		"search-token".to_owned(),
		"hunter2-the-value".to_owned(),
	)]));
	(spec, cluster(), secrets)
}

/// The whole release as one multi-document YAML string, exactly as an
/// apply would read it.
fn as_yaml(objects: &[Object]) -> String {
	let mut out = String::new();

	for (index, object) in objects.iter().enumerate() {
		if index > 0 {
			out.push_str("---\n");
		}

		out.push_str(&object.to_yaml().expect("the fixture serializes"));
	}

	out
}

fn build(spec: &ReleaseSpec, cluster: &ClusterProfile, secrets: &SecretValues) -> Vec<Object> {
	manifests(spec, cluster, secrets).expect("the fixture manifests")
}

#[test]
fn a_minimal_sleeping_app() {
	let (spec, cluster, secrets) = minimal_sleeping_app();
	let objects = build(&spec, &cluster, &secrets);

	let kinds: Vec<&str> = objects.iter().map(Object::kind).collect();
	assert_eq!(
		kinds,
		vec![
			"Namespace",
			"ResourceQuota",
			"LimitRange",
			"NetworkPolicy",
			"NetworkPolicy",
			"NetworkPolicy",
			"NetworkPolicy",
			"NetworkPolicy",
			"ServiceAccount",
			"Deployment",
			"Service",
			"Service",
			"InterceptorRoute",
			"ScaledObject",
			"Ingress",
		]
	);
	insta::assert_snapshot!(as_yaml(&objects));
}

/// The login a release's images are pulled with is one Secret of its
/// namespace, which its pods name beside the cluster's own.
#[test]
fn images_that_need_a_login_are_pulled_with_it() {
	let (mut spec, mut cluster, secrets) = minimal_sleeping_app();
	spec.processes[0].image = image("cloud.example.test/org/project");
	cluster.image_pull_secret = Some("mirror".to_owned());
	let secrets = secrets.with_image_pull("cloud.example.test", "org/project", "lki_the-password");
	assert!(!format!("{secrets:?}").contains("lki_the-password"));

	let objects = build(&spec, &cluster, &secrets);
	let logins: Vec<&core::Secret> = objects
		.iter()
		.filter_map(|object| match object {
			Object::Secret(secret) => Some(secret),
			_ => None,
		})
		.collect();
	let [login] = logins[..] else {
		panic!("{logins:?}");
	};

	assert_eq!(login.metadata.name.as_deref(), Some("image-pull"));
	assert_eq!(
		login.type_.as_deref(),
		Some("kubernetes.io/dockerconfigjson")
	);
	let data = login.data.as_ref().expect("data");
	let config: serde_json::Value =
		serde_json::from_slice(&data[".dockerconfigjson"].0).expect("JSON");
	assert_eq!(
		config,
		serde_json::json!({
			"auths": {
				"cloud.example.test": {
					"username": "org/project",
					"password": "lki_the-password",
				},
			},
		})
	);

	let pods: Vec<Vec<&str>> = objects
		.iter()
		.filter_map(|object| match object {
			Object::Deployment(deployment) => deployment.spec.as_ref(),
			_ => None,
		})
		.map(|deployment| {
			let pod = deployment.template.spec.as_ref().expect("a pod");
			pod.image_pull_secrets
				.iter()
				.flatten()
				.map(|secret| secret.name.as_str())
				.collect()
		})
		.collect();
	assert_eq!(pods, [["mirror", "image-pull"]]);
}

#[test]
fn one_xs_app_has_room_for_its_rolling_surge() {
	let (mut spec, cluster, secrets) = minimal_sleeping_app();
	spec.processes[0].scale.min = 1;
	spec.processes[0].scale.sleep = false;
	spec.policy.quota = Quota::for_processes(&spec.processes);
	let objects = build(&spec, &cluster, &secrets);
	let quota = objects
		.iter()
		.find_map(|object| match object {
			Object::ResourceQuota(quota) => quota.spec.as_ref()?.hard.as_ref(),
			_ => None,
		})
		.expect("quota");
	assert_eq!(quota["pods"].0, "2");
	assert_eq!(quota["limits.cpu"].0, "1000m");

	assert_eq!(quota["limits.memory"].0, "256Mi");
	let deployment = objects
		.iter()
		.find_map(|object| match object {
			Object::Deployment(deployment) => deployment.spec.as_ref(),
			_ => None,
		})
		.expect("deployment");
	let rolling = deployment
		.strategy
		.as_ref()
		.and_then(|strategy| strategy.rolling_update.as_ref())
		.expect("rolling update");
	assert_eq!(
		rolling.max_surge,
		Some(k8s_openapi::apimachinery::pkg::util::intstr::IntOrString::Int(1))
	);
}

#[test]
fn every_process_may_migrate_or_restore_before_liveness_checks() {
	let (spec, cluster, secrets) = app_with_services();
	let mut volumes = 0;

	for object in build(&spec, &cluster, &secrets) {
		let Object::Deployment(deployment) = object else {
			continue;
		};
		let pod = deployment
			.spec
			.expect("deployment")
			.template
			.spec
			.expect("pod");
		let security = pod.security_context.expect("pod security");
		let container = &pod.containers[0];

		let probe = container.startup_probe.as_ref().expect("startup probe");
		assert_eq!(probe.failure_threshold, Some(300));
		assert_eq!(probe.period_seconds, Some(1));
		assert_eq!(
			probe.http_get,
			container
				.liveness_probe
				.as_ref()
				.expect("liveness")
				.http_get
		);

		if deployment.metadata.name.as_deref() == Some("files") {
			volumes += 1;
			assert_eq!(security.fs_group, Some(1000));
		} else {
			assert_eq!(security.fs_group, None);
		}
	}

	assert_eq!(volumes, 1);
}

#[test]
fn an_app_with_services() {
	let (spec, cluster, secrets) = app_with_services();
	let objects = build(&spec, &cluster, &secrets);
	assert_eq!(
		objects
			.iter()
			.filter(|o| o.kind() == "NetworkPolicy")
			.count(),
		// The seven every release has with a database and the internet, and
		// the ACME solver's, for the custom domain's issued certificate.
		8
	);
	assert_eq!(
		objects.iter().filter(|o| o.kind() == "Deployment").count(),
		3
	);
	assert_eq!(
		objects
			.iter()
			.filter(|o| o.kind() == "HorizontalPodAutoscaler")
			.count(),
		2
	);
	assert_eq!(objects.iter().filter(|o| o.kind() == "Ingress").count(), 2);
	insta::assert_snapshot!(as_yaml(&objects));
}

#[test]
fn the_refusals() {
	let (spec, mut cluster, secrets) = minimal_sleeping_app();

	// Sleep on a cluster without the HTTP add-on.
	cluster.keda_http = None;
	let error = manifests(&spec, &cluster, &secrets).expect_err("no add-on");

	assert!(matches!(error, ManifestError::SleepWithoutScaler { ref process } if process == "app"));
	assert!(error.to_string().contains("cannot sleep"), "{}", error);

	// Cookies the plain Ingress cannot strip.
	let (spec, cluster, secrets) = minimal_sleeping_app();
	let mut stripped = spec.clone();
	stripped.routes[0].strip_cookies = true;
	let error = manifests(&stripped, &cluster, &secrets).expect_err("strips cookies");
	assert!(
		matches!(error, ManifestError::StripCookies { .. }),
		"{error}"
	);
	assert!(error.to_string().contains("Ingress"), "{}", error);

	// A secret key with no value.
	let mut missing = spec.clone();
	missing.processes[0]
		.secret_env
		.insert("DATABASE_URL".to_owned(), "db-url".to_owned());
	let error = manifests(&missing, &cluster, &secrets).expect_err("no value");
	assert!(
		matches!(error, ManifestError::MissingSecret { ref key, .. } if key == "db-url"),
		"{error}"
	);

	// A custom domain with no issuer on the cluster.
	let mut no_issuer = cluster.clone();
	no_issuer.cluster_issuer = None;
	let mut issued = spec.clone();
	issued.routes[0].tls = Tls::Issued;
	let error = manifests(&issued, &no_issuer, &secrets).expect_err("no issuer");
	assert!(matches!(error, ManifestError::NoIssuer { .. }), "{error}");

	// The wildcard with no wildcard secret.
	let mut no_wildcard = cluster.clone();
	no_wildcard.wildcard_tls_secret = None;
	let error = manifests(&spec, &no_wildcard, &secrets).expect_err("no wildcard");
	assert!(
		matches!(error, ManifestError::NoWildcardSecret { .. }),
		"{error}"
	);

	// One host asked for both kinds of certificate.
	let mut mixed = spec.clone();
	mixed.routes.push(Route {
		hostname: "notes.leptoskit.app".to_owned(),
		path_prefix: "/docs".to_owned(),
		process: "app".to_owned(),
		strip_cookies: false,
		tls: Tls::Issued,
	});
	let error = manifests(&mixed, &cluster, &secrets).expect_err("mixed tls");
	assert!(matches!(error, ManifestError::MixedTls { .. }), "{error}");

	// An invalid spec is refused before any object is built.
	let mut invalid = spec;
	invalid.processes[0].port = 0;
	let error = manifests(&invalid, &cluster, &secrets).expect_err("invalid");
	assert!(matches!(error, ManifestError::Invalid(_)), "{error}");
}

/// A handful of generated specs, each built twice: the bytes agree, the
/// namespacing is right, the pods are hardened, and no secret value leaves
/// the Secret's data.
#[test]
fn every_spec_builds_the_same_manifests_the_same_way() {
	let cases: Vec<(
		String,
		ReleaseSpec,
		ClusterProfile,
		SecretValues,
		Vec<String>,
	)> = vec![
		{
			let (spec, cluster, secrets) = minimal_sleeping_app();
			("sleeping".to_owned(), spec, cluster, secrets, vec![])
		},
		{
			let (spec, cluster, secrets) = app_with_services();
			(
				"services".to_owned(),
				spec,
				cluster,
				secrets,
				vec!["hunter2-the-value".to_owned()],
			)
		},
		{
			// No routes, no internet, a database, one fixed replica.
			let (mut spec, cluster, secrets) = minimal_sleeping_app();
			spec.routes.clear();
			spec.processes[0].scale = Scale {
				min: 1,
				max: 1,
				sleep: false,
			};
			spec.policy.egress = Egress::None;
			spec.policy.database = Some(DatabaseAccess {
				namespace: "database".to_owned(),
				port: 5432,
				pooler_port: None,
			});
			spec.policy.quota = Quota::for_processes(&spec.processes);
			("private".to_owned(), spec, cluster, secrets, vec![])
		},
		{
			// A secret, a volume mounted where the temporary one would go,
			// an issued certificate, and no add-on to sleep with.
			let (mut spec, mut cluster, _) = minimal_sleeping_app();
			spec.processes[0].secret_env =
				BTreeMap::from([("DATABASE_URL".to_owned(), "db-url".to_owned())]);
			spec.processes[0].volumes = vec![Volume {
				name: "data".to_owned(),
				mount_path: "/tmp".to_owned(),
				size_gib: 1,
			}];
			spec.processes[0].scale = Scale {
				min: 1,
				max: 1,
				sleep: false,
			};
			spec.routes[0].tls = Tls::Issued;
			cluster.keda_http = None;
			spec.policy.quota = Quota {
				cpu_millis: 500,
				memory_mib: 128,
				pods: 2,
				storage_gib: 2,
			};
			let secrets = SecretValues::new(BTreeMap::from([(
				"db-url".to_owned(),
				"postgres://test:test@db/test".to_owned(),
			)]));
			(
				"stateful".to_owned(),
				spec,
				cluster,
				secrets,
				vec!["postgres://test:test@db/test".to_owned()],
			)
		},
	];

	for (name, spec, cluster, secrets, values) in cases {
		let first = build(&spec, &cluster, &secrets);
		let second = build(&spec, &cluster, &secrets);
		assert_eq!(
			as_yaml(&first),
			as_yaml(&second),
			"{name} builds the same bytes twice"
		);

		let namespace = spec.environment.namespace();

		for object in &first {
			if object.kind() == "Namespace" {
				assert_eq!(object.name(), Some(namespace.as_str()), "{name}");
				assert_eq!(object.namespace(), None, "{name}");
			} else {
				assert_eq!(
					object.namespace(),
					Some(namespace.as_str()),
					"{name}: {}",
					object.kind()
				);
			}
		}

		assert!(pods_are_hardened(&first), "{name}: a pod is not hardened");

		assert_secrets_stay_in_data(&first, &values, &secrets, &name);
	}
}

fn pods_are_hardened(objects: &[Object]) -> bool {
	objects.iter().all(|object| match object {
		Object::Deployment(deployment) => deployment
			.spec
			.as_ref()
			.map(|spec| &spec.template)
			.and_then(|template| template.spec.as_ref())
			.is_some_and(pod_is_hardened),
		_ => true,
	})
}

fn pod_is_hardened(pod: &core::PodSpec) -> bool {
	let pod_hardened = pod.security_context.as_ref().is_some_and(|security| {
		security.run_as_non_root == Some(true)
			&& security
				.seccomp_profile
				.as_ref()
				.is_some_and(|profile| profile.type_ == "RuntimeDefault")
	});
	let containers_hardened = pod.containers.iter().all(container_security_is_hardened);
	pod_hardened && containers_hardened && pod.automount_service_account_token == Some(false)
}

fn container_security_is_hardened(container: &core::Container) -> bool {
	let Some(context) = container.security_context.as_ref() else {
		return false;
	};
	let drops_all = context
		.capabilities
		.as_ref()
		.and_then(|capabilities| capabilities.drop.as_ref())
		.is_some_and(|drop| drop.iter().any(|capability| capability == "ALL"));
	context.allow_privilege_escalation == Some(false)
		&& context.read_only_root_filesystem == Some(true)
		&& drops_all
}

fn assert_secrets_stay_in_data(
	objects: &[Object],
	values: &[String],
	secrets: &SecretValues,
	name: &str,
) {
	let printed = format!("{secrets:?}");

	for value in values {
		assert!(
			!printed.contains(value.as_str()),
			"{name}: Debug prints a value"
		);
	}

	for object in objects {
		let yaml = as_yaml(std::slice::from_ref(object));

		for value in values {
			assert!(
				!yaml.contains(value.as_str()),
				"{name}: {} carries a secret value",
				object.kind()
			);
		}

		if let Object::Secret(secret) = object {
			let data = secret.data.as_ref().expect("the secret has data");

			for value in values {
				assert!(
					data.values()
						.any(|ByteString(bytes)| bytes.as_slice() == value.as_bytes()),
					"{name}: the secret's data is missing the value"
				);
			}
		}
	}
}

/// A sleeping process's scaled object names the hosts that wake it.
#[test]
fn the_sleeper_wakes_on_its_routes() {
	let (spec, cluster, secrets) = minimal_sleeping_app();
	let objects = build(&spec, &cluster, &secrets);
	let keda = objects
		.iter()
		.find_map(|object| match object {
			Object::ScaledObject(ScaledObject { spec: scaled, .. }) => Some(scaled),
			_ => None,
		})
		.expect("the sleeper scales from zero");
	assert_eq!(keda.replicas_min, 0);
	assert_eq!(keda.replicas_max, 1);
	let trigger = &keda.triggers[0];
	assert_eq!(
		trigger.metadata.get("interceptorRoute").map(String::as_str),
		Some("app")
	);
	assert_eq!(trigger.kind, "external-push");

	let route = objects
		.iter()
		.find_map(|object| match object {
			Object::InterceptorRoute(route) => Some(route),
			_ => None,
		})
		.unwrap();
	assert_eq!(route.api_version, "http.keda.sh/v1beta1");
	assert_eq!(route.spec.target.service, "app");
	assert_eq!(route.spec.target.port, 80);
	assert_eq!(route.spec.rules[0].hosts, ["notes.leptoskit.app"]);
	assert_eq!(route.spec.rules[0].paths[0].value, "/");
	let ingress = objects
		.iter()
		.find_map(|object| match object {
			Object::Ingress(ingress) => ingress.spec.as_ref(),
			_ => None,
		})
		.unwrap();
	let backend = ingress.rules.as_ref().unwrap()[0]
		.http
		.as_ref()
		.unwrap()
		.paths[0]
		.backend
		.service
		.as_ref()
		.unwrap();

	assert_eq!(backend.name, "http-interceptor");
	assert_eq!(backend.port.as_ref().unwrap().number, Some(8080));
	let external = objects
		.iter()
		.find_map(|object| match object {
			Object::Service(service)
				if service.metadata.name.as_deref() == Some("http-interceptor") =>
			{
				service.spec.as_ref()
			}
			_ => None,
		})
		.unwrap();
	assert_eq!(external.type_.as_deref(), Some("ExternalName"));
	assert_eq!(
		external.external_name.as_deref(),
		Some("keda-add-ons-http-interceptor-proxy.keda.svc.cluster.local")
	);
	let policy = objects
		.iter()
		.find_map(|object| match object {
			Object::NetworkPolicy(policy)
				if policy.metadata.name.as_deref() == Some("allow-from-ingress-app") =>
			{
				policy.spec.as_ref()
			}
			_ => None,
		})
		.unwrap();
	let peers = policy.ingress.as_ref().unwrap()[0].from.as_ref().unwrap();
	assert_eq!(peers.len(), 1);
	assert_eq!(
		peers[0]
			.namespace_selector
			.as_ref()
			.unwrap()
			.match_labels
			.as_ref()
			.unwrap()["kubernetes.io/metadata.name"],
		"keda"
	);
	assert_eq!(
		peers[0]
			.pod_selector
			.as_ref()
			.unwrap()
			.match_labels
			.as_ref()
			.unwrap()["app.kubernetes.io/component"],
		"interceptor"
	);
}

#[test]
fn secret_changes_only_roll_processes_that_use_them() {
	let (spec, cluster, secrets) = app_with_services();
	let before = build(&spec, &cluster, &secrets);
	let changed = SecretValues::new(BTreeMap::from([(
		"search-token".to_owned(),
		"changed-secret".to_owned(),
	)]));
	let after = build(&spec, &cluster, &changed);

	for name in ["app", "search", "files"] {
		let template = |objects: &[Object]| {
			objects
				.iter()
				.find_map(|object| match object {
					Object::Deployment(deployment)
						if deployment.metadata.name.as_deref() == Some(name) =>
					{
						Some(deployment.spec.as_ref().unwrap().template.clone())
					}
					_ => None,
				})
				.unwrap()
		};

		assert_eq!(template(&before) == template(&after), name != "search");
	}
}

#[test]
fn platform_defaults_validate_and_use_the_controller_certificate() {
	let profile = ClusterProfile::platform_defaults();
	profile.validate().unwrap();
	let (spec, _, secrets) = minimal_sleeping_app();

	for object in build(&spec, &profile, &secrets) {
		if let Object::Ingress(ingress) = object {
			let spec = ingress.spec.unwrap();
			assert_eq!(spec.ingress_class_name.as_deref(), Some("traefik"));
			assert_eq!(spec.tls.unwrap()[0].secret_name, None);
		}
	}

	assert!(ClusterProfile::default().validate().is_err());
	let mut invalid = profile;
	invalid.keda_http.as_mut().unwrap().interceptor_port = 0;
	assert!(invalid.validate().is_err());
	let mut zero_tmp = ClusterProfile::platform_defaults();
	zero_tmp.tmp_size_limit_mib = 0;
	assert!(zero_tmp.validate().is_err());
}

#[test]
fn edge_terminated_custom_domains_skip_cert_manager_issuer() {
	let (mut spec, mut profile, secrets) = minimal_sleeping_app();
	spec.routes[0].hostname = "shop.example.com".to_owned();
	spec.routes[0].tls = Tls::Issued;
	profile.cluster_issuer = None;
	profile.edge_terminated_custom_domains = true;
	let objects = build(&spec, &profile, &secrets);
	let ingress = objects
		.iter()
		.find_map(|object| match object {
			Object::Ingress(ingress) => Some(ingress),
			_ => None,
		})
		.expect("ingress present");
	assert!(ingress.metadata.annotations.is_none());

	let tls = ingress.spec.as_ref().unwrap().tls.as_ref().unwrap();
	assert_eq!(tls[0].secret_name, None);
	assert_eq!(
		tls[0].hosts.as_deref(),
		Some(&["shop.example.com".to_owned()][..])
	);
}

#[test]
fn tenant_placement_tmp_limit_and_profile_json_round_trip() {
	let (spec, mut profile, secrets) = minimal_sleeping_app();
	profile
		.tenant_node_selector
		.insert("leptoskit.dev/pool".to_owned(), "tenant".to_owned());
	profile
		.tenant_tolerations
		.push(leptoskit_cloud_runtime::TolerationSpec {
			key: "leptoskit.dev/pool".to_owned(),
			operator: "Equal".to_owned(),
			value: Some("tenant".to_owned()),
			effect: "PreferNoSchedule".to_owned(),
		});
	profile.tmp_size_limit_mib = 256;
	let encoded = serde_json::to_string(&profile).expect("profile serializes");
	let decoded: ClusterProfile = serde_json::from_str(&encoded).expect("profile deserializes");
	assert_eq!(decoded, profile);

	let objects = build(&spec, &decoded, &secrets);
	let deployment = objects
		.iter()
		.find_map(|object| match object {
			Object::Deployment(deployment) => Some(deployment),
			_ => None,
		})
		.expect("deployment present");
	let pod_spec = deployment
		.spec
		.as_ref()
		.unwrap()
		.template
		.spec
		.as_ref()
		.unwrap();
	assert_eq!(
		pod_spec
			.node_selector
			.as_ref()
			.unwrap()
			.get("leptoskit.dev/pool")
			.map(String::as_str),
		Some("tenant")
	);
	assert_eq!(pod_spec.tolerations.as_ref().unwrap().len(), 1);
	let tmp_vol = pod_spec
		.volumes
		.as_ref()
		.unwrap()
		.iter()
		.find(|v| v.name == "tmp")
		.unwrap();
	assert_eq!(
		tmp_vol
			.empty_dir
			.as_ref()
			.unwrap()
			.size_limit
			.as_ref()
			.unwrap()
			.0,
		"256Mi"
	);
	let (vap, binding) = leptoskit_cloud_runtime::kubernetes::worker_admission_policy(
		"kube-system",
		"leptoskit-cloud-worker",
	);

	assert_eq!(
		vap.metadata.name.as_deref(),
		Some("leptoskit-cloud-worker-scope")
	);
	assert_eq!(binding.spec.policy_name, "leptoskit-cloud-worker-scope");
	let spec = vap.spec.expect("vap spec");
	assert_eq!(spec.failure_policy.as_deref(), Some("Fail"));
	let conditions = spec.match_conditions.expect("matchConditions");
	assert_eq!(conditions.len(), 1);
	assert!(
		conditions[0]
			.expression
			.contains("system:serviceaccount:kube-system:leptoskit-cloud-worker")
	);
	let rules = spec
		.match_constraints
		.expect("matchConstraints")
		.resource_rules
		.expect("resourceRules");

	assert_eq!(rules[0].resources.as_deref(), Some(&["*/*".to_owned()][..]));
	let validations = spec.validations.expect("validations");
	assert_eq!(validations.len(), 2);
	assert!(validations[0].expression.contains("^lk-[0-9a-f]{20}$"));
	assert!(
		validations[1]
			.expression
			.contains("pod-security.kubernetes.io/enforce")
			&& validations[1]
				.expression
				.contains("app.kubernetes.io/managed-by")
	);
}

/// The cluster's notifications hub, as a release that uses it names it.
fn hub() -> PlatformService {
	PlatformService {
		name: "notifications".to_owned(),
		namespace: "leptoskit-notifications".to_owned(),
		host: "hub.leptoskit-notifications.svc.cluster.local".to_owned(),
		port: 8080,
	}
}

#[test]
fn a_route_to_a_platform_service_crosses_one_bridge() {
	let (mut spec, profile, secrets) = minimal_sleeping_app();
	spec.platform.push(hub());
	let hostname = spec.routes[0].hostname.clone();
	spec.routes.push(Route {
		hostname: hostname.clone(),
		path_prefix: "/_leptoskit/services/notifications/".to_owned(),
		process: "notifications".to_owned(),
		tls: Tls::Wildcard,
		strip_cookies: false,
	});
	let objects = build(&spec, &profile, &secrets);

	// The bridge: an ExternalName Service in the environment's own
	// namespace, on the hub's port.
	let bridge = objects
		.iter()
		.find_map(|object| match object {
			Object::Service(service)
				if service.metadata.name.as_deref() == Some("notifications") =>
			{
				Some(service)
			}
			_ => None,
		})
		.expect("a bridge to the hub");
	let bridge_spec = bridge.spec.as_ref().expect("a spec");
	assert_eq!(bridge_spec.type_.as_deref(), Some("ExternalName"));
	assert_eq!(
		bridge_spec.external_name.as_deref(),
		Some("hub.leptoskit-notifications.svc.cluster.local")
	);
	assert_eq!(bridge_spec.ports.as_ref().expect("a port")[0].port, 8080);
	assert_eq!(
		bridge.metadata.namespace.as_deref(),
		Some(spec.environment.namespace().as_str())
	);

	// The door: egress to the hub's namespace on its port, and nothing else
	// of it.
	let door = objects
		.iter()
		.find_map(|object| match object {
			Object::NetworkPolicy(policy)
				if policy.metadata.name.as_deref() == Some("allow-platform-notifications") =>
			{
				Some(policy)
			}
			_ => None,
		})
		.expect("a door to the hub");
	let door_spec = door.spec.as_ref().expect("a spec");
	assert_eq!(
		door_spec.policy_types.as_deref(),
		Some(&["Egress".to_owned()][..])
	);
	let rule = &door_spec.egress.as_ref().expect("egress")[0];
	let port = &rule.ports.as_ref().expect("ports")[0];
	assert_eq!(
		port.port,
		Some(k8s_openapi::apimachinery::pkg::util::intstr::IntOrString::Int(8080))
	);
	let peer = &rule.to.as_ref().expect("a peer")[0];
	assert!(
		format!("{peer:?}").contains("leptoskit-notifications"),
		"{peer:?}"
	);

	// The route: the app's hostname sends the service's prefix across the
	// bridge, on the hub's port, and everything else to the app as before.
	let ingress = objects
		.iter()
		.find_map(|object| match object {
			Object::Ingress(ingress) if ingress.metadata.name.as_deref() == Some(&hostname) => {
				Some(ingress)
			}

			_ => None,
		})
		.expect("the hostname's Ingress");
	let paths = &ingress.spec.as_ref().unwrap().rules.as_ref().unwrap()[0]
		.http
		.as_ref()
		.unwrap()
		.paths;
	let notifications = paths
		.iter()
		.find(|path| path.path.as_deref() == Some("/_leptoskit/services/notifications/"))
		.expect("the notifications path");
	let backend = notifications.backend.service.as_ref().unwrap();
	assert_eq!(backend.name, "notifications");
	assert_eq!(backend.port.as_ref().unwrap().number, Some(8080));
	assert!(
		paths.iter().any(|path| path.path.as_deref() == Some("/")),
		"the app keeps its own route"
	);
}

#[test]
fn a_release_without_platform_services_reads_and_writes_as_before() {
	let (spec, ..) = minimal_sleeping_app();
	let json = serde_json::to_value(&spec).expect("a spec serializes");
	assert!(json.get("platform").is_none(), "{json}");
	let back: ReleaseSpec = serde_json::from_value(json).expect("an old spec reads");
	assert_eq!(back.platform, Vec::new());
}

#[test]
fn cert_manager_issued_route_emits_acme_http01_solver_policy() {
	let (mut spec, mut profile, secrets) = minimal_sleeping_app();
	profile.edge_terminated_custom_domains = false;
	profile.cluster_issuer = Some("apps-http01".to_owned());
	spec.routes.push(Route {
		hostname: "shop.example.com".to_owned(),
		path_prefix: "/".to_owned(),
		process: "app".to_owned(),
		tls: Tls::Issued,
		strip_cookies: false,
	});
	let objects = build(&spec, &profile, &secrets);
	let solver = objects
		.iter()
		.find_map(|object| match object {
			Object::NetworkPolicy(policy)
				if policy.metadata.name.as_deref() == Some("allow-acme-http01-solver") =>
			{
				Some(policy)
			}
			_ => None,
		})
		.expect("HTTP-01 solver policy emitted for cert-manager Issued routes");
	let labels = solver
		.spec
		.as_ref()
		.unwrap()
		.pod_selector
		.as_ref()
		.unwrap()
		.match_labels
		.as_ref()
		.unwrap();
	assert_eq!(
		labels
			.get("acme.cert-manager.io/http01-solver")
			.map(String::as_str),
		Some("true")
	);
}

#[test]
fn cluster_profile_validation_rejects_invalid_tolerations_selectors_and_names() {
	let mut bad_toleration = ClusterProfile::platform_defaults();
	bad_toleration
		.tenant_tolerations
		.push(leptoskit_cloud_runtime::TolerationSpec {
			key: "leptoskit.dev/pool".to_owned(),
			operator: "Exists".to_owned(),
			value: Some("tenant".to_owned()),
			effect: "NoSchedule".to_owned(),
		});
	assert!(bad_toleration.validate().is_err());

	let mut bad_operator = ClusterProfile::platform_defaults();
	bad_operator
		.tenant_tolerations
		.push(leptoskit_cloud_runtime::TolerationSpec {
			key: "leptoskit.dev/pool".to_owned(),
			operator: "Bogus".to_owned(),
			value: None,
			effect: "NoSchedule".to_owned(),
		});
	assert!(bad_operator.validate().is_err());

	let mut bad_selector = ClusterProfile::platform_defaults();
	bad_selector
		.tenant_node_selector
		.insert("invalid key with spaces".to_owned(), "tenant".to_owned());
	assert!(bad_selector.validate().is_err());

	let mut bad_issuer = ClusterProfile::platform_defaults();
	bad_issuer.cluster_issuer = Some("INVALID_ISSUER".to_owned());
	assert!(bad_issuer.validate().is_err());
}

/// Where a `kubectl` is installed, the snapshots are real Kubernetes. Run
/// with `cargo nextest run --ignored` on a machine that has one.
#[test]
#[ignore = "only where kubectl is installed"]
fn the_manifests_pass_kubectl_dry_run() {
	let Ok(_) = Command::new("kubectl")
		.arg("version")
		.arg("--client")
		.output()
	else {
		return;
	};
	let cases = [
		to_yaml_of(minimal_sleeping_app()),
		to_yaml_of(app_with_services()),
	];

	for yaml in cases {
		let mut child = Command::new("kubectl")
			.args(["apply", "--dry-run=client", "-f", "-"])
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.spawn()
			.expect("kubectl spawns");
		child
			.stdin
			.as_mut()
			.expect("stdin is piped")
			.write_all(yaml.as_bytes())
			.expect("kubectl reads stdin");
		let result = child.wait_with_output().expect("kubectl finishes");

		assert!(
			result.status.success(),
			"kubectl refused the manifests:\n{}",
			String::from_utf8_lossy(&result.stderr)
		);
	}
}

fn to_yaml_of((spec, cluster, secrets): (ReleaseSpec, ClusterProfile, SecretValues)) -> String {
	as_yaml(&build(&spec, &cluster, &secrets))
}

#[test]
fn an_app_with_a_dedicated_database_renders_cnpg_cluster_pooler_and_policy() {
	let (mut spec, cluster, _) = minimal_sleeping_app();
	spec.deployment = 3;
	spec.processes[0].scale = Scale {
		min: 1,
		max: 2,
		sleep: false,
	};
	spec.processes[0].secret_env =
		BTreeMap::from([("DATABASE_URL".to_owned(), "DATABASE_URL".to_owned())]);
	let db = DedicatedDatabase {
		size: DedicatedDatabaseSize::M,
		name: "env_00000000000000000000000000000003".to_owned(),
		storage_gib: 50,
		cpu_millis: 2000,
		memory_mib: 4096,
		instances: 2,
		max_connections: 400,
		storage_class: Some("local-path".to_owned()),
		backup_bucket: Some(
			"s3://example-backups/eu/launch/env_00000000000000000000000000000003".to_owned(),
		),
		secret_key: "LEPTOSKIT_DB_PASSWORD".to_owned(),
	};
	spec.policy.quota = Quota::for_release(&spec.processes, Some(&db));
	spec.database = Some(db);

	// Missing dedicated DB password secret fails before rendering.
	let missing = manifests(
		&spec,
		&cluster,
		&SecretValues::new(BTreeMap::from([(
			"DATABASE_URL".to_owned(),
			"postgres://env_00000000000000000000000000000003:pw@db-pooler:5432/\
			 env_00000000000000000000000000000003?sslmode=require"
				.to_owned(),
		)])),
	)
	.expect_err("missing db secret key must fail");
	assert!(matches!(
		missing,
		ManifestError::MissingSecret { key, .. } if key == "LEPTOSKIT_DB_PASSWORD"
	));

	let secrets = SecretValues::new(BTreeMap::from([
		(
			"DATABASE_URL".to_owned(),
			"postgres://env_00000000000000000000000000000003:pw-secret@db-pooler:5432/\
			 env_00000000000000000000000000000003?sslmode=require"
				.to_owned(),
		),
		("LEPTOSKIT_DB_PASSWORD".to_owned(), "pw-secret".to_owned()),
	]));
	let objects = build(&spec, &cluster, &secrets);
	let yaml = as_yaml(&objects);
	insta::assert_snapshot!("an_app_with_a_dedicated_database", yaml);

	// The authority CloudNativePG keeps beside its key, and not that key; and
	// a certificate good for the name the address gives.
	assert_eq!(
		authority_of(&pod_of(&objects, "app")),
		Some((
			"/etc/leptoskit/postgres-ca/ca.crt".to_owned(),
			"db-ca".to_owned()
		))
	);

	// Structural checks: Cluster/db, Pooler/db-pooler, Secret/db-credentials,
	// and NetworkPolicy.
	assert!(
		objects
			.iter()
			.any(|o| o.kind() == "Cluster" && o.name() == Some("db"))
	);
	assert!(
		objects
			.iter()
			.any(|o| o.kind() == "Pooler" && o.name() == Some("db-pooler"))
	);
	assert!(
		objects
			.iter()
			.any(|o| o.kind() == "Secret" && o.name() == Some("db-credentials"))
	);
	assert!(
		objects.iter().any(|o| {
			o.kind() == "NetworkPolicy" && o.name() == Some("allow-dedicated-database")
		})
	);
	// Secret plaintext never appears anywhere in the rendered YAML (only base64
	// in Secrets).
	assert!(!yaml.contains("pw-secret"));
}

#[test]
fn shared_database_policy_opens_distinct_pooler_port() {
	let (mut spec, cluster, secrets) = minimal_sleeping_app();
	spec.policy.database = Some(DatabaseAccess {
		namespace: "database".to_owned(),
		port: 5432,
		pooler_port: Some(6432),
	});
	let objects = build(&spec, &cluster, &secrets);
	let db_policy = objects
		.iter()
		.find(|o| o.kind() == "NetworkPolicy" && o.name() == Some("allow-database"))
		.expect("allow-database policy");
	let value = serde_json::to_value(db_policy).expect("json");
	let ports = value["spec"]["egress"][0]["ports"].as_array().unwrap();
	assert_eq!(ports.len(), 2);
	assert_eq!(ports[0]["port"], 5432);

	assert_eq!(ports[1]["port"], 6432);
}

#[test]
fn uploaded_assets_redirect_only_this_releases_hosts_to_the_immutable_directory() {
	let (mut release, mut cluster, secrets) = minimal_sleeping_app();
	cluster.web_assets_public_url = Some("https://assets.example.com".into());
	let render = |spec: &ReleaseSpec| {
		manifests(spec, &cluster, &secrets)
			.unwrap()
			.into_iter()
			.filter_map(|object| match object {
				Object::Traefik(resource) => Some(resource),
				_ => None,
			})
			.collect::<Vec<_>>()
	};

	assert!(render(&release).is_empty());
	let directory = format!("shared/assets/{}", &DIGEST[7..]);
	release.web_assets = Some(leptoskit_cloud_runtime::spec::WebAssetRoute {
		prefix: "/pkg".into(),
		directory: directory.clone(),
	});
	let resources = render(&release);
	assert_eq!(resources.len(), 3);

	assert_eq!(
		resources[0].spec["redirectRegex"]["replacement"],
		format!("https://assets.example.com/{directory}/${{1}}")
	);

	for route in &resources[1..] {
		assert_eq!(
			route.spec["routes"][0]["match"],
			format!(
				"Host(`{}`) && PathPrefix(`/pkg/`)",
				release.routes[0].hostname
			)
		);
	}
}

const AUTHORITY: &str = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";

/// `name`'s Deployment, and the pod it makes.
fn pod_of(objects: &[Object], name: &str) -> serde_json::Value {
	let deployment = objects
		.iter()
		.find(|object| object.kind() == "Deployment" && object.name() == Some(name))
		.expect("its Deployment");
	serde_json::to_value(deployment).expect("json")["spec"]["template"]["spec"].clone()
}

/// The file `pod`'s container is told to read the authority from, when the
/// pod really has it: the mount, and the one key of the Secret behind it.
fn authority_of(pod: &serde_json::Value) -> Option<(String, String)> {
	let container = &pod["containers"][0];
	let file = container["env"]
		.as_array()?
		.iter()
		.find(|variable| variable["name"] == "PGSSLROOTCERT")?["value"]
		.as_str()?;
	let (directory, key) = file.rsplit_once('/')?;
	let mount = container["volumeMounts"]
		.as_array()?
		.iter()
		.find(|mount| mount["mountPath"] == directory)?;
	assert_eq!(mount["readOnly"], true);
	// A file mounted by `subPath` never sees its Secret change.
	assert_eq!(mount["subPath"], serde_json::Value::Null);
	let secret = &pod["volumes"]
		.as_array()?
		.iter()
		.find(|volume| volume["name"] == mount["name"])?["secret"];
	assert_eq!(
		secret["items"],
		serde_json::json!([{"key": key, "path": key}])
	);

	Some((file.to_owned(), secret["secretName"].as_str()?.to_owned()))
}

#[test]
fn an_app_on_the_shared_server_is_given_its_authority() {
	let (mut spec, cluster, _) = app_with_services();
	spec.processes[0].secret_env =
		BTreeMap::from([("DATABASE_URL".to_owned(), "DATABASE_URL".to_owned())]);
	spec.policy.database = Some(DatabaseAccess {
		namespace: "database".to_owned(),
		port: 5432,
		pooler_port: None,
	});
	let values = || {
		SecretValues::new(BTreeMap::from([
			(
				"DATABASE_URL".to_owned(),
				"postgres://env:pw@shared-pooler-rw.database.svc:5432/env?sslmode=require"
					.to_owned(),
			),
			("search-token".to_owned(), "token".to_owned()),
		]))
	};
	let secret = |objects: &[Object]| {
		objects
			.iter()
			.find(|object| object.kind() == "Secret" && object.name() == Some("postgres-ca"))
			.map(|object| serde_json::to_value(object).expect("json"))
	};

	// Without one, on a cluster whose server a public authority signed,
	// nothing is said about it.
	let objects = build(&spec, &cluster, &values());
	assert_eq!(authority_of(&pod_of(&objects, "app")), None);
	assert_eq!(secret(&objects), None);

	let objects = build(&spec, &cluster, &values().with_postgres_ca(AUTHORITY));
	assert_eq!(
		authority_of(&pod_of(&objects, "app")),
		Some((
			"/etc/leptoskit/postgres-ca/ca.crt".to_owned(),
			"postgres-ca".to_owned()
		))
	);
	assert_eq!(
		secret(&objects).expect("its Secret")["data"],
		serde_json::json!({
			"ca.crt": serde_json::to_value(ByteString(AUTHORITY.into())).unwrap()
		})
	);
	// A service without the address isn't told of it.
	assert_eq!(authority_of(&pod_of(&objects, "search")), None);

	// An app that names its own authority keeps it.
	spec.processes[0].env =
		BTreeMap::from([("PGSSLROOTCERT".to_owned(), "/app/own.crt".to_owned())]);
	let objects = build(&spec, &cluster, &values().with_postgres_ca(AUTHORITY));
	let pod = pod_of(&objects, "app");
	assert_eq!(
		pod["containers"][0]["env"],
		serde_json::json!([{"name": "PGSSLROOTCERT", "value": "/app/own.crt"}])
	);
	assert_eq!(secret(&objects), None);
}

fn app_with_ca_and_volumes(volumes: &[(&str, &str)]) -> serde_json::Value {
	let (mut spec, cluster, _) = app_with_services();
	let app = &mut spec.processes[0];
	app.scale.min = 1;
	app.scale.max = 1;
	app.secret_env
		.insert("DATABASE_URL".into(), "DATABASE_URL".into());
	app.volumes = volumes
		.iter()
		.map(|&(name, path)| Volume {
			name: name.to_owned(),
			mount_path: path.to_owned(),
			size_gib: 1,
		})
		.collect();
	let values = SecretValues::new(BTreeMap::from([
		("DATABASE_URL".into(), "postgres://shared/env".into()),
		("search-token".into(), "token".into()),
	]))
	.with_postgres_ca(AUTHORITY);
	let pod = pod_of(&build(&spec, &cluster, &values), "app");

	let sources = pod["volumes"].as_array().unwrap();
	let mounts = pod["containers"][0]["volumeMounts"].as_array().unwrap();

	for &(name, path) in volumes {
		let mut matching = sources.iter().filter(|source| source["name"] == name);
		assert_eq!(
			matching.next().unwrap()["persistentVolumeClaim"]["claimName"],
			format!("app-{name}")
		);
		assert!(matching.next().is_none(), "duplicate volume {name}");
		let mut at_path = mounts.iter().filter(|mount| mount["mountPath"] == path);
		assert_eq!(at_path.next().unwrap()["name"], name);
		assert!(at_path.next().is_none(), "duplicate mount at {path}");
	}

	pod
}

#[test]
fn the_postgres_ca_keeps_an_apps_volume_names_free() {
	let pod = app_with_ca_and_volumes(&[
		("leptoskit-postgres-ca", "/data"),
		("leptoskit-postgres-ca-1", "/more"),
	]);
	assert_eq!(
		authority_of(&pod),
		Some((
			"/etc/leptoskit/postgres-ca/ca.crt".to_owned(),
			"postgres-ca".to_owned()
		))
	);
}

#[test]
fn the_postgres_ca_uses_a_free_mount_and_tells_the_app_where() {
	let pod = app_with_ca_and_volumes(&[
		("data", "/etc/leptoskit/postgres-ca"),
		("more", "/etc/leptoskit/postgres-ca-1"),
	]);
	assert_eq!(
		authority_of(&pod),
		Some((
			"/etc/leptoskit/postgres-ca-2/ca.crt".to_owned(),
			"postgres-ca".to_owned()
		))
	);
}

#[test]
fn the_postgres_ca_is_never_mounted_inside_an_apps_volume() {
	for (volumes, file) in [
		(vec![("data", "/etc")], "/leptoskit-postgres-ca/ca.crt"),
		(
			vec![("data", "/etc/leptoskit/")],
			"/leptoskit-postgres-ca/ca.crt",
		),
		(
			vec![
				("data", "/etc/leptoskit"),
				("more", "/leptoskit-postgres-ca"),
			],
			"/leptoskit-postgres-ca-1/ca.crt",
		),
		// A neighbour isn't above it.
		(
			vec![("data", "/etc/lepto")],
			"/etc/leptoskit/postgres-ca/ca.crt",
		),
	] {
		assert_eq!(
			authority_of(&app_with_ca_and_volumes(&volumes)),
			Some((file.to_owned(), "postgres-ca".to_owned())),
			"{volumes:?}"
		);
	}
}

#[test]
fn egress_allowlist_replaces_open_internet_policy() {
	let (mut spec, cluster, secrets) = minimal_sleeping_app();
	spec.policy.egress_allowlist = vec!["203.0.113.0/24".to_owned(), "198.51.100.7/32".to_owned()];

	let objects = build(&spec, &cluster, &secrets);
	let policies: Vec<serde_json::Value> = objects
		.iter()
		.filter_map(|obj| {
			let value = serde_json::to_value(obj).ok()?;
			(value["kind"] == "NetworkPolicy").then_some(value)
		})
		.collect();

	assert!(
		!policies
			.iter()
			.any(|p| p["metadata"]["name"] == "allow-internet"),
		"allow-internet must not be emitted when egress_allowlist is configured"
	);
	let allowlist = policies
		.iter()
		.find(|p| p["metadata"]["name"] == "allow-egress-allowlist")
		.expect("allow-egress-allowlist NetworkPolicy emitted");
	let peers = allowlist["spec"]["egress"][0]["to"]
		.as_array()
		.expect("egress peers");
	let cidrs: Vec<&str> = peers
		.iter()
		.map(|peer| peer["ipBlock"]["cidr"].as_str().unwrap())
		.collect();
	assert_eq!(cidrs, vec!["203.0.113.0/24", "198.51.100.7/32"]);
}

#[test]
fn verified_release_admission_policy_pins_digests_and_blocks_host_escalation() {
	let digest = "a".repeat(64);
	let image = format!("ghcr.io/acme/notes@sha256:{digest}");
	let (policy, binding) = leptoskit_cloud_runtime::verified_release_admission_policy(
		"lk-0123456789abcdef0123",
		std::slice::from_ref(&image),
	);

	assert_eq!(
		policy.metadata.name.as_deref(),
		Some("leptoskit-verified-release-lk-0123456789abcdef0123")
	);
	assert_eq!(
		binding.spec.policy_name,
		"leptoskit-verified-release-lk-0123456789abcdef0123"
	);
	assert_eq!(binding.spec.validation_actions, vec!["Deny"]);

	let spec = policy.spec.expect("policy spec");
	assert_eq!(spec.failure_policy.as_deref(), Some("Fail"));
	let validations = spec.validations.expect("validations");
	assert_eq!(validations.len(), 3);
	assert!(validations[0].expression.contains(&image));
	assert!(validations[1].expression.contains("hostNetwork"));
	assert!(
		validations[2]
			.expression
			.contains("allowPrivilegeEscalation")
	);
}

#[test]
fn confidential_release_emits_tcp_passthrough_and_tee_runtime_class() {
	let (mut spec, cluster, secrets) = minimal_sleeping_app();
	spec.processes[0].scale = Scale {
		min: 1,
		max: 2,
		sleep: false,
	};
	spec.policy.quota = Quota::for_processes(&spec.processes);
	spec.policy.confidential = Some(leptoskit_cloud_runtime::ConfidentialTee::AmdSevSnp);
	spec.policy.runtime_class = Some("kata-cc-snp".to_owned());

	let objects = build(&spec, &cluster, &secrets);
	let values: Vec<serde_json::Value> = objects
		.iter()
		.map(|obj| serde_json::to_value(obj).expect("serialize object"))
		.collect();

	assert!(
		!values.iter().any(|v| v["kind"] == "Ingress"),
		"confidential releases must never emit gateway-terminating HTTP Ingress objects"
	);

	let passthrough = values
		.iter()
		.find(|v| v["kind"] == "IngressRouteTCP")
		.expect("IngressRouteTCP emitted for confidential release");
	assert_eq!(passthrough["apiVersion"], "traefik.io/v1alpha1");
	assert_eq!(passthrough["metadata"]["name"], "notes.leptoskit.app");
	assert_eq!(
		passthrough["spec"]["entryPoints"],
		serde_json::json!(["websecure"])
	);
	assert_eq!(passthrough["spec"]["tls"]["passthrough"], true);
	assert_eq!(
		passthrough["spec"]["routes"][0]["match"],
		"HostSNI(`notes.leptoskit.app`)"
	);
	assert_eq!(
		passthrough["spec"]["routes"][0]["services"][0]["name"],
		"app"
	);
	assert_eq!(passthrough["spec"]["routes"][0]["services"][0]["port"], 443);

	let service = values
		.iter()
		.find(|v| v["kind"] == "Service" && v["metadata"]["name"] == "app")
		.expect("app Service emitted");
	assert_eq!(service["spec"]["ports"][0]["port"], 443);
	assert_eq!(service["spec"]["ports"][0]["name"], "https");

	let deployment = values
		.iter()
		.find(|v| v["kind"] == "Deployment" && v["metadata"]["name"] == "app")
		.expect("app Deployment emitted");
	assert_eq!(
		deployment["spec"]["template"]["spec"]["runtimeClassName"],
		"kata-cc-snp"
	);
	assert!(
		deployment["spec"]["template"]["spec"]["containers"][0]["readinessProbe"]["tcpSocket"]
			.is_object(),
		"confidential pods must use TCP probes rather than plaintext HTTP probes"
	);
}

#[test]
fn confidential_runtime_class_and_exec_block_admission_policy() {
	use leptoskit_cloud_runtime::ConfidentialTee;
	use leptoskit_cloud_runtime::confidential_exec_block_admission_policy;
	use leptoskit_cloud_runtime::confidential_runtime_class;

	for (tee, expected_class, expected_label) in [
		(ConfidentialTee::AmdSevSnp, "kata-cc-snp", "amd-sev-snp"),
		(ConfidentialTee::IntelTdx, "kata-cc-tdx", "intel-tdx"),
		(ConfidentialTee::Contrast, "contrast", "contrast"),
	] {
		let rc = confidential_runtime_class(tee);
		assert_eq!(rc["apiVersion"], "node.k8s.io/v1");
		assert_eq!(rc["kind"], "RuntimeClass");
		assert_eq!(rc["metadata"]["name"], expected_class);
		assert_eq!(rc["handler"], expected_class);
		assert_eq!(
			rc["scheduling"]["nodeSelector"]["leptoskit.dev/tee"],
			expected_label
		);
		assert_eq!(rc["scheduling"]["tolerations"][0]["value"], expected_label);
		assert_eq!(rc["scheduling"]["tolerations"][0]["effect"], "NoSchedule");
	}

	let (policy, binding) = confidential_exec_block_admission_policy("lk-0123456789abcdef0123");
	assert_eq!(
		policy.metadata.name.as_deref(),
		Some("leptoskit-confidential-no-exec-lk-0123456789abcdef0123")
	);
	assert_eq!(binding.spec.validation_actions, vec!["Deny"]);
	let spec = policy.spec.expect("policy spec");
	assert_eq!(spec.failure_policy.as_deref(), Some("Fail"));
	let rules = spec
		.match_constraints
		.expect("match constraints")
		.resource_rules
		.expect("resource rules");
	let resources = rules[0].resources.as_ref().expect("resources");

	for blocked in [
		"pods/exec",
		"pods/attach",
		"pods/portforward",
		"pods/ephemeralcontainers",
	] {
		assert!(
			resources.iter().any(|r| r == blocked),
			"must block {blocked}"
		);
	}
	assert_eq!(
		spec.validations.expect("validations")[0].expression,
		"false"
	);
}
