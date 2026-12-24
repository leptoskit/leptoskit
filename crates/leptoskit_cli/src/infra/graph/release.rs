//! Operator-directed graph releases. Plans are compared to freshly checked
//! inputs at every consumption; neither a plan nor its checksum grants
//! approval.
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command as Process;
use std::process::Stdio;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use base64::Engine as _;
use leptoskit_config::LeptoskitConfig;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest as _;

mod approval;
mod contracts;
mod edge_runtime;
mod ordering;
mod payload;
mod recovery;

#[derive(Debug, clap::Subcommand)]
pub enum Command {
	/// Save a release plan after checking independent artifact and host pins.
	#[command(disable_version_flag = true)]
	Plan(Args),
	/// Prepare candidates, recheck inputs, then activate each host.
	#[command(disable_version_flag = true)]
	Apply(Args),
	/// Read journals and current pointers without claiming runtime readiness.
	#[command(disable_version_flag = true)]
	Status(Args),
	/// Reactivate an installed release, rechecking its original inputs.
	#[command(disable_version_flag = true)]
	Rollback(Args),
}

#[derive(Debug, clap::Args)]
pub struct Args {
	/// Directory containing captured graph artifacts and manifest.json.
	#[arg(long)]
	bundle: PathBuf,
	/// Independently obtained graph manifest digest.
	#[arg(long)]
	sha256: String,
	/// Independently maintained host/runtime trust document.
	#[arg(long)]
	trust: PathBuf,
	/// Independently obtained SHA-256 of the host/runtime trust document.
	#[arg(long)]
	trust_sha256: String,
	/// Supplied Linux Caddy executable; required only for selected public
	/// hosts.
	#[arg(long, requires = "caddy_sha256")]
	caddy: Option<PathBuf>,
	/// Independently obtained SHA-256 of the Linux Caddy executable.
	#[arg(long, requires = "caddy")]
	caddy_sha256: Option<String>,
	/// Signed graph release approval bundle; required when `--policy strict`.
	#[arg(long, requires = "approval_sha256")]
	approval: Option<PathBuf>,
	/// Independently obtained SHA-256 of the signed graph release approval
	/// bundle.
	#[arg(long, requires = "approval")]
	approval_sha256: Option<String>,
	/// Independently maintained graph approval trust policy; required when
	/// `--policy strict`.
	#[arg(long, requires = "approval_trust_sha256")]
	approval_trust: Option<PathBuf>,
	/// Independently obtained SHA-256 of the graph approval trust policy.
	#[arg(long, requires = "approval_trust")]
	approval_trust_sha256: Option<String>,
	/// Release identifier; rollback selects a previously installed version.
	#[arg(long)]
	version: String,
	/// Selected graph unit, such as frontends.docs; repeat for multiple units.
	#[arg(long, required = true)]
	unit: Vec<String>,
	/// Saved plan file. Apply/status/rollback compare it to current inputs.
	#[arg(long)]
	plan: PathBuf,
	/// Recover an existing operation using the independently obtained digest of
	/// its original saved plan. Retains historical operation/host identities.
	#[arg(long)]
	recover_plan_sha256: Option<String>,
	/// Release authorization policy: `operator` checks independent pins;
	/// `strict` requires signed quorum approvals via `--approval` and
	/// `--approval-trust`.
	#[arg(long, default_value = "operator", value_parser = ["operator", "strict"])]
	policy: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Trust {
	hosts: BTreeMap<String, TrustedHost>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TrustedHost {
	ipv4: std::net::Ipv4Addr,
	port: u16,
	/// Exact independently trusted ssh-ed25519 public key (type and base64).
	host_key: String,
	/// Absolute local private key path; credential bytes never enter the plan.
	identity: PathBuf,
	architecture: crate::verify::graph::linux::Architecture,
	/// Public certificate or tunnel configuration inputs; never private keys.
	prerequisites: BTreeMap<String, String>,
	/// Required for tunnel ingress; independently pinned systemd service.
	tunnel: Option<Tunnel>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Tunnel {
	unit: String,
	fragment: String,
	sha256: String,
}

fn hash(bytes: &[u8]) -> String {
	hex::encode(sha2::Sha256::digest(bytes))
}
fn encode(bytes: &[u8]) -> String {
	base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn input_root(path: &Path) -> Result<crate::verify::assets::Root> {
	let parent = path
		.parent()
		.filter(|parent| !parent.as_os_str().is_empty())
		.unwrap_or_else(|| Path::new("."));
	crate::verify::assets::Root::open(parent)
}

fn pinned(path: &Path, pin: &str, limit: u64) -> Result<Vec<u8>> {
	ensure!(
		crate::verify::digest_is_valid(pin),
		"expected independent lowercase SHA-256"
	);
	let root = input_root(path)?;
	let bytes = root.release_bytes(
		path.file_name()
			.and_then(|v| v.to_str())
			.context("invalid input name")?,
		limit,
	)?;
	ensure!(hash(&bytes) == pin, "input differs from independent pin");
	Ok(bytes)
}

/// Check intent and prepare all hosts before rechecking inputs for activation.
/// Historical recovery preserves journal identity but uses the current worker.
pub(crate) fn run(root: &Path, config: &LeptoskitConfig, command: &Command) -> Result<()> {
	let (Command::Plan(args)
	| Command::Apply(args)
	| Command::Status(args)
	| Command::Rollback(args)) = command;
	validate(args, command)?;
	let infra_settings = super::lifecycle::settings(config)?;

	if args.policy == "operator" {
		ensure!(
			!root
				.join("infra")
				.join(&infra_settings.name)
				.join("backend-trust.json")
				.exists(),
			"backend-only trust cannot authorize graph fields; pass --policy strict with \
			 --approval and --approval-trust"
		);
	}

	let checked = crate::verify::graph::check(root, config, &args.bundle, &args.sha256)?;
	// Reject missing dependencies, host cycles, and invalid approvals before
	// any writes.
	let inventory = checked.release_inventory(&args.unit)?;
	let graph = leptoskit_config::deployment::compile(config)
		.map_err(anyhow::Error::msg)?
		.context("graph required")?;

	let activation = ordering::plan(&graph, &inventory)?;
	let strict_approval = if args.policy == "strict" {
		Some(approval::verify_strict(args, &inventory)?)
	} else {
		None
	};

	let trust_bytes = pinned(&args.trust, &args.trust_sha256, 1024 * 1024)?;
	let trust: Trust = serde_json::from_slice(&trust_bytes)?;
	let caddy = edge_runtime::bytes(args)?;
	let dir = super::lifecycle::directory(root, config)?;
	let _lock = super::lifecycle::lock(&dir)?;
	let historical = recovery::load(args)?;
	let inputs = recovery::inputs(&dir, config, historical.as_ref())?;
	let hosts = bound_hosts(
		config,
		args,
		&inventory,
		&trust,
		&inputs,
		&dir,
		&checked,
		&activation,
	)?;

	edge_runtime::check_usage(&hosts, caddy.as_deref())?;

	let evidence = match &strict_approval {
		Some(verified) => json!({
			"integrity": "checked",
			"authorization": "strict-quorum",
			"approval_sha256": verified.approval_sha256,
			"approval_trust_sha256": verified.approval_trust_sha256,
			"approved_commit": verified.commit,
			"approvers_verified": verified.approvers_verified,
			"source_reproduction": "attested_by_quorum",
			"runtime_attestation": "absent"
		}),
		None => json!({
			"integrity": "checked",
			"authorization": "operator-directed",
			"source_reproduction": "not_checked",
			"runtime_attestation": "absent"
		}),
	};

	let plan = json!({"format_version":1,"kind":"graph-release","version":args.version,
	"installer_sha256":hash(worker().as_bytes()),
	"transport_sha256":hash(include_bytes!("release/transport.sh")),
	"manifest":args.sha256,"trust":args.trust_sha256,"inputs":inputs,"hosts":hosts,
	"evidence":evidence});

	if matches!(command, Command::Plan(_)) {
		save_plan(&args.plan, &plan, strict_approval.is_some())?;

		return Ok(());
	}

	let plan = match &historical {
		Some(original) => recovery::select(plan, original)?,
		None => plan,
	};

	let hosts = plan["hosts"].as_object().context("release hosts missing")?;
	let saved = recovery::saved(&args.plan, historical.as_ref())?;
	ensure!(
		saved == plan,
		"saved release plan differs from current configuration, selection, provider, trust or \
		 runtime inputs; plan again"
	);
	let operation = hash(&serde_json::to_vec(&plan)?);

	if matches!(command, Command::Status(_)) {
		for host_name in &activation.host_order {
			let host = hosts
				.get(host_name)
				.context("ordered release host missing")?;
			transport(
				host,
				&json!({"action":"status","operation":operation,"version":args.version,
					"recovery":historical.is_some()}),
			)?;
		}

		return Ok(());
	}

	let staged = checked.stage_release(&dir, &args.unit)?;
	let request = json!({"operation":operation,"version":args.version,
		"rollback":matches!(command, Command::Rollback(_)), "recovery":historical.is_some()});
	prepare(
		&staged,
		hosts,
		&activation.host_order,
		&request,
		caddy.as_deref(),
	)?;
	staged.recheck()?;
	let (current_config, current_root) = LeptoskitConfig::load()?;
	ensure!(
		current_root.canonicalize()? == root.canonicalize()?
			&& serde_json::to_value(&current_config)? == serde_json::to_value(config)?,
		"configuration changed during preparation"
	);
	ensure!(
		pinned(&args.trust, &args.trust_sha256, 1024 * 1024)? == trust_bytes
			&& edge_runtime::bytes(args)? == caddy
			&& recovery::inputs(&dir, config, historical.as_ref())? == inputs,
		"release inputs changed during preparation; candidates remain inactive"
	);

	if let Some(verified) = &strict_approval {
		approval::recheck_strict(args, verified)?;
	}

	// Each host commits in topological dependency order, completing readiness
	// observation before any dependent host begins activation.
	for host_name in &activation.host_order {
		let host = hosts
			.get(host_name)
			.context("ordered release host missing")?;
		staged.recheck()?;
		transport(
			host,
			&json!({"action":"activate","operation":operation,"version":args.version,
				"rollback":matches!(command, Command::Rollback(_)), "recovery":historical.is_some()}),
		)?;
	}

	Ok(())
}

fn save_plan(path: &Path, plan: &Value, strict_approved: bool) -> Result<()> {
	let mut file = std::fs::OpenOptions::new()
		.create_new(true)
		.write(true)
		.open(path)?;
	serde_json::to_writer_pretty(&mut file, plan)?;
	file.sync_all()?;

	if strict_approved {
		println!(
			"Saved strict quorum-approved graph release plan; runtime acceptance remains \
			 unestablished until activation."
		);
	} else {
		println!(
			"Saved graph release plan; independent approval and runtime acceptance remain \
			 unestablished."
		);
	}

	Ok(())
}

fn prepare(
	staged: &crate::verify::graph::Staged<'_>,
	hosts: &serde_json::Map<String, Value>,
	host_order: &[String],
	context: &Value,
	caddy: Option<&[u8]>,
) -> Result<()> {
	ensure!(
		staged.readiness_only().is_empty(),
		"readiness observer required"
	);

	for host_name in host_order {
		let host = hosts
			.get(host_name)
			.context("ordered release host missing")?;
		let runtime = edge_runtime::payload(host, caddy)?;
		let runtime_size = runtime.map_or(0, <[u8]>::len);
		let payload = staged.consume(|source| payload::read(source, host, runtime_size))?;
		let mut request = context.clone();
		request["action"] = json!("prepare");
		request["files"] = json!(payload.files);
		request["backends"] = json!(payload.backends);

		if let Some(bytes) = runtime {
			request["caddy"] = json!(encode(bytes));
		}

		transport(host, &request)?;
	}

	Ok(())
}

fn validate(args: &Args, command: &Command) -> Result<()> {
	if args.policy == "strict" {
		ensure!(
			args.approval.is_some()
				&& args.approval_sha256.is_some()
				&& args.approval_trust.is_some()
				&& args.approval_trust_sha256.is_some(),
			"strict graph release policy requires --approval, --approval-sha256, \
			 --approval-trust, and --approval-trust-sha256; no mutation performed"
		);
	}

	ensure!(
		!args.version.is_empty()
			&& args.version.len() <= 80
			&& args
				.version
				.bytes()
				.all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
		"release identifier must contain 1..80 letters, digits, hyphens or underscores"
	);
	ensure!(
		args.recover_plan_sha256.is_none() || !matches!(command, Command::Plan(_)),
		"recovery uses an existing independently pinned plan, not plan generation"
	);
	Ok(())
}

#[allow(clippy::too_many_arguments)]
fn bound_hosts(
	config: &LeptoskitConfig,
	args: &Args,
	inventory: &Value,
	trust: &Trust,
	inputs: &Value,
	dir: &Path,
	checked: &crate::verify::graph::Checked,
	activation: &ordering::ActivationPlan,
) -> Result<serde_json::Map<String, Value>> {
	let graph = leptoskit_config::deployment::compile(config)
		.map_err(anyhow::Error::msg)?
		.context("graph required")?;
	let infra = super::lifecycle::settings(config)?;
	let install = format!("/var/lib/leptoskit/{}", infra.name);
	let mut hosts = serde_json::Map::new();

	for name in inventory.as_object().context("invalid inventory")?.keys() {
		let unit = super::unit(name)?;
		let host_name = &graph.placements()[&unit].host;

		if hosts.contains_key(host_name) {
			continue;
		}

		let host = trust
			.hosts
			.get(host_name)
			.context("selected host requires independent SSH trust")?;
		ensure!(
			host.port > 0 && host.identity.is_absolute(),
			"SSH port/identity must be explicit"
		);
		let parts: Vec<_> = host.host_key.split_whitespace().collect();
		ensure!(
			parts.len() == 2
				&& parts[0] == "ssh-ed25519"
				&& base64::engine::general_purpose::STANDARD
					.decode(parts[1])
					.is_ok(),
			"host trust requires one exact ed25519 public key"
		);
		ensure!(
			inputs["outputs"]["hosts"][host_name]["ipv4"] == host.ipv4.to_string(),
			"trusted endpoint differs from typed provider output"
		);
		let public = graph
			.routes()
			.entries()
			.iter()
			.any(|route| route.host == *host_name);
		let edge = edge_runtime::bind(
			dir,
			host_name,
			public,
			args,
			host,
			infra.edge.as_ref().map(|edge| edge.ingress),
		)?;
		let units: BTreeMap<_, _> = inventory
			.as_object()
			.context("inventory missing")?
			.iter()
			.filter(|(name, _)| {
				super::unit(name).is_ok_and(|u| graph.placements()[&u].host == *host_name)
			})
			.map(|(k, v)| (k.clone(), v.clone()))
			.collect();

		let bound = contracts::bind(config, checked, &units, host.architecture)?;
		ensure!(
			public || units.keys().eq(bound.executables.keys()),
			"private hosts require an executable for every selected unit"
		);
		let routes: BTreeMap<_, _> = graph
			.routes()
			.entries()
			.iter()
			.filter(|route| units.contains_key(&route.unit.to_string()))
			.map(|route| {
				(
					route.unit.to_string(),
					json!({"domain":route.domain,"mount":route.mount}),
				)
			})
			.collect();
		let mut host_entry = json!({"trust":host,"edge":edge.config,"edge_sha256":edge.sha256,
			"units":units, "routes":routes, "executables":bound.executables,
			"linux_formats":bound.formats, "root":install,
			"caddy_sha256":if public { args.caddy_sha256.as_deref() } else { None },
			"caddy_version":public.then_some(super::edge::CADDY_VERSION)});

		if activation.hosts_with_internal_deps.contains(host_name)
			&& let Some(order) = activation.host_unit_orders.get(host_name)
		{
			host_entry["unit_order"] = json!(order);
		}
		hosts.insert(host_name.clone(), host_entry);
	}

	Ok(hosts)
}

fn worker() -> String {
	format!(
		"{}\n{}\n{}",
		include_str!("release/process.sh"),
		include_str!("release/instances.sh"),
		include_str!("release/host.sh")
	)
}

fn transport(host: &Value, action: &Value) -> Result<()> {
	let mut script = tempfile::NamedTempFile::new()?;
	script.write_all(include_bytes!("release/transport.sh"))?;
	let request = json!({"host":host,"request":action,"worker":worker()});
	let mut child = Process::new("bash")
		.arg(script.path())
		.stdin(Stdio::piped())
		.stdout(Stdio::inherit())
		.stderr(Stdio::null())
		.spawn()
		.context("Bash is required for bounded SSH transport")?;
	serde_json::to_writer(
		child.stdin.take().context("transport stdin missing")?,
		&request,
	)?;
	ensure!(
		child.wait()?.success(),
		"graph SSH operation failed or timed out; inspect release status before retrying; no \
		 local successful history was recorded"
	);
	Ok(())
}

#[cfg(all(test, unix))]
mod tests {
	#[test]
	fn pinned_inputs_accept_a_filename_in_the_current_directory() {
		use std::io::Write as _;
		let mut file = tempfile::NamedTempFile::new_in(".").unwrap();
		file.write_all(b"pinned public input").unwrap();
		let relative = std::path::Path::new(file.path().file_name().unwrap());
		let pin = super::hash(b"pinned public input");
		assert_eq!(
			super::pinned(relative, &pin, 1024).unwrap(),
			b"pinned public input"
		);
		assert!(super::pinned(relative, &"0".repeat(64), 1024).is_err());
	}

	#[test]
	fn strict_policy_requires_pinned_approval_and_trust_flags() {
		let mut args = super::Args {
			bundle: std::path::PathBuf::from("bundle"),
			sha256: "a".repeat(64),
			trust: std::path::PathBuf::from("trust.json"),
			trust_sha256: "b".repeat(64),
			caddy: None,
			caddy_sha256: None,
			approval: None,
			approval_sha256: None,
			approval_trust: None,
			approval_trust_sha256: None,
			version: "v1".to_owned(),
			unit: vec!["frontends.docs".to_owned()],
			plan: std::path::PathBuf::from("plan.json"),
			recover_plan_sha256: None,
			policy: "strict".to_owned(),
		};
		let command = super::Command::Plan(super::Args {
			bundle: args.bundle.clone(),
			sha256: args.sha256.clone(),
			trust: args.trust.clone(),
			trust_sha256: args.trust_sha256.clone(),
			caddy: None,
			caddy_sha256: None,
			approval: None,
			approval_sha256: None,
			approval_trust: None,
			approval_trust_sha256: None,
			version: args.version.clone(),
			unit: args.unit.clone(),
			plan: args.plan.clone(),
			recover_plan_sha256: None,
			policy: "strict".to_owned(),
		});
		let err = super::validate(&args, &command).expect_err("strict must require approval pins");
		assert!(err.to_string().contains("--approval-trust"), "{err}");

		args.approval = Some(std::path::PathBuf::from("approvals.json"));
		args.approval_sha256 = Some("c".repeat(64));
		args.approval_trust = Some(std::path::PathBuf::from("approval-trust.json"));
		args.approval_trust_sha256 = Some("d".repeat(64));
		assert!(super::validate(&args, &command).is_ok());
	}

	const CONTRACT_SUITES: &[&str] = &[
		"test_cli_recovery.sh",
		"test_environment.sh",
		"test_host.sh",
		"test_instances.sh",
		"test_legacy.sh",
		"test_private.sh",
		"test_process.sh",
		"test_review_regressions.sh",
		"test_transport.sh",
	];

	fn run_contract_suite(script_name: &str) {
		let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
			.join("src/infra/graph/release")
			.join(script_name);
		let output = std::process::Command::new("bash")
			.arg(&script)
			.output()
			.expect("Bash is required for graph release contract tests");
		assert!(
			output.status.success(),
			"graph release Bash contract suite {} failed ({}):\nstdout:\n{}\nstderr:\n{}",
			script.display(),
			output.status,
			String::from_utf8_lossy(&output.stdout),
			String::from_utf8_lossy(&output.stderr)
		);
	}

	#[test]
	fn static_release_host_and_transport_contracts_manifest() {
		let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/infra/graph/release");
		let mut discovered: Vec<String> = std::fs::read_dir(&dir)
			.expect("graph release test directory should be readable")
			.filter_map(|entry| {
				let path = entry.ok()?.path();
				let name = path.file_name()?.to_str()?.to_owned();
				let is_shell = path
					.extension()
					.is_some_and(|ext| ext.eq_ignore_ascii_case("sh"));
				(name.starts_with("test_") && is_shell).then_some(name)
			})
			.collect();
		discovered.sort();
		let expected: Vec<String> = CONTRACT_SUITES.iter().map(|s| (*s).to_owned()).collect();
		assert_eq!(
			discovered, expected,
			"CONTRACT_SUITES must match every test_*.sh script in src/infra/graph/release"
		);
	}

	#[test]
	fn static_release_host_and_transport_contracts_cli_recovery() {
		run_contract_suite("test_cli_recovery.sh");
	}

	#[test]
	fn static_release_host_and_transport_contracts_environment() {
		run_contract_suite("test_environment.sh");
	}

	#[test]
	fn static_release_host_and_transport_contracts_host() {
		run_contract_suite("test_host.sh");
	}

	#[test]
	fn static_release_host_and_transport_contracts_instances() {
		run_contract_suite("test_instances.sh");
	}

	#[test]
	fn static_release_host_and_transport_contracts_legacy() {
		run_contract_suite("test_legacy.sh");
	}

	#[test]
	fn static_release_host_and_transport_contracts_private() {
		run_contract_suite("test_private.sh");
	}

	#[test]
	fn static_release_host_and_transport_contracts_process() {
		run_contract_suite("test_process.sh");
	}

	#[test]
	fn static_release_host_and_transport_contracts_review_regressions() {
		run_contract_suite("test_review_regressions.sh");
	}

	#[test]
	fn static_release_host_and_transport_contracts_transport() {
		run_contract_suite("test_transport.sh");
	}
}
