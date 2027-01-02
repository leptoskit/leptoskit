//! Live-cluster operator acceptance harness (`leptoskit-cloud-platform
//! verify`).
//!
//! Runs deterministic, non-destructive verification checks against one or all
//! clusters declared in a [`PlatformConfig`] through the same [`CommandRunner`]
//! boundary used by [`crate::up`], returning a structured [`VerifyReport`] that
//! can be rendered as human-readable text or machine-readable JSON.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::PlatformError;
use crate::addons::workloads::CONTROL_NAMESPACE;
use crate::addons::workloads::NOTIFICATIONS_NAMESPACE;
use crate::addons::workloads::REPLACED_POLICY;
use crate::config::Cluster;
use crate::config::PlatformConfig;
use crate::config::Pool;
use crate::config::Registry;
use crate::up::CommandRunner;

/// Options controlling `leptoskit-cloud-platform verify`.
#[derive(Debug, Clone, Default)]
pub struct VerifyOptions {
	/// Optional `<region>/<cluster>` filter; verifies every declared cluster
	/// when omitted.
	pub cluster: Option<String>,
	/// Optional kubeconfig path passed to every `kubectl` invocation.
	pub kubeconfig: Option<PathBuf>,
	/// When true, schedules a disposable pod in `lk-verify-probe` under the
	/// configured `RuntimeClass` to verify sandbox execution and metadata
	/// isolation, then deletes the namespace.
	pub probe_isolation: bool,
	/// When true, records every planned `kubectl` command without talking to
	/// a cluster.
	pub dry_run: bool,
}

/// Outcome of a single verification check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
	/// The live check satisfied the expected platform invariant.
	Pass,
	/// The live check failed or observed drift from the declared config.
	Fail,
	/// The check was recorded in dry-run mode without contacting a cluster.
	DryRun,
}

/// One verification check result inside a cluster report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
	/// Stable machine-readable check identifier (e.g. `runtime_class`,
	/// `postgres_shard:shared-2`).
	pub name: String,
	/// Outcome of the check.
	pub status: CheckStatus,
	/// Concise human-readable detail or error explanation.
	pub detail: String,
}

/// Verification report for one declared cluster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterReport {
	/// Region key from the platform config.
	pub region: String,
	/// Cluster key from the platform config.
	pub cluster: String,
	/// Whether all checks passed (true in dry-run mode too).
	pub ok: bool,
	/// Ordered verification check results.
	pub checks: Vec<CheckResult>,
}

/// Full verification report across all targeted clusters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyReport {
	/// Platform name from [`PlatformConfig::name`].
	pub platform: String,
	/// Whether the run was a dry run.
	pub dry_run: bool,
	/// Whether every targeted cluster passed all checks.
	pub ok: bool,
	/// Per-cluster reports in deterministic config order.
	pub clusters: Vec<ClusterReport>,
}

impl VerifyReport {
	/// Renders a concise, operator-friendly plain-text report.
	#[must_use]
	pub fn render_text(&self) -> String {
		let mut out = String::new();
		let mode = if self.dry_run { " (dry-run)" } else { "" };
		let _ = writeln!(out, "LeptosKit Cloud verification: {}{mode}", self.platform);

		for cluster in &self.clusters {
			let summary = if self.dry_run {
				"DRY-RUN"
			} else if cluster.ok {
				"PASS"
			} else {
				"FAIL"
			};

			let _ = writeln!(
				out,
				"\nCluster {}/{} [{summary}]",
				cluster.region, cluster.cluster
			);

			for check in &cluster.checks {
				let badge = match check.status {
					CheckStatus::Pass => "PASS",
					CheckStatus::Fail => "FAIL",
					CheckStatus::DryRun => "PLAN",
				};

				let _ = writeln!(out, "  [{badge}] {}: {}", check.name, check.detail);
			}
		}

		out
	}
}

/// Runs the verification suite against every selected cluster in `config`.
///
/// # Errors
///
/// Returns [`PlatformError::Invalid`] if `config` fails validation or
/// `options.cluster` names a cluster not present in `config`. Individual live
/// check failures are captured inside [`VerifyReport`] so operators see every
/// issue in a single pass.
pub fn execute(
	config: &PlatformConfig,
	options: &VerifyOptions,
	runner: &mut dyn CommandRunner,
) -> Result<VerifyReport, PlatformError> {
	config.validate()?;

	let mut targets: Vec<(&str, &str, &Cluster)> = Vec::new();

	for (region, entry) in &config.regions {
		for (name, cluster) in &entry.clusters {
			let key = format!("{region}/{name}");

			if options
				.cluster
				.as_deref()
				.is_none_or(|wanted| wanted == key || wanted == name)
			{
				targets.push((region.as_str(), name.as_str(), cluster));
			}
		}
	}

	if targets.is_empty() {
		let requested = options.cluster.as_deref().unwrap_or("<none>");
		return Err(PlatformError::Invalid(format!(
			"cluster `{requested}` not found in platform config `{}`",
			config.name
		)));
	}

	let mut clusters = Vec::with_capacity(targets.len());

	for (region, name, cluster) in targets {
		let report = verify_cluster(config, region, name, cluster, options, runner);
		clusters.push(report);
	}

	let ok = clusters.iter().all(|report| report.ok);
	Ok(VerifyReport {
		platform: config.name.clone(),
		dry_run: options.dry_run,
		ok,
		clusters,
	})
}

