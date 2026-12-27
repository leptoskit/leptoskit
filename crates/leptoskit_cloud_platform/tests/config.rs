use leptoskit_cloud_platform::config::PlatformConfig;

#[test]
fn examples_and_defaults_round_trip() {
	for input in [
		include_str!("../examples/launch.toml"),
		include_str!("../examples/growth.toml"),
	] {
		let config = PlatformConfig::parse(input).unwrap();
		let encoded = toml::to_string(&config).unwrap();
		assert_eq!(
			encoded,
			toml::to_string(&PlatformConfig::parse(&encoded).unwrap()).unwrap()
		);
	}
}

#[test]
fn verified_gvisor_pin_defaults_are_coupled() {
	use leptoskit_cloud_platform::config::GVISOR_RELEASE;
	use leptoskit_cloud_platform::config::GVISOR_SHA512;
	let input = include_str!("../examples/launch.toml");
	let input = input
		.lines()
		.filter(|line| !line.starts_with("release =") && !line.starts_with("sha512 ="))
		.collect::<Vec<_>>()
		.join("\n");
	let mut config = PlatformConfig::parse(&input).unwrap();
	assert_eq!(config.isolation.release, GVISOR_RELEASE);
	assert_eq!(config.isolation.sha512, GVISOR_SHA512);
	config.isolation.sha512 = "a".repeat(128);
	assert!(config.validate().is_err());
}

#[test]
fn invalid_inputs_fail_without_echoing_values() {
	let original = include_str!("../examples/launch.toml");
	for (from, to) in [
		("name = \"cloud-example\"", "name = \"../bad\""),
		("https://console.example.com", "http://console.example.com"),
		("10.43.0.0/16", "10.42.0.0/16"),
		("192.0.2.0/24", "0.0.0.0/0"),
		("distribution = \"k3s\"", "distribution = \"other\""),
		("203.0.113.10", "127.0.0.1"),
		("platform = \"systrap\"", "platform = \"unsafe\""),
		("instances = 1", "instances = 0"),
		("mode = \"tunnel\"", "mode = \"https\""),
		("kind = \"kubernetes-secret\"", "kind = \"plaintext\""),
	] {
		assert!(
			PlatformConfig::parse(&original.replace(from, to)).is_err(),
			"{from}"
		);
	}
	let error =
		PlatformConfig::parse(&format!("password = 'secret-sentinel'\n{original}")).unwrap_err();
	assert!(!format!("{error:?}").contains("secret-sentinel"));
}

#[test]
fn ha_and_virtualization_constraints() {
	let original = include_str!("../examples/growth.toml");
	assert!(PlatformConfig::parse(&original.replace("count = 3", "count = 2")).is_err());
	assert!(
		PlatformConfig::parse(&original.replace("platform = \"systrap\"", "platform = \"kvm\""))
			.unwrap_err()
			.to_string()
			.contains("nested virtualization")
	);
}

#[test]
fn required_values_and_rendering_boundaries() {
	let config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
	let original = serde_json::to_value(config).unwrap();
	for (pointer, invalid) in [
		("/name", serde_json::json!("")),
		("/apps_domain", serde_json::json!("invalid")),
		("/default_region", serde_json::json!("missing")),
		("/admin_cidrs", serde_json::json!([])),
		("/admin_cidrs", serde_json::json!(["2001:db8::/32"])),
		("/admin_cidrs", serde_json::json!(["192.0.2.1/24"])),
		("/admin_cidrs", serde_json::json!(["192.0.2.0/33"])),
		("/admin_cidrs", serde_json::json!(["0.0.0.0/0"])),
		("/isolation/runtime_class", serde_json::json!("runc")),
		("/isolation/sha512", serde_json::json!("unverified")),
		("/isolation/release", serde_json::json!("latest")),
		("/isolation/release", serde_json::json!("20261116.x")),
		(
			"/isolation/denied_egress_cidrs",
			serde_json::json!(["not-a-cidr"]),
		),
		(
			"/object_storage/endpoint",
			serde_json::json!("http://s3.example.com"),
		),
		("/object_storage/sources", serde_json::json!("${unsafe}")),
		(
			"/object_storage/credentials/access_key",
			serde_json::json!("bad/key"),
		),
		("/postgres/retention_days", serde_json::json!(0)),
		("/postgres/wal_bucket", serde_json::json!("different")),
		("/postgres/storage_size", serde_json::json!("0Gi")),
		("/edge/account_id", serde_json::json!("invalid")),
		("/edge/zone_id", serde_json::json!("invalid")),
		("/edge/cluster", serde_json::json!("missing")),
		("/addons/keda", serde_json::json!("latest")),
		("/addons/acme_email", serde_json::json!("injected\nline")),
		(
			"/regions/eu/clusters/launch/version",
			serde_json::json!("v0.0.0"),
		),
		(
			"/regions/eu/clusters/launch/service_cidr",
			serde_json::json!("2001:db8::/32"),
		),
		(
			"/regions/eu/clusters/launch/registration_address",
			serde_json::json!("https://bad"),
		),
		(
			"/regions/eu/clusters/launch/nodes/box/public_address",
			serde_json::json!("10.0.0.1"),
		),
		(
			"/regions/eu/clusters/launch/nodes/box/role",
			serde_json::json!("agent"),
		),
	] {
		let mut changed = original.clone();
		*changed.pointer_mut(pointer).unwrap() = invalid;
		let changed: PlatformConfig = serde_json::from_value(changed).unwrap();
		assert!(changed.validate().is_err(), "{pointer}");
	}
}

