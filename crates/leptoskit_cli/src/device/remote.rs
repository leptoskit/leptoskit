//! The `leptoskit device remote` subcommands: `add`, `list`, `remove`, `check`,
//! and `scan`.

use anyhow::Result;
use anyhow::bail;
use clap::Subcommand;
use leptoskit_testing::control::remote::REMOTE_DISCOVERY_TIMEOUT;
use leptoskit_testing::control::remote::RemoteCheck;
use leptoskit_testing::control::remote::check as check_remote;
use serde::Serialize;

use super::config;
use super::scan;

/// Subcommands under `leptoskit device remote`.
#[derive(Debug, Subcommand)]
pub enum RemoteCommand {
	/// Registers a remote machine in `$XDG_CONFIG_HOME/leptoskit/devices.toml`.
	Add {
		/// Short remote name (`[a-z0-9][a-z0-9_-]*`).
		name: String,
		/// Remote URL (`ssh://[user@]host[:port]` or `adb://host[:port]`).
		url: String,
		/// Appium endpoint listening on that machine (defaults to `http://127.0.0.1:4723`).
		#[arg(long)]
		appium: Option<String>,
		/// Extra directories to prepend to `PATH` on that machine (repeatable).
		#[arg(long)]
		path: Vec<String>,
	},
	/// Lists configured remotes.
	List {
		/// Print machine-readable JSON instead of a table.
		#[arg(long)]
		json: bool,
	},
	/// Removes a configured remote.
	Remove {
		/// Name of the remote to remove.
		name: String,
	},
	/// Connects to one or all configured remotes and reports OS, tools, and device count.
	Check {
		/// Remote name; checks all configured remotes when omitted.
		name: Option<String>,
		/// Print machine-readable JSON instead of a table.
		#[arg(long)]
		json: bool,
	},
	/// Finds candidate SSH machines from Tailscale and `~/.ssh/config` and probes them.
	Scan {
		/// Register reachable candidates that have at least one device tool.
		#[arg(long)]
		add: bool,
		/// Print machine-readable JSON instead of a table.
		#[arg(long)]
		json: bool,
	},
}

/// Dispatches `leptoskit device remote <subcommand>`.
pub fn run(command: RemoteCommand) -> Result<()> {
	match command {
		RemoteCommand::Add {
			name,
			url,
			appium,
			path,
		} => run_add(&name, &url, appium.as_deref(), path),
		RemoteCommand::List { json } => run_list(json),
		RemoteCommand::Remove { name } => run_remove(&name),
		RemoteCommand::Check { name, json } => run_check(name.as_deref(), json),
		RemoteCommand::Scan { add, json } => run_scan(add, json),
	}
}

fn run_add(name: &str, url: &str, appium: Option<&str>, path: Vec<String>) -> Result<()> {
	let config_path = config::default_path()?;
	let added = config::add_remote_to(&config_path, name, url, appium, path)?;
	println!(
		"added remote {:?} ({}) in {}",
		added.name,
		added.url(),
		config_path.display()
	);
	Ok(())
}

#[derive(Serialize)]
struct RemoteListRow {
	name: String,
	url: String,
	appium: String,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	path: Vec<String>,
}

fn run_list(json: bool) -> Result<()> {
	let remotes = config::load_remotes()?;

	if json {
		let rows: Vec<RemoteListRow> = remotes
			.into_iter()
			.map(|remote| RemoteListRow {
				name: remote.name.clone(),
				url: remote.url(),
				appium: remote.appium,
				path: remote.path,
			})
			.collect();
		println!("{}", serde_json::to_string_pretty(&rows)?);

		return Ok(());
	}

	if remotes.is_empty() {
		println!(
			"no remotes configured; add one with `{} device remote add <name> <url>`",
			crate::cli::invoked_name()
		);

		return Ok(());
	}

	println!("{:<16} {:<30} APPIUM", "NAME", "URL");

	for remote in remotes {
		println!("{:<16} {:<30} {}", remote.name, remote.url(), remote.appium);
	}

	Ok(())
}

fn run_remove(name: &str) -> Result<()> {
	let Some(config_path) = config::optional_default_path() else {
		bail!(
			"unknown remote {name:?}; run `{} device remote list` to see configured remotes",
			crate::cli::invoked_name()
		);
	};
	let removed = config::remove_remote_from(&config_path, name)?;
	println!("removed remote {:?} ({})", name, removed.url);
	Ok(())
}

