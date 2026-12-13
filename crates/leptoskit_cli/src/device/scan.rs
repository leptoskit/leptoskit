//! Candidate discovery for `leptoskit device remote scan`.
//!
//! Reads online non-mobile Tailscale peers from `tailscale status --json` (when
//! `tailscale` is installed) and concrete `Host` entries from `~/.ssh/config`,
//! deduplicates them, and probes every candidate concurrently with a short
//! non-interactive SSH timeout.

use std::collections::BTreeMap;
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use leptoskit_testing::control::remote::Remote;
use leptoskit_testing::control::remote::SCAN_SSH_CONNECT_TIMEOUT_SECS;
use leptoskit_testing::control::remote::probe_ssh;
use leptoskit_testing::control::remote::validate_host;
use leptoskit_testing::control::remote::validate_name;
use serde::Deserialize;
use serde::Serialize;

/// Overall deadline for probing one scan candidate. `ConnectTimeout=5` bounds
/// unreachable TCP connects; this gives reachable hosts with slower cold login
/// shells enough headroom to complete the probe.
const SCAN_PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// One candidate machine discovered from Tailscale or `~/.ssh/config`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanCandidate {
	/// Suggested short remote name (`[a-z0-9][a-z0-9_-]*`).
	pub suggested_name: String,
	/// SSH host or alias to connect to.
	pub host: String,
	/// Where the candidate came from (`"tailscale"` or `"ssh_config"`).
	pub source: &'static str,
}

/// Result of probing one scan candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanResult {
	/// SSH host or alias that was probed.
	pub host: String,
	/// Suggested short remote name when registering with `--add`.
	pub suggested_name: String,
	/// Discovery source (`"tailscale"` or `"ssh_config"`).
	pub source: String,
	/// Whether SSH login succeeded.
	pub reachable: bool,
	/// Operating system reported by the remote, when reachable.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub os: Option<String>,
	/// Device tools (`adb`, `xcrun`, `emulator`) and their resolved paths.
	pub tools: BTreeMap<String, Option<String>>,
	/// Whether `--add` registered this machine.
	pub added: bool,
	/// Reason probing failed (or why it was not added).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
}

impl ScanResult {
	/// Whether this candidate answered SSH and has at least one device tool.
	pub fn has_device_tool(&self) -> bool {
		self.reachable && self.tools.values().any(Option::is_some)
	}
}

/// Discovers candidate machines from Tailscale (when installed) and
/// `~/.ssh/config`.
pub fn discover_candidates() -> Vec<ScanCandidate> {
	let tailscale = read_tailscale_status()
		.map(|json| parse_tailscale_status(&json))
		.unwrap_or_default();
	let ssh_config = ssh_config_path()
		.and_then(|path| std::fs::read_to_string(path).ok())
		.map(|text| parse_ssh_config(&text))
		.unwrap_or_default();
	merge_candidates(tailscale, ssh_config)
}

fn read_tailscale_status() -> Option<String> {
	let output = Command::new("tailscale")
		.args(["status", "--json"])
		.output()
		.ok()?;

	if !output.status.success() {
		return None;
	}

	String::from_utf8(output.stdout).ok()
}

fn ssh_config_path() -> Option<PathBuf> {
	std::env::var_os("HOME")
		.filter(|home| !home.is_empty())
		.map(|home| PathBuf::from(home).join(".ssh").join("config"))
}

/// Parses `tailscale status --json`, skipping offline peers and mobile OSes.
pub fn parse_tailscale_status(json: &str) -> Vec<ScanCandidate> {
	#[derive(Deserialize)]
	struct Status {
		#[serde(rename = "Peer", default)]
		peer: BTreeMap<String, Peer>,
	}
	#[derive(Deserialize)]
	struct Peer {
		#[serde(rename = "HostName", default)]
		host_name: String,
		#[serde(rename = "DNSName", default)]
		dns_name: String,
		#[serde(rename = "OS", default)]
		os: String,
		#[serde(rename = "Online", default)]
		online: bool,
	}

	let Ok(status) = serde_json::from_str::<Status>(json) else {
		return Vec::new();
	};

	let mut candidates = Vec::new();

	for peer in status.peer.into_values() {
		if !peer.online || is_mobile_os(&peer.os) {
			continue;
		}

		let dns = peer.dns_name.trim().trim_end_matches('.');
		let host = if dns.is_empty() {
			peer.host_name.trim().to_owned()
		} else {
			dns.to_owned()
		};

		if validate_host(&host).is_err() {
			continue;
		}

		let short_label = host.split('.').next().unwrap_or(&host);
		let Some(suggested_name) = sanitize_remote_name(short_label) else {
			continue;
		};
		candidates.push(ScanCandidate {
			suggested_name,
			host,
			source: "tailscale",
		});
	}

	candidates
}

