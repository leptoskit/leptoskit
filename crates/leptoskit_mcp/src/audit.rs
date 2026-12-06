//! Structured audit logging for MCP requests (`AuditSink`).
//!
//! By design, [`AuditEvent`] **never** carries bearer tokens, OAuth secrets,
//! `Authorization` headers, tool arguments, or tool/resource output payloads.

use std::sync::Arc;

use crate::auth::AuthKind;

/// Outcome recorded for one MCP request or tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditOutcome {
	/// Completed without error.
	Ok,
	/// Refused because caller lacked authentication or required scopes.
	Denied,
	/// Rejected by protocol/input validation or rate limiting.
	Rejected,
	/// Failed with an internal or domain error.
	Error,
}

impl AuditOutcome {
	/// Stable lowercase label for logs and metrics.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Ok => "ok",
			Self::Denied => "denied",
			Self::Rejected => "rejected",
			Self::Error => "error",
		}
	}
}

/// Secret-free audit record emitted after every MCP request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AuditEvent {
	/// JSON-RPC method (e.g. `"tools/call"`, `"resources/read"`).
	pub method: String,
	/// Target tool, resource URI, or prompt name, when applicable.
	pub target: Option<String>,
	/// Authenticated OAuth client ID or `"pat"`, if any.
	pub client_id: Option<String>,
	/// Human-readable client label or PAT name, if known.
	pub client_name: Option<String>,
	/// Isolated grant or PAT identifier (`grant_id`).
	pub grant_id: Option<String>,
	/// How the caller authenticated.
	pub auth_kind: AuthKind,
	/// Highest granted access level scope, if `mcp::levels!` is configured.
	pub level: Option<String>,
	/// Wall-clock duration in milliseconds.
	pub duration_ms: u64,
	/// Final outcome.
	pub outcome: AuditOutcome,
	/// W3C `traceparent` carried on the request, if any.
	pub traceparent: Option<String>,
}

/// Extensible sink receiving [`AuditEvent`] records.
pub trait AuditSink: Send + Sync + 'static {
	/// Records one completed MCP operation.
	fn record(&self, event: AuditEvent);
}

/// Default [`AuditSink`] that emits structured records through `leptoskit_log`
/// without ever logging secrets or tool payloads.
#[derive(Debug, Default, Clone, Copy)]
pub struct LogAuditSink;

impl AuditSink for LogAuditSink {
	fn record(&self, event: AuditEvent) {
		leptoskit_log::info!(
			target: "leptoskit/mcp",
			"mcp method={} target={} auth={} client={} grant={} level={} duration_ms={} outcome={}",
			event.method,
			event.target.as_deref().unwrap_or("-"),
			event.auth_kind.as_str(),
			event.client_id.as_deref().unwrap_or("-"),
			event.grant_id.as_deref().unwrap_or("-"),
			event.level.as_deref().unwrap_or("-"),
			event.duration_ms,
			event.outcome.as_str(),
		);
	}
}

/// Shared handle to an [`AuditSink`].
pub type SharedAuditSink = Arc<dyn AuditSink>;