fn run_check(name: Option<&str>, json: bool) -> Result<()> {
	let configured = config::load_remotes()?;

	let targets = match name {
		Some(name) => config::select_remotes(&configured, &[name.to_owned()])?,
		None => configured,
	};

	if targets.is_empty() {
		if json {
			println!("[]");
		} else {
			println!(
				"no remotes configured; add one with `{} device remote add <name> <url>`",
				crate::cli::invoked_name()
			);
		}

		return Ok(());
	}

	let checks: Vec<RemoteCheck> = std::thread::scope(|scope| {
		let handles: Vec<_> = targets
			.iter()
			.map(|remote| scope.spawn(move || check_remote(remote, REMOTE_DISCOVERY_TIMEOUT)))
			.collect();
		handles
			.into_iter()
			.zip(&targets)
			.map(|(handle, remote)| {
				handle.join().unwrap_or_else(|_| RemoteCheck {
					name: remote.name.clone(),
					url: remote.url(),
					reachable: false,
					os: None,
					tools: std::collections::BTreeMap::new(),
					device_count: 0,
					error: Some("check panicked".to_owned()),
				})
			})
			.collect()
	});

	if json {
		println!("{}", serde_json::to_string_pretty(&checks)?);
	} else {
		for item in &checks {
			print_check_item(item);
		}
	}

	if checks.iter().any(|item| !item.reachable) {
		std::process::exit(1);
	}

	Ok(())
}

fn print_check_item(item: &RemoteCheck) {
	if !item.reachable {
		println!(
			"{} ({}): unreachable — {}",
			item.name,
			item.url,
			item.error.as_deref().unwrap_or("unknown error")
		);

		return;
	}

	let os = item.os.as_deref().unwrap_or("unknown");
	println!(
		"{} ({}): reachable (os: {}, devices: {})",
		item.name, item.url, os, item.device_count
	);

	for (tool, resolved) in &item.tools {
		match resolved {
			Some(path) => println!("  {tool:<10} {path}"),
			None => println!("  {tool:<10} not found"),
		}
	}
}

fn run_scan(add: bool, json: bool) -> Result<()> {
	let candidates = scan::discover_candidates();

	if candidates.is_empty() {
		if json {
			println!("[]");
		} else {
			println!("no candidate hosts found in tailscale or ~/.ssh/config");
		}

		return Ok(());
	}

	let mut results = scan::probe_candidates(&candidates);

	if add && results.iter().any(scan::ScanResult::has_device_tool) {
		let config_path = config::default_path()?;

		for result in &mut results {
			if !result.has_device_tool() {
				continue;
			}

			let url = format!("ssh://{}", result.host);
			if config::add_remote_if_absent_to(
				&config_path,
				&result.suggested_name,
				&url,
				None,
				Vec::new(),
			)? {
				result.added = true;
			}
		}
	}

	if json {
		println!("{}", serde_json::to_string_pretty(&results)?);

		return Ok(());
	}

	println!("{:<32} {:<11} {:<10} DETAILS", "HOST", "SOURCE", "STATUS");

	for result in &results {
		let (status, details) = format_scan_status(result);
		println!(
			"{:<32} {:<11} {:<10} {}",
			result.host, result.source, status, details
		);
	}

	Ok(())
}

fn format_scan_status(result: &scan::ScanResult) -> (&'static str, String) {
	if !result.reachable {
		return (
			"unreachable",
			result
				.error
				.clone()
				.unwrap_or_else(|| "connection failed".to_owned()),
		);
	}

	let found_tools: Vec<&str> = result
		.tools
		.iter()
		.filter_map(|(name, path)| path.as_ref().map(|_| name.as_str()))
		.collect();
	let os = result.os.as_deref().unwrap_or("unknown");
	let tools_text = if found_tools.is_empty() {
		"no device tools".to_owned()
	} else {
		found_tools.join(", ")
	};
	let suffix = if result.added {
		format!(" [added as {:?}]", result.suggested_name)
	} else {
		String::new()
	};

	(
		"reachable",
		format!("os: {os}; tools: {tools_text}{suffix}"),
	)
}
