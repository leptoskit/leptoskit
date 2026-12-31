//! `lk crashes`: the crashes the app's analytics service collected, in the
//! terminal. The admin's Crashes page shows the same.
//!
//! It asks the service as the app's server does, with its private URL and
//! its token: from the variables the server has, or else from the
//! `leptoskit dev` running in this project, which leaves them in
//! [`DEV_FILE`].

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use clap::Subcommand;
use clap::ValueEnum;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;

use crate::services::env;

/// The service that collects crashes.
const SERVICE: &str = "analytics";

/// Where `leptoskit dev` leaves the variables that reach its services. Only
/// the person who runs it can read it. Ctrl-C ends that command before it
/// could remove the file, so an old one stays until the next run. Its token
/// opens nothing: each run makes new ones, and the services stop with it.
pub(crate) const DEV_FILE: &str = ".leptoskit/services.json";

/// How many crashes a list shows.
const LISTED: u32 = 50;

/// How many of a crash's reports are counted and read.
const REPORTS: u32 = 5;

/// Subcommands under `leptoskit crashes`.
#[derive(Debug, Subcommand)]
pub enum CrashesCommand {
	/// Lists crashes, the one that happened last first.
	List {
		/// Which ones.
		#[arg(long, value_enum, default_value_t)]
		status: Status,
		/// Print JSON instead of human-readable text.
		#[arg(long)]
		json: bool,
	},
	/// Shows one crash: where it was, its stack, and its newest reports.
	Show {
		/// The crash's id, as the list prints it.
		id: Uuid,
		/// Print JSON instead of human-readable text.
		#[arg(long)]
		json: bool,
	},
	/// Marks a crash fixed. It opens again if this version, or a newer one,
	/// crashes the same way.
	// `--version` names the fix here, so the `--version` flag that
	// `propagate_version` adds must step aside.
	#[command(disable_version_flag = true)]
	Resolve {
		id: Uuid,
		/// The version with the fix, such as 1.4.0.
		#[arg(long)]
		version: String,
	},
	/// Keeps counting a crash, and leaves it out of the open ones.
	Ignore { id: Uuid },
	/// Puts a resolved or ignored crash back with the open ones.
	Reopen { id: Uuid },
	/// Deletes a crash and its reports for good.
	Delete { id: Uuid },
}

/// Which crashes to list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Status {
	#[default]
	Open,
	Resolved,
	Ignored,
	All,
}

/// Runs `command`, listing the open crashes without one.
pub fn run(command: Option<CrashesCommand>) -> Result<()> {
	let service = Service::find(&std::env::current_dir()?)?;
	let command = command.unwrap_or(CrashesCommand::List {
		status: Status::Open,
		json: false,
	});
	let text = match command {
		CrashesCommand::List { status, json } => {
			let crashes = service.list(status)?;

			if json {
				serde_json::to_string_pretty(&crashes)?
			} else {
				list_text(&crashes, status)
			}
		}
		CrashesCommand::Show { id, json } => {
			let crash = service.show(id)?;

			if json {
				serde_json::to_string_pretty(&crash)?
			} else {
				show_text(&crash)
			}
		}
		CrashesCommand::Resolve { id, version } => {
			service.mark(id, "resolved", Some(&version))?;
			format!("Resolved in {version}.")
		}
		CrashesCommand::Ignore { id } => {
			service.mark(id, "ignored", None)?;
			"Ignored.".to_owned()
		}
		CrashesCommand::Reopen { id } => {
			service.mark(id, "open", None)?;
			"Open again.".to_owned()
		}
		CrashesCommand::Delete { id } => {
			service.call("delete_crash", &json!({ "id": id }))?;
			"Deleted.".to_owned()
		}
	};

	anstream::println!("{}", text.trim_end());
	Ok(())
}

/// The MCP tool: the open crashes, or the one with `id`, as the command
/// prints them.
pub(crate) fn tool(start: &Path, arguments: &Value) -> Result<String> {
	let service = Service::find(start)?;

	if let Some(id) = arguments.get("id").and_then(Value::as_str) {
		let id = id.parse().context("`id` isn't a crash's id")?;
		return Ok(show_text(&service.show(id)?));
	}

	let status = match arguments.get("status").and_then(Value::as_str) {
		Some(status) => Status::from_str(status, true)
			.map_err(|_| anyhow::anyhow!("`status` is open, resolved, ignored, or all"))?,
		None => Status::Open,
	};
	Ok(list_text(&service.list(status)?, status))
}