fn kubectl(
	runner: &mut dyn CommandRunner,
	kubeconfig: Option<&Path>,
	args: &[String],
) -> Result<String, PlatformError> {
	let mut full = Vec::with_capacity(args.len() + 2);

	if let Some(kc) = kubeconfig {
		full.push("--kubeconfig".into());
		full.push(kc.to_string_lossy().into_owned());
	}

	full.extend(args.iter().cloned());
	runner.run("kubectl", &full, None)
}

#[expect(
	clippy::too_many_lines,
	reason = "linear acceptance checklist mirroring the generated platform manifests"
)]
fn verify_cluster(
	config: &PlatformConfig,
	region: &str,
	cluster_name: &str,
	cluster: &Cluster,
	options: &VerifyOptions,
	runner: &mut dyn CommandRunner,
) -> ClusterReport {
	let mut checks = Vec::new();
	let kc = options.kubeconfig.as_deref();
	let primary_edge = region == config.default_region && cluster_name == config.edge.cluster;

	// 1. Node readiness & pool label coverage.
	checks.push(check_nodes(cluster, options.dry_run, kc, runner));

	// 2. RuntimeClass (gVisor) presence and handler.
	checks.push(check_runtime_class(
		&config.isolation.runtime_class,
		options.dry_run,
		kc,
		runner,
	));

	// 3. Worker RBAC ClusterRole (write-only secrets) and ValidatingAdmissionPolicy.
	checks.push(check_worker_rbac(options.dry_run, kc, runner));

	for (check_name, kind) in [
		("worker_admission_policy", "validatingadmissionpolicy"),
		(
			"worker_admission_policy_binding",
			"validatingadmissionpolicybinding",
		),
	] {
		checks.push(check_object_exists(
			check_name,
			kind,
			"leptoskit-cloud-worker-scope",
			None,
			options.dry_run,
			kc,
			runner,
		));
	}

	// 4. Platform baseline NetworkPolicies.
	let mut namespaces = vec![
		"kube-system",
		"cnpg-system",
		"database",
		"keda",
		"cert-manager",
	];

	if primary_edge && matches!(config.registry, Registry::Zot { .. }) {
		namespaces.push("registry");
	}

	for ns in namespaces {
		checks.push(check_object_exists(
			&format!("network_policy:{ns}/platform-ingress"),
			"networkpolicy",
			"platform-ingress",
			Some(ns),
			options.dry_run,
			kc,
			runner,
		));
	}

	checks.push(check_object_exists(
		"network_policy:kube-system/tenant-dns",
		"networkpolicy",
		"tenant-dns",
		Some("kube-system"),
		options.dry_run,
		kc,
		runner,
	));

	if primary_edge && config.control_plane.is_some() {
		for (ns, policy) in [
			(CONTROL_NAMESPACE, "default-deny-ingress"),
			(CONTROL_NAMESPACE, "control-ingress"),
			(CONTROL_NAMESPACE, "relay-ingress"),
			(CONTROL_NAMESPACE, "control-db-ingress"),
			("kube-system", "control-dns"),
		] {
			checks.push(check_object_exists(
				&format!("network_policy:{ns}/{policy}"),
				"networkpolicy",
				policy,
				Some(ns),
				options.dry_run,
				kc,
				runner,
			));
		}

		checks.push(check_replaced_policy(options.dry_run, kc, runner));
	}

	if config.workers.is_some() {
		checks.push(check_object_exists(
			"network_policy:kube-system/cluster-worker-egress",
			"networkpolicy",
			"cluster-worker-egress",
			Some("kube-system"),
			options.dry_run,
			kc,
			runner,
		));
	}

	// 5. Required operator CRDs established.
	for crd in [
		"clusters.postgresql.cnpg.io",
		"poolers.postgresql.cnpg.io",
		"scaledobjects.keda.sh",
		"certificates.cert-manager.io",
	] {
		checks.push(check_crd_established(crd, options.dry_run, kc, runner));
	}

	// 6. KEDA HTTP add-on interceptor deployment.
	checks.push(check_workload_ready(
		"keda_http_interceptor",
		"keda",
		"deployment",
		"keda-add-ons-http-interceptor",
		1,
		options.dry_run,
		kc,
		runner,
	));

	// 7. Shared Postgres shards (and PgBouncer poolers when enabled).
	for shard in 1..=config.postgres.shards {
		let shard_name = if shard == 1 {
			"shared".to_owned()
		} else {
			format!("shared-{shard}")
		};

		checks.push(check_cnpg_cluster_ready(
			&shard_name,
			config.postgres.instances,
			options.dry_run,
			kc,
			runner,
		));

		if config.postgres.pooler.enabled {
			let pooler_name = format!("{shard_name}-pooler-rw");
			checks.push(check_cnpg_pooler_ready(
				&pooler_name,
				config.postgres.pooler.instances,
				options.dry_run,
				kc,
				runner,
			));
		}
	}

	// 8. Control plane (primary edge cluster only).
	if primary_edge && let Some(cp) = &config.control_plane {
		checks.push(check_workload_ready(
			"control_plane",
			CONTROL_NAMESPACE,
			"deployment",
			"control",
			cp.replicas,
			options.dry_run,
			kc,
			runner,
		));
		checks.push(check_workload_ready(
			"relay",
			CONTROL_NAMESPACE,
			"deployment",
			"relay",
			1,
			options.dry_run,
			kc,
			runner,
		));
	}

	// 9. Workers (cluster-worker, optional build-worker, optional notifications
	//    hub).
	if let Some(workers) = &config.workers {
		let cluster_replicas = config.scaling.cluster_worker_replicas.unwrap_or(1);
		let cluster_kind = if cluster_replicas > 1 {
			"statefulset"
		} else {
			"deployment"
		};

		checks.push(check_workload_ready(
			"cluster_worker",
			"kube-system",
			cluster_kind,
			"cluster-worker",
			cluster_replicas,
			options.dry_run,
			kc,
			runner,
		));

		let has_build_pool = cluster.nodes.values().any(|n| n.pool() == Pool::Build);

		if workers.build_image.is_some() && (has_build_pool || workers.allow_build_on_shared_node) {
			let build_replicas = config.scaling.build_worker_replicas.unwrap_or(1);
			let build_kind = if build_replicas > 1 {
				"statefulset"
			} else {
				"deployment"
			};

			checks.push(check_workload_ready(
				"build_worker",
				"kube-system",
				build_kind,
				"build-worker",
				build_replicas,
				options.dry_run,
				kc,
				runner,
			));
		}

		if workers.notifications_image.is_some() {
			let hub_shards = config.scaling.notifications_shards.unwrap_or(1);
			let hub_kind = if hub_shards > 1 {
				"statefulset"
			} else {
				"deployment"
			};

			checks.push(check_workload_ready(
				"notifications_hub",
				NOTIFICATIONS_NAMESPACE,
				hub_kind,
				"hub",
				hub_shards,
				options.dry_run,
				kc,
				runner,
			));
		}
	}

	// 10. Optional disposable gVisor isolation probe.
	if options.probe_isolation {
		checks.push(probe_isolation(
			&config.isolation.runtime_class,
			options.dry_run,
			kc,
			runner,
		));
	}

	let ok = checks.iter().all(|check| check.status != CheckStatus::Fail);
	ClusterReport {
		region: region.to_owned(),
		cluster: cluster_name.to_owned(),
		ok,
		checks,
	}
}

