//! The engine behind the operations in [`super`]: running a plan's
//! statements, folding their rows into results, and the saved insights'
//! and dashboards' rows as views. Only the service compiles it.

pub(super) use std::collections::BTreeMap;
pub(super) use std::collections::BTreeSet;
pub(super) use std::time::Instant;

pub(super) use leptoskit_db::Dialect;
pub(super) use leptoskit_db::Read as _;
pub(super) use leptoskit_db::Statement;
pub(super) use leptoskit_db::Tracked;
pub(super) use leptoskit_db::Value;
pub(super) use leptoskit_rpc::server::Identity;
pub(super) use plan::Plan;
pub(super) use plan::Statement as Planned;

use super::*;
pub(super) use crate::query::Actor;
pub(super) use crate::query::ActorPoint as Point;
pub(super) use crate::query::ActorsPage;
pub(super) use crate::query::EventRow;
pub(super) use crate::query::EventsCursor;
pub(super) use crate::query::EventsPage;
pub(super) use crate::query::FunnelBreakdown;
pub(super) use crate::query::FunnelOrder;

pub(super) use crate::query::FunnelStepResult;
pub(super) use crate::query::FunnelsResult;
pub(super) use crate::query::Metric;
pub(super) use crate::query::NamedCount;
pub(super) use crate::query::QueryInfo;
pub(super) use crate::query::QueryResult;
pub(super) use crate::query::RetentionCohort;
pub(super) use crate::query::RetentionKind;

pub(super) use crate::query::RetentionResult;
pub(super) use crate::query::StatementInfo;
pub(super) use crate::query::TrendBucket;
pub(super) use crate::query::TrendSeries;
pub(super) use crate::query::TrendsResult;
pub(super) use crate::query::WebOverviewResult;
pub(super) use crate::service::tables;

/// A person key from a pulled row: the resolved person's UUID, or, for
/// events without one, the distinct id. Either way it sorts, so paging is
/// stable.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PersonKey {
	Person(Uuid),
	Distinct(String),
}

impl PersonKey {
	/// From a pulled row's value.
	pub(super) fn of(value: Option<&Value>) -> Option<Self> {
		match value? {
			Value::Uuid(uuid) => Some(Self::Person(*uuid)),
			Value::Bytes(bytes) => Uuid::from_slice(bytes).ok().map(Self::Person),
			Value::Text(text) => Some(match text.strip_prefix(plan::DISTINCT_ID_MARK) {
				Some(distinct_id) => Self::Distinct(distinct_id.to_owned()),
				None => Self::Person(text.parse().ok()?),
			}),
			_ => None,
		}
	}

	/// The person's UUID, when this is one: anonymous distinct ids have no
	/// person to show, so actors pages skip them.
	pub(super) fn uuid(&self) -> Option<Uuid> {
		match self {
			Self::Person(uuid) => Some(*uuid),
			Self::Distinct(_) => None,
		}
	}
}

/// What a run has read so far: each statement's SQL and timing, and how
/// many rows came back.
pub(super) struct Work {
	pub(super) info: QueryInfo,
	pub(super) rows_read: u64,
}

impl Work {
	/// The run's cost, once every statement came back.
	pub(super) fn finish(self, started: Instant) -> QueryInfo {
		QueryInfo {
			statements: self.info.statements,
			dialect: self.info.dialect,
			elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
			rows_scanned_hint: Some(self.rows_read),
		}
	}
}

/// One bound parameter, as the Workings drawer shows it.
pub(super) fn arg_info(value: &Value) -> serde_json::Value {
	match value {
		Value::Null => serde_json::Value::Null,
		Value::Bool(bool) => serde_json::Value::Bool(*bool),
		Value::Int(int) => serde_json::Value::from(*int),
		Value::Float(float) => serde_json::Value::from(*float),
		Value::Text(text) => serde_json::Value::from(text.clone()),
		Value::Bytes(bytes) => serde_json::Value::from(format!("{bytes:?}")),
		Value::Uuid(uuid) => serde_json::Value::from(uuid.to_string()),
		Value::Timestamp(at) => serde_json::Value::from(crate::service::persons::stamp(*at)),
		other => serde_json::Value::from(format!("{other:?}")),
	}
}

/// Runs one planned statement on the tracked connection, naming every
/// table its SQL may touch so the live layer can re-run the query.
pub(super) async fn run_read(
	db: &Tracked<leptoskit_db::Db>,
	statement: &Planned,
) -> rpc::Result<(Vec<Vec<Value>>, u64)> {
	let read = Statement::new(statement.sql.clone(), statement.args.clone())
		.reads::<tables::Event>()
		.reads::<tables::Person>()
		.reads::<tables::PersonOverride>()
		.reads::<tables::PersonDistinctId>()
		.reads::<tables::Session>();
	let started = Instant::now();
	let rows = tokio::time::timeout(plan::QUERY_TIMEOUT, read.fetch(db))
		.await
		.map_err(|_| rpc::Error::server("the query took over its timeout"))?
		.map_err(|error| rpc::Error::server(error.to_string()))?;
	Ok((
		rows,
		u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
	))
}

