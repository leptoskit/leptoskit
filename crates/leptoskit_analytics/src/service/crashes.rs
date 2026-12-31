//! What the app reads about its crashes, and what it does with them. Every
//! operation here is app-only, like those in [`super::read`].

#[cfg(feature = "service")]
use leptoskit_db::Read as _;
#[cfg(feature = "service")]
use leptoskit_db::Value;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

#[cfg(feature = "service")]
use super::crash_store::delete_issue;
#[cfg(feature = "service")]
use super::crash_store::run;
#[cfg(feature = "service")]
use super::crash_store::statement;
#[cfg(feature = "service")]
use super::persons::stamp;
#[cfg(feature = "service")]
use super::persons::timestamp_of;
#[cfg(feature = "service")]
use super::persons::uuid_of;
#[cfg(feature = "service")]
use super::read::MAX_PAGE;
#[cfg(feature = "service")]
use super::read::app_only;
#[cfg(feature = "service")]
use super::tables;
use crate::crash::Kind;
#[cfg(feature = "service")]
use crate::crash::Version;

/// What the team decided about an issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CrashStatus {
	Open,
	/// Fixed: it opens again when the version with the fix, or a newer one,
	/// crashes the same way.
	Resolved,
	/// Counted, and left alone.
	Ignored,
}

impl CrashStatus {
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Open => "open",
			Self::Resolved => "resolved",
			Self::Ignored => "ignored",
		}
	}
}

/// Crashes with the same cause.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CrashIssueView {
	pub id: Uuid,
	/// Whether it's a crash of the app's own server.
	pub server: bool,
	pub kind: Kind,
	pub error: String,
	/// The line or the function to look at first. Empty when no report says.
	pub culprit: String,
	pub status: CrashStatus,
	pub first_seen: String,
	pub last_seen: String,
	pub first_version: String,
	/// The newest version it happened in, as the reports say. Anyone can send
	/// a report, so it can be a version there never was.
	pub last_version: String,
	/// How many visits it happened in.
	pub sessions: i64,
	/// How many times it happened.
	pub times: i64,
	pub resolved_version: Option<String>,
	pub resolved_at: Option<String>,
	/// When it came back after it was resolved.
	pub reopened_at: Option<String>,
}

/// One report of an issue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CrashReportView {
	pub at: String,
	/// The [`Report`](crate::crash::Report), as JSON.
	pub report: serde_json::Value,
}

/// An issue with its newest reports.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CrashDetail {
	pub issue: CrashIssueView,
	pub reports: Vec<CrashReportView>,
}

#[cfg(feature = "service")]
const ISSUE_COLUMNS: &str = "\"id\", \"server\", \"kind\", \"error\", \"culprit\", \"status\", \
                             \"first_seen\", \"last_seen\", \"first_version\", \"last_version\", \
                             \"sessions\", \"times\", \"resolved_version\", \"resolved_at\", \
                             \"reopened_at\"";

/// Lists issues, the one that crashed last first, with `status` or any.
#[rpc::query(service = "analytics")]
pub async fn crash_issues(
	cx: &rpc::QueryCx,
	#[serde(default)] status: Option<CrashStatus>,
	limit: u32,
	#[serde(default)] offset: u32,
) -> rpc::Result<Vec<CrashIssueView>> {
	app_only(cx.identity())?;
	let db = cx.db();
	let mut args = vec![
		Value::Int(limit.clamp(1, MAX_PAGE).into()),
		Value::Int(offset.into()),
	];
	let filter = status.map_or("", |status| {
		args.push(Value::Text(status.as_str().to_owned()));
		"WHERE \"status\" = ?3"
	});
	let sql = format!(
		"SELECT {ISSUE_COLUMNS} FROM \"crash_issues\" {filter} ORDER BY \"last_seen\" DESC, \
		 \"id\" LIMIT ?1 OFFSET ?2"
	);
	let rows = statement(db.dialect(), &sql, args)
		.reads::<tables::CrashIssue>()
		.fetch(db)
		.await
		.map_err(|error| rpc::Error::server(error.to_string()))?;

	Ok(rows.iter().filter_map(|row| issue_view(row)).collect())
}

