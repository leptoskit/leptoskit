//! Pause real handlers at body collection and at the final control-plane read.

use std::io::Write as _;
use std::num::NonZeroU16;
use std::time::Duration;

use leptoskit_analytics::service;
use leptoskit_analytics::service::managed;
use leptoskit_analytics::service::managed::Policy;
use leptoskit_analytics::wire;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::body::Body;
use leptoskit_axum::axum::http::Request;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::tower::ServiceExt as _;
use leptoskit_db::Db;
use leptoskit_rpc as rpc;
use rpc::server::Anonymous;
use rpc::server::ServiceCallers;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio::sync::watch;
use uuid::Uuid;

use super::PREFIX;
use super::TOKEN;
use super::rows;

fn enabled() -> Policy {
	Policy {
		project: Uuid::from_u128(1),
		owner: Uuid::from_u128(2),
		revision: 1,
		analytics: true,
		crashes: true,
		retention_days: NonZeroU16::new(90).unwrap(),
	}
}

struct Collector {
	router: Router,
	db: Db,
	control: Db,
	policy: watch::Sender<Option<Policy>>,
	writes: mpsc::UnboundedReceiver<()>,
}

impl Collector {
	async fn new(ack: service::Ack) -> Self {
		Self::with_config(service::IngestConfig {
			ack,
			..Default::default()
		})
		.await
	}

	async fn with_config(config: service::IngestConfig) -> Self {
		let db = leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await;
		Self::on(db, config).await
	}

	async fn on(db: Db, config: service::IngestConfig) -> Self {
		let control = Db::connect("sqlite::memory:").await.unwrap();
		let lock = control.clone();
		let (policy, current) = watch::channel(Some(enabled()));
		let (started, writes) = mpsc::unbounded_channel();
		let read = move || {
			let snapshot = *current.borrow();
			async move { snapshot.ok_or_else(|| rpc::Error::server("control plane offline")) }
		};
		let source = managed::Source::new(read.clone(), move || {
			let lock = lock.clone();
			let read = read.clone();
			let started = started.clone();
			async move {
				started.send(()).unwrap();
				let tx = lock.begin().await?;
				Ok((read().await?, tx))
			}
		});
		let (router, _) = managed::routes(
			db.clone(),
			None,
			config,
			ServiceCallers::new(Anonymous).caller(TOKEN, rpc::server::APP_CALLER),
			source,
		);
		Self {
			router,
			db,
			control,
			policy,
			writes,
		}
	}

	async fn writing(&mut self) {
		tokio::time::timeout(Duration::from_secs(10), self.writes.recv())
			.await
			.expect("the handler must reach the writer")
			.unwrap();
	}

	async fn assert_empty(&self) {
		for table in [
			"events",
			"contexts",
			"sessions",
			"event_definitions",
			"event_schemas",
			"ingestion_warnings",
			"ingest_ticks",
			"apm_windows",
			"crash_reports",
			"crash_issues",
			"crash_builds",
			"crash_names",
		] {
			assert!(
				rows(&self.db, &format!("SELECT * FROM {table}"))
					.await
					.is_empty(),
				"{table}"
			);
		}
		assert_eq!(managed::usage(&self.db).await.unwrap(), 0);
	}
}

fn uploads() -> Vec<(&'static str, Vec<u8>)> {
	let now = super::now_millis();
	let batch = wire::encode(&wire::Batch {
		sent_at: now,
		contexts: vec![super::context()],
		entries: vec![super::event("visit", now)],
	});
	let names = json!({"build": Uuid::from_u128(3), "modules":{"app.wasm":["app::open"]}});
	let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
	gzip.write_all(names.to_string().as_bytes()).unwrap();
	let reports = json!({"reports":[{
		"id":Uuid::from_u128(4), "session":Uuid::from_u128(5),
		"ago":0, "kind":"panic", "error":"panic", "frames":[], "version":"1.0", "platform":"web", "times":1
	}]});
	let schemas = json!({"schemas":[super::schema("opened", &[("plan", "String")])]});
	let capture = json!({"batch":[{"event":"opened", "distinct_id":"guest"}]});

	vec![
		("api/capture", capture.to_string().into_bytes()),
		("api/register_events", schemas.to_string().into_bytes()),
		("v1/batch", batch),
		(
			"otlp/v1/metrics",
			super::apm_export(1).to_string().into_bytes(),
		),
		("v1/crashes", reports.to_string().into_bytes()),
		("v1/crashes/names", gzip.finish().unwrap()),
	]
}

async fn post(router: Router, path: &str, body: Body) -> StatusCode {
	let request = Request::post(format!("{PREFIX}/{path}"))
		.header("content-type", "application/json")
		.header("authorization", format!("Bearer {TOKEN}"))
		.body(body)
		.unwrap();
	router.oneshot(request).await.unwrap().status()
}

