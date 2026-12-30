//! Signed HTTP response receipts following RFC 9530 (`Content-Digest`) and
//! RFC 9421 (HTTP Message Signatures with Ed25519), driven by an explicit,
//! fail-closed [`ReceiptMachine`] state machine.
//!
//! Each receipt binds:
//! - the HTTP response status (`@status`),
//! - the exact SHA-256 digest of the response body (`content-digest`),
//! - the server's declared release identifier (`x-leptoskit-release`), and
//! - a deterministic binding to the exact HTTP request method, target, request
//!   body, and optional client nonce (`x-leptoskit-request-digest`).
//!
//! Pure Rust and `wasm32`-compatible so Axum servers, CLI verifiers, desktop
//! hosts, and browser verifiers share identical canonicalization and state
//! transitions.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::Signature;
use ed25519_dalek::Signer as _;
use ed25519_dalek::SigningKey;
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

/// Header carrying the RFC 9530 SHA-256 response body digest.
pub const HEADER_CONTENT_DIGEST: &str = "content-digest";
/// Header carrying the RFC 9421 signature input metadata.
pub const HEADER_SIGNATURE_INPUT: &str = "signature-input";
/// Header carrying the RFC 9421 detached Ed25519 signature.
pub const HEADER_SIGNATURE: &str = "signature";
/// Header carrying the release identifier attested by the responder.
pub const HEADER_RELEASE: &str = "x-leptoskit-release";
/// Header binding the signed response to the exact request method, target, body, and nonce.
pub const HEADER_REQUEST_DIGEST: &str = "x-leptoskit-request-digest";
/// Optional client-chosen request nonce echoed via [`HEADER_REQUEST_DIGEST`].
pub const HEADER_NONCE: &str = "x-leptoskit-nonce";

/// Fixed RFC 9421 signature label used by `LeptosKit` receipts.
pub const SIGNATURE_LABEL: &str = "lk1";
/// Fixed RFC 9421 application tag.
pub const SIGNATURE_TAG: &str = "leptoskit-receipt-v1";
/// Required covered components in canonical order.
pub const COVERED_COMPONENTS: &str =
	"(\"@status\" \"content-digest\" \"x-leptoskit-release\" \"x-leptoskit-request-digest\")";
/// Maximum allowed clock skew (seconds) for receipt `created` timestamps.
pub const MAX_CLOCK_SKEW_SECONDS: u64 = 300;

/// Explicit lifecycle stages of [`ReceiptMachine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptStage {
	/// Verification has not started.
	Initial,
	/// `Signature-Input` and `Signature` headers parsed and window checked.
	HeadersParsed,
	/// RFC 9530 `Content-Digest` matches exact response body bytes.
	DigestVerified,
	/// RFC 9421 Ed25519 signature verified against a pinned trusted key.
	SignatureVerified,
	/// `X-Leptoskit-Request-Digest` matches the exact request method, target, body, and nonce.
	RequestBound,
	/// Terminal failure state.
	Failed,
}

/// One observable state transition inside [`ReceiptMachine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptTransition {
	/// Stage prior to the transition.
	pub from: ReceiptStage,
	/// Stage after the transition.
	pub to: ReceiptStage,
	/// Human-readable reason or outcome.
	pub detail: String,
}

/// Structured output emitted by [`ReceiptMachine::report`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptReport {
	/// Final stage reached by the machine.
	pub stage: ReceiptStage,
	/// Whether all verification stages succeeded (`stage == ReceiptStage::RequestBound`).
	pub verified: bool,
	/// Signer key identifier from `Signature-Input`, if parsed.
	pub key_id: Option<String>,
	/// Release identifier covered by the receipt, if parsed.
	pub release_id: Option<String>,
	/// Receipt creation timestamp (Unix seconds), if parsed.
	pub created: Option<u64>,
	/// Receipt expiry timestamp (Unix seconds), if parsed.
	pub expires: Option<u64>,
	/// Failure message if the machine entered [`ReceiptStage::Failed`].
	pub failure: Option<String>,
	/// Ordered transition audit log.
	pub transitions: Vec<ReceiptTransition>,
}

/// Inputs describing the HTTP request that produced a receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptRequestContext<'a> {
	/// Uppercase HTTP method (for example `"GET"` or `"POST"`).
	pub method: &'a str,
	/// Request path and optional query string (for example `"/api/items?page=1"`).
	pub target: &'a str,
	/// Exact request body bytes.
	pub body: &'a [u8],
	/// Optional client nonce sent in `X-Leptoskit-Nonce`.
	pub nonce: Option<&'a str>,
}

