//! The service on a real port: binary and JSON batches, retries stored once,
//! refused entries named, contexts stored once, clock correction, gzip and
//! its limits, and a full queue answering `503`.

#![cfg(not(target_arch = "wasm32"))]

#[path = "service/managed_writes.rs"]
mod managed_writes;
#[cfg(feature = "postgres")]
#[allow(dead_code, reason = "these tests use part of what it offers")]
#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;

use std::io::Write as _;
use std::sync::atomic::AtomicU8;
use std::sync::atomic::Ordering;

use leptoskit_analytics::service;
use leptoskit_analytics::service::CaptureResult;
use leptoskit_analytics::service::IngestConfig;
use leptoskit_analytics::wire;
use leptoskit_analytics::wire::Batch;
use leptoskit_analytics::wire::Body;
use leptoskit_analytics::wire::Entry;
use leptoskit_analytics::wire::Value;
use leptoskit_db::Db;
use leptoskit_db::Read as _;
use leptoskit_db::Statement;
use leptoskit_rpc as rpc;
use rpc::server::Anonymous;
use rpc::server::ServiceCallers;
use serde_json::json;

const TOKEN: &str = "app-token";
const PREFIX: &str = "/_leptoskit/services/analytics";

struct Service {
	address: std::net::SocketAddr,
	db: Db,
}

async fn start(config: IngestConfig) -> Service {
	let db = leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await;
	start_with_db(db, config).await
}

async fn start_with_db(db: Db, config: IngestConfig) -> Service {
	let (router, _live) = service::routes_with(
		db.clone(),
		None,
		config,
		ServiceCallers::new(Anonymous).caller(TOKEN, rpc::server::APP_CALLER),
	);
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	tokio::spawn(async move {
		leptoskit_axum::axum::serve(listener, router).await.unwrap();
	});
	Service { address, db }
}

fn now_millis() -> i64 {
	leptoskit_db::now().timestamp_millis()
}

fn uuid_at(millis: i64) -> [u8; 16] {
	static NEXT: AtomicU8 = AtomicU8::new(1);
	wire::uuid_v7(millis, [NEXT.fetch_add(1, Ordering::Relaxed); 10])
}

fn event(name: &str, millis: i64) -> Entry {
	Entry {
		uuid: uuid_at(millis),
		distinct_id: "visitor-1".into(),
		session_id: Some([9; 16]),
		context: 0,
		body: Body::Event {
			name: name.into(),
			properties: vec![("$lk_route".into(), Value::Text("/".into()))],
		},
	}
}

fn context() -> wire::Properties {
	vec![
		("$lib".into(), Value::Text("leptoskit-web".into())),
		("$os".into(), Value::Text("iOS".into())),
	]
}

async fn send(
	service: &Service,
	body: Vec<u8>,
	encoding: Option<&str>,
	token: Option<&str>,
) -> (u16, String, Option<String>) {
	let mut request = reqwest::Client::new()
		.post(format!("http://{}{PREFIX}/v1/batch", service.address))
		.header("content-type", wire::CONTENT_TYPE)
		.body(body);

	if let Some(encoding) = encoding {
		request = request.header("content-encoding", encoding);
	}

	if let Some(token) = token {
		request = request.bearer_auth(token);
	}

	let response = request.send().await.unwrap();
	let retry_after = response
		.headers()
		.get("retry-after")
		.map(|value| value.to_str().unwrap().to_owned());
	(
		response.status().as_u16(),
		response.text().await.unwrap(),
		retry_after,
	)
}

async fn rows(db: &Db, sql: &str) -> Vec<Vec<leptoskit_db::Value>> {
	db.fetch(Statement {
		sql: sql.into(),
		args: Vec::new(),
	})
	.await
	.unwrap()
}

