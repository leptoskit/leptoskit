//! Remote machine definitions, URL validation, and SSH / ADB-server transports.
//!
//! A remote is a named machine (`ssh://[user@]host[:port]` or `adb://host[:port]`)
//! registered in the user's configuration. Control documents, CLI flags, and MCP
//! arguments refer to remotes only by configured name so untrusted inputs cannot
//! open connections to arbitrary hosts.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::ChildStdin;
use std::process::Command;
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use base64::Engine as _;
use serde::Deserialize;
use serde::Serialize;

use super::DEFAULT_APPIUM_ENDPOINT;
use super::Error;
use super::tools;

/// Environment variable that overrides the `ssh` executable (`ssh` on `PATH` by
/// default). Tests use this to substitute a local stub.
pub const SSH_PROGRAM_VARIABLE: &str = "LEPTOSKIT_SSH";

/// Default TCP port for an `adb` server.
pub const DEFAULT_ADB_PORT: u16 = 5037;

/// Default SSH connect timeout in seconds.
pub const DEFAULT_SSH_CONNECT_TIMEOUT_SECS: u64 = 10;

/// Shorter SSH connect timeout used when scanning candidate machines.
pub const SCAN_SSH_CONNECT_TIMEOUT_SECS: u64 = 5;

/// How long an OpenSSH `ControlMaster` socket stays open after the last command.
pub const DEFAULT_SSH_CONTROL_PERSIST_SECS: u64 = 60;

/// Default overall deadline for discovering devices on one remote.
pub const REMOTE_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(15);

/// Fixed POSIX `sh` bootstrap executed on the remote.
///
/// Contains neither single quotes nor backslashes so that wrapping it in one
/// single-quoted argument inside `sh -c '...' _ <base64>` parses identically in
/// `sh`, `bash`, `zsh`, `fish`, and Nushell.
///
/// The exit code comes back in words too, after what the script itself printed
/// on standard error: Tailscale's SSH server on a Mac always reports success.
const SSH_BOOTSTRAP: &str = r#"(eval "$(printf %s "$1" | base64 -d 2>/dev/null || printf %s "$1" | base64 -D)"); code=$?; echo "leptoskit-exit:$code" >&2; exit $code"#;

/// Takes the exit code of a remote script out of what was printed on standard
/// error.
pub(super) fn take_exit_code(stderr: &mut String) -> Option<i32> {
	let (at, _) = stderr.rmatch_indices("leptoskit-exit:").next()?;
	let code = stderr[at..].split_once(':')?.1.trim().parse().ok()?;
	stderr.truncate(at);
	Some(code)
}

/// Transport used to talk to a remote machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
	/// Agentless remote execution through the system `ssh` client.
	Ssh {
		/// Optional SSH user (`user@host`).
		user: Option<String>,
		/// Hostname or IP address.
		host: String,
		/// Optional SSH port.
		port: Option<u16>,
	},
	/// Remote `adb` server reached via local `adb -H host -P port`.
	AdbServer {
		/// Hostname or IP address of the `adb` server.
		host: String,
		/// TCP port (defaults to [`DEFAULT_ADB_PORT`]).
		port: u16,
	},
}

impl Transport {
	/// Parses and strictly validates an `ssh://` or `adb://` remote URL.
	pub fn parse(url: &str) -> Result<Self, Error> {
		let trimmed = url.trim();

		if trimmed != url {
			return Err(Error::Configuration(format!(
				"remote URL {url:?} must not have leading or trailing whitespace"
			)));
		}

		if let Some(authority) = url.strip_prefix("ssh://") {
			parse_ssh_authority(authority)
		} else if let Some(authority) = url.strip_prefix("adb://") {
			parse_adb_authority(authority)
		} else {
			Err(Error::Configuration(format!(
				"remote URL {url:?} must start with `ssh://` or `adb://`"
			)))
		}
	}

	/// Canonical URL string for this transport.
	pub fn url(&self) -> String {
		match self {
			Self::Ssh { user, host, port } => {
				let mut out = String::from("ssh://");
				if let Some(user) = user {
					out.push_str(user);
					out.push('@');
				}

				out.push_str(host);
				if let Some(port) = port {
					out.push(':');
					out.push_str(&port.to_string());
				}

				out
			}
			Self::AdbServer { host, port } => {
				if *port == DEFAULT_ADB_PORT {
					format!("adb://{host}")
				} else {
					format!("adb://{host}:{port}")
				}
			}
		}
	}
}

/// One configured remote machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
	/// Short remote name (`[a-z0-9][a-z0-9_-]*`).
	pub name: String,
	/// Validated transport.
	pub transport: Transport,
	/// Where Appium listens on that machine (defaults to [`DEFAULT_APPIUM_ENDPOINT`]).
	pub appium: String,
	/// Extra directories prepended to `PATH` on that machine.
	pub path: Vec<String>,
}

impl Remote {
	/// Validates every field and builds a [`Remote`].
	pub fn new(
		name: impl Into<String>,
		url: &str,
		appium: Option<&str>,
		path: Vec<String>,
	) -> Result<Self, Error> {
		let name = name.into();
		validate_name(&name)?;
		let transport = Transport::parse(url)?;
		let appium = appium.map_or_else(|| DEFAULT_APPIUM_ENDPOINT.to_owned(), str::to_owned);
		parse_appium_endpoint(&appium)?;

		for entry in &path {
			validate_path_entry(entry)?;
		}

		Ok(Self {
			name,
			transport,
			appium,
			path,
		})
	}

	/// Canonical URL string for this remote.
	pub fn url(&self) -> String {
		self.transport.url()
	}

	/// Whether this remote uses SSH.
	pub fn is_ssh(&self) -> bool {
		matches!(self.transport, Transport::Ssh { .. })
	}

	/// Whether this remote talks to a remote `adb` server over TCP.
	pub fn is_adb_server(&self) -> bool {
		matches!(self.transport, Transport::AdbServer { .. })
	}
}

/// Parsed Appium HTTP endpoint for SSH local port forwarding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppiumTarget {
	/// `"http"` or `"https"`.
	pub scheme: String,
	/// Host on the remote machine (usually `"127.0.0.1"` or `"localhost"`).
	pub host: String,
	/// TCP port on the remote machine.
	pub port: u16,
	/// Path suffix (empty or starting with `/`).
	pub path: String,
}

/// Result of probing an SSH remote for its OS, hostname, and device tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteProbe {
	/// Normalized OS name (`"macos"`, `"linux"`, ...), if recognized.
	pub os: Option<String>,
	/// Raw `uname -s` value when non-empty.
	pub raw_os: Option<String>,
	/// Short hostname reported by the remote.
	pub hostname: Option<String>,
	/// Resolved paths for `adb`, `xcrun`, and `emulator` (`None` when absent).
	pub tools: BTreeMap<String, Option<String>>,
}

impl RemoteProbe {
	/// Whether at least one device tool (`adb`, `xcrun`, or `emulator`) was found.
	pub fn has_device_tool(&self) -> bool {
		self.tools.values().any(Option::is_some)
	}
}

/// Health and capability summary returned by `leptoskit device remote check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCheck {
	/// Configured remote name.
	pub name: String,
	/// Configured remote URL.
	pub url: String,
	/// Whether the remote answered.
	pub reachable: bool,
	/// Operating system reported by the remote, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub os: Option<String>,
	/// Device tools (`adb`, `xcrun`, `emulator`) and their resolved paths.
	pub tools: BTreeMap<String, Option<String>>,
	/// Number of devices visible on this remote.
	pub device_count: usize,
	/// Failure detail when `reachable` is false.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
}

/// Validates a remote name: must match `[a-z0-9][a-z0-9_-]*`.
pub fn validate_name(name: &str) -> Result<(), Error> {
	let mut chars = name.chars();
	let Some(first) = chars.next() else {
		return Err(Error::Configuration(
			"remote name must not be empty".to_owned(),
		));
	};
	let valid_first = first.is_ascii_lowercase() || first.is_ascii_digit();
	let valid_rest =
		chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | '-'));

	if !valid_first || !valid_rest {
		return Err(Error::Configuration(format!(
			"invalid remote name {name:?}: use lowercase letters, digits, `-`, or `_`, starting \
			 with a letter or digit (remotes must be configured by name, not URL)"
		)));
	}

	Ok(())
}