/// HTTP response headers and status needed to verify a signed receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptHeaders<'a> {
	/// HTTP numeric status code (for example `200`).
	pub status: u16,
	/// Value of `Content-Digest`.
	pub content_digest: &'a str,
	/// Value of `X-Leptoskit-Release`.
	pub release_id: &'a str,
	/// Value of `X-Leptoskit-Request-Digest`.
	pub request_digest: &'a str,
	/// Value of `Signature-Input`.
	pub signature_input: &'a str,
	/// Value of `Signature`.
	pub signature: &'a str,
}

/// Signed receipt header values produced by [`sign_http_receipt`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedReceiptHeaders {
	/// Value for `Content-Digest`.
	pub content_digest: String,
	/// Value for `X-Leptoskit-Release`.
	pub release_id: String,
	/// Value for `X-Leptoskit-Request-Digest`.
	pub request_digest: String,
	/// Value for `Signature-Input`.
	pub signature_input: String,
	/// Value for `Signature`.
	pub signature: String,
}

/// Errors produced when signing or verifying an HTTP receipt.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReceiptError {
	/// Required input field contains forbidden control characters or quotes.
	#[error("invalid receipt field `{field}`: {reason}")]
	InvalidField {
		/// Field name.
		field: &'static str,
		/// Validation failure description.
		reason: String,
	},
	/// Header failed RFC 9421 / RFC 9530 syntax validation.
	#[error("malformed receipt header `{header}`: {reason}")]
	MalformedHeader {
		/// Header name.
		header: &'static str,
		/// Parse error reason.
		reason: String,
	},
	/// Receipt timestamp window is invalid, expired, or too far in the future.
	#[error("receipt timestamp invalid: {0}")]
	InvalidWindow(String),
	/// Response body SHA-256 did not match `Content-Digest`.
	#[error("response body does not match Content-Digest")]
	ContentDigestMismatch,
	/// Signer key ID is not in the caller's pinned key set.
	#[error("receipt keyid `{0}` is not in the pinned trusted key set")]
	UntrustedKey(String),
	/// Ed25519 signature verification failed.
	#[error("receipt Ed25519 signature verification failed")]
	InvalidSignature,
	/// `X-Leptoskit-Request-Digest` did not match the caller's request context.
	#[error("receipt request digest does not match request method, target, body, and nonce")]
	RequestBindingMismatch,
	/// Caller invoked a state transition out of order or after failure.
	#[error("invalid receipt state transition from {from:?}: {reason}")]
	InvalidTransition {
		/// Current stage.
		from: ReceiptStage,
		/// Why the transition was rejected.
		reason: String,
	},
}

const SIGNATURE_LABEL_PREFIX: &str = "lk1=";
const SIGNATURE_HEADER_PREFIX: &str = "lk1=:";
const CONTENT_DIGEST_PREFIX: &str = "sha-256=:";

/// Computes the RFC 9530 `Content-Digest` header value using SHA-256.
#[must_use]
pub fn content_digest_sha256(body: &[u8]) -> String {
	let digest = Sha256::digest(body);
	let mut out = String::with_capacity(CONTENT_DIGEST_PREFIX.len() + 44 + 1);
	out.push_str(CONTENT_DIGEST_PREFIX);
	STANDARD.encode_string(digest, &mut out);
	out.push(':');
	out
}

/// Verifies an RFC 9530 `Content-Digest` header against `body`.
///
/// # Errors
///
/// Returns [`ReceiptError::MalformedHeader`] if `header_value` is not a valid
/// `sha-256=:<base64>:` member or [`ReceiptError::ContentDigestMismatch`] when
/// the bytes do not match.
pub fn verify_content_digest(header_value: &str, body: &[u8]) -> Result<(), ReceiptError> {
	let trimmed = header_value.trim();
	let encoded = trimmed
		.strip_prefix(CONTENT_DIGEST_PREFIX)
		.and_then(|rest| rest.strip_suffix(':'))
		.ok_or_else(|| ReceiptError::MalformedHeader {
			header: HEADER_CONTENT_DIGEST,
			reason: "expected `sha-256=:<base64>:`".to_owned(),
		})?;
	let mut decoded = [0u8; 48];
	let decoded_len = STANDARD
		.decode_slice(encoded, &mut decoded)
		.map_err(|err| ReceiptError::MalformedHeader {
			header: HEADER_CONTENT_DIGEST,
			reason: format!("invalid base64 digest: {err}"),
		})?;

	if decoded_len != 32 {
		return Err(ReceiptError::MalformedHeader {
			header: HEADER_CONTENT_DIGEST,
			reason: format!("expected 32-byte SHA-256 digest, got {decoded_len}"),
		});
	}

	let actual = Sha256::digest(body);

	if constant_time_eq(&decoded[..32], actual.as_slice()) {
		Ok(())
	} else {
		Err(ReceiptError::ContentDigestMismatch)
	}
}

