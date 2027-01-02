//! The insights engine end to end: seeded events, persons, and sessions
//! through the real writer, then exact numbers from the `run` operation
//! and the saved insights and dashboards. Each test runs on SQLite, and
//! again on Postgres where it's installed, as it is in CI.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use leptoskit_analytics::query::*;
use leptoskit_analytics::service::Ingest;
use leptoskit_analytics::service::IngestConfig;
use leptoskit_analytics::service::JsonBatch;
use leptoskit_analytics::service::JsonEvent;
use leptoskit_analytics::service::Source;
use leptoskit_analytics::service::query;
use leptoskit_analytics::service::query::DashboardView;
use leptoskit_analytics::service::query::InsightView;
use leptoskit_db::Db;
use leptoskit_db::Read as _;
use leptoskit_db::Statement;
use leptoskit_rpc as rpc;
use leptoskit_rpc::Operation as _;
use rpc::server::APP_CALLER;
use serde_json::json;
use uuid::Uuid;

#[cfg(feature = "postgres")]
#[allow(dead_code, reason = "these tests use part of what it offers")]
#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;

/// Makes each test run on a migrated SQLite database, and all of them, one
/// after another, on databases of one Postgres server.
macro_rules! on_both_databases {
	($($test:ident),+ $(,)?) => {
		mod sqlite {
			$(
				#[tokio::test(flavor = "multi_thread")]
				async fn $test() {
					let db = leptoskit_db::testing::sqlite_migrated(
						leptoskit_analytics::service::MIGRATIONS,
					)
					.await;
					super::$test(super::Harness::on(db)).await;
				}
			)+
		}

		#[cfg(feature = "postgres")]
		#[tokio::test(flavor = "multi_thread")]
		async fn postgres_answers_the_same() {
			let Some(cluster) = postgres::PostgresCluster::start() else {
				return;
			};

			$(
				eprintln!("on Postgres: {}", stringify!($test));
				let db = Db::connect(&cluster.database()).await.unwrap();
				db.migrate(leptoskit_analytics::service::POSTGRES_MIGRATIONS)
					.await
					.unwrap();
				$test(Harness::on(db)).await;
			)+
		}
	};
}

on_both_databases!(
	a_trend_counts_its_buckets_fills_gaps_and_compares,
	a_funnel_counts_order_windows_and_time_to_convert,
	retention_builds_the_cohort_grid,
	retention_starts_a_cohort_every_period,
	the_web_overview_counts_sessions_with_deltas_and_tables,
	the_events_list_paginates_on_a_cursor,
	the_events_list_pages_through_one_instant,
	actors_serve_a_trend_bucket,
	a_property_filter_cannot_carry_sql,
	filters_compare_properties_by_their_type,
	session_filters_compare_by_the_columns_type,
	insights_and_dashboards_round_trip,
	the_writer_bumps_the_tick_once_per_window,
	a_run_reads_the_tick_so_watchers_rerun,
	only_the_app_runs_queries,
	the_catalogue_lists_events_with_their_types_and_properties,
	the_tail_holds_what_the_writer_stored,
);

/// The seeds' time base: the week of Monday 9 November 2026, UTC.
const WEEK: u32 = 9;

/// An instant `days` into the week, at `hour`:00 UTC.
fn at(days: u32, hour: u32) -> String {
	format!("2026-11-{:02}T{:02}:00:00Z", WEEK + days, hour)
}

/// The next UUID v7-shaped id, so every seed event differs. The writer
/// deduplicates on it, and reads its time bits, which the explicit
/// `timestamp` overrides.
fn next_uuid() -> Uuid {
	static NEXT: AtomicU32 = AtomicU32::new(1);
	let seed = NEXT.fetch_add(1, Ordering::Relaxed);
	let mut bytes = [0u8; 16];
	bytes[..4].copy_from_slice(&seed.to_be_bytes());
	bytes[6] = 0x70;
	bytes[8] = 0x80;
	Uuid::from_bytes(bytes)
}

/// One event, with its exact time.
fn event(name: &str, distinct_id: &str, when: &str, properties: &serde_json::Value) -> JsonEvent {
	JsonEvent {
		event: name.to_owned(),
		distinct_id: distinct_id.to_owned(),
		uuid: Some(next_uuid()),
		timestamp: Some(when.to_owned()),
		session_id: None,
		properties: properties.as_object().cloned().unwrap_or_default(),
	}
}

/// Identifies an anonymous id, so its events resolve to a person.
fn identify(distinct_id: &str, anon_distinct_id: &str, when: &str) -> JsonEvent {
	event(
		"$identify",
		distinct_id,
		when,
		&json!({"$anon_distinct_id": anon_distinct_id}),
	)
}

/// A pageview in a session, with the page and the visit's origin. The
/// URL's path is what follows the seed app's host.
fn pageview(distinct_id: &str, session: Uuid, when: &str, url: &str, referrer: &str) -> JsonEvent {
	let mut event = event(
		"$pageview",
		distinct_id,
		when,
		&json!({
			"$host": "app.example",
			"$lk_route": url.split("app.example").nth(1).unwrap_or("/"),
			"$referrer": referrer,
			"utm_source": if referrer.contains("google") { "google" } else { "" },
			"utm_medium": if referrer.contains("google") { "organic" } else { "" },
			"utm_campaign": "launch",
			"$browser": "Chrome",
			"$os": "Mac OS X",
			"$device_type": "Desktop",
		}),
	);
	event.session_id = Some(session);
	event
}

struct Harness {
	db: Db,
	ingest: Ingest,
}

impl Harness {
	/// A migrated database with a writer on it.
	fn on(db: Db) -> Self {
		let ingest = Ingest::start(db.clone(), IngestConfig::default());
		Self { db, ingest }
	}

