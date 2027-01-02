use std::collections::BTreeMap;
use std::collections::BTreeSet;

use leptoskit_cloud_platform::addons;
use leptoskit_cloud_platform::config::CLOUDFLARE_CIDRS;
use leptoskit_cloud_platform::config::EdgeMode;
use leptoskit_cloud_platform::config::PlatformConfig;
use leptoskit_cloud_platform::config::Registry;
use serde_json::Value;

fn snapshot(name: &str, input: &str) {
	let config = PlatformConfig::parse(input).unwrap();
	let files = addons::generate(&config).unwrap();
	assert_eq!(files, addons::generate(&config).unwrap());
	insta::assert_snapshot!(
		name,
		files
			.iter()
			.map(|(path, content)| format!("# {path}\n{content}"))
			.collect::<Vec<_>>()
			.join("---\n")
	);
}

#[test]
fn launch() {
	snapshot("addons_launch", include_str!("../examples/launch.toml"));
}

#[test]
fn runtime_profile_and_platform_selectors_agree() {
	let config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
	let cluster = config
		.regions
		.values()
		.next()
		.unwrap()
		.clusters
		.values()
		.next()
		.unwrap();
	let profile = addons::runtime_profile(&config, cluster);
	profile.validate().unwrap();
	assert_eq!(profile.ingress_class, "traefik");
	assert_eq!(profile.ingress_namespace, "kube-system");
	assert_eq!(profile.dns_namespace, "kube-system");
	assert_eq!(
		profile.wildcard_tls_secret.as_deref(),
		Some("apps-wildcard-tls")
	);

	assert!(profile.blocked_egress_cidrs.contains(&cluster.pod_cidr));
	assert!(profile.blocked_egress_cidrs.contains(&cluster.service_cidr));
	let spec: leptoskit_cloud_runtime::ReleaseSpec = serde_json::from_value(serde_json::json!({
		"environment":{"organization":{"slug":"org","id":"00000000-0000-0000-0000-000000000001"},"project":{"slug":"app","id":"00000000-0000-0000-0000-000000000002"},"environment":{"slug":"test","id":"00000000-0000-0000-0000-000000000003"}},
		"deployment":1,"processes":[{"name":"app","kind":"app","image":{"repository":"example.invalid/app","digest":format!("sha256:{}","a".repeat(64))},"command":[],"args":[],"port":8080,"probes":{"ready":"/","live":"/"},"env":{},"secret_env":{},"resources":{"cpu_request_millis":100,"cpu_limit_millis":500,"memory_mib":128},"scale":{"min":1,"max":1,"sleep":false},"volumes":[]}],"routes":[],"policy":{"runtime_class":null,"egress":"none","quota":{"cpu_millis":1000,"memory_mib":256,"pods":2,"storage_gib":0},"database":{"namespace":"database","port":5432}}
	})).unwrap();
	let objects = leptoskit_cloud_runtime::manifests(
		&spec,
		&profile,
		&leptoskit_cloud_runtime::SecretValues::default(),
	)
	.unwrap();
	let tenant = serde_json::to_value(&objects[0]).unwrap();
	let labels = tenant["metadata"]["labels"].as_object().unwrap();
	let files = addons::generate(&config).unwrap();
	let documents: Vec<Value> = files
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let policies = documents
		.iter()
		.filter(|document| document["kind"] == "NetworkPolicy");

	for policy in policies {
		for ingress in policy["spec"]["ingress"].as_array().unwrap() {
			// The peers that select tenant namespaces, by the label the runtime
			// puts on them.
			let tenant_selectors = ingress["from"]
				.as_array()
				.unwrap()
				.iter()
				.filter_map(|peer| peer["namespaceSelector"]["matchLabels"].as_object())
				.filter(|selector| selector.contains_key("app.kubernetes.io/managed-by"));

			for selector in tenant_selectors {
				assert!(
					selector
						.iter()
						.all(|(key, value)| labels.get(key) == Some(value))
				);
				assert!(
					policy["metadata"]["namespace"] != "database"
						|| ingress["ports"][0]["port"] == 5432
				);
			}
		}
	}
}

fn refs(value: &Value, namespace: &str, found: &mut BTreeSet<(String, String)>) {
	match value {
		Value::Object(map) => {
			for (key, value) in map {
				if [
					"secretKeyRef",
					"apiTokenSecretRef",
					"privateKeySecretRef",
					"accessKeyId",
					"secretAccessKey",
				]
				.contains(&key.as_str())
				{
					found.insert((namespace.into(), value["name"].as_str().unwrap().into()));
				} else if key == "secretName" {
					found.insert((namespace.into(), value.as_str().unwrap().into()));
				}
				refs(value, namespace, found);
			}
		}
		Value::Array(items) => {
			for item in items {
				refs(item, namespace, found);
			}
		}
		_ => {}
	}
}

#[test]
fn documents_and_secret_inventory_agree() {
	for input in [
		include_str!("../examples/launch.toml"),
		include_str!("../examples/growth.toml"),
		include_str!("../examples/full-stack.toml"),
	] {
		let config = PlatformConfig::parse(input).unwrap();
		let files = addons::generate(&config).unwrap();
		let docs: Vec<Value> = files
			.values()
			.map(|s| serde_json::from_str(s).unwrap())
			.collect();
		let namespaces: BTreeSet<_> = docs
			.iter()
			.filter(|d| d["kind"] == "Namespace")
			.map(|d| d["metadata"]["name"].as_str().unwrap())
			.collect();
		let mut found = BTreeSet::new();
		let mut listed = BTreeSet::new();

		for doc in &docs {
			for pointer in ["/apiVersion", "/kind", "/metadata/name"] {
				assert!(doc.pointer(pointer).unwrap().as_str().is_some());
			}

			let ns = doc["metadata"]["namespace"]
				.as_str()
				.unwrap_or("cert-manager");

			if doc["metadata"].get("namespace").is_some() {
				assert!(namespaces.contains(ns));
			}

			if doc["kind"] == "ConfigMap" && doc["metadata"]["name"] == "required-secrets" {
				let entries: Vec<Value> =
					serde_json::from_str(doc["data"]["requirements.json"].as_str().unwrap())
						.unwrap();

				for entry in entries {
					assert!(listed.insert((
						entry["namespace"].as_str().unwrap().to_string(),
						entry["name"].as_str().unwrap().to_string()
					)));
				}
			} else {
				refs(doc, ns, &mut found);
			}

			if doc["kind"] == "HelmChart" {
				let pins = serde_json::to_value(&config.addons).unwrap();
				assert!(
					pins.as_object()
						.unwrap()
						.values()
						.any(|pin| pin == &doc["spec"]["version"])
				);
				assert!(namespaces.contains(doc["spec"]["targetNamespace"].as_str().unwrap()));
				let values: Value =
					serde_json::from_str(doc["spec"]["valuesContent"].as_str().unwrap()).unwrap();
				refs(
					&values,
					doc["spec"]["targetNamespace"].as_str().unwrap(),
					&mut found,
				);
			}
		}

		assert_eq!(found, listed);
		let tofu = leptoskit_cloud_platform::tofu::generate(&config).unwrap();
		assert!(tofu.values().any(|s| s.contains(addons::TUNNEL_ORIGIN)));
		let chart = docs
			.iter()
			.find(|d| d["kind"] == "HelmChart" && d["metadata"]["name"] == "traefik")
			.unwrap();
		assert_eq!(chart["spec"]["targetNamespace"], "kube-system");
		let values: Value =
			serde_json::from_str(chart["spec"]["valuesContent"].as_str().unwrap()).unwrap();
		assert_eq!(values["fullnameOverride"], "traefik");

		for content in files.values() {
			for forbidden in [
				"secret-sentinel",
				"BEGIN PRIVATE KEY",
				"AKIA",
				"stringData",
				"password:",
			] {
				assert!(!content.contains(forbidden));
			}
		}
	}
}

#[test]
fn invalid_input_is_refused() {
	let mut config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
	config.addons.keda = "latest".into();
	assert!(addons::generate(&config).is_err());
}

#[test]
fn https_external_registry_and_environment_credentials() {
	use leptoskit_cloud_platform::config::CredentialRef;
	use leptoskit_cloud_platform::config::Node;
	use leptoskit_cloud_platform::config::Pool;
	let mut config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
	config.edge.mode = EdgeMode::Https;
	config.edge.cloudflare_cidrs = CLOUDFLARE_CIDRS.iter().map(|s| (*s).into()).collect();

	if let Node::Existing { pool, .. } = config
		.regions
		.get_mut("eu")
		.unwrap()
		.clusters
		.get_mut("launch")
		.unwrap()
		.nodes
		.get_mut("box")
		.unwrap()
	{
		*pool = Pool::Ingress;
	}
	config.registry = Registry::External {
		host: "registry.example.com".into(),
		pull_secret: "pull-credentials".into(),
	};
	config.object_storage.credentials = CredentialRef::Environment {
		access_key: "S3_ACCESS_KEY".into(),
		secret_key: "S3_SECRET_KEY".into(),
	};
	let files = addons::generate(&config).unwrap();

	let docs: Vec<Value> = files
		.values()
		.map(|s| serde_json::from_str(s).unwrap())
		.collect();
	assert!(
		!docs
			.iter()
			.any(|d| d["kind"] == "Deployment" || d["metadata"]["name"] == "zot")
	);
	assert!(
		docs.iter()
			.any(|d| d["metadata"]["name"] == "cloudflare-https")
	);
	let traefik = docs
		.iter()
		.find(|d| d["kind"] == "HelmChart" && d["metadata"]["name"] == "traefik")
		.unwrap();
	let values: Value =
		serde_json::from_str(traefik["spec"]["valuesContent"].as_str().unwrap()).unwrap();
	assert_eq!(values["deployment"]["kind"], "DaemonSet");
	assert_eq!(values["ports"]["websecure"]["hostPort"], 443);
	assert_eq!(values["nodeSelector"]["leptoskit.dev/pool"], "ingress");
	// External registry skips creating the registry namespace and wires
	// image_pull_secret.
	assert!(
		!docs
			.iter()
			.any(|d| d["kind"] == "Namespace" && d["metadata"]["name"] == "registry")
	);
	let cluster = config
		.regions
		.values()
		.next()
		.unwrap()
		.clusters
		.values()
		.next()
		.unwrap();
	let profile = addons::runtime_profile(&config, cluster);
	assert_eq!(
		profile.image_pull_secret.as_deref(),
		Some("pull-credentials")
	);
}

