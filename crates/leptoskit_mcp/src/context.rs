//! Execution contexts passed to standalone `#[mcp::tool]`, `#[mcp::resource]`,
//! and `#[mcp::prompt]` handlers.

use leptoskit_auth::SignedIn;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::auth::Caller;
use crate::elicitation::ElicitationAction;
use crate::elicitation::ElicitationRequest;
use crate::elicitation::VerifiedElicitation;
use crate::error::McpError;
use crate::error::Result;
use crate::levels::AccessLevels;
use crate::levels::LevelSet;
use crate::protocol::TraceContext;
use crate::protocol::is_stateless_v2026;

/// Context handed to standalone `#[mcp::tool]` handlers.
#[derive(Clone)]
pub struct ToolCx {
	caller: Caller,
	trace: TraceContext,
	protocol_version: String,
	levels: Option<LevelSet>,
	elicitation: Option<VerifiedElicitation>,
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	db: Option<leptoskit_db::Db>,
}

impl ToolCx {
	pub(crate) fn new(
		caller: Caller,
		trace: TraceContext,
		protocol_version: String,
		levels: Option<LevelSet>,
		#[cfg(any(feature = "postgres", feature = "sqlite"))] db: Option<leptoskit_db::Db>,
	) -> Self {
		Self {
			caller,
			trace,
			protocol_version,
			levels,
			elicitation: None,
			#[cfg(any(feature = "postgres", feature = "sqlite"))]
			db,
		}
	}

	pub(crate) fn with_elicitation(mut self, elicitation: Option<VerifiedElicitation>) -> Self {
		self.elicitation = elicitation;
		self
	}

	/// The resolved caller identity, scopes, and auth mechanism.
	#[must_use]
	pub const fn caller(&self) -> &Caller {
		&self.caller
	}

	/// The signed-in user account when acting on behalf of a person.
	#[must_use]
	pub fn signed_in(&self) -> Option<SignedIn> {
		self.caller.signed_in()
	}

	/// Returns `true` when the caller satisfies `scope` (honoring cumulative
	/// [`AccessLevels`] when configured).
	#[must_use]
	pub fn has_scope(&self, scope: &str) -> bool {
		self.caller.has_scope(scope, self.levels.as_ref())
	}

	/// Resolves the caller's highest granted [`AccessLevels`] tier.
	#[must_use]
	pub fn access_level<L: AccessLevels>(&self) -> Option<L> {
		self.caller.access_level::<L>()
	}

	/// W3C trace context (`traceparent`, `tracestate`, `baggage`) from `params._meta`.
	#[must_use]
	pub const fn trace(&self) -> &TraceContext {
		&self.trace
	}

	/// Negotiated MCP protocol version for this request (e.g. `"2026-07-28"`).
	#[must_use]
	pub fn protocol_version(&self) -> &str {
		&self.protocol_version
	}

	/// Requests explicit user confirmation via MCP `2026-07-28` stateless MRTR
	/// (`resultType: "input_required"`).
	///
	/// On round-trip 1, returns `Err(McpError::InputRequired(_))` which the
	/// dispatcher seals with HMAC-SHA256 and returns to the client. On
	/// round-trip 2, returns `Ok(())` if the user accepted with
	/// `{ "confirmed": true }`, or `Err(McpError::ElicitationCancelled(_))` if
	/// declined/cancelled. On legacy clients (`< 2026-07-28`), falls back
	/// gracefully to `Ok(())` so existing clients relying on `destructiveHint`
	/// continue working.
	///
	/// # Errors
	///
	/// Returns [`McpError::InputRequired`] on round-trip 1 or
	/// [`McpError::ElicitationCancelled`] when declined.
	pub fn confirm(&self, prompt_id: &str, message: impl Into<String>) -> Result<()> {
		if !is_stateless_v2026(&self.protocol_version) {
			return Ok(());
		}

		if let Some(verified) = &self.elicitation
			&& verified.prompt_id == prompt_id
		{
			let approved = verified.action == ElicitationAction::Accept
				&& verified
					.content
					.as_ref()
					.and_then(|val| val.get("confirmed"))
					.and_then(Value::as_bool)
					== Some(true);

			if approved {
				return Ok(());
			}
			return Err(McpError::ElicitationCancelled(
				"Action was cancelled by the user.".to_owned(),
			));
		}
		Err(McpError::InputRequired(Box::new(
			ElicitationRequest::confirm(prompt_id, message),
		)))
	}