/// Validates an SSH or ADB host: must match `[A-Za-z0-9][A-Za-z0-9._-]*`.
pub fn validate_host(host: &str) -> Result<(), Error> {
	validate_authority_label(host, "host")
}

/// Validates an SSH username: must match `[A-Za-z0-9][A-Za-z0-9._-]*`.
pub fn validate_user(user: &str) -> Result<(), Error> {
	validate_authority_label(user, "user")
}

fn validate_authority_label(value: &str, kind: &str) -> Result<(), Error> {
	let mut chars = value.chars();
	let Some(first) = chars.next() else {
		return Err(Error::Configuration(format!(
			"remote {kind} must not be empty"
		)));
	};
	let valid_first = first.is_ascii_alphanumeric();
	let valid_rest = chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'));

	if !valid_first || !valid_rest {
		return Err(Error::Configuration(format!(
			"invalid remote {kind} {value:?}: must match [A-Za-z0-9][A-Za-z0-9._-]*"
		)));
	}

	Ok(())
}

/// Rejects strings containing NUL bytes, which POSIX `$(…)` command
/// substitution silently drops and local `Command` refuses.
pub(crate) fn validate_no_nul(value: &str, what: &str) -> Result<(), Error> {
	if value.contains('\0') {
		return Err(Error::Configuration(format!(
			"{what} {value:?} must not contain NUL bytes"
		)));
	}

	Ok(())
}

fn validate_path_entry(entry: &str) -> Result<(), Error> {
	validate_no_nul(entry, "remote path entry")?;

	if entry.is_empty() || entry.contains('\n') || entry.contains('\r') {
		return Err(Error::Configuration(format!(
			"invalid remote path entry {entry:?}: must be non-empty without control characters"
		)));
	}

	Ok(())
}

fn parse_port(raw: &str) -> Result<u16, Error> {
	if raw.is_empty() || !raw.chars().all(|ch| ch.is_ascii_digit()) {
		return Err(Error::Configuration(format!(
			"invalid remote port {raw:?}: must be a number between 1 and 65535"
		)));
	}

	let port = raw.parse::<u16>().map_err(|_| {
		Error::Configuration(format!(
			"invalid remote port {raw:?}: must be a number between 1 and 65535"
		))
	})?;

	if port == 0 {
		return Err(Error::Configuration(
			"invalid remote port 0: must be between 1 and 65535".to_owned(),
		));
	}

	Ok(port)
}

fn parse_ssh_authority(authority: &str) -> Result<Transport, Error> {
	if authority.is_empty() {
		return Err(Error::Configuration(
			"ssh:// remote URL is missing a host".to_owned(),
		));
	}

	let (user, host_port) = match authority.split_once('@') {
		Some((user, rest)) => {
			if rest.contains('@') {
				return Err(Error::Configuration(format!(
					"invalid ssh:// URL authority {authority:?}: multiple `@` separators"
				)));
			}

			validate_user(user)?;
			(Some(user.to_owned()), rest)
		}
		None => (None, authority),
	};

	let (host, port) = split_host_port(host_port)?;
	validate_host(host)?;
	Ok(Transport::Ssh {
		user,
		host: host.to_owned(),
		port,
	})
}

fn parse_adb_authority(authority: &str) -> Result<Transport, Error> {
	if authority.is_empty() {
		return Err(Error::Configuration(
			"adb:// remote URL is missing a host".to_owned(),
		));
	}

	if authority.contains('@') {
		return Err(Error::Configuration(format!(
			"adb:// remote URL {authority:?} does not accept a username"
		)));
	}

	let (host, port) = split_host_port(authority)?;
	validate_host(host)?;
	Ok(Transport::AdbServer {
		host: host.to_owned(),
		port: port.unwrap_or(DEFAULT_ADB_PORT),
	})
}

fn split_host_port(host_port: &str) -> Result<(&str, Option<u16>), Error> {
	match host_port.split_once(':') {
		Some((host, port_raw)) => {
			if port_raw.contains(':') {
				return Err(Error::Configuration(format!(
					"invalid host:port {host_port:?}: multiple `:` separators"
				)));
			}

			Ok((host, Some(parse_port(port_raw)?)))
		}
		None => Ok((host_port, None)),
	}
}

/// Parses an Appium HTTP endpoint URL (`http://host[:port][/path]`).
///
/// Only `http://` is accepted for `remotes.<name>.appium` because SSH port
/// forwarding connects to `127.0.0.1`, which would fail TLS hostname
/// verification against an `https://` certificate; directly reachable TLS
/// endpoints must use `target.endpoint` instead.
pub fn parse_appium_endpoint(url: &str) -> Result<AppiumTarget, Error> {
	let Some(rest) = url.strip_prefix("http://") else {
		if url.starts_with("https://") {
			return Err(Error::Configuration(format!(
				"remote appium URL {url:?} cannot use https:// through an SSH port forward \
				 (the certificate will not match 127.0.0.1); use an http:// address for the \
				 forwarded remote server, or set target.endpoint for a directly reachable TLS \
				 endpoint"
			)));
		}
		return Err(Error::Configuration(format!(
			"remote appium URL {url:?} must start with `http://` (set target.endpoint for a \
			 directly reachable TLS endpoint)"
		)));
	};

	let (host_port, path) = match rest.find('/') {
		Some(index) => (&rest[..index], &rest[index..]),
		None => (rest, ""),
	};

	let (host, port) = split_host_port(host_port)?;
	validate_host(host)?;
	Ok(AppiumTarget {
		scheme: "http".to_owned(),
		host: host.to_owned(),
		port: port.unwrap_or(80),
		path: path.to_owned(),
	})
}

/// Resolves the `ssh` executable from [`SSH_PROGRAM_VARIABLE`] or `"ssh"`.
pub fn ssh_program() -> OsString {
	std::env::var_os(SSH_PROGRAM_VARIABLE)
		.filter(|value| !value.is_empty())
		.unwrap_or_else(|| OsString::from("ssh"))
}

/// Returns a short `ControlPath` template (ending with `/%C`) under the user's
/// runtime or cache directory when the directory is safe to trust, or [`None`]
/// to fall back to `ControlMaster=no`.
///
/// On Unix the directory must be a real directory (not a symlink), owned by
/// the current effective user, with no group or other permission bits set.
pub fn ssh_control_path() -> Option<PathBuf> {
	let base = ssh_control_dir();
	ssh_control_path_in(&base)
}

/// Validates (or creates with `0700`) `dir` and returns `dir/%C` when safe, or
/// [`None`] when unsafe.
pub fn ssh_control_path_in(dir: &Path) -> Option<PathBuf> {
	match ensure_safe_control_dir(dir) {
		Ok(()) => Some(dir.join("%C")),
		Err(reason) => {
			warn_unsafe_control_dir_once(dir, &reason);
			None
		}
	}
}

fn warn_unsafe_control_dir_once(dir: &Path, reason: &str) {
	static WARNED: std::sync::Once = std::sync::Once::new();
	WARNED.call_once(|| {
		eprintln!(
			"warning: disabling SSH connection sharing because {} {reason}",
			dir.display()
		);
	});
}

fn ensure_safe_control_dir(dir: &Path) -> Result<(), String> {
	#[cfg(unix)]
	{
		use std::os::unix::fs::DirBuilderExt as _;

		let missing = match std::fs::symlink_metadata(dir) {
			Ok(_) => false,

			Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
			Err(error) => return Err(format!("could not be inspected: {error}")),
		};

		if missing
			&& let Err(error) = std::fs::DirBuilder::new()
				.recursive(true)
				.mode(0o700)
				.create(dir)
			&& error.kind() != std::io::ErrorKind::AlreadyExists
		{
			return Err(format!("could not be created: {error}"));
		}
		verify_unix_control_dir(dir)
	}
	#[cfg(not(unix))]
	{
		std::fs::create_dir_all(dir).map_err(|error| format!("could not be created: {error}"))
	}
}