#[test]
fn cert_manager_http01_cold_s3_and_zot_ingress_opt_in() {
	use leptoskit_cloud_platform::config::ColdObjectStorage;
	use leptoskit_cloud_platform::config::CredentialRef;
	use leptoskit_cloud_platform::config::CustomDomains;

	let mut config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
	config.edge.custom_domains = CustomDomains::CertManager;
	config.registry = Registry::Zot {
		auth_secret: "registry-auth".into(),
		expose_ingress: true,
		frozen: false,
	};
	config.object_storage.cold = Some(ColdObjectStorage {
		endpoint: "https://s3.us-west-004.backblazeb2.com".into(),
		region: "us-west-004".into(),
		credentials: CredentialRef::KubernetesSecret {
			name: "cold-backups".into(),
			access_key: "B2_KEY_ID".into(),
			secret_key: "B2_APP_KEY".into(),
		},
	});
	let files = addons::generate(&config).unwrap();
	let docs: Vec<Value> = files
		.values()
		.map(|s| serde_json::from_str(s).unwrap())
		.collect();
	assert!(
		docs.iter()
			.any(|d| d["kind"] == "ClusterIssuer" && d["metadata"]["name"] == "apps-http01")
	);
	assert!(
		docs.iter()
			.any(|d| d["kind"] == "Ingress" && d["metadata"]["name"] == "registry")
	);

	let cnpg = docs
		.iter()
		.find(|d| d["kind"] == "Cluster" && d["metadata"]["name"] == "shared")
		.unwrap();
	assert_eq!(
		cnpg["spec"]["backup"]["barmanObjectStore"]["endpointURL"],
		"https://s3.us-west-004.backblazeb2.com"
	);
	assert_eq!(
		cnpg["spec"]["backup"]["barmanObjectStore"]["s3Credentials"]["accessKeyId"]["name"],
		"cold-backups"
	);
	assert_eq!(cnpg["spec"]["env"][0]["value"], "us-west-004");
	assert_eq!(cnpg["spec"]["enableSuperuserAccess"], true);
	assert!(cnpg["spec"]["imageName"].is_null());
	assert_eq!(
		cnpg["spec"]["postgresql"]["parameters"]["max_connections"],
		"300"
	);
	let pg_hba = cnpg["spec"]["postgresql"]["pg_hba"].as_array().unwrap();
	assert!(
		pg_hba
			.iter()
			.any(|rule| rule.as_str() == Some("hostnossl all all 0.0.0.0/0 reject"))
	);

	let cluster = config
		.regions
		.values()
		.next()
		.unwrap()
		.clusters
		.values()
		.next()
		.unwrap();
	let profile = addons::runtime_profile(&config, cluster);
	assert!(!profile.edge_terminated_custom_domains);
	assert_eq!(profile.cluster_issuer.as_deref(), Some("apps-http01"));

	let tofu = leptoskit_cloud_platform::tofu::generate(&config).unwrap();
	assert!(
		!tofu.values().any(|s| s.contains("http_status:404")),
		"tunnel must forward custom domains and HTTP-01 challenges to Traefik"
	);
}

#[test]
fn growth() {
	snapshot("addons_growth", include_str!("../examples/growth.toml"));
	let config = PlatformConfig::parse(include_str!("../examples/growth.toml")).unwrap();
	let cluster = config
		.regions
		.values()
		.next()
		.unwrap()
		.clusters
		.values()
		.next()
		.unwrap();
	let profile = addons::runtime_profile(&config, cluster);
	assert!(profile.edge_terminated_custom_domains);
	assert_eq!(
		profile.tenant_tolerations[0].effect, "NoSchedule",
		"dedicated tenant pool uses NoSchedule so k3s system pods remain on platform servers"
	);
	assert_eq!(profile.cluster_issuer, None);
	assert_eq!(
		profile
			.tenant_node_selector
			.get("leptoskit.dev/pool")
			.map(String::as_str),
		Some("tenant")
	);

	assert_eq!(profile.tenant_tolerations.len(), 1);

	for content in addons::generate(&config).unwrap().values() {
		let doc: Value = serde_json::from_str(content).unwrap();

		if let Some(values) = doc["spec"]["valuesContent"].as_str() {
			let values: Value = serde_json::from_str(values).unwrap();

			if let Some(selector) = values.get("nodeSelector") {
				assert_eq!(selector["leptoskit.dev/pool"], "platform");
			}
		}
	}
}

#[test]
fn full_stack_emits_control_plane_workers_and_ordered_up_plan() {
	let config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let files = addons::generate(&config).unwrap();
	let docs: Vec<Value> = files
		.values()
		.map(|s| serde_json::from_str(s).unwrap())
		.collect();

	// 50-control-plane documents.
	assert!(docs.iter().any(|d| {
		d["kind"] == "Cluster"
			&& d["metadata"]["name"] == "control"
			&& d["metadata"]["namespace"] == "leptoskit-cloud-control"
	}));
	assert!(
		docs.iter()
			.any(|d| d["kind"] == "Job" && d["metadata"]["name"] == "control-migrate")
	);
	assert!(
		docs.iter()
			.any(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "control")
	);
	assert!(
		docs.iter()
			.any(|d| d["kind"] == "Ingress" && d["metadata"]["name"] == "control")
	);

	// The relay runs the control plane's image, and has none of its secrets.
	let relay = |kind: &str| {
		docs.iter()
			.find(|d| {
				d["kind"] == kind
					&& d["metadata"]["name"] == "relay"
					&& d["metadata"]["namespace"] == "leptoskit-cloud-control"
			})
			.unwrap_or_else(|| panic!("the relay's {kind}"))
	};
	let deployment = relay("Deployment");
	let container = &deployment["spec"]["template"]["spec"]["containers"][0];
	assert_eq!(
		container["image"],
		config.control_plane.as_ref().unwrap().image
	);
	assert_eq!(container["args"], serde_json::json!(["relay"]));
	assert_eq!(deployment["spec"]["replicas"], 1);
	assert!(!deployment.to_string().contains("secretKeyRef"));
	assert!(!deployment.to_string().contains("volumeMounts"));
	let origin = format!("https://relay.{}", config.apps_domain);
	let names_relay = |container: &Value| {
		container["env"].as_array().unwrap().iter().any(|variable| {
			variable["name"] == "LEPTOSKIT_CLOUD_RELAY" && variable["value"] == *origin
		})
	};
	assert!(names_relay(container));
	assert!(docs.iter().any(|d| {
		d["kind"] == "Deployment"
			&& d["metadata"]["name"] == "control"
			&& names_relay(&d["spec"]["template"]["spec"]["containers"][0])
	}));
	assert_eq!(
		relay("IngressRoute")["spec"]["routes"][0]["match"],
		format!(
			"HostRegexp(`^(relay|r-[a-z2-7]{{20}}(-before|-after)?)\\.{}$`)",
			config.apps_domain.replace('.', "\\.")
		)
	);
	assert_eq!(relay("NetworkPolicy")["spec"]["policyTypes"][0], "Egress");
	relay("Service");

	// 60-workers documents, including valid ClusterProfile ConfigMap JSON.
	assert!(docs.iter().any(|d| {
		d["kind"] == "ServiceAccount" && d["metadata"]["name"] == "leptoskit-cloud-worker"
	}));
	let profile_cm = docs
		.iter()
		.find(|d| d["kind"] == "ConfigMap" && d["metadata"]["name"] == "cluster-profile")
		.expect("cluster-profile ConfigMap");
	let parsed_profile: leptoskit_cloud_runtime::ClusterProfile =
		serde_json::from_str(profile_cm["data"]["profile.json"].as_str().unwrap())
			.expect("valid ClusterProfile JSON");
	parsed_profile.validate().unwrap();
	assert!(parsed_profile.edge_terminated_custom_domains);

	assert!(
		docs.iter()
			.any(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "cluster-worker")
	);
	assert!(
		docs.iter()
			.any(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "build-worker")
	);

	// One-click `up` dry run orders 50-control-plane before 60-workers.
	let dir = tempfile::tempdir().unwrap();
	let mut runner = leptoskit_cloud_platform::up::DryRunRunner::default();
	let options = leptoskit_cloud_platform::up::UpOptions {
		out: dir.path().to_path_buf(),
		dry_run: true,
		skip_tofu: true,
		skip_bootstrap: true,
		skip_apply: false,
		kubeconfig: None,
		ssh_user: "root".into(),
		declaration: String::new(),
	};
	leptoskit_cloud_platform::up::execute(&config, &options, &mut runner).unwrap();
	let kubectl: Vec<String> = runner
		.commands
		.iter()
		.filter(|(p, ..)| p == "kubectl")
		.map(|(_, a, _)| a.join(" "))
		.collect();
	let pos = |needle: &str| {
		kubectl
			.iter()
			.position(|line| line.contains(needle))
			.unwrap()
	};
	let old_rule_goes = pos("delete networkpolicy platform-ingress");
	assert!(pos("10-policies-") < old_rule_goes && old_rule_goes < pos("20-charts-"));
	assert!(pos("50-control-plane-") < pos("job/control-migrate"));
	assert!(pos("job/control-migrate") < pos("deployment/control"));

	assert!(pos("deployment/control") < pos("60-workers-"));
	assert!(pos("60-workers-") < pos("deployment/cluster-worker"));
}