fn check_nodes(
	cluster: &Cluster,
	dry_run: bool,
	kc: Option<&Path>,
	runner: &mut dyn CommandRunner,
) -> CheckResult {
	let args = vec!["get".into(), "nodes".into(), "-o".into(), "json".into()];

	let output = match kubectl(runner, kc, &args) {
		Ok(out) => out,
		Err(error) => {
			return CheckResult {
				name: "nodes".into(),
				status: CheckStatus::Fail,
				detail: error.to_string(),
			};
		}
	};

	if dry_run {
		return CheckResult {
			name: "nodes".into(),
			status: CheckStatus::DryRun,
			detail: "would verify Ready nodes across all declared node pools".into(),
		};
	}

	let expected_total: usize = cluster
		.nodes
		.values()
		.map(|node| usize::from(node.count()))
		.sum();

	let parsed: Value = match serde_json::from_str(&output) {
		Ok(val) => val,
		Err(error) => {
			return CheckResult {
				name: "nodes".into(),
				status: CheckStatus::Fail,
				detail: format!("couldn't parse kubectl nodes JSON: {error}"),
			};
		}
	};

	let items = parsed["items"].as_array().map_or(&[][..], Vec::as_slice);
	let ready = items
		.iter()
		.filter(|node| {
			node["status"]["conditions"]
				.as_array()
				.is_some_and(|conds| {
					conds
						.iter()
						.any(|c| c["type"] == "Ready" && c["status"] == "True")
				})
		})
		.count();

	if ready < expected_total {
		return CheckResult {
			name: "nodes".into(),
			status: CheckStatus::Fail,
			detail: format!("expected at least {expected_total} Ready node(s), found {ready}"),
		};
	}

	CheckResult {
		name: "nodes".into(),
		status: CheckStatus::Pass,
		detail: format!("{ready}/{expected_total} declared node(s) Ready"),
	}
}