/// A planned statement, run and recorded: what it read, and when it ran.
pub(super) async fn run_statement(
	db: &Tracked<leptoskit_db::Db>,
	statement: &Planned,
	work: &mut Work,
) -> rpc::Result<Vec<Vec<Value>>> {
	let (rows, elapsed_ms) = run_read(db, statement).await?;
	work.info.statements.push(StatementInfo {
		name: statement.name.clone(),
		sql: statement.sql.clone(),
		args: statement.args.iter().map(arg_info).collect(),
	});
	work.rows_read += rows.len() as u64;
	let _ = elapsed_ms;
	Ok(rows)
}

/// The one `ingest_ticks` read every insight query makes, so a watched
/// insight re-runs when the writer bumps the tick.
pub(super) async fn read_tick(db: &Tracked<leptoskit_db::Db>, dialect: Dialect) -> rpc::Result<()> {
	let statement = Statement::new(
		format!(
			"SELECT \"at\", \"events\" FROM \"ingest_ticks\" WHERE \"id\" = {}",
			placeholder(dialect, 1)
		),
		vec![Value::Int(1)],
	);
	let read = statement.reads::<tables::IngestTick>();
	tokio::time::timeout(plan::QUERY_TIMEOUT, read.fetch(db))
		.await
		.map_err(|_| rpc::Error::server("the query took over its timeout"))?
		.map_err(|error| rpc::Error::server(error.to_string()))?;
	Ok(())
}

/// The `n`th placeholder.
pub(super) fn placeholder(dialect: Dialect, n: usize) -> String {
	match dialect {
		Dialect::Postgres => format!("${n}"),
		Dialect::Sqlite => format!("?{n}"),
	}
}

/// The dialect's name, as the answer carries it.
pub(super) fn dialect_name(dialect: Dialect) -> String {
	match dialect {
		Dialect::Postgres => "postgres".to_owned(),
		Dialect::Sqlite => "sqlite".to_owned(),
	}
}

/// A plan error, as an rpc error.
pub(super) fn plan_error(error: &plan::PlanError) -> rpc::Error {
	rpc::Error::invalid(error.to_string())
}

/// A `Value` that holds an instant, either as written or as SQLite's text.
pub(super) fn timestamp_of(value: Option<&Value>) -> Option<leptoskit_db::Timestamp> {
	match value? {
		Value::Timestamp(at) => Some(*at),
		Value::Text(text) => crate::service::persons::parse_stamp(text),
		_ => None,
	}
}

/// A `Value` that holds a UUID, as either dialect returns one.
pub(super) fn uuid_of(value: Option<&Value>) -> Option<Uuid> {
	match value? {
		Value::Uuid(uuid) => Some(*uuid),
		Value::Bytes(bytes) => Uuid::from_slice(bytes).ok(),
		_ => None,
	}
}

/// A `Value` that holds text.
pub(super) fn text_of(value: Option<&Value>) -> Option<String> {
	match value? {
		Value::Text(text) => Some(text.clone()),
		Value::Uuid(uuid) => Some(uuid.to_string()),
		Value::Bytes(bytes) => Some(format!("{bytes:?}")),
		_ => None,
	}
}

/// A `Value` that holds a number.
pub(super) fn float_of(value: Option<&Value>) -> f64 {
	match value {
		Some(Value::Float(float)) => *float,
		Some(Value::Int(int)) => *int as f64,
		_ => 0.0,
	}
}

/// Folds one trend statement's rows into its series: one series when the
/// statement isn't broken down, one per top group plus `other` when it is.
/// Buckets fill from `starts`, so a chart has no holes.
pub(super) fn fold_series(
	rows: &[Vec<Value>],
	starts: &[String],
	event: &str,
	breakdown: Option<&crate::query::Breakdown>,
) -> Vec<TrendSeries> {
	let mut values: BTreeMap<(String, String), f64> = BTreeMap::new();

	for row in rows {
		let Some(bucket) = text_of(row.first()) else {
			continue;
		};
		let group = text_of(row.get(1)).unwrap_or_default();

		let value = float_of(row.get(if breakdown.is_some() { 2 } else { 1 }));
		*values.entry((bucket, group)).or_default() += value;
	}

	let Some(breakdown) = breakdown else {
		let buckets = fill(
			values
				.into_iter()
				.map(|((bucket, _), value)| (bucket, value)),
			starts,
		);
		let total = buckets.iter().map(|bucket| bucket.value).sum();
		return vec![TrendSeries {
			event: event.to_owned(),
			breakdown_value: None,
			buckets,
			total,
		}];
	};
	// The top groups, by their totals, and the rest as `other`.
	let limit = usize::try_from(breakdown.limit.max(1)).unwrap_or(usize::MAX);
	let mut totals: BTreeMap<String, f64> = BTreeMap::new();

	for ((_, group), value) in &values {
		*totals.entry(group.clone()).or_default() += *value;
	}

	let mut ranked: Vec<(String, f64)> = totals.into_iter().collect();
	ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
	let top: BTreeSet<String> = ranked
		.iter()
		.take(limit)
		.map(|(group, _)| group.clone())
		.collect();
	let mut kept: BTreeMap<String, Vec<(String, f64)>> = BTreeMap::new();

	for ((bucket, group), value) in values {
		let group = if top.contains(&group) {
			group
		} else {
			"other".to_owned()
		};

		kept.entry(group).or_default().push((bucket, value));
	}

	// One series per kept group, ranked groups first, `other` last.
	let mut order: Vec<String> = ranked
		.iter()
		.take(limit)
		.map(|(group, _)| group.clone())
		.collect();

	if kept.contains_key("other") && ranked.len() > limit && !order.contains(&"other".to_owned()) {
		order.push("other".to_owned());
	}

	order
		.into_iter()
		.filter_map(|group| {
			let points = kept.get(&group)?;
			let buckets = fill(points.iter().cloned(), starts);
			let total = buckets.iter().map(|bucket| bucket.value).sum();
			Some(TrendSeries {
				event: event.to_owned(),
				breakdown_value: if group == "other" {
					None
				} else {
					Some(serde_json::Value::from(group))
				},

				buckets,
				total,
			})
		})
		.collect()
}