#[test]
fn cloud_private_network_and_node_groups_are_checked() {
	let config = PlatformConfig::parse(include_str!("../examples/growth.toml")).unwrap();
	let original = serde_json::to_value(config).unwrap();
	for (pointer, invalid) in [
		(
			"/regions/eu/clusters/growth/private_cidr",
			serde_json::json!(null),
		),
		(
			"/regions/eu/clusters/growth/private_cidr",
			serde_json::json!("10.42.0.0/16"),
		),
		(
			"/regions/eu/clusters/growth/private_cidr",
			serde_json::json!("192.0.2.0/24"),
		),
		(
			"/regions/eu/clusters/growth/network_zone",
			serde_json::json!(null),
		),
		(
			"/regions/eu/clusters/growth/nodes/control/count",
			serde_json::json!(0),
		),
		(
			"/regions/eu/clusters/growth/nodes/control/count",
			serde_json::json!(101),
		),
		(
			"/regions/eu/clusters/growth/nodes/control/ssh_key_ids",
			serde_json::json!([]),
		),
		(
			"/regions/eu/clusters/growth/nodes/control/server_type",
			serde_json::json!("bad/type"),
		),
		(
			"/regions/eu/clusters/growth/nodes/control/location",
			serde_json::json!("bad/location"),
		),
		(
			"/regions/eu/clusters/growth/nodes/tenant-b/public_address",
			serde_json::json!("203.0.113.10"),
		),
	] {
		let mut changed = original.clone();
		*changed.pointer_mut(pointer).unwrap() = invalid;
		let changed: PlatformConfig = serde_json::from_value(changed).unwrap();
		assert!(changed.validate().is_err(), "{pointer}");
	}
}

#[test]
fn existing_ha_requires_private_addresses_and_one_provider() {
	let mut config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
	let nodes = &mut config
		.regions
		.get_mut("eu")
		.unwrap()
		.clusters
		.get_mut("launch")
		.unwrap()
		.nodes;

	for (name, address) in [("second", "203.0.113.11"), ("third", "203.0.113.12")] {
		nodes.insert(
			name.into(),
			leptoskit_cloud_platform::config::Node::Existing {
				role: leptoskit_cloud_platform::config::Role::Server,
				pool: leptoskit_cloud_platform::config::Pool::Platform,
				public_address: address.parse().unwrap(),
				private_address: None,
				isolation_platform: None,
			},
		);
	}

	assert!(
		config
			.validate()
			.unwrap_err()
			.to_string()
			.contains("private network")
	);

	for (index, node) in config
		.regions
		.get_mut("eu")
		.unwrap()
		.clusters
		.get_mut("launch")
		.unwrap()
		.nodes
		.values_mut()
		.enumerate()
	{
		if let leptoskit_cloud_platform::config::Node::Existing {
			private_address, ..
		} = node
		{
			*private_address = Some(format!("10.44.0.{}", index + 10).parse().unwrap());
		}
	}
	config.validate().unwrap();
}

