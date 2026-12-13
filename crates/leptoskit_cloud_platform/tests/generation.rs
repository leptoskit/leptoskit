use leptoskit_cloud_platform::config::PlatformConfig;
use leptoskit_cloud_platform::tofu;

#[test]
fn tofu_examples_are_deterministic() {
	for (name, input) in [
		("launch", include_str!("../examples/launch.toml")),
		("growth", include_str!("../examples/growth.toml")),
	] {
		let config = PlatformConfig::parse(input).unwrap();
		let files = tofu::generate(&config).unwrap();
		assert_eq!(files, tofu::generate(&config).unwrap());

		for content in files.values() {
			insta::assert_snapshot!(format!("tofu_{name}"), content);
		}

		for content in files.values() {
			assert!(!content.contains("secret-sentinel"));
		}
	}
}

#[test]
fn https_only_opens_ingress_and_uses_official_ranges() {
	use leptoskit_cloud_platform::config::CLOUDFLARE_CIDRS;
	use leptoskit_cloud_platform::config::EdgeMode;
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
	let files = tofu::generate(&config).unwrap();
	let doc: serde_json::Value = serde_json::from_str(files.values().next().unwrap()).unwrap();
	assert!(
		doc["resource"]
			.get("cloudflare_zero_trust_tunnel_cloudflared")
			.is_none()
	);

	assert_eq!(
		doc["resource"]["cloudflare_dns_record"]["domain_0"]["type"],
		"A"
	);
	let boot = leptoskit_cloud_platform::bootstrap::generate(&config, None).unwrap();
	assert!(boot["eu/launch/box-0.sh"].contains("ip saddr 173.245.48.0/20 tcp dport 443"));
	config.edge.cloudflare_cidrs = vec!["0.0.0.0/1".into(), "8000::/1".into()];
	assert!(config.validate().is_err());
}

#[test]
#[ignore = "requires OpenTofu and provider downloads, never provisions resources"]
fn tofu_validate() {
	let tofu = std::env::var_os("LEPTOSKIT_TEST_TOFU").unwrap_or_else(|| "tofu".into());

	if std::process::Command::new(&tofu)
		.arg("version")
		.output()
		.is_err()
	{
		eprintln!("OpenTofu unavailable; acceptance skipped");

		return;
	}
	for input in [
		include_str!("../examples/launch.toml"),
		include_str!("../examples/growth.toml"),
	] {
		let root = tempfile::tempdir().unwrap();

		for (path, content) in tofu::generate(&PlatformConfig::parse(input).unwrap()).unwrap() {
			let path = root.path().join(path);
			std::fs::create_dir_all(path.parent().unwrap()).unwrap();

			std::fs::write(&path, content).unwrap();
			for args in [
				vec!["init", "-backend=false", "-input=false", "-no-color"],
				vec!["validate", "-no-color"],
			] {
				let output = std::process::Command::new(&tofu)
					.args(&args)
					.current_dir(path.parent().unwrap())
					.output()
					.unwrap();
				assert!(
					output.status.success(),
					"{args:?}\n{}\n{}",
					String::from_utf8_lossy(&output.stdout),
					String::from_utf8_lossy(&output.stderr)
				);
			}
		}
	}
}

#[test]
fn multi_cluster_edge_emits_unique_tunnels_and_dns_per_cluster() {
	let config = PlatformConfig::parse(include_str!("../examples/scale-1m.toml")).unwrap();
	let files = tofu::generate(&config).unwrap();
	assert_eq!(files.len(), 3);
	let mut tunnel_names = std::collections::BTreeSet::new();
	let mut dns_names = std::collections::BTreeSet::new();

	for path in [
		"eu/eu-1/main.tf.json",
		"eu/eu-2/main.tf.json",
		"us/us-1/main.tf.json",
	] {
		let doc: serde_json::Value = serde_json::from_str(&files[path]).unwrap();
		let tunnel =
			doc["resource"]["cloudflare_zero_trust_tunnel_cloudflared"]["platform"]["name"]
				.as_str()
				.unwrap()
				.to_owned();
		assert!(
			tunnel_names.insert(tunnel.clone()),
			"duplicate tunnel name {tunnel}"
		);

		for record in doc["resource"]["cloudflare_dns_record"]
			.as_object()
			.unwrap()
			.values()
		{
			let name = record["name"].as_str().unwrap().to_owned();
			assert!(dns_names.insert(name.clone()), "duplicate DNS name {name}");
		}
	}

	assert!(dns_names.contains("console.example.com"));
	assert!(dns_names.contains("*.apps.example.com"));
	assert!(dns_names.contains("eu-eu-2.apps.example.com"));
	assert!(dns_names.contains("*.eu-eu-2.apps.example.com"));
	assert!(dns_names.contains("us-us-1.apps.example.com"));
	assert!(dns_names.contains("*.us-us-1.apps.example.com"));
}

#[test]
fn slash_16_cluster_allocates_unique_multi_octet_private_ips_above_240_nodes() {
	use leptoskit_cloud_platform::config::Node;
	use leptoskit_cloud_platform::config::Pool;
	use leptoskit_cloud_platform::config::Role;

	let mut config = PlatformConfig::parse(include_str!("../examples/growth.toml")).unwrap();
	let cluster = config
		.regions
		.get_mut("eu")
		.unwrap()
		.clusters
		.get_mut("growth")
		.unwrap();
	cluster.private_cidr = Some("10.44.0.0/16".into());
	cluster.nodes.clear();
	cluster.nodes.insert(
		"control".into(),
		Node::HetznerCloud {
			role: Role::Server,
			pool: Pool::Platform,
			server_type: "cpx31".into(),
			location: "fsn1".into(),
			count: 3,
			ssh_key_ids: vec![12345],
			isolation_platform: None,
		},
	);
	cluster.nodes.insert(
		"tenant".into(),
		Node::HetznerCloud {
			role: Role::Agent,
			pool: Pool::Tenant,
			server_type: "cpx51".into(),
			location: "fsn1".into(),
			count: 257,
			ssh_key_ids: vec![12345],
			isolation_platform: None,
		},
	);

	let files = tofu::generate(&config).unwrap();
	let doc: serde_json::Value = serde_json::from_str(&files["eu/growth/main.tf.json"]).unwrap();
	let servers = doc["resource"]["hcloud_server"].as_object().unwrap();
	assert_eq!(servers.len(), 260);

	let mut ips = std::collections::BTreeSet::new();

	for server in servers.values() {
		let ip_str = server["network"][0]["ip"].as_str().unwrap();
		let ip: std::net::Ipv4Addr = ip_str.parse().unwrap();
		assert_eq!(&ip.octets()[..2], &[10, 44], "IP {ip} outside 10.44.0.0/16");
		assert!(ips.insert(ip), "duplicate private IP {ip}");
	}

	assert_eq!(ips.len(), 260);
	assert!(ips.contains(&std::net::Ipv4Addr::new(10, 44, 0, 10)));

	assert!(ips.contains(&std::net::Ipv4Addr::new(10, 44, 1, 0)));
	assert!(ips.contains(&std::net::Ipv4Addr::new(10, 44, 1, 13)));
}
