//! Caller identity, extensible bearer verification, scope checks, and
//! in-band RFC 9728 step-up challenges (`_meta["mcp/www_authenticate"]`).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use leptoskit_auth::Account;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
use leptoskit_auth::Delegation;
use leptoskit_auth::SignedIn;
use leptoskit_db::Id;
use serde_json::Value;

use crate::error::McpError;
use crate::levels::AccessLevels;
use crate::levels::LevelSet;
use crate::protocol::CallToolResult;
use crate::protocol::META_WWW_AUTHENTICATE;

/// How an MCP request was authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthKind {
	/// OAuth 2.1 access token issued by `leptoskit_idp`.
	OAuth,
	/// Scoped Personal Access Token (`pat_...`).
	Pat,
	/// Custom application-supplied [`BearerVerifier`].
	Bearer,
	/// Unauthenticated caller (only allowed when `auth = "none"` or `"auto"` without `IdP`).
	Anonymous,
}

impl AuthKind {
	/// Stable lowercase identifier used in audit logs.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::OAuth => "oauth",
			Self::Pat => "pat",
			Self::Bearer => "bearer",
			Self::Anonymous => "anonymous",
		}
	}
}

/// Resolved identity of the AI client or agent calling `/mcp` or `stdio`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
	/// Authenticated user account, when acting on behalf of a user.
	pub account: Option<Id<Account>>,
	/// Isolated grant or PAT identifier (`delegation:<family>` / `pat:<id>`).
	pub grant_id: Option<String>,
	/// OAuth `client_id` or `"pat"` / custom subject.
	pub client_id: Option<String>,
	/// Human-readable label for audit logs and diagnostics.
	pub client_name: Option<String>,
	/// Scopes carried by this token/grant.
	pub scopes: Vec<String>,
	/// Authentication mechanism used.
	pub auth_kind: AuthKind,
	/// Stable isolated key for per-caller MCP and RPC rate limits / receipts.
	pub identity_key: String,
	/// Typed, application-specific facts a [`BearerVerifier`] attached while
	/// verifying the request, such as the upstream credential a handler must
	/// forward or the id of a user that does not live in `leptoskit_auth`.
	///
	/// They never reach audit logs, `Debug` output, or equality checks.
	pub extensions: CallerExtensions,
}

/// Typed values a [`BearerVerifier`] attaches to a [`Caller`] for the tool,
/// resource, and prompt handlers that serve it.
///
/// Use it when the app's own identity system is not `leptoskit_auth`: a
/// verifier that checks tokens against another service can keep the
/// verified user id, or the bearer itself for forwarding, next to the
/// caller instead of in a side table keyed by `identity_key`.
///
/// ```
/// use leptoskit_mcp::Caller;
///
/// #[derive(Clone)]
/// struct UpstreamUser(u64);
///
/// let caller = Caller::with_scopes("grant:42", ["budget:read"]).with_extension(UpstreamUser(7));
/// assert_eq!(caller.extension::<UpstreamUser>().map(|user| user.0), Some(7));
/// ```
///
/// The contents are deliberately opaque: `Debug` prints only how many values
/// there are, and two callers compare equal whatever their extensions hold,
/// so secrets kept here cannot leak through logs or assertions.
#[derive(Clone, Default)]
pub struct CallerExtensions(http::Extensions);

impl CallerExtensions {
	/// Stores `value`, replacing any earlier value of the same type.
	pub fn insert<T: Clone + Send + Sync + 'static>(&mut self, value: T) -> Option<T> {
		self.0.insert(value)
	}

	/// The stored value of type `T`, if any.
	#[must_use]
	pub fn get<T: Send + Sync + 'static>(&self) -> Option<&T> {
		self.0.get::<T>()
	}

	/// The number of stored values.
	#[must_use]
	pub fn len(&self) -> usize {
		self.0.len()
	}

	/// Whether nothing is stored.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.0.is_empty()
	}
}

impl std::fmt::Debug for CallerExtensions {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "CallerExtensions({} values)", self.0.len())
	}
}

impl PartialEq for CallerExtensions {
	fn eq(&self, _other: &Self) -> bool {
		true
	}
}