/// Crashes with the same cause, as the service answers them.
#[derive(Debug, Serialize, Deserialize)]
struct Crash {
	id: Uuid,
	server: bool,
	error: String,
	culprit: String,
	status: String,
	first_seen: String,
	last_seen: String,
	first_version: String,
	last_version: String,
	sessions: i64,
	times: i64,
	resolved_version: Option<String>,
	reopened_at: Option<String>,
}

/// One crash with its newest reports.
#[derive(Debug, Serialize, Deserialize)]
struct Detail {
	issue: Crash,
	reports: Vec<Report>,
}

/// When a report's crash happened, and the report itself, which
/// `leptoskit_analytics::crash::Report` describes.
#[derive(Debug, Serialize, Deserialize)]
struct Report {
	at: String,
	report: Value,
}

/// The analytics service of an app that runs.
struct Service {
	url: String,
	token: String,
}

impl Service {
	fn find(start: &Path) -> Result<Self> {
		let names = [env::url(SERVICE), env::token(SERVICE)];
		let from_env = names.clone().map(|name| std::env::var(name).ok());
		let [url, token] = if from_env.iter().all(Option::is_some) {
			from_env
		} else {
			let dev: BTreeMap<String, String> = start
				.ancestors()
				.find_map(|folder| std::fs::read(folder.join(DEV_FILE)).ok())
				.and_then(|file| serde_json::from_slice(&file).ok())
				.unwrap_or_default();
			names.clone().map(|name| dev.get(&name).cloned())
		};

		url.zip(token)
			.map(|(url, token)| Self { url, token })
			.with_context(|| {
				format!(
					"no analytics service to ask. Run `leptoskit dev` in an app with \
					 [services.analytics], or set {} and {} to the ones the app's server has",
					names[0], names[1]
				)
			})
	}

	fn list(&self, status: Status) -> Result<Vec<Crash>> {
		let status = match status {
			Status::Open => Some("open"),
			Status::Resolved => Some("resolved"),
			Status::Ignored => Some("ignored"),
			Status::All => None,
		};
		let crashes = self.call(
			"crash_issues",
			&json!({ "status": status, "limit": LISTED, "offset": 0 }),
		)?;
		serde_json::from_value(crashes).context("the service answered with something else")
	}

	fn show(&self, id: Uuid) -> Result<Detail> {
		let crash = self.call("crash_issue", &json!({ "id": id, "limit": REPORTS }))?;
		serde_json::from_value::<Option<Detail>>(crash)
			.context("the service answered with something else")?
			.with_context(|| format!("no crash has the id {id}"))
	}

	fn mark(&self, id: Uuid, status: &str, version: Option<&str>) -> Result<()> {
		let arguments = json!({ "id": id, "status": status, "version": version });
		self.call("set_crash_status", &arguments).map(drop)
	}

	/// Runs one of the service's operations as the app.
	fn call(&self, operation: &str, arguments: &Value) -> Result<Value> {
		let agent: ureq::Agent = ureq::Agent::config_builder()
			.http_status_as_error(false)
			.timeout_global(Some(std::time::Duration::from_secs(30)))
			.build()
			.into();
		let url = format!(
			"{}/_leptoskit/services/{SERVICE}/api/{operation}",
			self.url.trim_end_matches('/')
		);
		let mut response = agent
			.post(&url)
			.header("authorization", format!("Bearer {}", self.token))
			.send_json(arguments)
			.with_context(|| {
				format!(
					"the analytics service at {} didn't answer; is the app running?",
					self.url
				)
			})?;
		let body = response.body_mut().read_to_string()?;

		if response.status().is_success() {
			return serde_json::from_str(&body).context("the service answered with something else");
		}

		anyhow::bail!("the analytics service refused: {}", refusal(&body));
	}
}