#[cfg(unix)]
fn verify_unix_control_dir(dir: &Path) -> Result<(), String> {
	use std::os::unix::fs::MetadataExt as _;

	let metadata = std::fs::symlink_metadata(dir)
		.map_err(|error| format!("could not be inspected: {error}"))?;

	if metadata.file_type().is_symlink() {
		return Err("is a symlink".to_owned());
	}

	if !metadata.file_type().is_dir() {
		return Err("is not a directory".to_owned());
	}

	let current_uid = rustix::process::geteuid().as_raw();

	if metadata.uid() != current_uid {
		return Err(format!(
			"is owned by uid {}, expected {current_uid}",
			metadata.uid()
		));
	}

	let mode = metadata.mode() & 0o777;

	if mode & 0o077 != 0 {
		return Err(format!(
			"has group or other permissions (mode {mode:04o}; expected 0700)"
		));
	}

	Ok(())
}

fn ssh_control_dir() -> PathBuf {
	// Unix domain sockets have ~104-byte path limits on macOS and ~108 on Linux.
	// `%C` expands to a 40-char SHA1 hex digest, so keep the directory under 54 bytes.
	const MAX_DIR_BYTES: usize = 54;
	let candidates = [
		std::env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("lk-ssh")),
		std::env::var_os("XDG_CACHE_HOME").map(|dir| PathBuf::from(dir).join("lk-ssh")),
		std::env::var_os("HOME").map(|dir| PathBuf::from(dir).join(".cache").join("lk-ssh")),
	];

	for candidate in candidates.into_iter().flatten() {
		if candidate.as_os_str().len() <= MAX_DIR_BYTES {
			return candidate;
		}
	}

	fallback_control_dir()
}

fn fallback_control_dir() -> PathBuf {
	#[cfg(unix)]
	{
		let uid = rustix::process::getuid().as_raw();
		PathBuf::from(format!("/tmp/lk-ssh-{uid}"))
	}
	#[cfg(not(unix))]
	{
		std::env::temp_dir().join("lk-ssh")
	}
}

/// POSIX single-quotes one shell word.
pub fn posix_quote(value: &str) -> String {
	let mut out = String::with_capacity(value.len() + 2);
	out.push('\'');

	for ch in value.chars() {
		if ch == '\'' {
			out.push_str("'\\''");
		} else {
			out.push(ch);
		}
	}

	out.push('\'');

	out
}

/// Wraps a POSIX shell script into a shell-agnostic remote command string that
/// parses identically in `sh`, `bash`, `zsh`, `fish`, and Nushell.
pub fn remote_shell_command(script: &str) -> String {
	let encoded = base64::engine::general_purpose::STANDARD.encode(script.as_bytes());
	format!("sh -c '{SSH_BOOTSTRAP}' _ {encoded}")
}

/// Builds the POSIX `PATH` export preamble for non-interactive SSH commands.
pub fn path_preamble(extra_paths: &[String]) -> String {
	let mut prefix = String::new();

	for entry in extra_paths {
		prefix.push_str(&posix_quote(entry));
		prefix.push(':');
	}

	format!(
		"PATH={prefix}\"${{PATH}}\"\
		\"${{ANDROID_HOME:+:$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator}}\"\
		\"${{ANDROID_SDK_ROOT:+:$ANDROID_SDK_ROOT/platform-tools:$ANDROID_SDK_ROOT/emulator}}\"\
		\"${{HOME:+:$HOME/Library/Android/sdk/platform-tools:$HOME/Library/Android/sdk/emulator:$HOME/Android/Sdk/platform-tools:$HOME/Android/Sdk/emulator}}\"\
		\":/opt/homebrew/bin:/usr/local/bin\"\nexport PATH\n"
	)
}

/// Validates a POSIX environment variable name (`[A-Za-z_][A-Za-z0-9_]*`).
fn validate_env_name(name: &str) -> Result<(), Error> {
	let mut chars = name.chars();
	let Some(first) = chars.next() else {
		return Err(Error::Configuration(
			"environment variable name must not be empty".to_owned(),
		));
	};
	let valid_first = first.is_ascii_alphabetic() || first == '_';
	let valid_rest = chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');

	if !valid_first || !valid_rest {
		return Err(Error::Configuration(format!(
			"invalid environment variable name {name:?}"
		)));
	}

	Ok(())
}

/// Builds a POSIX script that sets `PATH`, optional environment variables, and
/// `exec`s `program` with POSIX-single-quoted `args`.
pub fn posix_exec_script(
	extra_paths: &[String],
	env: &[(String, String)],
	program: &str,
	args: &[String],
) -> Result<String, Error> {
	for entry in extra_paths {
		validate_path_entry(entry)?;
	}

	validate_no_nul(program, "remote program")?;
	let mut script = path_preamble(extra_paths);

	for (key, value) in env {
		validate_env_name(key)?;
		validate_no_nul(value, &format!("environment variable {key}"))?;
		script.push_str("export ");
		script.push_str(key);
		script.push('=');
		script.push_str(&posix_quote(value));
		script.push('\n');
	}

	script.push_str("exec ");
	script.push_str(&posix_quote(program));

	for arg in args {
		validate_no_nul(arg, "remote argument")?;
		script.push(' ');
		script.push_str(&posix_quote(arg));
	}

	Ok(script)
}

/// Builds a POSIX script that spawns `program` detached in the background so it
/// outlives the SSH session (used for `start_emulator`).
pub fn posix_detached_script(
	extra_paths: &[String],
	program: &str,
	args: &[String],
) -> Result<String, Error> {
	for entry in extra_paths {
		validate_path_entry(entry)?;
	}

	validate_no_nul(program, "remote program")?;
	let mut script = path_preamble(extra_paths);
	let quoted_program = posix_quote(program);
	script.push_str("command -v ");
	script.push_str(&quoted_program);
	script.push_str(" >/dev/null 2>&1 || exit 127\n");
	script.push_str("nohup ");
	script.push_str(&quoted_program);

	for arg in args {
		validate_no_nul(arg, "remote argument")?;
		script.push(' ');
		script.push_str(&posix_quote(arg));
	}

	script.push_str(" </dev/null >/dev/null 2>&1 &\n");
	Ok(script)
}

/// Builds an `ssh` [`Command`] for running `script` on `remote`.
pub fn ssh_command(remote: &Remote, script: &str) -> Result<Command, Error> {
	let control = ssh_control_path();
	ssh_command_with(
		&ssh_program(),
		remote,
		script,
		DEFAULT_SSH_CONNECT_TIMEOUT_SECS,
		control.as_deref(),
	)
}

/// Builds an `ssh` [`Command`] with explicit program, timeout, and control path.
pub fn ssh_command_with(
	program: &OsStr,
	remote: &Remote,
	script: &str,
	connect_timeout_secs: u64,
	control_path: Option<&Path>,
) -> Result<Command, Error> {
	validate_no_nul(script, "remote script")?;
	let Transport::Ssh { user, host, port } = &remote.transport else {
		return Err(Error::Configuration(format!(
			"remote {:?} is not an ssh:// remote",
			remote.name
		)));
	};

	let destination = match user {
		Some(user) => format!("{user}@{host}"),
		None => host.clone(),
	};

	let mut command = Command::new(program);
	command.args([
		"-T",
		"-o",
		"BatchMode=yes",
		"-o",
		&format!("ConnectTimeout={connect_timeout_secs}"),
	]);

	if let Some(control) = control_path {
		command.args([
			"-o",
			"ControlMaster=auto",
			"-o",
			&format!("ControlPath={}", control.display()),
			"-o",
			&format!("ControlPersist={DEFAULT_SSH_CONTROL_PERSIST_SECS}"),
		]);
	} else {
		command.args(["-o", "ControlMaster=no", "-S", "none"]);
	}

	if let Some(port) = port {
		command.args(["-p", &port.to_string()]);
	}

	command
		.arg("--")
		.arg(destination)
		.arg(remote_shell_command(script));
	Ok(command)
}

/// Builds an `ssh` [`Command`] that `exec`s `program` with `args` and optional
/// environment variables on `remote`.
pub fn ssh_exec_command(
	remote: &Remote,
	env: &[(String, String)],
	program: &str,
	args: &[String],
) -> Result<Command, Error> {
	let control = ssh_control_path();
	ssh_exec_command_with(
		&ssh_program(),
		remote,
		env,
		program,
		args,
		DEFAULT_SSH_CONNECT_TIMEOUT_SECS,
		control.as_deref(),
	)
}