	/// The same database, with a writer set up as `config` says.
	fn with_config(self, config: IngestConfig) -> Self {
		let ingest = Ingest::start(self.db.clone(), config);
		Self {
			db: self.db,
			ingest,
		}
	}

	/// Sends events through the writer and waits for the commit.
	async fn store(&self, events: Vec<JsonEvent>) {
		let received_at = leptoskit_db::now();
		let accepted = leptoskit_analytics::service::accept::json_batch(
			JsonBatch {
				sent_at: None,
				batch: events,
			},
			received_at,
			Source::Server,
		);
		assert!(
			accepted.refused.is_empty(),
			"the seeds are all valid: {:?}",
			accepted.refused
		);
		self.ingest
			.submit(accepted, received_at)
			.await
			.expect("the batch stores");
	}

	/// Runs an operation as the app, in process.
	async fn as_app<O: rpc::Operation>(&self, op: O) -> rpc::Result<O::Output> {
		let identity = rpc::server::Identity::anonymous().with_caller(APP_CALLER.to_owned());
		rpc::server::call_as(&self.db, identity, None, op).await
	}

	/// The tick row, as stored.
	async fn tick(&self) -> Option<(String, i64)> {
		let rows = self
			.db
			.fetch(Statement {
				sql: "SELECT \"at\", \"events\" FROM \"ingest_ticks\" WHERE \"id\" = 1".into(),
				args: Vec::new(),
			})
			.await
			.expect("the tick reads");
		rows.first().and_then(|row| {
			Some((
				match row.first()? {
					leptoskit_db::Value::Text(text) => text.clone(),
					leptoskit_db::Value::Timestamp(at) => at.to_string(),
					_ => String::new(),
				},
				match row.get(1)? {
					leptoskit_db::Value::Int(events) => *events,
					_ => 0,
				},
			))
		})
	}
}

fn trends_query(range: DateRange, compare: bool, breakdown: Option<Breakdown>) -> Query {
	Query::Trends(TrendsQuery {
		range,
		interval: Interval::Day,
		series: vec!["signed_up".into()],
		filters: Vec::new(),
		math: Math::Total,
		breakdown,
		compare,
		test_accounts: None,
	})
}

async fn run_trends(harness: &Harness, query: Query) -> TrendsResult {
	match harness
		.as_app(query::Run { query })
		.await
		.expect("the trend runs")
		.result
	{
		QueryResult::Trends(trends) => trends,
		other => panic!("expected trends, got {}", other.kind()),
	}
}

fn bucket_values(series: &TrendSeries) -> Vec<f64> {
	series.buckets.iter().map(|bucket| bucket.value).collect()
}

async fn a_trend_counts_its_buckets_fills_gaps_and_compares(harness: Harness) {
	harness
		.store(vec![
			event("signed_up", "ada", &at(0, 9), &json!({"plan": "pro"})),
			event("signed_up", "grace", &at(0, 10), &json!({"plan": "pro"})),
			event("signed_up", "linus", &at(1, 11), &json!({"plan": "free"})),
			event("signed_up", "grace", &at(1, 12), &json!({"plan": "free"})),
		])
		.await;

	let trends = run_trends(
		&harness,
		trends_query(DateRange::between(at(0, 0), at(4, 0)), true, None),
	)
	.await;
	assert_eq!(trends.series.len(), 1);
	let series = &trends.series[0];
	assert_eq!(series.event, "signed_up");
	// Four day buckets, the last two empty and filled with zero.
	assert_eq!(bucket_values(series), [2.0, 2.0, 0.0, 0.0]);
	assert_eq!(series.buckets[0].start, "2026-11-09T00:00:00");
	assert_eq!(series.total, 4.0);
	// The previous period, four days earlier, held nothing.
	assert_eq!(trends.previous.len(), 1);

	assert!(
		trends.previous[0]
			.buckets
			.iter()
			.all(|bucket| bucket.value == 0.0)
	);

	// The same range broken down by plan: pro first, free second, each
	// with its own buckets.
	let trends = run_trends(
		&harness,
		trends_query(
			DateRange::between(at(0, 0), at(4, 0)),
			false,
			Some(Breakdown::event("plan")),
		),
	)
	.await;
	let plans: Vec<(Option<&serde_json::Value>, Vec<f64>)> = trends
		.series
		.iter()
		.map(|series| (series.breakdown_value.as_ref(), bucket_values(series)))
		.collect();
	// Ties rank alphabetically, so `free` before `pro` at two each.
	assert_eq!(
		plans,
		vec![
			(Some(&json!("free")), vec![0.0, 2.0, 0.0, 0.0]),
			(Some(&json!("pro")), vec![2.0, 0.0, 0.0, 0.0]),
		]
	);

	// Unique persons: grace signed up twice on day one and counts once.
	let query = Query::Trends(TrendsQuery {
		range: DateRange::between(at(0, 0), at(2, 0)),
		interval: Interval::Day,
		series: vec!["signed_up".into()],
		filters: Vec::new(),
		math: Math::UniquePersons,
		breakdown: None,
		compare: false,
		test_accounts: None,
	});
	let trends = run_trends(&harness, query).await;
	assert_eq!(bucket_values(&trends.series[0]), [2.0, 2.0]);

	// A test account's events drop out.
	let query = Query::Trends(TrendsQuery {
		range: DateRange::between(at(0, 0), at(2, 0)),
		interval: Interval::Day,
		series: vec!["signed_up".into()],
		filters: Vec::new(),
		math: Math::Total,
		breakdown: None,
		compare: false,
		test_accounts: Some(TestAccounts::Exclude(vec!["grace".into()])),
	});
	let trends = run_trends(&harness, query).await;
	assert_eq!(trends.series[0].total, 2.0);
}

