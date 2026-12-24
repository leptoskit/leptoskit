//! MCP Tasks (`io.modelcontextprotocol/tasks`, SEP-2663) for long-running
//! asynchronous tools and `#[rpc::job]` operations.
//!
//! Enforces strict per-caller tenant isolation: every `tasks/get`,
//! `tasks/result`, `tasks/list`, and `tasks/cancel` call verifies that the
//! task belongs to the authenticated caller's `identity_key`.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use parking_lot::Mutex;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use tokio::task::AbortHandle;

use crate::error::McpError;
use crate::error::Result;
use crate::protocol::CallToolResult;
use crate::protocol::ResultType;

/// Default client poll interval suggested in `tasks/get` responses (500 ms).
pub const DEFAULT_POLL_INTERVAL_MS: u64 = 500;

/// Default task retention TTL (1 hour).
pub const DEFAULT_TASK_TTL_MS: u64 = 3_600_000;

/// Lifecycle status of an MCP Task (SEP-2663).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TaskStatus {
	/// Task is queued or executing.
	Working,
	/// Task is waiting on user input (MRTR).
	InputRequired,
	/// Task finished successfully and `tasks/result` holds its [`CallToolResult`].
	Completed,
	/// Task finished with an error.
	Failed,
	/// Task was cancelled via `tasks/cancel`.
	Cancelled,
}

impl TaskStatus {
	/// True if this task has reached a terminal state.
	#[must_use]
	pub const fn is_terminal(self) -> bool {
		matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
	}
}

/// Wire descriptor for one MCP Task (`tasks/get`, `tasks/list`, `tools/call`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TaskRecord {
	/// Globally unique task identifier.
	pub task_id: String,
	/// Current lifecycle state.
	pub status: TaskStatus,
	/// Optional human-readable progress or failure summary.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub status_message: Option<String>,
	/// Creation timestamp (RFC 3339).
	pub created_at: String,
	/// Last update timestamp (RFC 3339).
	pub last_updated_at: String,
	/// Retention window in milliseconds.
	pub ttl: u64,
	/// Suggested client polling interval in milliseconds.
	pub poll_interval: u64,
}

/// Stored outcome for a completed or failed task.
#[derive(Debug, Clone)]
pub enum TaskOutcome {
	/// Still in progress.
	Pending,
	/// Finished with a [`CallToolResult`].
	Completed(CallToolResult),
	/// Failed with a message.
	Failed(String),
	/// Cancelled by the caller.
	Cancelled,
}

/// Extensible backend contract for storing and driving MCP Tasks.
///
/// Ships with [`InMemoryTaskBackend`]; multi-node apps can plug in a database
/// or `#[rpc::job]`-backed implementation via `ServerBuilder::task_backend`.
pub trait TaskBackend: Send + Sync + 'static {
	/// Spawns an asynchronous task owned by `caller_key` and returns its
	/// initial [`TaskRecord`].
	fn spawn(
		&self,
		caller_key: String,
		tool_name: String,
		ttl_ms: Option<u64>,
		work: Pin<Box<dyn Future<Output = Result<CallToolResult>> + Send + 'static>>,
	) -> TaskRecord;

	/// Fetches a task belonging to `caller_key`.
	fn get(&self, caller_key: &str, task_id: &str) -> Option<TaskRecord>;

	/// Fetches the result of a task belonging to `caller_key`.
	fn result(&self, caller_key: &str, task_id: &str) -> Option<(TaskRecord, TaskOutcome)>;

	/// Lists every task belonging to `caller_key` (newest first).
	fn list(&self, caller_key: &str) -> Vec<TaskRecord>;

	/// Cancels an in-flight task belonging to `caller_key`.
	fn cancel(&self, caller_key: &str, task_id: &str) -> Option<TaskRecord>;
}

struct TaskEntry {
	owner: String,
	record: TaskRecord,
	outcome: TaskOutcome,
	abort: Option<AbortHandle>,
}

/// Default in-process Tokio-backed [`TaskBackend`] with strict per-caller
/// ownership checks and abort-on-cancel support.
#[derive(Clone, Default)]
pub struct InMemoryTaskBackend {
	entries: Arc<Mutex<HashMap<String, TaskEntry>>>,
	poll_interval_ms: u64,
	default_ttl_ms: u64,
}

impl InMemoryTaskBackend {
	/// Creates a new in-memory backend with default poll interval (500 ms) and
	/// 1-hour TTL.
	#[must_use]
	pub fn new() -> Self {
		Self {
			entries: Arc::new(Mutex::new(HashMap::new())),
			poll_interval_ms: DEFAULT_POLL_INTERVAL_MS,
			default_ttl_ms: DEFAULT_TASK_TTL_MS,
		}
	}

	/// Customizes the suggested polling interval advertised to clients.
	#[must_use]
	pub const fn with_poll_interval(mut self, interval: Duration) -> Self {
		#[allow(clippy::cast_possible_truncation)]
		{
			self.poll_interval_ms = interval.as_millis() as u64;
		}
		self
	}
}

