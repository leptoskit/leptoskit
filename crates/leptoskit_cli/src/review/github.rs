//! Asking GitHub, as the person `gh` is signed in as.

use std::io::Write as _;
use std::process::Command;
use std::process::Stdio;

use anyhow::Context as _;
use anyhow::Result;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Calls GitHub's REST API, with `body` as JSON.
pub(super) fn ask<T: DeserializeOwned>(
	method: &str,
	path: &str,
	body: Option<&Value>,
) -> Result<T> {
	let mut command = Command::new("gh");
	command
		.args(["api", "--method", method, path])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped());

	if body.is_some() {
		command.args(["--input", "-"]).stdin(Stdio::piped());
	}

	let mut child = command
		.spawn()
		.context("the GitHub command line tool, gh, isn't installed: https://cli.github.com")?;

	if let (Some(body), Some(mut input)) = (body, child.stdin.take()) {
		input.write_all(&serde_json::to_vec(body)?)?;
	}

	let output = child.wait_with_output()?;
	anyhow::ensure!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr).trim()
	);
	Ok(serde_json::from_slice(&output.stdout)?)
}