impl Eq for CallerExtensions {}

impl Caller {
	/// Anonymous unauthenticated caller (used when auth is disabled or in local `stdio`).
	#[must_use]
	pub fn anonymous() -> Self {
		Self {
			account: None,
			grant_id: None,
			client_id: None,
			client_name: None,
			scopes: Vec::new(),
			auth_kind: AuthKind::Anonymous,
			identity_key: "anonymous".to_owned(),
			extensions: CallerExtensions::default(),
		}
	}

	/// Builds a [`Caller`] from an existing `leptoskit_auth::Delegation`
	/// (populated by `IdpLayer` or `PatService`).
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[must_use]
	pub fn from_delegation(delegation: &Delegation, auth_kind: AuthKind) -> Self {
		let account = delegation.signed_in.as_ref().map(|me| me.account);
		let identity_key = if let Some(grant) = &delegation.grant_id {
			format!("delegation:{grant}")
		} else if let Some(account) = account {
			format!("delegation:{}:{account}", delegation.client_id)
		} else {
			format!("client:{}", delegation.client_id)
		};

		Self {
			account,
			grant_id: delegation.grant_id.clone(),
			client_id: Some(delegation.client_id.clone()),
			client_name: None,
			scopes: delegation.scopes.clone(),
			auth_kind,
			identity_key,
			extensions: CallerExtensions::default(),
		}
	}

	/// Builds a synthetic [`Caller`] with explicit scopes (useful for `stdio`,
	/// custom [`BearerVerifier`], and tests).
	#[must_use]
	pub fn with_scopes(
		identity_key: impl Into<String>,
		scopes: impl IntoIterator<Item = impl Into<String>>,
	) -> Self {
		let key = identity_key.into();
		Self {
			account: None,
			grant_id: Some(key.clone()),
			client_id: None,
			client_name: None,
			scopes: scopes.into_iter().map(Into::into).collect(),
			auth_kind: AuthKind::Bearer,
			identity_key: key,
			extensions: CallerExtensions::default(),
		}
	}

	/// Attaches a typed value for handlers to read with [`Self::extension`].
	#[must_use]
	pub fn with_extension<T: Clone + Send + Sync + 'static>(mut self, value: T) -> Self {
		let _ = self.extensions.insert(value);
		self
	}

	/// The value of type `T` a [`BearerVerifier`] attached, if any.
	#[must_use]
	pub fn extension<T: Send + Sync + 'static>(&self) -> Option<&T> {
		self.extensions.get::<T>()
	}

	/// Returns `true` when this caller authenticated with any mechanism.
	#[must_use]
	pub const fn is_authenticated(&self) -> bool {
		!matches!(self.auth_kind, AuthKind::Anonymous)
	}

	/// Converts this caller into a [`SignedIn`] context for database RLS
	/// policies when acting on behalf of a user account.
	#[must_use]
	pub fn signed_in(&self) -> Option<SignedIn> {
		self.account.map(|account| SignedIn {
			account,
			session: Id::from_uuid(uuid::Uuid::nil()),
			aal: leptoskit_auth::Aal::One,
			authenticated_at: leptoskit_db::now(),
			mfa_at: None,
		})
	}

	/// Converts this caller into a [`leptoskit_rpc::Identity`] for bridging
	/// into `rpc::server::Server::dispatch_json_with_identity`.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[must_use]
	pub fn rpc_identity(&self) -> leptoskit_rpc::Identity {
		let mut context = leptoskit_db::Context::new();

		if let Some(signed_in) = self.signed_in() {
			context = context.with(signed_in);
		}

		leptoskit_rpc::Identity::new(context).with_caller(self.identity_key.clone())
	}

	/// Resolves the caller's highest granted [`AccessLevels`] variant.
	#[must_use]
	pub fn access_level<L: AccessLevels>(&self) -> Option<L> {
		L::highest_in(&self.scopes)
	}

	/// Returns `true` when this caller satisfies every scope in `required`,
	/// accounting for cumulative [`LevelSet`] inheritance when configured.
	#[must_use]
	pub fn has_all_scopes(&self, required: &[String], levels: Option<&LevelSet>) -> bool {
		required.iter().all(|req| self.has_scope(req, levels))
	}

	/// Returns `true` when this caller satisfies `required`.
	#[must_use]
	pub fn has_scope(&self, required: &str, levels: Option<&LevelSet>) -> bool {
		if let Some(level_set) = levels {
			level_set.satisfies(&self.scopes, required)
		} else {
			self.scopes.iter().any(|scope| scope == required)
		}
	}
}

