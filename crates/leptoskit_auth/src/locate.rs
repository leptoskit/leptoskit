//! Where a request came from, roughly, for the list of devices: a city at
//! most. An edge network in front of the server can say, in headers it
//! sets; an IP geolocation database is the app's to add, through
//! [`Locate`].

use std::net::IpAddr;

use axum::http::HeaderMap;

use crate::Place;

/// Says roughly where a request came from, for the list of devices.
/// [`EdgeHeaders`] reads the headers an edge network sets; a closure can
/// look the address up in an IP geolocation database:
///
/// ```ignore
/// Auth::builder(&db, keys).locate(move |ip: Option<IpAddr>, _: &HeaderMap| {
/// 	let city = cities.lookup(ip?)?;
/// 	Place::new(city.name.as_deref(), city.country_code.as_deref())
/// });
/// ```
///
/// Only a place's city and country are kept, so it never says more than
/// which city someone was in.
pub trait Locate: Send + Sync + 'static {
	/// Where the request from `ip`, with `headers`, came from, if known.
	fn locate(&self, ip: Option<IpAddr>, headers: &HeaderMap) -> Option<Place>;
}

impl<F> Locate for F
where
	F: Fn(Option<IpAddr>, &HeaderMap) -> Option<Place> + Send + Sync + 'static,
{
	fn locate(&self, ip: Option<IpAddr>, headers: &HeaderMap) -> Option<Place> {
		self(ip, headers)
	}
}

/// The place an edge network in front of the server says a request came
/// from, in the headers it sets. Like `client_ip_header`, only use it
/// behind an edge that always sets them: anyone can send these headers to
/// a server that's reachable directly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeHeaders {
	city: String,
	country: String,
}

impl EdgeHeaders {
	/// Headers named `city` and `country`, lower-cased: the city's name, as
	/// UTF-8, percent-encoded or not, and the country's ISO 3166-1 alpha-2
	/// code.
	pub fn new(city: impl Into<String>, country: impl Into<String>) -> Self {
		Self {
			city: city.into().to_ascii_lowercase(),
			country: country.into().to_ascii_lowercase(),
		}
	}

	/// Cloudflare's `cf-ipcity`, which its "Add visitor location headers"
	/// managed transform adds, and `cf-ipcountry`, which IP geolocation
	/// adds.
	pub fn cloudflare() -> Self {
		Self::new("cf-ipcity", "cf-ipcountry")
	}

	/// Vercel's `x-vercel-ip-city` and `x-vercel-ip-country`.
	pub fn vercel() -> Self {
		Self::new("x-vercel-ip-city", "x-vercel-ip-country")
	}

	/// Amazon's `cloudfront-viewer-city` and
	/// `cloudfront-viewer-country`, which reach the server when the
	/// distribution's origin request policy includes them.
	pub fn cloudfront() -> Self {
		Self::new("cloudfront-viewer-city", "cloudfront-viewer-country")
	}
}

impl Locate for EdgeHeaders {
	fn locate(&self, _: Option<IpAddr>, headers: &HeaderMap) -> Option<Place> {
		let text = |name: &str| {
			headers
				.get(name)
				.and_then(|value| std::str::from_utf8(value.as_bytes()).ok())
				.map(percent_decoded)
		};
		Place::new(text(&self.city).as_deref(), text(&self.country).as_deref())
	}
}

/// `text` with its `%XX` escapes decoded, as Vercel and Amazon send a
/// city's non-ASCII letters, or `text` itself when they don't make UTF-8.
fn percent_decoded(text: &str) -> String {
	let bytes = text.as_bytes();
	let mut decoded = Vec::with_capacity(bytes.len());
	let mut index = 0;

	while index < bytes.len() {
		let escaped = (bytes[index] == b'%')
			.then(|| bytes.get(index + 1..index + 3))
			.flatten()
			.and_then(|hex| std::str::from_utf8(hex).ok())
			.and_then(|hex| u8::from_str_radix(hex, 16).ok());

		if let Some(byte) = escaped {
			decoded.push(byte);
			index += 3;
		} else {
			decoded.push(bytes[index]);
			index += 1;
		}
	}

	String::from_utf8(decoded).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
	use axum::http::HeaderValue;

	use super::*;

	fn headers(pairs: &[(&'static str, &[u8])]) -> HeaderMap {
		let mut headers = HeaderMap::new();

		for (name, value) in pairs {
			headers.insert(*name, HeaderValue::from_bytes(value).unwrap());
		}

		headers
	}

	#[test]
	fn each_edge_says_where_in_its_own_headers() {
		let lagos = Some(Place {
			city: Some("Lagos".into()),
			country: Some("NG".into()),
		});

		assert_eq!(
			EdgeHeaders::cloudflare().locate(
				None,
				&headers(&[("cf-ipcity", b"Lagos"), ("cf-ipcountry", b"NG")])
			),
			lagos
		);
		assert_eq!(
			EdgeHeaders::vercel().locate(
				None,
				&headers(&[
					("x-vercel-ip-city", b"Lagos"),
					("x-vercel-ip-country", b"ng")
				])
			),
			lagos
		);
		// Non-ASCII letters: percent-encoded by Vercel and CloudFront, and
		// UTF-8 by Cloudflare.
		let zurich = Some(Place {
			city: Some("Zürich".into()),
			country: Some("CH".into()),
		});
		assert_eq!(
			EdgeHeaders::cloudfront().locate(
				None,
				&headers(&[
					("cloudfront-viewer-city", b"Z%C3%BCrich"),
					("cloudfront-viewer-country", b"CH")
				])
			),
			zurich
		);
		assert_eq!(
			EdgeHeaders::cloudflare().locate(
				None,
				&headers(&[("cf-ipcity", "Zürich".as_bytes()), ("cf-ipcountry", b"CH")])
			),
			zurich
		);
	}

	#[test]
	fn only_usable_places_are_kept() {
		let cloudflare = |pairs: &[(&'static str, &[u8])]| {
			EdgeHeaders::cloudflare().locate(None, &headers(pairs))
		};

		assert_eq!(cloudflare(&[]), None);
		// No country, and Tor, aren't countries.
		assert_eq!(cloudflare(&[("cf-ipcountry", b"XX")]), None);
		assert_eq!(cloudflare(&[("cf-ipcountry", b"T1")]), None);
		assert_eq!(cloudflare(&[("cf-ipcountry", b"Nigeria")]), None);
		assert_eq!(
			cloudflare(&[("cf-ipcity", b"La\tgos"), ("cf-ipcountry", b"NG")]),
			Some(Place {
				city: None,
				country: Some("NG".into()),
			})
		);
		let long = "a".repeat(300);
		assert_eq!(
			cloudflare(&[("cf-ipcity", long.as_bytes())])
				.unwrap()
				.city
				.unwrap()
				.len(),
			100
		);
		// A broken escape is kept as it came.
		assert_eq!(percent_decoded("100%"), "100%");

		assert_eq!(percent_decoded("%FF%FE"), "%FF%FE");
	}

	#[test]
	fn a_closure_locates_too() {
		let locate = |ip: Option<IpAddr>, _: &HeaderMap| {
			ip.and_then(|_| Place::new(Some("Lagos"), Some("NG")))
		};

		assert!(locate.locate(None, &HeaderMap::new()).is_none());
		assert!(
			locate
				.locate(Some("203.0.113.9".parse().unwrap()), &HeaderMap::new())
				.is_some()
		);
	}
}