#[test]
fn cold_storage_max_connections_and_per_node_isolation() {
	use leptoskit_cloud_platform::config::ColdObjectStorage;
	use leptoskit_cloud_platform::config::CredentialRef;
	use leptoskit_cloud_platform::config::GvisorPlatform;
	use leptoskit_cloud_platform::config::Node;

	let mut config = PlatformConfig::parse(include_str!("../examples/growth.toml")).unwrap();
	// Valid hot/cold split (e.g. R2 hot + B2 cold for WAL/backups).
	config.object_storage.cold = Some(ColdObjectStorage {
		endpoint: "https://s3.us-west-004.backblazeb2.com".into(),
		region: "us-west-004".into(),
		credentials: CredentialRef::KubernetesSecret {
			name: "b2-backups".into(),
			access_key: "ACCESS_KEY_ID".into(),
			secret_key: "SECRET_ACCESS_KEY".into(),
		},
	});
	config.validate().unwrap();
	let (endpoint, region, _) = config.object_storage.backups_store();
	assert_eq!(endpoint, "https://s3.us-west-004.backblazeb2.com");
	assert_eq!(region, "us-west-004");

	// Cold endpoint must be HTTPS.
	config.object_storage.cold.as_mut().unwrap().endpoint = "http://insecure.example.com".into();
	assert!(config.validate().is_err());
	config.object_storage.cold = None;

	// max_connections below 100 is rejected.
	config.postgres.max_connections = 50;
	assert!(config.validate().is_err());
	config.postgres.max_connections = 300;
	config.validate().unwrap();

	// Cloud VM cannot override to kvm, while existing bare-metal nodes can.
	if let Node::HetznerCloud {
		isolation_platform, ..
	} = config
		.regions
		.get_mut("eu")
		.unwrap()
		.clusters
		.get_mut("growth")
		.unwrap()
		.nodes
		.get_mut("control")
		.unwrap()
	{
		*isolation_platform = Some(GvisorPlatform::Kvm);
	}

	assert!(config.validate().is_err());
}

#[test]
fn postgres_pooler_shards_and_storage_limit_validation() {
	use leptoskit_cloud_platform::config::PoolMode;

	let mut config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
	assert!(config.postgres.pooler.enabled);
	assert_eq!(config.postgres.pooler.instances, 2);
	assert_eq!(config.postgres.pooler.pool_mode, PoolMode::Transaction);
	assert_eq!(config.postgres.pooler.max_client_conn, 2000);
	assert_eq!(config.postgres.pooler.default_pool_size, 25);
	assert_eq!(config.postgres.pooler.max_db_connections, 50);
	assert_eq!(config.postgres.tenant_storage_limit_mib, 1024);

	assert_eq!(config.postgres.shards, 1);

	// Custom TOML overrides parse cleanly and round-trip.
	let with_pooler = include_str!("../examples/launch.toml").replace(
		"[postgres]\n",
		"[postgres]\nshards = 3\ntenant_storage_limit_mib = 2048\n",
	) + "\n[postgres.pooler]\nenabled = true\ninstances = 3\npool_mode = \
	                       \"session\"\nmax_client_conn = 4000\ndefault_pool_size = \
	                       40\nmax_db_connections = 80\n";
	let parsed = PlatformConfig::parse(&with_pooler).unwrap();
	parsed.validate().unwrap();
	assert_eq!(parsed.postgres.shards, 3);
	assert_eq!(parsed.postgres.tenant_storage_limit_mib, 2048);
	assert!(parsed.postgres.pooler.enabled);
	assert_eq!(parsed.postgres.pooler.instances, 3);
	assert_eq!(parsed.postgres.pooler.pool_mode, PoolMode::Session);

	assert_eq!(parsed.postgres.pooler.max_client_conn, 4000);
	assert_eq!(parsed.postgres.pooler.default_pool_size, 40);
	assert_eq!(parsed.postgres.pooler.max_db_connections, 80);
	let roundtrip = PlatformConfig::parse(&toml::to_string(&parsed).unwrap()).unwrap();
	assert_eq!(roundtrip.postgres.pooler, parsed.postgres.pooler);
	assert_eq!(roundtrip.postgres.shards, parsed.postgres.shards);
	assert_eq!(
		roundtrip.postgres.tenant_storage_limit_mib,
		parsed.postgres.tenant_storage_limit_mib
	);

	let digest = "18ab".repeat(16);
	for image in [
		"ghcr.io/cloudnative-pg/postgis:18.7-3.7.0-system-trixie".to_owned(),
		format!("registry.example.com:5000/postgis:18-3.7-system-trixie@sha256:{digest}"),
	] {
		config.postgres.image = Some(image);
		config.validate().unwrap();
	}

	for pin in [
		"sha256:18ab".to_owned(),
		format!("sha256:{}", digest.to_uppercase()),
		format!("sha256:{digest}@sha256:{digest}"),
		format!("sha512:{digest}"),
		digest.clone(),
		String::new(),
	] {
		let mut bad = config.clone();
		bad.postgres.image = Some(format!("ghcr.io/cloudnative-pg/postgis:18@{pin}"));
		assert!(bad.validate().is_err(), "{pin}");
	}

	config.postgres.shards = 64;
	config.postgres.tenant_storage_limit_mib = 0;
	config.postgres.pooler.pool_mode = PoolMode::Session;
	config.validate().unwrap();

	let invalid_cases: [fn(&mut PlatformConfig); 11] = [
		|c| c.postgres.image = Some("ghcr.io/cloudnative-pg/postgis".into()),
		|c| c.postgres.image = Some("ghcr.io/cloudnative-pg/postgis:latest".into()),
		|c| c.postgres.image = Some("registry.example.com:5000/postgis".into()),
		|c| {
			c.postgres.image = Some(format!(
				"ghcr.io/cloudnative-pg/postgis@sha256:{}",
				"18ab".repeat(16)
			));
		},
		|c| c.postgres.image = Some(format!("sha256:{}", "18ab".repeat(16))),
		|c| c.postgres.shards = 0,
		|c| c.postgres.shards = 65,
		|c| c.postgres.pooler.instances = 0,
		|c| c.postgres.pooler.max_client_conn = 49,
		|c| c.postgres.pooler.default_pool_size = 0,
		|c| c.postgres.pooler.max_db_connections = 0,
	];

	for mutate in invalid_cases {
		let mut bad = config.clone();
		mutate(&mut bad);
		assert!(bad.validate().is_err());
	}
}

