//! A web address that is safe to put behind a button.

use std::fmt;

use crate::clean::is_hidden;

/// An `http` or `https` address. The only way to make one is to check it,
/// so a branded email can't carry any other kind of link.
///
/// ```
/// use leptoskit_email::WebUrl;
///
/// let link = WebUrl::parse("https://notes.example/join?invitation=9f3c").unwrap();
/// assert_eq!(link.host(), "notes.example");
/// assert!(WebUrl::parse("javascript:alert(1)").is_err());
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WebUrl(String);

impl WebUrl {
	/// Checks that `url` is an `http` or `https` address with a host.
	///
	/// # Errors
	///
	/// [`NotAWebUrl`] for any other scheme, for an address with no host or
	/// with a user name in it (`https://notes.example@evil.example` goes to
	/// `evil.example`), and for one with a space, a quote, a backslash or an
	/// invisible character, which belong percent-encoded.
	pub fn parse(url: &str) -> Result<Self, NotAWebUrl> {
		let url = url.trim();
		let rest = after_scheme(url).ok_or(NotAWebUrl)?;
		let authority = authority(rest);
		let unsafe_character = |character: char| {
			character.is_whitespace()
				|| character.is_control()
				|| is_hidden(character)
				|| matches!(character, '"' | '\'' | '<' | '>' | '\\' | '`')
		};

		if authority.is_empty()
			|| authority.starts_with(':')
			|| authority.contains('@')
			|| url.contains(unsafe_character)
		{
			return Err(NotAWebUrl);
		}

		Ok(Self(url.to_owned()))
	}

	/// The whole address.
	#[must_use]
	pub fn as_str(&self) -> &str {
		&self.0
	}

	/// The host, with its port when the address has one.
	#[must_use]
	pub fn host(&self) -> &str {
		after_scheme(&self.0).map_or("", authority)
	}
}

fn after_scheme(url: &str) -> Option<&str> {
	["https://", "http://"].into_iter().find_map(|scheme| {
		url.get(..scheme.len())
			.filter(|start| start.eq_ignore_ascii_case(scheme))
			.map(|_| &url[scheme.len()..])
	})
}

fn authority(rest: &str) -> &str {
	rest.split(['/', '?', '#']).next().unwrap_or_default()
}

impl fmt::Display for WebUrl {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(&self.0)
	}
}

/// Why some text isn't a [`WebUrl`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAWebUrl;

impl fmt::Display for NotAWebUrl {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("a link in an email is a whole http or https address")
	}
}

impl std::error::Error for NotAWebUrl {}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_whole_web_addresses_are_links() {
		for (url, host) in [
			("https://notes.example", "notes.example"),
			(" HTTPS://notes.example/a@b ", "notes.example"),
			("http://localhost:8080/join?to=1", "localhost:8080"),
			("https://notes.example?next=/", "notes.example"),
			("https://notes.example#top", "notes.example"),
		] {
			assert_eq!(WebUrl::parse(url).unwrap().host(), host, "{url}");
		}

		for url in [
			"",
			"notes.example",
			"//notes.example",
			"https://",
			"https:///path",
			"https://:443",
			"javascript:alert(1)",
			"data:text/html,hi",
			"mailto:ada@example.com",
			"https://notes.example@evil.example",
			"https://notes.example/a b",
			"https://notes.example/\r\nBcc: x",
			"https://notes.example/\"onclick",
			"https://notes.example\\@evil.example",
			"https://notes.example/\u{202e}gpj",
		] {
			assert_eq!(WebUrl::parse(url), Err(NotAWebUrl), "{url:?}");
		}
	}
}