async fn a_funnel_counts_order_windows_and_time_to_convert(harness: Harness) {
	// Kay identifies herself, so her person can appear on the actors page.
	harness.store(vec![identify("kay", "kay", &at(0, 8))]).await;
	let day = |n: u32, hour: u32| at(n, hour);
	harness
		.store(vec![
			// Ada walks the whole funnel within the window.
			event("$pageview", "ada", &day(0, 9), &json!({})),
			event("signed_up", "ada", &day(1, 9), &json!({})),
			event("checkout", "ada", &day(2, 9), &json!({})),
			// Grace never signs up.
			event("$pageview", "grace", &day(0, 9), &json!({})),
			event("checkout", "grace", &day(1, 9), &json!({})),
			// Linus signs up outside the window.
			event("$pageview", "linus", &day(0, 9), &json!({})),
			event("signed_up", "linus", &day(3, 10), &json!({})),
			// Kay walks the steps, but checks out before signing up: the
			// ordered funnel stops at two, the unordered one finishes.
			event("$pageview", "kay", &day(0, 9), &json!({})),
			event("checkout", "kay", &day(1, 9), &json!({})),
			event("signed_up", "kay", &day(1, 12), &json!({})),
		])
		.await;

	let funnel = |order: FunnelOrder| {
		Query::Funnels(FunnelsQuery {
			range: DateRange::between(at(0, 0), at(4, 0)),
			steps: vec!["$pageview".into(), "signed_up".into(), "checkout".into()],
			window_seconds: Some(2 * 86_400),
			order,
			filters: Vec::new(),
			breakdown: None,
			test_accounts: None,
		})
	};

	let fold = |answer: Answer| match answer.result {
		QueryResult::Funnels(funnels) => funnels,
		other => panic!("expected funnels, got {}", other.kind()),
	};

	let ordered = fold(
		harness
			.as_app(query::Run {
				query: funnel(FunnelOrder::Ordered),
			})
			.await
			.unwrap(),
	);
	let counts: Vec<u64> = ordered.steps.iter().map(|step| step.count).collect();
	assert_eq!(counts, [4, 2, 1], "ada and kay to two; only ada converts");
	assert_eq!(ordered.steps[0].name, "$pageview");
	assert_eq!(ordered.steps[2].drop_off, 1);
	assert_eq!(ordered.overall_conversion, 0.25);

	assert_eq!(ordered.median_seconds_to_convert, Some(2.0 * 86_400.0));

	let unordered = fold(
		harness
			.as_app(query::Run {
				query: funnel(FunnelOrder::Unordered),
			})
			.await
			.unwrap(),
	);
	let counts: Vec<u64> = unordered.steps.iter().map(|step| step.count).collect();
	assert_eq!(
		counts,
		[4, 2, 2],
		"kay's out-of-order steps count unordered"
	);

	// Strict: the next step must be the person's very next event. Ada's
	// walk is; kay's isn't, and linus's third step is outside the window.
	let strict = fold(
		harness
			.as_app(query::Run {
				query: funnel(FunnelOrder::Strict),
			})
			.await
			.unwrap(),
	);
	let counts: Vec<u64> = strict.steps.iter().map(|step| step.count).collect();
	assert_eq!(counts, [4, 1, 1]);

	// The actors of the drop-off after the second step are those who
	// signed up but didn't check out: kay, ordered.
	let answer = harness
		.as_app(query::Run {
			query: Query::Actors(Box::new(ActorsQuery {
				query: funnel(FunnelOrder::Ordered),
				point: ActorPoint::FunnelDropOff { after: 2 },
				limit: 50,
				offset: 0,
			})),
		})
		.await
		.unwrap();
	let QueryResult::Actors(page) = answer.result else {
		panic!("expected actors");
	};
	let names: Vec<String> = page
		.actors
		.iter()
		.flat_map(|actor| actor.distinct_ids.iter())
		.cloned()
		.collect();
	assert_eq!(names, ["kay"], "kay reached two and stopped there");
}

async fn retention_builds_the_cohort_grid(harness: Harness) {
	// Ada and Grace identify themselves, so the cell's actors page names
	// them.
	harness
		.store(vec![
			identify("ada", "ada", &at(0, 8)),
			identify("grace", "grace", &at(0, 8)),
		])
		.await;
	// Ada, Grace, and Linus start on day zero. Ada and Grace ping back on
	// day one; Ada pings on day two as well.
	harness
		.store(vec![
			event("signed_up", "ada", &at(0, 9), &json!({})),
			event("signed_up", "grace", &at(0, 10), &json!({})),
			event("signed_up", "linus", &at(0, 11), &json!({})),
			event("opened", "ada", &at(0, 12), &json!({})),
			event("opened", "ada", &at(1, 9), &json!({})),
			event("opened", "grace", &at(1, 10), &json!({})),
			event("opened", "ada", &at(2, 9), &json!({})),
		])
		.await;
	let retention = |kind: RetentionKind| {
		Query::Retention(RetentionQuery {
			range: DateRange::between(at(0, 0), at(4, 0)),
			start_event: "signed_up".into(),
			return_event: "opened".into(),
			kind,
			period: Interval::Day,
			periods: Some(3),
			filters: Vec::new(),
			test_accounts: None,
		})
	};

	let fold = |answer: Answer| match answer.result {
		QueryResult::Retention(retention) => retention,
		other => panic!("expected retention, got {}", other.kind()),
	};

	let first_time = fold(
		harness
			.as_app(query::Run {
				query: retention(RetentionKind::FirstTime),
			})
			.await
			.unwrap(),
	);
	assert_eq!(first_time.period, Interval::Day);
	// One cohort per day of the range; only day zero's has anyone in it,
	// and each later cohort is followed only as far as the range reaches.
	assert_eq!(first_time.cohorts.len(), 4);

	assert_eq!(
		first_time
			.cohorts
			.iter()
			.map(|cohort| (cohort.size, cohort.returns.len()))
			.collect::<Vec<_>>(),
		[(3, 4), (0, 3), (0, 2), (0, 1)]
	);
	let cohort = &first_time.cohorts[0];
	assert_eq!(cohort.start, "2026-11-09T00:00:00");
	assert_eq!(cohort.size, 3);
	// Day zero itself: Ada pinged the same day. Day one: Ada and Grace.
	// Day two: Ada alone. Day three, the last the query asked for: none.
	assert_eq!(cohort.returns, [1, 2, 1, 0]);

	let recurring = fold(
		harness
			.as_app(query::Run {
				query: retention(RetentionKind::Recurring),
			})
			.await
			.unwrap(),
	);
	assert_eq!(recurring.cohorts[0].size, 3);

	// The people of the day-one cell are Ada and Grace.
	let answer = harness
		.as_app(query::Run {
			query: Query::Actors(Box::new(ActorsQuery {
				query: retention(RetentionKind::FirstTime),
				point: ActorPoint::RetentionCell {
					start_period: 0,
					return_period: 1,
				},
				limit: 50,
				offset: 0,
			})),
		})
		.await
		.unwrap();
	let QueryResult::Actors(page) = answer.result else {
		panic!("expected actors");
	};
	let names: Vec<String> = page
		.actors
		.iter()
		.flat_map(|actor| actor.distinct_ids.iter())
		.cloned()
		.collect();
	assert_eq!(names.len(), 2);
	assert!(names.contains(&"ada".to_owned()));
	assert!(names.contains(&"grace".to_owned()));
}

