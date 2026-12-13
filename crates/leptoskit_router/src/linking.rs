//! Incoming URLs → typed routes.

use crate::NoMatch;
use crate::Routable;
use crate::Router;

/// Why [`Router::open_url`] could not navigate.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
	/// The string was not a path or absolute URL the router understands.
	#[error("the URL is not a path or absolute link the router can open")]
	InvalidUrl,
	/// No route matched the path.
	#[error(transparent)]
	NoMatch(#[from] NoMatch),
}

/// How [`Router::open_url`] records the route in history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OpenMode {
	/// [`Router::navigate`] — the default for a warm deep link.
	#[default]
	Navigate,
	/// [`Router::replace`] — preferred for cold start so Back leaves the app.
	Replace,
}

impl<R> Router<R>
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
{
	/// Opens an incoming URL or path: `myapp://notes/42`, `https://host/notes`,
	/// or `/notes/42`. Custom schemes treat the host as the first path
	/// segment (`myapp://notes/42` → `/notes/42`); `http(s)` uses the URL path
	/// and query only.
	pub fn open_url(&self, url: &str) -> Result<(), OpenError> {
		self.open_url_with(url, OpenMode::Navigate)
	}

	/// [`open_url`](Self::open_url) with an explicit history mode.
	pub fn open_url_with(&self, url: &str, mode: OpenMode) -> Result<(), OpenError> {
		let path = route_path_from_link(url).ok_or(OpenError::InvalidUrl)?;
		let route = R::parse(&path)?;
		match mode {
			OpenMode::Navigate => self.navigate(route),
			OpenMode::Replace => self.replace(route),
		}
		Ok(())
	}
}

/// Turns a deep link or path into the path+query `Routable::parse` expects.
pub fn route_path_from_link(input: &str) -> Option<String> {
	let input = input.trim();
	if input.is_empty() || input.chars().any(char::is_control) {
		return None;
	}

	if input.starts_with('/') {
		return Some(strip_fragment(input).to_owned());
	}

	let parsed = parse_link_url(input)?;
	let path = if parsed.is_http {
		// WHATWG http(s) URLs always have a path of at least `/`.
		let mut path = if parsed.path.is_empty() {
			"/".to_owned()
		} else {
			parsed.path.to_owned()
		};
		if let Some(query) = parsed.query {
			path.push('?');
			path.push_str(query);
		}
		path
	} else {
		let mut path = String::new();
		if let Some(host) = parsed.host {
			path.push('/');
			path.push_str(host);
		}
		if parsed.path != "/" && !parsed.path.is_empty() {
			path.push_str(parsed.path);
		} else if path.is_empty() {
			path.push('/');
		}
		if let Some(query) = parsed.query {
			path.push('?');
			path.push_str(query);
		}
		path
	};

	Some(path)
}

struct ParsedLink<'a> {
	is_http: bool,
	host: Option<&'a str>,
	path: &'a str,
	query: Option<&'a str>,
}

fn parse_link_url(input: &str) -> Option<ParsedLink<'_>> {
	let (scheme, rest) = input.split_once(':')?;
	if !is_valid_scheme(scheme) {
		return None;
	}

	let is_http = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
	let rest = strip_fragment(rest);

	if let Some(after_slashes) = rest.strip_prefix("//") {
		let (authority, path_and_query) = match after_slashes.find(['/', '?']) {
			Some(index) => (&after_slashes[..index], &after_slashes[index..]),
			None => (after_slashes, ""),
		};
		let host = parse_authority_host(authority, is_http).ok()?;
		let (path, query) = split_path_and_query(path_and_query);
		Some(ParsedLink {
			is_http,
			host,
			path,
			query,
		})
	} else if is_http {
		// `http` and `https` links require a `//host` authority.
		None
	} else {
		let (path, query) = split_path_and_query(rest);
		Some(ParsedLink {
			is_http: false,
			host: None,
			path,
			query,
		})
	}
}

fn is_valid_scheme(scheme: &str) -> bool {
	let mut bytes = scheme.bytes();
	let Some(first) = bytes.next() else {
		return false;
	};
	first.is_ascii_alphabetic()
		&& bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
}

fn parse_authority_host(authority: &str, require_host: bool) -> Result<Option<&str>, ()> {
	let (has_userinfo, host_port) = match authority.rsplit_once('@') {
		Some((userinfo, host_port)) => {
			if userinfo.chars().any(char::is_whitespace) {
				return Err(());
			}
			(true, host_port)
		}
		None => (false, authority),
	};

	if host_port.is_empty() {
		return if require_host || has_userinfo {
			Err(())
		} else {
			Ok(None)
		};
	}

	if host_port.starts_with('[') {
		let close = host_port.find(']').ok_or(())?;
		let host = &host_port[..=close];
		let inner = &host[1..close];
		if inner.is_empty()
			|| !inner
				.bytes()
				.all(|byte| byte.is_ascii_hexdigit() || matches!(byte, b':' | b'.'))
		{
			return Err(());
		}
		let after = &host_port[close + 1..];
		if !after.is_empty() {
			let port = after.strip_prefix(':').ok_or(())?;
			if !is_valid_port(port) {
				return Err(());
			}
		}
		return Ok(Some(host));
	}

	let (host, port) = match host_port.split_once(':') {
		Some((host, port)) => (host, Some(port)),
		None => (host_port, None),
	};
	if let Some(port) = port
		&& !is_valid_port(port)
	{
		return Err(());
	}
	if !is_valid_host(host) {
		return Err(());
	}
	Ok(Some(host))
}

