//! A server that reports its panics to the service on a real port. It has a
//! program of its own, because a panic hook is the whole program's.

#![cfg(not(target_arch = "wasm32"))]

use leptoskit_analytics::client::server::Analytics;
use leptoskit_analytics::client::server::Config;
use leptoskit_analytics::service;
use leptoskit_analytics::service::IngestConfig;
use leptoskit_db::Read as _;
use leptoskit_db::Statement;
use leptoskit_db::Value;
use leptoskit_rpc as rpc;
use rpc::server::Anonymous;
use rpc::server::ServiceCallers;

const TOKEN: &str = "app-token";

fn pay(payee: &str) -> Result<(), String> {
	Err(format!("cannot pay {payee}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_s_panics_are_reported_without_what_they_said() {
	let db = leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await;
	let (router, _live) = service::routes_with(
		db.clone(),
		None,
		IngestConfig::default(),
		ServiceCallers::new(Anonymous).caller(TOKEN, rpc::server::APP_CALLER),
	);
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let url = format!("http://{}", listener.local_addr().unwrap());

	// Panics that happen before the service answers wait for it.
	let analytics = Analytics::new(&url, Some(TOKEN.into()), Config::default());
	analytics.report_panics("1.2.0");

	for payee in ["SECRET-PAYEE", "SECRET-OTHER"] {
		let panicked = tokio::spawn(async move { pay(payee).unwrap() }).await;
		assert!(panicked.unwrap_err().is_panic());
	}

	tokio::spawn(async move {
		leptoskit_axum::axum::serve(listener, router).await.unwrap();
	});
	analytics.flush().await.unwrap();

	let sql = "SELECT \"server\", \"kind\", \"culprit\", \"first_version\", \"times\", \
	           \"report\" FROM \"crash_issues\" JOIN \"crash_reports\" ON \"issue_id\" = \
	           \"crash_issues\".\"id\"";
	let rows = db.fetch(Statement::new(sql, Vec::new())).await.unwrap();
	assert_eq!(rows.len(), 1, "both panics are one report: {rows:?}");
	let [server, kind, culprit, version, times, report] = rows[0].as_slice() else {
		panic!("six columns");
	};
	assert_eq!(*server, Value::Int(1));
	assert_eq!(*kind, Value::Text("panic".into()));
	assert_eq!(*version, Value::Text("1.2.0".into()));
	assert_eq!(*times, Value::Int(2));
	assert!(
		matches!(culprit, Value::Text(culprit) if culprit.contains("tests/panics.rs:")),
		"{culprit:?}"
	);
	let Value::Text(report) = report else {
		panic!("a report is text");
	};
	assert!(!report.contains("SECRET"), "{report}");
}