/// Every period of the range starts a cohort. First-time retention leaves
/// out anyone who started before the range, and puts each person in one
/// cohort; recurring retention puts them in every cohort they started in.
async fn retention_starts_a_cohort_every_period(harness: Harness) {
	harness
		.store(vec![
			identify("grace", "grace", &at(0, 8)),
			identify("linus", "linus", &at(0, 8)),
		])
		.await;
	// Zoe first signed up the day before the range. Linus signs up twice.
	harness
		.store(vec![
			event("signed_up", "zoe", &at(0, 9), &json!({})),
			event("signed_up", "zoe", &at(1, 9), &json!({})),
			event("signed_up", "ada", &at(1, 10), &json!({})),
			event("signed_up", "linus", &at(1, 11), &json!({})),
			event("signed_up", "grace", &at(2, 9), &json!({})),
			event("signed_up", "linus", &at(3, 11), &json!({})),
			event("opened", "zoe", &at(2, 9), &json!({})),
			event("opened", "ada", &at(2, 10), &json!({})),
			event("opened", "ada", &at(3, 10), &json!({})),
			event("opened", "grace", &at(3, 9), &json!({})),
			event("opened", "linus", &at(4, 11), &json!({})),
		])
		.await;
	let retention = |kind: RetentionKind| {
		Query::Retention(RetentionQuery {
			range: DateRange::between(at(1, 0), at(5, 0)),
			start_event: "signed_up".into(),
			return_event: "opened".into(),
			kind,
			period: Interval::Day,
			periods: None,
			filters: Vec::new(),
			test_accounts: None,
		})
	};
	let grid = |answer: Answer| {
		let QueryResult::Retention(result) = answer.result else {
			panic!("expected retention");
		};
		result
			.cohorts
			.into_iter()
			.map(|cohort| (cohort.size, cohort.returns))
			.collect::<Vec<_>>()
	};

	let first_time = grid(
		harness
			.as_app(query::Run {
				query: retention(RetentionKind::FirstTime),
			})
			.await
			.unwrap(),
	);
	assert_eq!(
		first_time,
		[
			(2, vec![0, 1, 1, 1]),
			(1, vec![0, 1, 0]),
			(0, vec![0, 0]),
			(0, vec![0]),
		]
	);

	let recurring = grid(
		harness
			.as_app(query::Run {
				query: retention(RetentionKind::Recurring),
			})
			.await
			.unwrap(),
	);
	assert_eq!(
		recurring,
		[
			(3, vec![0, 2, 1, 1]),
			(1, vec![0, 1, 0]),
			(1, vec![0, 1]),
			(0, vec![0]),
		]
	);

	// A later cohort's cell names its own people: Grace started on the
	// range's second day and came back the day after.
	let cell = |kind: RetentionKind, start_period: u32| {
		Query::Actors(Box::new(ActorsQuery {
			query: retention(kind),
			point: ActorPoint::RetentionCell {
				start_period,
				return_period: 1,
			},
			limit: 50,
			offset: 0,
		}))
	};
	for (kind, start_period, who) in [
		(RetentionKind::FirstTime, 1, "grace"),
		(RetentionKind::Recurring, 2, "linus"),
	] {
		let answer = harness
			.as_app(query::Run {
				query: cell(kind, start_period),
			})
			.await
			.unwrap();
		let QueryResult::Actors(page) = answer.result else {
			panic!("expected actors");
		};
		let names: Vec<&String> = page
			.actors
			.iter()
			.flat_map(|actor| actor.distinct_ids.iter())
			.collect();
		assert_eq!(names, [who], "{kind:?} cohort {start_period}");
	}
}