/// One series' buckets, oldest first, gaps zero.
pub(super) fn fill(
	points: impl Iterator<Item = (String, f64)>,
	starts: &[String],
) -> Vec<TrendBucket> {
	let by_bucket: BTreeMap<String, f64> = points.collect();
	starts
		.iter()
		.map(|start| TrendBucket {
			start: start.clone(),
			value: by_bucket.get(start).copied().unwrap_or_default(),
		})
		.collect()
}

/// What one person's events say about a funnel: which steps they reached,
/// when they entered, and their first step's breakdown group.
pub(super) struct Walker {
	entry: leptoskit_db::Timestamp,
	reached: usize,
	group: Option<String>,
	finished_at: Option<leptoskit_db::Timestamp>,
}

/// Walks the funnel's pulled rows, one person at a time, in time order,
/// and answers each person's walk.
pub(super) fn walk_funnel(
	steps: &[String],
	window_seconds: u64,
	order: FunnelOrder,
	rows: &[Vec<Value>],
	strict_rows: Option<&[Vec<Value>]>,
) -> BTreeMap<PersonKey, Walker> {
	let mut by_person: BTreeMap<PersonKey, Vec<(String, leptoskit_db::Timestamp, Option<String>)>> =
		BTreeMap::new();

	for row in rows {
		let Some(person) = PersonKey::of(row.first()) else {
			continue;
		};
		let Some(name) = text_of(row.get(1)) else {
			continue;
		};
		let Some(at) = timestamp_of(row.get(2)) else {
			continue;
		};
		let group = text_of(row.get(3));
		by_person.entry(person).or_default().push((name, at, group));
	}
	let source = if order == FunnelOrder::Strict {
		strict_rows.unwrap_or(rows)
	} else {
		rows
	};

	if order == FunnelOrder::Strict {
		let mut strict: BTreeMap<
			PersonKey,
			Vec<(String, leptoskit_db::Timestamp, Option<String>)>,
		> = BTreeMap::new();

		for row in source {
			let Some(person) = PersonKey::of(row.first()) else {
				continue;
			};
			let Some(name) = text_of(row.get(1)) else {
				continue;
			};
			let Some(at) = timestamp_of(row.get(2)) else {
				continue;
			};
			let group = text_of(row.get(3));

			strict.entry(person).or_default().push((name, at, group));
		}

		return strict
			.into_iter()
			.filter_map(|(person, events)| {
				walk_person(&person, events, steps, window_seconds, order)
					.map(|walker| (person, walker))
			})
			.collect();
	}

	by_person
		.into_iter()
		.filter_map(|(person, events)| {
			walk_person(&person, events, steps, window_seconds, order)
				.map(|walker| (person, walker))
		})
		.collect()
}

