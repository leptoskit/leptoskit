//! Reusing a current release requires fresh operator and runtime evidence.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_config::LeptoskitConfig;

use super::Release;
use super::ReleaseArgs;

#[derive(Clone, Copy)]
pub(super) struct Current<'a> {
	pub root: &'a Path,
	pub config: &'a LeptoskitConfig,
	pub dir: &'a Path,
	pub hosts: &'a [String],
	pub history: &'a [Release],
	pub local_hash: &'a str,
	pub private: &'a str,
}

pub(super) fn current(args: &ReleaseArgs, current: Current<'_>) -> Result<bool> {
	let Current {
		root,
		config,
		dir,
		hosts,
		history,
		local_hash,
		private,
	} = current;
	let version = args
		.version
		.as_deref()
		.context("reuse requires --version")?;
	ensure!(
		args.rollback.is_none() && !args.recover && !args.rollback_schema,
		"reuse cannot select rollback or recovery"
	);
	let path = args
		.verified_descriptor
		.as_ref()
		.context("reuse requires a verified descriptor")?;
	let pin = args
		.descriptor_sha256
		.as_deref()
		.context("reuse requires an independent descriptor pin")?;
	let descriptor = super::super::verified::read(path, pin)?;
	descriptor.application(root, config)?;
	let Some(release) = selected(history, version, local_hash)? else {
		return Ok(false);
	};
	let recorded = release
		.evidence
		.as_ref()
		.context("current release has no verified evidence")?;
	let configuration = super::super::digest(&serde_json::to_vec(config)?);
	ensure!(
		release.configuration_sha256.as_deref() == Some(configuration.as_str()),
		"current release configuration changed or predates configuration recording; deploy a new \
		 version"
	);
	ensure!(
		serde_json::to_value(&descriptor)? == serde_json::to_value(recorded)?,
		"requested descriptor differs from the current release"
	);
	let c = config
		.managed_infra()
		.context("missing managed infrastructure")?;
	let phase: serde_json::Value =
		serde_json::from_slice(&super::remote::read(&hosts[0], &c.name, "operation.json")?)?;
	ensure!(
		phase["phase"] == "complete" && phase["version"] == version,
		"current release has unfinished operation state; inspect status and recover explicitly"
	);
	let authorization =
		super::authorize_release(dir, c, args, Some(&descriptor), Some(release), history)?;
	let project = crate::deploy::Project::read(root, config)?;
	ensure!(
		project.has_probes,
		"release reuse requires declared readiness probes"
	);
	ensure!(
		super::super::service_schemas(&project.services)? == release.services,
		"current release's service schemas differ from the local migrations; deploy a new version"
	);
	let window = descriptor.migration_window()?;
	let environment = environment(config, &project, hosts, private, version, window.as_ref())?;
	let image = super::verify_release(
		hosts,
		c,
		version,
		local_hash,
		&release.services,
		Some(release),
	)?;

	for host in hosts {
		descriptor.check_remote(host, &image, local_hash)?;
		ready(host, &c.name, version, project.port, &environment)?;
	}

	if let Some(window) = &window {
		window.verify_running(hosts, &c.name, version)?;
	}

	// Approval expiry and policy changes during observations are not ignored.
	super::super::approvals::authorize(dir, &c.domain, Some(&descriptor), authorization.as_ref())?;
	Ok(true)
}

fn selected<'a>(
	history: &'a [Release],
	version: &str,
	local_hash: &str,
) -> Result<Option<&'a Release>> {
	if !history.iter().any(|release| release.version == version) {
		return Ok(None);
	}

	let current = history.last().context("missing current release")?;
	ensure!(
		current.version == version,
		"reuse only accepts the latest recorded release; select rollback explicitly"
	);
	ensure!(
		current.migrations == local_hash,
		"current release schema differs from the local migrations"
	);
	ensure!(
		current.completed_at.is_some() && current.image_digest.is_some(),
		"current release lacks completed image evidence"
	);
	Ok(Some(current))
}