async fn the_web_overview_counts_sessions_with_deltas_and_tables(harness: Harness) {
	let first = Uuid::from_bytes([7u8; 16]);
	let second = Uuid::from_bytes([8u8; 16]);
	let mut events = vec![
		pageview("ada", first, &at(0, 9), "https://app.example/", ""),
		pageview("ada", first, &at(0, 11), "https://app.example/pricing", ""),
		pageview(
			"grace",
			second,
			&at(0, 10),
			"https://app.example/",
			"https://www.google.com/",
		),
	];
	// The day before held one bouncing session, which the compared range
	// counts as the previous period's whole.
	let earlier = Uuid::from_bytes([9u8; 16]);
	let previous_day = at(0, 9).replace("2026-11-09", "2026-11-08");
	events.push(pageview(
		"linus",
		earlier,
		&previous_day,
		"https://app.example/",
		"",
	));
	harness.store(events).await;

	let answer = harness
		.as_app(query::Run {
			query: Query::WebOverview(WebQuery {
				range: DateRange::between(at(0, 0), at(1, 0)),
				compare: true,
				filters: Vec::new(),
				table_limit: 5,
			}),
		})
		.await
		.unwrap();
	let QueryResult::WebOverview(web) = answer.result else {
		panic!("expected the web overview");
	};
	assert_eq!(web.sessions.value, 2.0);
	assert_eq!(web.pageviews.value, 3.0);
	assert_eq!(web.visitors.value, 2.0);
	assert_eq!(web.bounce_rate.value, 0.5, "grace's session bounced");
	assert_eq!(
		web.avg_session_duration_seconds.value, 3_600.0,
		"ada's two hours and grace's nothing average an hour"
	);

	assert_eq!(web.sessions.previous, Some(1.0));
	assert_eq!(web.sessions.delta, Some(1.0));

	let names = |counts: &[NamedCount]| {
		counts
			.iter()
			.map(|count| count.name.clone())
			.collect::<Vec<_>>()
	};
	assert_eq!(names(&web.top_pages), ["/", "/pricing"]);
	assert_eq!(names(&web.entry_pages), ["/"]);
	assert_eq!(names(&web.referrers), ["google.com"]);
	// One visit each, so ties rank alphabetically.
	assert_eq!(names(&web.channels), ["Direct", "Organic Search"]);
	assert_eq!(names(&web.utm_sources), ["google"]);
	assert_eq!(names(&web.browsers), ["Chrome"]);
	assert_eq!(names(&web.operating_systems), ["Mac OS X"]);

	// A session filter narrows everything: grace's session only, and her
	// tables with it.
	let answer = harness
		.as_app(query::Run {
			query: Query::WebOverview(WebQuery {
				range: DateRange::between(at(0, 0), at(1, 0)),
				compare: false,
				filters: vec![PropertyFilter::session(
					"utm_source",
					Operator::Equals,
					json!("google"),
				)],
				table_limit: 5,
			}),
		})
		.await
		.unwrap();
	let QueryResult::WebOverview(web) = answer.result else {
		panic!("expected the web overview");
	};
	assert_eq!(web.sessions.value, 1.0);
	assert_eq!(names(&web.referrers), ["google.com"]);
}

async fn the_events_list_paginates_on_a_cursor(harness: Harness) {
	let mut events = Vec::new();

	for index in 0..5 {
		events.push(event(
			"note",
			"ada",
			&at(0, 9 + index),
			&json!({ "n": index }),
		));
	}

	harness.store(events).await;
	let page = |cursor: Option<EventsCursor>| {
		Query::Events(EventsQuery {
			range: DateRange::between(at(0, 0), at(2, 0)),
			event: Some("note".into()),
			filters: Vec::new(),
			columns: vec![EventColumn::Name, EventColumn::Properties],
			limit: 2,
			cursor,
		})
	};
	let mut seen = Vec::new();
	let mut cursor = None;

	for _ in 0..4 {
		let answer = harness
			.as_app(query::Run {
				query: page(cursor.take()),
			})
			.await
			.unwrap();
		let QueryResult::Events(page) = answer.result else {
			panic!("expected events");
		};
		assert_eq!(page.events.len(), 2.min(5 - seen.len()));

		for row in &page.events {
			assert!(
				row.person_id.is_none(),
				"the columns asked don't include it"
			);
			seen.push(row.properties["n"].as_u64().expect("the index"));
		}

		cursor = page.next;

		if cursor.is_none() {
			break;
		}
	}

	assert_eq!(seen, [4, 3, 2, 1, 0], "newest first, three pages");
}

async fn actors_serve_a_trend_bucket(harness: Harness) {
	harness
		.store(vec![
			event("signed_up", "ada", &at(0, 9), &json!({"plan": "pro"})),
			event("signed_up", "grace", &at(1, 9), &json!({})),
			event("opened", "ada", &at(1, 10), &json!({})),
		])
		.await;
	let _trends = trends_query(DateRange::between(at(0, 0), at(2, 0)), false, None);
	let bucket = |trends: Query| {
		Query::Actors(Box::new(ActorsQuery {
			query: trends,
			point: ActorPoint::Bucket {
				series: 0,
				bucket: "2026-11-09T00:00:00".into(),
				breakdown_value: None,
			},
			limit: 50,
			offset: 0,
		}))
	};
	let answer = harness
		.as_app(query::Run {
			query: bucket(trends_query(
				DateRange::between(at(0, 0), at(2, 0)),
				false,
				None,
			)),
		})
		.await
		.unwrap();
	let QueryResult::Actors(page) = answer.result else {
		panic!("expected actors");
	};
	assert_eq!(
		page.actors.len(),
		0,
		"anonymous sign-ups have no person yet"
	);

	// With an identified person behind the id, the bucket names her.
	harness.store(vec![identify("ada", "ada", &at(0, 8))]).await;
	let answer = harness
		.as_app(query::Run {
			query: bucket(trends_query(
				DateRange::between(at(0, 0), at(2, 0)),
				false,
				None,
			)),
		})
		.await
		.unwrap();
	let QueryResult::Actors(page) = answer.result else {
		panic!("expected actors");
	};
	assert_eq!(page.actors.len(), 1, "ada's person is in the bucket");
	let names: Vec<String> = page.actors[0].distinct_ids.clone();
	assert!(names.contains(&"ada".to_owned()), "{names:?}");

	// One group of a broken down trend names the people in it.
	for (plan, expected) in [("pro", 1), ("free", 0)] {
		let answer = harness
			.as_app(query::Run {
				query: Query::Actors(Box::new(ActorsQuery {
					query: trends_query(
						DateRange::between(at(0, 0), at(2, 0)),
						false,
						Some(Breakdown::event("plan")),
					),
					point: ActorPoint::Bucket {
						series: 0,
						bucket: "2026-11-09T00:00:00".into(),
						breakdown_value: Some(json!(plan)),
					},
					limit: 50,
					offset: 0,
				})),
			})
			.await
			.unwrap();
		let QueryResult::Actors(page) = answer.result else {
			panic!("expected actors");
		};
		assert_eq!(page.actors.len(), expected, "{plan}");
	}
}

