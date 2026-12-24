//! Server export lifecycle for `McpManifest` (`LEPTOSKIT_MCP_SPEC_OUT`).
//!
//! Mirrors `crates/leptoskit_cli/src/rpc/export.rs`: builds the app's server
//! binary with `leptoskit build`'s settings, launches it with
//! `LEPTOSKIT_MCP_SPEC_OUT` pointing to an invocation-owned temp file, and
//! reads the resulting pure-data [`McpManifest`] JSON.

use std::io::Read as _;
use std::process::Child;
use std::process::Command;
use std::process::ExitStatus;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context;
use anyhow::Result;
use camino::Utf8PathBuf;
use leptoskit_config::LeptoskitConfig;
use leptoskit_mcp::McpManifest;
use leptoskit_mcp::SPEC_OUT_ENV;

use crate::wasm;

const EXPORT_TIMEOUT: Duration = Duration::from_mins(5);
const EXPORT_TIMEOUT_ENV: &str = "LEPTOSKIT_MCP_EXPORT_TIMEOUT_SECS";
const POLL_INTERVAL: Duration = Duration::from_millis(50);

fn export_timeout() -> Duration {
	std::env::var(EXPORT_TIMEOUT_ENV)
		.ok()
		.and_then(|seconds| seconds.parse::<u64>().ok())
		.map_or(EXPORT_TIMEOUT, Duration::from_secs)
}

/// Acquires [`McpManifest`] from `--from <file-or-url>` or by compiling and
/// running the server binary with `LEPTOSKIT_MCP_SPEC_OUT`.
pub(super) fn acquire_manifest(
	config: &LeptoskitConfig,
	root: &Utf8PathBuf,
	from: Option<&str>,
) -> Result<McpManifest> {
	match from {
		Some(source) if source.starts_with("http://") || source.starts_with("https://") => {
			let body = ureq::get(source)
				.call()
				.with_context(|| format!("fetching MCP spec from {source}"))?
				.body_mut()
				.read_to_string()
				.with_context(|| format!("reading MCP spec body from {source}"))?;
			McpManifest::from_json(&body)
				.with_context(|| format!("parsing MCP spec JSON from {source}"))
		}

		Some(file) => {
			let path = root.join(file);
			let text = std::fs::read_to_string(&path)
				.with_context(|| format!("could not read MCP spec from {path}"))?;
			McpManifest::from_json(&text)
				.with_context(|| format!("parsing MCP spec JSON from {path}"))
		}
		None => export_from_server(config, root),
	}
}

/// Compiles and runs the server binary to export its compiled [`McpManifest`].
pub(super) fn export_from_server(
	config: &LeptoskitConfig,
	root: &Utf8PathBuf,
) -> Result<McpManifest> {
	let binary = server_binary(config, root)?;
	let options = crate::build::server_options(config, false)?;
	let output = tempfile::Builder::new()
		.prefix("leptoskit-mcp-export-")
		.tempdir()
		.context("could not create a temporary MCP spec export directory")?;
	let out = output.path().join("mcp-spec.json");

	let mut child = Command::new(&binary)
		.current_dir(root)
		.envs(&options.env)
		.env(SPEC_OUT_ENV, &out)
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::piped())
		.spawn()
		.with_context(|| format!("could not run {}", binary.as_str()))?;
	let status = wait_for_export(&mut child, &binary)?;
	let stderr = read_stderr(&mut child)?;

	anyhow::ensure!(
		status.success(),
		"{} exited with {status} while exporting the MCP spec:\n{}",
		binary.as_str(),
		stderr.trim()
	);
	let text = std::fs::read_to_string(&out).with_context(|| {
		format!(
			"the server exited but wrote no MCP spec to {}. Call \
			 `mcp.export_manifest_if_requested()` (or `leptoskit_mcp::spec::export_if_requested`) \
			 before binding the server port.",
			out.display()
		)
	})?;
	McpManifest::from_json(&text).context("reading the exported MCP spec")
}

fn server_binary(config: &LeptoskitConfig, root: &Utf8PathBuf) -> Result<Utf8PathBuf> {
	let metadata = wasm::cargo_metadata(root.as_std_path())?;
	let package = metadata.package(&config.app.name).with_context(|| {
		format!(
			"app.name `{}` in leptoskit.toml must name the server package, but the cargo \
			 workspace has no such member",
			config.app.name
		)
	})?;
	package.bin_target().with_context(|| {
		format!(
			"`{}` has no binary target to export the MCP spec from; pass --from <spec.json> \
			 instead",
			config.app.name
		)
	})?;
	let options = crate::build::server_options(config, false)?;
	let binary = crate::build::compile_server(root, &config.app.name, &options)?
		.with_context(|| format!("`{}` built no server binary", config.app.name))?;
	Utf8PathBuf::from_path_buf(binary)
		.map_err(|_| anyhow::anyhow!("the server binary path is not UTF-8"))
}

fn stop_child(child: &mut Child) -> Result<()> {
	let stopped = child.kill().context("stopping the server binary");
	let joined = child.wait().context("joining the stopped server binary");
	stopped?;
	joined?;
	Ok(())
}

fn wait_for_export(child: &mut Child, binary: &Utf8PathBuf) -> Result<ExitStatus> {
	let timeout = export_timeout();
	let started = Instant::now();

	loop {
		match child.try_wait() {
			Ok(Some(status)) => return Ok(status),
			Ok(None) => {}
			Err(error) => {
				stop_child(child)?;
				return Err(error).context("waiting for the server binary");
			}
		}

		if started.elapsed() > timeout {
			stop_child(child)?;
			anyhow::bail!(
				"{} did not exit after {}s. Export the MCP manifest before binding the server \
				 port (set {EXPORT_TIMEOUT_ENV} to wait longer).",
				binary.as_str(),
				timeout.as_secs()
			);
		}

		std::thread::sleep(POLL_INTERVAL);
	}
}

fn read_stderr(child: &mut Child) -> Result<String> {
	let mut text = String::new();

	if let Some(mut stderr) = child.stderr.take() {
		stderr
			.read_to_string(&mut text)
			.context("reading server diagnostics")?;
	}

	Ok(text)
}
