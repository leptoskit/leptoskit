//! One-click, idempotent cluster provisioning (`leptoskit-cloud-platform up`).
//!
//! Orchestrates the existing deterministic generators in strict dependency
//! order behind a testable [`CommandRunner`] boundary:
//!
//! 1. Generate Phase 1 (`<region>/<cluster>/main.tf.json` and
//!    `<region>/<cluster>/addons/`).
//! 2. Run `tofu init` + `tofu apply` in each generated cluster directory and
//!    capture `tofu output -json` in memory (never writing sensitive outputs to
//!    disk) when cloud nodes exist.
//! 3. Generate Phase 2 (`<region>/<cluster>/<node>.sh`) using the captured
//!    outputs.
//! 4. Bootstrap nodes over SSH in deterministic quorum order (first server →
//!    remaining servers → agents), transferring each generated `<node>.sh`.
//! 5. Apply Kubernetes add-ons and platform workloads phase-by-phase with
//!    explicit readiness waits between phases: `00-namespaces` → `01-secrets` →
//!    `10-*` → `20-charts` (wait CRDs) → `21-http` (wait KEDA HTTP) → `30-*`
//!    (wait CNPG + wildcard cert) → `40-tunnel` → `50-control-plane` (wait
//!    migration + rollout) → `60-workers` (wait worker Deployment/StatefulSet
//!    rollouts) → `70-updates`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use crate::PlatformError;
use crate::addons::workloads::CONTROL_NAMESPACE;
use crate::addons::workloads::REPLACED_POLICY;
use crate::config::Cluster;
use crate::config::PlatformConfig;
use crate::config::Pool;
use crate::config::Role;

/// Options controlling `leptoskit-cloud-platform up`.
#[derive(Debug, Clone)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "direct mirror of independent CLI skip and dry-run flags"
)]
pub struct UpOptions {
	/// Output directory for generated artifacts (uses ownership tracking).
	pub out: PathBuf,
	/// When true, records the exact commands without executing them.
	pub dry_run: bool,
	/// Skip `OpenTofu` init/apply (e.g. for existing bare-metal hosts).
	pub skip_tofu: bool,
	/// Skip SSH node bootstrap.
	pub skip_bootstrap: bool,
	/// Skip kubectl apply & readiness wait phases.
	pub skip_apply: bool,
	/// Optional kubeconfig path passed to every `kubectl` invocation.
	pub kubeconfig: Option<PathBuf>,
	/// SSH user for node bootstrap (default `root`).
	pub ssh_user: String,
	/// The declaration as its author wrote it: a cluster with `[updates]`
	/// keeps it.
	pub declaration: String,
}

/// Execution boundary for external CLI tools (`tofu`, `ssh`, `scp`, `kubectl`).
pub trait CommandRunner {
	/// Executes `program` with `args` (no shell interpolation) and returns
	/// stdout on success.
	///
	/// # Errors
	///
	/// Returns [`PlatformError::Invalid`] or [`PlatformError::Io`] on failure.
	fn run(
		&mut self,
		program: &str,
		args: &[String],
		cwd: Option<&Path>,
	) -> Result<String, PlatformError>;
}

/// Real process runner using [`std::process::Command`].
#[derive(Debug, Default)]
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
	fn run(
		&mut self,
		program: &str,
		args: &[String],
		cwd: Option<&Path>,
	) -> Result<String, PlatformError> {
		let mut cmd = Command::new(program);
		cmd.args(args);

		if let Some(dir) = cwd {
			cmd.current_dir(dir);
		}

		let output = cmd.output()?;

		if !output.status.success() {
			let stderr = String::from_utf8_lossy(&output.stderr);
			return Err(PlatformError::Invalid(format!(
				"`{program} {}` failed ({}): {}",
				args.join(" "),
				output.status,
				stderr.trim()
			)));
		}

		Ok(String::from_utf8_lossy(&output.stdout).into_owned())
	}
}