/// One issue with its newest `limit` reports, or nothing when the id is
/// unknown.
#[rpc::query(service = "analytics")]
pub async fn crash_issue(
	cx: &rpc::QueryCx,
	id: Uuid,
	limit: u32,
) -> rpc::Result<Option<CrashDetail>> {
	app_only(cx.identity())?;
	let db = cx.db();
	let sql = format!("SELECT {ISSUE_COLUMNS} FROM \"crash_issues\" WHERE \"id\" = ?1");
	let rows = statement(db.dialect(), &sql, vec![Value::Uuid(id)])
		.reads::<tables::CrashIssue>()
		.fetch(db)
		.await
		.map_err(|error| rpc::Error::server(error.to_string()))?;
	let Some(issue) = rows.first().and_then(|row| issue_view(row)) else {
		return Ok(None);
	};

	let sql = "SELECT \"at\", \"report\" FROM \"crash_reports\" WHERE \"issue_id\" = ?1 ORDER BY \
	           \"at\" DESC, \"id\" DESC LIMIT ?2";
	let limit = Value::Int(limit.clamp(1, MAX_PAGE).into());
	let rows = statement(db.dialect(), sql, vec![Value::Uuid(id), limit])
		.reads::<tables::CrashReport>()
		.fetch(db)
		.await
		.map_err(|error| rpc::Error::server(error.to_string()))?;
	let reports = rows
		.iter()
		.filter_map(|row| match row.as_slice() {
			[at, Value::Text(report)] => Some(CrashReportView {
				at: stamp(timestamp_of(at)?),
				report: serde_json::from_str(report).ok()?,
			}),
			_ => None,
		})
		.collect();

	Ok(Some(CrashDetail { issue, reports }))
}

/// Marks an issue. Resolving it takes the version with the fix. That isn't
/// guessed from the reports: a made-up version in one would keep the issue
/// from ever opening again.
#[rpc::mutation(service = "analytics")]
pub async fn set_crash_status(
	cx: &rpc::MutationCx,
	id: Uuid,
	status: CrashStatus,
	#[serde(default)] version: Option<String>,
) -> rpc::Result<()> {
	app_only(cx.identity())?;

	let resolve = "UPDATE \"crash_issues\" SET \"status\" = ?2, \"resolved_at\" = ?3, \
	               \"resolved_version\" = ?4 WHERE \"id\" = ?1";
	let other = "UPDATE \"crash_issues\" SET \"status\" = ?2, \"resolved_at\" = NULL, \
	             \"resolved_version\" = NULL WHERE \"id\" = ?1";
	let mut args = vec![Value::Uuid(id), Value::Text(status.as_str().to_owned())];
	let sql = if status == CrashStatus::Resolved {
		let version = version
			.and_then(Version::new)
			.ok_or_else(|| rpc::Error::invalid("name the version with the fix, such as 1.4.0"))?;
		args.push(Value::Timestamp(leptoskit_db::now()));
		args.push(Value::Text(version.as_str().to_owned()));
		resolve
	} else {
		other
	};
	let changed = run(cx.tx(), sql, args)
		.await
		.map_err(|error| rpc::Error::server(error.to_string()))?;

	if changed == 0 {
		return Err(rpc::Error::invalid("no crash with that id"));
	}

	Ok(())
}

/// Deletes an issue and its reports. The same crash is a new issue if it
/// happens again.
#[rpc::mutation(service = "analytics")]
pub async fn delete_crash(cx: &rpc::MutationCx, id: Uuid) -> rpc::Result<()> {
	app_only(cx.identity())?;
	let deleted = delete_issue(cx.tx(), Value::Uuid(id))
		.await
		.map_err(|error| rpc::Error::server(error.to_string()))?;

	if deleted == 0 {
		return Err(rpc::Error::invalid("no crash with that id"));
	}

	Ok(())
}

/// A row of [`ISSUE_COLUMNS`], or nothing when a column is unreadable.
#[cfg(feature = "service")]
fn issue_view(row: &[Value]) -> Option<CrashIssueView> {
	let text = |index: usize| match row.get(index) {
		Some(Value::Text(text)) => Some(text.clone()),
		_ => None,
	};
	let int = |index: usize| match row.get(index) {
		Some(Value::Int(int)) => *int,
		_ => 0,
	};
	let time = |index: usize| row.get(index).and_then(timestamp_of).map(stamp);

	Some(CrashIssueView {
		id: uuid_of(row.first()?)?,
		server: matches!(row.get(1), Some(Value::Bool(true) | Value::Int(1))),
		kind: Kind::parse(&text(2)?)?,
		error: text(3)?,
		culprit: text(4)?,
		status: match text(5)?.as_str() {
			"resolved" => CrashStatus::Resolved,
			"ignored" => CrashStatus::Ignored,
			_ => CrashStatus::Open,
		},
		first_seen: time(6)?,
		last_seen: time(7)?,
		first_version: text(8)?,
		last_version: text(9)?,
		sessions: int(10),
		times: int(11),
		resolved_version: text(12),
		resolved_at: time(13),
		reopened_at: time(14),
	})
}