/// One person's walk: how far they got, and when.
pub(super) fn walk_person(
	_person: &PersonKey,
	mut events: Vec<(String, leptoskit_db::Timestamp, Option<String>)>,
	steps: &[String],
	window_seconds: u64,
	order: FunnelOrder,
) -> Option<Walker> {
	events.sort_by_key(|a| a.1);
	let entry = events
		.iter()
		.find(|(name, ..)| name == &steps[0])
		.map(|(_, at, group)| (*at, group.clone()))?;
	let window = entry.0 + chrono::Duration::seconds(window_seconds as i64);
	let mut reached = 1usize;
	let mut last = entry.0;

	if order == FunnelOrder::Strict {
		// The next step must be this person's very next event.
		let entry_index = events
			.iter()
			.position(|(name, ..)| name == &steps[0])
			.unwrap_or(0);

		for (offset, step) in steps.iter().skip(1).enumerate() {
			let index = entry_index + 1 + offset;

			match events.get(index) {
				Some((name, at, _)) if name == step && *at <= window => {
					reached += 1;
					last = *at;
				}

				_ => break,
			}
		}
	} else if order == FunnelOrder::Unordered {
		let within: BTreeSet<&String> = events
			.iter()
			.filter(|(_, at, _)| *at >= entry.0 && *at <= window)
			.map(|(name, ..)| name)
			.collect();

		for step in steps.iter().skip(1) {
			if within.contains(step) {
				reached += 1;
			} else {
				break;
			}
		}

		if reached == steps.len() {
			last = events
				.iter()
				.filter(|(_, at, _)| *at >= entry.0 && *at <= window)
				.map(|(_, at, _)| *at)
				.max()
				.unwrap_or(last);
		}
	} else {
		for (offset, step) in steps.iter().skip(1).enumerate() {
			let index = 1 + offset;
			let found = events[index..]
				.iter()
				.find(|(name, at, _)| name == step && *at >= last && *at <= window)
				.map(|(_, at, _)| *at);

			match found {
				Some(at) => {
					reached += 1;
					last = at;
				}
				None => break,
			}
		}
	}

	Some(Walker {
		entry: entry.0,
		reached,
		group: entry.1,
		finished_at: (reached == steps.len()).then_some(last),
	})
}

/// Folds a funnel query's answer from its pulled rows.
pub(super) fn fold_funnel(
	funnels: &crate::query::FunnelsQuery,
	steps: &[String],
	window_seconds: u64,
	order: FunnelOrder,
	rows: &[Vec<Value>],
	strict_rows: Option<&[Vec<Value>]>,
) -> FunnelsResult {
	let walks = walk_funnel(steps, window_seconds, order, rows, strict_rows);
	let entered = walks.len() as u64;
	let mut step_counts = vec![0u64; steps.len()];
	let mut seconds: Vec<f64> = Vec::new();

	for walker in walks.values() {
		for (index, count) in step_counts.iter_mut().enumerate() {
			if walker.reached > index {
				*count += 1;
			}
		}

		if let Some(finished) = walker.finished_at {
			seconds.push((finished - walker.entry).num_milliseconds() as f64 / 1_000.0);
		}
	}

	let rate = |count: u64| {
		if entered == 0 {
			0.0
		} else {
			count as f64 / entered as f64
		}
	};
	let steps_result: Vec<FunnelStepResult> = steps
		.iter()
		.enumerate()
		.map(|(index, name)| {
			let count = step_counts[index];
			let before = if index == 0 {
				entered
			} else {
				step_counts[index - 1]
			};

			FunnelStepResult {
				name: name.clone(),
				count,
				conversion_rate: rate(count),
				drop_off: before.saturating_sub(count),
			}
		})
		.collect();
	let mut breakdown = Vec::new();

	if let Some(breakdown_by) = funnels.breakdown.as_ref() {
		let limit = breakdown_by.limit.max(1);

		let mut groups: BTreeMap<String, Vec<&Walker>> = BTreeMap::new();

		for walker in walks.values() {
			let group = walker.group.clone().unwrap_or_default();
			groups.entry(group).or_default().push(walker);
		}

		let mut ranked: Vec<(String, usize)> = groups
			.iter()
			.map(|(group, walkers)| (group.clone(), walkers.len()))
			.collect();
		ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
		let top: BTreeSet<String> = ranked
			.iter()
			.take(usize::try_from(limit).unwrap_or(usize::MAX))
			.map(|(group, _)| group.clone())
			.collect();

		for (group, walkers) in &groups {
			if !top.contains(group) && ranked.len() > usize::try_from(limit).unwrap_or(usize::MAX) {
				continue;
			}
			let label = if group.is_empty()
				&& ranked.len() > usize::try_from(limit).unwrap_or(usize::MAX)
			{
				"other".to_owned()
			} else {
				group.clone()
			};
			let group_counts = fold_funnel_group(walkers.iter().copied(), steps.len());

			let group_entered = group_counts.first().copied().unwrap_or(0);
			let group_steps: Vec<FunnelStepResult> = steps
				.iter()
				.enumerate()
				.map(|(index, name)| {
					let count = group_counts[index];
					let before = if index == 0 {
						group_entered
					} else {
						group_counts[index - 1]
					};

					FunnelStepResult {
						name: name.clone(),
						count,
						conversion_rate: if group_entered == 0 {
							0.0
						} else {
							count as f64 / group_entered as f64
						},

						drop_off: before.saturating_sub(count),
					}
				})
				.collect();
			breakdown.push(FunnelBreakdown {
				value: serde_json::Value::from(label),
				steps: group_steps,
			});
		}
	}

	FunnelsResult {
		overall_conversion: rate(*step_counts.last().unwrap_or(&0)),
		median_seconds_to_convert: median(&mut seconds),
		steps: steps_result,
		breakdown,
	}
}

