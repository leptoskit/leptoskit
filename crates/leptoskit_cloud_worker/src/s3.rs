//! Pure-Rust AWS Signature Version 4 S3/R2 HTTP client shared by database
//! backups and static web-asset uploads.
//!
//! Uses path-style addressing (`{endpoint}/{bucket}/{key}`) so Cloudflare R2,
//! Backblaze B2, `MinIO`, AWS S3, and loopback test servers work identically
//! without extra crate dependencies. Credentials are never printed in `Debug`
//! or error messages.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::DateTime;
use chrono::Utc;
use hmac::Mac as _;
use reqwest::Method;
use reqwest::StatusCode;
use sha2::Digest as _;
use url::Url;

type HmacSha256 = hmac::Hmac<sha2::Sha256>;

/// SHA-256 hex digest of an empty request payload.
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// Default timeout per S3 HTTP request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// S3 access credentials whose `Debug` output never reveals the secret key.
#[derive(Clone, PartialEq, Eq)]
pub struct S3Credentials {
	pub access_key_id: String,
	pub secret_access_key: String,
}

impl std::fmt::Debug for S3Credentials {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("S3Credentials")
			.field("access_key_id", &"[redacted]")
			.field("secret_access_key", &"[redacted]")
			.finish()
	}
}

impl S3Credentials {
	/// Constructs credentials from explicit values.
	///
	/// # Errors
	///
	/// Returns an error if either key is empty.
	pub fn new(
		access_key_id: impl Into<String>,
		secret_access_key: impl Into<String>,
	) -> Result<Self, String> {
		let access_key_id = access_key_id.into();
		let secret_access_key = secret_access_key.into();

		if access_key_id.trim().is_empty() || secret_access_key.trim().is_empty() {
			return Err("S3 access key ID and secret access key must be non-empty".to_owned());
		}

		Ok(Self {
			access_key_id,
			secret_access_key,
		})
	}

	/// Loads S3 credentials from `LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID` /
	/// `LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY`, falling back to
	/// `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY`.
	///
	/// # Errors
	///
	/// Returns an error when neither pair is set in the process environment.
	pub fn from_env() -> Result<Self, String> {
		let pair = |ak: &str, sk: &str| -> Option<(String, String)> {
			let a = std::env::var(ak).ok().filter(|v| !v.trim().is_empty())?;
			let s = std::env::var(sk).ok().filter(|v| !v.trim().is_empty())?;
			Some((a, s))
		};
		let (access_key_id, secret_access_key) = pair(
			"LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID",
			"LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY",
		)
		.or_else(|| pair("AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"))
		.ok_or_else(|| {
			"S3 credentials are not configured (set LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID and \
			 LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY, or AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY)"
				.to_owned()
		})?;
		Self::new(access_key_id, secret_access_key)
	}
}

/// Validated S3/R2 bucket target configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S3Target {
	pub bucket: String,
	pub endpoint: String,
	pub region: String,
	pub prefix: Option<String>,
}

/// Validates an S3 bucket name (`3..=63` lowercase alphanumeric/hyphen/dot).
///
/// # Errors
///
/// Returns an error message when the bucket name is malformed.
pub fn validate_bucket(label: &str, bucket: &str) -> Result<String, String> {
	let valid = (3..=63).contains(&bucket.len())
		&& !bucket.starts_with(['-', '.'])
		&& !bucket.ends_with(['-', '.'])
		&& bucket.bytes().all(|byte| {
			byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.')
		});

	if !valid {
		return Err(format!(
			"invalid {label} `{bucket}` (expected 3..=63 lowercase alphanumeric/hyphen/dot \
			 characters)"
		));
	}

	Ok(bucket.to_owned())
}

/// Validates an S3 endpoint URL (HTTPS, or HTTP on loopback for tests; no
/// embedded credentials, query, or fragment).
///
/// # Errors
///
/// Returns an error message when the URL is invalid or insecure.
pub fn validate_endpoint(label: &str, endpoint: &str) -> Result<String, String> {
	let parsed = Url::parse(endpoint).map_err(|_| format!("invalid {label} URL"))?;
	let is_loopback = parsed
		.host_str()
		.is_some_and(|host| matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]"));
	let scheme_ok = parsed.scheme() == "https" || (parsed.scheme() == "http" && is_loopback);

	if !scheme_ok
		|| parsed.host_str().is_none()
		|| !parsed.username().is_empty()
		|| parsed.password().is_some()
		|| parsed.query().is_some()
		|| parsed.fragment().is_some()
		|| endpoint.chars().any(|c| c.is_control() || c == ',')
	{
		return Err(format!(
			"{label} must be an HTTPS URL without embedded credentials, query, or fragment"
		));
	}
	Ok(endpoint.trim_end_matches('/').to_owned())
}

