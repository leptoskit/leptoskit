//! Crashes: what the service grouped from the app's crash reports, and one
//! crash with its newest reports. The page resolves, ignores, and deletes
//! them.

use leptoskit_admin_pages::model::Page;
use leptoskit_admin_pages::model::Section;
use leptoskit_admin_pages::model::crashes::Crash;
use leptoskit_admin_pages::model::crashes::CrashRow;
use leptoskit_admin_pages::model::crashes::Crashes;
use leptoskit_admin_pages::model::crashes::Frame;
use leptoskit_admin_pages::model::crashes::Report;
use leptoskit_admin_pages::model::crashes::Status;
use leptoskit_analytics::service::crashes::CrashIssueView;
use leptoskit_analytics::service::crashes::CrashReportView;
use leptoskit_analytics::service::crashes::CrashStatus;
use serde_json::Value;
use uuid::Uuid;

use super::Context;
use super::Shown;
use super::format;
use super::params;
use crate::BASE;
use crate::components::Line;
use crate::workings::Body;
use crate::workings::Drawer;
use crate::workings::Station;

const PAGE: u32 = 50;

/// How many of a crash's reports its page shows.
const REPORTS: u32 = 20;

/// The service's status, as the page's.
const fn shown(status: CrashStatus) -> Status {
	match status {
		CrashStatus::Open => Status::Open,
		CrashStatus::Resolved => Status::Resolved,
		CrashStatus::Ignored => Status::Ignored,
	}
}

/// The page's status, as the service's.
pub(crate) const fn asked(status: Status) -> CrashStatus {
	match status {
		Status::Open => CrashStatus::Open,
		Status::Resolved => CrashStatus::Resolved,
		Status::Ignored => CrashStatus::Ignored,
	}
}

pub(crate) fn href(id: Uuid) -> String {
	format!("{BASE}/analytics/crashes/{id}")
}

/// The function or the line to look at first, or the kind of error.
fn title(issue: &CrashIssueView) -> String {
	if issue.culprit.is_empty() {
		issue.error.clone()
	} else {
		issue.culprit.clone()
	}
}

const fn side(issue: &CrashIssueView) -> &'static str {
	if issue.server { "server" } else { "client" }
}

/// `1 visit`, `12 visits`.
fn count(count: i64, thing: &str) -> String {
	format!("{count} {thing}{}", if count == 1 { "" } else { "s" })
}

/// `Oct 3 14:05`.
fn when(text: &str) -> String {
	format::instant(text)
		.map(|at| format!("{} {}", format::date(&at), format::clock(&at)))
		.unwrap_or_default()
}

fn row(issue: &CrashIssueView, now: &chrono::DateTime<chrono::Utc>) -> CrashRow {
	CrashRow {
		title: title(issue),
		detail: format!(
			"{} · {} · last in {}",
			issue.error,
			side(issue),
			issue.last_version
		),
		reopened: issue.status == CrashStatus::Open && issue.reopened_at.is_some(),
		visits: count(issue.sessions, "visit"),
		last_seen: format::instant(&issue.last_seen)
			.map(|at| format::ago(&at, now))
			.unwrap_or_default(),
		href: href(issue.id),
	}
}

/// The crashes with the status in the address, the open ones by default.
pub(crate) async fn list(cx: &Context<'_>) -> Shown {
	let status = Status::ALL
		.into_iter()
		.find(|status| cx.params.get("status").map(String::as_str) == Some(status.slug()))
		.unwrap_or(Status::Open);
	let offset: u32 = cx
		.params
		.get("offset")
		.and_then(|offset| offset.parse().ok())
		.unwrap_or(0);
	let issues = match cx.connection.crashes(asked(status), PAGE + 1, offset).await {
		Ok(issues) => issues,
		Err(failure) => return super::unreachable("Crashes", Section::Crashes, &failure).into(),
	};
	let now = chrono::Utc::now();
	let path = format!("{BASE}/analytics/crashes");
	let page_at = |offset: u32| {
		params::href(
			&path,
			&params::with(cx.params, "offset", offset.to_string()),
		)
	};

	Page::Crashes(Crashes {
		status,
		rows: issues
			.iter()
			.take(PAGE as usize)
			.map(|issue| row(issue, &now))
			.collect(),
		previous: (offset > 0).then(|| page_at(offset.saturating_sub(PAGE))),
		next: (issues.len() > PAGE as usize).then(|| page_at(offset.saturating_add(PAGE))),
	})
	.into()
}