/// Computes the deterministic lowercase hex SHA-256 binding a response to its
/// originating HTTP request method, target, body, and optional client nonce.
#[must_use]
pub fn request_binding_digest(context: &ReceiptRequestContext<'_>) -> String {
	hex::encode(request_binding_digest_bytes(context))
}

fn request_binding_digest_bytes(context: &ReceiptRequestContext<'_>) -> [u8; 32] {
	let mut body_hex = [0u8; 64];
	let _ = hex::encode_to_slice(Sha256::digest(context.body), &mut body_hex);

	let mut hasher = Sha256::new();
	hasher.update(b"leptoskit-request-binding-v1\n");

	if context.method.bytes().any(|b| b.is_ascii_lowercase()) {
		if context.method.len() <= 32 {
			let mut upper_buf = [0u8; 32];

			for (dst, src) in upper_buf.iter_mut().zip(context.method.bytes()) {
				*dst = src.to_ascii_uppercase();
			}

			hasher.update(&upper_buf[..context.method.len()]);
		} else {
			let upper = context.method.to_ascii_uppercase();
			hasher.update(upper.as_bytes());
		}
	} else {
		hasher.update(context.method.as_bytes());
	}

	hasher.update(b"\n");
	hasher.update(context.target.as_bytes());
	hasher.update(b"\n");
	hasher.update(context.nonce.unwrap_or("").as_bytes());
	hasher.update(b"\n");
	hasher.update(body_hex);
	hasher.finalize().into()
}

/// Parameters for signing an HTTP response via [`sign_http_receipt`].
#[derive(Debug, Clone)]
pub struct ReceiptSignInput<'a> {
	/// Identifier of the signing key (typically lowercase hex of the Ed25519 verifying key).
	pub key_id: &'a str,
	/// Release identifier attested by the responder.
	pub release_id: &'a str,
	/// Request context bound into `X-Leptoskit-Request-Digest`.
	pub request: ReceiptRequestContext<'a>,
	/// Numeric HTTP response status code.
	pub status: u16,
	/// Exact HTTP response body bytes covered by `Content-Digest`.
	pub response_body: &'a [u8],
	/// Unix timestamp (seconds) when the receipt is issued.
	pub created: u64,
	/// Unix timestamp (seconds) when the receipt expires.
	pub expires: u64,
}

/// Signs an HTTP response into RFC 9530 + RFC 9421 receipt headers.
///
/// # Errors
///
/// Returns [`ReceiptError::InvalidField`] when `key_id` or `release_id` is empty
/// or contains disallowed characters, or [`ReceiptError::InvalidWindow`] when
/// `expires <= created`.
pub fn sign_http_receipt(
	signing_key: &SigningKey,
	input: &ReceiptSignInput<'_>,
) -> Result<SignedReceiptHeaders, ReceiptError> {
	validate_header_token("key_id", input.key_id)?;
	validate_header_token("release_id", input.release_id)?;

	if input.expires <= input.created {
		return Err(ReceiptError::InvalidWindow(format!(
			"expires ({}) must be greater than created ({})",
			input.expires, input.created
		)));
	}

	let content_digest = content_digest_sha256(input.response_body);
	let request_digest = request_binding_digest(&input.request);
	let signature_input = format_signature_input(input.created, input.expires, input.key_id);
	let sig_params = &signature_input[SIGNATURE_LABEL_PREFIX.len()..];
	let sig = with_signature_base(
		input.status,
		&content_digest,
		input.release_id,
		&request_digest,
		sig_params,
		|base| signing_key.sign(base),
	);

	let mut signature = String::with_capacity(SIGNATURE_HEADER_PREFIX.len() + 88 + 1);
	signature.push_str(SIGNATURE_HEADER_PREFIX);
	STANDARD.encode_string(sig.to_bytes(), &mut signature);
	signature.push(':');

	Ok(SignedReceiptHeaders {
		content_digest,
		release_id: input.release_id.to_owned(),
		request_digest,
		signature_input,
		signature,
	})
}

#[derive(Debug, Clone)]
struct ParsedReceipt {
	key_id: String,
	release_id: String,
	content_digest: String,
	request_digest: String,
	status: u16,
	created: u64,
	expires: u64,
	sig_params: String,
	signature: Signature,
}

/// Explicit fail-closed state machine verifying an RFC 9421 / RFC 9530 HTTP
/// response receipt.
#[derive(Debug, Clone)]
pub struct ReceiptMachine {
	stage: ReceiptStage,
	parsed: Option<ParsedReceipt>,
	failure: Option<String>,
	transitions: Vec<ReceiptTransition>,
}

impl Default for ReceiptMachine {
	fn default() -> Self {
		Self::new()
	}
}

impl ReceiptMachine {
	/// Starts a fresh receipt verification session at [`ReceiptStage::Initial`].
	#[must_use]
	pub const fn new() -> Self {
		Self {
			stage: ReceiptStage::Initial,
			parsed: None,
			failure: None,
			transitions: Vec::new(),
		}
	}

