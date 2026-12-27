use std::fmt::Write as _;

use leptoskit_cloud_platform::bootstrap;
use leptoskit_cloud_platform::config::PlatformConfig;

#[test]
fn snapshots_and_shell_syntax() {
	for (name, input, outputs) in [
		("launch", include_str!("../examples/launch.toml"), None),
		(
			"growth",
			include_str!("../examples/growth.toml"),
			Some(include_str!("growth-outputs.json")),
		),
	] {
		let config = PlatformConfig::parse(input).unwrap();
		let generated = bootstrap::generate(&config, outputs).unwrap();
		assert_eq!(generated, bootstrap::generate(&config, outputs).unwrap());
		let mut snapshot = String::new();

		for (path, content) in &generated {
			if std::path::Path::new(path)
				.extension()
				.is_some_and(|e| e == "sh")
			{
				assert!(content.contains("[Service]\nType=notify\n"));
				assert!(content.contains("Delegate=yes\nLimitNOFILE=1048576\n"));
			}
			writeln!(snapshot, "=== {path} ===\n{content}\n").unwrap();
			assert!(!content.contains("secret-sentinel"));

			if std::path::Path::new(path)
				.extension()
				.is_some_and(|e| e == "sh")
			{
				let directory = tempfile::tempdir().unwrap();
				let file = directory.path().join("bootstrap.sh");
				std::fs::write(&file, content).unwrap();
				assert!(
					std::process::Command::new("sh")
						.arg("-n")
						.arg(file)
						.status()
						.unwrap()
						.success()
				);
			}
		}

		insta::assert_snapshot!(format!("bootstrap_{name}"), snapshot);
	}
}

#[test]
fn cloud_outputs_are_required_and_checked() {
	let config = PlatformConfig::parse(include_str!("../examples/growth.toml")).unwrap();
	for output in [
		None,
		Some("{}"),
		Some("secret-sentinel"),
		Some("{\"node_addresses\":{\"value\":{\"control-0\":\"invalid\"}}}"),
	] {
		let error = bootstrap::generate(&config, output).unwrap_err();
		assert!(!error.to_string().contains("secret-sentinel"));
	}
}

#[test]
fn sensitive_outputs_are_never_rendered() {
	let config = PlatformConfig::parse(include_str!("../examples/growth.toml")).unwrap();
	let mut outputs: serde_json::Value =
		serde_json::from_str(include_str!("growth-outputs.json")).unwrap();
	outputs["tunnel_token"] = serde_json::json!({"sensitive":true,"value":"secret-sentinel"});
	let files = bootstrap::generate(&config, Some(&outputs.to_string())).unwrap();
	assert!(
		files
			.values()
			.all(|content| !content.contains("secret-sentinel"))
	);
}

#[test]
fn firewall_has_exact_public_wireguard_peers() {
	let config = PlatformConfig::parse(include_str!("../examples/growth.toml")).unwrap();
	let files = bootstrap::generate(&config, Some(include_str!("growth-outputs.json"))).unwrap();
	let peers = [
		"192.0.2.10",
		"192.0.2.11",
		"192.0.2.12",
		"198.51.100.10",
		"203.0.113.10",
		"203.0.113.11",
		"203.0.113.12",
	];
	let script = &files["eu/growth/control-0.sh"];
	let actual: Vec<_> = script
		.lines()
		.filter(|s| s.contains("udp dport 51820"))
		.collect();
	assert_eq!(actual.len(), peers.len() - 1);

	for peer in peers.iter().skip(1) {
		assert!(
			actual
				.iter()
				.any(|line| line.contains(&format!("{peer}/32")))
		);
	}

	assert!(!script.contains("tcp dport 443"));
	assert!(files["eu/growth/control-1.sh"].contains("https://10.44.0.11:6443"));
	assert!(files["eu/growth/tenant-a-0.sh"].contains("https://192.0.2.10:6443"));
}