/// Validates an S3 signing region (`auto`, `us-east-1`, etc.).
///
/// # Errors
///
/// Returns an error message when the region identifier is malformed.
pub fn validate_region(label: &str, region: &str) -> Result<String, String> {
	let valid = !region.is_empty()
		&& region.len() <= 64
		&& region
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));

	if !valid {
		return Err(format!(
			"invalid {label} `{region}` (expected alphanumeric/hyphen identifier)"
		));
	}

	Ok(region.to_owned())
}

/// Validates and normalizes an optional S3 key prefix (no leading/trailing
/// slashes, no `..`, no control characters or whitespace).
///
/// # Errors
///
/// Returns an error message when the prefix contains forbidden characters or
/// path traversal segments.
pub fn validate_prefix(label: &str, prefix: &str) -> Result<Option<String>, String> {
	let trimmed = prefix.trim_matches('/');

	if trimmed.is_empty() {
		return Ok(None);
	}

	if trimmed.len() > 200
		|| !trimmed
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/' | b'.'))
		|| trimmed
			.split('/')
			.any(|segment| segment.is_empty() || segment == "." || segment == "..")
	{
		return Err(format!("invalid {label}: use safe relative path segments"));
	}
	Ok(Some(trimmed.to_owned()))
}

/// Authenticated S3/R2 HTTP client using AWS Signature Version 4.
#[derive(Clone)]
pub struct S3Client {
	http: reqwest::Client,
	bucket: String,
	endpoint: Url,
	base_path: String,
	host_header: String,
	region: String,
	prefix: Option<String>,
	credentials: S3Credentials,
}

impl std::fmt::Debug for S3Client {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("S3Client")
			.field("bucket", &self.bucket)
			.field("endpoint", &self.endpoint.as_str())
			.field("region", &self.region)
			.field("prefix", &self.prefix)
			.finish_non_exhaustive()
	}
}

impl S3Client {
	/// Creates a validated `SigV4` S3 client.
	///
	/// # Errors
	///
	/// Returns an error when `target` is invalid or the HTTP client cannot be
	/// constructed.
	pub fn new(target: S3Target, credentials: S3Credentials) -> Result<Self, String> {
		let bucket = validate_bucket("S3 bucket", &target.bucket)?;
		let endpoint_str = validate_endpoint("S3 endpoint", &target.endpoint)?;
		let region = validate_region("S3 region", &target.region)?;

		let prefix = match target.prefix {
			Some(raw) => validate_prefix("S3 prefix", &raw)?,
			None => None,
		};

		let endpoint = Url::parse(&endpoint_str)
			.map_err(|_| format!("invalid S3 endpoint `{endpoint_str}`"))?;
		let host = endpoint
			.host_str()
			.ok_or_else(|| "S3 endpoint has no host".to_owned())?;

		let host_header = match endpoint.port() {
			Some(port) => format!("{host}:{port}"),
			None => host.to_owned(),
		};

		let base_path = endpoint.path().trim_end_matches('/').to_owned();

		let http = reqwest::Client::builder()
			.timeout(REQUEST_TIMEOUT)
			.redirect(reqwest::redirect::Policy::none())
			.build()
			.map_err(|error| format!("couldn't build S3 HTTP client: {error}"))?;

		Ok(Self {
			http,
			bucket,
			endpoint,
			base_path,
			host_header,
			region,
			prefix,
			credentials,
		})
	}

	/// Target bucket name.
	#[must_use]
	pub fn bucket(&self) -> &str {
		&self.bucket
	}

	/// Optional normalized key prefix.
	#[must_use]
	pub fn prefix(&self) -> Option<&str> {
		self.prefix.as_deref()
	}

	/// Prepends the client's configured prefix (if any) to `relative_key`.
	#[must_use]
	pub fn prefixed_key(&self, relative_key: &str) -> String {
		let trimmed = relative_key.trim_start_matches('/');

		match &self.prefix {
			Some(prefix) => format!("{prefix}/{trimmed}"),
			None => trimmed.to_owned(),
		}
	}

