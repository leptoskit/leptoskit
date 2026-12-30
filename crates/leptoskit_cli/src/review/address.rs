//! Where a review is reached. This computer and its network use its ports. A
//! shared review also has an address of its own for the page and for each
//! version, at a relay.

use std::net::SocketAddr;

use axum::http::HeaderMap;
use axum::http::header;
use leptoskit_review::Frames;
use leptoskit_review::Side;

use crate::cloud::Door;

/// Where a version lets a browser in and opens a screen, after the token.
pub(super) const OPEN: &str = "/_leptoskit/review/open";

/// Every way to reach a review.
#[derive(Clone, Debug)]
pub(super) struct Addresses {
	/// Where the page listens.
	pub(super) page: SocketAddr,
	/// Where the version before listens.
	pub(super) before: SocketAddr,
	/// Where the version after listens.
	pub(super) after: SocketAddr,
	/// The same three at a relay, when the review is shared.
	pub(super) public: Option<Public>,
}

/// The origins of a shared review, such as `https://r-….example.com`.
#[derive(Clone, Debug)]
pub(super) struct Public {
	pub(super) page: String,
	pub(super) before: String,
	pub(super) after: String,
	/// Where people sign in to get in without the link's token.
	pub(super) door: Option<Door>,
}

impl Public {
	/// The first part of the page's name, such as `r-…`.
	pub(super) fn label(&self) -> &str {
		let host = self
			.page
			.split_once("://")
			.map_or(self.page.as_str(), |(_, host)| host);
		host.split(['.', ':']).next().unwrap_or(host)
	}

	fn of(&self, side: Side) -> &str {
		match side {
			Side::Before => &self.before,
			Side::After => &self.after,
		}
	}
}

/// The host a request names, with its port.
fn host(headers: &HeaderMap) -> Option<&str> {
	headers.get(header::HOST)?.to_str().ok()
}

/// Whether an origin is at this host.
fn is_at(origin: &str, host: &str) -> bool {
	origin
		.split_once("://")
		.is_some_and(|(_, authority)| authority.eq_ignore_ascii_case(host))
}

impl Addresses {
	/// The public addresses, for a request that came to one of them.
	pub(super) fn public(&self, headers: &HeaderMap) -> Option<&Public> {
		let host = host(headers)?;
		self.public.as_ref().filter(|public| {
			[&public.page, &public.before, &public.after]
				.into_iter()
				.any(|origin| is_at(origin, host))
		})
	}

	/// Whether the browser that sent a request speaks TLS.
	pub(super) fn is_secure(&self, headers: &HeaderMap) -> bool {
		self.public(headers)
			.is_some_and(|public| public.page.starts_with("https://"))
	}

	/// The page's origin, as the browser that sent a request names it.
	pub(super) fn page(&self, headers: &HeaderMap) -> Option<String> {
		match self.public(headers) {
			Some(public) => Some(public.page.clone()),
			None => host(headers).map(|host| format!("http://{host}")),
		}
	}

	/// A version's origin, for the browser that sent a request to the page.
	pub(super) fn version(&self, headers: &HeaderMap, side: Side) -> Option<String> {
		if let Some(public) = self.public(headers) {
			return Some(public.of(side).to_owned());
		}

		let url = url::Url::parse(&format!("http://{}", host(headers)?)).ok()?;
		let port = match side {
			Side::Before => self.before.port(),
			Side::After => self.after.port(),
		};
		Some(format!("http://{}:{port}", url.host_str()?))
	}

	/// Where the page loads each version, for the browser that sent a request.
	pub(super) fn frames(&self, headers: &HeaderMap, token: &str) -> Option<Frames> {
		let frame = |side| Some(format!("{}{OPEN}/{token}", self.version(headers, side)?));
		Some(Frames {
			before: frame(Side::Before)?,
			after: frame(Side::After)?,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn from(host: &str) -> HeaderMap {
		HeaderMap::from_iter([(header::HOST, host.parse().unwrap())])
	}

	fn addresses() -> Addresses {
		Addresses {
			page: ([127, 0, 0, 1], 7350).into(),
			before: ([127, 0, 0, 1], 7351).into(),
			after: ([127, 0, 0, 1], 7352).into(),
			public: Some(Public {
				page: "https://r-a.example.com".into(),
				before: "https://r-a-before.example.com".into(),
				after: "https://r-a-after.example.com".into(),
				door: None,
			}),
		}
	}

	#[test]
	fn a_page_finds_the_versions_where_it_is_itself() {
		let addresses = addresses();
		let frames = |host: &str| addresses.frames(&from(host), "token").unwrap();
		assert_eq!(
			frames("localhost:7350").before,
			"http://localhost:7351/_leptoskit/review/open/token"
		);
		assert_eq!(
			frames("[fd7a::1]:7350").after,
			"http://[fd7a::1]:7352/_leptoskit/review/open/token"
		);
		assert_eq!(
			frames("r-a.example.com").after,
			"https://r-a-after.example.com/_leptoskit/review/open/token"
		);
	}

	#[test]
	fn only_the_public_addresses_are_secure() {
		let addresses = addresses();
		assert!(addresses.is_secure(&from("r-a-before.example.com")));
		assert!(!addresses.is_secure(&from("127.0.0.1:7350")));
		assert!(!addresses.is_secure(&HeaderMap::new()));
		assert_eq!(
			addresses.page(&from("r-a.example.com")).as_deref(),
			Some("https://r-a.example.com")
		);
		assert_eq!(
			addresses.page(&from("mac.local:7350")).as_deref(),
			Some("http://mac.local:7350")
		);
	}
}
