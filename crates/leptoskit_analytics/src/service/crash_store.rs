//! Where crash reports come in, and how they're grouped and kept.
//!
//! Anyone can send a report, so every one is treated as if it were made up:
//!
//! - It's read as a [`crash::Reports`], which refuses a field it doesn't
//!   declare and has no field for free text.
//! - Everyone who isn't the app's own server shares one allowance
//!   ([`Config::everyone`]), and a smaller one for crashes not seen before
//!   ([`Config::new_issues`]).
//! - The tables have a ceiling: [`Config::max_issues`] issues, each with its
//!   newest [`Config::max_reports`] reports, and
//!   [`Config::max_everyone_reports`] together. When they're full, the issue
//!   that the fewest visits met makes way, and the oldest report of the
//!   issue with the most.
//! - Only the app's server can report a crash of the server, so nobody else
//!   can add to one, or push one out.
//!
//! What's refused is counted and recorded as an ingestion warning.

use std::cmp::Ordering;
use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use std::time::Instant;

use chrono::TimeDelta;
use leptoskit_axum::axum;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::extract::Request;
use leptoskit_axum::axum::extract::State;
use leptoskit_axum::axum::http::HeaderValue;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::axum::http::header;
use leptoskit_axum::axum::response::IntoResponse;
use leptoskit_axum::axum::response::Response;
use leptoskit_axum::axum::routing::post;
use leptoskit_db::Connection as _;
use leptoskit_db::Db;
use leptoskit_db::DbError;
use leptoskit_db::Dialect;
use leptoskit_db::Read as _;
use leptoskit_db::Statement;
use leptoskit_db::Timestamp;
use leptoskit_db::Tx;
use leptoskit_db::Value;
use leptoskit_rpc::server::APP_CALLER;
use leptoskit_rpc::server::Identify;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;
use uuid::Uuid;

use super::crash_names;
use super::crash_names::NamesError;
use super::limits::Limiter;
use super::limits::Rate;
use super::managed;
use super::persons::placeholder;
use super::serve::error_response;
use crate::crash;
use crate::crash::Platform;
use crate::crash::Report;

/// The largest request body, which is never compressed.
pub const MAX_BODY_BYTES: usize = 64 << 10;

/// The oldest crash a report can be about: one kept on a device that was
/// offline.
const MAX_AGE: TimeDelta = TimeDelta::days(7);

/// The most times one report can say its crash happened.
const MAX_TIMES: u32 = 1_000;

/// How often old crashes are deleted.
const PRUNE_EVERY: Duration = Duration::from_hours(1);

/// How many of the app's own functions make two stacks the same crash.
const GROUPED_FRAMES: usize = 3;

/// Where function names start that aren't the app's own.
const NOT_THE_APP: &[&str] = &[
	"std::",
	"core::",
	"alloc::",
	"rust_",
	"__",
	"leptoskit",
	"wasm_bindgen",
	"js_sys::",
	"web_sys::",
	"tokio::",
	"futures",
	"axum::",
	"tower",
	"hyper",
	"serde",
];

/// Which crash reports are taken, and how long they're kept.
///
/// With the defaults, everyone but the app's server can fill at most about
/// 80 MB of the database, whatever they send: 5,000 reports of at most 14 KB,
/// with their issues and indexes. The server's own reports have no stack and
/// are under 1 KB each, at most 100 for each line that panics.
#[derive(Clone, Copy, Debug)]
pub struct Config {
	/// How many days a crash is kept after it happened. 0 takes no reports,
	/// and deletes those already kept.
	pub days: u32,
	/// Reports from everyone but the app's server, together.
	pub everyone: Rate,
	/// Reports of crashes not seen before, from everyone but the app's
	/// server.
	pub new_issues: Rate,
	/// The most issues kept.
	pub max_issues: u32,
	/// The most reports kept for one issue. Later ones replace the oldest,
	/// and all of them are counted.
	pub max_reports: u32,
	/// The most reports kept from everyone but the app's server, of all
	/// issues together. The issue with the most loses its oldest, so many
	/// reports of one crash don't push out the few of another.
	pub max_everyone_reports: u32,
}

