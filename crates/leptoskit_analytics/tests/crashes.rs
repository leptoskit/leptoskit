//! Crash reports on a real port: what's refused, what one crash is, the
//! limits that hold when the sender is hostile, and deletion.

#![cfg(not(target_arch = "wasm32"))]

#[cfg(feature = "postgres")]
#[allow(dead_code, reason = "these tests use part of what it offers")]
#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;

use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use chrono::TimeDelta;
use leptoskit_analytics::crash::ErrorName;
use leptoskit_analytics::crash::Few;
use leptoskit_analytics::crash::Frame;
use leptoskit_analytics::crash::Id;
use leptoskit_analytics::crash::Kind;
use leptoskit_analytics::crash::Place;
use leptoskit_analytics::crash::Platform;
use leptoskit_analytics::crash::Report;
use leptoskit_analytics::crash::Reports;
use leptoskit_analytics::crash::Route;
use leptoskit_analytics::crash::SourceFile;
use leptoskit_analytics::crash::Symbol;
use leptoskit_analytics::crash::Version;
use leptoskit_analytics::service;
use leptoskit_analytics::service::IngestConfig;
use leptoskit_analytics::service::Rate;
use leptoskit_analytics::service::crash_names::MAX_BUILDS;
use leptoskit_analytics::service::crash_store::Config;
use leptoskit_analytics::service::crash_store::Crashes;
use leptoskit_analytics::service::crash_store::Stored;
use leptoskit_analytics::service::crashes;
use leptoskit_analytics::service::crashes::CrashIssueView;
use leptoskit_analytics::service::crashes::CrashStatus;
use leptoskit_db::Db;
use leptoskit_db::Read as _;
use leptoskit_db::Statement;
use leptoskit_rpc as rpc;
use rpc::server::Anonymous;
use rpc::server::ServiceCallers;
use serde_json::Value as Json;
use serde_json::json;

const TOKEN: &str = "app-token";
const PREFIX: &str = "/_leptoskit/services/analytics";

struct Service {
	address: std::net::SocketAddr,
	db: Db,
}

impl Service {
	async fn start(config: Config) -> Self {
		let db = leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await;
		Self::on(db, config).await
	}

	async fn on(db: Db, config: Config) -> Self {
		let (router, _live) = service::routes_with(
			db.clone(),
			None,
			IngestConfig {
				crashes: config,
				..IngestConfig::default()
			},
			ServiceCallers::new(Anonymous).caller(TOKEN, rpc::server::APP_CALLER),
		);
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let address = listener.local_addr().unwrap();
		tokio::spawn(async move {
			leptoskit_axum::axum::serve(listener, router).await.unwrap();
		});
		Self { address, db }
	}

	/// Sends `body` as anyone could, or as the app's server with its token.
	async fn send(&self, body: impl Into<reqwest::Body>, token: Option<&str>) -> (u16, String) {
		self.post("v1/crashes", body, token).await
	}

	async fn post(
		&self,
		path: &str,
		body: impl Into<reqwest::Body>,
		token: Option<&str>,
	) -> (u16, String) {
		let mut request = reqwest::Client::new()
			.post(format!("http://{}{PREFIX}/{path}", self.address))
			.body(body);

		if let Some(token) = token {
			request = request.bearer_auth(token);
		}

		let response = request.send().await.unwrap();
		(response.status().as_u16(), response.text().await.unwrap())
	}

	/// Sends reports as a visitor, and answers what they came to.
	async fn report(&self, reports: Vec<Report>) -> Stored {
		let (status, answer) = self.send(body(reports), None).await;
		assert_eq!(status, 200, "{answer}");
		serde_json::from_str(&answer).unwrap()
	}

	async fn as_app<O: rpc::Operation>(&self, operation: O) -> rpc::Result<O::Output> {
		let app = rpc::server::APP_CALLER.to_owned();
		let identity = rpc::server::Identity::anonymous().with_caller(app);
		rpc::server::call_as(&self.db, identity, None, operation).await
	}