#[test]
fn ssh_can_be_answered_from_more_places_than_the_api() {
	let declaration = include_str!("../examples/launch.toml");
	let with = |ssh: &str| {
		PlatformConfig::parse(&declaration.replacen(
			"admin_cidrs = [\"192.0.2.0/24\"]",
			&format!("admin_cidrs = [\"192.0.2.0/24\"]\nssh_cidrs = {ssh}"),
			1,
		))
	};
	let config = with("[\"0.0.0.0/0\", \"::/0\"]").unwrap();
	let files = bootstrap::generate(&config, None).unwrap();
	let (_, script) = files
		.iter()
		.find(|(path, _)| path.ends_with("box-0.sh"))
		.unwrap();
	assert!(script.contains("ip saddr 0.0.0.0/0 tcp dport 22 accept"));
	assert!(script.contains("ip6 saddr ::/0 tcp dport 22 accept"));
	assert!(!script.contains("192.0.2.0/24 tcp dport 22"));
	assert!(script.contains("ip saddr 192.0.2.0/24 tcp dport 6443 accept"));
	assert_eq!(script.matches("dport 6443").count(), 1);

	for wrong in ["[\"::/0\"]", "[\"192.0.2.1/0\"]", "[\"192.0.2.1/24\"]"] {
		assert!(with(wrong).is_err(), "{wrong}");
	}
}

#[test]
fn sysctl_tuning_emits_scale_conf_and_valid_shell() {
	let mut config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
	let baseline = bootstrap::generate(&config, None).unwrap();
	assert!(!baseline["eu/launch/box-0.sh"].contains("99-leptoskit-scale.conf"));

	config.scaling.sysctl_tuning = true;
	let tuned = bootstrap::generate(&config, None).unwrap();
	let script = &tuned["eu/launch/box-0.sh"];
	for expected in [
		"/etc/sysctl.d/99-leptoskit-scale.conf",
		"net.netfilter.nf_conntrack_max=1048576",
		"net.core.somaxconn=65535",
		"net.core.netdev_max_backlog=16384",
		"net.ipv4.tcp_max_syn_backlog=32768",
		"net.ipv4.ip_local_port_range=1024 65535",
		"fs.inotify.max_user_instances=8192",
		"fs.inotify.max_user_watches=524288",
	] {
		assert!(script.contains(expected), "missing {expected}");
	}
	assert!(
		script.find("99-leptoskit-scale.conf").unwrap() < script.find("sysctl --system").unwrap(),
		"scale sysctl conf must be written before sysctl --system"
	);

	let dir = tempfile::tempdir().unwrap();
	let file = dir.path().join("bootstrap.sh");
	std::fs::write(&file, script).unwrap();
	assert!(
		std::process::Command::new("sh")
			.arg("-n")
			.arg(file)
			.status()
			.unwrap()
			.success()
	);
}

#[test]
fn only_a_machine_that_runs_rootless_builds_is_set_up_for_their_user_namespaces() {
	use leptoskit_cloud_platform::config::BuildSandboxProfile;

	const SYSCTL: &str = "kernel.apparmor_restrict_unprivileged_userns=0";
	let allows = |config: &PlatformConfig| {
		let script = &bootstrap::generate(config, None).unwrap()["eu/launch/box-0.sh"];
		let at = script.find(SYSCTL);
		assert!(at.is_none_or(|at| at < script.find("sysctl --system").unwrap()));
		// The kubelet is told of the ids by a file that is there before it.
		let ids = script.find("idsPerPod: 131072");
		assert_eq!(ids.is_some(), at.is_some());
		assert_eq!(script.contains("kubelet:1048576:14417920"), at.is_some());
		assert_eq!(
			script.contains("config=/etc/rancher/k3s/kubelet.yaml"),
			at.is_some()
		);
		assert!(
			ids.is_none_or(|ids| ids < script.find("systemctl restart leptoskit-k3s").unwrap())
		);
		at.is_some()
	};

	let no_builds = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
	assert!(!allows(&no_builds));

	let builds = PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
	assert!(allows(&builds));

	let mut hardened = builds.clone();
	hardened.scaling.build_sandbox_profile = BuildSandboxProfile::HardenedContainer;
	assert!(!allows(&hardened));

	let mut elsewhere = builds;
	elsewhere
		.workers
		.as_mut()
		.unwrap()
		.allow_build_on_shared_node = false;
	assert!(!allows(&elsewhere));
}