/// What a refused operation's answer says, without the kind of error in
/// front: `ServerError|a sentence`, or `Invalid|{"message":"a sentence"}`.
fn refusal(body: &str) -> String {
	let text = body.split_once('|').map_or(body, |(_, text)| text).trim();

	serde_json::from_str::<Value>(text)
		.ok()
		.and_then(|error| error["message"].as_str().map(str::to_owned))
		.unwrap_or_else(|| text.to_owned())
}

/// Leaves the variables that reach this run's services in [`DEV_FILE`], in
/// place of an earlier run's. Without any, there is no file.
pub(crate) fn note_services(root: &Path, variables: &[(String, String)]) -> Result<()> {
	let path = root.join(DEV_FILE);

	match std::fs::remove_file(&path) {
		Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
			return Err(error).with_context(|| format!("could not remove {}", path.display()));
		}
		_ => {}
	}

	if variables.is_empty() {
		return Ok(());
	}

	let variables: BTreeMap<&str, &str> = variables
		.iter()
		.map(|(name, value)| (name.as_str(), value.as_str()))
		.collect();
	let mut options = std::fs::OpenOptions::new();
	options.write(true).create_new(true);

	#[cfg(unix)]
	std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);

	std::fs::create_dir_all(root.join(".leptoskit"))
		.and_then(|()| options.open(&path))
		.and_then(|mut file| file.write_all(&serde_json::to_vec_pretty(&variables)?))
		.with_context(|| format!("could not write {}", path.display()))
}

/// `src/budget.rs:12`, or the kind of error when no report says where.
fn title(crash: &Crash) -> &str {
	if crash.culprit.is_empty() {
		&crash.error
	} else {
		&crash.culprit
	}
}

fn count(count: i64, thing: &str) -> String {
	format!("{count} {thing}{}", if count == 1 { "" } else { "s" })
}

fn list_text(crashes: &[Crash], status: Status) -> String {
	let mut text = String::new();

	if crashes.is_empty() {
		return match status {
			Status::Open => "No open crashes.",
			Status::Resolved => "No resolved crashes.",
			Status::Ignored => "No ignored crashes.",
			Status::All => "No crashes.",
		}
		.to_owned();
	}

	for crash in crashes {
		let _ = writeln!(text, "{}  {}", crash.id, title(crash));
		let _ = writeln!(
			text,
			"  {} on the {} · {} · {} · last {} in {}{}",
			crash.error,
			if crash.server { "server" } else { "client" },
			count(crash.sessions, "visit"),
			count(crash.times, "time"),
			crash.last_seen,
			crash.last_version,
			match (crash.status.as_str(), &crash.reopened_at) {
				("open", Some(_)) => " · came back".to_owned(),
				("open", None) => String::new(),
				(status, _) => format!(" · {status}"),
			}
		);
	}

	if crashes.len() == LISTED as usize {
		let _ = writeln!(text, "Only the last {LISTED} are listed.");
	}

	text
}

fn show_text(detail: &Detail) -> String {
	let crash = &detail.issue;
	let mut text = format!(
		"{}\n{} on the {} · {} · {} · {}\n",
		title(crash),
		crash.error,
		if crash.server { "server" } else { "client" },
		crash.status,
		count(crash.sessions, "visit"),
		count(crash.times, "time"),
	);
	let _ = writeln!(
		text,
		"first {} in {}, last {} in {}",
		crash.first_seen, crash.first_version, crash.last_seen, crash.last_version
	);

	if let Some(version) = &crash.resolved_version {
		let _ = writeln!(text, "fixed in {version}");
	}

	if let Some(at) = &crash.reopened_at {
		let _ = writeln!(text, "came back {at}");
	}

	let frames = detail
		.reports
		.first()
		.and_then(|report| report.report["frames"].as_array())
		.filter(|frames| !frames.is_empty());

	if let Some(frames) = frames {
		text.push_str("\nstack, innermost first\n");

		for frame in frames {
			let name = frame["symbol"]
				.as_str()
				.map_or_else(|| format!("function {}", frame["function"]), str::to_owned);
			let _ = writeln!(text, "  {name}{}", place(&frame["place"]));
		}
	}

	text.push_str("\nnewest reports\n");

	for Report { at, report } in &detail.reports {
		let _ = write!(text, "  {at}");

		for field in ["version", "platform", "os", "route"] {
			if let Some(value) = report[field].as_str() {
				let _ = write!(text, " · {value}");
			}
		}

		text.push('\n');
	}

	text
}