	async fn issues(&self) -> Vec<CrashIssueView> {
		self.as_app(crashes::CrashIssues {
			status: None,
			limit: 100,
			offset: 0,
		})
		.await
		.unwrap()
	}

	async fn count(&self, table: &str) -> i64 {
		let rows = self
			.db
			.fetch(Statement::new(
				format!("SELECT COUNT(*) FROM \"{table}\""),
				Vec::new(),
			))
			.await
			.unwrap();

		match rows[0][0] {
			leptoskit_db::Value::Int(count) => count,
			ref other => panic!("{other:?} isn't a count"),
		}
	}
}

fn id() -> Id {
	static NEXT: AtomicU32 = AtomicU32::new(1);
	let mut id = [0; 16];
	id[..4].copy_from_slice(&NEXT.fetch_add(1, Ordering::Relaxed).to_be_bytes());
	Id(id)
}

fn body(reports: Vec<Report>) -> String {
	Reports {
		reports: Few::first(reports),
	}
	.to_json()
}

/// A panic at `src/budget.rs`, on `line`, in a new visit.
fn panic_at(line: u32) -> Report {
	Report {
		id: id(),
		session: id(),
		ago: 0,
		kind: Kind::Panic,
		error: ErrorName::new("panic").unwrap(),
		place: Some(Place {
			file: SourceFile::new("src/budget.rs").unwrap(),
			line,
			column: 9,
		}),
		frames: Few::first([]),
		version: Version::new("1.0.0").unwrap(),
		build: None,
		platform: Platform::Web,
		os: Version::new("17.5"),
		route: Route::new("/budgets/:budget"),
		times: 1,
	}
}

/// [`panic_at`] in a new visit to `version`.
fn panic_in(version: &str) -> Report {
	Report {
		version: Version::new(version).unwrap(),
		..panic_at(7)
	}
}