	/// Formats a credential-free `s3://<bucket>/<key>` location string.
	#[must_use]
	pub fn s3_uri(&self, key: &str) -> String {
		format!("s3://{}/{}", self.bucket, key.trim_start_matches('/'))
	}

	fn build_object_target(&self, key: &str) -> (Url, String) {
		let canonical_uri = encode_s3_path(&self.base_path, &self.bucket, Some(key));
		let mut url = self.endpoint.clone();
		url.set_path(&canonical_uri);
		url.set_query(None);
		url.set_fragment(None);
		(url, canonical_uri)
	}

	/// Issues a `SigV4`-signed `HEAD` request for `key`.
	///
	/// Returns `Ok(Some(content_length))` when the object exists (200 OK), or
	/// `Ok(None)` when absent (404 Not Found).
	///
	/// # Errors
	///
	/// Returns an error if the request fails or the server returns a non-200 /
	/// non-404 status.
	pub async fn head_object(&self, key: &str) -> Result<Option<u64>, String> {
		let (url, canonical_uri) = self.build_object_target(key);
		let extra = BTreeMap::new();
		let signed = sign_request(
			"HEAD",
			&canonical_uri,
			"",
			&self.host_header,
			EMPTY_SHA256,
			&extra,
			Utc::now(),
			&self.region,
			&self.credentials,
		);
		let mut request = self.http.request(Method::HEAD, url);

		for (name, value) in signed {
			request = request.header(&name, &value);
		}

		let response = request
			.send()
			.await
			.map_err(|error| format!("S3 HEAD `{key}` failed: {error}"))?;

		match response.status() {
			StatusCode::OK => {
				let length = response
					.headers()
					.get(reqwest::header::CONTENT_LENGTH)
					.and_then(|value| value.to_str().ok())
					.and_then(|text| text.parse::<u64>().ok())
					.unwrap_or(0);
				Ok(Some(length))
			}
			StatusCode::NOT_FOUND => Ok(None),
			status => Err(format!("S3 HEAD `{key}` returned HTTP {}", status.as_u16())),
		}
	}

	/// Issues a `SigV4`-signed `PUT` request uploading `body` to `key`.
	///
	/// # Errors
	///
	/// Returns an error if the request fails or returns a non-success status.
	pub async fn put_object(
		&self,
		key: &str,
		body: Vec<u8>,
		content_type: Option<&str>,
		cache_control: Option<&str>,
		content_encoding: Option<&str>,
	) -> Result<(), String> {
		let payload_hash = hex::encode(sha2::Sha256::digest(&body));
		let length = body.len() as u64;
		let mut extra = BTreeMap::new();

		if let Some(ct) = content_type {
			extra.insert("content-type".to_owned(), ct.to_owned());
		}

		if let Some(cc) = cache_control {
			extra.insert("cache-control".to_owned(), cc.to_owned());
		}

		if let Some(ce) = content_encoding {
			extra.insert("content-encoding".to_owned(), ce.to_owned());
		}

		self.put_body(key, body.into(), length, &payload_hash, &extra)
			.await
	}

	pub(crate) async fn put_dump(
		&self,
		key: &str,
		path: &std::path::Path,
		metadata: &crate::backups::BackupMetadata,
	) -> Result<(), String> {
		let file = tokio::fs::File::open(path)
			.await
			.map_err(|e| format!("couldn't open dump for upload: {e}"))?;
		let headers = BTreeMap::from([(
			"content-type".to_owned(),
			"application/octet-stream".to_owned(),
		)]);
		self.put_body(key, file.into(), metadata.bytes, &metadata.sha256, &headers)
			.await
	}

	async fn put_body(
		&self,
		key: &str,
		body: reqwest::Body,
		length: u64,
		payload_hash: &str,
		extra: &BTreeMap<String, String>,
	) -> Result<(), String> {
		let (url, canonical_uri) = self.build_object_target(key);
		let signed = sign_request(
			"PUT",
			&canonical_uri,
			"",
			&self.host_header,
			payload_hash,
			extra,
			Utc::now(),
			&self.region,
			&self.credentials,
		);
		let mut request = self
			.http
			.request(Method::PUT, url)
			.header("content-length", length)
			.body(body);

		for (name, value) in signed {
			request = request.header(&name, &value);
		}

		let response = request
			.send()
			.await
			.map_err(|error| format!("S3 PUT `{key}` failed: {error}"))?;

		if response.status().is_success() {
			Ok(())
		} else {
			Err(format!(
				"S3 PUT `{key}` returned HTTP {}",
				response.status().as_u16()
			))
		}
	}