/// The generated control plane carries a price catalogue: it refuses to
/// start without one, so a generated deployment may not boot uncapped.
#[test]
fn the_generated_control_plane_carries_a_price_catalogue() {
	let config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let docs: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let find = |kind: &str, name: &str| {
		docs.iter()
			.find(|d| {
				d["kind"] == kind
					&& d["metadata"]["name"] == name
					&& d["metadata"]["namespace"] == "leptoskit-cloud-control"
			})
			.unwrap_or_else(|| panic!("{kind}/{name} in leptoskit-cloud-control"))
	};

	let catalogue = find("ConfigMap", "control-price-catalogue");
	let shipped: Value =
		serde_json::from_str(catalogue["data"]["catalogue.json"].as_str().unwrap())
			.expect("a catalogue");
	assert!(
		shipped["plans"]
			.as_array()
			.is_some_and(|plans| plans.iter().any(|plan| plan["id"] == "hobby")),
		"{shipped}"
	);

	let deployment = find("Deployment", "control");
	let pod = &deployment["spec"]["template"]["spec"];
	assert_eq!(
		pod["volumes"],
		serde_json::json!([
			{"name": "price-catalogue", "configMap": {"name": "control-price-catalogue"}},
			// The key that signs with it stays out of the pod.
			{"name": "postgres-ca", "secret": {
				"secretName": "control-ca",
				"items": [{"key": "ca.crt", "path": "ca.crt"}]
			}}
		])
	);
	let container = &pod["containers"][0];
	assert_eq!(
		container["volumeMounts"],
		serde_json::json!([
			{"name": "price-catalogue", "mountPath": "/etc/leptoskit", "readOnly": true},
			{"name": "postgres-ca", "mountPath": "/etc/leptoskit-postgres", "readOnly": true}
		])
	);
	let env = container["env"].as_array().unwrap();
	let named = |name: &str| {
		env.iter()
			.find(|entry| entry["name"] == name)
			.unwrap_or_else(|| panic!("{name} in the control plane's env"))
			.clone()
	};
	for (name, value) in [
		(
			"LEPTOSKIT_CLOUD_DATABASE_URL",
			"$(LK_CNPG_APP_URI)?sslmode=require",
		),
		("PGSSLROOTCERT", "/etc/leptoskit-postgres/ca.crt"),
	] {
		assert_eq!(named(name)["value"], value);
	}
	assert_eq!(
		named("LEPTOSKIT_CLOUD_PRICE_CATALOGUE"),
		serde_json::json!({
			"name": "LEPTOSKIT_CLOUD_PRICE_CATALOGUE",
			"value": "/etc/leptoskit/catalogue.json"
		})
	);
}

/// The operator's own catalogue is mounted instead of the shipped one.
#[test]
fn the_control_plane_mounts_the_operators_own_catalogue() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	config.control_plane.as_mut().unwrap().price_catalogue = Some(
		r#"{"currency":"eur","plans":[{"id":"hobby","name":"Hobby","monthly":100}]}"#.to_owned(),
	);
	let docs: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let catalogue = docs
		.iter()
		.find(|d| d["kind"] == "ConfigMap" && d["metadata"]["name"] == "control-price-catalogue")
		.expect("the catalogue ConfigMap");
	let mounted: Value =
		serde_json::from_str(catalogue["data"]["catalogue.json"].as_str().unwrap())
			.expect("a catalogue");
	assert_eq!(mounted["currency"], "eur");
}

/// A price catalogue that isn't one is refused before anything is written.
#[test]
fn a_control_plane_catalogue_must_be_valid_json_with_plans() {
	let base = include_str!("../examples/full-stack.toml");
	for (bad, problem) in [
		("not json", "must be price catalogue JSON"),
		(r#"{"currency":"usd"}"#, "must offer plans"),
	] {
		let mut config = PlatformConfig::parse(base).unwrap();
		config.control_plane.as_mut().unwrap().price_catalogue = Some(bad.to_owned());
		let error = config.validate().expect_err(problem);
		assert!(error.to_string().contains(problem), "{error}");
	}
}

/// A catalogue is a whole JSON document, not one bounded literal: the
/// configuration takes one longer than the other strings allow, written in
/// the operator's TOML.
#[test]
fn a_control_plane_takes_a_whole_catalogue_in_its_toml() {
	// A realistic catalogue is far past the 256 characters every other
	// configuration string is bounded at, and is JSON, as the control plane
	// reads it.
	let catalogue = r#"{
  "currency": "usd",
  "plans": [
    {
      "id": "hobby", "name": "Hobby", "monthly": 0,
      "limits": { "organizations": 1, "projects": 2, "custom_domains": 0,
                  "max_size": "xs", "max_replicas": 1, "require_sleep": true }
    },
    {
      "id": "pro", "name": "Pro", "monthly": 2900, "included_usage": 1000,
      "spend_cap": 5000,
      "limits": { "custom_domains": 20, "max_size": "l", "max_replicas": 10 }
    }
  ],
  "meters": {
    "build_minutes_linux": { "minor": 10 },
    "compute_seconds_xs": { "minor": 1, "per": 100 }
  }
}"#;
	let config_text = include_str!("../examples/full-stack.toml").replace(
		"[control_plane]\n",
		&format!("[control_plane]\nprice_catalogue = '''{catalogue}'''\n"),
	);
	assert!(config_text != include_str!("../examples/full-stack.toml"));
	let config = PlatformConfig::parse(&config_text).expect("a configuration with a catalogue");
	let docs: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let mounted = docs
		.iter()
		.find(|d| d["kind"] == "ConfigMap" && d["metadata"]["name"] == "control-price-catalogue")
		.expect("the catalogue ConfigMap");
	let mounted: Value = serde_json::from_str(mounted["data"]["catalogue.json"].as_str().unwrap())
		.expect("a catalogue");
	assert_eq!(mounted["currency"], "usd");

	assert!(
		mounted["plans"]
			.as_array()
			.is_some_and(|plans| plans.iter().any(|plan| plan["id"] == "hobby"))
	);
}

#[test]
fn a_notifications_image_runs_the_clusters_hub_and_tells_its_worker() {
	let config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let docs: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let find = |kind: &str, name: &str, namespace: &str| {
		docs.iter()
			.find(|d| {
				d["kind"] == kind
					&& d["metadata"]["name"] == name
					&& d["metadata"]["namespace"] == namespace
			})
			.unwrap_or_else(|| panic!("{kind}/{name} in {namespace}"))
	};

	let namespace = docs
		.iter()
		.find(|d| d["kind"] == "Namespace" && d["metadata"]["name"] == "leptoskit-notifications")
		.expect("the hub's namespace");
	assert_eq!(
		namespace["metadata"]["labels"]["pod-security.kubernetes.io/enforce"],
		"restricted"
	);

	let hub = find("Deployment", "hub", "leptoskit-notifications");
	assert_eq!(hub["spec"]["replicas"], 1);
	let pod = &hub["spec"]["template"]["spec"];
	assert_eq!(pod["automountServiceAccountToken"], false);
	let container = &pod["containers"][0];
	assert_eq!(
		container["image"],
		"ghcr.io/leptoskit/leptoskit/leptoskit-cloud-notifications@sha256:\
		 4444444444444444444444444444444444444444444444444444444444444444"
	);
	assert_eq!(container["securityContext"]["readOnlyRootFilesystem"], true);
	let env = container["env"].as_array().unwrap();

	let value = |name: &str| {
		env.iter()
			.find(|e| e["name"] == name)
			.unwrap_or_else(|| panic!("{name}"))
			.clone()
	};
	assert_eq!(
		value("LEPTOSKIT_CLOUD_NOTIFICATIONS_URL")["value"],
		config.control_origin.as_str()
	);
	assert!(
		value("LEPTOSKIT_CLOUD_NOTIFICATIONS_NAME")["value"]
			.as_str()
			.unwrap()
			.ends_with("-notifications")
	);
	// The code is optional: a paired hub starts without it.
	let code = value("LEPTOSKIT_CLOUD_NOTIFICATIONS_PAIRING_CODE");
	assert_eq!(code["valueFrom"]["secretKeyRef"]["name"], "hub-pairing");
	assert_eq!(code["valueFrom"]["secretKeyRef"]["optional"], true);

	let service = find("Service", "hub", "leptoskit-notifications");
	assert_eq!(service["spec"]["ports"][0]["port"], 8080);
	assert_eq!(service["spec"]["ports"][0]["targetPort"], 8080);

	// The cluster worker bounds every release's bridge to exactly this hub.
	let worker = find("Deployment", "cluster-worker", "kube-system");
	let args: Vec<&str> = worker["spec"]["template"]["spec"]["containers"][0]["args"]
		.as_array()
		.unwrap()
		.iter()
		.map(|a| a.as_str().unwrap())
		.collect();
	for pair in [
		["--notifications-namespace", "leptoskit-notifications"],
		[
			"--notifications-host",
			"hub.leptoskit-notifications.svc.cluster.local",
		],
		["--notifications-port", "8080"],
	] {
		assert!(args.windows(2).any(|w| w == pair), "{pair:?} in {args:?}");
	}

	// Only Traefik and the apps reach the hub, on its port.
	let policy = find("NetworkPolicy", "hub-ingress", "leptoskit-notifications");
	let port = serde_json::json!([{"protocol": "TCP", "port": 8080}]);
	let ingress = policy["spec"]["ingress"].as_array().unwrap();
	assert_eq!(ingress.len(), 2);
	assert!(ingress.iter().all(|rule| rule["ports"] == port));
	assert_eq!(
		ingress[0]["from"][0]["podSelector"]["matchLabels"]["app.kubernetes.io/name"],
		"traefik"
	);
	assert_eq!(
		ingress[1]["from"][0]["namespaceSelector"]["matchLabels"]["app.kubernetes.io/managed-by"],
		"leptoskit-cloud"
	);

	// The hub isn't a platform namespace: the others don't admit it, but
	// the shared Postgres does on 5432, and the cluster's DNS on 53.
	for policy in docs
		.iter()
		.filter(|d| d["kind"] == "NetworkPolicy" && d["metadata"]["name"] == "platform-ingress")
	{
		assert_ne!(policy["metadata"]["namespace"], "leptoskit-notifications");
		assert!(
			!policy.to_string().contains("leptoskit-notifications"),
			"{policy}"
		);
	}
	let postgres = find("NetworkPolicy", "notifications-hub", "database");
	assert_eq!(
		postgres["spec"]["ingress"][0]["ports"],
		serde_json::json!([{"protocol": "TCP", "port": 5432}])
	);
	let dns = find("NetworkPolicy", "notifications-dns", "kube-system");
	assert_eq!(
		dns["spec"]["ingress"][0]["from"][0]["namespaceSelector"]["matchLabels"]["kubernetes.io/metadata.name"],
		"leptoskit-notifications"
	);

	let required = find("ConfigMap", "required-secrets", "kube-system");
	let required: Value =
		serde_json::from_str(required["data"]["requirements.json"].as_str().unwrap()).unwrap();
	assert!(required.as_array().unwrap().iter().any(|entry| {
		entry["namespace"] == "leptoskit-notifications" && entry["name"] == "hub-pairing"
	}));
}