#[test]
fn scale_1m_example_scaling_validation_and_dynamic_cidr_limits() {
	use leptoskit_cloud_platform::config::BuildSandboxProfile;
	use leptoskit_cloud_platform::config::Node;
	use leptoskit_cloud_platform::config::Pool;
	use leptoskit_cloud_platform::config::Role;
	use leptoskit_cloud_platform::config::max_private_nodes;

	assert_eq!(max_private_nodes(24), 240);
	assert_eq!(max_private_nodes(20), 4_080);
	assert_eq!(max_private_nodes(16), 65_520);

	// scale-1m.toml parses, validates, and round-trips through TOML.
	let scale = PlatformConfig::parse(include_str!("../examples/scale-1m.toml")).unwrap();
	assert!(scale.edge.multi_cluster);
	assert!(scale.scaling.invite_only);
	assert!(scale.scaling.traefik_daemonset);
	assert!(scale.scaling.sysctl_tuning);
	assert_eq!(
		scale.scaling.build_sandbox_profile,
		BuildSandboxProfile::HardenedContainer
	);
	assert_eq!(scale.scaling.notifications_shards, Some(4));
	let encoded = toml::to_string(&scale).unwrap();

	assert_eq!(
		encoded,
		toml::to_string(&PlatformConfig::parse(&encoded).unwrap()).unwrap()
	);

	// /24 enforces <= 240 nodes while /16 allows > 240 nodes (e.g. 303 nodes).
	let mut growth = PlatformConfig::parse(include_str!("../examples/growth.toml")).unwrap();
	growth
		.regions
		.get_mut("eu")
		.unwrap()
		.clusters
		.get_mut("growth")
		.unwrap()
		.nodes
		.insert(
			"extra".into(),
			Node::HetznerCloud {
				role: Role::Agent,
				pool: Pool::Tenant,
				server_type: "cpx51".into(),
				location: "fsn1".into(),
				count: 238,
				ssh_key_ids: vec![12345],
				isolation_platform: None,
			},
		);
	assert!(growth.validate().is_err());
	growth
		.regions
		.get_mut("eu")
		.unwrap()
		.clusters
		.get_mut("growth")
		.unwrap()
		.private_cidr = Some("10.44.0.0/16".into());
	growth.validate().unwrap();

	// ScalingConfig validation rejects invalid bounds.
	let invalid_scaling: [fn(&mut PlatformConfig); 12] = [
		|c| c.scaling.control_plane_db_max_connections = Some(0),
		|c| c.scaling.traefik_replicas = Some(0),
		|c| c.scaling.cloudflared_replicas = Some(0),
		|c| c.scaling.cloudflared_memory_mib = Some(32),
		|c| c.scaling.cloudflared_cpu_millis = Some(25),
		|c| c.scaling.keda_interceptor_replicas = Some(0),
		|c| c.scaling.keda_interceptor_max_replicas = Some(0),
		|c| {
			c.scaling.keda_interceptor_replicas = Some(5);
			c.scaling.keda_interceptor_max_replicas = Some(3);
		},
		|c| c.scaling.cluster_worker_replicas = Some(0),
		|c| c.scaling.cluster_worker_concurrency = Some(0),
		|c| c.scaling.build_worker_replicas = Some(0),
		|c| c.scaling.notifications_shards = Some(65),
	];

	for mutate in invalid_scaling {
		let mut bad = scale.clone();
		mutate(&mut bad);
		assert!(bad.validate().is_err());
	}
}
