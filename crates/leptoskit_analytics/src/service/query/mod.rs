//! The insights engine (§10): the `run` operation turns a [`Query`] into
//! SQL per dialect, answers with series, steps, grids, and pages beside
//! [`QueryInfo`] — the SQL it ran and its timing, for the Workings drawer
//! — and re-runs as events arrive, because every query reads the writer's
//! one `ingest_ticks` row.
//!
//! The same module holds the saved insights and dashboards (§10), and the
//! `live_events` stream (§11, minimal) over the writer's tail ring.
//!
//! Every operation here is app-only, like the person reads: the admin app
//! reaches them through its app's server, which presents the service's
//! token and has already checked the acting person's roles (§18).

#[cfg(feature = "service")]
pub mod dialect;
#[cfg(feature = "service")]
mod engine;
#[cfg(feature = "service")]
pub mod plan;

#[cfg(feature = "service")]
use engine::*;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use crate::query::Answer;

/// Runs a query, answering its result beside the SQL it ran and its
/// timing.
///
/// # Errors
///
/// [`rpc::Error`] when the caller isn't the app, the query can't be
/// planned, or a statement fails or takes over the timeout.
#[rpc::query(service = "analytics")]
pub async fn run(cx: &rpc::QueryCx, query: crate::query::Query) -> rpc::Result<Answer> {
	app_only(cx.identity())?;
	let db = cx.db();
	let dialect = db.dialect();

	// The one tick every insight reads, so the live layer re-runs this
	// query at most once per refresh window (§10 "Live, without
	// melting").
	read_tick(db, dialect).await?;

	let started = Instant::now();
	let planned =
		plan::plan(&query, leptoskit_db::now(), dialect).map_err(|error| plan_error(&error))?;
	let mut work = Work {
		info: QueryInfo {
			dialect: dialect_name(dialect),
			..QueryInfo::default()
		},
		rows_read: 0,
	};

	let result = match (&query, &planned) {
		(
			crate::query::Query::Trends(trends),
			Plan::Trends {
				current,
				previous,
				starts,
				previous_starts,
				math: _,
			},
		) => {
			let mut series = Vec::new();
			for (trend_series, statement) in trends.series.iter().zip(current) {
				let rows = run_statement(db, statement, &mut work).await?;
				series.extend(fold_series(
					&rows,
					starts,
					&trend_series.event,
					trends.breakdown.as_ref(),
				));
			}
			let mut previous_series = Vec::new();
			for (trend_series, statement) in trends.series.iter().zip(previous) {
				let rows = run_statement(db, statement, &mut work).await?;
				previous_series.extend(fold_series(
					&rows,
					previous_starts,
					&trend_series.event,
					trends.breakdown.as_ref(),
				));
			}
			QueryResult::Trends(TrendsResult {
				series,
				previous: previous_series,
			})
		}
		(
			crate::query::Query::Funnels(funnels),
			Plan::Funnels {
				pull,
				strict_pull,
				steps,
				window_seconds,
				order,
			},
		) => {
			let rows = run_statement(db, pull, &mut work).await?;
			let strict_rows = match strict_pull {
				Some(strict) => Some(run_statement(db, strict, &mut work).await?),
				None => None,
			};
			QueryResult::Funnels(fold_funnel(
				funnels,
				steps,
				*window_seconds,
				*order,
				&rows,
				strict_rows.as_deref(),
			))
		}
		(
			crate::query::Query::Retention(_),
			Plan::Retention {
				cohort,
				returns,
				period,
				kind,
				periods,
				period_starts,
			},
		) => {
			let cohort_rows = run_statement(db, cohort, &mut work).await?;
			let return_rows = run_statement(db, returns, &mut work).await?;
			QueryResult::Retention(fold_retention(
				*period,
				*kind,
				*periods,
				period_starts,
				&cohort_rows,
				&return_rows,
			))
		}
		(
			crate::query::Query::WebOverview(web),
			Plan::WebOverview {
				stats,
				previous_stats,
				pages,
				dimensions,
				table_limit,
			},
		) => {
			let stats_rows = run_statement(db, stats, &mut work).await?;
			let previous_rows = match previous_stats {
				Some(previous) => Some(run_statement(db, previous, &mut work).await?),
				None => None,
			};
			let pages_rows = run_statement(db, pages, &mut work).await?;
			let dimension_rows = run_statement(db, dimensions, &mut work).await?;
			QueryResult::WebOverview(Box::new(fold_web(
				web,
				*table_limit,
				&stats_rows,
				previous_rows.as_deref(),
				&pages_rows,
				&dimension_rows,
			)))
		}
		(crate::query::Query::Events(events), Plan::Events { page }) => {
			let rows = run_statement(db, page, &mut work).await?;
			QueryResult::Events(fold_events(events, &rows))
		}
		(crate::query::Query::Actors(actors), plan) => {
			let people = actors_people(db, actors, plan, &mut work).await?;
			let page = if people.is_empty() {
				ActorsPage::default()
			} else {
				persons_page(db, people, actors.limit, actors.offset).await?
			};
			QueryResult::Actors(page)
		}
		_ => {
			return Err(rpc::Error::server("the plan and the query disagree"));
		}
	};

	let info = work.finish(started);
	Ok(Answer { info, result })
}