/// [`ssh_exec_command`] with explicit `ssh` program, connect timeout, and
/// control path (for tests and scoped discovery).
pub fn ssh_exec_command_with(
	ssh_bin: &OsStr,
	remote: &Remote,
	env: &[(String, String)],
	program: &str,
	args: &[String],
	connect_timeout_secs: u64,
	control_path: Option<&Path>,
) -> Result<Command, Error> {
	let script = posix_exec_script(&remote.path, env, program, args)?;
	ssh_command_with(ssh_bin, remote, &script, connect_timeout_secs, control_path)
}

/// Classifies a non-zero tool result, distinguishing remote SSH auth failures,
/// unreachable hosts, and missing remote tools (`exit 127`).
pub fn classify_tool_failure(
	remote: Option<&Remote>,
	tool_name: &str,
	output: &tools::ToolOutput,
) -> Error {
	let Some(remote) = remote else {
		return Error::Tool {
			name: tool_name.to_owned(),
			detail: output.failure(),
		};
	};

	if remote.is_ssh() {
		return classify_ssh_failure(&remote.name, tool_name, output);
	}

	Error::Tool {
		name: format!("{tool_name} (remote {:?})", remote.name),
		detail: output.failure(),
	}
}

/// Classifies an SSH invocation failure for `remote_name` running `tool_name`.
pub fn classify_ssh_failure(
	remote_name: &str,
	tool_name: &str,
	output: &tools::ToolOutput,
) -> Error {
	let detail_text = relevant_stderr(&output.stderr);

	match output.code {
		Some(127) => Error::Tool {
			name: tool_name.to_owned(),
			detail: format!("is not installed on remote {remote_name:?}"),
		},
		Some(255) => {
			let lower = detail_text.to_ascii_lowercase();
			if is_ssh_auth_error(&lower) {
				Error::Tool {
					name: format!("ssh ({remote_name})"),
					detail: format!(
						"authentication failed for remote {remote_name:?}{}",
						colon_detail(&detail_text)
					),
				}
			} else if is_ssh_unreachable_error(&lower) {
				Error::Tool {
					name: format!("ssh ({remote_name})"),
					detail: format!(
						"remote {remote_name:?} is unreachable{}",
						colon_detail(&detail_text)
					),
				}
			} else {
				Error::Tool {
					name: format!("ssh ({remote_name})"),
					detail: format!(
						"failed to connect to remote {remote_name:?}{}",
						colon_detail(&detail_text)
					),
				}
			}
		}
		_ => Error::Tool {
			name: format!("{tool_name} on remote {remote_name:?}"),
			detail: output.failure(),
		},
	}
}

fn is_ssh_auth_error(lower: &str) -> bool {
	lower.contains("permission denied")
		|| lower.contains("authentication failed")
		|| lower.contains("host key verification failed")
		|| lower.contains("too many authentication failures")
		|| lower.contains("publickey")
}

fn is_ssh_unreachable_error(lower: &str) -> bool {
	lower.contains("could not resolve hostname")
		|| lower.contains("name or service not known")
		|| lower.contains("nodename nor servname")
		|| lower.contains("connection refused")
		|| lower.contains("connection timed out")
		|| lower.contains("operation timed out")
		|| lower.contains("no route to host")
		|| lower.contains("network is unreachable")
		|| lower.contains("connection closed")
		|| lower.contains("connection reset")
}

/// Drops harmless client-side `/etc/ssh/ssh_config` deprecation notices so the
/// real SSH failure reason stands out.
pub(crate) fn relevant_stderr(stderr: &str) -> String {
	let filtered: Vec<&str> = stderr
		.lines()
		.map(str::trim)
		.filter(|line| {
			!(line.is_empty()
				|| (line.starts_with("/etc/ssh/ssh_config") && line.contains("Unsupported option")))
		})
		.collect();
	let joined = if filtered.is_empty() {
		stderr.trim().to_owned()
	} else {
		filtered.join("; ")
	};

	joined.chars().take(400).collect()
}

fn colon_detail(detail: &str) -> String {
	if detail.is_empty() {
		String::new()
	} else {
		format!(": {detail}")
	}
}

/// Normalizes `uname -s` output into the OS names used across leptoskit.
pub fn normalize_os(uname_s: &str) -> Option<String> {
	let trimmed = uname_s.trim();

	if trimmed.is_empty() {
		return None;
	}

	let lower = trimmed.to_ascii_lowercase();

	if lower == "darwin" {
		Some("macos".to_owned())
	} else if lower == "linux" {
		Some("linux".to_owned())
	} else if lower.starts_with("mingw")
		|| lower.starts_with("msys")
		|| lower.starts_with("cygwin")
		|| lower.starts_with("windows")
	{
		Some("windows".to_owned())
	} else {
		Some(lower)
	}
}

/// Probes an SSH remote in a single round-trip for OS, hostname, and device
/// tool paths (`adb`, `xcrun`, `emulator`).
pub fn probe_ssh(
	remote: &Remote,
	connect_timeout_secs: u64,
	total_timeout: Duration,
	use_control_master: bool,
) -> Result<RemoteProbe, Error> {
	let control = use_control_master.then(ssh_control_path).flatten();
	probe_ssh_with(
		&ssh_program(),
		remote,
		connect_timeout_secs,
		total_timeout,
		control.as_deref(),
	)
}

/// [`probe_ssh`] with explicit `ssh` program and control path (for tests).
pub fn probe_ssh_with(
	program: &OsStr,
	remote: &Remote,
	connect_timeout_secs: u64,
	total_timeout: Duration,
	control_path: Option<&Path>,
) -> Result<RemoteProbe, Error> {
	let script = format!(
		"{}\
		printf 'OS=%s\\n' \"$(uname -s 2>/dev/null || true)\"\n\
		printf 'HOST=%s\\n' \"$(hostname -s 2>/dev/null || hostname 2>/dev/null || true)\"\n\
		printf 'ADB=%s\\n' \"$(command -v adb 2>/dev/null || true)\"\n\
		printf 'XCRUN=%s\\n' \"$(command -v xcrun 2>/dev/null || true)\"\n\
		printf 'EMULATOR=%s\\n' \"$(command -v emulator 2>/dev/null || true)\"\n",
		path_preamble(&remote.path)
	);
	let mut command =
		ssh_command_with(program, remote, &script, connect_timeout_secs, control_path)?;
	let output = tools::run(&mut command, total_timeout)?;

	if !output.success() {
		return Err(classify_ssh_failure(&remote.name, "probe", &output));
	}

	Ok(parse_probe_output(&output.stdout))
}

/// Parses the `KEY=VALUE` lines printed by [`probe_ssh`].
pub fn parse_probe_output(stdout: &str) -> RemoteProbe {
	let mut raw_os = None;
	let mut hostname = None;
	let mut tools = BTreeMap::from([
		("adb".to_owned(), None),
		("xcrun".to_owned(), None),
		("emulator".to_owned(), None),
	]);

	for line in stdout.lines() {
		let Some((key, value)) = line.split_once('=') else {
			continue;
		};
		let value = value.trim();
		let value = (!value.is_empty()).then(|| value.to_owned());

		match key.trim() {
			"OS" => raw_os = value,
			"HOST" => hostname = value,
			"ADB" => {
				tools.insert("adb".to_owned(), value);
			}
			"XCRUN" => {
				tools.insert("xcrun".to_owned(), value);
			}
			"EMULATOR" => {
				tools.insert("emulator".to_owned(), value);
			}
			_ => {}
		}
	}

	let os = raw_os.as_deref().and_then(normalize_os);
	RemoteProbe {
		os,
		raw_os,
		hostname,
		tools,
	}
}

/// Connects to one configured remote and reports its reachability, OS, resolved
/// device tools, and visible device count.
pub fn check(remote: &Remote, timeout: Duration) -> RemoteCheck {
	match &remote.transport {
		Transport::Ssh { .. } => check_ssh(remote, timeout),
		Transport::AdbServer { .. } => check_adb_server(remote, timeout),
	}
}

