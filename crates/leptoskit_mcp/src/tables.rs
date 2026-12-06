//! The `mcp` schema pack: scoped Personal Access Tokens (`pat_...`) stored
//! hashed in the app's own database next to `leptoskit_auth` and
//! `leptoskit_idp`.
//!
//! Register it alongside the other packs when enabling PATs:
//!
//! ```ignore
//! leptoskit::db::packs!(leptoskit_auth, leptoskit_idp, leptoskit_mcp);
//! ```

#![cfg_attr(not(feature = "server"), allow(unused_imports))]

use leptoskit_auth::Account;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_db::Timestamp;
use leptoskit_db::policy;
use leptoskit_db::table;
use serde::Deserialize;
use serde::Serialize;

/// A scoped Personal Access Token (`pat_...`) minted by an account for
/// headless AI clients, scripts, CI, or xAI Responses API integrations.
///
/// Only the SHA-256 digest of the token is stored (`token_hash`); the plaintext
/// secret is returned exactly once at creation time.
#[table(
	name = "personal_access_tokens",
	pack = "mcp",
	index(account_id),
	index(expires_at)
)]
#[policy(select, |token, cx| token.account_id.eq(cx.setting::<leptoskit_auth::SignedIn>()))]
pub struct PersonalAccessToken {
	/// Primary identifier for the token (also used for isolated caller keys
	/// `pat:<id>`).
	pub id: Id<Self>,
	/// Account that owns this token; deleting the account cascades to its PATs.
	#[db(on_delete = cascade)]
	pub account_id: Id<Account>,
	/// User-chosen label (e.g. `"Grok Responses API"` or `"Home Server"`).
	#[db(min_len = 1, max_len = 100)]
	pub name: String,
	/// Non-secret display prefix (e.g. `"pat_ab12cd34"`).
	#[db(min_len = 4, max_len = 32)]
	pub token_prefix: String,
	/// SHA-256 digest of the full `pat_...` bearer token.
	#[db(unique, secret)]
	pub token_hash: Vec<u8>,
	/// Granted scopes (expanded cumulatively when `mcp::levels!` is used).
	pub scopes: Json<Vec<String>>,
	/// Timestamp when this token was last accepted on `/mcp`.
	pub last_used_at: Option<Timestamp>,
	/// Optional expiration timestamp.
	pub expires_at: Option<Timestamp>,
	/// Set immediately upon revocation; revoked tokens are never accepted.
	pub revoked_at: Option<Timestamp>,
	/// Creation timestamp.
	#[db(created_at)]
	pub created_at: Timestamp,
}

leptoskit_db::schema_pack!(
	name = "mcp",
	requires = ["auth"],
	tables = [PersonalAccessToken],
);

/// Non-secret summary of a Personal Access Token returned to Settings UIs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalAccessTokenSummary {
	/// Token ID (passed to `DELETE /mcp-tokens/{id}` to revoke).
	pub id: Id<PersonalAccessToken>,
	/// User-chosen display label.
	pub name: String,
	/// Safe non-secret prefix (e.g. `"pat_ab12cd34"`).
	pub token_prefix: String,
	/// Scopes granted to this token.
	pub scopes: Vec<String>,
	/// When the token was created (RFC 3339).
	pub created_at: String,
	/// When the token was last used (RFC 3339), if ever.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub last_used_at: Option<String>,
	/// Optional expiry time (RFC 3339).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub expires_at: Option<String>,
	/// Whether this token has been revoked.
	pub revoked: bool,
}

/// Request payload for `POST /mcp-tokens`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePersonalAccessTokenRequest {
	/// Human-readable label for the token (1..=100 chars).
	pub name: String,
	/// Requested scopes (or access-level scope strings).
	pub scopes: Vec<String>,
	/// Optional lifetime in days (`None` = no expiry).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub expires_in_days: Option<u32>,
}

/// Response payload from `POST /mcp-tokens`, including the one-time plaintext
/// `token` secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedPersonalAccessToken {
	/// Summary of the newly created token record.
	pub summary: PersonalAccessTokenSummary,
	/// Full `pat_...` bearer token. Returned once and never stored in plaintext.
	pub token: String,
}
