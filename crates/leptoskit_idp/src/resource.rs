//! Resource indicators (RFC 8707): an app names the server it wants a token
//! for, such as an MCP server at `https://myapp.com/mcp`, and the access
//! token names that server as its audience, so no other server takes it.
//!
//! The provider issues tokens for its audience, which is the app's own API
//! unless configured otherwise, and for the resources the app registers with
//! [`IdpBuilder::resource`](crate::IdpBuilder::resource). A request names at
//! most one. Without one, the token is for the audience, as before.
//!
//! Each server also describes itself (RFC 9728): its protected resource
//! metadata names the provider as its authorization server, which is how an
//! MCP client that was refused finds where to sign in.

use serde_json::Value;
use serde_json::json;

use crate::Idp;
use crate::IdpError;
use crate::Result;

/// Where a server's protected resource metadata lives, below its origin and
/// before its path (RFC 9728 §3.1).
pub(crate) const METADATA_PATH: &str = "/.well-known/oauth-protected-resource";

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

	/// The path of `resource` on this site, if it's on the issuer's origin:
	/// `""` for the origin itself, or `/mcp`.
	pub(crate) fn path_here<'a>(&self, resource: &'a str) -> Option<&'a str> {
		let rest = resource.strip_prefix(self.inner.issuer.as_str())?;
		(rest.is_empty() || rest.starts_with('/')).then_some(rest)
	}

	/// The registered resource on this site that serves `path`: `/mcp` and
	/// everything under it belong to `https://myapp.com/mcp`, but `/mcpx`
	/// doesn't.
	pub(crate) fn protected_at(&self, path: &str) -> Option<&str> {
		self.inner
			.resources
			.iter()
			.map(String::as_str)
			.find(|resource| {
				self.path_here(resource).is_some_and(|prefix| {
					!prefix.is_empty()
						&& path
							.strip_prefix(prefix)
							.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
				})
			})
	}

	/// The audience or registered resource whose metadata this site serves
	/// at `path` under [`METADATA_PATH`], such as `/mcp`, or `""` for the
	/// audience at the origin's root.
	pub(crate) fn described_at(&self, path: &str) -> Option<&str> {
		let audience = canonical(&self.inner.audience);

		if audience
			.as_deref()
			.and_then(|audience| self.path_here(audience))
			== Some(path)
		{
			return Some(&self.inner.audience);
		}

		self.inner
			.resources
			.iter()
			.map(String::as_str)
			.find(|resource| self.path_here(resource) == Some(path))
	}

	/// Where `resource`'s metadata is, when this site serves it: for the
	/// audience or a resource on the issuer's origin.
	pub(crate) fn metadata_url(&self, resource: &str) -> Option<String> {
		let resource = canonical(resource)?;
		let path = self.path_here(&resource)?;
		self.described_at(path)?;
		Some(format!("{}{METADATA_PATH}{path}", self.inner.issuer))
	}

	/// The protected resource metadata (RFC 9728) of `resource`: the
	/// provider's audience or a server it [issues tokens
	/// for](crate::IdpBuilder::resource). It names this provider as the
	/// server's authorization server, and lists the app's own scopes.
	///
	/// The provider serves it at `/.well-known/oauth-protected-resource`,
	/// followed by the server's path, for the audience and each resource on
	/// its own origin. A server on another origin serves this document
	/// itself, at the same place on its own origin, and answers a request
	/// without a token with `WWW-Authenticate: Bearer resource_metadata="…"`
	/// naming it. `None` for a server this provider issues no tokens for.
	pub fn protected_resource_metadata(&self, resource: &str) -> Option<Value> {
		let asked = canonical(resource)?;
		let resource = if canonical(&self.inner.audience).as_deref() == Some(asked.as_str()) {
			self.inner.audience.clone()
		} else if self.inner.resources.contains(&asked) {
			asked
		} else {
			return None;
		};

		let scopes: Vec<&str> = self
			.inner
			.scopes
			.iter()
			.map(|scope| scope.name.as_str())
			.filter(|scope| !crate::tokens::PERSON_SCOPES.contains(scope))
			.collect();

		let mut document = json!({
			"resource": resource,
			"authorization_servers": [self.inner.issuer],
			"bearer_methods_supported": ["header"],
			"resource_name": self.inner.auth.app_name(),
		});

		if !scopes.is_empty() {
			document["scopes_supported"] = scopes.into();
		}

		if self.inner.dpop {
			document["dpop_signing_alg_values_supported"] = crate::dpop::ALGORITHMS.into();
		}

		Some(document)
	}

	/// Formats a `WWW-Authenticate: Bearer …` challenge pointing at
	/// `resource`'s protected resource metadata (RFC 9728 §5.1), for HTTP
	/// `401`/`403` headers and MCP in-band `_meta["mcp/www_authenticate"]`
	/// step-up challenges.
	///
	/// `resource` may be a path on the issuer's origin (such as `"/mcp"`) or a
	/// canonical resource URL.
	#[must_use]
	pub fn www_authenticate_challenge(
		&self,
		resource: &str,
		error: Option<&str>,
		scope: Option<&str>,
	) -> String {
		let absolute = if resource.starts_with('/') {
			format!("{}{resource}", self.inner.issuer)
		} else {
			resource.to_owned()
		};

		let metadata = self.metadata_url(&absolute);
		let mut params = Vec::new();

		if let Some(code) = error.filter(|code| !code.is_empty()) {
			params.push(format!("error=\"{code}\""));
		}

		if let Some(scope) = scope.filter(|scope| !scope.is_empty()) {
			params.push(format!("scope=\"{scope}\""));
		}

		if let Some(metadata) = metadata {
			params.push(format!("resource_metadata=\"{metadata}\""));
		}

		if params.is_empty() {
			"Bearer".to_owned()
		} else {
			format!("Bearer {}", params.join(", "))
		}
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