fn is_valid_port(port: &str) -> bool {
	port.is_empty()
		|| (port.bytes().all(|byte| byte.is_ascii_digit()) && port.parse::<u16>().is_ok())
}

fn is_valid_host(host: &str) -> bool {
	!host.is_empty()
		&& !host.chars().any(|character| {
			character.is_whitespace()
				|| matches!(
					character,
					'#' | '/' | ':' | '<' | '>' | '?' | '@' | '[' | '\\' | ']' | '^' | '|'
				)
		})
}

fn split_path_and_query(input: &str) -> (&str, Option<&str>) {
	match input.split_once('?') {
		Some((path, query)) => (path, Some(query)),
		None => (input, None),
	}
}

fn strip_fragment(input: &str) -> &str {
	input.split_once('#').map_or(input, |(before, _)| before)
}

/// Applies deep-link activations to a router. URL activations call
/// [`Router::open_url`]; file activations are skipped (the app owns those).
pub fn apply_activations<'a, R>(
	navigation: &Router<R>,
	activations: impl IntoIterator<Item = ActivationRef<'a>>,
	mode: OpenMode,
) -> Vec<Result<(), OpenError>>
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
{
	activations
		.into_iter()
		.filter_map(|activation| match activation {
			ActivationRef::Url(url) => Some(navigation.open_url_with(url, mode)),
			ActivationRef::File(_) => None,
		})
		.collect()
}

/// A borrowed deep-link activation, so this crate does not depend on the
/// `deep_link` plugin at compile time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationRef<'a> {
	/// An inbound URL.
	Url(&'a str),
	/// An inbound file path the app must handle itself.
	File(&'a std::path::Path),
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_paths_http_and_custom_scheme_links() {
		assert_eq!(route_path_from_link("/you").as_deref(), Some("/you"));
		assert_eq!(
			route_path_from_link("/notes/42?a=1#top").as_deref(),
			Some("/notes/42?a=1")
		);
		assert_eq!(
			route_path_from_link("  https://example.com/notes/7?x=1#sec  ").as_deref(),
			Some("/notes/7?x=1")
		);
		assert_eq!(
			route_path_from_link("HTTPS://EXAMPLE.COM:8443/notes").as_deref(),
			Some("/notes")
		);
		assert_eq!(
			route_path_from_link("http://[::1]:8080/notes?q=1").as_deref(),
			Some("/notes?q=1")
		);
		assert_eq!(
			route_path_from_link("https://example.com").as_deref(),
			Some("/")
		);
		assert_eq!(
			route_path_from_link("https://example.com/?q=1").as_deref(),
			Some("/?q=1")
		);
		assert_eq!(
			route_path_from_link("https://example.com?q=2#frag").as_deref(),
			Some("/?q=2")
		);
		assert_eq!(
			route_path_from_link("myapp://notes/42?x=1#frag").as_deref(),
			Some("/notes/42?x=1")
		);
		assert_eq!(
			route_path_from_link("myapp://notes/").as_deref(),
			Some("/notes")
		);
		assert_eq!(
			route_path_from_link("myapp:///compose").as_deref(),
			Some("/compose")
		);
		assert_eq!(route_path_from_link("myapp:///").as_deref(), Some("/"));
		assert_eq!(route_path_from_link("myapp://").as_deref(), Some("/"));
		assert_eq!(route_path_from_link("myapp:").as_deref(), Some("/"));
		assert_eq!(
			route_path_from_link("my+app-1.0://user@notes:443/42").as_deref(),
			Some("/notes/42")
		);
	}

	#[test]
	fn rejects_invalid_and_control_character_links() {
		for bad in [
			"",
			"   ",
			"not a url",
			"://missing-scheme",
			"1bad://host/path",
			"bad scheme://host",
			"https://",
			"https:///no-host",
			"https:no-slashes",
			"https://example.com:99999/path",
			"https://example.com:+80/path",
			"https://example.com:abc/path",
			"https://[::1/path",
			"https://[]/path",
			"https://bad host/path",
			"https://user@/path",
			"myapp://user@/path",
			"https://example.com/\u{0001}",
		] {
			assert_eq!(route_path_from_link(bad), None, "{bad:?}");
		}
	}
}