	/// Current explicit stage.
	#[must_use]
	pub const fn stage(&self) -> ReceiptStage {
		self.stage
	}

	/// Returns `true` only once every step including request binding succeeded.
	#[must_use]
	pub const fn is_verified(&self) -> bool {
		matches!(self.stage, ReceiptStage::RequestBound)
	}

	/// Step 1: Parses `Signature-Input` and `Signature` headers and checks the
	/// validity window against `now_unix`.
	///
	/// # Errors
	///
	/// Transitions to [`ReceiptStage::Failed`] and returns the underlying
	/// [`ReceiptError`] if headers are malformed, missing required covered
	/// components, or outside the validity window.
	pub fn parse_headers(
		&mut self,
		headers: &ReceiptHeaders<'_>,
		now_unix: u64,
	) -> Result<(), ReceiptError> {
		self.require_stage(ReceiptStage::Initial, "parse_headers")?;

		let parsed = match parse_receipt_headers(headers, now_unix) {
			Ok(parsed) => parsed,
			Err(err) => return Err(self.fail(err)),
		};

		let detail = format!(
			"parsed label `{SIGNATURE_LABEL}` keyid `{}` valid {}..={}",
			parsed.key_id, parsed.created, parsed.expires
		);
		self.parsed = Some(parsed);
		self.advance(ReceiptStage::HeadersParsed, detail);
		Ok(())
	}

	/// Step 2: Verifies RFC 9530 `Content-Digest` against `response_body`.
	///
	/// # Errors
	///
	/// Transitions to [`ReceiptStage::Failed`] on mismatch or wrong stage.
	pub fn verify_body_digest(&mut self, response_body: &[u8]) -> Result<(), ReceiptError> {
		self.require_stage(ReceiptStage::HeadersParsed, "verify_body_digest")?;
		let digest = self
			.parsed
			.as_ref()
			.map(|p| p.content_digest.as_str())
			.unwrap_or_default();

		if let Err(err) = verify_content_digest(digest, response_body) {
			return Err(self.fail(err));
		}

		self.advance(
			ReceiptStage::DigestVerified,
			format!(
				"verified SHA-256 Content-Digest over {} bytes",
				response_body.len()
			),
		);
		Ok(())
	}

	/// Step 3: Verifies the RFC 9421 Ed25519 signature against `trusted_keys`
	/// (a slice of `(key_id, VerifyingKey)` pairs pinned out-of-band).
	///
	/// # Errors
	///
	/// Transitions to [`ReceiptStage::Failed`] if `keyid` is not pinned or the
	/// cryptographic signature is invalid.
	pub fn verify_signature(
		&mut self,
		trusted_keys: &[(String, VerifyingKey)],
	) -> Result<(), ReceiptError> {
		self.require_stage(ReceiptStage::DigestVerified, "verify_signature")?;
		let Some(parsed) = self.parsed.as_ref() else {
			return Err(self.fail(ReceiptError::InvalidTransition {
				from: self.stage,
				reason: "missing parsed headers".to_owned(),
			}));
		};
		let Some((_, verifying_key)) = trusted_keys.iter().find(|(id, _)| id == &parsed.key_id)
		else {
			return Err(self.fail(ReceiptError::UntrustedKey(parsed.key_id.clone())));
		};

		let verified = with_signature_base(
			parsed.status,
			&parsed.content_digest,
			&parsed.release_id,
			&parsed.request_digest,
			&parsed.sig_params,
			|base| verifying_key.verify_strict(base, &parsed.signature).is_ok(),
		);

		if !verified {
			return Err(self.fail(ReceiptError::InvalidSignature));
		}

		self.advance(
			ReceiptStage::SignatureVerified,
			format!(
				"verified Ed25519 receipt signature for keyid `{}`",
				parsed.key_id
			),
		);
		Ok(())
	}

	/// Step 4: Verifies `X-Leptoskit-Request-Digest` matches the exact HTTP
	/// request context (method, target, body, and optional nonce).
	///
	/// # Errors
	///
	/// Transitions to [`ReceiptStage::Failed`] if the request binding digest
	/// does not match.
	pub fn verify_request_binding(
		&mut self,
		request: &ReceiptRequestContext<'_>,
	) -> Result<(), ReceiptError> {
		self.require_stage(ReceiptStage::SignatureVerified, "verify_request_binding")?;
		let mut expected_hex = [0u8; 64];
		let _ = hex::encode_to_slice(request_binding_digest_bytes(request), &mut expected_hex);
		let actual = self
			.parsed
			.as_ref()
			.map(|p| p.request_digest.as_str())
			.unwrap_or_default();

		if !constant_time_eq(&expected_hex, actual.as_bytes()) {
			return Err(self.fail(ReceiptError::RequestBindingMismatch));
		}

		self.advance(
			ReceiptStage::RequestBound,
			format!("bound receipt to {} {}", request.method, request.target),
		);
		Ok(())
	}