fn is_mobile_os(os: &str) -> bool {
	matches!(
		os.trim().to_ascii_lowercase().as_str(),
		"ios" | "android" | "ipados" | "watchos" | "tvos"
	)
}

/// Parses concrete `Host` entries from an OpenSSH config file, skipping
/// wildcard (`*`, `?`) and negated (`!`) patterns.
pub fn parse_ssh_config(contents: &str) -> Vec<ScanCandidate> {
	let mut candidates = Vec::new();

	for raw_line in contents.lines() {
		let line = strip_ssh_comment(raw_line).trim();

		if line.is_empty() {
			continue;
		}

		let Some(rest) = strip_host_keyword(line) else {
			continue;
		};

		for token in rest.split_whitespace() {
			let token = token.trim_matches('"');

			if token.is_empty()
				|| token.contains('*')
				|| token.contains('?')
				|| token.starts_with('!')
			{
				continue;
			}

			if validate_host(token).is_err() {
				continue;
			}

			let short_label = token.split('.').next().unwrap_or(token);
			let Some(suggested_name) = sanitize_remote_name(short_label) else {
				continue;
			};
			candidates.push(ScanCandidate {
				suggested_name,
				host: token.to_owned(),
				source: "ssh_config",
			});
		}
	}

	candidates
}

fn strip_ssh_comment(line: &str) -> &str {
	line.split('#').next().unwrap_or(line)
}

fn strip_host_keyword(line: &str) -> Option<&str> {
	// OpenSSH accepts `Host foo bar` or `Host=foo` (case-insensitive), but not
	// `HostName` or `HostKeyAlgorithms`.
	let prefix = line.get(..4)?;

	if !prefix.eq_ignore_ascii_case("host") {
		return None;
	}

	let rest = &line[4..];

	if let Some(after_eq) = rest.strip_prefix('=') {
		Some(after_eq.trim())
	} else if rest.starts_with(char::is_whitespace) {
		Some(rest.trim())
	} else {
		None
	}
}

/// Turns a hostname or label into a valid remote name (`[a-z0-9][a-z0-9_-]*`).
pub fn sanitize_remote_name(raw: &str) -> Option<String> {
	let mut out = String::with_capacity(raw.len());

	for ch in raw.chars() {
		let lower = ch.to_ascii_lowercase();

		if lower.is_ascii_lowercase() || lower.is_ascii_digit() || matches!(lower, '-' | '_') {
			out.push(lower);
		} else {
			out.push('-');
		}
	}

	let trimmed = out
		.trim_start_matches(|ch: char| !(ch.is_ascii_lowercase() || ch.is_ascii_digit()))
		.to_owned();

	if trimmed.is_empty() || validate_name(&trimmed).is_err() {
		None
	} else {
		Some(trimmed)
	}
}

/// Deduplicates candidates from `~/.ssh/config` and Tailscale, preferring
/// explicit `~/.ssh/config` aliases when the host matches.
pub fn merge_candidates(
	tailscale: Vec<ScanCandidate>,
	ssh_config: Vec<ScanCandidate>,
) -> Vec<ScanCandidate> {
	let mut seen_hosts = HashSet::new();
	let mut merged = Vec::new();

	for candidate in ssh_config.into_iter().chain(tailscale) {
		let key = candidate.host.to_ascii_lowercase();

		if seen_hosts.insert(key) {
			merged.push(candidate);
		}
	}

	merged
}

/// Probes all `candidates` concurrently with `BatchMode=yes` and a 5-second
/// connect timeout.
pub fn probe_candidates(candidates: &[ScanCandidate]) -> Vec<ScanResult> {
	std::thread::scope(|scope| {
		let handles: Vec<_> = candidates
			.iter()
			.map(|candidate| scope.spawn(move || probe_one(candidate)))
			.collect();
		handles
			.into_iter()
			.zip(candidates)
			.map(|(handle, candidate)| {
				handle.join().unwrap_or_else(|_| ScanResult {
					host: candidate.host.clone(),
					suggested_name: candidate.suggested_name.clone(),
					source: candidate.source.to_owned(),
					reachable: false,
					os: None,
					tools: BTreeMap::new(),
					added: false,
					error: Some("probe panicked".to_owned()),
				})
			})
			.collect()
	})
}