fn environment(
	config: &LeptoskitConfig,
	project: &crate::deploy::Project,
	hosts: &[String],
	private: &str,
	version: &str,
	window: Option<&super::super::schema_window::Window>,
) -> Result<BTreeMap<String, String>> {
	let c = config.managed_infra().context("missing infrastructure")?;
	let (raw, _) = super::runtime::kamal(c, project, hosts, private)?;
	let raw = super::super::schema_window::configure(&raw, &c.name, window)?;
	let runtime: serde_json::Value = serde_json::from_str(&raw)?;
	let mut environment: BTreeMap<String, String> =
		serde_json::from_value(runtime["env"]["clear"].clone())?;
	let mut resolved = super::secrets(config, private)?;
	resolved.insert("LEPTOSKIT_RELEASE".into(), version.into());

	for name in runtime["env"]["secret"]
		.as_array()
		.context("invalid generated runtime environment")?
	{
		let name = name.as_str().context("invalid generated secret name")?;
		let value = resolved
			.get(name)
			.cloned()
			.or_else(|| std::env::var(name).ok())
			.filter(|value| !value.is_empty())
			.with_context(|| format!("set required application secret {name}"))?;
		environment.insert(name.to_owned(), value);
	}
	Ok(environment)
}

fn ready(
	host: &str,
	service: &str,
	version: &str,
	port: u16,
	environment: &BTreeMap<String, String>,
) -> Result<()> {
	let script = format!(
		"bash -c {}",
		super::remote::quote(include_str!("readiness.sh"))
	);
	let input = serde_json::to_vec(
		&serde_json::json!({"container":format!("{service}-web-{version}"),"service":service,"port":port,"environment":environment}),
	)?;
	let output = super::remote::execute(host, &script, Some(&input))?;
	let result: serde_json::Value = serde_json::from_slice(&output)?;
	ensure!(
		result == serde_json::json!({"ready":true}),
		"current container failed readiness verification"
	);
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn release(version: &str) -> Release {
		Release {
			configuration_sha256: None,
			authorization: None,
			evidence: None,
			version: version.into(),
			migrations: "schema".into(),
			schema: Vec::new(),
			image_digest: Some("image".into()),
			completed_at: Some("completed".into()),
			services: BTreeMap::new(),
		}
	}

	#[test]
	fn reuse_selects_only_completed_latest_matching_schema() {
		let mut history = vec![release("old"), release("current")];
		assert!(selected(&history, "new", "schema").unwrap().is_none());
		assert!(selected(&history, "old", "schema").is_err());
		assert!(selected(&history, "current", "different").is_err());
		assert!(selected(&history, "current", "schema").unwrap().is_some());
		history[1].completed_at = None;
		assert!(selected(&history, "current", "schema").is_err());
		history[1].completed_at = Some("completed".into());

		history[1].image_digest = None;
		assert!(selected(&history, "current", "schema").is_err());
	}

	#[test]
	#[cfg(unix)]
	fn actual_readiness_probe_checks_runtime_and_environment() {
		use std::io::Read as _;
		use std::io::Write as _;
		use std::net::TcpListener;
		use std::os::unix::fs::PermissionsExt as _;
		use std::process::Command;
		use std::process::Stdio;
		use std::sync::Arc;
		use std::sync::atomic::AtomicBool;
		use std::sync::atomic::AtomicU16;
		use std::sync::atomic::Ordering;

		let listener = TcpListener::bind("127.0.0.1:0").unwrap();
		listener.set_nonblocking(true).unwrap();
		let port = listener.local_addr().unwrap().port();
		let status_code = Arc::new(AtomicU16::new(200));
		let stop = Arc::new(AtomicBool::new(false));
		let server_status = Arc::clone(&status_code);
		let server_stop = Arc::clone(&stop);
		let server = std::thread::spawn(move || {
			while !server_stop.load(Ordering::Relaxed) {
				match listener.accept() {
					Ok((mut stream, _)) => {
						let mut buf = [0u8; 4096];
						let n = stream.read(&mut buf).unwrap_or(0);
						let req = String::from_utf8_lossy(&buf[..n]);
						let path = req
							.lines()
							.next()
							.and_then(|l| l.split_whitespace().nth(1))
							.unwrap_or("");
						let code = if path == "/readyz" {
							server_status.load(Ordering::Relaxed)
						} else {
							404
						};

						let response = format!(
							"HTTP/1.1 {code} Test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
						);
						let _ = stream.write_all(response.as_bytes());
					}
					Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
						std::thread::sleep(std::time::Duration::from_millis(10));
					}

					Err(_) => break,
				}
			}
		});

		let temp = tempfile::tempdir().unwrap();
		let bin = temp.path().join("bin");
		std::fs::create_dir(&bin).unwrap();
		let docker = bin.join("docker");
		std::fs::write(
			&docker,
			"#!/usr/bin/env bash\nset -euo pipefail\nif [[ \"$1\" == \"ps\" ]]; then\n\tprintf '%s\\n' \"$PROBE_ACTIVE\"\nelse\n\tprintf '%s\\n' \"$PROBE_INSPECT\"\nfi\n",
		)
		.unwrap();
		std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o700)).unwrap();

		let base_record = serde_json::json!({
			"Name": "/notes-web-v1",
			"State": {"Running": true, "Restarting": false},
			"Config": {"Env": ["TOKEN=fixture-current-secret", "PATH=/usr/bin"]},
			"NetworkSettings": {"Networks": {"kamal": {"IPAddress": "127.0.0.1"}}},
		});
		let request = serde_json::json!({
			"container": "notes-web-v1",
			"service": "notes",
			"port": port,
			"environment": {"TOKEN": "fixture-current-secret"},
		});

		let path_env = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
			&std::env::var_os("PATH").unwrap_or_default(),
		)))
		.unwrap();

		let invoke = |record: &serde_json::Value, active: &str| {
			let mut child = Command::new("bash")
				.arg("-c")
				.arg(include_str!("readiness.sh"))
				.env("PATH", &path_env)
				.env("PROBE_ACTIVE", active)
				.env("PROBE_INSPECT", serde_json::to_string(&[record]).unwrap())
				.stdin(Stdio::piped())
				.stdout(Stdio::piped())
				.stderr(Stdio::piped())
				.spawn()
				.unwrap();
			child
				.stdin
				.take()
				.unwrap()
				.write_all(&serde_json::to_vec(&request).unwrap())
				.unwrap();
			let output = child.wait_with_output().unwrap();
			let combined = format!(
				"{}{}",
				String::from_utf8_lossy(&output.stdout),
				String::from_utf8_lossy(&output.stderr)
			);
			assert!(
				!combined.contains("fixture-current-secret"),
				"leaked current secret: {combined}"
			);
			assert!(
				!combined.contains("fixture-rotated-secret"),
				"leaked rotated secret: {combined}"
			);
			output
		};

		// Current running ready container passes.
		let ok = invoke(&base_record, "notes-web-v1");
		assert!(
			ok.status.success(),
			"expected readiness success: {}",
			String::from_utf8_lossy(&ok.stderr)
		);
		assert_eq!(
			serde_json::from_slice::<serde_json::Value>(&ok.stdout).unwrap(),
			serde_json::json!({"ready": true})
		);

		// Stopped, restarting, or replaced container fails.
		for (field, value) in [("Running", false), ("Restarting", true)] {
			let mut rec = base_record.clone();
			rec["State"][field] = serde_json::json!(value);
			assert!(!invoke(&rec, "notes-web-v1").status.success());
		}

		let mut replaced = base_record.clone();
		replaced["Name"] = serde_json::json!("/notes-web-other");
		assert!(!invoke(&replaced, "notes-web-v1").status.success());

		// Missing, wrong, or multiple active containers fail.
		for active in ["", "notes-web-v0", "notes-web-v1\nnotes-web-v0"] {
			assert!(!invoke(&base_record, active).status.success());
		}

		// Changed or missing environment fails without leaking secrets.
		for env_values in [
			serde_json::json!([]),
			serde_json::json!(["TOKEN=fixture-rotated-secret"]),
		] {
			let mut rec = base_record.clone();
			rec["Config"]["Env"] = env_values;
			assert!(!invoke(&rec, "notes-web-v1").status.success());
		}

		// Unready HTTP responses fail.
		for code in [301u16, 401, 503] {
			status_code.store(code, Ordering::Relaxed);
			assert!(!invoke(&base_record, "notes-web-v1").status.success());
		}

		status_code.store(200, Ordering::Relaxed);

		// Invalid network addresses are rejected before HTTP contact.
		for bad_ip in ["invalid", "999.0.0.1", "127.0.0.1:80"] {
			let mut rec = base_record.clone();
			rec["NetworkSettings"]["Networks"]["kamal"]["IPAddress"] = serde_json::json!(bad_ip);
			assert!(!invoke(&rec, "notes-web-v1").status.success());
		}

		stop.store(true, Ordering::Relaxed);
		let _ = server.join();
	}
}