/// Recording dry-run runner that never spawns external processes.
#[derive(Debug, Default)]
pub struct DryRunRunner {
	/// Recorded `(program, args, cwd)` invocations in execution order.
	pub commands: Vec<(String, Vec<String>, Option<PathBuf>)>,
}

impl CommandRunner for DryRunRunner {
	fn run(
		&mut self,
		program: &str,
		args: &[String],
		cwd: Option<&Path>,
	) -> Result<String, PlatformError> {
		self.commands.push((
			program.to_owned(),
			args.to_vec(),
			cwd.map(Path::to_path_buf),
		));

		if program == "tofu" && args.first().map(String::as_str) == Some("output") {
			return Ok("{}".to_owned());
		}

		Ok(String::new())
	}
}

/// The phase that applies the rules between namespaces.
pub(crate) const POLICY_PHASE: &str = "10-policies";

/// Strict phase ordering for `kubectl apply` and intervening readiness gates.
pub(crate) const APPLY_PHASES: &[&str] = &[
	"00-namespaces",
	"01-secrets",
	"10-runtime",
	"10-worker-rbac",
	POLICY_PHASE,
	"20-charts",
	"21-http",
	"30-certificates",
	"30-database",
	"30-registry",
	"40-tunnel",
	"50-control-plane",
	"60-workers",
	"70-updates",
];