fn check_runtime_class(
	runtime_class: &str,
	dry_run: bool,
	kc: Option<&Path>,
	runner: &mut dyn CommandRunner,
) -> CheckResult {
	let args = vec![
		"get".into(),
		"runtimeclass".into(),
		runtime_class.into(),
		"-o".into(),
		"json".into(),
	];

	let output = match kubectl(runner, kc, &args) {
		Ok(out) => out,
		Err(error) => {
			return CheckResult {
				name: format!("runtime_class:{runtime_class}"),
				status: CheckStatus::Fail,
				detail: error.to_string(),
			};
		}
	};

	if dry_run {
		return CheckResult {
			name: format!("runtime_class:{runtime_class}"),
			status: CheckStatus::DryRun,
			detail: format!("would verify RuntimeClass/{runtime_class} exists"),
		};
	}

	let parsed: Value = match serde_json::from_str(&output) {
		Ok(val) => val,
		Err(error) => {
			return CheckResult {
				name: format!("runtime_class:{runtime_class}"),
				status: CheckStatus::Fail,
				detail: format!("invalid RuntimeClass JSON: {error}"),
			};
		}
	};

	let handler = parsed["handler"].as_str().unwrap_or("");

	if handler.is_empty() {
		return CheckResult {
			name: format!("runtime_class:{runtime_class}"),
			status: CheckStatus::Fail,
			detail: format!("RuntimeClass/{runtime_class} has no handler"),
		};
	}

	CheckResult {
		name: format!("runtime_class:{runtime_class}"),
		status: CheckStatus::Pass,
		detail: format!("RuntimeClass/{runtime_class} present (handler={handler})"),
	}
}

fn secrets_verbs_in_role(parsed: &Value) -> BTreeSet<String> {
	let rules = parsed["rules"].as_array().map_or(&[][..], Vec::as_slice);
	let mut verbs_out = BTreeSet::new();

	for rule in rules {
		let api_groups = rule["apiGroups"].as_array().map_or(&[][..], Vec::as_slice);
		let resources = rule["resources"].as_array().map_or(&[][..], Vec::as_slice);
		let verbs = rule["verbs"].as_array().map_or(&[][..], Vec::as_slice);
		let matches_core = api_groups
			.iter()
			.any(|group| matches!(group.as_str(), Some("" | "*")));
		let matches_secrets = resources
			.iter()
			.any(|resource| matches!(resource.as_str(), Some("secrets" | "*")));

		if matches_core && matches_secrets {
			for verb in verbs.iter().filter_map(Value::as_str) {
				verbs_out.insert(verb.to_owned());
			}
		}
	}

	verbs_out
}

fn check_worker_rbac(
	dry_run: bool,
	kc: Option<&Path>,
	runner: &mut dyn CommandRunner,
) -> CheckResult {
	let name = "worker_rbac";
	let args = vec![
		"get".into(),
		"clusterrole".into(),
		"leptoskit-cloud-runtime".into(),
		"-o".into(),
		"json".into(),
	];

	let output = match kubectl(runner, kc, &args) {
		Ok(out) => out,
		Err(error) => {
			return CheckResult {
				name: name.into(),
				status: CheckStatus::Fail,
				detail: error.to_string(),
			};
		}
	};

	if dry_run {
		return CheckResult {
			name: name.into(),
			status: CheckStatus::DryRun,
			detail: "would verify ClusterRole/leptoskit-cloud-runtime grants write-only secrets \
			         verbs (create, patch, delete) without get/list/watch"
				.into(),
		};
	}

	let parsed: Value = match serde_json::from_str(&output) {
		Ok(val) => val,
		Err(error) => {
			return CheckResult {
				name: name.into(),
				status: CheckStatus::Fail,
				detail: format!("invalid ClusterRole JSON: {error}"),
			};
		}
	};

	let secret_verbs = secrets_verbs_in_role(&parsed);
	let forbidden: Vec<&str> = ["get", "list", "watch", "*"]
		.into_iter()
		.filter(|verb| secret_verbs.contains(*verb))
		.collect();

	if !forbidden.is_empty() {
		return CheckResult {
			name: name.into(),
			status: CheckStatus::Fail,
			detail: format!(
				"ClusterRole/leptoskit-cloud-runtime must not grant read/wildcard secrets verb(s): {}",
				forbidden.join(", ")
			),
		};
	}

	let missing: Vec<&str> = ["create", "patch", "delete"]
		.into_iter()
		.filter(|verb| !secret_verbs.contains(*verb))
		.collect();

	if !missing.is_empty() {
		return CheckResult {
			name: name.into(),
			status: CheckStatus::Fail,
			detail: format!(
				"ClusterRole/leptoskit-cloud-runtime missing required write-only secrets verb(s): {}",
				missing.join(", ")
			),
		};
	}

	CheckResult {
		name: name.into(),
		status: CheckStatus::Pass,
		detail: "ClusterRole/leptoskit-cloud-runtime grants write-only secrets verbs (create, \
		         patch, delete)"
			.into(),
	}
}

