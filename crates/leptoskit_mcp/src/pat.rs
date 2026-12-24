//! Scoped Personal Access Token (`pat_...`) service backed by the `mcp`
//! database schema pack (`PersonalAccessToken`).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Duration;
use leptoskit_auth::Account;
use leptoskit_auth::Delegation;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_db::Timestamp;
use sha2::Digest;
use sha2::Sha256;

use crate::auth::AuthKind;
use crate::auth::Caller;
use crate::error::McpError;
use crate::error::Result;
use crate::levels::LevelSet;
use crate::tables::CreatePersonalAccessTokenRequest;
use crate::tables::CreatedPersonalAccessToken;
use crate::tables::NewPersonalAccessToken;
use crate::tables::PersonalAccessToken;
use crate::tables::PersonalAccessTokenSummary;

/// Token prefix distinguishing MCP Personal Access Tokens from OAuth JWTs.
pub const PAT_PREFIX: &str = "pat_";

/// How stale `last_used_at` may get before [`PatService::verify`] refreshes it,
/// matching `leptoskit_auth::sessions::SEEN_PRECISION` so read-only MCP calls
/// don't issue a database write on every request.
pub const LAST_USED_PRECISION: Duration = Duration::minutes(1);

/// Maximum lifetime allowed for a PAT when an explicit expiry is set (10 years).
const MAX_EXPIRY_DAYS: u32 = 3650;

/// Verified Personal Access Token returned by [`PatService::verify`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPat {
	/// Token record ID.
	pub id: Id<PersonalAccessToken>,
	/// Account that owns this token.
	pub account_id: Id<Account>,
	/// User-chosen display label.
	pub name: String,
	/// Granted scopes.
	pub scopes: Vec<String>,
}

impl VerifiedPat {
	/// Converts this verified PAT into a [`Delegation`] with an isolated
	/// `grant_id` (`pat:<id>`) for `leptoskit_auth` and `leptoskit_rpc`.
	#[must_use]
	pub fn to_delegation(&self) -> Delegation {
		Delegation {
			client_id: "pat".to_owned(),
			signed_in: Some(leptoskit_auth::SignedIn {
				account: self.account_id,
				session: Id::from_uuid(uuid::Uuid::nil()),
				aal: leptoskit_auth::Aal::One,
				authenticated_at: leptoskit_db::now(),
				mfa_at: None,
			}),
			scopes: self.scopes.clone(),
			grant_id: Some(format!("pat:{}", self.id)),
		}
	}

	/// Converts this verified PAT into an MCP [`Caller`].
	#[must_use]
	pub fn to_caller(&self) -> Caller {
		let mut caller = Caller::from_delegation(&self.to_delegation(), AuthKind::Pat);
		caller.client_name = Some(self.name.clone());
		caller
	}
}

/// Manages creation, verification, listing, and revocation of scoped Personal
/// Access Tokens.
#[derive(Clone)]
pub struct PatService {
	db: Db,
	levels: Option<LevelSet>,
	prefix: String,
}

impl PatService {
	/// Creates a PAT service bound to `db` and an optional [`LevelSet`] for
	/// cumulative scope expansion, using the default [`PAT_PREFIX`] (`"pat_"`).
	#[must_use]
	pub fn new(db: &Db, levels: Option<LevelSet>) -> Self {
		Self {
			db: db.system("mcp: personal access tokens"),
			levels,
			prefix: PAT_PREFIX.to_owned(),
		}
	}

	/// Overrides the token prefix used when minting and verifying tokens
	/// (for example `"obk_"`). An empty prefix is ignored and keeps the current
	/// prefix so opaque tokens are always distinguishable from OAuth JWTs.
	#[must_use]
	pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
		let prefix = prefix.into();

		if !prefix.is_empty() {
			self.prefix = prefix;
		}