/// An insight, as the operations answer with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct InsightView {
	pub id: Uuid,
	pub name: String,
	pub description: String,
	/// The query the engine runs.
	pub query: crate::query::Query,
	/// Who created it, as the app's server named the acting admin.
	pub created_by: String,
	pub created_at: String,
	pub updated_at: String,
}

/// Saves an insight: a query, named, with who made it.
///
/// # Errors
///
/// [`rpc::Error`] when the caller isn't the app, the query JSON doesn't
/// parse, or the write fails.
#[rpc::mutation(service = "analytics")]
pub async fn create_insight(
	cx: &rpc::MutationCx,
	name: String,
	#[serde(default)] description: String,
	query: crate::query::Query,
	#[serde(default)] created_by: String,
) -> rpc::Result<InsightView> {
	app_only(cx.identity())?;
	check_name(&name)?;
	let now = leptoskit_db::now();
	let row = tables::NewInsight {
		id: Uuid::new_v4(),
		name,
		description,
		query: serde_json::to_string(&query)
			.map_err(|error| rpc::Error::server(error.to_string()))?,
		created_by,
		created_at: now,
		updated_at: now,
	}
	.insert(cx.tx())
	.await?;
	insight_view(row).ok_or_else(|| rpc::Error::server("the saved query doesn't parse"))
}

/// Updates an insight's name, description, or query.
///
/// # Errors
///
/// [`rpc::Error`] when there's no insight with that id, or the write
/// fails.
#[rpc::mutation(service = "analytics")]
pub async fn update_insight(
	cx: &rpc::MutationCx,
	id: Uuid,
	#[serde(default)] name: Option<String>,
	#[serde(default)] description: Option<String>,
	#[serde(default)] query: Option<crate::query::Query>,
) -> rpc::Result<InsightView> {
	app_only(cx.identity())?;
	if let Some(name) = name.as_deref() {
		check_name(name)?;
	}
	let row = tables::Insight::query()
		.filter(|insight| insight.id.eq(id))
		.first(cx.tx())
		.await?
		.ok_or_else(|| rpc::Error::invalid("no insight with that id"))?;
	let now = leptoskit_db::now();
	let row = tables::NewInsight {
		id: row.id,
		name: name.unwrap_or(row.name),
		description: description.unwrap_or(row.description),
		query: match query {
			Some(query) => {
				serde_json::to_string(&query)
					.map_err(|error| rpc::Error::server(error.to_string()))?
			}
			None => row.query,
		},
		created_by: row.created_by,
		created_at: row.created_at,
		updated_at: now,
	}
	.upsert(cx.tx(), |insight| insight.id)
	.await?;
	insight_view(row).ok_or_else(|| rpc::Error::server("the saved query doesn't parse"))
}

/// Deletes an insight. Dashboards that showed it keep the tile, pointing
/// at nothing.
///
/// # Errors
///
/// [`rpc::Error`] when the write fails.
#[rpc::mutation(service = "analytics")]
pub async fn delete_insight(cx: &rpc::MutationCx, id: Uuid) -> rpc::Result<()> {
	app_only(cx.identity())?;
	tables::Insight::query()
		.filter(|insight| insight.id.eq(id))
		.delete(cx.tx())
		.await?;
	Ok(())
}

/// Every insight, newest first.
///
/// # Errors
///
/// [`rpc::Error`] when the read fails.
#[rpc::query(service = "analytics")]
pub async fn insights(cx: &rpc::QueryCx) -> rpc::Result<Vec<InsightView>> {
	app_only(cx.identity())?;
	let rows = tables::Insight::query()
		.order_by(|insight| insight.created_at.desc())
		.all(cx.db())
		.await?;
	Ok(rows.into_iter().filter_map(insight_view).collect())
}