#[test]
fn without_a_notifications_image_there_is_no_hub() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	config.workers.as_mut().unwrap().notifications_image = None;

	for content in addons::generate(&config).unwrap().values() {
		assert!(!content.contains("leptoskit-notifications"), "{content}");
	}

	config.workers.as_mut().unwrap().notifications_image =
		Some("ghcr.io/leptoskit/leptoskit/leptoskit-cloud-notifications:latest".to_owned());
	assert!(addons::generate(&config).is_err());
}

/// A sharded hub is one independently pairing state per replica, so the code
/// it is rendered with must pair once per shard: `uses` names the shard
/// count, and each pod derives its shard from its `StatefulSet` ordinal. An
/// unsharded hub is one state, and its code pairs once.
#[test]
fn a_sharded_hub_gets_a_pairing_code_for_every_shard() {
	let hub_pairing = |config: &PlatformConfig| {
		let docs: Vec<Value> = addons::generate(config)
			.unwrap()
			.values()
			.map(|content| serde_json::from_str(content).unwrap())
			.collect();
		let required = docs
			.iter()
			.find(|d| d["kind"] == "ConfigMap" && d["metadata"]["name"] == "required-secrets")
			.expect("required-secrets");
		let required: Value =
			serde_json::from_str(required["data"]["requirements.json"].as_str().unwrap()).unwrap();
		let entry = required
			.as_array()
			.unwrap()
			.iter()
			.find(|entry| {
				entry["namespace"] == "leptoskit-notifications" && entry["name"] == "hub-pairing"
			})
			.expect("hub-pairing")
			.clone();
		let hub = docs
			.iter()
			.find(|d| {
				(d["kind"] == "StatefulSet" || d["kind"] == "Deployment")
					&& d["metadata"]["name"] == "hub"
					&& d["metadata"]["namespace"] == "leptoskit-notifications"
			})
			.expect("hub")
			.clone();
		(entry, hub)
	};

	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	config.scaling.notifications_shards = Some(4);
	let (entry, hub) = hub_pairing(&config);

	// Four independently pairing states: one `StatefulSet` replica each,
	// with its own state volume.
	assert_eq!(hub["kind"], "StatefulSet");
	assert_eq!(hub["spec"]["replicas"], 4);
	let claims = hub["spec"]["volumeClaimTemplates"].as_array().unwrap();
	assert_eq!(claims.len(), 1);
	assert_eq!(claims[0]["metadata"]["name"], "state");

	// Each pod derives its shard from its `StatefulSet` ordinal.
	let env = hub["spec"]["template"]["spec"]["containers"][0]["env"]
		.as_array()
		.unwrap();
	let pod_name = env
		.iter()
		.find(|e| e["name"] == "POD_NAME")
		.expect("POD_NAME");
	assert_eq!(
		pod_name["valueFrom"]["fieldRef"]["fieldPath"],
		"metadata.name"
	);
	assert!(env.iter().any(|e| {
		e["name"] == "LEPTOSKIT_CLOUD_NOTIFICATIONS_SHARD_COUNT" && e["value"] == "4"
	}));

	// The one code pairs once per shard: as many uses as states.
	assert_eq!(entry["uses"], 4);
	assert!(
		entry["purpose"]
			.as_str()
			.unwrap()
			.contains("one worker per shard")
	);
	assert!(entry["source"].as_str().unwrap().contains("uses = 4"));

	// An unsharded hub is one state, and its code pairs once, as before.
	let unsharded = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let (entry, hub) = hub_pairing(&unsharded);
	assert_eq!(hub["kind"], "Deployment");
	assert_eq!(entry["uses"], 1);
	assert!(
		entry["purpose"]
			.as_str()
			.unwrap()
			.starts_with("One-time pairing code")
	);
}

#[test]
fn every_control_plane_replica_runs_the_sweeper() {
	// A Deployment hands its pod template's environment to every replica, so
	// the replica count can't choose which of them runs the sweeper. Each one
	// is told to run it, and the sweeper's advisory lock lets one sweep at a
	// time.
	let rendered: Vec<(u64, Option<String>)> = [1_u16, 2, 3]
		.into_iter()
		.map(|replicas| {
			let mut config =
				PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
			config.control_plane.as_mut().unwrap().replicas = replicas;
			let docs: Vec<Value> = addons::generate(&config)
				.unwrap()
				.values()
				.map(|content| serde_json::from_str(content).unwrap())
				.collect();
			let control = docs
				.iter()
				.find(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "control")
				.expect("the control Deployment");
			let env = control["spec"]["template"]["spec"]["containers"][0]["env"]
				.as_array()
				.unwrap();
			(
				control["spec"]["replicas"].as_u64().unwrap(),
				env.iter()
					.find(|entry| entry["name"] == "LEPTOSKIT_CLOUD_SWEEPER")
					.and_then(|entry| entry["value"].as_str())
					.map(str::to_owned),
			)
		})
		.collect();
	assert_eq!(
		rendered,
		[
			(1, Some("true".to_owned())),
			(2, Some("true".to_owned())),
			(3, Some("true".to_owned())),
		]
	);
}

/// The control plane keeps its own database apart from the apps', on the
/// image `CloudNativePG` chooses.
#[test]
fn the_postgres_image_reaches_every_shared_cluster_and_no_other() {
	const IMAGE: &str = "ghcr.io/cloudnative-pg/postgis:18-3.7-system-trixie";

	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	config.postgres.shards = 2;
	config.postgres.image = Some(IMAGE.into());
	let images: BTreeMap<String, Option<String>> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str::<Value>(content).unwrap())
		.filter(|doc| doc["kind"] == "Cluster")
		.map(|doc| {
			(
				format!(
					"{}/{}",
					doc["metadata"]["namespace"].as_str().unwrap(),
					doc["metadata"]["name"].as_str().unwrap()
				),
				doc["spec"]["imageName"].as_str().map(str::to_owned),
			)
		})
		.collect();
	assert_eq!(
		images,
		BTreeMap::from([
			("database/shared".to_owned(), Some(IMAGE.to_owned())),
			("database/shared-2".to_owned(), Some(IMAGE.to_owned())),
			("leptoskit-cloud-control/control".to_owned(), None),
		])
	);
}

#[test]
fn shared_postgres_pooler_and_multi_shard_generation() {
	use leptoskit_cloud_platform::config::PoolMode;

	// Default growth config emits shared-pooler-rw targeting Cluster/shared on
	// the platform pool.
	let mut config = PlatformConfig::parse(include_str!("../examples/growth.toml")).unwrap();
	let docs: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let pooler = docs
		.iter()
		.find(|d| d["kind"] == "Pooler" && d["metadata"]["name"] == "shared-pooler-rw")
		.expect("shared-pooler-rw Pooler");
	assert_eq!(pooler["apiVersion"], "postgresql.cnpg.io/v1");
	assert_eq!(pooler["metadata"]["namespace"], "database");
	assert_eq!(pooler["spec"]["cluster"]["name"], "shared");
	assert_eq!(pooler["spec"]["type"], "rw");
	assert_eq!(pooler["spec"]["instances"], 2);

	assert_eq!(pooler["spec"]["pgbouncer"]["poolMode"], "transaction");
	assert_eq!(
		pooler["spec"]["pgbouncer"]["parameters"]["max_client_conn"],
		"2000"
	);
	assert_eq!(
		pooler["spec"]["pgbouncer"]["parameters"]["default_pool_size"],
		"25"
	);
	assert_eq!(
		pooler["spec"]["pgbouncer"]["parameters"]["max_db_connections"],
		"50"
	);
	assert_eq!(
		pooler["spec"]["pgbouncer"]["parameters"]["ignore_startup_parameters"],
		"extra_float_digits,search_path"
	);
	assert_eq!(
		pooler["spec"]["template"]["spec"]["nodeSelector"]["leptoskit.dev/pool"],
		"platform"
	);

	// Enabling 3 shards with session mode emits shared, shared-2, shared-3 and
	// matching poolers.
	config.postgres.shards = 3;
	config.postgres.pooler.pool_mode = PoolMode::Session;
	config.postgres.pooler.instances = 3;
	let sharded: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let clusters: Vec<&str> = sharded
		.iter()
		.filter(|d| d["kind"] == "Cluster" && d["metadata"]["namespace"] == "database")
		.map(|d| d["metadata"]["name"].as_str().unwrap())
		.collect();
	assert_eq!(clusters, ["shared", "shared-2", "shared-3"]);

	// An app connects to the pooler by name, and the pooler answers with its
	// server's certificate.
	for name in &clusters {
		let cluster = sharded
			.iter()
			.find(|d| d["kind"] == "Cluster" && d["metadata"]["name"] == *name)
			.unwrap();
		assert_eq!(
			cluster["spec"]["certificates"],
			serde_json::json!({"serverAltDNSNames": [
				format!("{name}-pooler-rw"),
				format!("{name}-pooler-rw.database"),
				format!("{name}-pooler-rw.database.svc"),
				format!("{name}-pooler-rw.database.svc.cluster.local"),
			]})
		);
	}

	let poolers: Vec<(&str, &str)> = sharded
		.iter()
		.filter(|d| d["kind"] == "Pooler" && d["metadata"]["namespace"] == "database")
		.map(|d| {
			(
				d["metadata"]["name"].as_str().unwrap(),
				d["spec"]["cluster"]["name"].as_str().unwrap(),
			)
		})
		.collect();
	assert_eq!(
		poolers,
		[
			("shared-pooler-rw", "shared"),
			("shared-2-pooler-rw", "shared-2"),
			("shared-3-pooler-rw", "shared-3"),
		]
	);

	for doc in sharded
		.iter()
		.filter(|d| d["kind"] == "Pooler" && d["metadata"]["namespace"] == "database")
	{
		assert_eq!(doc["spec"]["pgbouncer"]["poolMode"], "session");
		assert_eq!(doc["spec"]["instances"], 3);
	}

	// Each shard gets a distinct WAL archive destination path so shards never
	// overwrite each other.
	let paths: BTreeSet<&str> = sharded
		.iter()
		.filter(|d| d["kind"] == "Cluster" && d["metadata"]["namespace"] == "database")
		.map(|d| {
			d["spec"]["backup"]["barmanObjectStore"]["destinationPath"]
				.as_str()
				.unwrap()
		})
		.collect();
	assert_eq!(paths.len(), 3);

	// Disabling the pooler omits all Pooler manifests.
	config.postgres.pooler.enabled = false;
	let without_pooler: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	assert!(!without_pooler.iter().any(|d| d["kind"] == "Pooler"));
}