impl TaskBackend for InMemoryTaskBackend {
	fn spawn(
		&self,
		caller_key: String,
		tool_name: String,
		ttl_ms: Option<u64>,
		work: Pin<Box<dyn Future<Output = Result<CallToolResult>> + Send + 'static>>,
	) -> TaskRecord {
		let mut raw = [0_u8; 16];
		let _ = getrandom::fill(&mut raw);
		let task_id = format!("task_{}", hex::encode(raw));
		let now = Utc::now().to_rfc3339();
		let record = TaskRecord {
			task_id: task_id.clone(),
			status: TaskStatus::Working,
			status_message: Some(format!("Running `{tool_name}`")),
			created_at: now.clone(),
			last_updated_at: now,
			ttl: ttl_ms.unwrap_or(self.default_ttl_ms),
			poll_interval: self.poll_interval_ms,
		};

		let entries = Arc::clone(&self.entries);
		let id_for_task = task_id.clone();
		let handle = tokio::spawn(async move {
			let outcome = work.await;
			let finished_at = Utc::now().to_rfc3339();
			let mut guard = entries.lock();
			let Some(entry) = guard.get_mut(&id_for_task) else {
				return;
			};
			if entry.record.status == TaskStatus::Cancelled {
				return;
			}

			entry.record.last_updated_at = finished_at;
			entry.abort = None;
			match outcome {
				Ok(result) => {
					entry.record.status = TaskStatus::Completed;
					entry.record.status_message = None;
					entry.outcome = TaskOutcome::Completed(result);
				}
				Err(err) => {
					entry.record.status = TaskStatus::Failed;
					entry.record.status_message = Some(err.to_string());
					entry.outcome = TaskOutcome::Failed(err.to_string());
				}
			}
		});

		self.entries.lock().insert(
			task_id,
			TaskEntry {
				owner: caller_key,
				record: record.clone(),
				outcome: TaskOutcome::Pending,
				abort: Some(handle.abort_handle()),
			},
		);

		record
	}

	fn get(&self, caller_key: &str, task_id: &str) -> Option<TaskRecord> {
		let guard = self.entries.lock();
		let entry = guard.get(task_id)?;
		(entry.owner == caller_key).then(|| entry.record.clone())
	}

	fn result(&self, caller_key: &str, task_id: &str) -> Option<(TaskRecord, TaskOutcome)> {
		let guard = self.entries.lock();
		let entry = guard.get(task_id)?;
		(entry.owner == caller_key).then(|| (entry.record.clone(), entry.outcome.clone()))
	}

	fn list(&self, caller_key: &str) -> Vec<TaskRecord> {
		let guard = self.entries.lock();
		let mut items: Vec<TaskRecord> = guard
			.values()
			.filter(|entry| entry.owner == caller_key)
			.map(|entry| entry.record.clone())
			.collect();
		items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
		items
	}

	fn cancel(&self, caller_key: &str, task_id: &str) -> Option<TaskRecord> {
		let mut guard = self.entries.lock();
		let entry = guard.get_mut(task_id)?;

		if entry.owner != caller_key {
			return None;
		}

		if !entry.record.status.is_terminal() {
			if let Some(abort) = entry.abort.take() {
				abort.abort();
			}

			entry.record.status = TaskStatus::Cancelled;
			entry.record.status_message = Some("Cancelled by caller".to_owned());
			entry.record.last_updated_at = Utc::now().to_rfc3339();
			entry.outcome = TaskOutcome::Cancelled;
		}

		Some(entry.record.clone())
	}
}

/// Shared handle to a [`TaskBackend`].
pub type SharedTaskBackend = Arc<dyn TaskBackend>;

/// Advertised capability payload for `io.modelcontextprotocol/tasks`.
#[must_use]
pub fn tasks_capability_json() -> Value {
	json!({
		"list": {},
		"cancel": {},
		"requests": {
			"tools": {
				"call": {}
			}
		}
	})
}

/// Formats the `tools/call` wire response when a tool starts an asynchronous
/// MCP Task.
#[must_use]
pub fn task_created_result(record: &TaskRecord, is_v2026: bool) -> Value {
	if is_v2026 {
		json!({
			"resultType": ResultType::Task,
			"task": record,
		})
	} else {
		json!({
			"task": record,
		})
	}
}

/// Helper to extract `params.taskId` from `tasks/get`, `tasks/result`, and
/// `tasks/cancel`.
///
/// # Errors
///
/// Returns [`McpError::InvalidParams`] if `taskId` is missing or empty.
pub fn extract_task_id(params: Option<&Value>) -> Result<&str> {
	params
		.and_then(|value| value.get("taskId"))
		.and_then(Value::as_str)
		.filter(|id| !id.trim().is_empty())
		.ok_or_else(|| McpError::invalid_params("task request requires non-empty string `taskId`"))
}

/// Helper to check whether `tools/call` explicitly requested task mode via
/// `params.task`.
#[must_use]
pub fn requested_task_ttl(params: Option<&Value>) -> Option<Option<u64>> {
	let task_obj = params?.get("task")?.as_object()?;
	let ttl = task_obj.get("ttl").and_then(Value::as_u64);
	Some(ttl)
}
