//! Analytics installed the way an app outside this repository installs it:
//! a `[services.analytics]` table in `leptoskit.toml` and a dependency on
//! `leptoskit_analytics` in the server's `Cargo.toml`, with nothing from this
//! workspace's examples. The table points at this checkout through `path`,
//! so the test runs offline, against the code it tests rather than the
//! published crate.

// `leptoskit dev` is driven, and stopped, as a Unix process group.
#![cfg(unix)]

pub mod support;

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Output;
use std::time::Duration;

use support::Scratch;
use support::dev::DevSession;

/// Where the test asks the app's server to record an event and read it back.
const ROUTE: &str = "/acceptance/analytics";

/// What the test adds to the generated server: the route's handler. It
/// records an event with the server's client, waits until the service has
/// stored it, and reads it back through the service's `ops` operations, the
/// same calls the product analytics guide shows.
const ROUND_TRIP: &str = r#"
/// Records an event and reads it back from the analytics service.
async fn analytics_round_trip() -> String {
	use leptoskit_analytics::client::server::Analytics;
	use leptoskit_analytics::query::DateRange;
	use leptoskit_analytics::query::EventsQuery;
	use leptoskit_analytics::query::Query;
	use leptoskit_analytics::query::QueryResult;
	use leptoskit_analytics::service::query::Run;

	let Some(analytics) = Analytics::from_env() else {
		return "LEPTOSKIT_SERVICE_ANALYTICS_URL isn't set".to_owned();
	};
	let person = format!(
		"person-{}",
		std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map_or(0, |since| since.as_nanos())
	);
	analytics.capture(
		&person,
		"installed_analytics",
		leptoskit_analytics::props! { "from" => "outside" },
	);

	if let Err(error) = analytics.flush().await {
		return format!("the event wasn't stored: {error}");
	}

	// A stored event reaches reads within moments, not necessarily at once.
	for _ in 0..100 {
		let question = Query::Events(EventsQuery {
			range: DateRange::last_days(2),
			event: Some("installed_analytics".to_owned()),
			filters: Vec::new(),
			columns: Vec::new(),
			limit: 50,
			cursor: None,
		});
		let answer = match leptoskit::rpc::client::call_as_app(Run { query: question }).await {
			Ok(answer) => answer,
			Err(error) => return format!("the query failed: {error}"),
		};
		let QueryResult::Events(page) = answer.result else {
			return "the service answered with another kind of result".to_owned();
		};

		if let Some(event) = page.events.iter().find(|event| event.distinct_id == person) {
			return format!(
				"read back {} for {} with {}",
				event.name, event.distinct_id, event.properties
			);
		}

		leptoskit::server::tokio::time::sleep(std::time::Duration::from_millis(100)).await;
	}

	format!("{person}'s event never came back")
}
"#;

fn repository() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR"))
		.join("../..")
		.canonicalize()
		.expect("the repository")
}

fn leptoskit(directory: &Path, args: &[&str]) -> Output {
	Command::new(env!("CARGO_BIN_EXE_leptoskit"))
		.args(args)
		.current_dir(directory)
		.output()
		.expect("run leptoskit")
}

/// Replaces the one `from` in the file at `path` with `to`.
fn edit(path: &Path, from: &str, to: &str) {
	let text = std::fs::read_to_string(path).expect("read a generated file");
	assert_eq!(
		text.matches(from).count(),
		1,
		"{} should hold `{from}` once:\n{text}",
		path.display()
	);
	std::fs::write(path, text.replacen(from, to, 1)).expect("write a generated file");
}

/// Generates an app, adds analytics to it as the product analytics guide
/// says, and runs `leptoskit dev`: the service builds from its `path`, gets
/// a database of its own, and starts beside the app, whose server records an
/// event with `client::server::Analytics` and reads it back with
/// `service::query::Run`, signed as the app.
#[test]
#[ignore = "builds a generated app, its Wasm client, and the analytics service; run by \
            setup/scripts/project-acceptance.sh"]