	/// Issues a `SigV4`-signed `GET` request downloading `key`, enforcing an
	/// optional `max_bytes` bound as chunks stream in.
	///
	/// # Errors
	///
	/// Returns an error if the object is missing, exceeds `max_bytes`, or the
	/// transfer fails.
	pub async fn get_object(&self, key: &str, max_bytes: Option<u64>) -> Result<Vec<u8>, String> {
		let mut response = self.get_response(key, max_bytes).await?;
		let mut out = Vec::new();

		while let Some(chunk) = response
			.chunk()
			.await
			.map_err(|error| format!("S3 GET stream failed: {error}"))?
		{
			if max_bytes
				.is_some_and(|limit| (out.len() as u64).saturating_add(chunk.len() as u64) > limit)
			{
				return Err("S3 object exceeded size limit".into());
			}
			out.extend_from_slice(&chunk);
		}

		Ok(out)
	}

	pub(crate) async fn get_response(
		&self,
		key: &str,
		max_bytes: Option<u64>,
	) -> Result<reqwest::Response, String> {
		let (url, canonical_uri) = self.build_object_target(key);
		let extra = BTreeMap::new();
		let signed = sign_request(
			"GET",
			&canonical_uri,
			"",
			&self.host_header,
			EMPTY_SHA256,
			&extra,
			Utc::now(),
			&self.region,
			&self.credentials,
		);
		let mut request = self.http.request(Method::GET, url);

		for (name, value) in signed {
			request = request.header(&name, &value);
		}

		let response = request
			.send()
			.await
			.map_err(|error| format!("S3 GET `{key}` failed: {error}"))?;

		if !response.status().is_success() {
			return Err(format!(
				"S3 GET `{key}` returned HTTP {}",
				response.status().as_u16()
			));
		}

		if let (Some(limit), Some(declared)) = (max_bytes, response.content_length())
			&& declared > limit
		{
			return Err(format!(
				"S3 object `{key}` ({declared} bytes) exceeds maximum allowed size of {limit} \
				 bytes"
			));
		}
		Ok(response)
	}

	/// Issues a `SigV4`-signed `DELETE` request for `key`, treating 404 as
	/// already deleted.
	///
	/// # Errors
	///
	/// Returns an error if the request fails or returns an unexpected status.
	pub async fn delete_object(&self, key: &str) -> Result<(), String> {
		let (url, canonical_uri) = self.build_object_target(key);
		let extra = BTreeMap::new();
		let signed = sign_request(
			"DELETE",
			&canonical_uri,
			"",
			&self.host_header,
			EMPTY_SHA256,
			&extra,
			Utc::now(),
			&self.region,
			&self.credentials,
		);
		let mut request = self.http.request(Method::DELETE, url);

		for (name, value) in signed {
			request = request.header(&name, &value);
		}

		let response = request
			.send()
			.await
			.map_err(|error| format!("S3 DELETE `{key}` failed: {error}"))?;

		if response.status().is_success() || response.status() == StatusCode::NOT_FOUND {
			Ok(())
		} else {
			Err(format!(
				"S3 DELETE `{key}` returned HTTP {}",
				response.status().as_u16()
			))
		}
	}