/// `src/budget.rs:12`. A Wasm function's place is its module.
fn place(place: &Value) -> Option<String> {
	let file = place["file"].as_str()?;

	Some(match place["line"].as_u64() {
		Some(line) if line > 0 => format!("{file}:{line}"),
		_ => file.to_owned(),
	})
}

/// The stack of a report, which is a [`leptoskit_analytics::crash::Report`]
/// as JSON.
fn frames(report: &CrashReportView) -> Vec<Frame> {
	report.report["frames"]
		.as_array()
		.into_iter()
		.flatten()
		.map(|frame| Frame {
			name: frame["symbol"].as_str().map_or_else(
				|| {
					frame["function"]
						.as_u64()
						.map_or_else(|| "?".to_owned(), |index| format!("function {index}"))
				},
				str::to_owned,
			),
			place: place(&frame["place"]).unwrap_or_default(),
		})
		.collect()
}

fn report(view: &CrashReportView) -> Report {
	let text = |field: &str| view.report[field].as_str().map(str::to_owned);
	let platform = match (text("platform"), text("os")) {
		(Some(platform), Some(os)) => Some(format!("{platform} {os}")),
		(platform, _) => platform,
	};

	Report {
		when: when(&view.at),
		line: [text("version"), platform, text("route")]
			.into_iter()
			.flatten()
			.collect::<Vec<_>>()
			.join(" · "),
		times: view.report["times"]
			.as_u64()
			.filter(|times| *times > 1)
			.map(|times| format!("{times} times")),
	}
}

/// One crash.
pub(crate) async fn crash(cx: &Context<'_>, id: Uuid) -> Option<Shown> {
	let detail = match cx.connection.crash(id, REPORTS).await {
		Ok(detail) => detail?,
		Err(failure) => {
			return Some(super::unreachable("Crash", Section::Crashes, &failure).into());
		}
	};
	let issue = &detail.issue;
	let mut facts = vec![
		("Error".to_owned(), issue.error.clone()),
		("Happened on".to_owned(), side(issue).to_owned()),
		("First seen".to_owned(), when(&issue.first_seen)),
		("Last seen".to_owned(), when(&issue.last_seen)),
		("First version".to_owned(), issue.first_version.clone()),
		("Newest version".to_owned(), issue.last_version.clone()),
	];
	facts.extend(
		issue
			.resolved_version
			.clone()
			.map(|version| ("Fixed in".to_owned(), version)),
	);
	facts.extend(
		issue
			.reopened_at
			.as_deref()
			.map(|at| ("Came back".to_owned(), when(at))),
	);

	Some(
		Page::Crash(Box::new(Crash {
			id: id.to_string(),
			title: title(issue),
			summary: format!(
				"{} · {} · {} · {}",
				issue.error,
				side(issue),
				count(issue.sessions, "visit"),
				count(issue.times, "time")
			),
			status: shown(issue.status),
			facts,
			frames: detail.reports.first().map(frames).unwrap_or_default(),
			reports: detail.reports.iter().map(report).collect(),
			drawer: drawer(id),
		}))
		.into(),
	)
}

fn drawer(id: Uuid) -> Drawer {
	Drawer {
		id: "crash".to_owned(),
		title: "A crash".to_owned(),
		stations: vec![
			Station::new(
				"Store",
				"`crash_issues`, `crash_reports`",
				"Reports with the same cause are one row in `crash_issues`, which counts them. The \
				 newest reports are kept whole in `crash_reports`. A report has no message in it, \
				 and nothing that says whose it was.",
				Body::Code(
					vec![Line::plain(format!(
						"SELECT * FROM crash_reports WHERE issue_id = '{id}'"
					))],
					"SQL".to_owned(),
				),
			),
			Station::new(
				"Ask",
				"the operations",
				"The page is one app-only operation on the analytics service, and its buttons are \
				 two more. Your server can call them too.",
				Body::Code(
					[
						format!(
							"let crash = call_as_app(CrashIssue {{ id: \"{id}\".parse()?, limit: \
							 {REPORTS} }}).await?;"
						),
						"// Resolve: SetCrashStatus { id, status, version }".to_owned(),
						"// Delete: DeleteCrash { id }".to_owned(),
					]
					.into_iter()
					.map(Line::plain)
					.collect(),
					"Rust".to_owned(),
				),
			),
		],
	}
}