	/// Runs all four verification stages in strict order and returns the
	/// complete [`ReceiptReport`].
	#[must_use]
	pub fn verify_all(
		headers: &ReceiptHeaders<'_>,
		response_body: &[u8],
		request: &ReceiptRequestContext<'_>,
		trusted_keys: &[(String, VerifyingKey)],
		now_unix: u64,
	) -> ReceiptReport {
		let mut machine = Self {
			stage: ReceiptStage::Initial,
			parsed: None,
			failure: None,
			transitions: Vec::with_capacity(4),
		};

		if machine.parse_headers(headers, now_unix).is_ok()
			&& machine.verify_body_digest(response_body).is_ok()
			&& machine.verify_signature(trusted_keys).is_ok()
		{
			let _ = machine.verify_request_binding(request);
		}

		machine.into_report()
	}

	/// Produces a serializable snapshot of the verification state and audit log.
	#[must_use]
	pub fn report(&self) -> ReceiptReport {
		ReceiptReport {
			stage: self.stage,
			verified: self.is_verified(),
			key_id: self.parsed.as_ref().map(|p| p.key_id.clone()),
			release_id: self.parsed.as_ref().map(|p| p.release_id.clone()),
			created: self.parsed.as_ref().map(|p| p.created),
			expires: self.parsed.as_ref().map(|p| p.expires),
			failure: self.failure.clone(),
			transitions: self.transitions.clone(),
		}
	}

	/// Consumes this verification machine and moves its audit log into a
	/// [`ReceiptReport`] without cloning strings or transitions.
	#[must_use]
	pub fn into_report(self) -> ReceiptReport {
		let verified = self.is_verified();

		let (key_id, release_id, created, expires) = match self.parsed {
			Some(parsed) => (
				Some(parsed.key_id),
				Some(parsed.release_id),
				Some(parsed.created),
				Some(parsed.expires),
			),
			None => (None, None, None, None),
		};

		ReceiptReport {
			stage: self.stage,
			verified,
			key_id,
			release_id,
			created,
			expires,
			failure: self.failure,
			transitions: self.transitions,
		}
	}

	fn require_stage(&mut self, expected: ReceiptStage, action: &str) -> Result<(), ReceiptError> {
		if self.stage == expected {
			return Ok(());
		}

		let err = ReceiptError::InvalidTransition {
			from: self.stage,
			reason: format!("{action} requires stage {expected:?}"),
		};

		if self.stage != ReceiptStage::Failed {
			return Err(self.fail(err));
		}

		Err(err)
	}

	fn advance(&mut self, to: ReceiptStage, detail: String) {
		let from = self.stage;
		self.stage = to;
		self.transitions
			.push(ReceiptTransition { from, to, detail });
	}

	fn fail(&mut self, error: ReceiptError) -> ReceiptError {
		let from = self.stage;
		self.stage = ReceiptStage::Failed;
		self.failure = Some(error.to_string());
		self.transitions.push(ReceiptTransition {
			from,
			to: ReceiptStage::Failed,
			detail: error.to_string(),
		});
		error
	}
}

fn validate_header_token(field: &'static str, value: &str) -> Result<(), ReceiptError> {
	if value.is_empty() {
		return Err(ReceiptError::InvalidField {
			field,
			reason: "must not be empty".to_owned(),
		});
	}

	let valid = value
		.bytes()
		.all(|byte| byte.is_ascii_graphic() && byte != b'"' && byte != b'\\' && byte != b';');

	if !valid {
		return Err(ReceiptError::InvalidField {
			field,
			reason: "must contain only visible ASCII without quotes, backslashes, or semicolons"
				.to_owned(),
		});
	}

	Ok(())
}

fn push_u64_decimal(out: &mut String, value: u64) {
	let mut digits = [0u8; 20];
	let slice = format_u64_bytes(&mut digits, value);
	// SAFETY: `format_u64_bytes` writes only ASCII digits `'0'..='9'`.
	let text = std::str::from_utf8(slice).unwrap_or("0");
	out.push_str(text);
}

fn format_u64_bytes(buf: &mut [u8; 20], mut value: u64) -> &[u8] {
	let mut pos = buf.len();

	loop {
		pos -= 1;
		buf[pos] = b'0' + (value % 10) as u8;
		value /= 10;

		if value == 0 {
			break;
		}
	}

	&buf[pos..]
}