/// `  src/budget.rs:12`. A Wasm function's place is its module.
fn place(place: &Value) -> String {
	match (place["file"].as_str(), place["line"].as_u64()) {
		(Some(file), Some(line)) if line > 0 => format!("  {file}:{line}"),
		(Some(file), _) => format!("  {file}"),
		_ => String::new(),
	}
}

#[cfg(test)]
mod tests {
	use clap::Parser as _;

	use super::*;
	use crate::cli::Cli;
	use crate::cli::Command;

	#[test]
	fn resolving_takes_the_version_with_the_fix() {
		let id = Uuid::from_u128(7);
		let id_text = id.to_string();
		let resolve = ["lk", "crashes", "resolve", &id_text];
		let cli = Cli::try_parse_from(resolve.into_iter().chain(["--version", "1.4.1"])).unwrap();
		assert!(
			matches!(
				&cli.command,
				Command::Crashes {
					command: Some(CrashesCommand::Resolve { id: parsed, version }),
				} if *parsed == id && version == "1.4.1"
			),
			"{:?}",
			cli.command
		);
		assert!(Cli::try_parse_from(resolve).is_err());
	}

	#[test]
	fn a_refusal_is_shown_as_its_sentence() {
		for body in [
			"ServerError|sign in",
			r#"Invalid|{"message":"sign in"}"#,
			"sign in\n",
		] {
			assert_eq!(refusal(body), "sign in");
		}
	}

	fn detail() -> Detail {
		serde_json::from_value(json!({
			"issue": {
				"id": "00000000-0000-0000-0000-000000000007",
				"server": false, "kind": "error", "error": "RuntimeError",
				"culprit": "src/budget.rs:12", "status": "open",
				"first_seen": "2026-12-01T10:00:00Z", "last_seen": "2026-12-02T10:00:00Z",
				"first_version": "1.3.0", "last_version": "1.4.0",
				"sessions": 1, "times": 3, "resolved_version": null, "resolved_at": null,
				"reopened_at": "2026-12-02T10:00:00Z"
			},
			"reports": [{
				"at": "2026-12-02T10:00:00Z",
				"report": {
					"version": "1.4.0", "platform": "web", "os": null, "route": "/budgets/:budget",
					"frames": [
						{ "symbol": "app::budget::save", "function": 812,
							"place": { "file": "app_bg.wasm", "line": 0, "column": 63 } },
						{ "symbol": null, "function": 9, "place": null },
						{ "symbol": "real", "function": null,
							"place": { "file": "app.js", "line": 3, "column": 1 } }
					]
				}
			}]
		}))
		.unwrap()
	}

	#[test]
	fn a_crash_is_shown_with_its_stack() {
		insta::assert_snapshot!(show_text(&detail()));
	}

	#[test]
	fn crashes_are_listed_with_their_ids() {
		insta::assert_snapshot!(list_text(&[detail().issue], Status::Open));
		assert_eq!(list_text(&[], Status::Resolved), "No resolved crashes.");
	}

	#[test]
	fn a_dev_session_s_services_are_found() {
		let project = tempfile::tempdir().unwrap();
		let inside = project.path().join("src");
		std::fs::create_dir(&inside).unwrap();
		let variables = [
			(env::url(SERVICE), "http://127.0.0.1:4000".to_owned()),
			(env::token(SERVICE), "secret".to_owned()),
		];

		for _rebuild in 0..2 {
			note_services(project.path(), &variables).unwrap();
			let service = Service::find(&inside).unwrap();
			assert_eq!(
				(service.url.as_str(), service.token.as_str()),
				("http://127.0.0.1:4000", "secret")
			);
		}

		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt as _;

			let file = std::fs::metadata(project.path().join(DEV_FILE)).unwrap();
			assert_eq!(file.permissions().mode() & 0o777, 0o600);
		}

		note_services(project.path(), &[]).unwrap();
		assert!(Service::find(&inside).is_err());
	}
}