/// Executes the full idempotent `up` workflow and returns a human-readable
/// summary transcript.
///
/// # Errors
///
/// Returns [`PlatformError`] if config validation, file generation, or any
/// external tool invocation fails.
#[expect(
	clippy::too_many_lines,
	reason = "linear five-phase provisioning pipeline kept together for auditability"
)]
pub fn execute(
	config: &PlatformConfig,
	options: &UpOptions,
	runner: &mut dyn CommandRunner,
) -> Result<String, PlatformError> {
	config.validate()?;
	let mut transcript = String::new();

	// 1. Phase-one generation: OpenTofu + Kubernetes manifests.
	let mut phase1 = crate::tofu::generate(config)?;
	let mut addon_files = crate::addons::generate(config)?;
	addon_files.extend(crate::addons::declarations(config, &options.declaration)?);
	phase1.extend(addon_files.clone());
	crate::cli::write_generated_files(&options.out, "generate", &phase1)?;
	writeln!(transcript, "phase 1: generated {} files", phase1.len())?;

	// 2. Per-cluster OpenTofu apply + in-memory output capture.
	let has_cloud = config
		.regions
		.values()
		.flat_map(|r| r.clusters.values())
		.flat_map(|c| c.nodes.values())
		.any(crate::config::Node::cloud);

	let mut combined_outputs = serde_json::Map::new();
	let mut cluster_addresses: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
	let mut applied_clusters = 0_usize;

	if !options.skip_tofu {
		for (region, entry) in &config.regions {
			for (cluster_name, cluster) in &entry.clusters {
				let tofu_dir = options.out.join(region).join(cluster_name);

				if !tofu_dir.join("main.tf.json").is_file() {
					continue;
				}

				runner.run(
					"tofu",
					&["init".into(), "-input=false".into()],
					Some(&tofu_dir),
				)?;
				runner.run(
					"tofu",
					&[
						"apply".into(),
						"-auto-approve".into(),
						"-input=false".into(),
					],
					Some(&tofu_dir),
				)?;
				applied_clusters += 1;

				let cluster_has_cloud = cluster.nodes.values().any(crate::config::Node::cloud);

				if cluster_has_cloud {
					let raw =
						runner.run("tofu", &["output".into(), "-json".into()], Some(&tofu_dir))?;

					if !options.dry_run {
						let (parsed, addresses) = parse_tofu_outputs(&raw)?;
						let key = format!("{region}/{cluster_name}");
						cluster_addresses.insert(key.clone(), addresses);

						combined_outputs.insert(key, parsed);
					}
				}
			}
		}
	}

	if applied_clusters > 0 {
		writeln!(
			transcript,
			"phase 2: OpenTofu applied ({applied_clusters} cluster(s))"
		)?;
	} else {
		writeln!(transcript, "phase 2: OpenTofu skipped")?;
	}

	let tofu_outputs = if combined_outputs.is_empty() {
		None
	} else {
		Some(serde_json::Value::Object(combined_outputs).to_string())
	};

	// 3. Phase-two generation: node bootstrap scripts & cloud-init wrappers.
	let can_bootstrap_generate = !has_cloud || (tofu_outputs.is_some() && !options.dry_run);

	if can_bootstrap_generate {
		let bootstrap_files = crate::bootstrap::generate(config, tofu_outputs.as_deref())?;
		crate::cli::write_generated_files(&options.out, "bootstrap", &bootstrap_files)?;
		writeln!(
			transcript,
			"phase 3: generated {} bootstrap files",
			bootstrap_files.len()
		)?;
	} else {
		writeln!(
			transcript,
			"phase 3: bootstrap generation deferred until real OpenTofu outputs exist (dry-run)"
		)?;
	}

	// 4. SSH node bootstrap in strict quorum order (first server -> remaining
	// servers -> agents).
	if !options.skip_bootstrap && can_bootstrap_generate {
		for (region, entry) in &config.regions {
			for (cluster_name, cluster) in &entry.clusters {
				let key = format!("{region}/{cluster_name}");
				let machines = crate::topology::machines(cluster, cluster_addresses.get(&key))?;
				let servers: Vec<_> = machines
					.iter()
					.filter(|m| m.node.role() == Role::Server)
					.collect();
				let agents: Vec<_> = machines
					.iter()
					.filter(|m| m.node.role() == Role::Agent)
					.collect();

				for machine in servers.into_iter().chain(agents) {
					let script_path = options
						.out
						.join(region)
						.join(cluster_name)
						.join(format!("{}.sh", machine.id));

					if !script_path.is_file() {
						return Err(PlatformError::Invalid(format!(
							"missing generated bootstrap script {}",
							script_path.display()
						)));
					}

					let target_host = &machine.public;
					let remote_script = format!("/root/leptoskit-bootstrap-{}.sh", machine.id);
					let dest = format!("{}@{target_host}:{remote_script}", options.ssh_user);
					runner.run(
						"scp",
						&[script_path.to_string_lossy().into_owned(), dest],
						None,
					)?;
					runner.run(
						"ssh",
						&[
							format!("{}@{target_host}", options.ssh_user),
							format!("chmod 0700 {remote_script} && bash {remote_script}"),
						],
						None,
					)?;
				}

				writeln!(transcript, "phase 4: bootstrapped {region}/{cluster_name}")?;
			}
		}
	} else {
		writeln!(transcript, "phase 4: node bootstrap skipped")?;
	}

	// 5. Phase-ordered kubectl apply + readiness gates.
	if options.skip_apply {
		writeln!(transcript, "phase 5: kubectl apply skipped")?;
	} else {
		for (region, entry) in &config.regions {
			for (cluster_name, cluster) in &entry.clusters {
				let prefix = format!("{region}/{cluster_name}/addons/");
				let cluster_files: Vec<&String> = addon_files
					.keys()
					.filter(|path| path.starts_with(&prefix))
					.collect();

				for &phase in APPLY_PHASES {
					let phase_prefix = format!("{prefix}{phase}-");
					let matching: Vec<PathBuf> = cluster_files
						.iter()
						.filter(|path| path.starts_with(&phase_prefix))
						.map(|path| options.out.join(path))
						.collect();

					if matching.is_empty() {
						continue;
					}

					for file in &matching {
						kubectl(
							runner,
							options.kubeconfig.as_deref(),
							&[
								"apply".into(),
								"-f".into(),
								file.to_string_lossy().into_owned(),
							],
						)?;
					}

					let has_control_plane = config.control_plane.is_some()
						&& region == &config.default_region
						&& cluster_name == &config.edge.cluster;

					// What replaces it is there now. Rules add up, so that holds
					// nothing back until this one is gone.
					if phase == POLICY_PHASE && has_control_plane {
						kubectl(
							runner,
							options.kubeconfig.as_deref(),
							&[
								"-n",
								CONTROL_NAMESPACE,
								"delete",
								"networkpolicy",
								REPLACED_POLICY,
								"--ignore-not-found",
							]
							.map(str::to_owned),
						)?;
					}

					wait_after_phase(
						runner,
						options.kubeconfig.as_deref(),
						config,
						cluster,
						phase,
					)?;
				}

				writeln!(
					transcript,
					"phase 5: applied add-ons and workloads for {region}/{cluster_name}"
				)?;
			}
		}
	}

	Ok(transcript)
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

fn parse_tofu_outputs(
	raw: &str,
) -> Result<(serde_json::Value, BTreeMap<String, String>), PlatformError> {
	let parsed: serde_json::Value = serde_json::from_str(raw)
		.map_err(|_| PlatformError::Invalid("invalid OpenTofu outputs JSON".into()))?;
	let addresses: BTreeMap<String, String> =
		serde_json::from_value(parsed["node_addresses"]["value"].clone()).map_err(|_| {
			PlatformError::Invalid("OpenTofu outputs require node_addresses.value map".into())
		})?;
	Ok((parsed, addresses))
}

fn worker_workload_kind(replicas: Option<u16>) -> &'static str {
	if replicas.unwrap_or(1) > 1 {
		"statefulset"
	} else {
		"deployment"
	}
}