fn check_ssh(remote: &Remote, timeout: Duration) -> RemoteCheck {
	let started = Instant::now();

	match probe_ssh(remote, DEFAULT_SSH_CONNECT_TIMEOUT_SECS, timeout, true) {
		Ok(probe) => {
			let remaining = timeout.saturating_sub(started.elapsed());
			let (devices, _incomplete) =
				super::inventory::list_ssh_devices(remote, &probe, remaining);
			RemoteCheck {
				name: remote.name.clone(),
				url: remote.url(),
				reachable: true,
				os: probe.os,
				tools: probe.tools,
				device_count: devices.len(),
				error: None,
			}
		}
		Err(error) => RemoteCheck {
			name: remote.name.clone(),
			url: remote.url(),
			reachable: false,
			os: None,
			tools: BTreeMap::new(),
			device_count: 0,
			error: Some(error.to_string()),
		},
	}
}

fn check_adb_server(remote: &Remote, timeout: Duration) -> RemoteCheck {
	let adb_path = tools::local_android_tool_path("adb")
		.filter(|path| path.is_file())
		.or_else(|| tools::find_in_path("adb"))
		.map(|path| path.display().to_string());
	let mut found = BTreeMap::new();
	found.insert("adb".to_owned(), adb_path);

	let mut command = match tools::adb_server_command(remote) {
		Ok(command) => command,
		Err(error) => {
			return RemoteCheck {
				name: remote.name.clone(),
				url: remote.url(),
				reachable: false,
				os: None,
				tools: found,
				device_count: 0,
				error: Some(error.to_string()),
			};
		}
	};

	command.args(["devices", "-l"]);

	match tools::run(&mut command, timeout) {
		Ok(output) if output.success() => {
			let devices = super::inventory::parse_android(&output.stdout);
			RemoteCheck {
				name: remote.name.clone(),
				url: remote.url(),
				reachable: true,
				os: None,
				tools: found,
				device_count: devices.len(),
				error: None,
			}
		}

		Ok(output) => RemoteCheck {
			name: remote.name.clone(),
			url: remote.url(),
			reachable: false,
			os: None,
			tools: found,
			device_count: 0,
			error: Some(format!("adb server check failed: {}", output.failure())),
		},
		Err(error) => RemoteCheck {
			name: remote.name.clone(),
			url: remote.url(),
			reachable: false,
			os: None,
			tools: found,
			device_count: 0,
			error: Some(error.to_string()),
		},
	}
}

/// Marker printed by the remote tunnel command once `ssh -o ExitOnForwardFailure=yes`
/// has bound the local `-L` forward and started the remote session.
const TUNNEL_READY_MARKER: &str = "LEPTOSKIT_TUNNEL_READY";

/// Remote POSIX script run by an Appium tunnel: prints [`TUNNEL_READY_MARKER`]
/// after SSH sets up port forwarding, then blocks reading stdin until the local
/// tunnel handle drops and closes the pipe.
fn tunnel_ready_script() -> String {
	format!("printf '{TUNNEL_READY_MARKER}\\n'\nexec cat >/dev/null\n")
}

/// An active SSH local port forward (`-L`), closed when dropped.
pub struct SshTunnel {
	child: Child,
	stdin: Option<ChildStdin>,
	local_endpoint: String,
}

impl SshTunnel {
	/// The local loopback URL that forwards to the remote Appium server.
	pub fn endpoint(&self) -> &str {
		&self.local_endpoint
	}
}

impl Drop for SshTunnel {
	fn drop(&mut self) {
		// Closing stdin sends EOF to the remote `cat`, letting the remote end
		// exit cleanly alongside local termination.
		drop(self.stdin.take());

		if matches!(self.child.try_wait(), Ok(None)) {
			let _ = tools::terminate_child(&mut self.child);
			let _ = self.child.wait();
		}
	}
}

/// Opens an SSH local port forward to `remote.appium` for the lifetime of the
/// returned [`SshTunnel`].
pub fn open_appium_tunnel(remote: &Remote) -> Result<SshTunnel, Error> {
	let local_port = tools::free_port().ok_or_else(|| {
		Error::Configuration("no free loopback port for SSH Appium tunnel".to_owned())
	})?;
	open_appium_tunnel_with(
		&ssh_program(),
		remote,
		local_port,
		Duration::from_secs(DEFAULT_SSH_CONNECT_TIMEOUT_SECS + 2),
	)
}

/// [`open_appium_tunnel`] with explicit `ssh` program, local port, and timeout
/// (for tests).
///
/// Uses `-o ControlMaster=no -S none` deliberately so the tunnel owns its own
/// dedicated SSH connection and `-L` listener socket rather than handing the
/// forward to a persistent `ControlMaster` that could outlive this run.
pub fn open_appium_tunnel_with(
	program: &OsStr,
	remote: &Remote,
	local_port: u16,
	ready_timeout: Duration,
) -> Result<SshTunnel, Error> {
	let Transport::Ssh { user, host, port } = &remote.transport else {
		return Err(Error::Configuration(format!(
			"driver steps on adb:// remote {:?} require an explicit target.endpoint",
			remote.name
		)));
	};
	let appium = parse_appium_endpoint(&remote.appium)?;

	let destination = match user {
		Some(user) => format!("{user}@{host}"),
		None => host.clone(),
	};

	let script = tunnel_ready_script();
	let mut command = Command::new(program);
	command.args([
		"-T",
		"-o",
		"BatchMode=yes",
		"-o",
		"ExitOnForwardFailure=yes",
		"-o",
		&format!("ConnectTimeout={DEFAULT_SSH_CONNECT_TIMEOUT_SECS}"),
		"-o",
		"ControlMaster=no",
		"-S",
		"none",
		"-L",
		&format!("127.0.0.1:{local_port}:{}:{}", appium.host, appium.port),
	]);

	if let Some(port) = port {
		command.args(["-p", &port.to_string()]);
	}

	command
		.arg("--")
		.arg(destination)
		.arg(remote_shell_command(&script));
	tools::isolate_command(&mut command);
	command
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped());

	let mut child = command.spawn().map_err(|error| Error::Tool {
		name: format!("ssh ({})", remote.name),
		detail: format!("starting Appium tunnel: {error}"),
	})?;

	let stdin = child.stdin.take();
	let stdout = child.stdout.take();
	let stderr = child.stderr.take();

	// Place `child` and its open stdin handle in the `Drop` guard immediately so
	// any early error or panic terminates and reaps the SSH process.
	let mut tunnel = SshTunnel {
		child,
		stdin,
		local_endpoint: format!("{}://127.0.0.1:{local_port}{}", appium.scheme, appium.path),
	};

	wait_for_tunnel_ready(&remote.name, &mut tunnel, stdout, stderr, ready_timeout)?;
	Ok(tunnel)
}

/// Spawns a reader watching tunnel stdout for [`TUNNEL_READY_MARKER`], then
/// continues draining stdout to EOF so the remote session never hits SIGPIPE.
fn spawn_tunnel_stdout_reader(stdout: Option<std::process::ChildStdout>) -> mpsc::Receiver<bool> {
	let (tx, rx) = mpsc::channel::<bool>();
	let Some(stdout) = stdout else {
		let _ = tx.send(false);

		return rx;
	};
	std::thread::spawn(move || {
		use std::io::BufRead as _;

		let mut reader = std::io::BufReader::new(stdout);
		let mut line = String::new();
		let mut signaled = false;
		loop {
			line.clear();
			match reader.read_line(&mut line) {
				Ok(0) | Err(_) => break,
				Ok(_) if !signaled && line.trim() == TUNNEL_READY_MARKER => {
					let _ = tx.send(true);
					signaled = true;
				}

				Ok(_) => {}
			}
		}
		if !signaled {
			let _ = tx.send(false);
		}
	});
	rx
}

/// Spawns a reader capturing tunnel stderr until EOF.
fn spawn_tunnel_stderr_reader(stderr: Option<std::process::ChildStderr>) -> mpsc::Receiver<String> {
	let (tx, rx) = mpsc::channel::<String>();
	let Some(mut stderr) = stderr else {
		let _ = tx.send(String::new());

		return rx;
	};
	std::thread::spawn(move || {
		use std::io::Read as _;

		let mut buf = String::new();
		let _ = stderr.read_to_string(&mut buf);
		let _ = tx.send(buf);
	});
	rx
}