impl Default for Config {
	fn default() -> Self {
		Self {
			days: 90,
			everyone: Rate {
				per_second: 20.0,
				burst: 200.0,
			},
			new_issues: Rate {
				per_second: 50.0 / 3_600.0,
				burst: 50.0,
			},
			max_issues: 1_000,
			max_reports: 100,
			max_everyone_reports: 5_000,
		}
	}
}

/// What a request's reports came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
	pub stored: u32,
	/// Reports an earlier attempt already stored.
	pub duplicates: u32,
	/// Reports over an allowance: not stored, and not worth sending again.
	pub rate_limited: u32,
}

/// Stores crash reports in the service's database.
#[derive(Clone)]
pub struct Crashes(Arc<Inner>);

struct Inner {
	db: Db,
	config: Config,
	everyone: Limiter,
	new_issues: Limiter,
	/// Reports refused since the last [`Crashes::prune`].
	refused: AtomicU32,
	/// Held while a report is written, so two of one crash don't race.
	writing: tokio::sync::Mutex<()>,
}

impl Crashes {
	/// Starts storing to `db`, and deleting what's older than
	/// [`Config::days`] every hour, until the last clone is dropped.
	pub fn start(db: Db, config: Config) -> Self {
		let crashes = Self(Arc::new(Inner {
			db,
			config,
			everyone: Limiter::new(config.everyone),
			new_issues: Limiter::new(config.new_issues),
			refused: AtomicU32::new(0),
			writing: tokio::sync::Mutex::new(()),
		}));
		tokio::spawn(prune_hourly(Arc::downgrade(&crashes.0)));
		crashes
	}

	/// Stores `reports`, received at `now`, each in a transaction of its own.
	/// `is_app` is whether the app's server sent them.
	pub async fn store(
		&self,
		reports: Vec<Report>,
		is_app: bool,
		now: Timestamp,
	) -> Result<Stored, DbError> {
		self.store_with(reports, is_app, now, None).await
	}

	async fn store_with(
		&self,
		reports: Vec<Report>,
		is_app: bool,
		now: Timestamp,
		admission: Option<&managed::Admission>,
	) -> Result<Stored, DbError> {
		let mut stored = Stored::default();

		for mut report in reports {
			let is_allowed = is_app || self.0.everyone.take("", Instant::now());
			let outcome = if is_allowed {
				crash_names::name(&self.0.db, &mut report).await?;
				self.store_one(&report, is_app, now, admission).await?
			} else {
				Outcome::Limited
			};

			match outcome {
				Outcome::Stored => stored.stored += 1,
				Outcome::Duplicate => stored.duplicates += 1,
				Outcome::Limited => stored.rate_limited += 1,
			}
		}

		// The hourly self-hosted counter has no project generation. Never
		// carry managed requests into a later owner's warnings.
		if admission.is_none() {
			self.0.refused.fetch_add(stored.rate_limited, Relaxed);
		}

		Ok(stored)
	}

	async fn store_one(
		&self,
		report: &Report,
		is_app: bool,
		now: Timestamp,
		admission: Option<&managed::Admission>,
	) -> Result<Outcome, DbError> {
		let _writing = self.0.writing.lock().await;
		let tx = self.0.db.begin().await?;
		let outcome = self.write(&tx, report, is_app, now).await?;

		if outcome == Outcome::Stored {
			managed::commit(tx, admission).await?;
		} else {
			tx.rollback().await?;
		}

		Ok(outcome)
	}