#[test]
fn cluster_worker_receives_postgres_storage_limit_arg() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	config.postgres.tenant_storage_limit_mib = 2048;
	let docs: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let worker = docs
		.iter()
		.find(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "cluster-worker")
		.expect("cluster-worker Deployment");
	let args: Vec<&str> = worker["spec"]["template"]["spec"]["containers"][0]["args"]
		.as_array()
		.unwrap()
		.iter()
		.map(|a| a.as_str().unwrap())
		.collect();
	assert!(
		args.windows(2)
			.any(|w| w == ["--postgres-storage-limit-mib", "2048"]),
		"expected --postgres-storage-limit-mib 2048 in {args:?}"
	);
}

fn assert_cluster_secret_inventory(cluster_key: &str, docs: &[Value]) {
	let namespaces: BTreeSet<&str> = docs
		.iter()
		.filter(|d| d["kind"] == "Namespace")
		.map(|d| d["metadata"]["name"].as_str().unwrap())
		.collect();
	let mut found = BTreeSet::new();
	let mut listed = BTreeSet::new();

	for doc in docs {
		let ns = doc["metadata"]["namespace"]
			.as_str()
			.unwrap_or("cert-manager");

		if doc["metadata"].get("namespace").is_some() {
			assert!(
				namespaces.contains(ns),
				"{cluster_key}: missing Namespace/{ns}"
			);
		}

		if doc["kind"] == "ConfigMap" && doc["metadata"]["name"] == "required-secrets" {
			let entries: Vec<Value> =
				serde_json::from_str(doc["data"]["requirements.json"].as_str().unwrap()).unwrap();

			for entry in entries {
				assert!(listed.insert((
					entry["namespace"].as_str().unwrap().to_owned(),
					entry["name"].as_str().unwrap().to_owned()
				)));
			}
		} else {
			refs(doc, ns, &mut found);
		}

		if doc["kind"] == "HelmChart" {
			let values: Value =
				serde_json::from_str(doc["spec"]["valuesContent"].as_str().unwrap()).unwrap();
			refs(
				&values,
				doc["spec"]["targetNamespace"].as_str().unwrap(),
				&mut found,
			);
		}
	}

	assert_eq!(found, listed, "{cluster_key} secret inventory mismatch");
}

fn assert_scale_1m_cluster_workloads(cluster_key: &str, docs: &[Value]) {
	// Every cluster gets multi-cluster edge (Traefik DaemonSet + 4x
	// cloudflared).
	let traefik = docs
		.iter()
		.find(|d| d["kind"] == "HelmChart" && d["metadata"]["name"] == "traefik")
		.expect("traefik chart on every cluster");
	let traefik_vals: Value =
		serde_json::from_str(traefik["spec"]["valuesContent"].as_str().unwrap()).unwrap();
	assert_eq!(traefik_vals["deployment"]["kind"], "DaemonSet");

	let cf = docs
		.iter()
		.find(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "cloudflared")
		.expect("cloudflared on every cluster");
	assert_eq!(cf["spec"]["replicas"], 4);
	assert_eq!(
		cf["spec"]["template"]["spec"]["containers"][0]["resources"]["limits"]["memory"],
		"512Mi"
	);
	assert_eq!(
		cf["spec"]["template"]["spec"]["containers"][0]["resources"]["limits"]["cpu"],
		"1000m"
	);

	// KEDA HTTP interceptor scales 3..12.
	let keda_http = docs
		.iter()
		.find(|d| d["kind"] == "HelmChart" && d["metadata"]["name"] == "keda-add-ons-http")
		.unwrap();
	let http_vals: Value =
		serde_json::from_str(keda_http["spec"]["valuesContent"].as_str().unwrap()).unwrap();
	assert_eq!(http_vals["interceptor"]["replicas"]["min"], 3);
	assert_eq!(http_vals["interceptor"]["replicas"]["max"], 12);

	// Multi-replica cluster worker uses StatefulSet with concurrency env.
	let cluster_worker = docs
		.iter()
		.find(|d| d["kind"] == "StatefulSet" && d["metadata"]["name"] == "cluster-worker")
		.expect("cluster-worker StatefulSet");
	assert_eq!(cluster_worker["spec"]["replicas"], 2);
	let worker_env = cluster_worker["spec"]["template"]["spec"]["containers"][0]["env"]
		.as_array()
		.unwrap();
	assert!(
		worker_env
			.iter()
			.any(|e| { e["name"] == "LEPTOSKIT_CLOUD_WORKER_CONCURRENCY" && e["value"] == "16" })
	);

	// Sharded notifications hub uses StatefulSet with 4 shards + headless
	// Service.
	let hub = docs
		.iter()
		.find(|d| d["kind"] == "StatefulSet" && d["metadata"]["name"] == "hub")
		.expect("notifications hub StatefulSet");
	assert_eq!(hub["spec"]["replicas"], 4);
	assert_eq!(hub["spec"]["serviceName"], "hub-headless");
	assert!(
		docs.iter()
			.any(|d| d["kind"] == "Service" && d["metadata"]["name"] == "hub-headless")
	);

	// Control plane runs only on primary edge cluster (eu/eu-1) with
	// scaling env vars.
	let has_control = docs
		.iter()
		.any(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "control");
	assert_eq!(has_control, cluster_key == "eu/eu-1");

	if cluster_key == "eu/eu-1" {
		let control_plane = docs
			.iter()
			.find(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "control")
			.unwrap();
		let control_env = control_plane["spec"]["template"]["spec"]["containers"][0]["env"]
			.as_array()
			.unwrap();
		assert!(
			control_env
				.iter()
				.any(|e| e["name"] == "LEPTOSKIT_CLOUD_INVITE_ONLY" && e["value"] == "true")
		);
		assert!(
			control_env.iter().any(|e| {
				e["name"] == "LEPTOSKIT_CLOUD_DB_MAX_CONNECTIONS" && e["value"] == "100"
			})
		);
		assert!(control_env.iter().any(|e| {
			e["name"] == "LEPTOSKIT_CLOUD_HIBERNATION_AFTER_DAYS" && e["value"] == "30"
		}));

		// Build worker StatefulSet on clusters with build nodes uses
		// hardened-container.
		let build_worker = docs
			.iter()
			.find(|d| d["kind"] == "StatefulSet" && d["metadata"]["name"] == "build-worker")
			.expect("build-worker StatefulSet");
		assert_eq!(build_worker["spec"]["replicas"], 4);
		assert_eq!(
			build_worker["spec"]["template"]["spec"]["securityContext"]["seccompProfile"]["type"],
			"RuntimeDefault"
		);
		assert_eq!(
			build_worker["spec"]["template"]["spec"]["containers"][0]["env"][0]["value"],
			"hardened-container"
		);
	}
}

#[test]
fn scale_1m_addons_and_per_cluster_secret_inventory_agree() {
	let config = PlatformConfig::parse(include_str!("../examples/scale-1m.toml")).unwrap();
	let files = addons::generate(&config).unwrap();

	let mut by_cluster: BTreeMap<String, Vec<Value>> = BTreeMap::new();

	for (path, content) in &files {
		let prefix = path.split("/addons/").next().unwrap().to_owned();
		by_cluster
			.entry(prefix)
			.or_default()
			.push(serde_json::from_str(content).unwrap());
	}

	assert_eq!(
		by_cluster.keys().map(String::as_str).collect::<Vec<_>>(),
		["eu/eu-1", "eu/eu-2", "us/us-1"]
	);

	for (cluster_key, docs) in &by_cluster {
		assert_cluster_secret_inventory(cluster_key, docs);
		assert_scale_1m_cluster_workloads(cluster_key, docs);
	}
}

#[test]
fn traefik_replicas_and_hardened_build_sandbox_profile() {
	use leptoskit_cloud_platform::config::BuildSandboxProfile;

	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	config.scaling.traefik_replicas = Some(3);
	config.scaling.build_sandbox_profile = BuildSandboxProfile::HardenedContainer;

	let docs: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let traefik = docs
		.iter()
		.find(|d| d["kind"] == "HelmChart" && d["metadata"]["name"] == "traefik")
		.unwrap();
	let vals: Value =
		serde_json::from_str(traefik["spec"]["valuesContent"].as_str().unwrap()).unwrap();
	assert_eq!(vals["deployment"]["replicas"], 3);

	let bw = docs
		.iter()
		.find(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "build-worker")
		.unwrap();
	assert_eq!(
		bw["spec"]["template"]["spec"]["securityContext"]["seccompProfile"]["type"],
		"RuntimeDefault"
	);
	assert_eq!(
		bw["spec"]["template"]["spec"]["containers"][0]["securityContext"]["allowPrivilegeEscalation"],
		false
	);
	assert_eq!(
		bw["spec"]["template"]["spec"]["containers"][0]["env"][0]["value"],
		"hardened-container"
	);
	assert_eq!(
		bw["spec"]["template"]["spec"]["securityContext"]["appArmorProfile"],
		Value::Null
	);
	assert_eq!(bw["spec"]["template"]["spec"]["hostUsers"], Value::Null);
	assert_eq!(
		bw["spec"]["template"]["spec"]["initContainers"],
		Value::Null
	);
}

#[test]
fn external_microvm_build_sandbox_profile_is_refused_as_undelivered() {
	use leptoskit_cloud_platform::config::BuildSandboxProfile;

	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	config.scaling.build_sandbox_profile = BuildSandboxProfile::ExternalMicroVm;

	// Nothing ships a microVM runner in the build-worker image, so the
	// profile would generate build workers that run tenant builds
	// unsandboxed: validation must refuse it by name instead.
	let refused = config
		.validate()
		.expect_err("external-microvm must be refused");
	assert!(
		refused.to_string().contains("external-microvm")
			&& refused.to_string().contains("unsandboxed"),
		"{refused}"
	);
	assert!(addons::generate(&config).is_err());
}