/// One insight.
///
/// # Errors
///
/// [`rpc::Error`] when the read fails.
#[rpc::query(service = "analytics")]
pub async fn insight(cx: &rpc::QueryCx, id: Uuid) -> rpc::Result<Option<InsightView>> {
	app_only(cx.identity())?;
	let row = tables::Insight::query()
		.filter(|insight| insight.id.eq(id))
		.first(cx.db())
		.await?;
	Ok(row.and_then(insight_view))
}

/// One tile of a dashboard: an insight, placed on the grid.
#[derive(
	Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Tile {
	/// The insight the tile shows.
	pub insight: Uuid,
	/// The tile's place on the grid, in grid units, from the top left.
	pub x: u16,
	pub y: u16,
	pub w: u16,
	pub h: u16,
}

/// A dashboard, as the operations answer with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DashboardView {
	pub id: Uuid,
	pub name: String,
	/// The tiles, in placement order.
	pub tiles: Vec<Tile>,
	pub created_at: String,
	pub updated_at: String,
}

/// Saves a dashboard: named tiles over insights, placed on a grid.
///
/// # Errors
///
/// [`rpc::Error`] when the caller isn't the app or the write fails.
#[rpc::mutation(service = "analytics")]
pub async fn create_dashboard(
	cx: &rpc::MutationCx,
	name: String,
	#[serde(default)] tiles: Vec<Tile>,
) -> rpc::Result<DashboardView> {
	app_only(cx.identity())?;
	check_name(&name)?;
	let now = leptoskit_db::now();
	let row = tables::NewDashboard {
		id: Uuid::new_v4(),
		name,
		tiles: serde_json::to_string(&tiles)
			.map_err(|error| rpc::Error::server(error.to_string()))?,
		created_at: now,
		updated_at: now,
	}
	.insert(cx.tx())
	.await?;
	dashboard_view(row).ok_or_else(|| rpc::Error::server("the saved tiles don't parse"))
}

/// Updates a dashboard's name or tiles.
///
/// # Errors
///
/// [`rpc::Error`] when there's no dashboard with that id, or the write
/// fails.
#[rpc::mutation(service = "analytics")]
pub async fn update_dashboard(
	cx: &rpc::MutationCx,
	id: Uuid,
	#[serde(default)] name: Option<String>,
	#[serde(default)] tiles: Option<Vec<Tile>>,
) -> rpc::Result<DashboardView> {
	app_only(cx.identity())?;
	if let Some(name) = name.as_deref() {
		check_name(name)?;
	}
	let row = tables::Dashboard::query()
		.filter(|dashboard| dashboard.id.eq(id))
		.first(cx.tx())
		.await?
		.ok_or_else(|| rpc::Error::invalid("no dashboard with that id"))?;
	let now = leptoskit_db::now();
	let row = tables::NewDashboard {
		id: row.id,
		name: name.unwrap_or(row.name),
		tiles: match tiles {
			Some(tiles) => {
				serde_json::to_string(&tiles)
					.map_err(|error| rpc::Error::server(error.to_string()))?
			}
			None => row.tiles,
		},
		created_at: row.created_at,
		updated_at: now,
	}
	.upsert(cx.tx(), |dashboard| dashboard.id)
	.await?;
	dashboard_view(row).ok_or_else(|| rpc::Error::server("the saved tiles don't parse"))
}

/// Deletes a dashboard. The insights it showed stay.
///
/// # Errors
///
/// [`rpc::Error`] when the write fails.
#[rpc::mutation(service = "analytics")]
pub async fn delete_dashboard(cx: &rpc::MutationCx, id: Uuid) -> rpc::Result<()> {
	app_only(cx.identity())?;
	tables::Dashboard::query()
		.filter(|dashboard| dashboard.id.eq(id))
		.delete(cx.tx())
		.await?;
	Ok(())
}

/// Every dashboard, newest first.
///
/// # Errors
///
/// [`rpc::Error`] when the read fails.
#[rpc::query(service = "analytics")]
pub async fn dashboards(cx: &rpc::QueryCx) -> rpc::Result<Vec<DashboardView>> {
	app_only(cx.identity())?;
	let rows = tables::Dashboard::query()
		.order_by(|dashboard| dashboard.created_at.desc())
		.all(cx.db())
		.await?;
	Ok(rows.into_iter().filter_map(dashboard_view).collect())
}