fn frame(symbol: &str) -> Frame {
	Frame {
		symbol: Symbol::simplified(symbol),
		function: Some(12),
		place: None,
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_client_writes_is_what_the_app_reads() {
	let service = Service::start(Config::default()).await;
	let report = Report {
		frames: Few::first([frame("<app::Budget as app::Save>::save")]),
		times: 3,
		..panic_at(7)
	};
	let written: Json = serde_json::from_str(&report.to_json()).unwrap();
	assert_eq!(
		serde_json::from_value::<Report>(written.clone()).unwrap(),
		report
	);

	assert_eq!(service.report(vec![report.clone()]).await.stored, 1);
	assert_eq!(
		service.report(vec![report]).await.duplicates,
		1,
		"a report sent again is stored once"
	);

	let issues = service.issues().await;
	assert_eq!(issues.len(), 1);
	let issue = &issues[0];
	assert_eq!(
		(issue.culprit.as_str(), issue.sessions, issue.times),
		("src/budget.rs:7", 1, 3)
	);
	assert_eq!((issue.status, issue.server), (CrashStatus::Open, false));

	let detail = service
		.as_app(crashes::CrashIssue {
			id: issue.id,
			limit: 10,
		})
		.await
		.unwrap()
		.unwrap();
	assert_eq!(detail.reports.len(), 1);
	assert_eq!(detail.reports[0].report, written);
}

/// Every way to put words in a report is refused whole, and nothing of it is
/// stored or repeated in the answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_report_with_anything_else_in_it_is_refused() {
	let service = Service::start(Config::default()).await;
	let report: Json = serde_json::from_str(&panic_at(7).to_json()).unwrap();
	let with = |path: &str, value: Json| {
		let mut report = report.clone();

		match path.split_once('.') {
			Some((outer, inner)) => report[outer][inner] = value,
			None => report[path] = value,
		}

		json!({ "reports": [report] }).to_string()
	};
	let secret = "paid SECRET-PAYEE";

	for (what, body) in [
		("a message", with("message", json!(secret))),
		("a nested message", with("place.message", json!(secret))),
		("a message as the error", with("error", json!(secret))),
		("a message as the file", with("place.file", json!(secret))),
		("markup", with("error", json!("<b>SECRET-PAYEE</b>"))),
		("an address", with("route", json!("/pay?to=SECRET-PAYEE"))),
		(
			"a home folder",
			with("place.file", json!("/home/SECRET-PAYEE/a.rs")),
		),
		("a message as the version", with("version", json!(secret))),
		("a message as the visit", with("session", json!(secret))),
		("a kind there isn't", with("kind", json!(secret))),
		("a negative count", with("times", json!(-1))),
		("a number as text", with("times", json!(secret))),
		(
			"a frame with a message",
			with("frames", json!([{ "message": secret }])),
		),
		(
			"too many frames",
			with("frames", json!(vec![json!({}); 33])),
		),
		(
			"too many reports",
			json!({ "reports": vec![&report; 17] }).to_string(),
		),
		(
			"a note beside the reports",
			json!({ "reports": [report], "note": secret }).to_string(),
		),
		("no JSON", secret.to_owned()),
	] {
		let (status, answer) = service.send(body, None).await;
		assert_eq!(status, 400, "{what}: {answer}");
		assert!(!answer.contains("SECRET-PAYEE"), "{what}: {answer}");
	}

	let (status, _) = service.send("x".repeat(64 * 1024 + 1), None).await;
	assert_eq!(status, 413, "a request that's too large");
	assert_eq!(service.count("crash_reports").await, 0);
	assert_eq!(service.count("crash_issues").await, 0);
}

/// An event named as other libraries name a crash carries its message, so
/// the way in for events doesn't take it.
#[tokio::test(flavor = "multi_thread")]
async fn a_crash_sent_as_an_event_is_refused() {
	let service = Service::start(Config::default()).await;
	let answer: Json = reqwest::Client::new()
		.post(format!("http://{}{PREFIX}/api/capture", service.address))
		.json(&json!({ "batch": [{
			"event": "$exception",
			"distinct_id": "visitor-1",
			"properties": { "$exception_message": "paid SECRET-PAYEE" },
		}] }))
		.send()
		.await
		.unwrap()
		.json()
		.await
		.unwrap();
	assert_eq!(answer["refused"][0]["reason"], "crash_reports_only");
	assert_eq!(service.count("events").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_mistake_is_one_issue() {
	let service = Service::start(Config::default()).await;
	let in_save = |line, generic: &str| Report {
		frames: Few::first([
			frame("core::panicking::panic"),
			frame(&format!("app::budget::save::<{generic}>")),
			frame("leptoskit_reactive::run"),
		]),
		..panic_at(line)
	};

	let mut again = panic_at(7);
	let first = panic_at(7);
	again.session = first.session;
	service
		.report(vec![
			first,
			again,
			panic_at(7),
			panic_at(8),
			in_save(20, "u8"),
			in_save(31, "u16"),
		])
		.await;

	let mut counts: Vec<(String, i64, i64)> = service
		.issues()
		.await
		.into_iter()
		.map(|issue| (issue.culprit, issue.sessions, issue.times))
		.collect();
	counts.sort();
	assert_eq!(
		counts,
		[
			// One function, whichever line of it and whichever types.
			("src/budget.rs:20".to_owned(), 2, 2),
			// Three times in two visits.
			("src/budget.rs:7".to_owned(), 2, 3),
			("src/budget.rs:8".to_owned(), 1, 1),
		]
	);
}

fn resolve(id: uuid::Uuid, version: &str) -> crashes::SetCrashStatus {
	crashes::SetCrashStatus {
		id,
		status: CrashStatus::Resolved,
		version: Some(version.to_owned()),
	}
}

/// The first report claims a version there never was, as anyone can.
async fn a_fixed_crash_opens_again_in_the_version_with_the_fix(service: &Service) {
	service.report(vec![panic_in("99999.0.0")]).await;
	let id = service.issues().await[0].id;
	service.as_app(resolve(id, "1.10.0")).await.unwrap();

	let old = vec![panic_in("1.9.0"), panic_in("1.8.0")];
	service.report(old).await;
	let issue = service.issues().await.remove(0);
	assert_eq!(
		(issue.status, issue.sessions, issue.last_version.as_str()),
		(CrashStatus::Resolved, 3, "99999.0.0"),
		"the versions without the fix still crash"
	);

	service.report(vec![panic_in("1.10.0")]).await;
	let issue = service.issues().await.remove(0);
	assert_eq!(issue.status, CrashStatus::Open, "the fix didn't fix it");
	assert!(issue.reopened_at.is_some());

	service.as_app(resolve(id, "1.11.0")).await.unwrap();
	service.report(vec![panic_in("1.12.0")]).await;
	let status = service.issues().await[0].status;
	assert_eq!(status, CrashStatus::Open, "a newer version has it");

	for version in [None, Some("the next one".to_owned())] {
		let vague = crashes::SetCrashStatus {
			id,
			status: CrashStatus::Resolved,
			version,
		};
		assert!(service.as_app(vague).await.is_err());
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_opens_a_fixed_crash_again() {
	let service = Service::start(Config::default()).await;
	a_fixed_crash_opens_again_in_the_version_with_the_fix(&service).await;
}

async fn an_ignored_crash_stays_ignored_until_deleted(service: &Service) {
	service.report(vec![panic_in("1.0.0")]).await;
	let id = service.issues().await[0].id;
	let ignore = crashes::SetCrashStatus {
		id,
		status: CrashStatus::Ignored,
		version: None,
	};
	service.as_app(ignore).await.unwrap();
	service.report(vec![panic_in("3.0.0")]).await;
	assert_eq!(service.issues().await[0].status, CrashStatus::Ignored);

	service.as_app(crashes::DeleteCrash { id }).await.unwrap();
	assert_eq!(service.count("crash_issues").await, 0);
	assert_eq!(service.count("crash_reports").await, 0);
	let gone = service.as_app(resolve(id, "1.0.0")).await;
	assert!(gone.is_err(), "there's nothing to resolve");
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_keeps_an_ignored_crash_ignored() {
	let service = Service::start(Config::default()).await;
	an_ignored_crash_stays_ignored_until_deleted(&service).await;
}

#[cfg(feature = "postgres")]
#[tokio::test(flavor = "multi_thread")]
async fn postgres_groups_limits_and_deletes_like_sqlite() {
	let Some(cluster) = postgres::PostgresCluster::start() else {
		return;
	};
	let db = Db::connect(&cluster.database()).await.unwrap();
	db.migrate(service::POSTGRES_MIGRATIONS).await.unwrap();
	let service = Service::on(db.clone(), Config::default()).await;
	a_fixed_crash_opens_again_in_the_version_with_the_fix(&service).await;
	an_ignored_crash_stays_ignored_until_deleted(&service).await;
	all_reports_together_have_a_ceiling(db.clone()).await;
	Crashes::start(db.clone(), Config::default())
		.prune(leptoskit_db::now() + TimeDelta::days(91))
		.await
		.unwrap();
	a_build_s_names_name_its_functions(&service).await;
	Crashes::start(db.clone(), Config::default())
		.prune(leptoskit_db::now() + TimeDelta::days(91))
		.await
		.unwrap();

	let config = Config {
		max_issues: 1,
		..Config::default()
	};
	let service = Service::on(db.clone(), config).await;
	service.report(vec![panic_at(1)]).await;
	service.report(vec![panic_at(2)]).await;
	assert_eq!(service.issues().await[0].culprit, "src/budget.rs:2");
	let later = leptoskit_db::now() + TimeDelta::days(91);
	Crashes::start(db, config).prune(later).await.unwrap();
	assert_eq!(service.count("crash_issues").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_noisy_sender_is_limited_and_the_server_s_own_crashes_are_not() {
	let few = Rate {
		per_second: 0.000_1,
		burst: 3.0,
	};
	let service = Service::start(Config {
		everyone: few,
		..Config::default()
	})
	.await;
	let stored = service.report((1..=5).map(panic_at).collect()).await;
	assert_eq!((stored.stored, stored.rate_limited), (3, 2));

	let (status, _) = service.send(body(vec![panic_at(9)]), None).await;
	assert_eq!(status, 429);

	let on_server = Report {
		platform: Platform::Server,
		..panic_at(7)
	};
	let (status, answer) = service.send(body(vec![on_server.clone()]), None).await;
	assert_eq!(status, 403, "nobody else speaks for the server: {answer}");
	let (status, answer) = service.send(body(vec![on_server]), Some(TOKEN)).await;
	assert_eq!(status, 200, "{answer}");
	assert!(service.issues().await.iter().any(|issue| issue.server));
}

#[tokio::test(flavor = "multi_thread")]
async fn made_up_crashes_run_out_and_known_ones_still_count() {
	let service = Service::start(Config {
		new_issues: Rate {
			per_second: 0.000_1,
			burst: 2.0,
		},
		..Config::default()
	})
	.await;
	let stored = service.report((1..=4).map(panic_at).collect()).await;
	assert_eq!((stored.stored, stored.rate_limited), (2, 2));

	let stored = service.report(vec![panic_at(1)]).await;
	assert_eq!(stored.stored, 1, "a crash seen before isn't new");
}

/// When the tables are full, the crash that the fewest visits met makes way,
/// and never one of the server's.
#[tokio::test(flavor = "multi_thread")]
async fn the_tables_have_a_ceiling() {
	let service = Service::start(Config {
		max_issues: 3,
		max_reports: 2,
		..Config::default()
	})
	.await;
	let on_server = Report {
		platform: Platform::Server,
		..panic_at(100)
	};
	service.send(body(vec![on_server]), Some(TOKEN)).await;
	service.report((0..5).map(|_| panic_at(1)).collect()).await;
	assert_eq!(service.count("crash_reports").await, 1 + 2);

	service.report((2..=9).map(panic_at).collect()).await;
	let mut culprits: Vec<String> = service
		.issues()
		.await
		.into_iter()
		.map(|issue| format!("{} {}", issue.culprit, issue.sessions))
		.collect();
	culprits.sort();
	assert_eq!(
		culprits,
		[
			"src/budget.rs:1 5",
			"src/budget.rs:100 1",
			"src/budget.rs:9 1"
		]
	);
	assert_eq!(service.count("crash_reports").await, 1 + 2 + 1);
}

/// However many issues there are, their reports together have a ceiling. A
/// flood of one crash takes the room from itself, not from a rare one, and
/// not from the server's.
async fn all_reports_together_have_a_ceiling(db: Db) {
	let service = Service::on(
		db,
		Config {
			max_everyone_reports: 4,
			..Config::default()
		},
	)
	.await;
	let on_server = |line| Report {
		platform: Platform::Server,
		..panic_at(line)
	};
	service
		.send(body((1..=3).map(on_server).collect()), Some(TOKEN))
		.await;
	service.report(vec![panic_at(1), panic_at(2)]).await;
	service.report((0..9).map(|_| panic_at(3)).collect()).await;

	assert_eq!(service.count("crash_reports").await, 3 + 4);
	let mut kept = Vec::new();

	for issue in service.issues().await {
		let id = issue.id;
		let detail = service.as_app(crashes::CrashIssue { id, limit: 100 }).await;
		let reports = detail.unwrap().unwrap().reports.len();
		kept.push((issue.server, issue.culprit, issue.times, reports));
	}

	kept.sort();
	let line = |line| format!("src/budget.rs:{line}");
	assert_eq!(
		kept,
		[
			(false, line(1), 1, 1),
			(false, line(2), 1, 1),
			(false, line(3), 9, 2),
			(true, line(1), 1, 1),
			(true, line(2), 1, 1),
			(true, line(3), 1, 1),
		]
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_has_a_ceiling_for_all_reports_together() {
	let db = leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await;
	all_reports_together_have_a_ceiling(db).await;
}

/// What [`Config`] says a database can fill up to.
#[test]
fn the_largest_report_is_the_size_the_ceiling_counts_on() {
	let place = || Place {
		file: SourceFile::new(format!("{}.rs", "f".repeat(157))).unwrap(),
		line: u32::MAX,
		column: u32::MAX,
	};
	let frames = (0..32).map(|_| Frame {
		symbol: Symbol::simplified(&"s".repeat(160)),
		function: Some(u32::MAX),
		place: Some(place()),
	});
	let largest = Report {
		ago: u32::MAX,
		error: ErrorName::new("e".repeat(64)).unwrap(),
		place: Some(place()),
		frames: Few::first(frames),
		times: u32::MAX,
		build: Some(id()),
		..panic_at(1)
	};
	assert!(largest.frames.iter().all(|frame| frame.symbol.is_some()));
	let bytes = largest.to_json().len();
	assert!((13_000..=14_336).contains(&bytes), "{bytes} bytes");
}

#[tokio::test(flavor = "multi_thread")]
async fn crashes_are_deleted_ninety_days_after_they_happened() {
	let db = leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await;
	let crashes = Crashes::start(
		db.clone(),
		Config {
			new_issues: Rate {
				per_second: 0.000_1,
				burst: 2.0,
			},
			..Config::default()
		},
	);
	let service = Service::on(db, Config::default()).await;
	let now = leptoskit_db::now();
	let days = |days: i64| now + TimeDelta::days(days);

	// The first is a day older than it looks: it was sent late.
	let late = Report {
		ago: 24 * 60 * 60,
		..panic_at(1)
	};
	crashes
		.store(vec![late, panic_at(2), panic_at(3)], false, now)
		.await
		.unwrap();
	crashes
		.store(vec![panic_at(2)], false, days(10))
		.await
		.unwrap();
	assert_eq!(service.count("crash_reports").await, 3);

	crashes.prune(days(88)).await.unwrap();
	assert_eq!(service.count("crash_issues").await, 2);

	crashes.prune(days(89)).await.unwrap();
	assert_eq!(
		service.count("crash_issues").await,
		1,
		"the late one is gone"
	);

	crashes.prune(days(90)).await.unwrap();
	assert_eq!(
		service.count("crash_reports").await,
		1,
		"the old report is gone"
	);
	assert_eq!(service.count("crash_issues").await, 1, "it happened since");

	crashes.prune(days(100)).await.unwrap();
	assert_eq!(service.count("crash_reports").await, 0);
	assert_eq!(service.count("crash_issues").await, 0);
	assert_eq!(
		service.count("ingestion_warnings").await,
		1,
		"the report over the limit was recorded, once"
	);
}

/// A `function-names` file, as `lk build` writes it.
fn names(build: Id, modules: &Json) -> Vec<u8> {
	let json = json!({ "build": build.to_string(), "modules": modules }).to_string();
	let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
	std::io::Write::write_all(&mut gzip, json.as_bytes()).unwrap();
	gzip.finish().unwrap()
}

/// An error in function `function` of `module`, as a release client of
/// `build` reports it. Safari leaves out the module.
fn error_in(build: Id, module: Option<&str>, function: u32) -> Report {
	Report {
		kind: Kind::Error,
		error: ErrorName::new("RuntimeError").unwrap(),
		place: None,
		frames: Few::first([Frame {
			symbol: None,
			function: Some(function),
			place: module.map(|module| Place {
				file: SourceFile::new(module).unwrap(),
				line: 0,
				column: 63,
			}),
		}]),
		build: Some(build),
		..panic_at(1)
	}
}

async fn a_build_s_names_name_its_functions(service: &Service) {
	let (old, new, split) = (id(), id(), id());
	let mut functions = vec![String::new(); 300];
	functions[299] = "app::budget::save::<u8>".into();
	let files = [
		names(
			old,
			&json!({ "app_bg.wasm": ["app::main", "app::budget::save"] }),
		),
		names(new, &json!({ "app_bg.wasm": functions })),
		names(
			split,
			&json!({ "app_bg.wasm": ["app::main"], "page.wasm": ["app::page"] }),
		),
	];

	let (status, _) = service
		.post("v1/crashes/names", files[0].clone(), None)
		.await;
	assert_eq!(status, 403, "a visitor can't name functions");
	let (status, _) = service.post("v1/crashes/names", "names", Some(TOKEN)).await;
	assert_eq!(status, 400);

	for file in files.iter().chain(&files) {
		let sent = service.post("v1/crashes/names", file.clone(), Some(TOKEN));
		assert_eq!(sent.await.0, 204, "sending them again is fine");
	}

	service
		.report(vec![
			// One function, wherever each build put it.
			error_in(old, Some("app_bg.wasm"), 1),
			error_in(old, None, 1),
			error_in(new, Some("app_bg.wasm"), 299),
			error_in(split, Some("page.wasm"), 0),
			// Which module, a build without names, and no such function.
			error_in(split, None, 0),
			error_in(id(), Some("app_bg.wasm"), 1),
			error_in(old, Some("app_bg.wasm"), 7),
		])
		.await;

	let mut culprits: Vec<(String, i64)> = service
		.issues()
		.await
		.into_iter()
		.map(|issue| (issue.culprit, issue.times))
		.collect();
	culprits.sort();
	assert_eq!(
		culprits,
		[
			(String::new(), 1),
			(String::new(), 1),
			(String::new(), 1),
			("app::budget::save".to_owned(), 3),
			("app::page".to_owned(), 1),
		]
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_names_a_build_s_functions() {
	let service = Service::start(Config::default()).await;
	a_build_s_names_name_its_functions(&service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_names_of_old_builds_are_replaced() {
	let service = Service::start(Config::default()).await;
	let builds: Vec<Id> = (0..=MAX_BUILDS).map(|_| id()).collect();

	for build in &builds {
		let file = names(*build, &json!({ "app_bg.wasm": ["app::main"] }));
		service.post("v1/crashes/names", file, Some(TOKEN)).await;
	}

	assert_eq!(service.count("crash_builds").await, i64::from(MAX_BUILDS));
	assert_eq!(service.count("crash_names").await, i64::from(MAX_BUILDS));
	service
		.report(vec![
			error_in(builds[0], None, 0),
			error_in(builds[1], None, 0),
		])
		.await;
	let named = |issue: &CrashIssueView| issue.culprit == "app::main";
	assert_eq!(
		service
			.issues()
			.await
			.iter()
			.filter(|issue| named(issue))
			.count(),
		1,
		"the oldest build's names are gone"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn crash_reports_can_be_turned_off() {
	let service = Service::start(Config {
		days: 0,
		..Config::default()
	})
	.await;
	let (status, _) = service.send(body(vec![panic_at(1)]), None).await;
	assert_eq!(status, 403);
	assert_eq!(service.count("crash_issues").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_app_reads_crashes() {
	let service = Service::start(Config::default()).await;
	let nobody = rpc::server::Identity::anonymous();
	let list = crashes::CrashIssues {
		status: None,
		limit: 1,
		offset: 0,
	};
	let answer = rpc::server::call_as(&service.db, nobody, None, list).await;
	assert!(
		matches!(answer, Err(rpc::Error::Forbidden(_))),
		"{answer:?}"
	);
}