/// The container that runs an organisation's code has the caches and nothing
/// else, and the worker beside it, which has the credentials, runs under the
/// default profiles.
fn builds_run_apart_from_the_worker(pod: &Value) {
	assert_eq!(pod["hostUsers"], false);
	assert_eq!(pod["automountServiceAccountToken"], false);
	assert_eq!(
		pod["securityContext"]["seccompProfile"]["type"],
		"RuntimeDefault"
	);
	assert_eq!(pod["securityContext"]["appArmorProfile"], Value::Null);
	let mounts = |container: &Value| -> Vec<String> {
		container["volumeMounts"]
			.as_array()
			.unwrap()
			.iter()
			.map(|mount| mount["name"].as_str().unwrap().to_owned())
			.collect()
	};

	let daemon = &pod["initContainers"][0];
	assert_eq!(daemon["name"], "build-daemon");
	assert_eq!(daemon["restartPolicy"], "Always");
	assert_eq!(daemon["env"], Value::Null);
	assert_eq!(mounts(daemon), ["cache", "sockets"]);
	assert_eq!(daemon["securityContext"]["procMount"], "Unmasked");
	assert_eq!(
		daemon["securityContext"]["seccompProfile"]["type"],
		"Unconfined"
	);
	assert_eq!(
		daemon["securityContext"]["appArmorProfile"]["type"],
		"Unconfined"
	);

	let worker = &pod["containers"][0];
	assert_eq!(worker["name"], "build-worker");
	assert_eq!(worker["image"], daemon["image"]);
	assert_eq!(mounts(worker), ["state", "workspace", "sockets"]);
	assert_eq!(
		worker["securityContext"],
		serde_json::json!({
			"allowPrivilegeEscalation": false,
			"capabilities": {"drop": ["ALL"]}
		})
	);
	let socket = daemon["args"][2].as_str().unwrap();
	assert!(
		worker["args"]
			.as_array()
			.unwrap()
			.windows(4)
			.any(|args| args == ["--build-arg", "--daemon", "--build-arg", socket])
	);
}

#[test]
fn web_assets_public_url_wires_traefik_cdn_build_worker_and_tofu_r2_domain() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();

	// Reject insecure, path-bearing, or credential-bearing URLs.
	for bad in [
		"http://assets.example.com",
		"https://assets.example.com/pkg",
		"https://user:pass@assets.example.com",
	] {
		config.object_storage.web_assets_public_url = Some(bad.to_owned());
		assert!(config.validate().is_err(), "must reject {bad}");
	}

	config.object_storage.web_assets_public_url = Some("https://assets.example.com".to_owned());
	config.validate().unwrap();

	let files = addons::generate(&config).unwrap();
	let docs: Vec<Value> = files
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();

	// Secret inventory must stay completely consistent with the new
	// build-worker S3 credential secretKeyRef.
	assert_cluster_secret_inventory("eu/launch", &docs);

	let profile = docs
		.iter()
		.find(|d| d["kind"] == "ConfigMap" && d["metadata"]["name"] == "cluster-profile")
		.unwrap();
	let runtime: Value =
		serde_json::from_str(profile["data"]["profile.json"].as_str().unwrap()).unwrap();
	assert_eq!(
		runtime["web_assets_public_url"],
		"https://assets.example.com"
	);

	// Build worker receives bucket, public URL, S3 endpoint/region, and
	// credentials.
	let bw = docs
		.iter()
		.find(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "build-worker")
		.expect("build-worker");
	builds_run_apart_from_the_worker(&bw["spec"]["template"]["spec"]);
	let bw_env = bw["spec"]["template"]["spec"]["containers"][0]["env"]
		.as_array()
		.unwrap();
	assert!(bw_env.iter().any(|e| {
		e["name"] == "LEPTOSKIT_CLOUD_WEB_ASSETS_BUCKET" && e["value"] == "example-assets"
	}));
	assert!(bw_env.iter().any(|e| {
		e["name"] == "LEPTOSKIT_CLOUD_WEB_ASSETS_PUBLIC_URL"
			&& e["value"] == "https://assets.example.com"
	}));
	assert!(bw_env.iter().any(|e| {
		e["name"] == "LEPTOSKIT_BUILD_WEB_ASSETS_S3_ENDPOINT"
			&& e["value"] == "https://s3.example.com"
	}));
	assert!(
		bw_env
			.iter()
			.any(|e| e["name"] == "LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID")
	);

	// OpenTofu emits cloudflare_r2_custom_domain and web_assets_public_url
	// output.
	let tf_files = leptoskit_cloud_platform::tofu::generate(&config).unwrap();
	let tf: Value = serde_json::from_str(&tf_files["eu/launch/main.tf.json"]).unwrap();
	assert_eq!(
		tf["resource"]["cloudflare_r2_custom_domain"]["web_assets"]["bucket_name"],
		"example-assets"
	);
	assert_eq!(
		tf["resource"]["cloudflare_r2_custom_domain"]["web_assets"]["domain"],
		"assets.example.com"
	);
	assert_eq!(
		tf["output"]["web_assets_public_url"]["value"],
		"https://assets.example.com"
	);
}

#[test]
fn multi_shard_postgres_wires_cluster_worker_args_env_ca_and_secret_inventory() {
	// Single-shard baseline omits --postgres-shard flags and shard secrets.
	let baseline = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let baseline_docs: Vec<Value> = addons::generate(&baseline)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let baseline_worker = baseline_docs
		.iter()
		.find(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "cluster-worker")
		.expect("baseline cluster-worker");
	let baseline_args: Vec<&str> =
		baseline_worker["spec"]["template"]["spec"]["containers"][0]["args"]
			.as_array()
			.unwrap()
			.iter()
			.map(|v| v.as_str().unwrap())
			.collect();
	assert!(!baseline_args.contains(&"--postgres-shard"));

	// Multi-shard (shards = 4) wires shared-2..shared-4 args, env vars, CA
	// mounts, and required-secrets entries consistently.
	let scale = PlatformConfig::parse(include_str!("../examples/scale-1m.toml")).unwrap();
	let files = addons::generate(&scale).unwrap();
	let eu1_docs: Vec<Value> = files
		.iter()
		.filter(|(path, _)| path.starts_with("eu/eu-1/addons/"))
		.map(|(_, content)| serde_json::from_str(content).unwrap())
		.collect();
	assert_cluster_secret_inventory("eu/eu-1", &eu1_docs);

	let worker = eu1_docs
		.iter()
		.find(|d| d["kind"] == "StatefulSet" && d["metadata"]["name"] == "cluster-worker")
		.expect("scale-1m cluster-worker StatefulSet");
	let container = &worker["spec"]["template"]["spec"]["containers"][0];
	let args: Vec<&str> = container["args"]
		.as_array()
		.unwrap()
		.iter()
		.map(|v| v.as_str().unwrap())
		.collect();
	let env = container["env"].as_array().unwrap();
	let mounts = container["volumeMounts"].as_array().unwrap();

	for shard in 2..=4 {
		let name = format!("shared-{shard}");
		let ca_arg = format!("{name}=/etc/leptoskit/postgres-ca-{name}/ca.crt");
		let env_name = format!("LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL_SHARED_{shard}");
		let secret_name = format!("cluster-worker-postgres-{name}");
		assert!(
			args.windows(2)
				.any(|w| w == ["--postgres-shard", name.as_str()]),
			"missing --postgres-shard {name} in {args:?}"
		);
		assert!(
			args.windows(2)
				.any(|w| w == ["--postgres-shard-ca", ca_arg.as_str()]),
			"missing --postgres-shard-ca {ca_arg} in {args:?}"
		);
		assert!(
			env.iter().any(|e| {
				e["name"] == env_name && e["valueFrom"]["secretKeyRef"]["name"] == secret_name
			}),
			"missing env {env_name} -> {secret_name}"
		);

		assert!(
			mounts
				.iter()
				.any(|m| m["name"] == format!("postgres-ca-{name}")),
			"missing CA mount for {name}"
		);
	}
}

#[test]
fn a_build_reaches_the_internet_but_no_other_part_of_the_platform() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	assert_eq!(
		platform_a_build_reaches(&config),
		["kube-system", "leptoskit-cloud-control"]
	);

	// With a Zot of the platform's own, a build worker from before the
	// control plane kept images still pushes there.
	config.registry = Registry::Zot {
		auth_secret: "registry-auth".into(),
		expose_ingress: false,
		frozen: false,
	};
	assert_eq!(
		platform_a_build_reaches(&config),
		["kube-system", "leptoskit-cloud-control", "registry"]
	);
}