/// One dashboard.
///
/// # Errors
///
/// [`rpc::Error`] when the read fails.
#[rpc::query(service = "analytics")]
pub async fn dashboard(cx: &rpc::QueryCx, id: Uuid) -> rpc::Result<Option<DashboardView>> {
	app_only(cx.identity())?;
	let row = tables::Dashboard::query()
		.filter(|dashboard| dashboard.id.eq(id))
		.first(cx.db())
		.await?;
	Ok(row.and_then(dashboard_view))
}

/// The "Web overview" dashboard as data (§15): the queries its insights
/// hold, in tile order. An app that wants the dashboard saves these as
/// insights, then the dashboard itself — its own decision, never something
/// the service writes on its own.
#[must_use]
pub fn web_overview_insights() -> Vec<(&'static str, crate::query::Query)> {
	let last_7 = crate::query::DateRange::last_days(7);
	vec![
		(
			"Web overview",
			crate::query::Query::WebOverview(crate::query::WebQuery {
				range: last_7.clone(),
				compare: true,
				filters: Vec::new(),
				table_limit: crate::query::WebQuery::default_table_limit(),
			}),
		),
		(
			"Pageviews, last 7 days",
			crate::query::Query::Trends(crate::query::TrendsQuery {
				range: last_7.clone(),
				interval: crate::query::Interval::Day,
				series: vec!["$pageview".into()],
				filters: Vec::new(),
				math: crate::query::Math::Total,
				breakdown: None,
				compare: true,
				test_accounts: None,
			}),
		),
		(
			"Visitors, last 7 days",
			crate::query::Query::Trends(crate::query::TrendsQuery {
				range: last_7.clone(),
				interval: crate::query::Interval::Day,
				series: vec!["$pageview".into()],
				filters: Vec::new(),
				math: crate::query::Math::UniquePersons,
				breakdown: None,
				compare: true,
				test_accounts: None,
			}),
		),
		(
			"Signed up, last 7 days",
			crate::query::Query::Trends(crate::query::TrendsQuery {
				range: last_7,
				interval: crate::query::Interval::Day,
				series: vec!["signed_up".into()],
				filters: Vec::new(),
				math: crate::query::Math::UniquePersons,
				breakdown: None,
				compare: false,
				test_accounts: None,
			}),
		),
	]
}

/// The web overview's tiles over insights saved in
/// [`web_overview_insights`]'s order: one wide overview on top, three
/// charts under it.
#[must_use]
pub fn web_overview_tiles(insights: &[Uuid]) -> Vec<Tile> {
	let place = |index: usize, x: u16, y: u16, w: u16, h: u16| {
		insights.get(index).map(|insight| {
			Tile {
				insight: *insight,
				x,
				y,
				w,
				h,
			}
		})
	};
	[
		place(0, 0, 0, 4, 2),
		place(1, 0, 2, 2, 2),
		place(2, 2, 2, 1, 2),
		place(3, 3, 2, 1, 2),
	]
	.into_iter()
	.flatten()
	.collect()
}

/// One event as the live tail carries it: the event, with the matched
/// rate a second ago.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TailItem {
	#[serde(flatten)]
	pub event: crate::service::tail::TailEvent,
	/// Matching events in the last second, as far as the tail ring holds.
	pub rate: u64,
}

impl rpc::Resumable for TailItem {
	type Cursor = u64;

	fn cursor(&self) -> u64 {
		self.event.seq
	}
}