/// Waits for something a chart makes: `kubectl wait` and `rollout status` fail
/// at once for what isn't there yet.
fn wait_until_made(
	runner: &mut dyn CommandRunner,
	kubeconfig: Option<&Path>,
	namespace: &str,
	object: &str,
) -> Result<(), PlatformError> {
	kubectl(
		runner,
		kubeconfig,
		&[
			"-n".into(),
			namespace.into(),
			"wait".into(),
			"--for=create".into(),
			object.into(),
			"--timeout=600s".into(),
		],
	)?;
	Ok(())
}

/// Has the pooler answer with the server's current certificate, without a
/// restart, once that one is good for the pooler's own name.
///
/// `CloudNativePG` doesn't tell a `Pooler` that the server's certificate is
/// another one: the pooler finds out when its own object changes, or up to ten
/// hours later. Until then apps refuse it for the name it doesn't have.
fn reload_pooler(
	runner: &mut dyn CommandRunner,
	kubeconfig: Option<&Path>,
	cluster: &str,
) -> Result<(), PlatformError> {
	let pooler = format!("{cluster}-pooler-rw");

	kubectl(
		runner,
		kubeconfig,
		&[
			"-n".into(),
			"database".into(),
			"wait".into(),
			format!(
				"--for=jsonpath={{.status.certificates.serverAltDNSNames[?(@==\"{pooler}\")]}}={pooler}"
			),
			format!("cluster/{cluster}"),
			"--timeout=300s".into(),
		],
	)?;
	let certificate = kubectl(
		runner,
		kubeconfig,
		&[
			"-n".into(),
			"database".into(),
			"get".into(),
			format!("secret/{cluster}-server"),
			"-o".into(),
			"jsonpath={.metadata.resourceVersion}".into(),
		],
	)?;
	kubectl(
		runner,
		kubeconfig,
		&[
			"-n".into(),
			"database".into(),
			"annotate".into(),
			format!("pooler/{pooler}"),
			format!("leptoskit.dev/server-certificate={}", certificate.trim()),
			"--overwrite".into(),
		],
	)?;

	Ok(())
}