fn format_signature_input(created: u64, expires: u64, key_id: &str) -> String {
	let mut out = String::with_capacity(
		SIGNATURE_LABEL_PREFIX.len()
			+ COVERED_COMPONENTS.len()
			+ key_id.len()
			+ SIGNATURE_TAG.len()
			+ 64,
	);
	out.push_str(SIGNATURE_LABEL_PREFIX);
	out.push_str(COVERED_COMPONENTS);
	out.push_str(";created=");
	push_u64_decimal(&mut out, created);
	out.push_str(";expires=");
	push_u64_decimal(&mut out, expires);
	out.push_str(";keyid=\"");

	out.push_str(key_id);
	out.push_str("\";alg=\"ed25519\";tag=\"");
	out.push_str(SIGNATURE_TAG);
	out.push('"');
	out
}

const STACK_SIG_BASE_BYTES: usize = 512;

fn with_signature_base<R>(
	status: u16,
	content_digest: &str,
	release_id: &str,
	request_digest: &str,
	sig_params: &str,
	f: impl FnOnce(&[u8]) -> R,
) -> R {
	let mut status_digits = [0u8; 20];
	let status_bytes = format_u64_bytes(&mut status_digits, u64::from(status));
	let parts: [&[u8]; 10] = [
		b"\"@status\": ",
		status_bytes,
		b"\n\"content-digest\": ",
		content_digest.as_bytes(),
		b"\n\"x-leptoskit-release\": ",
		release_id.as_bytes(),
		b"\n\"x-leptoskit-request-digest\": ",
		request_digest.as_bytes(),
		b"\n\"@signature-params\": ",
		sig_params.as_bytes(),
	];
	let total_len: usize = parts.iter().map(|part| part.len()).sum();

	if total_len <= STACK_SIG_BASE_BYTES {
		let mut stack = [0u8; STACK_SIG_BASE_BYTES];
		let mut offset = 0usize;

		for part in parts {
			stack[offset..offset + part.len()].copy_from_slice(part);
			offset += part.len();
		}

		return f(&stack[..total_len]);
	}

	let mut heap = Vec::with_capacity(total_len);

	for part in parts {
		heap.extend_from_slice(part);
	}

	f(&heap)
}

fn parse_receipt_headers(
	headers: &ReceiptHeaders<'_>,
	now_unix: u64,
) -> Result<ParsedReceipt, ReceiptError> {
	validate_header_token("release_id", headers.release_id)?;
	validate_header_token("request_digest", headers.request_digest)?;

	let sig_params = headers
		.signature_input
		.trim()
		.strip_prefix(SIGNATURE_LABEL_PREFIX)
		.ok_or_else(|| ReceiptError::MalformedHeader {
			header: HEADER_SIGNATURE_INPUT,
			reason: format!("expected `{SIGNATURE_LABEL}=...`"),
		})?;
	let rest = sig_params.strip_prefix(COVERED_COMPONENTS).ok_or_else(|| {
		ReceiptError::MalformedHeader {
			header: HEADER_SIGNATURE_INPUT,
			reason: format!("covered components must equal {COVERED_COMPONENTS}"),
		}
	})?;

	let (created, expires, key_id) = parse_signature_params(rest)?;
	validate_time_window(created, expires, now_unix)?;
	let signature = parse_signature_header(headers.signature)?;

	Ok(ParsedReceipt {
		key_id,
		release_id: headers.release_id.trim().to_owned(),
		content_digest: headers.content_digest.trim().to_owned(),
		request_digest: headers.request_digest.trim().to_owned(),
		status: headers.status,
		created,
		expires,
		sig_params: sig_params.to_owned(),
		signature,
	})
}

fn parse_signature_params(rest: &str) -> Result<(u64, u64, String), ReceiptError> {
	let mut created = None;
	let mut expires = None;
	let mut key_id = None;
	let mut alg = None;
	let mut tag = None;

	for part in rest.split(';').skip(1) {
		let Some((name, value)) = part.split_once('=') else {
			return Err(ReceiptError::MalformedHeader {
				header: HEADER_SIGNATURE_INPUT,
				reason: format!("expected `key=value` parameter, found `{part}`"),
			});
		};

		match name {
			"created" => created = Some(parse_u64_param("created", value)?),
			"expires" => expires = Some(parse_u64_param("expires", value)?),
			"keyid" => key_id = Some(parse_quoted_param("keyid", value)?),
			"alg" => alg = Some(parse_quoted_param("alg", value)?),
			"tag" => tag = Some(parse_quoted_param("tag", value)?),
			other => {
				return Err(ReceiptError::MalformedHeader {
					header: HEADER_SIGNATURE_INPUT,
					reason: format!("unknown signature parameter `{other}`"),
				});
			}
		}
	}

	if alg != Some("ed25519") {
		return Err(ReceiptError::MalformedHeader {
			header: HEADER_SIGNATURE_INPUT,
			reason: "alg must be `ed25519`".to_owned(),
		});
	}

	if tag != Some(SIGNATURE_TAG) {
		return Err(ReceiptError::MalformedHeader {
			header: HEADER_SIGNATURE_INPUT,
			reason: format!("tag must be `{SIGNATURE_TAG}`"),
		});
	}

	let created = created.ok_or_else(|| ReceiptError::MalformedHeader {
		header: HEADER_SIGNATURE_INPUT,
		reason: "missing `created` parameter".to_owned(),
	})?;
	let expires = expires.ok_or_else(|| ReceiptError::MalformedHeader {
		header: HEADER_SIGNATURE_INPUT,
		reason: "missing `expires` parameter".to_owned(),
	})?;
	let key_id = key_id.ok_or_else(|| ReceiptError::MalformedHeader {
		header: HEADER_SIGNATURE_INPUT,
		reason: "missing `keyid` parameter".to_owned(),
	})?;
	validate_header_token("key_id", key_id)?;

	Ok((created, expires, key_id.to_owned()))
}