		self
	}

	/// Returns the active token prefix (defaults to [`PAT_PREFIX`]).
	#[must_use]
	pub fn prefix(&self) -> &str {
		&self.prefix
	}

	/// Mints a new scoped Personal Access Token for `account`.
	///
	/// The plaintext token (starting with [`Self::prefix`]) is returned once in
	/// [`CreatedPersonalAccessToken::token`] and never stored; only its
	/// SHA-256 hash is persisted.
	///
	/// # Errors
	///
	/// Returns [`McpError::InvalidParams`] for invalid names, empty scopes, or
	/// invalid expiry windows, or [`McpError::Db`] on database failure.
	pub async fn create(
		&self,
		account: Id<Account>,
		request: CreatePersonalAccessTokenRequest,
	) -> Result<CreatedPersonalAccessToken> {
		let name = request.name.trim().to_owned();

		if name.is_empty() || name.len() > 100 {
			return Err(McpError::invalid_params(
				"token name must be between 1 and 100 characters",
			));
		}

		if request.scopes.is_empty() {
			return Err(McpError::invalid_params(
				"token must grant at least one scope",
			));
		}

		for scope in &request.scopes {
			if !leptoskit_rpc::is_scope_name(scope) {
				return Err(McpError::invalid_params(format!(
					"invalid scope name `{scope}`"
				)));
			}
		}

		let scopes = match &self.levels {
			Some(levels) => levels.expand_scopes(&request.scopes),
			None => dedup_scopes(&request.scopes),
		};

		let expires_at = match request.expires_in_days {
			None => None,
			Some(0) => {
				return Err(McpError::invalid_params(
					"expires_in_days must be at least 1",
				));
			}

			Some(days) if days > MAX_EXPIRY_DAYS => {
				return Err(McpError::invalid_params(format!(
					"expires_in_days cannot exceed {MAX_EXPIRY_DAYS}"
				)));
			}

			Some(days) => Some(leptoskit_db::now() + Duration::days(i64::from(days))),
		};

		let raw_token = generate_pat_token(&self.prefix)?;
		let max_prefix = (self.prefix.len() + 8).min(raw_token.len()).min(32);
		let prefix_len = raw_token.floor_char_boundary(max_prefix);
		let token_prefix = raw_token[..prefix_len].to_owned();
		let token_hash = hash_token(&raw_token);

		let inserted = NewPersonalAccessToken {
			account_id: account,
			name,
			token_prefix,
			token_hash,
			scopes: Json(scopes),
			last_used_at: None,
			expires_at,
			revoked_at: None,
		}
		.insert(&self.db)
		.await?;

		Ok(CreatedPersonalAccessToken {
			summary: summarize(&inserted),
			token: raw_token,
		})
	}

	/// Verifies a raw token starting with [`Self::prefix`], checking revocation
	/// and expiry and stamping `last_used_at` at most once per
	/// [`LAST_USED_PRECISION`].
	///
	/// # Errors
	///
	/// Returns [`McpError::Db`] on database failure. Returns `Ok(None)` when
	/// the token is unknown, malformed, expired, or revoked.
	pub async fn verify(&self, raw_token: &str) -> Result<Option<VerifiedPat>> {
		if !raw_token.starts_with(&self.prefix) || raw_token.len() < self.prefix.len() + 16 {
			return Ok(None);
		}

		let digest = hash_token(raw_token);
		let Some(row) = PersonalAccessToken::query()
			.filter(|token| token.token_hash.eq(digest.clone()))
			.first(&self.db)
			.await?
		else {
			return Ok(None);
		};

		if row.revoked_at.is_some() {
			return Ok(None);
		}

		let now = leptoskit_db::now();

		if row.expires_at.is_some_and(|expires| expires <= now) {
			return Ok(None);
		}

		if row
			.last_used_at
			.is_none_or(|seen| now - seen >= LAST_USED_PRECISION)
		{
			// Best-effort touch of last_used_at; never fails an otherwise valid call.
			let _ = PersonalAccessToken::update()
				.filter(|token| token.id.eq(row.id))
				.set(|token| token.last_used_at, Some(now))
				.run(&self.db)
				.await;
		}

		Ok(Some(VerifiedPat {
			id: row.id,
			account_id: row.account_id,
			name: row.name,
			scopes: row.scopes.0,
		}))
	}

	/// Lists all active and revoked PATs owned by `account`, newest first.
	///
	/// # Errors
	///
	/// Returns [`McpError::Db`] on database failure.
	pub async fn list(&self, account: Id<Account>) -> Result<Vec<PersonalAccessTokenSummary>> {
		let rows = PersonalAccessToken::query()
			.filter(|token| token.account_id.eq(account))
			.order_by(|token| token.created_at.desc())
			.all(&self.db)
			.await?;
		Ok(rows.iter().map(summarize).collect())
	}

	/// Immediately revokes `token_id` if owned by `account`. Returns `true`
	/// when an active token was revoked.
	///
	/// # Errors
	///
	/// Returns [`McpError::Db`] on database failure.
	pub async fn revoke(
		&self,
		account: Id<Account>,
		token_id: Id<PersonalAccessToken>,
	) -> Result<bool> {
		let now = leptoskit_db::now();
		let updated = PersonalAccessToken::update()
			.filter(|token| token.id.eq(token_id))
			.filter(|token| token.account_id.eq(account))
			.filter(|token| token.revoked_at.is_null())
			.set(|token| token.revoked_at, Some(now))
			.run(&self.db)
			.await?;
		Ok(updated > 0)
	}
}