/// Per-step counts of one breakdown group's walkers.
pub(super) fn fold_funnel_group<'a>(
	walkers: impl Iterator<Item = &'a Walker>,
	step_count: usize,
) -> Vec<u64> {
	let mut counts = vec![0u64; step_count];

	for walker in walkers {
		for (index, count) in counts.iter_mut().enumerate() {
			if walker.reached > index {
				*count += 1;
			}
		}
	}

	counts
}

/// The median of a list, taking the mean of the middle two on an even
/// count, and sorting the slice in place.
pub(super) fn median(values: &mut [f64]) -> Option<f64> {
	if values.is_empty() {
		return None;
	}

	values.sort_by(f64::total_cmp);
	Some(if values.len() % 2 == 1 {
		values[values.len() / 2]
	} else {
		f64::midpoint(values[values.len() / 2 - 1], values[values.len() / 2])
	})
}

/// Each cohort's members, by period index: everyone who did the start
/// event in that period, or, for first-time retention, only those for whom
/// it was the first period they ever did it. The rows are the cohort
/// statement's `(person, period)` pairs, history included.
pub(super) fn cohort_members(
	kind: RetentionKind,
	period_starts: &[String],
	cohort_rows: &[Vec<Value>],
) -> Vec<BTreeSet<PersonKey>> {
	let mut started: BTreeMap<PersonKey, BTreeSet<String>> = BTreeMap::new();

	for row in cohort_rows {
		if let (Some(person), Some(label)) = (PersonKey::of(row.first()), text_of(row.get(1))) {
			started.entry(person).or_default().insert(label);
		}
	}

	let mut members = vec![BTreeSet::new(); period_starts.len()];

	for (person, labels) in started {
		// Labels are wall-clock text, so they sort as time does.
		let joined: Vec<&String> = match kind {
			RetentionKind::FirstTime => labels.first().into_iter().collect(),
			RetentionKind::Recurring => labels.iter().collect(),
		};

		for label in joined {
			if let Some(index) = period_starts.iter().position(|start| start == label) {
				members[index].insert(person.clone());
			}
		}
	}

	members
}

/// The periods, by index, each person did the return event in.
pub(super) fn return_periods(
	period_starts: &[String],
	return_rows: &[Vec<Value>],
) -> BTreeMap<PersonKey, BTreeSet<usize>> {
	let mut returned: BTreeMap<PersonKey, BTreeSet<usize>> = BTreeMap::new();

	for row in return_rows {
		if let (Some(person), Some(label)) = (PersonKey::of(row.first()), text_of(row.get(1)))
			&& let Some(index) = period_starts.iter().position(|start| *start == label)
		{
			returned.entry(person).or_default().insert(index);
		}
	}

	returned
}

/// Folds a retention query's answer from its cohort and returns rows: one
/// cohort per period the range holds, each followed for `periods` periods
/// or to the range's end, whichever comes first.
pub(super) fn fold_retention(
	period: crate::query::Interval,
	kind: RetentionKind,
	periods: u32,
	period_starts: &[String],
	cohort_rows: &[Vec<Value>],
	return_rows: &[Vec<Value>],
) -> RetentionResult {
	let members = cohort_members(kind, period_starts, cohort_rows);
	let returned = return_periods(period_starts, return_rows);
	let follow = usize::try_from(periods)
		.unwrap_or(usize::MAX)
		.saturating_add(1);
	let cohorts = members
		.iter()
		.enumerate()
		.map(|(index, people)| {
			let length = follow.min(period_starts.len() - index);
			let mut returns = vec![0u64; length];
			for periods in people.iter().filter_map(|person| returned.get(person)) {
				for (offset, count) in returns.iter_mut().enumerate() {
					if periods.contains(&(index + offset)) {
						*count += 1;
					}
				}
			}

			RetentionCohort {
				start: period_starts[index].clone(),
				size: people.len() as u64,
				returns,
			}
		})
		.collect();
	RetentionResult {
		period,
		kind,
		cohorts,
	}
}