fn parse_u64_param(name: &str, value: &str) -> Result<u64, ReceiptError> {
	value
		.parse::<u64>()
		.map_err(|_| ReceiptError::MalformedHeader {
			header: HEADER_SIGNATURE_INPUT,
			reason: format!("parameter `{name}` must be an unsigned integer"),
		})
}

fn parse_quoted_param<'a>(name: &str, value: &'a str) -> Result<&'a str, ReceiptError> {
	value
		.strip_prefix('"')
		.and_then(|rest| rest.strip_suffix('"'))
		.ok_or_else(|| ReceiptError::MalformedHeader {
			header: HEADER_SIGNATURE_INPUT,
			reason: format!("parameter `{name}` must be double-quoted"),
		})
}

fn validate_time_window(created: u64, expires: u64, now_unix: u64) -> Result<(), ReceiptError> {
	if expires <= created {
		return Err(ReceiptError::InvalidWindow(format!(
			"expires ({expires}) must be greater than created ({created})"
		)));
	}

	if created > now_unix.saturating_add(MAX_CLOCK_SKEW_SECONDS) {
		return Err(ReceiptError::InvalidWindow(format!(
			"created ({created}) is more than {MAX_CLOCK_SKEW_SECONDS}s in the future"
		)));
	}

	if now_unix >= expires {
		return Err(ReceiptError::InvalidWindow(format!(
			"receipt expired at {expires} (now={now_unix})"
		)));
	}

	Ok(())
}

fn parse_signature_header(header_value: &str) -> Result<Signature, ReceiptError> {
	let encoded = header_value
		.trim()
		.strip_prefix(SIGNATURE_HEADER_PREFIX)
		.and_then(|rest| rest.strip_suffix(':'))
		.ok_or_else(|| ReceiptError::MalformedHeader {
			header: HEADER_SIGNATURE,
			reason: format!("expected `{SIGNATURE_LABEL}=:<base64>:`"),
		})?;
	let mut decoded = [0u8; 96];
	let decoded_len = STANDARD
		.decode_slice(encoded, &mut decoded)
		.map_err(|err| ReceiptError::MalformedHeader {
			header: HEADER_SIGNATURE,
			reason: format!("invalid base64 signature: {err}"),
		})?;
	let bytes: [u8; 64] =
		decoded[..decoded_len]
			.try_into()
			.map_err(|_| ReceiptError::MalformedHeader {
				header: HEADER_SIGNATURE,
				reason: "signature must decode to 64 bytes".to_owned(),
			})?;
	Ok(Signature::from_bytes(&bytes))
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
	if left.len() != right.len() {
		return false;
	}

	let mut diff = 0u8;

	for (a, b) in left.iter().zip(right.iter()) {
		diff |= a ^ b;
	}

	diff == 0
}

#[cfg(test)]
mod tests {
	use super::*;

	fn sample_key(seed: u8) -> (String, SigningKey, VerifyingKey) {
		let signing = SigningKey::from_bytes(&[seed; 32]);
		let verifying = signing.verifying_key();
		let key_id = hex::encode(verifying.as_bytes());
		(key_id, signing, verifying)
	}

	fn sample_request<'a>() -> ReceiptRequestContext<'a> {
		ReceiptRequestContext {
			method: "POST",
			target: "/api/transfer?dry_run=true",
			body: br#"{"amount":42}"#,
			nonce: Some("nonce-abc-123"),
		}
	}