fn an_app_installs_analytics_records_an_event_and_reads_it_back() {
	let scratch = Scratch::new("analytics-install");
	let sdk = repository();
	let created = leptoskit(
		&scratch.path,
		&[
			"new",
			"notes",
			"--sdk-path",
			sdk.to_str().expect("UTF-8 path"),
		],
	);
	assert!(
		created.status.success(),
		"{}",
		String::from_utf8_lossy(&created.stderr)
	);
	let project = scratch.path.join("notes");
	let analytics = format!(
		"{:?}",
		sdk.join("crates/leptoskit_analytics").display().to_string()
	);

	// The service, built from this checkout instead of crates.io. The app
	// targets only the web: with phones in `app.platforms`, `leptoskit dev`
	// builds their guests after the app server starts, and doesn't take
	// SIGTERM until they're built.
	let config = project.join(leptoskit_config::CONFIG_FILE);
	let text = std::fs::read_to_string(&config).expect("read leptoskit.toml");
	let platforms = text.find("platforms = [").expect("app.platforms");
	let end = platforms
		+ text[platforms..]
			.find(']')
			.expect("the end of app.platforms")
		+ 1;
	std::fs::write(
		&config,
		format!(
			"{}platforms = [\"web\"]{}\n[services.analytics]\npath = {analytics}\n",
			&text[..platforms],
			&text[end..]
		),
	)
	.expect("write leptoskit.toml");
	// The server's client and the service's read operations.
	edit(
		&project.join("Cargo.toml"),
		"[dependencies]\n",
		&format!(
			"[dependencies]\nleptoskit_analytics = {{ path = {analytics}, features = \
			 [\"server-client\", \"ops\"] }}\n"
		),
	);
	let main = project.join("src/main.rs");
	edit(
		&main,
		".merge(readiness.routes());",
		&format!(
			".merge(readiness.routes())\n\t\t.route({ROUTE:?}, \
			 leptoskit::server::axum::routing::get(analytics_round_trip));"
		),
	);
	let source = std::fs::read_to_string(&main).expect("read src/main.rs");
	std::fs::write(&main, format!("{source}{ROUND_TRIP}")).expect("write src/main.rs");

	// The repository's lock file pins the versions it tests with. Cargo
	// prunes it to this app's packages the first time it runs: that happens
	// now, so `leptoskit dev` doesn't see the lock file change under its first
	// build and rebuild while the test talks to it.
	std::fs::copy(sdk.join("Cargo.lock"), project.join("Cargo.lock")).expect("copy Cargo.lock");
	let metadata = Command::new(env!("CARGO"))
		.args(["metadata", "--format-version", "1"])
		.current_dir(&project)
		.output()
		.expect("run cargo metadata");
	assert!(
		metadata.status.success(),
		"{}",
		String::from_utf8_lossy(&metadata.stderr)
	);

	let port = std::net::TcpListener::bind("127.0.0.1:0")
		.and_then(|listener| listener.local_addr())
		.expect("a free port")
		.port()
		.to_string();
	let mut command = Command::new(env!("CARGO_BIN_EXE_leptoskit"));
	command.current_dir(&project).args([
		"dev",
		"--platform",
		"web",
		"--port",
		&port,
		"--no-secrets",
	]);

	// Share the other generated projects' build of leptoskit when the
	// acceptance script names a target directory for them.
	if let Some(target) = std::env::var_os("LEPTOSKIT_E2E_TARGET_DIR") {
		command.env("CARGO_TARGET_DIR", target);
	}

	let mut dev = DevSession::from_command(command);
	dev.ready(Duration::from_mins(40));
	let response = support::dev::get(&port, ROUTE);
	assert!(
		response.contains("read back installed_analytics for person-")
			&& response.contains(r#""from":"outside""#),
		"{response}\n\n`leptoskit dev` printed:\n{}",
		dev.printed()
	);
	dev.stop();
}