async fn a_property_filter_cannot_carry_sql(harness: Harness) {
	harness
		.store(vec![
			event("note", "ada", &at(0, 9), &json!({"plan": "pro"})),
			event("note", "grace", &at(0, 9), &json!({"plan": "free"})),
		])
		.await;
	let notes = |filter: PropertyFilter| {
		Query::Events(EventsQuery {
			range: DateRange::between(at(0, 0), at(1, 0)),
			event: None,
			filters: vec![filter],
			columns: Vec::new(),
			limit: 50,
			cursor: None,
		})
	};
	// A property name carrying SQL reads a property of that name, which
	// nothing has: the name is a bound parameter, never SQL.
	let answer = harness
		.as_app(query::Run {
			query: notes(PropertyFilter {
				source: FilterSource::Event,
				key: "plan') OR 1=1 --".into(),
				operator: Operator::Equals,
				value: Some(json!("anything")),
			}),
		})
		.await
		.unwrap();
	let QueryResult::Events(page) = answer.result else {
		panic!("expected events");
	};
	assert_eq!(page.events, [] as [EventRow; 0]);

	// The value side is bound too: a value with SQL matches nothing.
	let answer = harness
		.as_app(query::Run {
			query: notes(PropertyFilter::event(
				"plan",
				Operator::Equals,
				json!("pro' OR '1'='1"),
			)),
		})
		.await
		.unwrap();
	let QueryResult::Events(page) = answer.result else {
		panic!("expected events");
	};
	assert_eq!(page.events.len(), 0);

	// And the honest filter still matches exactly one.
	let answer = harness
		.as_app(query::Run {
			query: notes(PropertyFilter::event(
				"plan",
				Operator::Equals,
				json!("pro"),
			)),
		})
		.await
		.unwrap();
	let QueryResult::Events(page) = answer.result else {
		panic!("expected events");
	};
	assert_eq!(page.events.len(), 1);
	assert_eq!(page.events[0].distinct_id, "ada");
}

/// How many of the plan seeds an event filter on `plan` or `seats` keeps.
async fn kept(harness: &Harness, filter: PropertyFilter) -> f64 {
	let Query::Trends(mut trends) =
		trends_query(DateRange::between(at(0, 0), at(1, 0)), false, None)
	else {
		unreachable!("a trends query");
	};
	trends.filters = vec![filter];
	run_trends(harness, Query::Trends(trends))
		.await
		.series
		.iter()
		.map(|series| series.total)
		.sum()
}

async fn filters_compare_properties_by_their_type(harness: Harness) {
	harness
		.store(vec![
			event(
				"signed_up",
				"ada",
				&at(0, 9),
				&json!({"plan": "pro", "seats": 5, "beta": true}),
			),
			event(
				"signed_up",
				"grace",
				&at(0, 10),
				&json!({"plan": "free", "seats": 20}),
			),
			event(
				"signed_up",
				"linus",
				&at(0, 11),
				&json!({"plan": "a lot", "seats": "1.5"}),
			),
			// Neither property: only "not equals" and "is not set" keep it.
			event("signed_up", "kay", &at(0, 12), &json!({})),
		])
		.await;

	let filter = |key: &str, operator, value: serde_json::Value| PropertyFilter {
		source: FilterSource::Event,
		key: key.into(),
		operator,
		value: (!value.is_null()).then_some(value),
	};

	for (key, operator, value, expected) in [
		("plan", Operator::Equals, json!("pro"), 1.0),
		("plan", Operator::NotEquals, json!("pro"), 3.0),
		("seats", Operator::Equals, json!(5), 1.0),
		("seats", Operator::Equals, json!("5"), 0.0),
		("beta", Operator::Equals, json!(true), 1.0),
		("plan", Operator::Contains, json!("PR"), 1.0),
		("seats", Operator::GreaterThan, json!(4.5), 2.0),
		("seats", Operator::LessThan, json!(5), 1.0),
		// Text that isn't a number doesn't fail the query.
		("plan", Operator::GreaterThan, json!(1), 0.0),
		("plan", Operator::IsSet, json!(null), 3.0),
		("plan", Operator::IsNotSet, json!(null), 1.0),
	] {
		let count = kept(&harness, filter(key, operator, value.clone())).await;
		assert_eq!(count, expected, "{key} {operator:?} {value}");
	}
}