	fn headers_view(signed: &SignedReceiptHeaders, status: u16) -> ReceiptHeaders<'_> {
		ReceiptHeaders {
			status,
			content_digest: &signed.content_digest,
			release_id: &signed.release_id,
			request_digest: &signed.request_digest,
			signature_input: &signed.signature_input,
			signature: &signed.signature,
		}
	}

	fn sign_sample(
		signing: &SigningKey,
		key_id: &str,
		release_id: &str,
		body: &[u8],
	) -> SignedReceiptHeaders {
		sign_http_receipt(
			signing,
			&ReceiptSignInput {
				key_id,
				release_id,
				request: sample_request(),
				status: 200,
				response_body: body,
				created: 1000,
				expires: 1300,
			},
		)
		.expect("sign")
	}

	#[test]
	fn honest_receipt_walks_full_state_machine() {
		let (key_id, signing, verifying) = sample_key(7);
		let request = sample_request();
		let body = br#"{"ok":true}"#;
		let signed = sign_sample(&signing, &key_id, "rel-42", body);

		let report = ReceiptMachine::verify_all(
			&headers_view(&signed, 200),
			body,
			&request,
			&[(key_id.clone(), verifying)],
			1050,
		);
		assert!(report.verified);
		assert_eq!(report.stage, ReceiptStage::RequestBound);
		assert_eq!(report.release_id.as_deref(), Some("rel-42"));
		assert_eq!(report.transitions.len(), 4);
		assert_eq!(report.transitions[0].to, ReceiptStage::HeadersParsed);
		assert_eq!(report.transitions[1].to, ReceiptStage::DigestVerified);
		assert_eq!(report.transitions[2].to, ReceiptStage::SignatureVerified);

		assert_eq!(report.transitions[3].to, ReceiptStage::RequestBound);
	}

	#[test]
	fn tampered_body_fails_at_digest_stage() {
		let (key_id, signing, verifying) = sample_key(9);
		let request = sample_request();
		let signed = sign_sample(&signing, &key_id, "rel-1", b"original");

		let report = ReceiptMachine::verify_all(
			&headers_view(&signed, 200),
			b"tampered",
			&request,
			&[(key_id, verifying)],
			1050,
		);
		assert!(!report.verified);
		assert_eq!(report.stage, ReceiptStage::Failed);
		assert_eq!(report.transitions.len(), 2);
		assert_eq!(report.transitions[1].from, ReceiptStage::HeadersParsed);
	}

	#[test]
	fn swapped_status_or_release_fails_signature_verification() {
		let (key_id, signing, verifying) = sample_key(11);
		let request = sample_request();
		let body = b"ok";
		let signed = sign_sample(&signing, &key_id, "rel-1", body);

		let report = ReceiptMachine::verify_all(
			&headers_view(&signed, 500),
			body,
			&request,
			&[(key_id, verifying)],
			1050,
		);
		assert!(!report.verified);
		assert_eq!(report.stage, ReceiptStage::Failed);
		assert_eq!(
			report.transitions.last().unwrap().from,
			ReceiptStage::DigestVerified
		);
	}

	#[test]
	fn wrong_nonce_or_target_fails_request_binding() {
		let (key_id, signing, verifying) = sample_key(13);
		let body = b"ok";
		let signed = sign_sample(&signing, &key_id, "rel-1", body);

		let mut wrong_nonce = sample_request();
		wrong_nonce.nonce = Some("different-nonce");

		let report = ReceiptMachine::verify_all(
			&headers_view(&signed, 200),
			body,
			&wrong_nonce,
			&[(key_id, verifying)],
			1050,
		);
		assert!(!report.verified);
		assert_eq!(report.stage, ReceiptStage::Failed);
		assert_eq!(
			report.transitions.last().unwrap().from,
			ReceiptStage::SignatureVerified
		);
	}

	#[test]
	fn expired_and_untrusted_key_are_rejected() {
		let (key_id, signing, verifying) = sample_key(15);
		let (_, _, other_verifying) = sample_key(16);
		let request = sample_request();
		let body = b"ok";
		let signed = sign_sample(&signing, &key_id, "rel-1", body);

		let expired = ReceiptMachine::verify_all(
			&headers_view(&signed, 200),
			body,
			&request,
			&[(key_id.clone(), verifying)],
			1300,
		);
		assert!(!expired.verified);
		assert_eq!(expired.transitions[0].from, ReceiptStage::Initial);

		let untrusted = ReceiptMachine::verify_all(
			&headers_view(&signed, 200),
			body,
			&request,
			&[("other".to_owned(), other_verifying)],
			1050,
		);
		assert!(!untrusted.verified);
		assert!(
			untrusted
				.failure
				.as_deref()
				.unwrap()
				.contains("not in the pinned")
		);
	}

	#[test]
	fn out_of_order_transition_fails_closed_and_stays_failed() {
		let mut machine = ReceiptMachine::new();
		let err = machine.verify_body_digest(b"hello").unwrap_err();
		assert!(matches!(err, ReceiptError::InvalidTransition { .. }));
		assert_eq!(machine.stage(), ReceiptStage::Failed);

		// Subsequent calls stay failed and never recover.
		let err2 = machine
			.verify_request_binding(&sample_request())
			.unwrap_err();
		assert!(matches!(err2, ReceiptError::InvalidTransition { .. }));
		assert_eq!(machine.stage(), ReceiptStage::Failed);
	}
}