/// One dimension's setter: where its counts land in the answer.
pub(super) type WebTable = (&'static str, fn(&mut WebOverviewResult, Vec<NamedCount>));

/// The web overview's dimensions, as the answer's tables name them.
pub(super) const WEB_DIMENSIONS: &[WebTable] = &[
	("entry_pathname", |web, counts| web.entry_pages = counts),
	("exit_pathname", |web, counts| web.exit_pages = counts),
	("referrer_domain", |web, counts| web.referrers = counts),
	("channel", |web, counts| web.channels = counts),
	("utm_source", |web, counts| web.utm_sources = counts),
	("utm_campaign", |web, counts| web.utm_campaigns = counts),
	("device_type", |web, counts| web.devices = counts),
	("browser", |web, counts| web.browsers = counts),
	("os", |web, counts| web.operating_systems = counts),
];

/// Folds the web overview's answer from its sessions, pages, and tables.
pub(super) fn fold_web(
	web: &crate::query::WebQuery,
	table_limit: u32,
	stats_rows: &[Vec<Value>],
	previous_rows: Option<&[Vec<Value>]>,
	pages_rows: &[Vec<Value>],
	dimension_rows: &[Vec<Value>],
) -> WebOverviewResult {
	let _ = web;
	let stats = stats_rows.first();
	let previous = previous_rows.and_then(|rows| rows.first());
	let metric = |index: usize, divide: f64| {
		let value = float_of(stats.and_then(|row| row.get(index))) / divide;
		let previous = previous
			.and_then(|row| row.get(index))
			.map(|value| float_of(Some(value)) / divide);
		Metric {
			value,
			previous,
			delta: delta(value, previous),
		}
	};
	let mut result = WebOverviewResult {
		visitors: metric(2, 1.0),
		pageviews: metric(1, 1.0),
		sessions: metric(0, 1.0),
		bounce_rate: metric(3, float_of(stats.and_then(|row| row.first())).max(1.0)),
		avg_session_duration_seconds: metric(
			4,
			float_of(stats.and_then(|row| row.first())).max(1.0) * 1_000.0,
		),
		..WebOverviewResult::default()
	};
	result.top_pages = counts_of(pages_rows, table_limit, |row| NamedCount {
		name: text_of(row.first()).unwrap_or_default(),
		count: float_of(row.get(1)) as u64,
	});

	for (dimension, setter) in WEB_DIMENSIONS {
		let counts: Vec<NamedCount> = dimension_rows
			.iter()
			.filter(|row| text_of(row.first()).as_deref() == Some(dimension))
			.take(usize::try_from(table_limit).unwrap_or(usize::MAX))
			.map(|row| NamedCount {
				name: text_of(row.get(1)).unwrap_or_default(),
				count: float_of(row.get(2)) as u64,
			})
			.collect();
		setter(&mut result, counts);
	}

	result
}

/// A value against its previous, as a relative change: none when there's
/// no previous, from zero when there was none before.
pub(super) fn delta(value: f64, previous: Option<f64>) -> Option<f64> {
	previous.map(|previous| {
		if previous == 0.0 {
			if value == 0.0 { 0.0 } else { 1.0 }
		} else {
			(value - previous) / previous
		}
	})
}

/// A table's counts, already ordered by the SQL, cut to its limit.
pub(super) fn counts_of(
	rows: &[Vec<Value>],
	limit: u32,
	count: impl Fn(&Vec<Value>) -> NamedCount,
) -> Vec<NamedCount> {
	rows.iter()
		.take(usize::try_from(limit).unwrap_or(usize::MAX))
		.map(count)
		.collect()
}

/// Folds one page of the events list. The rows carry the timestamp and
/// uuid first — the order and the cursor read them — then the columns the
/// query asked to show.
pub(super) fn fold_events(query: &crate::query::EventsQuery, rows: &[Vec<Value>]) -> EventsPage {
	let limit = query.limit.clamp(1, crate::query::EventsQuery::MAX_LIMIT) as usize;
	let page_rows = rows.get(..limit).unwrap_or(rows);
	let columns = if query.columns.is_empty() {
		plan::EVENT_COLUMNS
	} else {
		query.columns.as_slice()
	};

	// The uuid and the timestamp ride first for the order and the cursor;
	// the page's own list of columns follows, without them.
	let shown: Vec<&crate::query::EventColumn> = columns
		.iter()
		.filter(|column| {
			!matches!(
				column,
				crate::query::EventColumn::Uuid | crate::query::EventColumn::Timestamp
			)
		})
		.collect();
	let events: Vec<EventRow> = page_rows
		.iter()
		.filter_map(|row| {
			let at = timestamp_of(row.first())?;
			let uuid = match row.get(1) {
				Some(Value::Uuid(id)) => id.to_string(),
				Some(Value::Bytes(bytes)) => Uuid::from_slice(bytes)
					.map(|id| id.to_string())
					.unwrap_or_default(),
				Some(Value::Text(text)) => text.clone(),
				_ => String::new(),
			};

			let mut event = EventRow {
				uuid,
				name: String::new(),
				distinct_id: String::new(),
				person_id: None,
				timestamp: crate::service::persons::stamp(at),
				session_id: None,
				properties: serde_json::Value::Null,
				source: None,
			};
			for (index, column) in shown.iter().enumerate() {
				let value = row.get(index + 2);
				match column {
					crate::query::EventColumn::Name => {
						event.name = text_of(value).unwrap_or_default();
					}
					crate::query::EventColumn::DistinctId => {
						event.distinct_id = text_of(value).unwrap_or_default();
					}
					crate::query::EventColumn::PersonId => {
						event.person_id = uuid_of(value).map(|uuid| uuid.to_string());
					}
					crate::query::EventColumn::SessionId => {
						event.session_id = value
							.and_then(|value| uuid_of(Some(value)))
							.map(|uuid| uuid.to_string());
					}
					crate::query::EventColumn::Properties => {
						event.properties = match value {
							Some(Value::Text(text)) => {
								serde_json::from_str(text).unwrap_or_default()
							}
							Some(Value::Json(json)) => json.clone(),
							_ => serde_json::Value::Null,
						}
					}
					crate::query::EventColumn::Source => {
						event.source = match value {
							Some(Value::Int(int)) => Some(*int),
							_ => None,
						}
					}
					// The timestamp and the uuid came first.
					crate::query::EventColumn::Uuid | crate::query::EventColumn::Timestamp => {}
				}
			}

			Some(event)
		})
		.collect();

	let next = (rows.len() > limit && !page_rows.is_empty())
		.then(|| {
			// The cursor is the last row of this page, which the next page
			// continues after.
			let last = &page_rows[page_rows.len() - 1];
			Some(EventsCursor {
				timestamp: crate::service::persons::stamp(timestamp_of(last.first())?),
				uuid: match last.get(1) {
					Some(Value::Uuid(id)) => id.to_string(),
					Some(Value::Bytes(bytes)) => Uuid::from_slice(bytes).ok()?.to_string(),
					Some(Value::Text(text)) => text.clone(),
					_ => return None,
				},
			})
		})
		.and_then(|inner| inner);
	EventsPage { events, next }
}

/// The people a point of another query names, running its plan for its
/// rows: a trend bucket's statement, or a funnel's or retention's walk.
pub(super) async fn actors_people(
	db: &Tracked<leptoskit_db::Db>,
	actors: &crate::query::ActorsQuery,
	planned: &Plan,
	work: &mut Work,
) -> rpc::Result<Vec<Uuid>> {
	match (&actors.point, planned) {
		(Point::Bucket { .. }, Plan::Actors(statement)) => {
			let rows = run_statement(db, statement, work).await?;
			Ok(rows.iter().filter_map(|row| uuid_of(row.first())).collect())
		}
		(
			Point::FunnelStep { step } | Point::FunnelDropOff { after: step },
			Plan::Funnels {
				pull,
				strict_pull,
				steps,
				window_seconds,
				order,
			},
		) => {
			let rows = run_statement(db, pull, work).await?;
			let strict_rows = match strict_pull {
				Some(strict) => Some(run_statement(db, strict, work).await?),
				None => None,
			};

			let walks = walk_funnel(
				steps,
				*window_seconds,
				*order,
				&rows,
				strict_rows.as_deref(),
			);
			let keep = usize::try_from(*step).unwrap_or(usize::MAX);
			let drop_off = matches!(actors.point, Point::FunnelDropOff { .. });
			Ok(walks
				.into_iter()
				.filter(|(_, walker)| {
					if drop_off {
						walker.reached == keep
					} else {
						walker.reached >= keep
					}
				})
				.filter_map(|(person, _)| person.uuid())
				.collect())
		}
		(
			Point::RetentionCell {
				start_period,
				return_period,
			},
			Plan::Retention {
				cohort,
				returns,
				kind,
				period_starts,
				..
			},
		) => {
			let cohort_rows = run_statement(db, cohort, work).await?;
			let return_rows = run_statement(db, returns, work).await?;
			// The cell's people, as the retention fold counts them: the
			// cohort's members who did the return event that many periods
			// after their cohort's start.
			let start = usize::try_from(*start_period).unwrap_or(usize::MAX);
			let members = cohort_members(*kind, period_starts, &cohort_rows);
			let Some(people) = members.get(start) else {
				return Ok(Vec::new());
			};
			let target =
				start.saturating_add(usize::try_from(*return_period).unwrap_or(usize::MAX));
			let returned = return_periods(period_starts, &return_rows);
			Ok(people
				.iter()
				.filter(|person| {
					returned
						.get(*person)
						.is_some_and(|periods| periods.contains(&target))
				})
				.filter_map(PersonKey::uuid)
				.collect())
		}
		_ => Ok(Vec::new()),
	}
}

/// The persons behind the people, as one page: their rows and their
/// distinct ids, in the people's own order.
pub(super) async fn persons_page(
	db: &Tracked<leptoskit_db::Db>,
	people: Vec<Uuid>,
	limit: u32,
	offset: u32,
) -> rpc::Result<ActorsPage> {
	let limit = usize::try_from(limit.clamp(1, crate::query::ActorsQuery::MAX_LIMIT)).unwrap_or(50);
	let offset = usize::try_from(offset).unwrap_or(0);
	let page: Vec<Uuid> = people
		.iter()
		.skip(offset)
		.take(limit + 1)
		.copied()
		.collect();

	if page.is_empty() {
		return Ok(ActorsPage::default());
	}
	let next = if page.len() > limit {
		Some(u32::try_from(offset + limit).unwrap_or(u32::MAX))
	} else {
		None
	};

	let page = &page[..limit.min(page.len())];
	let dialect = db.dialect();
	let mut rows = Vec::new();

	for chunk in page.chunks(100) {
		let placeholders = chunk
			.iter()
			.enumerate()
			.map(|(index, person)| {
				let _ = person;
				placeholder(dialect, index + 1)
			})
			.collect::<Vec<_>>()
			.join(", ");
		let args = chunk
			.iter()
			.map(|person| Value::Uuid(*person))
			.collect::<Vec<_>>();
		let read = Statement::new(
			format!(
				"SELECT \"id\", \"properties\", \"created_at\", \"is_identified\" FROM \
				 \"persons\" WHERE \"id\" IN ({placeholders})"
			),
			args,
		)
		.reads::<tables::Person>();
		let found = read
			.fetch(db)
			.await
			.map_err(|error| rpc::Error::server(error.to_string()))?;

		rows.extend(found);
	}

	let mut by_id: BTreeMap<Uuid, (String, serde_json::Value, bool, String)> = BTreeMap::new();

	for row in rows {
		let Some(id) = uuid_of(row.first()) else {
			continue;
		};

		let properties = match row.get(1) {
			Some(Value::Text(text)) => serde_json::from_str(text).unwrap_or_default(),
			_ => serde_json::Value::Null,
		};

		let created =
			timestamp_of(row.get(2)).map_or_else(String::new, crate::service::persons::stamp);
		let identified = matches!(row.get(3), Some(Value::Bool(true) | Value::Int(1)));
		by_id.insert(id, (id.to_string(), properties, identified, created));
	}

	let mut distinct_ids: BTreeMap<Uuid, Vec<String>> = BTreeMap::new();

	for chunk in page.chunks(100) {
		let placeholders = chunk
			.iter()
			.enumerate()
			.map(|(index, _)| placeholder(dialect, index + 1))
			.collect::<Vec<_>>()
			.join(", ");
		let args = chunk
			.iter()
			.map(|person| Value::Uuid(*person))
			.collect::<Vec<_>>();
		let read = Statement::new(
			format!(
				"SELECT \"person_id\", \"distinct_id\" FROM \"person_distinct_ids\" WHERE \
				 \"person_id\" IN ({placeholders})"
			),
			args,
		)
		.reads::<tables::PersonDistinctId>();
		let found = read
			.fetch(db)
			.await
			.map_err(|error| rpc::Error::server(error.to_string()))?;

		for row in found {
			if let (Some(person), Some(id)) = (uuid_of(row.first()), text_of(row.get(1))) {
				distinct_ids.entry(person).or_default().push(id);
			}
		}
	}

	let actors = page
		.iter()
		.filter_map(|id| {
			let (uuid, properties, identified, created) = by_id.get(id)?;
			Some(Actor {
				id: uuid.clone(),
				distinct_ids: distinct_ids.get(id).cloned().unwrap_or_default(),
				properties: properties.clone(),
				is_identified: *identified,
				created_at: created.clone(),
			})
		})
		.collect();
	Ok(ActorsPage { actors, next })
}

/// Refuses anyone but the app, as the person reads do.
pub(super) fn app_only(identity: &Identity) -> Result<(), rpc::Error> {
	if identity.caller.as_deref() != Some(rpc::server::APP_CALLER) {
		return Err(rpc::Error::forbidden(
			"only the app runs queries and manages insights: call this from its server, with the \
			 service's token",
		));
	}

	Ok(())
}

/// The insight's row, as the view.
pub(super) fn insight_view(row: tables::Insight) -> Option<InsightView> {
	Some(InsightView {
		id: row.id,
		name: row.name,
		description: row.description,
		query: serde_json::from_str(&row.query).ok()?,
		created_by: row.created_by,
		created_at: crate::service::persons::stamp(row.created_at),
		updated_at: crate::service::persons::stamp(row.updated_at),
	})
}

/// The dashboard's row, as the view.
pub(super) fn dashboard_view(row: tables::Dashboard) -> Option<DashboardView> {
	Some(DashboardView {
		id: row.id,
		name: row.name,
		tiles: serde_json::from_str(&row.tiles).ok()?,
		created_at: crate::service::persons::stamp(row.created_at),
		updated_at: crate::service::persons::stamp(row.updated_at),
	})
}

/// Refuses a name that isn't 1 to 200 bytes of anything.
///
/// # Errors
///
/// [`rpc::Error::invalid`] saying so.
pub(super) fn check_name(name: &str) -> Result<(), rpc::Error> {
	if name.trim().is_empty() || name.len() > 200 {
		return Err(rpc::Error::invalid("a name is 1 to 200 bytes"));
	}

	Ok(())
}

/// How many recent events [`event_definitions`] reads per name for their
/// property keys.
pub(super) const SAMPLED_EVENTS: i64 = 20;

/// A JSON value's type, as [`EventDefinitionView::properties`] names it.
pub(super) fn json_type(value: &serde_json::Value) -> String {
	match value {
		serde_json::Value::Null => "null",
		serde_json::Value::Bool(_) => "boolean",

		serde_json::Value::Number(number) if number.is_i64() || number.is_u64() => "integer",
		serde_json::Value::Number(_) => "number",
		serde_json::Value::String(_) => "string",
		serde_json::Value::Array(_) => "array",
		serde_json::Value::Object(_) => "object",
	}
	.to_owned()
}