	async fn write(
		&self,
		tx: &Tx,
		report: &Report,
		is_app: bool,
		now: Timestamp,
	) -> Result<Outcome, DbError> {
		let id = Value::Uuid(Uuid::from_bytes(report.id.0));
		let session = Value::Uuid(Uuid::from_bytes(report.session.0));
		let issue = Value::Uuid(issue_id(report, is_app));
		let at = Value::Timestamp(now - TimeDelta::seconds(report.ago.into()).min(MAX_AGE));

		let known = "SELECT 1 FROM \"crash_reports\" WHERE \"id\" = ?1";

		if !fetch(tx, known, vec![id.clone()]).await?.is_empty() {
			return Ok(Outcome::Duplicate);
		}

		let seen = "SELECT \"status\", \"last_version\", \"resolved_version\" FROM \
		            \"crash_issues\" WHERE \"id\" = ?1";
		let seen = fetch(tx, seen, vec![issue.clone()]).await?;
		let seen = seen.first().map(Vec::as_slice);

		if seen.is_none() {
			let is_allowed = is_app || self.0.new_issues.take("", Instant::now());

			if !is_allowed || !self.make_room(tx, is_app).await? {
				return Ok(Outcome::Limited);
			}
		}

		let version = report.version.as_str();
		let newest = match seen {
			Some([_, Value::Text(last), _]) if !is_newer(version, last) => last,
			_ => version,
		};
		let is_back = matches!(
			seen,
			Some([Value::Text(status), _, Value::Text(fixed)])
				if status == "resolved" && !is_newer(fixed, version)
		);

		let visited = "SELECT 1 FROM \"crash_reports\" WHERE \"issue_id\" = ?1 AND \"session\" = \
		               ?2 LIMIT 1";
		let visited = fetch(tx, visited, vec![issue.clone(), session.clone()]).await?;
		let sessions = i64::from(visited.is_empty());

		let (least, greatest) = match tx.dialect() {
			Dialect::Postgres => ("LEAST", "GREATEST"),
			Dialect::Sqlite => ("MIN", "MAX"),
		};
		let count = format!(
			"INSERT INTO \"crash_issues\" (\"id\", \"server\", \"kind\", \"error\", \"culprit\", \
			 \"status\", \"first_seen\", \"last_seen\", \"first_version\", \"last_version\", \
			 \"sessions\", \"times\") VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6, ?6, ?7, ?7, ?8, ?9) \
			 ON CONFLICT (\"id\") DO UPDATE SET \"first_seen\" = \
			 {least}(\"crash_issues\".\"first_seen\", excluded.\"first_seen\"), \"last_seen\" = \
			 {greatest}(\"crash_issues\".\"last_seen\", excluded.\"last_seen\"), \"last_version\" \
			 = excluded.\"last_version\", \"sessions\" = \"crash_issues\".\"sessions\" + \
			 excluded.\"sessions\", \"times\" = \"crash_issues\".\"times\" + excluded.\"times\""
		);
		let args = vec![
			issue.clone(),
			Value::Bool(is_app),
			Value::Text(report.kind.as_str().to_owned()),
			Value::Text(report.error.as_str().to_owned()),
			Value::Text(culprit(report)),
			at.clone(),
			Value::Text(newest.to_owned()),
			Value::Int(sessions),
			Value::Int(report.times.clamp(1, MAX_TIMES).into()),
		];
		run(tx, &count, args).await?;

		if is_back {
			let reopen = "UPDATE \"crash_issues\" SET \"status\" = 'open', \"reopened_at\" = ?2 \
			              WHERE \"id\" = ?1";
			run(tx, reopen, vec![issue.clone(), at.clone()]).await?;
		}

		let keep = "INSERT INTO \"crash_reports\" (\"id\", \"issue_id\", \"session\", \"at\", \
		            \"report\") VALUES (?1, ?2, ?3, ?4, ?5)";
		let args = vec![
			id,
			issue.clone(),
			session,
			at,
			Value::Text(report.to_json()),
		];
		run(tx, keep, args).await?;

		let replace = "DELETE FROM \"crash_reports\" WHERE \"issue_id\" = ?1 AND \"id\" NOT IN \
		               (SELECT \"id\" FROM \"crash_reports\" WHERE \"issue_id\" = ?1 ORDER BY \
		               \"at\" DESC, \"id\" DESC LIMIT ?2)";
		let args = vec![issue, Value::Int(self.0.config.max_reports.into())];
		run(tx, replace, args).await?;

		if !is_app {
			self.replace_oldest(tx).await?;
		}

		Ok(Outcome::Stored)
	}

	/// Keeps the reports from everyone but the app's server within
	/// [`Config::max_everyone_reports`].
	async fn replace_oldest(&self, tx: &Tx) -> Result<(), DbError> {
		let kept = "SELECT \"issue_id\", COUNT(*) FROM \"crash_reports\" JOIN \"crash_issues\" ON \
		            \"crash_issues\".\"id\" = \"issue_id\" WHERE \"server\" = ?1 GROUP BY \
		            \"issue_id\" ORDER BY COUNT(*) DESC, \"issue_id\"";
		let kept = fetch(tx, kept, vec![Value::Bool(false)]).await?;
		let total: i64 = kept
			.iter()
			.filter_map(|issue| match issue.as_slice() {
				[_, Value::Int(reports)] => Some(reports),
				_ => None,
			})
			.sum();
		let over = total - i64::from(self.0.config.max_everyone_reports);
		let most = kept.into_iter().flatten().next();

		if let Some(issue) = most.filter(|_| over > 0) {
			let oldest = "DELETE FROM \"crash_reports\" WHERE \"id\" IN (SELECT \"id\" FROM \
			              \"crash_reports\" WHERE \"issue_id\" = ?1 ORDER BY \"at\", \"id\" LIMIT ?2)";
			run(tx, oldest, vec![issue, Value::Int(over)]).await?;
		}

		Ok(())
	}