fn generate_pat_token(prefix: &str) -> Result<String> {
	let mut bytes = [0u8; 32];
	getrandom::fill(&mut bytes).map_err(|error| {
		McpError::internal(format!("failed to generate token entropy: {error}"))
	})?;
	Ok(format!("{prefix}{}", URL_SAFE_NO_PAD.encode(bytes)))
}

fn hash_token(raw_token: &str) -> Vec<u8> {
	Sha256::digest(raw_token.as_bytes()).to_vec()
}

fn dedup_scopes(scopes: &[String]) -> Vec<String> {
	let mut out = Vec::with_capacity(scopes.len());

	for scope in scopes {
		if !out.contains(scope) {
			out.push(scope.clone());
		}
	}

	out
}

fn summarize(row: &PersonalAccessToken) -> PersonalAccessTokenSummary {
	PersonalAccessTokenSummary {
		id: row.id,
		name: row.name.clone(),
		token_prefix: row.token_prefix.clone(),
		scopes: row.scopes.0.clone(),
		created_at: format_ts(row.created_at),
		last_used_at: row.last_used_at.map(format_ts),
		expires_at: row.expires_at.map(format_ts),
		revoked: row.revoked_at.is_some(),
	}
}

fn format_ts(ts: Timestamp) -> String {
	ts.to_rfc3339()
}

/// Opts the app's HTTP RPC router into scoped Personal Access Tokens.
///
/// Install with `axum::middleware::from_fn_with_state(pats, pat::authorize_rpc)`
/// outside `auth.layer()` and inside `idp.layer()` (if present). Mount on
/// RPC routes only. The outer `IdP` handles OAuth and service access tokens.
/// Without an Authorization header, normal cookie authentication still works.
/// Every other bearer must verify here, even alongside a valid session.
pub async fn authorize_rpc(
	axum::extract::State(pats): axum::extract::State<PatService>,
	mut request: axum::extract::Request,
	next: axum::middleware::Next,
) -> axum::response::Response {
	use axum::response::IntoResponse;
	use http::StatusCode;
	use http::header::AUTHORIZATION;

	let headers = request.headers();

	if !headers.contains_key(AUTHORIZATION) {
		return next.run(request).await;
	}

	if headers.get_all(AUTHORIZATION).iter().count() != 1 {
		return StatusCode::UNAUTHORIZED.into_response();
	}

	let delegation = if let Some(verified) = request.extensions().get::<Delegation>() {
		verified.clone()
	} else {
		let Some(token) = crate::auth::extract_bearer(headers) else {
			return StatusCode::UNAUTHORIZED.into_response();
		};

		match pats.verify(token).await {
			Ok(Some(pat)) => pat.to_delegation(),
			Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
			Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
		}
	};

	let required =
		leptoskit_rpc::spec::scopes_for(request.method(), request.uri().path()).unwrap_or_default();

	if required.is_empty()
		|| !required
			.iter()
			.all(|scope| delegation.scopes.iter().any(|held| held == scope))
	{
		return StatusCode::FORBIDDEN.into_response();
	}

	request.extensions_mut().insert(delegation);
	next.run(request).await
}