#[tokio::test]
async fn managed_server_batch_reports_partial_admission_and_meters_only_new_events() {
	let collector = Collector::with_config(service::IngestConfig {
		per_distinct_id: None,
		..Default::default()
	})
	.await;

	let now = super::now_millis();
	// The same UUID costs admission on each attempt, but only one stored row.
	let mut entries = vec![super::event("visit", now); 2_000];
	let mut rejected = super::event("excess", now);
	rejected.context = 1;
	entries.push(rejected);
	entries.push(super::event("", now));

	let body = wire::encode(&wire::Batch {
		sent_at: now,
		contexts: vec![
			super::context(),
			vec![("$os".into(), wire::Value::Text("unused".into()))],
		],
		entries,
	});

	let request = Request::post(format!("{PREFIX}/v1/batch"))
		.header("authorization", format!("Bearer {TOKEN}"))
		.body(Body::from(body))
		.unwrap();
	let response = collector.router.oneshot(request).await.unwrap();
	assert_eq!(response.status(), StatusCode::OK);

	let bytes = leptoskit_axum::axum::body::to_bytes(response.into_body(), 4096)
		.await
		.unwrap();
	let result: service::CaptureResult = serde_json::from_slice(&bytes).unwrap();
	assert_eq!(
		(result.stored, result.duplicates, result.rate_limited),
		(1, 1_999, 1)
	);
	assert_eq!(result.refused.len(), 1);
	assert_eq!(result.refused[0].index, 2_001);

	assert_eq!(managed::usage(&collector.db).await.unwrap(), 1);
	assert_eq!(
		rows(&collector.db, "SELECT id FROM contexts").await.len(),
		1
	);
	let warnings = rows(
		&collector.db,
		"SELECT count FROM ingestion_warnings WHERE reason = 'rate_limited'",
	)
	.await;
	assert_eq!(warnings, vec![vec![leptoskit_db::Value::Int(1)]]);
}

#[tokio::test]
async fn collection_rechecks_every_body_before_admitting_it_to_storage() {
	let mut collector = Collector::new(service::Ack::Committed).await;

	for (path, bytes) in uploads() {
		let (reading, started) = oneshot::channel();
		let (resume, paused) = oneshot::channel();
		let body = Body::from_stream(futures::stream::once(async move {
			reading.send(()).unwrap();
			paused.await.unwrap();
			Ok::<_, std::convert::Infallible>(bytes)
		}));
		let request = tokio::spawn(post(collector.router.clone(), path, body));
		started.await.unwrap();
		collector.policy.send_replace(Some(Policy {
			revision: 3,
			..enabled()
		}));
		resume.send(()).unwrap();
		assert_eq!(request.await.unwrap(), StatusCode::FORBIDDEN, "{path}");
		assert!(collector.writes.try_recv().is_err(), "{path}");
		collector.policy.send_replace(Some(enabled()));
	}

	collector.assert_empty().await;
}

#[tokio::test]
async fn collection_rechecks_all_staged_writes_before_commit() {
	let mut collector = Collector::new(service::Ack::Committed).await;

	for (path, bytes) in uploads() {
		let blocker = collector.control.begin().await.unwrap();
		let request = tokio::spawn(post(collector.router.clone(), path, Body::from(bytes)));
		collector.writing().await;

		let changed = match path {
			"api/capture" => Some(Policy {
				analytics: false,
				..enabled()
			}),
			"api/register_events" => None,
			"v1/batch" => Some(Policy {
				revision: 3,
				..enabled()
			}),
			"otlp/v1/metrics" => Some(Policy {
				project: Uuid::from_u128(9),
				..enabled()
			}),
			"v1/crashes" => Some(Policy {
				owner: Uuid::from_u128(9),
				..enabled()
			}),
			"v1/crashes/names" => Some(Policy {
				crashes: false,
				..enabled()
			}),
			_ => unreachable!(),
		};

		collector.policy.send_replace(changed);
		blocker.rollback().await.unwrap();
		assert!(!request.await.unwrap().is_success(), "{path}");
		collector.assert_empty().await;
		collector.policy.send_replace(Some(enabled()));
	}

	for (path, bytes) in uploads() {
		assert!(
			post(collector.router.clone(), path, Body::from(bytes))
				.await
				.is_success(),
			"{path}"
		);
	}

	for table in [
		"events",
		"event_schemas",
		"apm_windows",
		"crash_reports",
		"crash_names",
	] {
		assert!(
			!rows(&collector.db, &format!("SELECT * FROM {table}"))
				.await
				.is_empty(),
			"{table}"
		);
	}

	assert_eq!(managed::usage(&collector.db).await.unwrap(), 2);
}

