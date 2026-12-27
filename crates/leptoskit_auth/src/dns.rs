//! Reading a domain's DNS records, to prove an organization controls the
//! domain: it publishes a `TXT` record holding a token only it was given.
//!
//! [`DnsOverHttps`] asks a DNS-over-HTTPS resolver
//! ([RFC 8484](https://www.rfc-editor.org/rfc/rfc8484)), Cloudflare's by
//! default, so the answer doesn't depend on the server's own resolver and
//! its cache. An app can read records its own way with
//! [`AuthBuilder::domain_records`](crate::AuthBuilder::domain_records).

#![cfg_attr(
	not(feature = "organizations"),
	allow(dead_code, reason = "only organizations read DNS records")
)]

use std::future::Future;
use std::pin::Pin;

use crate::Result;

/// Where proving a domain by DNS reads its `TXT` records, for
/// [`AuthBuilder::domain_records`](crate::AuthBuilder::domain_records).
///
/// ```ignore
/// struct Fixed(Vec<String>);
///
/// impl auth::DomainRecords for Fixed {
/// 	async fn txt(&self, _name: &str) -> auth::Result<Vec<String>> {
/// 		Ok(self.0.clone())
/// 	}
/// }
/// ```
pub trait DomainRecords: Send + Sync {
	/// The `TXT` records at `name`, such as `_myapp-challenge.acme.com`,
	/// each with its strings joined: none when the name has none, or
	/// doesn't exist. [`AuthError::Dns`](crate::AuthError::Dns) when they
	/// couldn't be read.
	fn txt(&self, name: &str) -> impl Future<Output = Result<Vec<String>>> + Send;
}

/// The dyn-friendly form of [`DomainRecords`].
pub(crate) trait RecordsFn: Send + Sync {
	fn txt<'a>(
		&'a self,
		name: &'a str,
	) -> Pin<Box<dyn Future<Output = Result<Vec<String>>> + Send + 'a>>;
}

/// Erases the app's record reader's type.
pub(crate) struct Records<R>(pub(crate) R);

impl<R: DomainRecords> RecordsFn for Records<R> {
	fn txt<'a>(
		&'a self,
		name: &'a str,
	) -> Pin<Box<dyn Future<Output = Result<Vec<String>>> + Send + 'a>> {
		Box::pin(self.0.txt(name))
	}
}

/// Reads records from a DNS-over-HTTPS resolver, such as
/// [`CLOUDFLARE_DNS`](crate::CLOUDFLARE_DNS) or
/// `https://dns.google/dns-query`, with RFC 8484's `GET` form.
#[cfg(feature = "organizations")]
#[derive(Clone, Debug)]
pub struct DnsOverHttps {
	resolver: String,
	http: reqwest::Client,
}

#[cfg(feature = "organizations")]
impl DnsOverHttps {
	/// Asks the resolver at `resolver`, such as
	/// `https://cloudflare-dns.com/dns-query`.
	pub fn new(resolver: impl Into<String>) -> Self {
		let http = reqwest::Client::builder()
			.timeout(std::time::Duration::from_secs(10))
			.build()
			.unwrap_or_default();
		Self {
			resolver: resolver.into(),
			http,
		}
	}
}

#[cfg(feature = "organizations")]
impl DomainRecords for DnsOverHttps {
	async fn txt(&self, name: &str) -> Result<Vec<String>> {
		use base64::Engine as _;
		use base64::engine::general_purpose::URL_SAFE_NO_PAD;

		let failed = |error: &dyn std::fmt::Display| {
			crate::AuthError::Dns(format!("{}: {error}", self.resolver))
		};
		let query = URL_SAFE_NO_PAD.encode(query(name).map_err(|error| failed(&error))?);
		let response = self
			.http
			.get(&self.resolver)
			.query(&[("dns", query)])
			.header("accept", "application/dns-message")
			.send()
			.await
			.map_err(|error| failed(&error))?;

		if !response.status().is_success() {
			return Err(failed(&response.status()));
		}

		let body = response.bytes().await.map_err(|error| failed(&error))?;
		txt_answers(&body).map_err(|error| failed(&error))
	}
}

/// The DNS record type `TXT`.
const TXT: u16 = 16;

/// The `IN` class.
const INTERNET: u16 = 1;

/// A DNS query for `name`'s `TXT` records, in the wire format: ID 0, as
/// RFC 8484 asks so answers cache, with recursion desired.
pub(crate) fn query(name: &str) -> std::result::Result<Vec<u8>, &'static str> {
	let mut message = vec![0, 0, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];

	for label in name.trim_end_matches('.').split('.') {
		let length = u8::try_from(label.len())
			.ok()
			.filter(|&length| (1..=63).contains(&length))
			.ok_or("a name's labels have 1 to 63 characters")?;
		message.push(length);
		message.extend_from_slice(label.as_bytes());
	}

	message.push(0);

	if message.len() > 12 + 255 {
		return Err("a name has at most 255 characters");
	}

	message.extend_from_slice(&TXT.to_be_bytes());
	message.extend_from_slice(&INTERNET.to_be_bytes());
	Ok(message)
}