/// The platform's namespaces the build worker's policy lets a build reach.
fn platform_a_build_reaches(config: &PlatformConfig) -> Vec<String> {
	let docs: Vec<Value> = addons::generate(config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();
	let policy = docs
		.iter()
		.find(|d| d["kind"] == "NetworkPolicy" && d["metadata"]["name"] == "build-worker-egress")
		.expect("the build worker's policy");
	let worker = docs
		.iter()
		.find(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "build-worker")
		.unwrap();
	assert_eq!(policy["metadata"]["namespace"], "kube-system");
	assert_eq!(policy["spec"]["policyTypes"], serde_json::json!(["Egress"]));
	assert_eq!(
		policy["spec"]["podSelector"]["matchLabels"],
		worker["spec"]["template"]["metadata"]["labels"]
	);

	let to: Vec<&Value> = policy["spec"]["egress"]
		.as_array()
		.unwrap()
		.iter()
		.map(|rule| &rule["to"][0])
		.collect();
	let internet = to
		.iter()
		.find(|to| to["ipBlock"]["cidr"] == "0.0.0.0/0")
		.unwrap();
	let blocked = internet["ipBlock"]["except"].as_array().unwrap();
	for private in [
		"0.0.0.0/8",
		"10.0.0.0/8",
		"100.64.0.0/10",
		"127.0.0.0/8",
		"169.254.0.0/16",
		"172.16.0.0/12",
		"192.168.0.0/16",
	] {
		assert!(blocked.contains(&Value::from(private)), "{private}");
	}
	let control_peer = to
		.iter()
		.find(|to| {
			to["namespaceSelector"]["matchLabels"]["kubernetes.io/metadata.name"]
				== "leptoskit-cloud-control"
		})
		.expect("build-worker egress rule to leptoskit-cloud-control");
	assert_eq!(
		control_peer["podSelector"]["matchLabels"]["app"],
		"leptoskit-cloud-control"
	);
	to.iter()
		.filter_map(|to| {
			to["namespaceSelector"]["matchLabels"]["kubernetes.io/metadata.name"].as_str()
		})
		.map(str::to_owned)
		.collect()
}

/// Images stay with the control plane unless the operator names a registry
/// of their own.
#[test]
fn the_control_plane_is_told_where_images_go() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let told = |config: &PlatformConfig| -> Vec<(String, String)> {
		addons::generate(config)
			.unwrap()
			.values()
			.map(|content| serde_json::from_str::<Value>(content).unwrap())
			.find(|d| d["kind"] == "Deployment" && d["metadata"]["name"] == "control")
			.expect("the control plane")["spec"]["template"]["spec"]["containers"][0]["env"]
			.as_array()
			.unwrap()
			.iter()
			.filter(|variable| {
				["LEPTOSKIT_CLOUD_IMAGES", "LEPTOSKIT_CLOUD_REGISTRY"]
					.contains(&variable["name"].as_str().unwrap())
			})
			.map(|variable| {
				(
					variable["name"].as_str().unwrap().to_owned(),
					variable["value"].as_str().unwrap().to_owned(),
				)
			})
			.collect()
	};
	let cloud = [("LEPTOSKIT_CLOUD_IMAGES".to_owned(), "cloud".to_owned())];
	assert_eq!(told(&config), cloud);

	config.registry = Registry::Zot {
		auth_secret: "registry-auth".into(),
		expose_ingress: false,
		frozen: false,
	};
	assert_eq!(told(&config), cloud);

	config.registry = Registry::External {
		host: "registry.example.com".into(),
		pull_secret: "pull-credentials".into(),
	};
	assert_eq!(
		told(&config),
		[
			("LEPTOSKIT_CLOUD_IMAGES".to_owned(), "registry".to_owned()),
			(
				"LEPTOSKIT_CLOUD_REGISTRY".to_owned(),
				"registry.example.com/leptoskit".to_owned()
			),
		]
	);
}

/// The documents of a declaration, by kind and name.
fn named(config: &PlatformConfig) -> BTreeMap<(String, String), Value> {
	addons::generate(config)
		.unwrap()
		.values()
		.map(|text| {
			let document: Value = serde_json::from_str(text).unwrap();
			let said = |value: &Value| value.as_str().unwrap().to_owned();
			(
				(said(&document["kind"]), said(&document["metadata"]["name"])),
				document,
			)
		})
		.collect()
}

/// A write-ahead log alone restores nothing.
#[test]
fn every_database_is_backed_up_in_full() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	config.postgres.shards = 2;
	let documents = named(&config);
	let databases = documents
		.iter()
		.filter(|((kind, _), document)| {
			kind == "Cluster" && document["apiVersion"] == "postgresql.cnpg.io/v1"
		})
		.map(|((_, name), database)| (name, database))
		.collect::<Vec<_>>();
	assert_eq!(databases.len(), 3);

	for (name, database) in databases {
		let backup = &documents[&("ScheduledBackup".to_owned(), format!("{name}-daily"))];
		assert_eq!(
			backup["metadata"]["namespace"],
			database["metadata"]["namespace"]
		);
		assert_eq!(backup["spec"]["cluster"]["name"], **name);
		assert_eq!(backup["spec"]["immediate"], true);
	}
}

/// Traefik answers a route with `tls` only over TLS, and a tunnel comes in
/// without it.
#[test]
fn the_relay_answers_the_way_the_edge_comes_in() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let route = |config: &PlatformConfig| {
		let spec = named(config)[&("IngressRoute".to_owned(), "relay".to_owned())]["spec"].clone();
		(spec["entryPoints"].clone(), spec.get("tls").cloned())
	};
	assert_eq!(route(&config), (serde_json::json!(["web"]), None));

	config.edge.mode = EdgeMode::Https;
	config.edge.cloudflare_cidrs = CLOUDFLARE_CIDRS.iter().map(|&cidr| cidr.into()).collect();
	assert_eq!(
		route(&config),
		(
			serde_json::json!(["websecure"]),
			Some(serde_json::json!({}))
		)
	);
}

#[test]
fn a_frozen_zot_is_left_alone_and_still_let_through() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let zot = |frozen| Registry::Zot {
		auth_secret: "registry-auth".into(),
		expose_ingress: false,
		frozen,
	};
	config.registry = zot(false);
	let mut managed = named(&config);
	config.registry = zot(true);
	let frozen = named(&config);

	let chart = ("HelmChart".to_owned(), "zot".to_owned());
	assert!(managed.remove(&chart).is_some());
	assert_eq!(frozen, managed);
}

#[test]
fn the_control_plane_s_backups_can_have_a_key_of_their_own() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	config.control_plane.as_mut().unwrap().backup_secret = Some("control-backups".into());
	let documents = named(&config);
	let keys = |cluster: &str| {
		documents[&("Cluster".to_owned(), cluster.to_owned())]["spec"]["backup"]["barmanObjectStore"]
			["s3Credentials"]
			.clone()
	};
	assert_eq!(
		keys("control"),
		serde_json::json!({
			"accessKeyId": {"name": "control-backups", "key": "ACCESS_KEY_ID"},
			"secretAccessKey": {"name": "control-backups", "key": "SECRET_ACCESS_KEY"}
		})
	);
	assert_eq!(keys("shared")["accessKeyId"]["name"], "object-storage");
	assert!(
		documents[&("ConfigMap".to_owned(), "required-secrets".to_owned())]["data"]
			["requirements.json"]
			.as_str()
			.unwrap()
			.contains("control-backups")
	);
}

#[test]
fn a_tunnel_that_ends_tls_needs_no_certificate_at_the_origin() {
	let mut config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	config.addons.cloudflare_api_secret = None;
	let documents = named(&config);

	for kind in ["ClusterIssuer", "Certificate", "TLSStore"] {
		assert!(documents.keys().all(|(of, _)| of != kind), "{kind}");
	}
	let secrets = &documents[&("ConfigMap".to_owned(), "required-secrets".to_owned())]["data"]["requirements.json"];
	assert!(!secrets.as_str().unwrap().contains("api-token"));
	assert!(secrets.as_str().unwrap().contains("cloudflare-tunnel"));

	config.registry = Registry::Zot {
		auth_secret: "registry-auth".into(),
		expose_ingress: true,
		frozen: false,
	};
	let error = addons::generate(&config).unwrap_err().to_string();
	assert!(error.contains("cloudflare_api_secret"), "{error}");
}

#[test]
fn a_release_may_start_an_update_and_nothing_else() {
	let declaration = format!(
		"image_pull_secret = \"platform-pull\"\n{}\n[updates]\n",
		include_str!("../examples/full-stack.toml")
	);
	let config = PlatformConfig::parse(&declaration).unwrap();
	let documents: Vec<Value> = addons::generate(&config)
		.unwrap()
		.into_iter()
		.filter(|(path, _)| path.contains("/70-updates-"))
		.map(|(_, text)| serde_json::from_str(&text).unwrap())
		.collect();
	let place = |kind: &str, name: &str| {
		documents
			.iter()
			.position(|document| document["kind"] == kind && document["metadata"]["name"] == name)
			.unwrap_or_else(|| panic!("no {kind}/{name}"))
	};

	// It may only read the template, start Jobs and follow them.
	let role = &documents[place("Role", "leptoskit-release-updates")];
	assert_eq!(role["metadata"]["namespace"], "leptoskit-platform");
	for rule in role["rules"].as_array().unwrap() {
		for verb in rule["verbs"].as_array().unwrap() {
			let verb = verb.as_str().unwrap();
			assert!(
				matches!(verb, "get" | "list" | "watch" | "create"),
				"{rule}"
			);
			assert!(verb != "create" || rule["resources"] == serde_json::json!(["jobs"]));
		}
		assert_ne!(rule["resources"], serde_json::json!(["secrets"]));
	}

	// And the Jobs are held to the template before that is allowed.
	let policy = place("ValidatingAdmissionPolicy", "leptoskit-release-updates");
	let policy_binding = place(
		"ValidatingAdmissionPolicyBinding",
		"leptoskit-release-updates",
	);
	let binding = place("RoleBinding", "leptoskit-release-updates");
	assert!(policy < binding && policy_binding < binding);
	assert_eq!(
		documents[policy]["spec"]["matchConditions"][0]["expression"],
		"request.userInfo.username == 'leptoskit-release'"
	);
	assert_eq!(
		documents[policy_binding]["spec"]["validationActions"],
		serde_json::json!(["Deny"])
	);
	assert_eq!(
		documents[binding]["subjects"][0]["name"],
		"leptoskit-release"
	);

	// The template sleeps, and runs the image the cluster has.
	let template = &documents[place("CronJob", "platform-update")];
	assert_eq!(template["spec"]["suspend"], true);
	let pod = &template["spec"]["jobTemplate"]["spec"]["template"]["spec"];
	assert_eq!(
		pod["containers"][0]["image"],
		config.workers.as_ref().unwrap().cluster_image
	);
	assert_eq!(pod["imagePullSecrets"][0]["name"], "platform-pull");
}

#[test]
fn the_declaration_is_kept_as_written_and_apart_from_the_generated_files() {
	let declaration = format!(
		"# A note of the operator's.\n{}\n[updates]\n",
		include_str!("../examples/full-stack.toml")
	);
	let config = PlatformConfig::parse(&declaration).unwrap();
	let kept = addons::declarations(&config, &declaration).unwrap();
	assert_eq!(kept.len(), 1);
	let (path, text) = kept.first_key_value().unwrap();
	assert!(!addons::generate(&config).unwrap().contains_key(path));
	let document: Value = serde_json::from_str(text).unwrap();
	assert_eq!(document["data"]["platform.toml"], declaration);
}

fn find_doc<'a>(docs: &'a [Value], kind: &str, name: &str, namespace: &str) -> &'a Value {
	docs.iter()
		.find(|d| {
			d["kind"] == kind
				&& d["metadata"]["name"] == name
				&& d["metadata"]["namespace"] == namespace
		})
		.unwrap_or_else(|| panic!("{kind}/{name} in {namespace}"))
}