/// Rules add up, so the control plane's own hold nothing back while the one
/// they replaced is still there.
fn check_replaced_policy(
	dry_run: bool,
	kc: Option<&Path>,
	runner: &mut dyn CommandRunner,
) -> CheckResult {
	let args = [
		"-n",
		CONTROL_NAMESPACE,
		"get",
		"networkpolicy",
		REPLACED_POLICY,
		"--ignore-not-found",
		"-o",
		"name",
	]
	.map(str::to_owned);
	let (status, detail) = match kubectl(runner, kc, &args) {
		Err(error) => (CheckStatus::Fail, error.to_string()),
		Ok(_) if dry_run => (
			CheckStatus::DryRun,
			format!("would verify networkpolicy/{REPLACED_POLICY} is gone"),
		),
		Ok(found) if found.trim().is_empty() => (
			CheckStatus::Pass,
			format!("networkpolicy/{REPLACED_POLICY} is gone"),
		),
		Ok(_) => (
			CheckStatus::Fail,
			format!(
				"networkpolicy/{REPLACED_POLICY} still lets every platform namespace in: delete it"
			),
		),
	};

	CheckResult {
		name: format!("replaced_network_policy:{CONTROL_NAMESPACE}/{REPLACED_POLICY}"),
		status,
		detail,
	}
}

fn check_object_exists(
	check_name: &str,
	kind: &str,
	name: &str,
	namespace: Option<&str>,
	dry_run: bool,
	kc: Option<&Path>,
	runner: &mut dyn CommandRunner,
) -> CheckResult {
	let mut args = Vec::new();

	if let Some(ns) = namespace {
		args.push("-n".into());
		args.push(ns.into());
	}

	args.extend([
		"get".into(),
		kind.into(),
		name.into(),
		"-o".into(),
		"name".into(),
	]);

	if let Err(error) = kubectl(runner, kc, &args) {
		return CheckResult {
			name: check_name.into(),
			status: CheckStatus::Fail,
			detail: error.to_string(),
		};
	}

	if dry_run {
		return CheckResult {
			name: check_name.into(),
			status: CheckStatus::DryRun,
			detail: format!("would verify {kind}/{name} exists"),
		};
	}

	CheckResult {
		name: check_name.into(),
		status: CheckStatus::Pass,
		detail: format!("{kind}/{name} present"),
	}
}

fn check_crd_established(
	crd: &str,
	dry_run: bool,
	kc: Option<&Path>,
	runner: &mut dyn CommandRunner,
) -> CheckResult {
	let name = format!("crd:{crd}");
	let args = vec![
		"get".into(),
		"crd".into(),
		crd.into(),
		"-o".into(),
		"json".into(),
	];

	let output = match kubectl(runner, kc, &args) {
		Ok(out) => out,
		Err(error) => {
			return CheckResult {
				name,
				status: CheckStatus::Fail,
				detail: error.to_string(),
			};
		}
	};

	if dry_run {
		return CheckResult {
			name,
			status: CheckStatus::DryRun,
			detail: format!("would verify CRD `{crd}` is Established"),
		};
	}

	let parsed: Value = match serde_json::from_str(&output) {
		Ok(val) => val,
		Err(error) => {
			return CheckResult {
				name,
				status: CheckStatus::Fail,
				detail: format!("invalid CRD JSON: {error}"),
			};
		}
	};

	let established = parsed["status"]["conditions"]
		.as_array()
		.is_some_and(|conds| {
			conds
				.iter()
				.any(|c| c["type"] == "Established" && c["status"] == "True")
		});

	if !established {
		return CheckResult {
			name,
			status: CheckStatus::Fail,
			detail: format!("CRD `{crd}` is not Established"),
		};
	}

	CheckResult {
		name,
		status: CheckStatus::Pass,
		detail: format!("CRD `{crd}` Established"),
	}
}

fn check_cnpg_cluster_ready(
	shard: &str,
	expected_instances: u16,
	dry_run: bool,
	kc: Option<&Path>,
	runner: &mut dyn CommandRunner,
) -> CheckResult {
	let name = format!("postgres_shard:{shard}");
	let args = vec![
		"-n".into(),
		"database".into(),
		"get".into(),
		"cluster.postgresql.cnpg.io".into(),
		shard.into(),
		"-o".into(),
		"json".into(),
	];

	let output = match kubectl(runner, kc, &args) {
		Ok(out) => out,
		Err(error) => {
			return CheckResult {
				name,
				status: CheckStatus::Fail,
				detail: error.to_string(),
			};
		}
	};

	if dry_run {
		return CheckResult {
			name,
			status: CheckStatus::DryRun,
			detail: format!(
				"would verify CNPG Cluster database/{shard} has {expected_instances} ready \
				 instance(s)"
			),
		};
	}

	let parsed: Value = match serde_json::from_str(&output) {
		Ok(val) => val,
		Err(error) => {
			return CheckResult {
				name,
				status: CheckStatus::Fail,
				detail: format!("invalid CNPG Cluster JSON: {error}"),
			};
		}
	};

	let ready = parsed["status"]["readyInstances"].as_u64().unwrap_or(0);
	let expected = u64::from(expected_instances);

	if ready < expected {
		return CheckResult {
			name,
			status: CheckStatus::Fail,
			detail: format!(
				"CNPG Cluster database/{shard} has {ready}/{expected} ready instance(s)"
			),
		};
	}

	CheckResult {
		name,
		status: CheckStatus::Pass,
		detail: format!("CNPG Cluster database/{shard} healthy ({ready}/{expected} ready)"),
	}
}

