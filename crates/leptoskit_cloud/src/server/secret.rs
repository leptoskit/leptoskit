//! Random values and their hashes: API tokens and invitation links; and the
//! key pairs web pushes are signed with.
//!
//! Tokens and links are hashed the way `leptoskit_auth` hashes session tokens, SHA-256
//! of the secret, and compared in constant time. (`leptoskit_auth` keeps its
//! own helper crate-private, so this is the same algorithm, not the same
//! function.)

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::elliptic_curve::sec1::ToSec1Point as _;
use sha2::Digest as _;
use sha2::Sha256;
use subtle::ConstantTimeEq as _;

use crate::tokens::LOOKUP_LEN;
use crate::tokens::SECRET_LEN;
use crate::tokens::TOKEN_PREFIX;

/// `bytes` random bytes from the operating system, as lower-case hex.
///
/// # Errors
///
/// When the operating system has no randomness to give.
pub(crate) fn random_hex(bytes: usize) -> Result<String, getrandom::Error> {
	let mut buffer = vec![0_u8; bytes];
	getrandom::fill(&mut buffer)?;
	Ok(hex::encode(buffer))
}

/// A key pair web pushes are signed with (VAPID, RFC 8292): P-256, each
/// half unpadded base64url. It has no `Debug`, so no log prints it.
pub(crate) struct WebPushKey {
	/// The private scalar's 32 bytes.
	pub(crate) private: String,
	/// The public point's 65 bytes, uncompressed: what a browser is given.
	pub(crate) public: String,
}

impl WebPushKey {
	/// A new pair.
	///
	/// # Errors
	///
	/// When the operating system has no randomness to give.
	pub(crate) fn generate() -> Result<Self, getrandom::Error> {
		loop {
			let mut scalar = [0_u8; 32];
			getrandom::fill(&mut scalar)?;

			// Fewer than one in 2^32 draws is zero or past the curve's
			// order, and is drawn again.
			if let Ok(key) = p256::SecretKey::from_slice(&scalar) {
				return Ok(Self {
					private: URL_SAFE_NO_PAD.encode(scalar),
					public: URL_SAFE_NO_PAD.encode(key.public_key().to_sec1_point(false)),
				});
			}
		}
	}
}

/// SHA-256 of `secret`.
pub(crate) fn hash(secret: &str) -> Vec<u8> {
	Sha256::digest(secret.as_bytes()).to_vec()
}

/// Whether `secret` hashes to `expected`, compared in constant time.
pub(crate) fn matches(secret: &str, expected: &[u8]) -> bool {
	bool::from(hash(secret).as_slice().ct_eq(expected))
}

/// A new API token: the lookup part, the secret part, and the whole value.
/// Its `Debug` shows only the lookup part.
pub(crate) struct NewToken {
	pub(crate) lookup: String,
	pub(crate) value: String,
	pub(crate) secret_hash: Vec<u8>,
}

impl NewToken {
	/// A fresh token.
	///
	/// # Errors
	///
	/// When the operating system has no randomness to give.
	pub(crate) fn generate() -> Result<Self, getrandom::Error> {
		let lookup = random_hex(LOOKUP_LEN / 2)?;
		let secret = random_hex(SECRET_LEN / 2)?;
		let secret_hash = hash(&secret);
		Ok(Self {
			value: format!("{TOKEN_PREFIX}{lookup}_{secret}"),
			lookup,
			secret_hash,
		})
	}
}

impl std::fmt::Debug for NewToken {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("NewToken")
			.field("lookup", &self.lookup)
			.finish_non_exhaustive()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_web_push_key_is_a_pair_and_never_the_same_one() {
		let made = WebPushKey::generate().expect("randomness");
		let private = URL_SAFE_NO_PAD.decode(&made.private).expect("base64url");
		let public = URL_SAFE_NO_PAD.decode(&made.public).expect("base64url");

		assert_eq!((private.len(), public.len()), (32, 65));
		assert_eq!(
			p256::PublicKey::from_sec1_bytes(&public).expect("a point"),
			p256::SecretKey::from_slice(&private)
				.expect("a scalar")
				.public_key()
		);
		assert_ne!(
			made.private,
			WebPushKey::generate().expect("randomness").private
		);
	}
	use crate::tokens::TokenValue;

	#[test]
	fn a_new_token_parses_and_its_secret_matches_only_its_hash() {
		let token = NewToken::generate().expect("randomness");
		let parsed = TokenValue::parse(&token.value).expect("a token");
		assert_eq!(parsed.lookup, token.lookup);
		assert!(matches(parsed.secret, &token.secret_hash));
		assert!(!matches(&"0".repeat(SECRET_LEN), &token.secret_hash));
		assert!(!format!("{token:?}").contains(parsed.secret));

		let other = NewToken::generate().expect("randomness");
		assert_ne!(token.value, other.value);
	}
}