fn text(value: &leptoskit_db::Value) -> String {
	match value {
		leptoskit_db::Value::Text(text) => text.clone(),
		leptoskit_db::Value::Int(int) => int.to_string(),
		other => format!("{other:?}"),
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn a_binary_batch_is_stored_and_a_retry_is_stored_once() {
	let service = start(IngestConfig::default()).await;
	let now = now_millis();
	let batch = Batch {
		sent_at: now,
		contexts: vec![context()],
		entries: vec![
			event("$pageview", now - 2_000),
			event("signed_up", now - 1_000),
		],
	};
	let body = wire::encode(&batch);

	let (status, answer, _) = send(&service, body.clone(), None, None).await;
	assert_eq!(status, 200, "{answer}");
	let result: CaptureResult = serde_json::from_str(&answer).unwrap();
	assert_eq!((result.stored, result.duplicates), (2, 0));

	let (status, answer, _) = send(&service, body, None, None).await;
	assert_eq!(status, 200, "{answer}");
	let result: CaptureResult = serde_json::from_str(&answer).unwrap();
	assert_eq!(
		(result.stored, result.duplicates),
		(0, 2),
		"a retry is recognised"
	);

	let events = rows(
		&service.db,
		"SELECT name, distinct_id, properties, source FROM events ORDER BY name",
	)
	.await;
	let events: Vec<Vec<String>> = events
		.iter()
		.map(|row| row.iter().map(text).collect())
		.collect();
	assert_eq!(
		events,
		vec![
			vec!["$pageview", "visitor-1", r#"{"$pathname":"/"}"#, "1"],
			vec!["signed_up", "visitor-1", r#"{"$pathname":"/"}"#, "1"],
		]
	);

	let contexts = rows(&service.db, "SELECT properties FROM contexts").await;
	assert_eq!(contexts.len(), 1, "both events share one stored context");
	assert_eq!(
		text(&contexts[0][0]),
		r#"{"$lib":"leptoskit-web","$os":"iOS"}"#
	);

	let definitions = rows(
		&service.db,
		"SELECT name, volume FROM event_definitions ORDER BY name",
	)
	.await;
	let definitions: Vec<Vec<String>> = definitions
		.iter()
		.map(|row| row.iter().map(text).collect())
		.collect();
	assert_eq!(
		definitions,
		vec![vec!["$pageview", "1"], vec!["signed_up", "1"]],
		"the retry didn't count twice"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_entries_are_named_and_counted_while_the_rest_are_stored() {
	let service = start(IngestConfig::default()).await;
	let now = now_millis();
	let mut not_v7 = event("bad_uuid", now);
	not_v7.uuid = [0; 16];
	let mut no_name = event("", now);
	no_name.uuid = uuid_at(now);
	let batch = Batch {
		sent_at: now,
		contexts: vec![context()],
		entries: vec![event("fine", now), not_v7, no_name],
	};

	let (status, answer, _) = send(&service, wire::encode(&batch), None, None).await;
	assert_eq!(status, 200, "{answer}");
	let result: CaptureResult = serde_json::from_str(&answer).unwrap();
	assert_eq!(result.stored, 1);
	let refused: Vec<(u32, &str)> = result
		.refused
		.iter()
		.map(|refused| (refused.index, refused.reason.as_str()))
		.collect();
	assert_eq!(refused, vec![(1, "invalid_uuid"), (2, "invalid_name")]);

	let warnings = rows(&service.db, "SELECT reason, count FROM ingestion_warnings").await;
	let warnings: Vec<Vec<String>> = warnings
		.iter()
		.map(|row| row.iter().map(text).collect())
		.collect();
	assert_eq!(warnings, vec![vec!["invalid", "2"]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fast_clock_is_corrected_and_one_far_ahead_is_clamped() {
	let service = start(IngestConfig::default()).await;
	let now = now_millis();
	let hour = 3_600_000;
	// The client's clock is an hour fast: it recorded the event a minute
	// before sending, by its clock.
	let batch = Batch {
		sent_at: now + hour,
		contexts: vec![],
		entries: vec![
			event("late_clock", now + hour - 60_000),
			event("far_ahead", now + 30 * hour),
		],
	};
	let (status, answer, _) = send(&service, wire::encode(&batch), None, None).await;
	assert_eq!(status, 200, "{answer}");

	let stored = rows(
		&service.db,
		"SELECT name, timestamp, received_at FROM events ORDER BY name",
	)
	.await;
	let at = |value: &leptoskit_db::Value| {
		chrono::DateTime::parse_from_rfc3339(&text(value))
			.unwrap()
			.timestamp_millis()
	};
	let (far, late) = (&stored[0], &stored[1]);
	assert_eq!(text(&late[0]), "late_clock");
	let corrected = at(&late[1]);
	assert!(
		(corrected - (now - 60_000)).abs() < 5_000,
		"recorded about a minute ago, not an hour ahead: {corrected} vs {now}"
	);
	assert_eq!(text(&far[0]), "far_ahead");
	assert_eq!(at(&far[1]), at(&far[2]), "clamped to when it arrived");

	let warnings = rows(&service.db, "SELECT reason, count FROM ingestion_warnings").await;
	assert_eq!(text(&warnings[0][0]), "clock_clamped");
}

#[tokio::test(flavor = "multi_thread")]
async fn gzip_is_accepted_and_bombs_and_garbage_are_refused() {
	let service = start(IngestConfig::default()).await;
	let now = now_millis();
	let batch = Batch {
		sent_at: now,
		contexts: vec![context()],
		entries: vec![event("zipped", now)],
	};
	let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
	encoder.write_all(&wire::encode(&batch)).unwrap();
	let (status, answer, _) = send(&service, encoder.finish().unwrap(), Some("gzip"), None).await;
	assert_eq!(status, 200, "{answer}");

	// 32 MiB of zeros compresses to about 32 KiB.
	let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
	encoder.write_all(&vec![0; 32 << 20]).unwrap();
	let bomb = encoder.finish().unwrap();
	assert!(bomb.len() < 64 << 10);
	let (status, answer, _) = send(&service, bomb, Some("gzip"), None).await;
	assert_eq!(status, 413, "{answer}");

	let (status, answer, _) = send(&service, b"not a batch".to_vec(), None, None).await;
	assert_eq!(status, 400, "{answer}");
	assert!(answer.contains("not a leptoskit event batch"), "{answer}");

	let (status, ..) = send(&service, b"x".to_vec(), Some("br"), None).await;
	assert_eq!(status, 415);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_queue_answers_503_with_retry_after() {
	let service = start(IngestConfig {
		queue_rows: 1,
		..IngestConfig::default()
	})
	.await;
	let now = now_millis();
	let batch = Batch {
		sent_at: now,
		contexts: vec![],
		entries: vec![event("one", now), event("two", now)],
	};
	let (status, answer, retry_after) = send(&service, wire::encode(&batch), None, None).await;
	assert_eq!(status, 503, "{answer}");
	assert_eq!(retry_after.as_deref(), Some("1"));
	assert_eq!(rows(&service.db, "SELECT uuid FROM events").await.len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_s_batches_are_recorded_as_the_server_s() {
	let service = start(IngestConfig::default()).await;
	let now = now_millis();
	let batch = Batch {
		sent_at: now,
		contexts: vec![],
		entries: vec![event("from_the_server", now)],
	};
	let (status, answer, _) = send(&service, wire::encode(&batch), None, Some(TOKEN)).await;
	assert_eq!(status, 200, "{answer}");
	let stored = rows(&service.db, "SELECT source FROM events").await;
	assert_eq!(text(&stored[0][0]), "2");
}

#[tokio::test(flavor = "multi_thread")]
async fn json_capture_moves_device_properties_into_one_context() {
	let service = start(IngestConfig::default()).await;
	let event = |name: &str| {
		json!({
			"event": name,
			"distinct_id": "visitor-2",
			"properties": { "$os": "Android", "$lib": "curl", "plan": "pro" },
		})
	};
	let response = reqwest::Client::new()
		.post(format!("http://{}{PREFIX}/api/capture", service.address))
		.json(&json!({ "batch": [event("a"), event("b"), { "event": "", "distinct_id": "x" }] }))
		.send()
		.await
		.unwrap();
	assert_eq!(response.status(), 200);
	let result: CaptureResult = response.json().await.unwrap();
	assert_eq!(result.stored, 2);
	assert_eq!(result.refused.len(), 1);
	assert_eq!(result.refused[0].reason, "invalid_name");

	let stored = rows(
		&service.db,
		"SELECT properties, source FROM events ORDER BY name",
	)
	.await;
	assert_eq!(text(&stored[0][0]), r#"{"plan":"pro"}"#);
	assert_eq!(text(&stored[0][1]), "3");
	let contexts = rows(&service.db, "SELECT properties FROM contexts").await;
	assert_eq!(contexts.len(), 1);
	assert_eq!(text(&contexts[0][0]), r#"{"$lib":"curl","$os":"Android"}"#);
}

/// Sustained throughput on SQLite: 16 clients each sending 50 batches of
/// 100 events, every `200` meaning committed. Run with `--ignored` on a
/// release build; the figure goes in the design's status table.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a benchmark: run it on purpose, with --release"]
async fn throughput() {
	let file = std::env::temp_dir().join(format!("lk-analytics-bench-{}.db", std::process::id()));
	let url = format!("sqlite://{}?mode=rwc", file.display());
	let db = Db::connect(&url).await.unwrap();
	db.migrate(service::MIGRATIONS).await.unwrap();
	// It measures the writer, so it sends far faster per id than a person
	// could, without the per-id limit.
	let (router, _live) = service::routes(
		db.clone(),
		None,
		IngestConfig {
			per_distinct_id: None,
			..IngestConfig::default()
		},
	);
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	tokio::spawn(async move {
		leptoskit_axum::axum::serve(listener, router).await.unwrap();
	});

	let service = Service { address, db };
	let service = std::sync::Arc::new(service);

	let started = std::time::Instant::now();
	let mut clients = Vec::new();

	for client in 0..16_u8 {
		let service = std::sync::Arc::clone(&service);
		clients.push(tokio::spawn(async move {
			for batch in 0..50_u16 {
				let now = now_millis();
				let entries = (0..100_u16)
					.map(|n| {
						let mut random = [client; 10];
						random[1..3].copy_from_slice(&batch.to_be_bytes());
						random[3..5].copy_from_slice(&n.to_be_bytes());
						Entry {
							uuid: wire::uuid_v7(now, random),
							distinct_id: format!("visitor-{client}"),
							session_id: Some([client; 16]),
							context: 0,
							body: Body::Event {
								name: "$pageview".into(),
								properties: vec![(
									"$lk_route".into(),
									Value::Text(format!("/{n}")),
								)],
							},
						}
					})
					.collect();
				let body = wire::encode(&Batch {
					sent_at: now,
					contexts: vec![context()],
					entries,
				});
				let (status, answer, _) = send(&service, body, None, None).await;
				assert_eq!(status, 200, "{answer}");
			}
		}));
	}

	for client in clients {
		client.await.unwrap();
	}

	let elapsed = started.elapsed();

	let stored = rows(&service.db, "SELECT count(*) FROM events").await;
	assert_eq!(text(&stored[0][0]), "80000");
	println!(
		"stored 80000 events in {:.2?}: {:.0} events/s",
		elapsed,
		80_000.0 / elapsed.as_secs_f64()
	);
	let _ = std::fs::remove_file(&file);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_extreme_sent_at_is_clamped_without_losing_the_request() {
	let service = start(IngestConfig::default()).await;
	let batch = Batch {
		sent_at: i64::MAX,
		contexts: vec![],
		entries: vec![event("clock_edge", now_millis())],
	};
	let (status, answer, _) = send(&service, wire::encode(&batch), None, None).await;
	assert_eq!(status, 200, "{answer}");
	let result: CaptureResult = serde_json::from_str(&answer).unwrap();
	assert_eq!(result.stored, 1);
	let warnings = rows(&service.db, "SELECT reason, count FROM ingestion_warnings").await;
	assert_eq!(text(&warnings[0][0]), "clock_clamped");

	assert_eq!(text(&warnings[0][1]), "1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hot_distinct_id_is_rate_limited_and_the_app_is_not() {
	let service = start(IngestConfig {
		per_distinct_id: Some(service::Rate {
			per_second: 0.001,
			burst: 5.0,
		}),
		..IngestConfig::default()
	})
	.await;
	let now = now_millis();
	let batch = |count| Batch {
		sent_at: now,
		contexts: vec![context()],
		entries: (0..count).map(|_| event("spam", now)).collect(),
	};

	let (status, answer, _) = send(&service, wire::encode(&batch(8)), None, None).await;
	assert_eq!(status, 200, "{answer}");
	let result: CaptureResult = serde_json::from_str(&answer).unwrap();
	assert_eq!((result.stored, result.rate_limited), (5, 3));
	let warnings = rows(
		&service.db,
		"SELECT reason, count FROM ingestion_warnings WHERE reason = 'rate_limited'",
	)
	.await;
	assert_eq!(warnings.len(), 1);

	let (status, answer, _) = send(&service, wire::encode(&batch(8)), None, Some(TOKEN)).await;
	assert_eq!(status, 200, "{answer}");
	let result: CaptureResult = serde_json::from_str(&answer).unwrap();
	assert_eq!(
		(result.stored, result.rate_limited),
		(8, 0),
		"the app's own events"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_ack_answers_before_the_commit_and_still_stores() {
	let service = start(IngestConfig {
		ack: service::Ack::Queued,
		..IngestConfig::default()
	})
	.await;
	let now = now_millis();
	let batch = Batch {
		sent_at: now,
		contexts: vec![context()],
		entries: vec![event("one", now), event("two", now)],
	};
	let (status, answer, _) = send(&service, wire::encode(&batch), None, None).await;
	assert_eq!(status, 200, "{answer}");
	let result: CaptureResult = serde_json::from_str(&answer).unwrap();
	assert_eq!((result.stored, result.duplicates), (2, 0));

	for _ in 0..200 {
		if rows(&service.db, "SELECT uuid FROM events").await.len() == 2 {
			return;
		}

		tokio::time::sleep(std::time::Duration::from_millis(10)).await;
	}

	panic!("the queued events were never written");
}

/// One minute of one route, as `leptoskit_apm`'s OTLP exporter sends it.
fn apm_export(temporality: u8) -> serde_json::Value {
	json!({"resourceMetrics":[{"resource":{"attributes":[
		{"key":"service.name","value":{"stringValue":"shop"}},
		{"key":"service.version","value":{"stringValue":"1.2.0"}},
		{"key":"service.instance.id","value":{"stringValue":"web-1"}},
		{"key":"deployment.environment.name","value":{"stringValue":"production"}}
	]},"scopeMetrics":[{"scope":{"name":"leptoskit_apm","version":"0.3.0"},"metrics":[
		{"name":"leptoskit.operation.duration","unit":"ms","histogram":{"aggregationTemporality":temporality,"dataPoints":[
			{"attributes":[
				{"key":"leptoskit.source","value":{"stringValue":"server"}},
				{"key":"leptoskit.signal","value":{"stringValue":"route"}},
				{"key":"leptoskit.operation","value":{"stringValue":"GET /notes/:id"}},
				{"key":"leptoskit.outcome","value":{"stringValue":"ok"}}
			],"startTimeUnixNano":"1762646400000000000","timeUnixNano":"1762646460000000000",
			"count":"12","sum":180.5,"max":41.0,"bucketCounts":["2","9","1"],"explicitBounds":[5,25]}
		]}}
	]}]}]})
}

async fn send_metrics(
	service: &Service,
	body: &serde_json::Value,
	token: Option<&str>,
) -> (u16, String) {
	let mut request = reqwest::Client::new()
		.post(format!(
			"http://{}{PREFIX}/otlp/v1/metrics",
			service.address
		))
		.json(body);

	if let Some(token) = token {
		request = request.bearer_auth(token);
	}

	let response = request.send().await.unwrap();
	(response.status().as_u16(), response.text().await.unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_s_route_metrics_are_stored_once_and_others_are_refused() {
	let service = start(IngestConfig::default()).await;

	let (status, answer) = send_metrics(&service, &apm_export(1), Some(TOKEN)).await;
	assert_eq!((status, answer.as_str()), (200, "{}"));
	let (status, answer) = send_metrics(&service, &apm_export(1), Some(TOKEN)).await;
	assert_eq!((status, answer.as_str()), (200, "{}"), "a retried export");
	let stored = rows(
		&service.db,
		"SELECT operation, count, sum, bucket_counts, service FROM apm_windows",
	)
	.await;
	assert_eq!(stored.len(), 1, "stored once");
	assert_eq!(
		stored[0].iter().map(text).collect::<Vec<_>>(),
		["GET /notes/:id", "12", "Float(180.5)", "[2,9,1]", "shop"]
	);

	let (status, answer) = send_metrics(&service, &apm_export(2), Some(TOKEN)).await;
	assert_eq!(status, 200);
	let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
	assert_eq!(answer["partialSuccess"]["rejectedDataPoints"], "1");
	assert_eq!(
		answer["partialSuccess"]["errorMessage"],
		"only delta histograms are stored"
	);

	let (status, _) = send_metrics(&service, &apm_export(1), None).await;
	assert_eq!(status, 403, "only the app sends metrics");
}

/// The app's real exporter output, sent the way `leptoskit_apm` sends it: JSON
/// signed with the key it was given, which, when the app runs this service, is
/// the service's token.
#[tokio::test(flavor = "multi_thread")]
async fn leptoskit_apm_s_export_is_stored_and_accepted() {
	use leptoskit_apm::Outcome;
	use leptoskit_apm::SeriesKey;
	use leptoskit_apm::Signal;
	use leptoskit_apm::Source;

	static NOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1_762_646_400);
	fn clock() -> u64 {
		NOW.load(Ordering::Relaxed)
	}

	let service = start(IngestConfig::default()).await;
	let limits = leptoskit_apm::Limits::default();
	let window = limits.window_seconds;
	let apm = leptoskit_apm::Analytics::new(
		leptoskit_apm::Resource {
			service: "shop".into(),
			environment: "production".into(),
			release: "1.2.0".into(),
			instance: "web-1".into(),
		},
		limits,
		clock,
	)
	.unwrap();
	let route = SeriesKey {
		source: Source::Backend,
		signal: Signal::Http,
		operation: "/notes/:id".into(),
		outcome: Outcome::Ok,
	};

	for duration in [4.0, 12.5, 30.0] {
		assert!(apm.record(route.clone(), duration, None));
	}

	// The exporter sends only completed windows.
	NOW.fetch_add(window, Ordering::Relaxed);

	let body = leptoskit_apm::export::otlp_metrics(&apm.snapshot(), 0);

	let (status, answer) = send_metrics(&service, &body, Some(TOKEN)).await;
	assert_eq!(status, 200);
	let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
	assert!(
		answer.get("partialSuccess").is_none(),
		"the exporter reads anything rejected as a failure: {answer}"
	);
	let stored = rows(
		&service.db,
		"SELECT operation, count, service, instance, release, environment, attributes FROM \
		 apm_windows",
	)
	.await;
	assert_eq!(
		stored
			.iter()
			.map(|row| row.iter().map(text).collect::<Vec<_>>())
			.collect::<Vec<_>>(),
		[[
			"/notes/:id",
			"3",
			"shop",
			"web-1",
			"1.2.0",
			"production",
			r#"{"leptoskit.outcome":"ok","leptoskit.signal":"http","leptoskit.source":"backend"}"#,
		]]
	);
}

fn schema(name: &str, fields: &[(&str, &str)]) -> serde_json::Value {
	json!({
		"schema_id": leptoskit_analytics::schema_id(name, fields),
		"name": name,
		"fields": fields,
	})
}

#[cfg(feature = "postgres")]
#[tokio::test(flavor = "multi_thread")]
async fn postgres_catalogue_migrates_recovers_and_deduplicates_typed_events() {
	use leptoskit_analytics::service::catalogue::SchemaInput;

	let Some(cluster) = postgres::PostgresCluster::start() else {
		return;
	};
	let db = Db::connect(&cluster.database()).await.unwrap();
	db.migrate(service::POSTGRES_MIGRATIONS).await.unwrap();
	let fields = &[("plan", "String")];
	let schema_id = leptoskit_analytics::schema_id("pg_catalogue_event", fields);
	let catalogue = service::Catalogue::new(db.clone());
	catalogue
		.register(vec![SchemaInput {
			schema_id,
			name: "pg_catalogue_event".into(),
			fields: fields
				.iter()
				.map(|(name, ty)| ((*name).into(), (*ty).into()))
				.collect(),
		}])
		.await
		.unwrap();
	// A fresh catalogue and router must read the committed schema from
	// Postgres.
	let recovered = service::Catalogue::new(db.clone());

	recovered.load(&[schema_id]).await.unwrap();
	assert!(
		recovered
			.resolve(
				"pg_catalogue_event",
				schema_id,
				vec![Value::Text("pro".into())],
				vec![]
			)
			.is_ok()
	);
	let service = start_with_db(db, IngestConfig::default()).await;
	let now = now_millis();
	let body = wire::encode(&Batch {
		sent_at: now,
		contexts: vec![context()],
		entries: vec![typed(
			"pg_catalogue_event",
			fields,
			vec![Value::Text("pro".into())],
			now,
		)],
	});
	let (status, answer, _) = send(&service, body.clone(), None, None).await;
	assert_eq!(status, 200, "{answer}");
	let first: CaptureResult = serde_json::from_str(&answer).unwrap();

	assert_eq!(first.stored, 1);
	let (_, answer, _) = send(&service, body, None, None).await;
	let retry: CaptureResult = serde_json::from_str(&answer).unwrap();
	assert_eq!((retry.stored, retry.duplicates), (0, 1));
	assert_eq!(
		rows(
			&service.db,
			"SELECT properties FROM events WHERE name = 'pg_catalogue_event'"
		)
		.await
		.len(),
		1
	);
}

async fn register(
	service: &Service,
	schemas: Vec<serde_json::Value>,
	token: Option<&str>,
) -> (u16, String) {
	let mut request = reqwest::Client::new()
		.post(format!(
			"http://{}{PREFIX}/api/register_events",
			service.address
		))
		.json(&json!({ "schemas": schemas }));

	if let Some(token) = token {
		request = request.bearer_auth(token);
	}

	let response = request.send().await.unwrap();
	(response.status().as_u16(), response.text().await.unwrap())
}

fn typed(name: &str, fields: &[(&str, &str)], values: Vec<Value>, now: i64) -> Entry {
	Entry {
		body: Body::TypedEvent {
			name: name.into(),
			schema_id: leptoskit_analytics::schema_id(name, fields),
			values,
			properties: vec![("flavour".into(), Value::Text("beta".into()))],
		},
		..event(name, now)
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn typed_events_are_named_from_the_catalogue_and_checked_against_it() {
	let service = start(IngestConfig::default()).await;
	let v1: &[(&str, &str)] = &[("plan", "String")];
	let v2: &[(&str, &str)] = &[("plan", "String"), ("seats", "u32")];

	// Only the app registers, and only schemas that match their ids.
	let (status, _) = register(&service, vec![schema("upgraded", v1)], None).await;
	assert_eq!(status, 403);
	let mut wrong = schema("upgraded", v1);
	wrong["schema_id"] = json!(1);
	let (status, answer) = register(&service, vec![wrong], Some(TOKEN)).await;
	assert_ne!(status, 200, "{answer}");
	let too_many = (0..1_001)
		.map(|n| schema(&format!("event_{n}"), &[]))
		.collect();
	let (status, answer) = register(&service, too_many, Some(TOKEN)).await;

	assert_ne!(status, 200, "{answer}");

	let (status, answer) = register(&service, vec![schema("upgraded", v1)], Some(TOKEN)).await;
	assert_eq!(status, 200, "{answer}");
	assert_eq!(answer, r#"{"added":1,"known":0}"#);
	// A later build adds a field: the old version stays.
	let (status, answer) = register(
		&service,
		vec![schema("upgraded", v1), schema("upgraded", v2)],
		Some(TOKEN),
	)
	.await;
	assert_eq!((status, answer.as_str()), (200, r#"{"added":1,"known":1}"#));

	let now = now_millis();
	let batch = Batch {
		sent_at: now,
		contexts: vec![context()],
		entries: vec![
			// An old client, offline since before the field was added.
			typed("upgraded", v1, vec![Value::Text("pro".into())], now),
			typed(
				"upgraded",
				v2,
				vec![Value::Text("team".into()), Value::Int(5)],
				now,
			),
			typed("unregistered", &[("x", "u32")], vec![Value::Int(1)], now),
			typed("upgraded", v2, vec![Value::Text("team".into())], now),
			typed(
				"upgraded",
				v2,
				vec![Value::Text("team".into()), Value::Text("5".into())],
				now,
			),
		],
	};
	let body = wire::encode(&batch);
	let (status, answer, _) = send(&service, body.clone(), None, None).await;
	assert_eq!(status, 200, "{answer}");
	let result: CaptureResult = serde_json::from_str(&answer).unwrap();
	assert_eq!(result.stored, 2);
	let refused: Vec<(u32, &str)> = result
		.refused
		.iter()
		.map(|refusal| (refusal.index, refusal.reason.as_str()))
		.collect();

	assert_eq!(
		refused,
		[
			(2, "unknown_schema"),
			(3, "schema_mismatch"),
			(4, "schema_mismatch")
		]
	);

	// A retry stores nothing twice.
	let (_, answer, _) = send(&service, body, None, None).await;
	let result: CaptureResult = serde_json::from_str(&answer).unwrap();
	assert_eq!((result.stored, result.duplicates), (0, 2));

	let mut stored: Vec<String> = rows(
		&service.db,
		"SELECT properties FROM events WHERE name = 'upgraded'",
	)
	.await
	.iter()
	.map(|row| text(&row[0]))
	.collect();
	stored.sort();
	assert_eq!(
		stored,
		[
			r#"{"flavour":"beta","plan":"pro"}"#,
			r#"{"flavour":"beta","plan":"team","seats":5}"#,
		]
	);
}

#[tokio::test]
async fn managed_collection_gates_every_ingress_and_meters_only_inserted_events() {
	use std::num::NonZeroU16;
	use std::sync::Arc;

	use service::managed;

	let db = leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await;
	let flags = Arc::new(AtomicU8::new(0));
	let current = flags.clone();
	let days = NonZeroU16::new(7).unwrap();
	let read = move || {
		let flags = current.load(Ordering::Relaxed);
		async move {
			if flags == 4 {
				return Err(rpc::Error::server("policy offline"));
			}

			Ok(managed::Policy {
				project: uuid::Uuid::from_u128(1),
				owner: uuid::Uuid::from_u128(2),
				revision: i64::from(flags),
				analytics: flags & 1 != 0,
				crashes: flags & 2 != 0,
				retention_days: days,
			})
		}
	};
	let control = leptoskit_db::testing::sqlite().await;
	let source = managed::Source::new(read.clone(), move || {
		let db = control.clone();
		let read = read.clone();
		async move {
			let tx = db.begin().await?;
			Ok((read().await?, tx))
		}
	});
	let (router, _live) = managed::routes(
		db.clone(),
		None,
		IngestConfig::default(),
		ServiceCallers::new(Anonymous).caller(TOKEN, rpc::server::APP_CALLER),
		source,
	);
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	tokio::spawn(async move {
		leptoskit_axum::axum::serve(listener, router).await.unwrap();
	});

	let service = Service {
		address,
		db: db.clone(),
	};
	let post = |path: &str| reqwest::Client::new().post(format!("http://{address}{PREFIX}/{path}"));
	let capture =
		|| post("api/capture").json(&json!({"batch": [{"event":"visit","distinct_id":"guest"}]}));
	for path in [
		"v1/crashes",
		"v1/crashes/names",
		"v1/batch",
		"otlp/v1/metrics",
	] {
		assert_eq!(post(path).send().await.unwrap().status(), 403, "{path}");
	}
	assert_eq!(capture().send().await.unwrap().status(), 403);
	flags.store(2, Ordering::Relaxed);
	assert_eq!(
		post("v1/crashes")
			.json(&json!({"reports":[]}))
			.send()
			.await
			.unwrap()
			.status(),
		200
	);
	assert_eq!(capture().send().await.unwrap().status(), 403);
	assert_eq!(managed::usage(&db).await.unwrap(), 0);

	flags.store(1, Ordering::Relaxed);
	assert_eq!(post("v1/crashes").send().await.unwrap().status(), 403);
	let now = now_millis();
	let batch = wire::encode(&Batch {
		sent_at: now,
		contexts: vec![context()],
		entries: vec![event("$pageview", now)],
	});

	for _ in 0..2 {
		assert_eq!(send(&service, batch.clone(), None, None).await.0, 200);
	}

	assert_eq!(managed::usage(&db).await.unwrap(), 1);
	assert_eq!(capture().send().await.unwrap().status(), 200);
	let mut metrics = apm_export(1);
	let point = &mut metrics["resourceMetrics"][0]["scopeMetrics"][0]["metrics"][0]["histogram"]["dataPoints"]
		[0];
	point["startTimeUnixNano"] = json!("4102444800000000000");
	point["timeUnixNano"] = json!("4102444860000000000");
	let before = leptoskit_db::now();
	assert_eq!(send_metrics(&service, &metrics, Some(TOKEN)).await.0, 200);
	let receipt = rows(&db, "SELECT received_at FROM apm_windows").await;
	let received = chrono::DateTime::parse_from_rfc3339(&text(&receipt[0][0])).unwrap();
	assert!(received >= before && received <= leptoskit_db::now());
	assert_eq!(send_metrics(&service, &metrics, Some(TOKEN)).await.0, 200);
	assert_eq!(
		rows(&db, "SELECT received_at FROM apm_windows").await,
		receipt
	);
	flags.store(4, Ordering::Relaxed);
	assert_eq!(send(&service, batch, None, None).await.0, 503);
	assert!(!capture().send().await.unwrap().status().is_success());
	flags.store(0, Ordering::Relaxed);
	assert_eq!(capture().send().await.unwrap().status(), 403);
	assert_eq!(managed::usage(&db).await.unwrap(), 2);

	let now = leptoskit_db::now();
	assert_eq!(
		managed::prune(&db, now + chrono::TimeDelta::days(6), days)
			.await
			.unwrap(),
		0
	);
	assert_eq!(
		managed::prune(&db, now + chrono::TimeDelta::days(7), days)
			.await
			.unwrap(),
		2
	);

	for table in ["events", "contexts", "sessions", "apm_windows"] {
		assert!(
			rows(&db, &format!("SELECT * FROM {table}"))
				.await
				.is_empty(),
			"{table}"
		);
	}

	assert_eq!(managed::usage(&db).await.unwrap(), 2);
}