fn check_cnpg_pooler_ready(
	pooler: &str,
	expected_instances: u16,
	dry_run: bool,
	kc: Option<&Path>,
	runner: &mut dyn CommandRunner,
) -> CheckResult {
	let name = format!("postgres_pooler:{pooler}");
	let args = vec![
		"-n".into(),
		"database".into(),
		"get".into(),
		"pooler.postgresql.cnpg.io".into(),
		pooler.into(),
		"-o".into(),
		"json".into(),
	];

	let output = match kubectl(runner, kc, &args) {
		Ok(out) => out,
		Err(error) => {
			return CheckResult {
				name,
				status: CheckStatus::Fail,
				detail: error.to_string(),
			};
		}
	};

	if dry_run {
		return CheckResult {
			name,
			status: CheckStatus::DryRun,
			detail: format!(
				"would verify CNPG Pooler database/{pooler} has {expected_instances} ready \
				 instance(s)"
			),
		};
	}

	let parsed: Value = match serde_json::from_str(&output) {
		Ok(val) => val,
		Err(error) => {
			return CheckResult {
				name,
				status: CheckStatus::Fail,
				detail: format!("invalid CNPG Pooler JSON: {error}"),
			};
		}
	};

	let ready = parsed["status"]["instances"].as_u64().unwrap_or(0);
	let expected = u64::from(expected_instances);

	if ready < expected {
		return CheckResult {
			name,
			status: CheckStatus::Fail,
			detail: format!(
				"CNPG Pooler database/{pooler} has {ready}/{expected} ready instance(s)"
			),
		};
	}

	CheckResult {
		name,
		status: CheckStatus::Pass,
		detail: format!("CNPG Pooler database/{pooler} healthy ({ready}/{expected} ready)"),
	}
}

#[expect(
	clippy::too_many_arguments,
	reason = "flat helper mapping workload coordinates and runner context"
)]
fn check_workload_ready(
	check_name: &str,
	namespace: &str,
	kind: &str,
	name: &str,
	expected_replicas: u16,
	dry_run: bool,
	kc: Option<&Path>,
	runner: &mut dyn CommandRunner,
) -> CheckResult {
	let args = vec![
		"-n".into(),
		namespace.into(),
		"get".into(),
		kind.into(),
		name.into(),
		"-o".into(),
		"json".into(),
	];

	let output = match kubectl(runner, kc, &args) {
		Ok(out) => out,
		Err(error) => {
			return CheckResult {
				name: check_name.into(),
				status: CheckStatus::Fail,
				detail: error.to_string(),
			};
		}
	};

	if dry_run {
		return CheckResult {
			name: check_name.into(),
			status: CheckStatus::DryRun,
			detail: format!(
				"would verify {kind}/{name} in {namespace} has {expected_replicas} ready \
				 replica(s)"
			),
		};
	}

	let parsed: Value = match serde_json::from_str(&output) {
		Ok(val) => val,
		Err(error) => {
			return CheckResult {
				name: check_name.into(),
				status: CheckStatus::Fail,
				detail: format!("invalid {kind} JSON: {error}"),
			};
		}
	};

	let ready = parsed["status"]["readyReplicas"].as_u64().unwrap_or(0);
	let expected = u64::from(expected_replicas);

	if ready < expected {
		return CheckResult {
			name: check_name.into(),
			status: CheckStatus::Fail,
			detail: format!("{namespace}/{kind}/{name} has {ready}/{expected} ready replica(s)"),
		};
	}

	CheckResult {
		name: check_name.into(),
		status: CheckStatus::Pass,
		detail: format!("{namespace}/{kind}/{name} ready ({ready}/{expected})"),
	}
}