	/// Makes room for one more issue, and answers whether there is any. The
	/// open issue that the fewest visits met goes first, so a flood of
	/// made-up crashes replaces itself before anything people really meet.
	/// Only the app's server can push out the server's own.
	async fn make_room(&self, tx: &Tx, is_app: bool) -> Result<bool, DbError> {
		let rows = fetch(tx, "SELECT COUNT(*) FROM \"crash_issues\"", Vec::new()).await?;
		let max = i64::from(self.0.config.max_issues);

		if matches!(rows.first().map(Vec::as_slice), Some([Value::Int(count)]) if *count < max) {
			return Ok(true);
		}

		let least = "SELECT \"id\" FROM \"crash_issues\" WHERE \"server\" = ?1 OR \"server\" = ?2 \
		             ORDER BY \"server\", CASE \"status\" WHEN 'open' THEN 0 ELSE 1 END, \
		             \"sessions\", \"last_seen\" LIMIT 1";
		let least = fetch(tx, least, vec![Value::Bool(false), Value::Bool(is_app)]).await?;
		let Some(id) = least.into_iter().flatten().next() else {
			return Ok(false);
		};

		delete_issue(tx, id).await?;
		Ok(true)
	}

	/// Deletes every crash that happened more than [`Config::days`] before
	/// `now`, and records how many reports were refused since the last time.
	pub async fn prune(&self, now: Timestamp) -> Result<(), DbError> {
		let before = Value::Timestamp(now - TimeDelta::days(self.0.config.days.into()));
		let tx = self.0.db.begin().await?;
		let reports = "DELETE FROM \"crash_reports\" WHERE \"at\" <= ?1";
		run(&tx, reports, vec![before.clone()]).await?;
		let issues = "DELETE FROM \"crash_issues\" WHERE \"last_seen\" <= ?1";
		run(&tx, issues, vec![before]).await?;

		if self.0.config.days == 0 {
			crash_names::delete_old(&tx, 0).await?;
		}

		let refused = self.0.refused.swap(0, Relaxed);

		if refused > 0 {
			let warning = "INSERT INTO \"ingestion_warnings\" (\"id\", \"at\", \"reason\", \
			               \"count\", \"detail\") VALUES (?1, ?2, 'crashes_rate_limited', ?3, \
			               'more crash reports arrived than the service takes')";
			let args = vec![
				Value::Uuid(Uuid::new_v4()),
				Value::Timestamp(now),
				Value::Int(refused.into()),
			];
			run(&tx, warning, args).await?;
		}

		tx.commit().await
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
	Stored,
	Duplicate,
	Limited,
}

/// Prunes now and then every hour, while something still stores crashes.
async fn prune_hourly(crashes: Weak<Inner>) {
	let mut hours = tokio::time::interval(PRUNE_EVERY);

	loop {
		hours.tick().await;

		let Some(inner) = crashes.upgrade() else {
			return;
		};

		if let Err(error) = Crashes(inner).prune(leptoskit_db::now()).await {
			eprintln!("deleting old crash reports failed, and runs again in an hour: {error}");
		}
	}
}

/// Deletes an issue and its reports.
pub(super) async fn delete_issue(tx: &Tx, id: Value) -> Result<u64, DbError> {
	let reports = "DELETE FROM \"crash_reports\" WHERE \"issue_id\" = ?1";
	run(tx, reports, vec![id.clone()]).await?;
	run(
		tx,
		"DELETE FROM \"crash_issues\" WHERE \"id\" = ?1",
		vec![id],
	)
	.await
}

async fn fetch(tx: &Tx, sql: &str, args: Vec<Value>) -> Result<Vec<Vec<Value>>, DbError> {
	tx.fetch(statement(tx.dialect(), sql, args)).await
}

pub(super) async fn run(tx: &Tx, sql: &str, args: Vec<Value>) -> Result<u64, DbError> {
	tx.execute(statement(tx.dialect(), sql, args)).await
}

/// `sql`, whose arguments are written `?1`, `?2`, for `dialect`.
pub(super) fn statement(dialect: Dialect, sql: &str, args: Vec<Value>) -> Statement {
	let mut sql = sql.to_owned();

	for number in (1..=args.len()).rev() {
		sql = sql.replace(&format!("?{number}"), &placeholder(dialect, number));
	}

	Statement::new(sql, args)
}

/// The issue a report belongs to: a hash of what stays the same each time
/// one mistake crashes. That's the app's own functions nearest the crash, or
/// without their names, the line it was raised on, or without that, the
/// innermost function of this version.
fn issue_id(report: &Report, is_app: bool) -> Uuid {
	let mut hash = Sha256::new();
	let mut add = |part: &str| {
		hash.update(part);
		hash.update([0]);
	};

	add(if is_app { "server" } else { "client" });
	add(report.kind.as_str());
	add(report.error.as_str());

	let functions: Vec<&str> = app_functions(report).take(GROUPED_FRAMES).collect();

	if !functions.is_empty() {
		functions.into_iter().for_each(add);
	} else if let Some(place) = &report.place {
		add(place.file.as_str());
		add(&place.line.to_string());
	} else if let Some(function) = report.frames.first().and_then(|frame| frame.function) {
		add(report.version.as_str());
		add(&function.to_string());
	}

	let hash = hash.finalize();
	let mut id = [0; 16];
	id.copy_from_slice(&hash[..16]);
	Uuid::from_bytes(id)
}

/// The names of the app's own functions on the stack, innermost first.
fn app_functions(report: &Report) -> impl Iterator<Item = &str> {
	report
		.frames
		.iter()
		.filter_map(|frame| frame.symbol.as_ref())
		.map(crash::Symbol::as_str)
		.filter(|name| !NOT_THE_APP.iter().any(|start| name.starts_with(start)))
}

/// What to look at first: the line it was raised on, or the app's innermost
/// function.
fn culprit(report: &Report) -> String {
	let place = report.place.as_ref();

	place
		.map(|place| format!("{}:{}", place.file.as_str(), place.line))
		.or_else(|| app_functions(report).next().map(str::to_owned))
		.unwrap_or_default()
}

/// Whether version `left` came after `right`: by its numbers, and then a
/// release after its pre-releases.
fn is_newer(left: &str, right: &str) -> bool {
	fn parts(version: &str) -> (Vec<u64>, &str) {
		let version = version.split('+').next().unwrap_or_default();
		let (numbers, pre) = version.split_once('-').unwrap_or((version, ""));
		let numbers = numbers.split('.').map(|part| part.parse().unwrap_or(0));
		(numbers.collect(), pre)
	}

	let ((left, left_pre), (right, right_pre)) = (parts(left), parts(right));
	let by_pre = || match (left_pre, right_pre) {
		("", "") => Ordering::Equal,
		("", _) => Ordering::Greater,
		(_, "") => Ordering::Less,
		_ => left_pre.cmp(right_pre),
	};

	left.cmp(&right).then_with(by_pre) == Ordering::Greater
}

#[derive(Clone)]
struct CrashState {
	crashes: Crashes,
	identify: Arc<dyn Identify>,
}

/// `POST v1/crashes`, and `POST v1/crashes/names` for the app's server.
pub(super) fn routers(crashes: Crashes, identify: Arc<dyn Identify>) -> (Router, Router) {
	let state = CrashState { crashes, identify };
	let reports = Router::new()
		.route("/v1/crashes", post(receive))
		.with_state(state.clone());
	let names = Router::new()
		.route("/v1/crashes/names", post(receive_names))
		.with_state(state);
	(reports, names)
}

/// Takes a [`crash::Reports`] as JSON. No answer repeats anything that was
/// sent.
async fn receive(State(state): State<CrashState>, request: Request) -> Response {
	let now = leptoskit_db::now();
	let (parts, body) = request.into_parts();

	if state.crashes.0.config.days == 0 {
		return error_response(StatusCode::FORBIDDEN, "crash reports are turned off");
	}

	let Ok(identity) = state.identify.identify(&parts).await else {
		return error_response(StatusCode::UNAUTHORIZED, "the token isn't valid");
	};
	let is_app = identity.caller.as_deref() == Some(APP_CALLER);

	if parts.headers.contains_key(header::CONTENT_ENCODING) {
		return error_response(
			StatusCode::UNSUPPORTED_MEDIA_TYPE,
			"crash reports are sent uncompressed",
		);
	}

	let Ok(body) = axum::body::to_bytes(body, MAX_BODY_BYTES).await else {
		return error_response(StatusCode::PAYLOAD_TOO_LARGE, "the request is too large");
	};

	let admission = match managed::after_body(&parts).await {
		Ok(admission) => admission,
		Err(response) => return *response,
	};

	let Ok(reports) = serde_json::from_slice::<crash::Reports>(&body) else {
		return error_response(
			StatusCode::BAD_REQUEST,
			"a report has a field or a value that crash reports don't have",
		);
	};
	let reports = reports.reports.into_vec();

	if !is_app
		&& reports
			.iter()
			.any(|report| report.platform == Platform::Server)
	{
		return error_response(
			StatusCode::FORBIDDEN,
			"only the app's server reports the server's crashes",
		);
	}

	let sent = reports.len();

	match state
		.crashes
		.store_with(reports, is_app, now, admission)
		.await
	{
		Ok(stored) if sent > 0 && stored.rate_limited as usize == sent => retry_later(
			StatusCode::TOO_MANY_REQUESTS,
			"too many crash reports right now",
			"60",
		),
		Ok(stored) => axum::Json(stored).into_response(),
		Err(error) => {
			eprintln!("storing crash reports failed: {error}");
			retry_later(
				StatusCode::SERVICE_UNAVAILABLE,
				"the reports couldn't be stored",
				"1",
			)
		}
	}
}

/// Takes the file of function names that `lk build` wrote.
async fn receive_names(State(state): State<CrashState>, request: Request) -> Response {
	let (parts, body) = request.into_parts();

	if state.crashes.0.config.days == 0 {
		return error_response(StatusCode::FORBIDDEN, "crash reports are turned off");
	}

	let identity = state.identify.identify(&parts).await;

	if !identity.is_ok_and(|identity| identity.caller.as_deref() == Some(APP_CALLER)) {
		return error_response(
			StatusCode::FORBIDDEN,
			"only the app's server sends function names",
		);
	}

	let Ok(file) = axum::body::to_bytes(body, crash_names::MAX_BODY_BYTES).await else {
		return error_response(StatusCode::PAYLOAD_TOO_LARGE, "the file is too large");
	};

	let admission = match managed::after_body(&parts).await {
		Ok(admission) => admission,
		Err(response) => return *response,
	};

	match crash_names::store(&state.crashes.0.db, &file, leptoskit_db::now(), admission).await {
		Ok(()) => StatusCode::NO_CONTENT.into_response(),
		Err(NamesError::Unreadable) => error_response(
			StatusCode::BAD_REQUEST,
			"this isn't the `function-names` file of a release build",
		),
		Err(NamesError::Db(error)) => {
			eprintln!("storing function names failed: {error}");
			retry_later(
				StatusCode::SERVICE_UNAVAILABLE,
				"the names couldn't be stored",
				"1",
			)
		}
	}
}

fn retry_later(status: StatusCode, message: &str, seconds: &'static str) -> Response {
	let mut response = error_response(status, message);
	response
		.headers_mut()
		.insert(header::RETRY_AFTER, HeaderValue::from_static(seconds));
	response
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn versions_are_in_the_order_they_came_out() {
		for (older, newer) in [
			("1.9.0", "1.10.0"),
			("1.4", "1.4.1"),
			("2.0.0-beta.1", "2.0.0"),
			("2.0.0-beta.1", "2.0.0-beta.2"),
			("1.0.0", "2.0.0-beta.1"),
		] {
			assert!(is_newer(newer, older), "{newer} is newer than {older}");
			assert!(!is_newer(older, newer), "{older} isn't newer than {newer}");
		}

		assert!(!is_newer("1.4.0", "1.4.0"));
		assert!(!is_newer("1.4.0+build.7", "1.4.0+build.6"));
	}
}