pub(crate) fn wait_after_phase(
	runner: &mut dyn CommandRunner,
	kubeconfig: Option<&Path>,
	config: &PlatformConfig,
	cluster: &Cluster,
	phase: &str,
) -> Result<(), PlatformError> {
	match phase {
		"20-charts" => {
			for crd in [
				"crd/clusters.postgresql.cnpg.io",
				"crd/poolers.postgresql.cnpg.io",
				"crd/scaledobjects.keda.sh",
				"crd/certificates.cert-manager.io",
			] {
				wait_until_made(runner, kubeconfig, "", crd)?;
				kubectl(
					runner,
					kubeconfig,
					&[
						"wait".into(),
						"--for=condition=Established".into(),
						"--timeout=300s".into(),
						crd.into(),
					],
				)?;
			}
		}
		"21-http" => {
			wait_until_made(
				runner,
				kubeconfig,
				"keda",
				"deployment/keda-add-ons-http-interceptor",
			)?;
			kubectl(
				runner,
				kubeconfig,
				&[
					"-n".into(),
					"keda".into(),
					"rollout".into(),
					"status".into(),
					"deployment/keda-add-ons-http-interceptor".into(),
					"--timeout=300s".into(),
				],
			)?;
		}
		"30-database" => {
			for shard in 1..=config.postgres.shards {
				let cluster_name = if shard == 1 {
					"shared".to_owned()
				} else {
					format!("shared-{shard}")
				};

				kubectl(
					runner,
					kubeconfig,
					&[
						"-n".into(),
						"database".into(),
						"wait".into(),
						"--for=condition=Ready".into(),
						format!("cluster/{cluster_name}"),
						"--timeout=600s".into(),
					],
				)?;

				if config.postgres.pooler.enabled {
					reload_pooler(runner, kubeconfig, &cluster_name)?;
				}
			}
		}
		"50-control-plane" => {
			kubectl(
				runner,
				kubeconfig,
				&[
					"-n".into(),
					"leptoskit-cloud-control".into(),
					"wait".into(),
					"--for=condition=complete".into(),
					"job/control-migrate".into(),
					"--timeout=300s".into(),
				],
			)?;

			for deployment in ["deployment/control", "deployment/relay"] {
				kubectl(
					runner,
					kubeconfig,
					&[
						"-n".into(),
						"leptoskit-cloud-control".into(),
						"rollout".into(),
						"status".into(),
						deployment.into(),
						"--timeout=300s".into(),
					],
				)?;
			}
		}
		"60-workers" => {
			let cluster_kind = worker_workload_kind(config.scaling.cluster_worker_replicas);
			kubectl(
				runner,
				kubeconfig,
				&[
					"-n".into(),
					"kube-system".into(),
					"rollout".into(),
					"status".into(),
					format!("{cluster_kind}/cluster-worker"),
					"--timeout=300s".into(),
				],
			)?;
			if let Some(workers) = &config.workers {
				let has_build_pool = cluster.nodes.values().any(|n| n.pool() == Pool::Build);

				if workers.build_image.is_some()
					&& (has_build_pool || workers.allow_build_on_shared_node)
				{
					let build_kind = worker_workload_kind(config.scaling.build_worker_replicas);
					kubectl(
						runner,
						kubeconfig,
						&[
							"-n".into(),
							"kube-system".into(),
							"rollout".into(),
							"status".into(),
							format!("{build_kind}/build-worker"),
							"--timeout=300s".into(),
						],
					)?;
				}
			}
		}
		_ => {}
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn dry_run_orders_phases_and_waits_for_crds_before_http_and_db() {
		let config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
		let dir = tempfile::tempdir().unwrap();
		let mut runner = DryRunRunner::default();
		let options = UpOptions {
			out: dir.path().to_path_buf(),
			dry_run: true,
			skip_tofu: false,
			skip_bootstrap: false,
			skip_apply: false,
			kubeconfig: Some(PathBuf::from("/tmp/k3s.yaml")),
			ssh_user: "root".into(),
			declaration: String::new(),
		};

		let transcript = execute(&config, &options, &mut runner).unwrap();
		assert!(transcript.contains("phase 1: generated"));
		assert!(transcript.contains("phase 2: OpenTofu applied (1 cluster(s))"));
		assert!(transcript.contains("phase 5: applied add-ons"));

		// Phase 2 runs OpenTofu inside `<out>/<region>/<cluster>` where
		// main.tf.json lives.
		let tofu_cmds: Vec<_> = runner
			.commands
			.iter()
			.filter(|(program, ..)| program == "tofu")
			.collect();
		assert_eq!(tofu_cmds.len(), 2);
		assert_eq!(tofu_cmds[0].1, vec!["init", "-input=false"]);
		assert_eq!(
			tofu_cmds[0].2.as_deref(),
			Some(dir.path().join("eu/launch").as_path())
		);
		assert!(dir.path().join("eu/launch/main.tf.json").is_file());

		// Phase 4 transfers the actual generated `<region>/<cluster>/<node>.sh`
		// file.
		let scp_cmds: Vec<_> = runner
			.commands
			.iter()
			.filter(|(program, ..)| program == "scp")
			.collect();
		assert_eq!(scp_cmds.len(), 1);
		let expected_script = dir.path().join("eu/launch/box-0.sh");
		assert!(expected_script.is_file());
		assert_eq!(scp_cmds[0].1[0], expected_script.to_string_lossy());
		assert_eq!(
			scp_cmds[0].1[1],
			"root@203.0.113.10:/root/leptoskit-bootstrap-box-0.sh"
		);

		let kubectl_args: Vec<String> = runner
			.commands
			.iter()
			.filter(|(program, ..)| program == "kubectl")
			.map(|(_, args, _)| args.join(" "))
			.collect();

		let pos = |needle: &str| {
			kubectl_args
				.iter()
				.position(|line| line.contains(needle))
				.unwrap_or_else(|| panic!("missing `{needle}` in {kubectl_args:?}"))
		};

		assert!(pos("00-namespaces-") < pos("01-secrets-"));
		assert!(pos("01-secrets-") < pos("10-worker-rbac-"));
		assert!(pos("10-worker-rbac-") < pos("20-charts-"));
		assert!(pos("20-charts-") < pos("crd/clusters.postgresql.cnpg.io"));
		assert!(pos("crd/clusters.postgresql.cnpg.io") < pos("21-http-"));
		assert!(pos("21-http-") < pos("keda-add-ons-http-interceptor"));
		assert!(pos("keda-add-ons-http-interceptor") < pos("30-database-"));
		assert!(pos("30-database-") < pos("cluster/shared"));

		// The pooler hears of the certificate once that has the pooler's name.
		assert!(pos("cluster/shared") < pos("serverAltDNSNames"));
		assert!(pos("serverAltDNSNames") < pos("get secret/shared-server"));
		assert!(pos("get secret/shared-server") < pos("annotate pooler/shared-pooler-rw"));
		assert!(pos("annotate pooler/shared-pooler-rw") < pos("40-tunnel-"));
	}

	#[test]
	fn full_stack_waits_for_deployments_and_statefulsets_when_scaled() {
		let mut config =
			PlatformConfig::parse(include_str!("../examples/full-stack.toml")).unwrap();
		let dir = tempfile::tempdir().unwrap();
		let mut runner = DryRunRunner::default();
		let options = UpOptions {
			out: dir.path().to_path_buf(),
			dry_run: true,
			skip_tofu: true,
			skip_bootstrap: true,
			skip_apply: false,
			kubeconfig: None,
			ssh_user: "root".into(),
			declaration: String::new(),
		};

		execute(&config, &options, &mut runner).unwrap();
		let baseline_kubectl: Vec<String> = runner
			.commands
			.iter()
			.filter(|(program, ..)| program == "kubectl")
			.map(|(_, args, _)| args.join(" "))
			.collect();
		assert!(
			baseline_kubectl
				.iter()
				.any(|line| line.contains("rollout status deployment/cluster-worker"))
		);
		assert!(
			baseline_kubectl
				.iter()
				.any(|line| line.contains("rollout status deployment/build-worker"))
		);

		config.scaling.cluster_worker_replicas = Some(2);
		config.scaling.build_worker_replicas = Some(2);
		let scaled_dir = tempfile::tempdir().unwrap();
		let mut scaled_runner = DryRunRunner::default();
		let scaled_options = UpOptions {
			out: scaled_dir.path().to_path_buf(),
			..options
		};

		execute(&config, &scaled_options, &mut scaled_runner).unwrap();
		let scaled_kubectl: Vec<String> = scaled_runner
			.commands
			.iter()
			.filter(|(program, ..)| program == "kubectl")
			.map(|(_, args, _)| args.join(" "))
			.collect();
		assert!(
			scaled_kubectl
				.iter()
				.any(|line| line.contains("rollout status statefulset/cluster-worker"))
		);
		assert!(
			scaled_kubectl
				.iter()
				.any(|line| line.contains("rollout status statefulset/build-worker"))
		);
	}

	#[test]
	fn cloud_nodes_resolve_public_ips_from_tofu_outputs_for_ssh() {
		struct CloudOutputRunner {
			commands: Vec<(String, Vec<String>, Option<PathBuf>)>,
		}

		impl CommandRunner for CloudOutputRunner {
			fn run(
				&mut self,
				program: &str,
				args: &[String],
				cwd: Option<&Path>,
			) -> Result<String, PlatformError> {
				self.commands.push((
					program.to_owned(),
					args.to_vec(),
					cwd.map(Path::to_path_buf),
				));

				if program == "tofu" && args.first().map(String::as_str) == Some("output") {
					return Ok(r#"{"node_addresses":{"value":{"control-0":"198.51.100.20","control-1":"198.51.100.21","control-2":"198.51.100.22"}}}"#.to_owned());
				}

				Ok(String::new())
			}
		}

		let config = PlatformConfig::parse(include_str!("../examples/growth.toml")).unwrap();
		let dir = tempfile::tempdir().unwrap();
		let mut runner = CloudOutputRunner {
			commands: Vec::new(),
		};
		let options = UpOptions {
			out: dir.path().to_path_buf(),
			dry_run: false,
			skip_tofu: false,
			skip_bootstrap: false,
			skip_apply: true,
			kubeconfig: None,
			ssh_user: "root".into(),
			declaration: String::new(),
		};

		let transcript = execute(&config, &options, &mut runner).unwrap();
		assert!(transcript.contains("phase 2: OpenTofu applied (1 cluster(s))"));
		assert!(transcript.contains("phase 4: bootstrapped eu/growth"));

		let scp_targets: Vec<String> = runner
			.commands
			.iter()
			.filter(|(program, ..)| program == "scp")
			.map(|(_, args, _)| args[1].clone())
			.collect();
		assert!(
			scp_targets
				.iter()
				.any(|t| t == "root@198.51.100.20:/root/leptoskit-bootstrap-control-0.sh"),
			"expected cloud node control-0 to use OpenTofu-resolved IP, got {scp_targets:?}"
		);
		assert!(
			!scp_targets.iter().any(|t| t.contains("@control-0:")),
			"cloud node must not SSH to raw node id: {scp_targets:?}"
		);
	}

	#[test]
	fn skip_flags_omit_disabled_stages() {
		let config = PlatformConfig::parse(include_str!("../examples/launch.toml")).unwrap();
		let dir = tempfile::tempdir().unwrap();
		let mut runner = DryRunRunner::default();
		let options = UpOptions {
			out: dir.path().to_path_buf(),
			dry_run: true,
			skip_tofu: true,
			skip_bootstrap: true,
			skip_apply: true,
			kubeconfig: None,
			ssh_user: "root".into(),
			declaration: String::new(),
		};
		let transcript = execute(&config, &options, &mut runner).unwrap();
		assert_eq!(runner.commands.len(), 0);
		assert!(transcript.contains("OpenTofu skipped"));
		assert!(transcript.contains("node bootstrap skipped"));

		assert!(transcript.contains("kubectl apply skipped"));
	}
}