/// Extensible verifier for `auth = "bearer"` mode (API keys, custom JWTs,
/// external identity systems, or service meshes).
pub trait BearerVerifier: Send + Sync + 'static {
	/// Validates a raw bearer token (without the `"Bearer "` prefix) and
	/// returns the resolved [`Caller`].
	fn verify<'a>(
		&'a self,
		token: &'a str,
	) -> Pin<Box<dyn Future<Output = Result<Caller, McpError>> + Send + 'a>>;
}

/// Shared handle to a [`BearerVerifier`].
pub type SharedBearerVerifier = Arc<dyn BearerVerifier>;

/// Builds an in-band MCP step-up tool error (`isError: true`) carrying
/// `_meta["mcp/www_authenticate"]` and a recovery message tailored to whether
/// the caller connected via OAuth 2.1 or a Personal Access Token.
#[must_use]
pub fn insufficient_scope_tool_result(
	tool_name: &str,
	required_scopes: &[String],
	caller: &Caller,
	levels: Option<&LevelSet>,
	resource_metadata_url: Option<&str>,
) -> CallToolResult {
	let scope_list = required_scopes.join(" ");
	let needed_label = levels
		.and_then(|set| {
			required_scopes
				.iter()
				.filter_map(|scope| set.by_scope(scope))
				.max_by_key(|level| level.order)
				.map(|level| format!("{} (`{}`)", level.title, level.scope))
		})
		.unwrap_or_else(|| format!("`{scope_list}`"));

	let message = match caller.auth_kind {
		AuthKind::Pat => format!(
			"Cannot run `{tool_name}`: this Personal Access Token does not include {needed_label}. \
			 Create a new Personal Access Token with that access level in your app's AI settings \
			 and update your client configuration."
		),
		AuthKind::OAuth => format!(
			"Cannot run `{tool_name}`: this connection does not have {needed_label} access. \
			 Re-authorize the connection and choose {needed_label} on the consent screen to proceed."
		),
		AuthKind::Bearer | AuthKind::Anonymous => {
			format!("Cannot run `{tool_name}`: caller lacks required scope {needed_label}.")
		}
	};

	let challenge = format_www_authenticate(
		Some("insufficient_scope"),
		Some(scope_list.as_str()).filter(|value| !value.is_empty()),
		resource_metadata_url,
	);
	CallToolResult::error(message).with_meta(
		META_WWW_AUTHENTICATE,
		Value::Array(vec![Value::String(challenge)]),
	)
}

/// Formats an RFC 9728 / RFC 6750 `WWW-Authenticate: Bearer ...` challenge.
#[must_use]
pub fn format_www_authenticate(
	error: Option<&str>,
	scope: Option<&str>,
	resource_metadata_url: Option<&str>,
) -> String {
	let mut params = Vec::new();

	if let Some(code) = error {
		params.push(format!("error=\"{code}\""));
	}

	if let Some(scope) = scope
		&& !scope.is_empty()
	{
		params.push(format!("scope=\"{scope}\""));
	}

	if let Some(url) = resource_metadata_url
		&& !url.is_empty()
	{
		params.push(format!("resource_metadata=\"{url}\""));
	}

	if params.is_empty() {
		"Bearer".to_owned()
	} else {
		format!("Bearer {}", params.join(", "))
	}
}

/// Extracts the raw token from an `Authorization: Bearer <token>` header.
#[must_use]
pub fn extract_bearer(headers: &http::HeaderMap) -> Option<&str> {
	let raw = headers.get(http::header::AUTHORIZATION)?.to_str().ok()?;
	let (scheme, token) = raw.split_once(' ')?;

	if scheme.eq_ignore_ascii_case("bearer") && !token.trim().is_empty() {
		Some(token.trim())
	} else {
		None
	}
}