/// The `TXT` records in a DNS answer, each with its strings joined. A name
/// that doesn't exist has none.
pub(crate) fn txt_answers(message: &[u8]) -> std::result::Result<Vec<String>, &'static str> {
	const TRUNCATED: &str = "the resolver's answer was cut short";
	let header = message.get(..12).ok_or(TRUNCATED)?;
	let flags = u16::from_be_bytes([header[2], header[3]]);

	match flags & 0x000F {
		0 => {}
		// NXDOMAIN: no such name, so no records.
		3 => return Ok(Vec::new()),
		_ => return Err("the resolver couldn't answer"),
	}

	let questions = u16::from_be_bytes([header[4], header[5]]);
	let answers = u16::from_be_bytes([header[6], header[7]]);
	let mut at = 12;

	for _ in 0..questions {
		at = skip_name(message, at).ok_or(TRUNCATED)? + 4;
	}

	let mut records = Vec::new();

	for _ in 0..answers {
		at = skip_name(message, at).ok_or(TRUNCATED)?;
		let fixed = message.get(at..at + 10).ok_or(TRUNCATED)?;
		let kind = u16::from_be_bytes([fixed[0], fixed[1]]);
		let length = usize::from(u16::from_be_bytes([fixed[8], fixed[9]]));
		at += 10;
		let data = message.get(at..at + length).ok_or(TRUNCATED)?;
		at += length;

		if kind != TXT {
			continue;
		}

		let mut text = Vec::new();
		let mut inside = 0;

		while inside < data.len() {
			let size = usize::from(data[inside]);
			let piece = data.get(inside + 1..inside + 1 + size).ok_or(TRUNCATED)?;
			text.extend_from_slice(piece);
			inside += 1 + size;
		}

		records.push(String::from_utf8_lossy(&text).into_owned());
	}

	Ok(records)
}

/// Where the name starting at `at` ends: after its last label, or after a
/// pointer to an earlier name.
fn skip_name(message: &[u8], mut at: usize) -> Option<usize> {
	loop {
		let length = *message.get(at)?;

		match length {
			0 => return Some(at + 1),

			length if length & 0xC0 == 0xC0 => return Some(at + 2),
			length => at += 1 + usize::from(length),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::query;
	use super::txt_answers;

	/// An answer to `query`, with `records` as `TXT` records whose names
	/// point back to the question's, and a `CNAME` before them.
	fn answer(question: &[u8], rcode: u8, records: &[&[&str]]) -> Vec<u8> {
		let mut message = question.to_vec();
		message[2] = 0x81;
		message[3] = 0x80 | rcode;
		let count = u16::try_from(records.len() + 1).unwrap();
		message[6..8].copy_from_slice(&count.to_be_bytes());
		// A CNAME, which is skipped.
		message.extend_from_slice(&[0xC0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xC0, 12]);

		for strings in records {
			let mut data = Vec::new();

			for piece in *strings {
				data.push(u8::try_from(piece.len()).unwrap());
				data.extend_from_slice(piece.as_bytes());
			}

			message.extend_from_slice(&[0xC0, 12, 0, 16, 0, 1, 0, 0, 1, 44]);
			message.extend_from_slice(&u16::try_from(data.len()).unwrap().to_be_bytes());
			message.extend_from_slice(&data);
		}

		message
	}

	#[test]
	fn a_query_names_its_labels_and_asks_for_txt() {
		let message = query("_app-challenge.acme.com").unwrap();
		assert_eq!(&message[..12], &[0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
		assert_eq!(&message[12..27], b"\x0e_app-challenge");
		assert_eq!(&message[27..37], b"\x04acme\x03com\x00");
		assert_eq!(&message[37..], &[0, 16, 0, 1]);
		assert_eq!(query("acme.com.").unwrap(), query("acme.com").unwrap());
		assert!(query("acme..com").is_err());
		assert!(query(&format!("{}.com", "a".repeat(64))).is_err());
	}

	#[test]
	fn answers_join_each_records_strings_and_skip_other_kinds() {
		let question = query("_app-challenge.acme.com").unwrap();
		let records =
			txt_answers(&answer(&question, 0, &[&["v=spf1 -all"], &["abc", "def"]])).unwrap();
		assert_eq!(records, ["v=spf1 -all", "abcdef"]);
	}

	#[test]
	fn a_missing_name_has_no_records_and_failures_say_so() {
		let question = query("_app-challenge.acme.com").unwrap();
		assert_eq!(
			txt_answers(&answer(&question, 3, &[])).unwrap(),
			Vec::<String>::new()
		);
		assert!(txt_answers(&answer(&question, 2, &[])).is_err());
		let whole = answer(&question, 0, &[&["token"]]);
		assert!(txt_answers(&whole[..whole.len() - 2]).is_err());
		assert!(txt_answers(&[0, 0]).is_err());
	}
}
