//! The names a computer gets at the relay.

use std::fmt;
use std::str::FromStr;

use base64::Engine as _;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use sha2::Digest as _;
use sha2::Sha256;

/// How long an id is. Each character is five bits, so it can't be guessed.
#[cfg(feature = "server")]
const ID_LEN: usize = 20;

/// The longest name of one origin, so that the whole label fits in DNS.
const LONGEST_NAME: usize = 16;

/// What an address is made from. Whoever has it gets the same address again,
/// so keep it to yourself.
#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; 32]);

impl Key {
	/// A new one.
	///
	/// # Errors
	///
	/// When the system has no randomness to give.
	pub fn fresh() -> Result<Self, getrandom::Error> {
		let mut bytes = [0; 32];
		getrandom::fill(&mut bytes)?;
		Ok(Self(bytes))
	}

	/// The key as text, to keep in a file.
	#[must_use]
	pub fn expose(&self) -> String {
		BASE64_URL_SAFE_NO_PAD.encode(self.0)
	}
}

impl FromStr for Key {
	type Err = &'static str;

	fn from_str(text: &str) -> Result<Self, Self::Err> {
		BASE64_URL_SAFE_NO_PAD
			.decode(text)
			.ok()
			.and_then(|bytes| bytes.try_into().ok())
			.map(Self)
			.ok_or("a relay key is 32 bytes in base64url")
	}
}

impl fmt::Debug for Key {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("Key(..)")
	}
}

/// Whether an origin can have this name. The empty one is the id by itself.
pub(crate) fn is_name(name: &str) -> bool {
	name.len() <= LONGEST_NAME
		&& name
			.bytes()
			.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

/// The id of a key, for the account that brings it. Two accounts with one key
/// get two ids, so a key that leaks doesn't give the address away.
#[cfg(feature = "server")]
pub(crate) fn id(account: &str, key: &Key) -> String {
	const LETTERS: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
	let mut hash = Sha256::new();
	hash.update(b"leptoskit relay address\0");
	hash.update((account.len() as u64).to_le_bytes());
	hash.update(account.as_bytes());
	hash.update(key.0);
	hash.finalize()
		.iter()
		.take(ID_LEN)
		.map(|byte| char::from(LETTERS[usize::from(byte % 32)]))
		.collect()
}

/// The host label of one origin.
#[cfg(feature = "server")]
pub(crate) fn label(id: &str, name: &str) -> String {
	if name.is_empty() {
		format!("r-{id}")
	} else {
		format!("r-{id}-{name}")
	}
}

/// The id and the origin's name in a host label.
#[cfg(feature = "server")]
pub(crate) fn parse(label: &str) -> Option<(&str, &str)> {
	let rest = label.strip_prefix("r-")?;
	let (id, name) = rest.split_once('-').unwrap_or((rest, ""));
	let is_id = id.len() == ID_LEN
		&& id
			.bytes()
			.all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte));
	// `r-<id>-` isn't another way to write `r-<id>`.
	let is_whole = rest.len() == id.len() || !name.is_empty();
	(is_id && is_whole && is_name(name)).then_some((id, name))
}

#[cfg(all(test, feature = "server"))]
mod tests {
	use super::*;

	#[test]
	fn a_key_is_the_same_after_it_was_kept() {
		let key = Key::fresh().unwrap();
		assert_eq!(key.expose().parse::<Key>(), Ok(key.clone()));
		assert_eq!(id("ifi", &key), id("ifi", &key));
		assert_eq!(format!("{key:?}"), "Key(..)");
		assert!("short".parse::<Key>().is_err());
	}

	#[test]
	fn an_address_belongs_to_one_account_and_one_key() {
		let key = Key::fresh().unwrap();
		assert_ne!(id("ifi", &key), id("someone", &key));
		assert_ne!(id("ifi", &key), id("ifi", &Key::fresh().unwrap()));
	}

	#[test]
	fn a_label_says_which_origin_it_is() {
		let id = id("ifi", &Key::fresh().unwrap());
		assert_eq!(parse(&label(&id, "")), Some((id.as_str(), "")));
		assert_eq!(parse(&label(&id, "before")), Some((id.as_str(), "before")));
		assert!(label(&id, &"a".repeat(LONGEST_NAME)).len() <= 63);

		for other in [
			"www".to_owned(),
			"r-short".to_owned(),
			format!("r-{id}-"),
			format!("r-{id}-Before"),
			format!("r-{id}-be-fore"),
			format!("r-{}1", &id[1..]),
			format!("my-app-r-{id}"),
		] {
			assert_eq!(parse(&other), None, "{other}");
		}
	}
}