	/// Lists object keys under `prefix` via S3 `ListObjectsV2`.
	///
	/// # Errors
	///
	/// Returns an error if the request fails or returns a non-success status.
	pub async fn list_keys(&self, prefix: &str) -> Result<Vec<String>, String> {
		let canonical_uri = encode_s3_path(&self.base_path, &self.bucket, None);
		let mut keys = Vec::new();
		let mut seen = std::collections::BTreeSet::new();
		let mut token = None;

		loop {
			let mut canonical_query = format!("list-type=2&prefix={}", uri_encode(prefix, true));

			if let Some(token) = token.as_deref() {
				canonical_query = format!(
					"continuation-token={}&{canonical_query}",
					uri_encode(token, true)
				);
			}

			let mut url = self.endpoint.clone();
			url.set_path(&canonical_uri);
			url.set_query(Some(&canonical_query));
			url.set_fragment(None);

			let extra = BTreeMap::new();
			let signed = sign_request(
				"GET",
				&canonical_uri,
				&canonical_query,
				&self.host_header,
				EMPTY_SHA256,
				&extra,
				Utc::now(),
				&self.region,
				&self.credentials,
			);
			let mut request = self.http.request(Method::GET, url);

			for (name, value) in signed {
				request = request.header(&name, &value);
			}

			let response = request
				.send()
				.await
				.map_err(|error| format!("S3 LIST `{prefix}` failed: {error}"))?;

			if !response.status().is_success() {
				return Err(format!(
					"S3 LIST `{prefix}` returned HTTP {}",
					response.status().as_u16()
				));
			}

			let body = response
				.text()
				.await
				.map_err(|error| format!("S3 LIST `{prefix}` body failed: {error}"))?;
			let page = parse_list_keys_xml(&body);

			if page.iter().any(|key| !key.starts_with(prefix)) {
				return Err("S3 LIST returned a key outside its prefix".into());
			}

			keys.extend(page);

			if !body.contains("<IsTruncated>true</IsTruncated>") {
				return Ok(keys);
			}

			let next = body
				.split_once("<NextContinuationToken>")
				.and_then(|(_, rest)| rest.split_once("</NextContinuationToken>"))
				.map(|(value, _)| unescape_xml(value))
				.filter(|value| !value.is_empty())
				.ok_or_else(|| "S3 LIST missing continuation token".to_owned())?;

			if !seen.insert(next.clone()) {
				return Err("S3 LIST repeated a continuation token".into());
			}

			token = Some(next);
		}
	}
}

/// Computes AWS Signature Version 4 headers (`x-amz-date`,
/// `x-amz-content-sha256`, `authorization`, plus any `extra_headers`).
#[expect(
	clippy::too_many_arguments,
	reason = "AWS SigV4 canonical request parameters are explicit and distinct"
)]
#[must_use]
pub fn sign_request(
	method: &str,
	canonical_uri: &str,
	canonical_query: &str,
	host: &str,
	payload_sha256_hex: &str,
	extra_headers: &BTreeMap<String, String>,
	now: DateTime<Utc>,
	region: &str,
	credentials: &S3Credentials,
) -> BTreeMap<String, String> {
	let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
	let date_stamp = now.format("%Y%m%d").to_string();

	let mut canonical_headers_map = BTreeMap::new();
	canonical_headers_map.insert("host".to_owned(), host.trim().to_owned());
	canonical_headers_map.insert(
		"x-amz-content-sha256".to_owned(),
		payload_sha256_hex.to_owned(),
	);
	canonical_headers_map.insert("x-amz-date".to_owned(), amz_date.clone());

	for (key, value) in extra_headers {
		canonical_headers_map.insert(key.to_ascii_lowercase(), value.trim().to_owned());
	}

	let mut canonical_headers = String::new();
	let mut signed_headers = String::new();

	for (idx, (key, value)) in canonical_headers_map.iter().enumerate() {
		canonical_headers.push_str(key);
		canonical_headers.push(':');
		canonical_headers.push_str(value);
		canonical_headers.push('\n');

		if idx > 0 {
			signed_headers.push(';');
		}

		signed_headers.push_str(key);
	}

	let canonical_request = [
		method,
		canonical_uri,
		canonical_query,
		&canonical_headers,
		&signed_headers,
		payload_sha256_hex,
	]
	.join("\n");
	let canonical_request_hash = hex::encode(sha2::Sha256::digest(canonical_request.as_bytes()));
	let credential_scope = format!("{date_stamp}/{region}/s3/aws4_request");
	let string_to_sign =
		format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{canonical_request_hash}");

	let k_date = hmac_sha256(
		format!("AWS4{}", credentials.secret_access_key).as_bytes(),
		date_stamp.as_bytes(),
	);
	let k_region = hmac_sha256(&k_date, region.as_bytes());
	let k_service = hmac_sha256(&k_region, b"s3");
	let k_signing = hmac_sha256(&k_service, b"aws4_request");
	let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));

	let authorization = format!(
		"AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, \
		 Signature={signature}",
		credentials.access_key_id
	);

	let mut out = extra_headers.clone();
	out.insert("x-amz-date".to_owned(), amz_date);
	out.insert(
		"x-amz-content-sha256".to_owned(),
		payload_sha256_hex.to_owned(),
	);
	out.insert("authorization".to_owned(), authorization);
	out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
	let mut mac = HmacSha256::new_from_slice(key).expect("HMAC-SHA256 accepts keys of any length");
	mac.update(data);
	mac.finalize().into_bytes().into()
}

