//! Resource indicators (RFC 8707): an app names the server it wants a token
//! for, such as an MCP server at `https://myapp.com/mcp`, and the access
//! token names that server as its audience, so no other server takes it.
//!
//! The provider issues tokens for its audience, which is the app's own API
//! unless configured otherwise, and for the resources the app registers with
//! [`IdpBuilder::resource`](crate::IdpBuilder::resource). A request names at
//! most one. Without one, the token is for the audience, as before.

use crate::Idp;
use crate::IdpError;
use crate::Result;

/// A resource identifier in the one form this provider compares and issues:
/// an absolute `http` or `https` URL with no query, fragment or user, its
/// scheme and host lowercase, no default port, and no trailing slash, as
/// the MCP specification recommends. `None` for anything else.
pub(crate) fn canonical(resource: &str) -> Option<String> {
	let url = url::Url::parse(resource).ok()?;

	if !matches!(url.scheme(), "http" | "https")
		|| url.host_str().is_none()
		|| url.query().is_some()
		|| url.fragment().is_some()
		|| !url.username().is_empty()
		|| url.password().is_some()
	{
		return None;
	}

	let text = url.as_str();
	Some(text.strip_suffix('/').unwrap_or(text).to_owned())
}

/// Whether `resource`, already canonical, is served over `https`, or `http`
/// on this machine for development, as an issuer must be.
pub(crate) fn is_secure(resource: &str) -> bool {
	let Ok(url) = url::Url::parse(resource) else {
		return false;
	};
	let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
	url.scheme() == "https" || (url.scheme() == "http" && local)
}

/// `invalid_target` (RFC 8707 §2): the resource is malformed, or not one
/// this provider issues tokens for.
pub(crate) fn invalid_target(description: impl Into<String>) -> IdpError {
	IdpError::oauth("invalid_target", description)
}

impl Idp {
	/// The resource a request's `resource` parameter names, checked: `None`
	/// for no parameter or the audience itself, or one of the registered
	/// resources, canonical.
	///
	/// # Errors
	///
	/// `invalid_target` for a resource that isn't an absolute URI, or that
	/// this provider issues no tokens for.
	pub(crate) fn target(&self, asked: Option<&str>) -> Result<Option<String>> {
		let Some(asked) = asked else {
			return Ok(None);
		};
		let Some(resource) = canonical(asked) else {
			return Err(invalid_target(
				"`resource` must be an absolute http or https URI with no query or fragment",
			));
		};

		if canonical(&self.inner.audience).as_deref() == Some(resource.as_str()) {
			return Ok(None);
		}

		if self.inner.resources.contains(&resource) {
			return Ok(Some(resource));
		}

		Err(invalid_target(format!(
			"this provider issues no tokens for `{asked}`"
		)))
	}

	/// Checks that a token request's `resource`, if it names one, is the one
	/// its grant is for: a code, a device code or a refresh token carries the
	/// resource it was asked for, and can't be traded for another's tokens.
	///
	/// # Errors
	///
	/// As [`Idp::target`], and `invalid_target` for a different resource.
	pub(crate) fn same_target(&self, asked: Option<&str>, granted: Option<&str>) -> Result<()> {
		if asked.is_none() {
			return Ok(());
		}

		if self.target(asked)?.as_deref() == granted {
			Ok(())
		} else {
			Err(invalid_target(
				"`resource` must be the one the grant was asked for",
			))
		}
	}

	/// What an access token for `resource` names as its audience: the
	/// resource, or the provider's own audience.
	pub(crate) fn audience_of<'a>(&'a self, resource: Option<&'a str>) -> &'a str {
		resource.unwrap_or(&self.inner.audience)
	}

	/// Whether this provider issues tokens with `audience`.
	pub(crate) fn issues_for(&self, audience: &str) -> bool {
		audience == self.inner.audience
			|| self.inner.resources.iter().any(|known| known == audience)
	}

	/// The resources this provider issues tokens for, besides its audience,
	/// canonical: what [`IdpBuilder::resource`](crate::IdpBuilder::resource)
	/// registered.
	pub fn resources(&self) -> &[String] {
		&self.inner.resources
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn resources_compare_in_one_canonical_form() {
		assert_eq!(
			canonical("HTTPS://Notes.Example:443/mcp/").as_deref(),
			Some("https://notes.example/mcp")
		);
		assert_eq!(
			canonical("https://notes.example/").as_deref(),
			Some("https://notes.example")
		);
		assert_eq!(
			canonical("http://localhost:3000/mcp").as_deref(),
			Some("http://localhost:3000/mcp")
		);

		for refused in [
			"/mcp",
			"notes-api",
			"urn:notes:api",
			"https://notes.example/mcp#top",
			"https://notes.example/mcp?tenant=a",
			"https://ana@notes.example/mcp",
			"ftp://notes.example/mcp",
		] {
			assert_eq!(canonical(refused), None, "{refused}");
		}
	}

	#[test]
	fn resources_are_https_or_local() {
		assert!(is_secure("https://notes.example/mcp"));
		assert!(is_secure("http://localhost:3000/mcp"));
		assert!(is_secure("http://127.0.0.1/mcp"));
		assert!(!is_secure("http://notes.example/mcp"));
	}
}
