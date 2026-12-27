//! What the agent says to a review that is running, from the command line or
//! an MCP tool.
//!
//! The review writes its address and the agent's key to
//! `.leptoskit/review.json`. Only an address on this machine is used from it,
//! since the file could have come with somebody else's repository.

use std::path::Path;
use std::time::Duration;

use leptoskit_review::Action;
use leptoskit_review::Entry;
use serde::Deserialize;
use serde::Serialize;

use super::report;
use crate::mcp::devtools::hub_origin;
use crate::mcp::devtools::process_alive;

/// Where a running review can be found, relative to the project.
pub(super) const FILE: &str = ".leptoskit/review.json";

/// What the agent hears when nothing runs.
const NOTHING: &str = "no review is running here; start one with `lk review`";

/// How a running review is found.
#[derive(Serialize, Deserialize)]
pub(super) struct Found {
	/// Its address on this machine.
	pub(super) url: String,
	/// The agent's key.
	pub(super) key: String,
	/// The process that runs it.
	pub(super) pid: u32,
}

/// A running review.
pub(crate) struct Client {
	url: String,
	key: String,
}

impl Client {
	/// The review running for the project `start` is in.
	pub(crate) fn find(start: &Path) -> Result<Self, String> {
		let file = start
			.ancestors()
			.map(|directory| directory.join(FILE))
			.find(|file| file.is_file())
			.ok_or(NOTHING)?;
		let text = std::fs::read_to_string(&file).map_err(|_| NOTHING.to_owned())?;
		let found: Found = serde_json::from_str(&text)
			.map_err(|error| format!("{} isn't readable: {error}", file.display()))?;

		if !process_alive(found.pid) {
			return Err(NOTHING.to_owned());
		}

		Ok(Self {
			url: hub_origin(&found.url)
				.map_err(|reason| format!("{} is ignored: {reason}", file.display()))?,
			key: found.key,
		})
	}

	fn request(
		&self,
		path: &str,
		body: Option<&serde_json::Value>,
		wait: Duration,
	) -> Result<String, String> {
		let agent: ureq::Agent = ureq::Agent::config_builder()
			.max_redirects(0)
			.http_status_as_error(false)
			.timeout_global(Some(wait + Duration::from_secs(10)))
			.build()
			.into();
		let url = format!("{}{path}", self.url);
		let key = format!("Bearer {}", self.key);
		let answer = match body {
			None => agent.get(&url).header("authorization", &key).call(),
			Some(body) => agent
				.post(&url)
				.header("authorization", &key)
				.header("content-type", "application/json")
				.send(body.to_string()),
		};
		let mut answer = answer.map_err(|error| format!("couldn't reach the review: {error}"))?;
		let status = answer.status();
		let text = answer
			.body_mut()
			.read_to_string()
			.map_err(|error| error.to_string())?;

		if status.is_success() {
			return Ok(text);
		}

		let refused = serde_json::from_str::<serde_json::Value>(&text)
			.ok()
			.and_then(|answer| answer.get("error")?.as_str().map(str::to_owned));
		Err(refused.unwrap_or(text))
	}

	/// Where the review stands.
	pub(crate) fn status(&self) -> Result<String, String> {
		self.request("/api/review/status", None, Duration::ZERO)
	}

	/// Does something in the room.
	pub(crate) fn act(&self, action: &Action) -> Result<String, String> {
		let ask = serde_json::json!({ "ask": "act", "action": action });
		let entry = self.request("/api/review/ask", Some(&ask), Duration::ZERO)?;
		said(&entry)
	}

	/// Replaces the tour.
	pub(crate) fn plan(&self, text: &str, dir: Option<&Path>) -> Result<String, String> {
		let plan = serde_json::json!({ "text": text, "dir": dir });
		let entry = self.request("/api/review/plan", Some(&plan), Duration::ZERO)?;
		said(&entry)
	}

	/// Waits until the reviewer does something, for at most `seconds`.
	pub(crate) fn wait(
		&self,
		after: u64,
		seconds: u64,
		every_step: bool,
	) -> Result<String, String> {
		let news = self.request(
			&format!("/api/review/wait?after={after}&seconds={seconds}&every_step={every_step}"),
			None,
			Duration::from_secs(seconds),
		)?;
		let news: Vec<Entry> = serde_json::from_str(&news).map_err(|error| error.to_string())?;

		let Some(last) = news.last() else {
			return Ok(format!(
				"Nothing yet. Wait again with --after {after}, or go on with something else."
			));
		};
		Ok(format!(
			"{}\nNext time, wait with --after {}.",
			report::entries(&news),
			last.seq
		))
	}
}

fn said(entry: &str) -> Result<String, String> {
	let entry: Entry = serde_json::from_str(entry).map_err(|error| error.to_string())?;
	Ok(report::entries(&[entry]))
}