fn encode_s3_path(base_path: &str, bucket: &str, key: Option<&str>) -> String {
	let mut path = String::new();

	if !base_path.is_empty() {
		path.push_str(base_path);
	}

	path.push('/');
	path.push_str(&uri_encode(bucket, true));

	if let Some(key) = key {
		let trimmed = key.trim_start_matches('/');

		if !trimmed.is_empty() {
			path.push('/');
			path.push_str(&uri_encode(trimmed, false));
		}
	}

	path
}

fn uri_encode(input: &str, encode_slash: bool) -> String {
	use std::fmt::Write as _;

	let mut out = String::with_capacity(input.len());

	for byte in input.bytes() {
		let keep = byte.is_ascii_alphanumeric()
			|| matches!(byte, b'-' | b'_' | b'.' | b'~')
			|| (!encode_slash && byte == b'/');

		if keep {
			out.push(char::from(byte));
		} else {
			let _ = write!(out, "%{byte:02X}");
		}
	}

	out
}

fn parse_list_keys_xml(xml: &str) -> Vec<String> {
	let mut keys = Vec::new();
	let mut rest = xml;

	while let Some(start) = rest.find("<Key>") {
		let after_start = &rest[start + "<Key>".len()..];
		let Some(end) = after_start.find("</Key>") else {
			break;
		};
		let raw = &after_start[..end];
		keys.push(unescape_xml(raw));

		rest = &after_start[end + "</Key>".len()..];
	}

	keys
}

fn unescape_xml(raw: &str) -> String {
	raw.replace("&amp;", "&")
		.replace("&lt;", "<")
		.replace("&gt;", ">")
		.replace("&quot;", "\"")
		.replace("&apos;", "'")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn sigv4_produces_canonical_authorization_header() {
		let creds = S3Credentials::new("AKIAEXAMPLE", "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY")
			.expect("creds");
		let now = DateTime::parse_from_rfc3339("2026-11-30T05:00:00Z")
			.expect("ts")
			.with_timezone(&Utc);
		let mut extra = BTreeMap::new();
		extra.insert("content-type".to_owned(), "application/wasm".to_owned());
		extra.insert(
			"cache-control".to_owned(),
			"public, max-age=31536000, immutable".to_owned(),
		);
		let headers = sign_request(
			"PUT",
			"/my-bucket/blobs/sha256/abc",
			"",
			"r2.example.com",
			EMPTY_SHA256,
			&extra,
			now,
			"auto",
			&creds,
		);
		assert_eq!(headers["x-amz-date"], "20261130T050000Z");
		assert_eq!(headers["x-amz-content-sha256"], EMPTY_SHA256);

		let auth = &headers["authorization"];
		assert!(auth.starts_with(
			"AWS4-HMAC-SHA256 Credential=AKIAEXAMPLE/20261130/auto/s3/aws4_request, \
			 SignedHeaders=cache-control;content-type;host;x-amz-content-sha256;x-amz-date, \
			 Signature="
		));
		let sig = auth.rsplit_once("Signature=").expect("sig").1;
		assert_eq!(
			sig,
			"c2952a728c235fd58170d40ea371766e97c69fbd81f79c915013d4295053eb5c"
		);
	}

	#[test]
	fn credentials_debug_is_redacted() {
		let creds = S3Credentials::new("AKIA-SECRET-ID", "SUPER-SECRET-KEY").expect("creds");
		let debug = format!("{creds:?}");
		assert!(!debug.contains("AKIA-SECRET-ID"));
		assert!(!debug.contains("SUPER-SECRET-KEY"));
	}

	#[test]
	fn parses_list_objects_v2_xml_keys() {
		let xml = r"<ListBucketResult><Contents><Key>backups/a&amp;b.dump</Key></Contents><Contents><Key>backups/c.meta.json</Key></Contents></ListBucketResult>";
		assert_eq!(
			parse_list_keys_xml(xml),
			vec![
				"backups/a&b.dump".to_owned(),
				"backups/c.meta.json".to_owned()
			]
		);
	}
}