fn probe_isolation(
	runtime_class: &str,
	dry_run: bool,
	kc: Option<&Path>,
	runner: &mut dyn CommandRunner,
) -> CheckResult {
	const PROBE_NS: &str = "lk-verify-probe";
	let overrides = serde_json::json!({
		"spec": {
			"runtimeClassName": runtime_class,
			"automountServiceAccountToken": false,
			"securityContext": {
				"runAsNonRoot": true,
				"runAsUser": 65532,
				"runAsGroup": 65532,
				"seccompProfile": {"type": "RuntimeDefault"}
			}
		}
	})
	.to_string();

	let create_ns = kubectl(
		runner,
		kc,
		&["create".into(), "namespace".into(), PROBE_NS.into()],
	);
	let label_ns = kubectl(
		runner,
		kc,
		&[
			"label".into(),
			"namespace".into(),
			PROBE_NS.into(),
			"app.kubernetes.io/managed-by=leptoskit-cloud".into(),
			"--overwrite".into(),
		],
	);
	let run_probe = kubectl(
		runner,
		kc,
		&[
			"-n".into(),
			PROBE_NS.into(),
			"run".into(),
			"isolation-probe".into(),
			"--image=busybox:1.36".into(),
			"--restart=Never".into(),
			"--rm".into(),
			"-i".into(),
			"--timeout=60s".into(),
			format!("--overrides={overrides}"),
			"--".into(),
			"sh".into(),
			"-c".into(),
			"uname -a".into(),
		],
	);
	let cleanup = kubectl(
		runner,
		kc,
		&[
			"delete".into(),
			"namespace".into(),
			PROBE_NS.into(),
			"--ignore-not-found=true".into(),
		],
	);

	if dry_run {
		return CheckResult {
			name: "isolation_probe".into(),
			status: CheckStatus::DryRun,
			detail: format!(
				"would run disposable pod under RuntimeClass `{runtime_class}` in `{PROBE_NS}` \
				 and clean up"
			),
		};
	}

	if let Err(error) = create_ns
		&& !error.to_string().contains("AlreadyExists")
	{
		return CheckResult {
			name: "isolation_probe".into(),
			status: CheckStatus::Fail,
			detail: format!("couldn't create probe namespace: {error}"),
		};
	}

	if let Err(error) = label_ns {
		return CheckResult {
			name: "isolation_probe".into(),
			status: CheckStatus::Fail,
			detail: format!("couldn't label probe namespace: {error}"),
		};
	}

	match (run_probe, cleanup) {
		(Ok(out), Ok(_)) => CheckResult {
			name: "isolation_probe".into(),
			status: CheckStatus::Pass,
			detail: format!(
				"disposable pod executed under `{runtime_class}` ({})",
				out.trim()
			),
		},
		(Err(error), _) => CheckResult {
			name: "isolation_probe".into(),
			status: CheckStatus::Fail,
			detail: format!("isolation probe pod failed: {error}"),
		},
		(Ok(_), Err(error)) => CheckResult {
			name: "isolation_probe".into(),
			status: CheckStatus::Fail,
			detail: format!("isolation probe succeeded but namespace cleanup failed: {error}"),
		},
	}
}

#[cfg(test)]
mod tests {
	use std::collections::VecDeque;

	use super::*;
	use crate::up::DryRunRunner;

	struct MockRunner {
		responses: VecDeque<Result<String, String>>,
		commands: Vec<Vec<String>>,
	}

	impl CommandRunner for MockRunner {
		fn run(
			&mut self,
			_program: &str,
			args: &[String],
			_cwd: Option<&Path>,
		) -> Result<String, PlatformError> {
			self.commands.push(args.to_vec());

			match self.responses.pop_front() {
				Some(Ok(out)) => Ok(out),
				Some(Err(err)) => Err(PlatformError::Invalid(err)),
				None => Ok("{}".into()),
			}
		}
	}

	#[test]
	fn dry_run_verifies_all_shards_poolers_and_cluster_filter() {
		let config = PlatformConfig::parse(include_str!("../examples/scale-1m.toml")).unwrap();
		let mut runner = DryRunRunner::default();
		let report = execute(
			&config,
			&VerifyOptions {
				cluster: Some("eu/eu-1".into()),
				kubeconfig: None,
				probe_isolation: true,
				dry_run: true,
			},
			&mut runner,
		)
		.expect("dry run verify");

		assert!(report.ok);
		assert!(report.dry_run);
		assert_eq!(report.clusters.len(), 1);
		let checks: Vec<&str> = report.clusters[0]
			.checks
			.iter()
			.map(|c| c.name.as_str())
			.collect();
		assert!(checks.contains(&"nodes"));
		assert!(checks.contains(&"runtime_class:gvisor"));
		assert!(checks.contains(&"worker_rbac"));
		assert!(checks.contains(&"worker_admission_policy"));
		assert!(checks.contains(&"network_policy:leptoskit-cloud-control/default-deny-ingress"));
		assert!(checks.contains(&"network_policy:leptoskit-cloud-control/control-ingress"));
		assert!(checks.contains(&"network_policy:leptoskit-cloud-control/relay-ingress"));
		assert!(checks.contains(&"network_policy:leptoskit-cloud-control/control-db-ingress"));
		assert!(checks.contains(&"network_policy:kube-system/control-dns"));
		assert!(checks.contains(&"network_policy:kube-system/cluster-worker-egress"));
		assert!(!checks.contains(&"network_policy:leptoskit-cloud-control/platform-ingress"));
		assert!(checks.contains(&"postgres_shard:shared"));

		assert!(checks.contains(&"postgres_shard:shared-2"));
		assert!(checks.contains(&"postgres_shard:shared-3"));
		assert!(checks.contains(&"postgres_shard:shared-4"));
		assert!(checks.contains(&"postgres_pooler:shared-4-pooler-rw"));
		assert!(checks.contains(&"isolation_probe"));

		let rendered = report.render_text();
		assert!(rendered.contains("Cluster eu/eu-1 [DRY-RUN]"));
		assert!(rendered.contains("postgres_shard:shared-4"));

		let unknown = execute(
			&config,
			&VerifyOptions {
				cluster: Some("ap/missing".into()),
				..VerifyOptions::default()
			},
			&mut runner,
		);
		assert!(unknown.is_err());
	}

