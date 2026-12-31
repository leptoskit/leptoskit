//! Signed single-use draft preview tokens and strict anti-leak HTTP headers
//! preventing unpublished drafts from ever being indexed by search engines or
//! cached in shared CDNs.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::Mutex;

use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;

/// Cookie name set upon redeeming a single-use preview token.
pub const PREVIEW_COOKIE_NAME: &str = "__lk_cms_preview";

/// Scope granted by a signed draft preview session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewScope {
	pub space: String,
	pub env: String,
	pub key: Option<String>,
	pub release: Option<String>,
}

/// Verified active preview session minted after single-use token redemption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewSession {
	pub nonce: String,
	pub expires_at_ms: u64,
	pub scope: PreviewScope,
}

/// Failure verifying or redeeming a signed preview token.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PreviewError {
	#[error("malformed preview token")]
	Malformed,
	#[error("preview token signature verification failed")]
	InvalidSignature,
	#[error("preview token expired")]
	Expired,
	#[error("preview token was already redeemed (single-use)")]
	Replayed,
}

/// HMAC-SHA256 signer and single-use replay guard for draft preview tokens.
#[derive(Debug, Clone)]
pub struct PreviewSigner {
	secret: Vec<u8>,
	redeemed_nonces: Arc<Mutex<BTreeSet<String>>>,
}

impl PreviewSigner {
	/// Creates a signer backed by a secret key (at least 16 bytes recommended).
	#[must_use]
	pub fn new(secret: impl Into<Vec<u8>>) -> Self {
		Self {
			secret: secret.into(),
			redeemed_nonces: Arc::new(Mutex::new(BTreeSet::new())),
		}
	}

	/// Mints a short-lived signed single-use token valid for `ttl_ms` milliseconds.
	#[must_use]
	pub fn mint_token(
		&self,
		scope: PreviewScope,
		nonce: impl Into<String>,
		now_ms: u64,
		ttl_ms: u64,
	) -> String {
		let session = PreviewSession {
			nonce: nonce.into(),
			expires_at_ms: now_ms.saturating_add(ttl_ms),
			scope,
		};
		let payload = serde_json::to_vec(&session).unwrap_or_default();
		let payload_hex = hex::encode(&payload);
		let mac_hex = self.compute_mac_hex(&payload);
		format!("{payload_hex}.{mac_hex}")
	}

	/// Verifies signature and expiry and consumes the single-use nonce so the
	/// token can never be replayed.
	pub fn redeem_once(&self, token: &str, now_ms: u64) -> Result<PreviewSession, PreviewError> {
		let (payload_hex, mac_hex) = token.split_once('.').ok_or(PreviewError::Malformed)?;
		let payload = hex::decode(payload_hex).map_err(|_| PreviewError::Malformed)?;
		let expected_mac = self.compute_mac_hex(&payload);
		if !constant_time_eq(mac_hex.as_bytes(), expected_mac.as_bytes()) {
			return Err(PreviewError::InvalidSignature);
		}
		let session: PreviewSession =
			serde_json::from_slice(&payload).map_err(|_| PreviewError::Malformed)?;
		if now_ms > session.expires_at_ms {
			return Err(PreviewError::Expired);
		}
		let mut used = self.redeemed_nonces.lock().expect("preview nonce lock");
		if !used.insert(session.nonce.clone()) {
			return Err(PreviewError::Replayed);
		}
		Ok(session)
	}

	/// Formats a `Set-Cookie` header value with strict `HttpOnly; SameSite=Lax`
	/// attributes (plus `Secure` when served over HTTPS).
	#[must_use]
	pub fn format_cookie_header(session_id: &str, max_age_seconds: u64, secure: bool) -> String {
		let secure_attr = if secure { "; Secure" } else { "" };
		format!(
			"{PREVIEW_COOKIE_NAME}={session_id}; Path=/; Max-Age={max_age_seconds}; HttpOnly; SameSite=Lax{secure_attr}"
		)
	}

	/// Mandatory anti-cache & anti-indexing headers emitted on EVERY preview response.
	#[must_use]
	pub const fn isolation_headers() -> [(&'static str, &'static str); 3] {
		[
			("Cache-Control", "private, no-store, max-age=0"),
			("X-Robots-Tag", "noindex, nofollow"),
			("Vary", "Cookie"),
		]
	}

	fn compute_mac_hex(&self, payload: &[u8]) -> String {
		// RFC 2104 HMAC-SHA256 using sha2 directly (zero extra deps).
		const BLOCK: usize = 64;
		let mut key_block = [0u8; BLOCK];
		if self.secret.len() > BLOCK {
			let hashed = Sha256::digest(&self.secret);
			key_block[..hashed.len()].copy_from_slice(&hashed);
		} else {
			key_block[..self.secret.len()].copy_from_slice(&self.secret);
		}

		let mut ipad = [0x36u8; BLOCK];
		let mut opad = [0x5cu8; BLOCK];
		for i in 0..BLOCK {
			ipad[i] ^= key_block[i];
			opad[i] ^= key_block[i];
		}

		let mut inner = Sha256::new();
		inner.update(ipad);
		inner.update(payload);
		let inner_digest = inner.finalize();

		let mut outer = Sha256::new();
		outer.update(opad);
		outer.update(inner_digest);
		hex::encode(outer.finalize())
	}
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
	if a.len() != b.len() {
		return false;
	}
	let mut diff = 0u8;
	for (&x, &y) in a.iter().zip(b.iter()) {
		diff |= x ^ y;
	}
	diff == 0
}