#[tokio::test]
async fn collection_queued_before_reactivation_cannot_share_a_fresh_commit() {
	let mut collector = Collector::new(service::Ack::Queued).await;
	let blocker = collector.control.begin().await.unwrap();
	let router = collector.router.clone();
	let send = |event: &str| {
		let batch = json!({"batch":[{"event":event, "distinct_id":"guest"}]});
		post(router.clone(), "api/capture", Body::from(batch.to_string()))
	};
	assert!(send("first").await.is_success());
	collector.writing().await;
	// A queued acknowledgement now waits for the previous transaction to
	// release its storage reservation. Admit this request under the old policy.
	let queued = send("queued");
	tokio::pin!(queued);
	assert!(futures::poll!(&mut queued).is_pending());
	collector.policy.send_replace(Some(Policy {
		analytics: false,
		revision: 2,
		..enabled()
	}));
	collector.policy.send_replace(Some(Policy {
		revision: 3,
		..enabled()
	}));
	let fresh = send("fresh");
	tokio::pin!(fresh);
	assert!(futures::poll!(&mut fresh).is_pending());
	blocker.rollback().await.unwrap();
	assert!(queued.await.is_success());
	assert!(fresh.await.is_success());

	// The stale queued batch, the new batch, then its live tick after commit.
	for _ in 0..3 {
		collector.writing().await;
	}

	assert_eq!(managed::usage(&collector.db).await.unwrap(), 1);
	let stored = rows(&collector.db, "SELECT name FROM events").await;
	assert_eq!(super::text(&stored[0][0]), "fresh");
}

async fn stored_bytes(db: &Db) -> u64 {
	let totals = rows(
		db,
		"SELECT usage_bytes FROM analytics_retention WHERE id = 1",
	)
	.await;
	let leptoskit_db::Value::Int(bytes) = totals[0][0] else {
		panic!("missing usage measurement");
	};
	u64::try_from(bytes).unwrap()
}

fn upload_status(path: &str) -> StatusCode {
	if path == "v1/crashes/names" {
		StatusCode::NO_CONTENT
	} else {
		StatusCode::OK
	}
}

async fn record_crash(full: &Collector, crashes: Vec<(&str, Vec<u8>)>) -> Uuid {
	use leptoskit_db::Column as _;
	let db = &full.db;

	for (path, body) in crashes {
		assert_eq!(
			post(full.router.clone(), path, Body::from(body)).await,
			upload_status(path),
			"{path}"
		);
	}

	assert_eq!(rows(db, "SELECT id FROM crash_reports").await.len(), 1);
	assert_eq!(rows(db, "SELECT * FROM crash_names").await.len(), 1);
	let issues = rows(db, "SELECT id FROM crash_issues").await;
	let id = Uuid::from_value(issues[0][0].clone()).unwrap();
	let status = json!({"id":id,"status":service::crashes::CrashStatus::Ignored});

	assert_eq!(
		post(
			full.router.clone(),
			"api/set_crash_status",
			Body::from(status.to_string())
		)
		.await,
		StatusCode::OK
	);
	assert_eq!(
		rows(db, "SELECT id FROM crash_issues WHERE status = 'ignored'")
			.await
			.len(),
		1
	);
	id
}

async fn expire_usage(db: &Db, bytes: u64) {
	// Expire the rows while leaving the server's current clock after the cutoff.
	let now = leptoskit_db::now();
	let old = (now - chrono::TimeDelta::days(8)).to_rfc3339();
	db.run_script(&format!(
		"UPDATE events SET received_at = '{old}';
		UPDATE contexts SET first_seen = '{old}';
		UPDATE apm_windows SET received_at = '{old}';
		UPDATE ingestion_warnings SET \"at\" = '{old}';"
	))
	.await
	.unwrap();
	assert_eq!(
		managed::prune(db, now, NonZeroU16::new(7).unwrap())
			.await
			.unwrap(),
		3
	);
	let retained = stored_bytes(db).await;
	assert!(retained > 0 && retained < bytes);
	for table in [
		"events",
		"sessions",
		"contexts",
		"apm_windows",
		"ingestion_warnings",
	] {
		assert!(
			rows(db, &format!("SELECT * FROM {table}")).await.is_empty(),
			"{table}"
		);
	}
	assert_eq!(rows(db, "SELECT id FROM crash_reports").await.len(), 1);

	assert_eq!(managed::usage(db).await.unwrap(), 3);
}