const DNS_PORT: u16 = 53;
const HTTPS_PORT: u16 = 443;
const POSTGRES_PORT: u16 = 5432;
const KUBE_API_PORT: u16 = 6443;
const CNPG_STATUS_PORT: u16 = 8000;
const CONTROL_HTTP_PORT: u16 = 8080;
const CNPG_METRICS_PORT: u16 = 9127;

#[test]
fn control_plane_http_ingress_is_scoped_and_excluded_from_platform_peer_group() {
	let config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let docs: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();

	let platform_policies: Vec<&Value> = docs
		.iter()
		.filter(|d| d["kind"] == "NetworkPolicy" && d["metadata"]["name"] == "platform-ingress")
		.collect();
	assert!(!platform_policies.is_empty());

	for policy in &platform_policies {
		assert_ne!(policy["metadata"]["namespace"], "leptoskit-cloud-control");
		assert!(
			!policy.to_string().contains("leptoskit-cloud-control"),
			"platform-ingress must not include leptoskit-cloud-control: {policy}"
		);
	}

	let deny = find_doc(
		&docs,
		"NetworkPolicy",
		"default-deny-ingress",
		"leptoskit-cloud-control",
	);
	assert_eq!(deny["spec"]["podSelector"], serde_json::json!({}));
	assert_eq!(deny["spec"]["policyTypes"], serde_json::json!(["Ingress"]));
	assert!(deny["spec"].get("ingress").is_none());

	let control_ingress = find_doc(
		&docs,
		"NetworkPolicy",
		"control-ingress",
		"leptoskit-cloud-control",
	);
	assert_eq!(
		control_ingress["spec"]["podSelector"]["matchLabels"]["app"],
		"leptoskit-cloud-control"
	);
	let rules = control_ingress["spec"]["ingress"].as_array().unwrap();
	assert_eq!(rules.len(), 1);
	assert_eq!(
		rules[0]["ports"],
		serde_json::json!([{"protocol": "TCP", "port": CONTROL_HTTP_PORT}])
	);

	let callers = rules[0]["from"].as_array().unwrap();
	for expected in [
		serde_json::json!({
			"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}},
			"podSelector": {"matchLabels": {"app.kubernetes.io/name": "traefik"}}
		}),
		serde_json::json!({"podSelector": {"matchLabels": {"app": "leptoskit-cloud-relay"}}}),
		serde_json::json!({
			"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}},
			"podSelector": {"matchLabels": {"app": "leptoskit-cloud-cluster-worker"}}
		}),
		serde_json::json!({
			"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}},
			"podSelector": {"matchLabels": {"app": "leptoskit-cloud-build-worker"}}
		}),
		serde_json::json!({
			"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "leptoskit-notifications"}},
			"podSelector": {"matchLabels": {"app": "leptoskit-cloud-notifications"}}
		}),
		serde_json::json!({
			"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "leptoskit-analytics"}}
		}),
	] {
		assert!(
			callers.contains(&expected),
			"missing control-ingress caller {expected} in {callers:?}"
		);
	}

	assert_eq!(callers.len(), 6);

	let relay_ingress = find_doc(
		&docs,
		"NetworkPolicy",
		"relay-ingress",
		"leptoskit-cloud-control",
	);
	assert_eq!(
		relay_ingress["spec"]["podSelector"]["matchLabels"]["app"],
		"leptoskit-cloud-relay"
	);
	assert_eq!(
		relay_ingress["spec"]["ingress"],
		serde_json::json!([{
			"from": [{
				"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}},
				"podSelector": {"matchLabels": {"app.kubernetes.io/name": "traefik"}}
			}],
			"ports": [{"protocol": "TCP", "port": CONTROL_HTTP_PORT}]
		}])
	);
}

#[test]
fn control_plane_postgres_blocks_kube_system_and_worker_ingress() {
	let config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let docs: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();

	let db_ingress = find_doc(
		&docs,
		"NetworkPolicy",
		"control-db-ingress",
		"leptoskit-cloud-control",
	);
	assert_eq!(
		db_ingress["spec"]["podSelector"]["matchLabels"]["cnpg.io/cluster"],
		"control"
	);

	let db_text = db_ingress.to_string();
	for forbidden in [
		"kube-system",
		"leptoskit-cloud-cluster-worker",
		"leptoskit-cloud-build-worker",
		"leptoskit-cloud-relay",
		"database",
		"leptoskit-notifications",
	] {
		assert!(
			!db_text.contains(forbidden),
			"control-db-ingress must not admit {forbidden}: {db_ingress}"
		);
	}

	let db_rules = db_ingress["spec"]["ingress"].as_array().unwrap();
	assert_eq!(db_rules.len(), 3);

	assert_eq!(
		db_rules[0],
		serde_json::json!({
			"from": [
				{"podSelector": {"matchLabels": {"app": "leptoskit-cloud-control"}}},
				{"podSelector": {"matchLabels": {"app": "control-migrate"}}}
			],
			"ports": [{"protocol": "TCP", "port": POSTGRES_PORT}]
		})
	);
	assert_eq!(
		db_rules[1],
		serde_json::json!({
			"from": [{"podSelector": {"matchLabels": {"cnpg.io/cluster": "control"}}}],
			"ports": [
				{"protocol": "TCP", "port": POSTGRES_PORT},
				{"protocol": "TCP", "port": CNPG_STATUS_PORT}
			]
		})
	);
	assert_eq!(
		db_rules[2],
		serde_json::json!({
			"from": [{"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "cnpg-system"}}}],
			"ports": [
				{"protocol": "TCP", "port": POSTGRES_PORT},
				{"protocol": "TCP", "port": CNPG_STATUS_PORT},
				{"protocol": "TCP", "port": CNPG_METRICS_PORT}
			]
		})
	);

	let dns = find_doc(&docs, "NetworkPolicy", "control-dns", "kube-system");
	assert_eq!(
		dns["spec"]["podSelector"]["matchLabels"]["k8s-app"],
		"kube-dns"
	);
	assert_eq!(
		dns["spec"]["ingress"][0]["from"][0]["namespaceSelector"]["matchLabels"]["kubernetes.io/metadata.name"],
		"leptoskit-cloud-control"
	);
}

#[test]
fn cluster_worker_has_scoped_egress_network_policy() {
	let config = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	let docs: Vec<Value> = addons::generate(&config)
		.unwrap()
		.values()
		.map(|content| serde_json::from_str(content).unwrap())
		.collect();

	let worker = find_doc(&docs, "Deployment", "cluster-worker", "kube-system");
	let policy = find_doc(
		&docs,
		"NetworkPolicy",
		"cluster-worker-egress",
		"kube-system",
	);
	assert_eq!(policy["spec"]["policyTypes"], serde_json::json!(["Egress"]));
	assert_eq!(
		policy["spec"]["podSelector"]["matchLabels"],
		worker["spec"]["template"]["metadata"]["labels"]
	);

	let egress = policy["spec"]["egress"].as_array().unwrap();
	assert!(egress.iter().any(|rule| {
		rule["to"][0]["namespaceSelector"]["matchLabels"]["kubernetes.io/metadata.name"]
			== "kube-system"
			&& rule["to"][0]["podSelector"]["matchLabels"]["k8s-app"] == "kube-dns"
			&& rule["ports"]
				== serde_json::json!([
					{"protocol": "UDP", "port": DNS_PORT},
					{"protocol": "TCP", "port": DNS_PORT}
				])
	}));
	assert!(egress.iter().any(|rule| {
		rule["to"] == serde_json::json!([{"ipBlock": {"cidr": "10.43.0.1/32"}}])
			&& rule["ports"] == serde_json::json!([{"protocol": "TCP", "port": HTTPS_PORT}])
	}));
	assert!(egress.iter().any(|rule| {
		rule["to"] == serde_json::json!([{"ipBlock": {"cidr": "203.0.113.10/32"}}])
			&& rule["ports"] == serde_json::json!([{"protocol": "TCP", "port": KUBE_API_PORT}])
	}));
	assert!(egress.iter().any(|rule| {
		rule["to"]
			== serde_json::json!([{"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "database"}}}])
			&& rule["ports"] == serde_json::json!([{"protocol": "TCP", "port": POSTGRES_PORT}])
	}));
	assert!(egress.iter().any(|rule| {
		rule["to"]
			== serde_json::json!([{
				"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "leptoskit-cloud-control"}},
				"podSelector": {"matchLabels": {"app": "leptoskit-cloud-control"}}
			}])
			&& rule["ports"] == serde_json::json!([{"protocol": "TCP", "port": CONTROL_HTTP_PORT}])
	}));

	let internet = egress
		.iter()
		.find(|rule| rule["to"][0]["ipBlock"]["cidr"] == "0.0.0.0/0")
		.expect("internet HTTPS egress rule");
	assert_eq!(
		internet["ports"],
		serde_json::json!([{"protocol": "TCP", "port": HTTPS_PORT}])
	);

	let except = internet["to"][0]["ipBlock"]["except"].as_array().unwrap();
	for cidr in [
		"0.0.0.0/8",
		"10.0.0.0/8",
		"100.64.0.0/10",
		"127.0.0.0/8",
		"169.254.0.0/16",
		"172.16.0.0/12",
		"192.168.0.0/16",
		"10.42.0.0/16",
		"10.43.0.0/16",
	] {
		assert!(except.contains(&Value::from(cidr)), "missing {cidr}");
	}

	assert!(!egress.iter().any(|rule| {
		rule["to"].to_string().contains("leptoskit-cloud-control")
			&& rule["ports"].to_string().contains("5432")
	}));
}

#[test]
fn secondary_cluster_worker_egress_omits_control_plane_namespace() {
	let scale = PlatformConfig::parse(include_str!("../examples/scale-1m.toml")).unwrap();
	let scale_files = addons::generate(&scale).unwrap();
	let eu2_policy: Value = scale_files
		.iter()
		.filter(|(path, _)| path.starts_with("eu/eu-2/addons/"))
		.map(|(_, content)| serde_json::from_str::<Value>(content).unwrap())
		.find(|d| d["kind"] == "NetworkPolicy" && d["metadata"]["name"] == "cluster-worker-egress")
		.expect("eu/eu-2 cluster-worker-egress");
	assert!(
		!eu2_policy.to_string().contains("leptoskit-cloud-control"),
		"secondary cluster worker egress should not allow non-existent in-cluster control plane"
	);
}