async fn session_filters_compare_by_the_columns_type(harness: Harness) {
	let (long, bounce) = (Uuid::from_bytes([3; 16]), Uuid::from_bytes([4; 16]));
	harness
		.store(vec![
			pageview(
				"ada",
				long,
				&at(0, 9),
				"https://app.example/",
				"https://google.com/",
			),
			pageview("ada", long, &at(0, 10), "https://app.example/pricing", ""),
			pageview("grace", bounce, &at(0, 9), "https://app.example/", ""),
		])
		.await;

	for (source, key, operator, value, expected) in [
		(
			FilterSource::Session,
			"browser",
			Operator::Equals,
			json!("Chrome"),
			2.0,
		),
		(
			FilterSource::Session,
			"browser",
			Operator::Contains,
			json!("chro"),
			2.0,
		),
		(
			FilterSource::Session,
			"utm_source",
			Operator::NotEquals,
			json!("google"),
			1.0,
		),
		(
			FilterSource::Session,
			"utm_source",
			Operator::IsSet,
			json!(null),
			1.0,
		),
		(
			FilterSource::Session,
			"pageview_count",
			Operator::Equals,
			json!(2),
			1.0,
		),
		(
			FilterSource::Session,
			"duration_ms",
			Operator::GreaterThan,
			json!(1_000),
			1.0,
		),
		(
			FilterSource::Session,
			"is_bounce",
			Operator::Equals,
			json!(true),
			1.0,
		),
		// The sessions that hold an event with the property.
		(
			FilterSource::Event,
			"$pathname",
			Operator::Equals,
			json!("/pricing"),
			1.0,
		),
	] {
		let filter = PropertyFilter {
			source,
			key: key.into(),
			operator,
			value: (!value.is_null()).then(|| value.clone()),
		};
		let answer = harness
			.as_app(query::Run {
				query: Query::WebOverview(WebQuery {
					range: DateRange::between(at(0, 0), at(1, 0)),
					compare: false,
					filters: vec![filter.clone()],
					table_limit: 5,
				}),
			})
			.await
			.unwrap_or_else(|error| panic!("{key} {operator:?} {value}: {error}"));
		let QueryResult::WebOverview(web) = answer.result else {
			panic!("expected the web overview");
		};
		assert_eq!(web.sessions.value, expected, "{key} {operator:?} {value}");

		// The same filter on a chart of events reads the sessions too.
		if source == FilterSource::Session {
			let Query::Trends(mut trends) =
				trends_query(DateRange::between(at(0, 0), at(1, 0)), false, None)
			else {
				unreachable!("a trends query");
			};
			trends.series = vec!["$pageview".into()];
			trends.math = Math::UniqueSessions;
			trends.filters = vec![filter];
			let trends = run_trends(&harness, Query::Trends(trends)).await;
			assert_eq!(
				trends.series[0].total, expected,
				"{key} {operator:?} {value}"
			);
		}
	}
}

/// Events of one instant are told apart by their UUIDs, so a page that ends
/// between them loses none.
async fn the_events_list_pages_through_one_instant(harness: Harness) {
	harness.store(vec![identify("ada", "ada", &at(0, 8))]).await;
	harness
		.store(
			(0..5)
				.map(|_| event("note", "ada", &at(0, 9), &json!({})))
				.collect(),
		)
		.await;

	let mut seen = Vec::new();
	let mut cursor = None;

	for _ in 0..3 {
		let answer = harness
			.as_app(query::Run {
				query: Query::Events(EventsQuery {
					range: DateRange::between(at(0, 0), at(1, 0)),
					event: Some("note".into()),
					filters: Vec::new(),
					columns: Vec::new(),
					limit: 2,
					cursor: cursor.take(),
				}),
			})
			.await
			.unwrap();
		let QueryResult::Events(page) = answer.result else {
			panic!("expected events");
		};

		for event in &page.events {
			let person = event.person_id.as_deref().expect("ada has a person");
			assert!(person.parse::<Uuid>().is_ok(), "{person} is a UUID");
			seen.push(event.uuid.clone());
		}

		cursor = page.next;
	}

	assert_eq!(seen.len(), 5);
	assert_eq!(cursor, None);
	seen.dedup();
	assert_eq!(seen.len(), 5, "no event comes twice");
}

async fn insights_and_dashboards_round_trip(harness: Harness) {
	let query = trends_query(DateRange::last_days(7), true, None);
	let saved = harness
		.as_app(query::CreateInsight {
			name: "Sign-ups, daily".into(),
			description: "Who joined this week".into(),
			query: query.clone(),
			created_by: "ada@example.com".into(),
		})
		.await
		.expect("the insight saves");
	assert_eq!(saved.name, "Sign-ups, daily");
	assert_eq!(saved.created_by, "ada@example.com");
	assert_eq!(saved.query, query);

	let listed = harness.as_app(query::Insights {}).await.unwrap();
	assert_eq!(listed.len(), 1);

	let updated = Box::pin(harness.as_app(query::UpdateInsight {
		id: saved.id,
		name: Some("Sign-ups".into()),
		description: None,
		query: None,
	}))
	.await
	.expect("the insight updates");
	assert_eq!(updated.name, "Sign-ups");
	assert_eq!(updated.description, "Who joined this week");

	let dashboard = harness
		.as_app(query::CreateDashboard {
			name: "Web overview".into(),
			tiles: query::web_overview_tiles(&[saved.id]),
		})
		.await
		.expect("the dashboard saves");
	assert_eq!(dashboard.tiles.len(), 1);
	assert_eq!(dashboard.tiles[0].insight, saved.id);

	let listed = harness.as_app(query::Dashboards {}).await.unwrap();
	assert_eq!(listed.len(), 1);

	harness
		.as_app(query::DeleteDashboard { id: dashboard.id })
		.await
		.expect("the dashboard deletes");
	assert_eq!(
		harness.as_app(query::Dashboards {}).await.unwrap(),
		[] as [DashboardView; 0]
	);

	harness
		.as_app(query::DeleteInsight { id: saved.id })
		.await
		.expect("the insight deletes");
	assert_eq!(
		harness.as_app(query::Insights {}).await.unwrap(),
		[] as [InsightView; 0]
	);

	// The default web overview is data an app can save as-is.
	let web_overview = query::web_overview_insights();
	assert_eq!(web_overview.len(), 4);
	assert_eq!(
		web_overview[0].0, "Web overview",
		"the first insight is the overview itself"
	);
	let tiles = query::web_overview_tiles(&[Uuid::nil(), Uuid::nil(), Uuid::nil(), Uuid::nil()]);
	assert_eq!(tiles.len(), 4, "one wide overview over three charts");
}