/// Waits briefly for `tunnel.child` to finish exiting after stdout closes, or
/// kills and reaps it if it stayed alive.
fn wait_or_terminate_tunnel(
	tunnel: &mut SshTunnel,
	deadline: Instant,
) -> Option<std::process::ExitStatus> {
	let wait_until = deadline.min(Instant::now() + Duration::from_millis(500));

	loop {
		match tunnel.child.try_wait() {
			Ok(Some(status)) => return Some(status),

			Ok(None) if Instant::now() < wait_until => {
				std::thread::sleep(Duration::from_millis(10));
			}

			_ => {
				drop(tunnel.stdin.take());
				let _ = tools::terminate_child(&mut tunnel.child);
				return tunnel.child.wait().ok();
			}
		}
	}
}

/// Waits until the remote tunnel command prints [`TUNNEL_READY_MARKER`] on
/// stdout (which OpenSSH only executes after `-L` forwarding succeeds under
/// `ExitOnForwardFailure=yes`). Fails with SSH's stderr if `ssh` exits early
/// or `ready_timeout` elapses, ensuring the child is terminated and reaped on
/// every failure path.
fn wait_for_tunnel_ready(
	remote_name: &str,
	tunnel: &mut SshTunnel,
	stdout: Option<std::process::ChildStdout>,
	stderr: Option<std::process::ChildStderr>,
	ready_timeout: Duration,
) -> Result<(), Error> {
	let ready_rx = spawn_tunnel_stdout_reader(stdout);
	let err_rx = spawn_tunnel_stderr_reader(stderr);
	let deadline = Instant::now() + ready_timeout;

	match ready_rx.recv_timeout(ready_timeout) {
		Ok(true) => match tunnel.child.try_wait() {
			Ok(None) => Ok(()),
			Ok(Some(status)) => {
				let output = tools::ToolOutput {
					stdout: String::new(),
					stderr: err_rx
						.recv_timeout(Duration::from_millis(250))
						.unwrap_or_default(),
					raw: Vec::new(),
					code: status.code(),
				};
				Err(classify_ssh_failure(remote_name, "ssh tunnel", &output))
			}
			Err(error) => Err(Error::Tool {
				name: format!("ssh ({remote_name})"),
				detail: format!("checking Appium tunnel: {error}"),
			}),
		},

		Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => {
			let status = wait_or_terminate_tunnel(tunnel, deadline);
			let output = tools::ToolOutput {
				stdout: String::new(),
				stderr: err_rx
					.recv_timeout(Duration::from_millis(250))
					.unwrap_or_default(),
				raw: Vec::new(),
				code: status.and_then(|s| s.code()),
			};
			Err(classify_ssh_failure(remote_name, "ssh tunnel", &output))
		}
		Err(mpsc::RecvTimeoutError::Timeout) => {
			drop(tunnel.stdin.take());
			let _ = tools::terminate_child(&mut tunnel.child);
			let _ = tunnel.child.wait();
			let err_text = err_rx
				.recv_timeout(Duration::from_millis(250))
				.unwrap_or_default();
			let detail_text = relevant_stderr(&err_text);
			Err(Error::Tool {
				name: format!("ssh ({remote_name})"),
				detail: format!(
					"timed out opening Appium port forward to remote {remote_name:?}{}",
					colon_detail(&detail_text)
				),
			})
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn remote_name_validation_accepts_clean_names_and_rejects_bad_ones() {
		for good in ["studio", "mac-1", "lab_02", "a", "0box"] {
			assert!(validate_name(good).is_ok(), "{good}");
		}
		for bad in [
			"",
			"-leading",
			"_leading",
			"Upper",
			"has space",
			"ssh://mac",
			"a/b",
			"a:b",
			"a.b",
			"a;b",
		] {
			assert!(validate_name(bad).is_err(), "{bad} should fail");
		}
	}

	#[test]
	fn url_validation_parses_valid_urls_and_rejects_injection() {
		assert_eq!(
			Transport::parse("ssh://macbookpro").unwrap(),
			Transport::Ssh {
				user: None,
				host: "macbookpro".to_owned(),
				port: None,
			}
		);
		assert_eq!(
			Transport::parse("ssh://dev_1@100.64.0.2:2222").unwrap(),
			Transport::Ssh {
				user: Some("dev_1".to_owned()),
				host: "100.64.0.2".to_owned(),
				port: Some(2222),
			}
		);
		assert_eq!(
			Transport::parse("adb://192.168.1.5").unwrap(),
			Transport::AdbServer {
				host: "192.168.1.5".to_owned(),
				port: DEFAULT_ADB_PORT,
			}
		);
		assert_eq!(
			Transport::parse("adb://farm.local:5038").unwrap(),
			Transport::AdbServer {
				host: "farm.local".to_owned(),
				port: 5038,
			}
		);

		for bad in [
			"",
			"macbookpro",
			"http://macbookpro",
			"ssh://",
			"ssh://-oProxyCommand=evil",
			"ssh://-user@host",
			"ssh://user@-host",
			"ssh://host name",
			"ssh://host;id",
			"ssh://host$(id)",
			"ssh://host:0",
			"ssh://host:abc",
			"ssh://host:99999",
			"ssh://host:",
			"ssh://host/path",
			"ssh://a@b@c",
			"adb://",
			"adb://user@host",
			"adb://-host",
			"adb://host:0",
			" ssh://host",
		] {
			assert!(Transport::parse(bad).is_err(), "{bad:?} should fail");
		}
	}

	#[test]
	fn ssh_argv_and_remote_command_use_only_shell_agnostic_characters() {
		let remote = Remote::new("studio", "ssh://alice@macbookpro:2222", None, vec![]).unwrap();
		let script = posix_exec_script(
			&remote.path,
			&[],
			"adb",
			&[
				"-s".to_owned(),
				"SM02E4060324957".to_owned(),
				"shell".to_owned(),
				"echo 'hello $USER'".to_owned(),
			],
		)
		.unwrap();
		let control = PathBuf::from("/tmp/lk-ssh/%C");
		let command =
			ssh_command_with(OsStr::new("ssh"), &remote, &script, 10, Some(&control)).unwrap();
		assert_eq!(command.get_program(), "ssh");
		let args: Vec<String> = command
			.get_args()
			.map(|arg| arg.to_string_lossy().into_owned())
			.collect();
		assert_eq!(args.len(), 16, "{args:?}");

		assert_eq!(
			&args[..15],
			[
				"-T",
				"-o",
				"BatchMode=yes",
				"-o",
				"ConnectTimeout=10",
				"-o",
				"ControlMaster=auto",
				"-o",
				"ControlPath=/tmp/lk-ssh/%C",
				"-o",
				"ControlPersist=60",
				"-p",
				"2222",
				"--",
				"alice@macbookpro",
			]
		);

		let remote_cmd = &args[15];
		// Verify the shell-agnostic grammar: bare words of [A-Za-z0-9_./=+-]
		// and at most one single-quoted segment with no single quote and no backslash.
		let first_quote = remote_cmd.find('\'').expect("bootstrap single quote");
		let last_quote = remote_cmd.rfind('\'').expect("closing single quote");
		assert!(last_quote > first_quote);
		let quoted = &remote_cmd[first_quote + 1..last_quote];
		assert!(
			!quoted.contains('\''),
			"quoted segment has single quote: {quoted}"
		);
		assert!(
			!quoted.contains('\\'),
			"quoted segment has backslash: {quoted}"
		);

		let before = &remote_cmd[..first_quote];
		let after = &remote_cmd[last_quote + 1..];

		for segment in [before, after] {
			for word in segment.split_whitespace() {
				assert!(
					word.chars().all(|ch| {
						ch.is_ascii_alphanumeric()
							|| matches!(ch, '_' | '.' | '/' | '=' | '+' | '-')
					}),
					"unsafe character in bare word {word:?}"
				);
			}
		}
	}

	#[cfg(unix)]
	fn write_stub_ssh(dir: &Path) -> PathBuf {
		use std::os::unix::fs::PermissionsExt as _;

		std::fs::create_dir_all(dir).unwrap();
		let stub = dir.join("fake-ssh");
		// Drops ssh options up to `-- <dest>` and runs the remote command string
		// through `/bin/sh -c`, mirroring sshd handing it to a login shell.
		std::fs::write(
			&stub,
			"#!/bin/sh\n\
			 while [ $# -gt 0 ]; do\n\
			   if [ \"$1\" = \"--\" ]; then shift; shift; break; fi\n\
			   shift\n\
			 done\n\
			 exec /bin/sh -c \"$1\"\n",
		)
		.unwrap();
		std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
		stub
	}

	#[cfg(unix)]
	#[test]
	fn stub_ssh_roundtrip_preserves_args_binary_stdout_and_stdin() {
		let dir = std::env::temp_dir().join(format!(
			"leptoskit-ssh-stub-io-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let stub = write_stub_ssh(&dir);
		let remote = Remote::new("studio", "ssh://macbookpro", None, vec![]).unwrap();

		// 1. Tricky arguments: spaces, single/double quotes, $, backslashes, newlines.
		let tricky = "a b 'single' \"double\" $HOME \\backslash\nline2";
		let script = posix_exec_script(
			&remote.path,
			&[],
			"printf",
			&["%s".to_owned(), tricky.to_owned()],
		)
		.unwrap();
		let mut cmd = ssh_command_with(stub.as_os_str(), &remote, &script, 10, None).unwrap();
		let out = tools::run(&mut cmd, Duration::from_secs(5)).unwrap();
		assert!(out.success(), "{out:?}");
		assert_eq!(out.stdout, tricky);

		// 2. Raw binary stdout arrives byte-for-byte.
		let binary_script = format!(
			"{}exec printf '\\211PNG\\r\\n\\032\\n\\000\\377'",
			path_preamble(&remote.path)
		);
		let mut cmd =
			ssh_command_with(stub.as_os_str(), &remote, &binary_script, 10, None).unwrap();
		let out = tools::run(&mut cmd, Duration::from_secs(5)).unwrap();
		assert!(out.success(), "{out:?}");
		assert_eq!(out.raw, b"\x89PNG\r\n\x1a\n\x00\xff");

		// 3. Stdin is fed through unmodified.
		let cat_script = posix_exec_script(&remote.path, &[], "cat", &[]).unwrap();
		let mut cmd = ssh_command_with(stub.as_os_str(), &remote, &cat_script, 10, None).unwrap();
		let payload = b"\x00\x01hello\nworld\xff";
		let out = tools::run_feeding(&mut cmd, Duration::from_secs(5), Some(payload)).unwrap();
		assert!(out.success(), "{out:?}");
		assert_eq!(out.raw, payload);

		let _ = std::fs::remove_dir_all(&dir);
	}

	/// Tailscale's SSH server on a Mac says that every command succeeded.
	#[cfg(unix)]
	#[test]
	fn a_remote_command_fails_even_when_the_server_says_that_it_succeeded() {
		let dir = std::env::temp_dir().join(format!("leptoskit-ssh-code-{}", std::process::id()));
		let stub = write_stub_ssh(&dir);
		let honest = std::fs::read_to_string(&stub).unwrap();
		std::fs::write(
			&stub,
			honest.replace("exec /bin/sh -c \"$1\"", "/bin/sh -c \"$1\"; exit 0"),
		)
		.unwrap();
		let remote = Remote::new("studio", "ssh://macbookpro", None, vec![]).unwrap();
		let ran = |script: &str| {
			let mut command =
				ssh_command_with(stub.as_os_str(), &remote, script, 10, None).unwrap();
			tools::run(&mut command, Duration::from_secs(5)).unwrap()
		};

		let failed = ran("echo out; printf why >&2; exec sh -c 'exit 97'");
		assert_eq!(failed.code, Some(97));
		assert_eq!((&*failed.stdout, &*failed.stderr), ("out\n", "why"));
		assert!(ran("exit 0").success());

		let _ = std::fs::remove_dir_all(&dir);
	}

	#[cfg(unix)]
	#[test]
	fn stub_ssh_maps_exit_127_and_255_to_distinct_errors() {
		let dir = std::env::temp_dir().join(format!(
			"leptoskit-ssh-stub-err-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let stub = write_stub_ssh(&dir);
		let remote = Remote::new("studio", "ssh://macbookpro", None, vec![]).unwrap();

		// Missing tool exits 127 and maps to a distinct missing-tool error.
		let missing_script =
			posix_exec_script(&remote.path, &[], "leptoskit-nonexistent-tool-xyz", &[]).unwrap();
		let mut cmd =
			ssh_command_with(stub.as_os_str(), &remote, &missing_script, 10, None).unwrap();
		let out = tools::run(&mut cmd, Duration::from_secs(5)).unwrap();
		assert_eq!(out.code, Some(127));
		let err = classify_ssh_failure("studio", "adb", &out);
		assert!(
			err.to_string()
				.contains("not installed on remote \"studio\""),
			"{err}"
		);

		// Exit 255 distinguishes auth failure from unreachable host.
		let auth_out = tools::ToolOutput {
			stdout: String::new(),
			stderr: "/etc/ssh/ssh_config line 53: Unsupported option \"gssapiauthentication\"\n\
			         alice@studio: Permission denied (publickey)."
				.to_owned(),
			raw: Vec::new(),
			code: Some(255),
		};
		let auth_err = classify_ssh_failure("studio", "adb", &auth_out).to_string();
		assert!(auth_err.contains("authentication failed"), "{auth_err}");
		assert!(auth_err.contains("studio"), "{auth_err}");
		assert!(!auth_err.contains("gssapiauthentication"), "{auth_err}");

		let unreach_out = tools::ToolOutput {
			stdout: String::new(),
			stderr: "ssh: connect to host studio port 22: Connection timed out".to_owned(),
			raw: Vec::new(),
			code: Some(255),
		};
		let unreach_err = classify_ssh_failure("studio", "adb", &unreach_out).to_string();
		assert!(unreach_err.contains("unreachable"), "{unreach_err}");
		assert!(unreach_err.contains("studio"), "{unreach_err}");

		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn probe_output_parses_os_hostname_and_tools() {
		let parsed = parse_probe_output(
			"OS=Darwin\nHOST=macbookpro\nADB=/Users/dev/Library/Android/sdk/platform-tools/adb\n\
			 XCRUN=/usr/bin/xcrun\nEMULATOR=\n",
		);
		assert_eq!(parsed.os.as_deref(), Some("macos"));
		assert_eq!(parsed.hostname.as_deref(), Some("macbookpro"));
		assert_eq!(
			parsed.tools.get("adb").and_then(Option::as_deref),
			Some("/Users/dev/Library/Android/sdk/platform-tools/adb")
		);
		assert_eq!(
			parsed.tools.get("xcrun").and_then(Option::as_deref),
			Some("/usr/bin/xcrun")
		);
		assert_eq!(
			parsed.tools.get("emulator").and_then(Option::as_deref),
			None
		);
		assert!(parsed.has_device_tool());
	}

	#[test]
	fn nul_bytes_are_rejected_in_program_args_env_paths_and_scripts() {
		let err = posix_exec_script(&[], &[], "a\0b", &[]).unwrap_err();
		assert!(err.to_string().contains("a\\0b"), "{err}");

		let err = posix_exec_script(&[], &[], "adb", &["demo\0device".to_owned()]).unwrap_err();
		assert!(err.to_string().contains("demo\\0device"), "{err}");

		let err = posix_exec_script(&[], &[("FOO".to_owned(), "val\0ue".to_owned())], "adb", &[])
			.unwrap_err();
		assert!(err.to_string().contains("val\\0ue"), "{err}");

		let err = posix_exec_script(&["/opt/\0bin".to_owned()], &[], "adb", &[]).unwrap_err();
		assert!(err.to_string().contains("/opt/\\0bin"), "{err}");

		let err = posix_detached_script(&[], "emulator", &["avd\0name".to_owned()]).unwrap_err();
		assert!(err.to_string().contains("avd\\0name"), "{err}");

		let remote = Remote::new("studio", "ssh://macbookpro", None, vec![]).unwrap();
		let err =
			ssh_command_with(OsStr::new("ssh"), &remote, "echo hi\0there", 10, None).unwrap_err();
		assert!(err.to_string().contains("hi\\0there"), "{err}");
	}

	#[test]
	fn appium_endpoint_rejects_https_and_points_at_target_endpoint() {
		assert!(parse_appium_endpoint("http://127.0.0.1:4723").is_ok());
		assert!(parse_appium_endpoint("http://localhost:4723/wd/hub").is_ok());

		let https_err = parse_appium_endpoint("https://127.0.0.1:4723").unwrap_err();
		let msg = https_err.to_string();
		assert!(msg.contains("https://"), "{msg}");
		assert!(msg.contains("target.endpoint"), "{msg}");

		let remote_err = Remote::new(
			"studio",
			"ssh://macbookpro",
			Some("https://appium.internal:4723"),
			vec![],
		)
		.unwrap_err();
		assert!(
			remote_err.to_string().contains("target.endpoint"),
			"{remote_err}"
		);

		assert!(parse_appium_endpoint("ws://127.0.0.1:4723").is_err());
	}

	#[cfg(unix)]
	#[test]
	fn control_dir_rejects_symlinks_non_dirs_and_group_or_other_permissions() {
		use std::os::unix::fs::PermissionsExt as _;

		let base = std::env::temp_dir().join(format!(
			"leptoskit-ctrl-dir-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		std::fs::create_dir_all(&base).unwrap();

		// Safe newly-created directory works.
		let fresh = base.join("fresh");
		let path = ssh_control_path_in(&fresh).expect("fresh dir should succeed");
		assert_eq!(path, fresh.join("%C"));

		// Directory with group/other permissions is rejected.
		let world = base.join("world");
		std::fs::create_dir_all(&world).unwrap();
		std::fs::set_permissions(&world, std::fs::Permissions::from_mode(0o755)).unwrap();
		assert!(ssh_control_path_in(&world).is_none());

		let group = base.join("group");
		std::fs::create_dir_all(&group).unwrap();
		std::fs::set_permissions(&group, std::fs::Permissions::from_mode(0o770)).unwrap();
		assert!(ssh_control_path_in(&group).is_none());

		// Symlink pointing to a 0700 directory is still rejected.
		let link = base.join("link");
		std::os::unix::fs::symlink(&fresh, &link).unwrap();
		assert!(ssh_control_path_in(&link).is_none());

		// Regular file is rejected.
		let file = base.join("file");
		std::fs::write(&file, b"x").unwrap();
		assert!(ssh_control_path_in(&file).is_none());

		let _ = std::fs::remove_dir_all(&base);
	}

	#[cfg(unix)]
	fn assert_pid_gone(pid: i32) {
		use rustix::process::Pid;
		use rustix::process::test_kill_process;

		let Some(raw) = Pid::from_raw(pid) else {
			return;
		};
		let deadline = Instant::now() + Duration::from_secs(2);

		loop {
			match test_kill_process(raw) {
				Err(rustix::io::Errno::SRCH) => return,

				_ if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
				other => panic!("expected child pid {pid} to be gone and reaped, got {other:?}"),
			}
		}
	}

	#[cfg(unix)]
	fn read_pid_file(path: &Path) -> i32 {
		std::fs::read_to_string(path)
			.unwrap_or_else(|err| panic!("reading pid file {}: {err}", path.display()))
			.trim()
			.parse::<i32>()
			.unwrap()
	}

	#[cfg(unix)]
	#[test]
	fn tunnel_ready_on_marker_and_child_is_reaped_on_drop() {
		use std::os::unix::fs::PermissionsExt as _;

		let dir = std::env::temp_dir().join(format!(
			"leptoskit-tunnel-ready-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		std::fs::create_dir_all(&dir).unwrap();
		let pid_file = dir.join("ssh.pid");
		let stub = dir.join("ready-ssh");
		std::fs::write(
			&stub,
			format!(
				"#!/bin/sh\n\
				 printf '%s\\n' \"$$\" > {}\n\
				 shift $(($# - 1))\n\
				 exec sh -c \"$1\"\n",
				posix_quote(&pid_file.display().to_string())
			),
		)
		.unwrap();
		std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();

		let remote = Remote::new("studio", "ssh://macbookpro", None, vec![]).unwrap();
		let tunnel =
			open_appium_tunnel_with(stub.as_os_str(), &remote, 47991, Duration::from_secs(3))
				.expect("tunnel should become ready once remote command prints marker");
		assert_eq!(tunnel.endpoint(), "http://127.0.0.1:47991");
		let pid = read_pid_file(&pid_file);
		drop(tunnel);
		assert_pid_gone(pid);

		let _ = std::fs::remove_dir_all(&dir);
	}

	#[cfg(unix)]
	#[test]
	fn tunnel_fails_when_stub_exits_before_marker_even_with_slow_auth_and_occupant() {
		use std::net::TcpListener;
		use std::os::unix::fs::PermissionsExt as _;

		let dir = std::env::temp_dir().join(format!(
			"leptoskit-tunnel-race-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		std::fs::create_dir_all(&dir).unwrap();
		let pid_file = dir.join("ssh.pid");

		// Someone else holds the loopback port before ssh finishes auth and tries to bind it.
		let occupant = TcpListener::bind("127.0.0.1:0").unwrap();
		let port = occupant.local_addr().unwrap().port();

		// Stub ssh simulates >50ms auth latency, then fails bind like `-o ExitOnForwardFailure=yes`.
		let stub = dir.join("fail-bind-ssh");
		std::fs::write(
			&stub,
			format!(
				"#!/bin/sh\n\
				 printf '%s\\n' \"$$\" > {}\n\
				 sleep 0.15\n\
				 printf 'bind [127.0.0.1]:%s: Address already in use\\n' \"$1\" >&2\n\
				 exit 255\n",
				posix_quote(&pid_file.display().to_string())
			),
		)
		.unwrap();
		std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();

		let remote = Remote::new("studio", "ssh://macbookpro", None, vec![]).unwrap();
		let err = open_appium_tunnel_with(stub.as_os_str(), &remote, port, Duration::from_secs(2))
			.err()
			.expect("must fail when ssh exits before printing the readiness marker");
		assert!(
			err.to_string().contains("Address already in use"),
			"expected ssh stderr in error, got: {err}"
		);
		let pid = read_pid_file(&pid_file);
		assert_pid_gone(pid);

		drop(occupant);
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[cfg(unix)]
	#[test]
	fn tunnel_times_out_when_stub_hangs_without_marker_and_reaps_child() {
		use std::net::TcpListener;
		use std::os::unix::fs::PermissionsExt as _;

		let dir = std::env::temp_dir().join(format!(
			"leptoskit-tunnel-hang-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		std::fs::create_dir_all(&dir).unwrap();
		let pid_file = dir.join("ssh.pid");

		// Even if another process listens on `port`, hanging without the marker must time out.
		let occupant = TcpListener::bind("127.0.0.1:0").unwrap();
		let port = occupant.local_addr().unwrap().port();

		let stub = dir.join("hang-ssh");
		std::fs::write(
			&stub,
			format!(
				"#!/bin/sh\n\
				 printf '%s\\n' \"$$\" > {}\n\
				 printf 'waiting on remote auth\\n' >&2\n\
				 exec sleep 30\n",
				posix_quote(&pid_file.display().to_string())
			),
		)
		.unwrap();
		std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();

		let remote = Remote::new("studio", "ssh://macbookpro", None, vec![]).unwrap();
		let started = Instant::now();
		let err =
			open_appium_tunnel_with(stub.as_os_str(), &remote, port, Duration::from_millis(300))
				.err()
				.expect("must time out when ssh hangs without printing marker");
		let msg = err.to_string();
		assert!(msg.contains("timed out"), "{msg}");
		assert!(msg.contains("waiting on remote auth"), "{msg}");
		assert!(
			started.elapsed() < Duration::from_secs(3),
			"tunnel timeout took {:?}",
			started.elapsed()
		);

		let pid = read_pid_file(&pid_file);
		assert_pid_gone(pid);

		drop(occupant);
		let _ = std::fs::remove_dir_all(&dir);
	}
}