	#[test]
	fn live_verify_reports_pass_and_detects_degraded_shard() {
		let mut config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
		config.postgres.shards = 2;
		config.postgres.instances = 1;
		config.postgres.pooler.enabled = false;

		let mut responses = VecDeque::new();
		// 1. nodes (1 ready node matches launch.toml's 1 node)
		responses.push_back(Ok(
			r#"{"items":[{"status":{"conditions":[{"type":"Ready","status":"True"}]}}]}"#.into(),
		));
		// 2. runtimeclass gvisor
		responses.push_back(Ok(r#"{"handler":"runsc"}"#.into()));
		// 3. worker_rbac + VAP + binding
		responses.push_back(Ok(serde_json::to_string(
			&leptoskit_cloud_runtime::kubernetes::worker_rbac(
				"kube-system",
				"leptoskit-cloud-worker",
			)
			.0,
		)
		.unwrap()));
		responses.push_back(Ok(
			"validatingadmissionpolicy/leptoskit-cloud-worker-scope".into()
		));
		responses.push_back(Ok("validatingadmissionpolicybinding/\
		                        leptoskit-cloud-worker-scope"
			.into()));
		// 4. NetworkPolicies: 5 platform namespaces (kube-system, cnpg-system,
		//    database, keda, cert-manager) + tenant-dns = 6
		for _ in 0..6 {
			responses.push_back(Ok("networkpolicy/ok".into()));
		}

		// 5. 4 CRDs established
		for _ in 0..4 {
			responses.push_back(Ok(
				r#"{"status":{"conditions":[{"type":"Established","status":"True"}]}}"#.into(),
			));
		}

		// 6. KEDA HTTP interceptor
		responses.push_back(Ok(r#"{"status":{"readyReplicas":1}}"#.into()));
		// 7. Postgres shard `shared` ready, `shared-2` degraded (0/1 ready)
		responses.push_back(Ok(r#"{"status":{"readyInstances":1}}"#.into()));
		responses.push_back(Ok(r#"{"status":{"readyInstances":0}}"#.into()));

		let mut runner = MockRunner {
			responses,
			commands: Vec::new(),
		};
		let report = execute(&config, &VerifyOptions::default(), &mut runner).expect("verify");
		assert!(!report.ok);
		let cluster = &report.clusters[0];
		assert!(!cluster.ok);
		assert_eq!(
			cluster
				.checks
				.iter()
				.find(|c| c.name == "worker_rbac")
				.unwrap()
				.status,
			CheckStatus::Pass
		);
		assert_eq!(
			cluster
				.checks
				.iter()
				.find(|c| c.name == "postgres_shard:shared")
				.unwrap()
				.status,
			CheckStatus::Pass
		);
		assert_eq!(
			cluster
				.checks
				.iter()
				.find(|c| c.name == "postgres_shard:shared-2")
				.unwrap()
				.status,
			CheckStatus::Fail
		);
	}

	#[test]
	fn the_policy_that_was_replaced_has_to_be_gone() {
		for (answer, status) in [
			("", CheckStatus::Pass),
			(
				"networkpolicy.networking.k8s.io/platform-ingress\n",
				CheckStatus::Fail,
			),
		] {
			let mut runner = MockRunner {
				responses: VecDeque::from([Ok(answer.to_owned())]),
				commands: Vec::new(),
			};
			let check = check_replaced_policy(false, None, &mut runner);
			assert_eq!(check.status, status, "{check:?}");
		}
	}

	#[test]
	fn worker_rbac_check_requires_write_only_secrets_and_rejects_read_verbs() {
		let mut runner = MockRunner {
			responses: VecDeque::from([Ok(serde_json::to_string(
				&leptoskit_cloud_runtime::kubernetes::worker_rbac(
					"kube-system",
					"leptoskit-cloud-worker",
				)
				.0,
			)
			.unwrap())]),
			commands: Vec::new(),
		};
		let pass = check_worker_rbac(false, None, &mut runner);
		assert_eq!(pass.status, CheckStatus::Pass, "{pass:?}");

		for bad_verb in ["get", "list", "watch", "*"] {
			let role = serde_json::json!({
				"rules": [{
					"apiGroups": [""],
					"resources": ["secrets"],
					"verbs": ["create", "patch", "delete", bad_verb]
				}]
			});
			let mut runner = MockRunner {
				responses: VecDeque::from([Ok(role.to_string())]),
				commands: Vec::new(),
			};
			let fail = check_worker_rbac(false, None, &mut runner);
			assert_eq!(fail.status, CheckStatus::Fail, "must reject {bad_verb}");
			assert!(fail.detail.contains(bad_verb), "{fail:?}");
		}

		// Missing required write verb also fails.
		let missing_patch = serde_json::json!({
			"rules": [{
				"apiGroups": [""],
				"resources": ["secrets"],
				"verbs": ["create", "delete"]
			}]
		});
		let mut runner = MockRunner {
			responses: VecDeque::from([Ok(missing_patch.to_string())]),
			commands: Vec::new(),
		};
		let fail = check_worker_rbac(false, None, &mut runner);
		assert_eq!(fail.status, CheckStatus::Fail);
		assert!(fail.detail.contains("patch"), "{fail:?}");
	}
}