fn probe_one(candidate: &ScanCandidate) -> ScanResult {
	let url = format!("ssh://{}", candidate.host);

	let remote = match Remote::new(&candidate.suggested_name, &url, None, Vec::new()) {
		Ok(remote) => remote,
		Err(error) => {
			return ScanResult {
				host: candidate.host.clone(),
				suggested_name: candidate.suggested_name.clone(),
				source: candidate.source.to_owned(),
				reachable: false,
				os: None,
				tools: BTreeMap::new(),
				added: false,
				error: Some(error.to_string()),
			};
		}
	};
	match probe_ssh(
		&remote,
		SCAN_SSH_CONNECT_TIMEOUT_SECS,
		SCAN_PROBE_TIMEOUT,
		false,
	) {
		Ok(probe) => ScanResult {
			host: candidate.host.clone(),
			suggested_name: candidate.suggested_name.clone(),
			source: candidate.source.to_owned(),
			reachable: true,
			os: probe.os,
			tools: probe.tools,
			added: false,
			error: None,
		},
		Err(error) => ScanResult {
			host: candidate.host.clone(),
			suggested_name: candidate.suggested_name.clone(),
			source: candidate.source.to_owned(),
			reachable: false,
			os: None,
			tools: BTreeMap::new(),
			added: false,
			error: Some(error.to_string()),
		},
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tailscale_status_parses_online_desktop_peers_and_skips_offline_and_mobile() {
		let fixture = r#"{
			"Self": {
				"HostName": "workstation",
				"DNSName": "workstation.tail1234.ts.net.",
				"OS": "linux",
				"Online": true
			},
			"Peer": {
				"node-mac": {
					"HostName": "MacBook-Pro",
					"DNSName": "macbookpro.tail1234.ts.net.",
					"OS": "macOS",
					"Online": true
				},
				"node-offline": {
					"HostName": "old-mac",
					"DNSName": "old-mac.tail1234.ts.net.",
					"OS": "macOS",
					"Online": false
				},
				"node-iphone": {
					"HostName": "localhost",
					"DNSName": "iphone.tail1234.ts.net.",
					"OS": "iOS",
					"Online": true
				},
				"node-android": {
					"HostName": "seeker",
					"DNSName": "seeker.tail1234.ts.net.",
					"OS": "android",
					"Online": true
				},
				"node-linux-no-dns": {
					"HostName": "BuildBox",
					"DNSName": "",
					"OS": "linux",
					"Online": true
				}
			}
		}"#;

		let candidates = parse_tailscale_status(fixture);
		assert_eq!(candidates.len(), 2, "{candidates:?}");
		assert_eq!(candidates[0].host, "BuildBox");
		assert_eq!(candidates[0].suggested_name, "buildbox");
		assert_eq!(candidates[1].host, "macbookpro.tail1234.ts.net");
		assert_eq!(candidates[1].suggested_name, "macbookpro");
	}

	#[test]
	fn ssh_config_parses_concrete_hosts_and_skips_wildcards_comments_and_other_directives() {
		let fixture = r"
# Global settings
Host *
  ServerAliveInterval 60

Host macbookpro studio-2
  HostName 100.64.0.10
  User dev

host=mini01 # inline comment
  Port 2222

Host *.internal !bastion web-? -badhost
  User ops

HostName ignored.example.com
";

		let candidates = parse_ssh_config(fixture);
		let hosts: Vec<&str> = candidates.iter().map(|c| c.host.as_str()).collect();
		assert_eq!(hosts, ["macbookpro", "studio-2", "mini01"]);
		assert_eq!(candidates[0].suggested_name, "macbookpro");
		assert_eq!(candidates[1].suggested_name, "studio-2");
		assert_eq!(candidates[2].suggested_name, "mini01");
	}

	#[test]
	fn merge_candidates_deduplicates_case_insensitively() {
		let ssh = vec![ScanCandidate {
			suggested_name: "macbookpro".to_owned(),
			host: "macbookpro".to_owned(),
			source: "ssh_config",
		}];
		let ts = vec![
			ScanCandidate {
				suggested_name: "macbookpro".to_owned(),
				host: "MacBookPro".to_owned(),
				source: "tailscale",
			},
			ScanCandidate {
				suggested_name: "mini01".to_owned(),
				host: "mini01.tail.ts.net".to_owned(),
				source: "tailscale",
			},
		];
		let merged = merge_candidates(ts, ssh);
		assert_eq!(merged.len(), 2);
		assert_eq!(merged[0].source, "ssh_config");
		assert_eq!(merged[1].host, "mini01.tail.ts.net");
	}
}