async fn the_writer_bumps_the_tick_once_per_window(harness: Harness) {
	let harness = harness.with_config(IngestConfig {
		refresh_seconds: 1,
		..IngestConfig::default()
	});
	harness
		.store(vec![event("note", "ada", &at(0, 9), &json!({}))])
		.await;
	let first = harness
		.tick()
		.await
		.expect("the first batch bumps the tick");
	assert_eq!(first.1, 1);

	// A batch inside the window doesn't bump again.
	harness
		.store(vec![event("note", "ada", &at(0, 10), &json!({}))])
		.await;
	assert_eq!(
		harness.tick().await,
		Some(first.clone()),
		"no bump inside the window"
	);

	// After the window, the tick moves and carries the events since.
	tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;
	harness
		.store(vec![event("note", "ada", &at(0, 11), &json!({}))])
		.await;
	let second = harness.tick().await.expect("the window passed");
	assert_ne!(second.0, first.0, "the tick moved");
	assert_eq!(second.1, 1, "the tick carries this window's events");
}

async fn a_run_reads_the_tick_so_watchers_rerun(harness: Harness) {
	harness
		.store(vec![event("signed_up", "ada", &at(0, 9), &json!({}))])
		.await;
	let identity = rpc::server::Identity::anonymous().with_caller(APP_CALLER.to_owned());
	let cx = rpc::QueryCx::new(harness.db.clone(), identity);
	let query = trends_query(DateRange::between(at(0, 0), at(1, 0)), false, None);
	query::Run { query }
		.run(&cx)
		.await
		.expect("the trend runs in process");
	let reads = cx.into_reads();
	let tables: Vec<String> = reads.iter().map(|read| read.table.to_string()).collect();

	assert!(
		tables.iter().any(|table| table == "ingest_ticks"),
		"the run reads the tick, so the live layer re-runs it: {tables:?}"
	);
	assert!(
		tables.iter().any(|table| table == "events"),
		"the run names the tables its SQL touches: {tables:?}"
	);
}

async fn only_the_app_runs_queries(harness: Harness) {
	let identity = rpc::server::Identity::anonymous();
	let cx = rpc::QueryCx::new(harness.db.clone(), identity);
	let error = query::Run {
		query: trends_query(DateRange::last_days(1), false, None),
	}
	.run(&cx)
	.await
	.expect_err("an anonymous caller is refused");
	assert!(error.to_string().contains("only the app"), "{error}");
}

async fn the_catalogue_lists_events_with_their_types_and_properties(harness: Harness) {
	harness
		.store(vec![
			event("note_saved", "ada", &at(0, 9), &json!({ "words": 412 })),
			event(
				"note_saved",
				"ada",
				&at(0, 10),
				&json!({ "words": 12, "pinned": true }),
			),
			event(
				"searched",
				"grace",
				&at(0, 11),
				&json!({ "query": "rust", "score": 0.5 }),
			),
		])
		.await;
	leptoskit_analytics::service::Catalogue::new(harness.db.clone())
		.register(vec![leptoskit_analytics::service::catalogue::SchemaInput {
			schema_id: leptoskit_analytics::schema_id("note_saved", &[("words", "u32")]),
			name: "note_saved".into(),
			fields: vec![("words".into(), "u32".into())],
		}])
		.await
		.expect("the schema registers");

	let definitions = harness
		.as_app(query::EventDefinitions {})
		.await
		.expect("the catalogue reads");
	assert_eq!(
		definitions
			.iter()
			.map(|definition| (definition.name.as_str(), definition.volume))
			.collect::<Vec<_>>(),
		[("note_saved", 2), ("searched", 1)],
		"most stored first"
	);
	assert_eq!(
		definitions[0].fields,
		Some(vec![("words".to_owned(), "u32".to_owned())])
	);
	assert_eq!(
		definitions[0].properties,
		[
			("pinned".to_owned(), "boolean".to_owned()),
			("words".to_owned(), "integer".to_owned())
		]
	);
	assert_eq!(definitions[1].fields, None, "untyped events have no fields");
	assert_eq!(
		definitions[1].properties,
		[
			("query".to_owned(), "string".to_owned()),
			("score".to_owned(), "number".to_owned())
		]
	);

	let cx = rpc::QueryCx::new(harness.db.clone(), rpc::server::Identity::anonymous());
	let error = query::EventDefinitions {}
		.run(&cx)
		.await
		.expect_err("only the app reads the catalogue");
	assert!(error.to_string().contains("only the app"), "{error}");
}

async fn the_tail_holds_what_the_writer_stored(harness: Harness) {
	harness
		.store(vec![
			event("note", "ada", &at(0, 9), &json!({ "n": 1 })),
			event("note", "grace", &at(0, 10), &json!({ "n": 2 })),
		])
		.await;
	let (events, latest, missed) = harness.ingest.tail().since(0);
	assert_eq!(events.len(), 2);
	assert_eq!(latest, 2);
	assert!(!missed);
	assert_eq!(events[0].name, "note");
	assert_eq!(events[0].properties["n"], 1);

	assert!(events[0].timestamp.starts_with("2026-11-09T09:00"));
}

/// A retention query keeps its cohort kind through JSON: the field must not
/// share the name of `Query`'s own `kind` tag, or the rpc `run` action and
/// saved insights can't read it back.
#[test]
fn a_retention_query_round_trips_through_json() {
	for kind in [RetentionKind::FirstTime, RetentionKind::Recurring] {
		let query = Query::Retention(RetentionQuery {
			range: DateRange::last_days(30),
			start_event: "signed_up".into(),
			return_event: "note_created".into(),
			kind,
			period: Interval::Week,
			periods: None,
			filters: Vec::new(),
			test_accounts: None,
		});
		let json = serde_json::to_value(&query).expect("serializes");

		assert_eq!(json["kind"], "retention");
		assert_eq!(
			serde_json::from_value::<Query>(json).expect("reads back"),
			query
		);
	}
}