/// The live tail (§11, minimal): events as the writer stores them,
/// filtered server-side by event name and distinct id, each with the
/// matched rate. A reconnecting client resumes from its cursor; events
/// the ring no longer holds are gone, and the stream says where it
/// reached, so the page can say it may be missing some.
///
/// # Errors
///
/// [`rpc::Error`] when the caller isn't the app, or no writer is running.
#[rpc::stream(resumable, service = "analytics")]
pub async fn live_events(
	cx: &rpc::QueryCx,
	#[serde(default)] event: Option<String>,
	#[serde(default)] distinct_id: Option<String>,
	cursor: Option<u64>,
) -> rpc::Result<impl futures::Stream<Item = TailItem>> {
	use futures::StreamExt as _;
	app_only(cx.identity())?;
	let tail = cx.require::<super::Ingest>()?.tail();
	let cursor = cursor.unwrap_or_default();
	Ok(futures::stream::unfold(
		(tail, event, distinct_id, cursor),
		|(tail, event, distinct_id, mut cursor)| {
			async move {
				// Wake a few times a second, which a tail can read.
				tokio::time::sleep(std::time::Duration::from_millis(300)).await;
				let (events, latest, _missed) = tail.since(cursor);
				cursor = latest.max(cursor);
				let now = leptoskit_db::now();
				let rate = tail.rate(
					event.as_deref(),
					distinct_id.as_deref(),
					now,
					chrono::TimeDelta::seconds(1),
				);
				let items: Vec<TailItem> = events
					.into_iter()
					.filter(|tail_event| {
						event.as_deref().is_none_or(|name| tail_event.name == name)
							&& distinct_id
								.as_deref()
								.is_none_or(|id| tail_event.distinct_id == id)
					})
					.map(|tail_event| {
						TailItem {
							event: tail_event,
							rate,
						}
					})
					.collect();
				// An empty batch flattens to nothing and the poll continues.
				Some((
					futures::stream::iter(items),
					(tail, event, distinct_id, cursor),
				))
			}
		},
	)
	.flatten())
}

/// One event name the service has stored, as the catalogue knows it: what
/// the admin's series picker lists, and what its Workings drawer shows in
/// Emit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct EventDefinitionView {
	pub name: String,
	/// How many have been stored.
	pub volume: i64,
	pub first_seen: String,
	pub last_seen: String,
	/// The latest schema registered for it, when the app declares it as a
	/// Rust type (`#[derive(Event)]`): each property's name and type as
	/// spelled.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub fields: Option<Vec<(String, String)>>,
	/// The keys of the properties the latest few events carried, each with
	/// the JSON type its values had (`string`, `integer`, `number`,
	/// `boolean`, `array`, `object`), sorted by key. For an event without a
	/// type, it's what a derive could be written from.
	pub properties: Vec<(String, String)>,
}

/// The event catalogue: every event name stored, most stored first, with
/// its typed schema when it has one and the property keys recent events
/// carried.
///
/// # Errors
///
/// [`rpc::Error`] when the caller isn't the app, or a read fails.
#[rpc::query(service = "analytics")]
pub async fn event_definitions(cx: &rpc::QueryCx) -> rpc::Result<Vec<EventDefinitionView>> {
	app_only(cx.identity())?;
	let db = cx.db();
	let dialect = db.dialect();
	read_tick(db, dialect).await?;
	let definitions = tables::EventDefinition::query()
		.order_by(|definition| definition.volume.desc())
		.all(db)
		.await?;
	let schemas = tables::EventSchema::query()
		.order_by(|schema| schema.last_registered.asc())
		.all(db)
		.await?;
	let mut latest: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();

	for schema in schemas {
		if let Ok(fields) = serde_json::from_str::<Vec<(String, String)>>(&schema.fields) {
			// Ordered oldest first, so the last one written wins.
			latest.insert(schema.name, fields);
		}
	}

	let mut views = Vec::with_capacity(definitions.len());

	for definition in definitions {
		let statement = Statement::new(
			format!(
				"SELECT \"properties\" FROM \"events\" WHERE \"name\" = {} ORDER BY \"timestamp\" \
				 DESC LIMIT {SAMPLED_EVENTS}",
				placeholder(dialect, 1)
			),
			vec![Value::Text(definition.name.clone())],
		)
		.reads::<tables::Event>();
		let rows = tokio::time::timeout(plan::QUERY_TIMEOUT, statement.fetch(db))
			.await
			.map_err(|_| rpc::Error::server("the query took over its timeout"))?
			.map_err(|error| rpc::Error::server(error.to_string()))?;
		let mut properties: BTreeMap<String, String> = BTreeMap::new();

		for row in rows {
			let Some(Value::Text(text)) = row.first() else {
				continue;
			};
			let Ok(serde_json::Value::Object(object)) = serde_json::from_str(text) else {
				continue;
			};

			for (key, value) in object {
				properties.entry(key).or_insert_with(|| json_type(&value));
			}
		}

		views.push(EventDefinitionView {
			fields: latest.get(&definition.name).cloned(),
			name: definition.name,
			volume: definition.volume,
			first_seen: super::persons::stamp(definition.first_seen),
			last_seen: super::persons::stamp(definition.last_seen),
			properties: properties.into_iter().collect(),
		});
	}

	Ok(views)
}