async fn assert_usage_full(full: &Collector, usage: &[(&str, Vec<u8>)]) {
	for (path, body) in usage {
		let request = Request::post(format!("{PREFIX}/{path}"))
			.header("content-type", "application/json")
			.header("authorization", format!("Bearer {TOKEN}"))
			.body(Body::from(body.clone()))
			.unwrap();
		let response = full.router.clone().oneshot(request).await.unwrap();
		assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS, "{path}");
		let message = leptoskit_axum::axum::body::to_bytes(response.into_body(), 4096)
			.await
			.unwrap();
		assert!(
			String::from_utf8_lossy(&message).contains("storage allowance"),
			"{path}"
		);
	}

	assert_eq!(managed::usage(&full.db).await.unwrap(), 3);
	assert_eq!(
		rows(&full.db, "SELECT id FROM ingestion_warnings")
			.await
			.len(),
		1
	);
}

async fn fill_project(db: &Db, usage: &[(&str, Vec<u8>)]) -> u64 {
	let collector = Collector::on(db.clone(), service::IngestConfig::default()).await;
	let mut bytes = 0;

	for (path, body) in usage {
		assert_eq!(
			post(collector.router.clone(), path, Body::from(body.clone())).await,
			StatusCode::OK,
			"{path}"
		);
		let next = stored_bytes(db).await;
		assert!(next > bytes, "{path}");
		bytes = next;
	}

	drop(collector);

	assert_eq!(rows(db, "SELECT id FROM ingestion_warnings").await.len(), 1);
	bytes
}

async fn storage_allowance(db: Db) {
	// Fill a real project, then restart at exactly its current allowance.
	let mixed = json!({"batch":[
		{"event":"opened", "distinct_id":"guest"},
		{"event":"", "distinct_id":"guest"}
	]})
	.to_string();
	let mut usage = uploads();
	let crashes = usage.split_off(4);
	usage.push(("api/capture", mixed.into_bytes()));
	let bytes = fill_project(&db, &usage).await;
	let config = service::IngestConfig {
		managed_usage_storage_bytes: bytes,
		..Default::default()
	};
	let full = Collector::on(db.clone(), config).await;
	assert_usage_full(&full, &usage).await;

	let id = record_crash(&full, crashes).await;
	assert_eq!(stored_bytes(&db).await, bytes);
	expire_usage(&db, bytes).await;

	for (path, body) in usage {
		assert_eq!(
			post(full.router.clone(), path, Body::from(body)).await,
			upload_status(path),
			"{path}"
		);
	}

	assert_eq!(stored_bytes(&db).await, bytes);
	assert_eq!(managed::usage(&db).await.unwrap(), 6);
	assert_eq!(
		post(
			full.router.clone(),
			"api/delete_crash",
			Body::from(json!({"id":id}).to_string())
		)
		.await,
		StatusCode::OK
	);
	assert!(rows(&db, "SELECT id FROM crash_reports").await.is_empty());
	assert_eq!(stored_bytes(&db).await, bytes);
}

#[tokio::test]
async fn sqlite_managed_storage_allowance() {
	storage_allowance(leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await).await;
}

#[cfg(feature = "postgres")]
#[tokio::test]
#[ignore = "requires LEPTOSKIT_ANALYTICS_TEST_POSTGRES pointing to an empty private test database"]
async fn postgres_managed_storage_allowance() {
	let url = std::env::var("LEPTOSKIT_ANALYTICS_TEST_POSTGRES").expect("private Postgres URL");
	let db = Db::connect(&url).await.unwrap();
	db.migrate(service::POSTGRES_MIGRATIONS).await.unwrap();
	storage_allowance(db).await;
}

#[tokio::test]
async fn sqlite_self_hosted_ignores_zero_managed_storage_allowance() {
	self_hosted(leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await).await;
}

#[cfg(feature = "postgres")]
#[tokio::test]
#[ignore = "requires LEPTOSKIT_ANALYTICS_TEST_POSTGRES pointing to an empty private test database"]
async fn postgres_self_hosted_ignores_zero_managed_storage_allowance() {
	let url = std::env::var("LEPTOSKIT_ANALYTICS_TEST_POSTGRES").expect("private Postgres URL");
	let db = Db::connect(&url).await.unwrap();
	db.migrate(service::POSTGRES_MIGRATIONS).await.unwrap();
	self_hosted(db).await;
}

async fn self_hosted(db: Db) {
	let (router, _) = service::routes_with(
		db.clone(),
		None,
		service::IngestConfig {
			managed_usage_storage_bytes: 0,
			..Default::default()
		},
		ServiceCallers::new(Anonymous).caller(TOKEN, rpc::server::APP_CALLER),
	);

	for (path, body) in uploads() {
		assert_eq!(
			post(router.clone(), path, Body::from(body)).await,
			upload_status(path),
			"{path}"
		);
	}

	assert_eq!(managed::usage(&db).await.unwrap(), 2);
	assert_eq!(
		rows(&db, "SELECT usage_bytes FROM analytics_retention").await,
		vec![vec![leptoskit_db::Value::Null]]
	);
}