	/// Requests structured form input from the user via MCP `2026-07-28` MRTR
	/// and deserializes the verified round-trip 2 response into `T`.
	///
	/// # Errors
	///
	/// Returns [`McpError::InputRequired`] on round-trip 1,
	/// [`McpError::ElicitationCancelled`] if the user declines/cancels, or
	/// [`McpError::InvalidParams`] if the submitted form fails deserialization.
	pub fn elicit<T: DeserializeOwned>(
		&self,
		prompt_id: &str,
		message: impl Into<String>,
		requested_schema: Value,
	) -> Result<T> {
		if let Some(verified) = &self.elicitation
			&& verified.prompt_id == prompt_id
		{
			if verified.action != ElicitationAction::Accept {
				return Err(McpError::ElicitationCancelled(
					"Input request was cancelled by the user.".to_owned(),
				));
			}

			let content = verified
				.content
				.clone()
				.unwrap_or_else(|| Value::Object(serde_json::Map::new()));

			return serde_json::from_value(content)
				.map_err(|err| McpError::invalid_params(format!("invalid elicited input: {err}")));
		}
		Err(McpError::InputRequired(Box::new(ElicitationRequest::form(
			prompt_id,
			message,
			requested_schema,
		))))
	}

	/// Returns the server's database handle when attached via `Server::from_rpc`
	/// or `ServerBuilder::db`.
	///
	/// # Errors
	///
	/// Returns [`McpError::Config`] if no database was attached to the MCP server.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub fn db(&self) -> Result<&leptoskit_db::Db> {
		self.db.as_ref().ok_or_else(|| {
			McpError::Config("MCP server was built without a database handle".to_owned())
		})
	}
}

/// Context handed to `#[mcp::resource]` handlers.
#[derive(Clone)]
pub struct ResourceCx {
	inner: ToolCx,
	uri: String,
}

impl ResourceCx {
	pub(crate) fn new(inner: ToolCx, uri: String) -> Self {
		Self { inner, uri }
	}

	/// The exact URI requested by `resources/read`.
	#[must_use]
	pub fn uri(&self) -> &str {
		&self.uri
	}

	/// The resolved caller identity.
	#[must_use]
	pub const fn caller(&self) -> &Caller {
		self.inner.caller()
	}

	/// The signed-in user account when acting on behalf of a person.
	#[must_use]
	pub fn signed_in(&self) -> Option<SignedIn> {
		self.inner.signed_in()
	}

	/// Resolves the caller's highest granted [`AccessLevels`] tier.
	#[must_use]
	pub fn access_level<L: AccessLevels>(&self) -> Option<L> {
		self.inner.access_level::<L>()
	}

	/// W3C trace context from `params._meta`.
	#[must_use]
	pub const fn trace(&self) -> &TraceContext {
		self.inner.trace()
	}

	/// Database handle when attached to the server.
	///
	/// # Errors
	///
	/// Returns [`McpError::Config`] if no database was attached.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub fn db(&self) -> Result<&leptoskit_db::Db> {
		self.inner.db()
	}
}

/// Context handed to `#[mcp::prompt]` handlers.
#[derive(Clone)]
pub struct PromptCx {
	inner: ToolCx,
}

impl PromptCx {
	pub(crate) const fn new(inner: ToolCx) -> Self {
		Self { inner }
	}

	/// The resolved caller identity.
	#[must_use]
	pub const fn caller(&self) -> &Caller {
		self.inner.caller()
	}

	/// The signed-in user account when acting on behalf of a person.
	#[must_use]
	pub fn signed_in(&self) -> Option<SignedIn> {
		self.inner.signed_in()
	}

	/// Resolves the caller's highest granted [`AccessLevels`] tier.
	#[must_use]
	pub fn access_level<L: AccessLevels>(&self) -> Option<L> {
		self.inner.access_level::<L>()
	}

	/// W3C trace context from `params._meta`.
	#[must_use]
	pub const fn trace(&self) -> &TraceContext {
		self.inner.trace()
	}

	/// Database handle when attached to the server.
	///
	/// # Errors
	///
	/// Returns [`McpError::Config`] if no database was attached.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	pub fn db(&self) -> Result<&leptoskit_db::Db> {
		self.inner.db()
	}
}
