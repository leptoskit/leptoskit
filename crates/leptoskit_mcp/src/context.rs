//! Execution contexts passed to standalone `#[mcp::tool]`, `#[mcp::resource]`,
//! and `#[mcp::prompt]` handlers.

use leptoskit_auth::SignedIn;

use crate::auth::Caller;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
use crate::error::McpError;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
use crate::error::Result;
use crate::levels::AccessLevels;
use crate::levels::LevelSet;
use crate::protocol::TraceContext;

/// Context handed to standalone `#[mcp::tool]` handlers.
#[derive(Clone)]
pub struct ToolCx {
	caller: Caller,
	trace: TraceContext,
	protocol_version: String,
	levels: Option<LevelSet>,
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
			#[cfg(any(feature = "postgres", feature = "sqlite"))]
			db,
		}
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
