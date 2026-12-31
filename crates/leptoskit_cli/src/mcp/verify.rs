//! MCP tools for full-stack release verification, source safety auditing, and
//! RFC 9421 / RFC 9530 HTTP receipt validation.
//!
//! Enables coding and security agents connected to `lk mcp serve` / `lk mcp http`
//! to verify live deployments, validate signed DSSE deployment policies, audit
//! local repositories for tracking contradictions or obfuscation, and check
//! signed HTTP response receipts without shell scraping.

use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use leptoskit_codepush::ed25519_dalek::VerifyingKey;
use leptoskit_codepush::verify::ReceiptHeaders;
use leptoskit_codepush::verify::ReceiptMachine;
use leptoskit_codepush::verify::ReceiptRequestContext;
use leptoskit_codepush::verify::VerificationEvent;
use leptoskit_codepush::verify::VerificationMachine;
use serde_json::Value;
use serde_json::json;

use crate::verify::deployment;
use crate::verify::live::LiveArgs;
use crate::verify::live::verify_live;
use crate::verify::score::ScoreArgs;
use crate::verify::score::compute_project_trust_score;

/// Tool names routed to this module by the MCP dispatcher.
pub(super) const NAMES: &[&str] = &[
	"verify_live_site",
	"verify_deployment_policy",
	"audit_project_safety",
	"verify_receipt",
	"verify_trust_score",
];

/// Tool schemas advertised in `tools/list`.
pub(super) fn tools() -> Vec<Value> {
	vec![
		verify_live_site_schema(),
		verify_deployment_policy_schema(),
		audit_project_safety_schema(),
		verify_receipt_schema(),
		verify_trust_score_schema(),
	]
}

/// Dispatches one verification MCP tool call.
pub(super) fn call(name: &str, arguments: &Value) -> Value {
	match name {
		"verify_live_site" => call_verify_live_site(arguments),
		"verify_deployment_policy" => call_verify_deployment_policy(arguments),
		"audit_project_safety" => call_audit_project_safety(arguments),
		"verify_receipt" => call_verify_receipt(arguments),
		"verify_trust_score" => call_verify_trust_score(arguments),
		other => super::failure(&format!("unknown verification tool `{other}`")),
	}
}

fn verify_live_site_schema() -> Value {
	json!({
		"name": "verify_live_site",
		"description": "Verifies a live web origin end-to-end against pinned Ed25519 deployment keys: \
			signed DSSE policy, optional transparency Merkle proofs, live byte-for-byte SHA-256 and \
			SRI verification of every served frontend asset, HTML CSP/SRI posture, declared privacy \
			capabilities, and optional RFC 9421 / RFC 9530 signed HTTP response receipt.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"origin": { "type": "string", "description": "Origin URL such as https://example.com" },
				"keys": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Pinned Ed25519 public keys in lowercase hex. Omit to read [verify].deployment_keys from leptoskit.toml."
				},
				"repository": { "type": "string", "description": "Expected https://github.com/<owner>/<repo>" },
				"policy_origin": { "type": "string", "description": "Expected https:// policy origin when probing a local mirror with allow_http=true" },
				"transparency_key": { "type": "string", "description": "Pinned Ed25519 transparency log public key in hex" },
				"receipt_path": { "type": "string", "description": "Optional API path (e.g. /api/health) to probe with a fresh nonce and verify its signed receipt" },
				"allow_http": { "type": "boolean", "description": "Permit plain http:// for local loopback testing" }
			},
			"required": ["origin"],
			"additionalProperties": false
		}
	})
}

fn verify_deployment_policy_schema() -> Value {
	json!({
		"name": "verify_deployment_policy",
		"description": "Authenticates a signed DSSE deployment policy JSON file against pinned \
			Ed25519 public keys, expected origin, and optional repository, returning the explicit \
			VerificationMachine report.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"policy_path": { "type": "string", "description": "Path to the signed deployment.json DSSE envelope" },
				"origin": { "type": "string", "description": "Expected canonical https:// origin" },
				"keys": {
					"type": "array",
					"items": { "type": "string" },
					"description": "One or more pinned Ed25519 public keys in lowercase hex"
				},
				"repository": { "type": "string", "description": "Optional expected canonical GitHub repository URL" }
			},
			"required": ["policy_path", "origin", "keys"],
			"additionalProperties": false
		}
	})
}

fn audit_project_safety_schema() -> Value {
	json!({
		"name": "audit_project_safety",
		"description": "Audits a local LeptosKit/Rust repository for capability contradictions \
			(such as analytics crates contradicting tracking=\"none\"), anti-obfuscation violations \
			(eval, inline_js, unpinned external scripts, response cloaking, raw secret env reads, \
			opaque build.rs scripts), and unsafe usage.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"path": { "type": "string", "description": "Project root path to audit (defaults to current working directory)" }
			},
			"additionalProperties": false
		}
	})
}

fn verify_receipt_schema() -> Value {
	json!({
		"name": "verify_receipt",
		"description": "Verifies an RFC 9530 Content-Digest + RFC 9421 Ed25519 signed HTTP response \
			receipt through the fail-closed ReceiptMachine state machine against pinned public keys.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"status": { "type": "integer", "minimum": 100, "maximum": 599 },
				"content_digest": { "type": "string" },
				"release_id": { "type": "string" },
				"request_digest": { "type": "string" },
				"signature_input": { "type": "string" },
				"signature": { "type": "string" },
				"response_body": { "type": "string", "description": "Exact UTF-8 response body text" },
				"method": { "type": "string", "description": "HTTP method such as GET or POST" },
				"target": { "type": "string", "description": "Request path and optional query string" },
				"request_body": { "type": "string", "description": "Exact UTF-8 request body text (default empty)" },
				"nonce": { "type": "string", "description": "Optional client X-Leptoskit-Nonce value" },
				"keys": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Pinned Ed25519 public keys in lowercase hex"
				}
			},
			"required": [
				"status",
				"content_digest",
				"release_id",
				"request_digest",
				"signature_input",
				"signature",
				"response_body",
				"method",
				"target",
				"keys"
			],
			"additionalProperties": false
		}
	})
}

fn verify_trust_score_schema() -> Value {
	json!({
		"name": "verify_trust_score",
		"description": "Computes a deterministic 0-100 Trust Score across four pillars \
			(Codebase Auditability, Verifiable Routes & Hardening, Reproducible Supply Chain & \
			Transparency, Deployment & Runtime Attestation) with anti-gaming penalties, remote \
			trust-score.json inflation detection, and prioritized upgrade recommendations.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"path": { "type": "string", "description": "Project root path to score (defaults to current working directory)" },
				"origin": { "type": "string", "description": "Optional live origin URL (e.g. https://example.com) to probe and verify live" },
				"keys": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Pinned Ed25519 deployment public keys in lowercase hex. Omit to read [verify].deployment_keys from leptoskit.toml."
				},
				"repository": { "type": "string", "description": "Expected canonical https://github.com/<owner>/<repo>" },
				"policy_origin": { "type": "string", "description": "Expected https:// policy origin when probing a local mirror with allow_http=true" },
				"transparency_key": { "type": "string", "description": "Pinned Ed25519 transparency log public key in hex" },
				"receipt_path": { "type": "string", "description": "Optional API path (e.g. /api/health) to probe for a nonce-bound signed receipt" },
				"cloud_witness_key": { "type": "string", "description": "Pinned Ed25519 LeptosKit Cloud witness key in hex for /.well-known/leptoskit/cloud-attestation.json" },
				"allow_http": { "type": "boolean", "description": "Permit plain http:// for local loopback testing" }
			},
			"additionalProperties": false
		}
	})
}

fn call_verify_live_site(arguments: &Value) -> Value {
	let Some(origin) = arguments.get("origin").and_then(Value::as_str) else {
		return super::failure("missing required string field `origin`");
	};
	let args = LiveArgs {
		origin: origin.to_owned(),
		keys: string_array(arguments, "keys"),
		repository: opt_string(arguments, "repository"),
		policy_origin: opt_string(arguments, "policy_origin"),
		transparency_key: opt_string(arguments, "transparency_key"),
		receipt_path: opt_string(arguments, "receipt_path"),
		receipt_keys: Vec::new(),
		state: None,
		allow_http: arguments
			.get("allow_http")
			.and_then(Value::as_bool)
			.unwrap_or(false),
		json: true,
	};

	match verify_live(&args, unix_now()) {
		Ok(report) => json_text_result(&report),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_verify_deployment_policy(arguments: &Value) -> Value {
	let Some(policy_path) = arguments.get("policy_path").and_then(Value::as_str) else {
		return super::failure("missing required string field `policy_path`");
	};
	let Some(origin_raw) = arguments.get("origin").and_then(Value::as_str) else {
		return super::failure("missing required string field `origin`");
	};
	let key_hexes = string_array(arguments, "keys");

	if key_hexes.is_empty() {
		return super::failure("`keys` must contain at least one pinned Ed25519 public key in hex");
	}

	let origin = match deployment::origin(origin_raw) {
		Ok(origin) => origin,
		Err(err) => return super::failure(&err.to_string()),
	};

	let keys = match parse_keys(&key_hexes) {
		Ok(keys) => keys,
		Err(err) => return super::failure(&err),
	};

	let bytes = match std::fs::read(Path::new(policy_path)) {
		Ok(bytes) => bytes,
		Err(err) => return super::failure(&format!("could not read `{policy_path}`: {err}")),
	};

	let now = unix_now();
	let verified = match deployment::verify(
		&bytes,
		&keys,
		&origin,
		opt_string(arguments, "repository").as_deref(),
		now,
	) {
		Ok(verified) => verified,

		Err(err) => return super::failure(&err.to_string()),
	};

	let commit = verified
		.policy
		.releases
		.first()
		.map(|r| r.commit.clone())
		.unwrap_or_default();
	let mut machine = VerificationMachine::new();
	let _ = machine.apply(
		VerificationEvent::VerifyPolicy {
			origin,
			repository: verified.policy.repository,
			deployment: verified.policy.deployment,
			sequence: verified.policy.sequence,
			policy_sha256: verified.sha256,
			signer_keyid: verified.keyid,
			commit,
		},
		now,
	);
	json_text_result(&machine.report())
}

fn call_audit_project_safety(arguments: &Value) -> Value {
	let path = opt_string(arguments, "path").map_or_else(
		|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
		PathBuf::from,
	);

	match leptoskit_lint::audit_project(&path) {
		Ok(report) => json_text_result(&report),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_verify_receipt(arguments: &Value) -> Value {
	let Some(status) = arguments
		.get("status")
		.and_then(Value::as_u64)
		.and_then(|v| u16::try_from(v).ok())
	else {
		return super::failure("missing or invalid integer field `status`");
	};

	let required = |key: &str| {
		arguments
			.get(key)
			.and_then(Value::as_str)
			.ok_or_else(|| format!("missing required string field `{key}`"))
	};

	let (
		content_digest,
		release_id,
		request_digest,
		signature_input,
		signature,
		body,
		method,
		target,
	) = match (
		required("content_digest"),
		required("release_id"),
		required("request_digest"),
		required("signature_input"),
		required("signature"),
		required("response_body"),
		required("method"),
		required("target"),
	) {
		(Ok(cd), Ok(rel), Ok(rd), Ok(si), Ok(sig), Ok(body), Ok(method), Ok(target)) => {
			(cd, rel, rd, si, sig, body, method, target)
		}
		(Err(e), ..)
		| (_, Err(e), ..)
		| (_, _, Err(e), ..)
		| (_, _, _, Err(e), ..)
		| (_, _, _, _, Err(e), ..)
		| (_, _, _, _, _, Err(e), ..)
		| (_, _, _, _, _, _, Err(e), ..)
		| (_, _, _, _, _, _, _, Err(e)) => return super::failure(&e),
	};

	let key_hexes = string_array(arguments, "keys");

	let trusted: Vec<(String, VerifyingKey)> = match parse_keys(&key_hexes) {
		Ok(keys) => keys
			.into_iter()
			.map(|k| (hex::encode(k.as_bytes()), k))
			.collect(),
		Err(err) => return super::failure(&err),
	};

	let req_body = arguments
		.get("request_body")
		.and_then(Value::as_str)
		.unwrap_or("");
	let nonce = arguments.get("nonce").and_then(Value::as_str);

	let headers = ReceiptHeaders {
		status,
		content_digest,
		release_id,
		request_digest,
		signature_input,
		signature,
	};
	let req_ctx = ReceiptRequestContext {
		method,
		target,
		body: req_body.as_bytes(),
		nonce,
	};
	let report =
		ReceiptMachine::verify_all(&headers, body.as_bytes(), &req_ctx, &trusted, unix_now());
	json_text_result(&report)
}

fn call_verify_trust_score(arguments: &Value) -> Value {
	let path = opt_string(arguments, "path").map_or_else(
		|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
		PathBuf::from,
	);
	let args = ScoreArgs {
		path,
		origin: opt_string(arguments, "origin"),
		keys: string_array(arguments, "keys"),
		repository: opt_string(arguments, "repository"),
		policy_origin: opt_string(arguments, "policy_origin"),
		transparency_key: opt_string(arguments, "transparency_key"),
		receipt_path: opt_string(arguments, "receipt_path"),
		receipt_keys: Vec::new(),
		cloud_witness_key: opt_string(arguments, "cloud_witness_key"),
		state: None,
		allow_http: arguments
			.get("allow_http")
			.and_then(Value::as_bool)
			.unwrap_or(false),
		json: true,
		write_artifact: None,
		min_score: None,
	};

	match compute_project_trust_score(&args) {
		Ok(report) => json_text_result(&report),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn opt_string(arguments: &Value, key: &str) -> Option<String> {
	arguments
		.get(key)
		.and_then(Value::as_str)
		.map(str::to_owned)
}

fn string_array(arguments: &Value, key: &str) -> Vec<String> {
	arguments
		.get(key)
		.and_then(Value::as_array)
		.map(|arr| {
			arr.iter()
				.filter_map(|v| v.as_str().map(str::to_owned))
				.collect()
		})
		.unwrap_or_default()
}

fn parse_keys(hexes: &[String]) -> Result<Vec<VerifyingKey>, String> {
	hexes
		.iter()
		.map(|hex_key| {
			let bytes: [u8; 32] = hex::decode(hex_key.trim())
				.ok()
				.and_then(|raw| raw.try_into().ok())
				.ok_or_else(|| format!("`{hex_key}` is not a 32-byte Ed25519 public key in hex"))?;
			VerifyingKey::from_bytes(&bytes)
				.map_err(|_| format!("`{hex_key}` is not a valid Ed25519 public key"))
		})
		.collect()
}

fn json_text_result<T: serde::Serialize>(value: &T) -> Value {
	match serde_json::to_string_pretty(value) {
		Ok(text) => super::text_result(&text),
		Err(err) => super::failure(&format!("failed to serialize result: {err}")),
	}
}

fn unix_now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
	use leptoskit_codepush::ed25519_dalek::SigningKey;
	use leptoskit_codepush::verify::ReceiptSignInput;
	use leptoskit_codepush::verify::sign_http_receipt;

	use super::*;

	#[test]
	fn tools_list_registers_all_verification_tools() {
		let advertised: Vec<String> = tools()
			.into_iter()
			.filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_owned))
			.collect();
		assert_eq!(advertised, NAMES);
	}

	#[test]
	fn audit_project_safety_tool_reports_clean_workspace() {
		let temp = tempfile::tempdir().unwrap();
		let key = "aa".repeat(32);
		std::fs::write(
			temp.path().join("leptoskit.toml"),
			format!(
				"[app]\nname = \"safe\"\n\n[verify]\nrepository = \
				 \"https://github.com/acme/safe\"\ndeployment_keys = [\"{key}\"]\n"
			),
		)
		.unwrap();
		std::fs::create_dir_all(temp.path().join("src")).unwrap();
		std::fs::write(temp.path().join("src/lib.rs"), "pub fn ok() -> u8 { 1 }\n").unwrap();

		let resp = call(
			"audit_project_safety",
			&json!({ "path": temp.path().display().to_string() }),
		);
		assert!(resp.get("isError").is_none(), "unexpected error: {resp}");
		let text = resp["content"][0]["text"].as_str().unwrap();
		let parsed: Value = serde_json::from_str(text).unwrap();
		assert_eq!(parsed["verdict"], "clean");
		assert_eq!(parsed["score"], 100);
	}

	#[test]
	fn verify_receipt_tool_validates_signed_http_receipt() {
		let signing = SigningKey::from_bytes(&[33u8; 32]);
		let key_hex = hex::encode(signing.verifying_key().as_bytes());
		let now = unix_now();
		let signed = sign_http_receipt(
			&signing,
			&ReceiptSignInput {
				key_id: &key_hex,
				release_id: "rel-mcp-1",
				request: ReceiptRequestContext {
					method: "GET",
					target: "/api/status",
					body: b"",
					nonce: Some("mcp-nonce-1"),
				},
				status: 200,
				response_body: b"{\"healthy\":true}",
				created: now.saturating_sub(5),
				expires: now.saturating_add(300),
			},
		)
		.unwrap();

		let resp = call(
			"verify_receipt",
			&json!({
				"status": 200,
				"content_digest": signed.content_digest,
				"release_id": signed.release_id,
				"request_digest": signed.request_digest,
				"signature_input": signed.signature_input,
				"signature": signed.signature,
				"response_body": "{\"healthy\":true}",
				"method": "GET",
				"target": "/api/status",
				"nonce": "mcp-nonce-1",
				"keys": [key_hex],
			}),
		);
		assert!(resp.get("isError").is_none(), "unexpected error: {resp}");
		let text = resp["content"][0]["text"].as_str().unwrap();
		let parsed: Value = serde_json::from_str(text).unwrap();
		assert_eq!(parsed["verified"], true);
		assert_eq!(parsed["stage"], "request_bound");
	}

	#[test]
	fn verify_trust_score_tool_returns_structured_score_and_recommendations() {
		let temp = tempfile::tempdir().unwrap();
		let key = "bb".repeat(32);
		std::fs::write(
			temp.path().join("Cargo.lock"),
			"version = 4\n\n[[package]]\nname = \"scored\"\nversion = \"0.1.0\"\n",
		)
		.unwrap();
		std::fs::write(
			temp.path().join("leptoskit.toml"),
			format!(
				"[app]\nname = \"scored\"\n\n\
				 [lint]\nmarkup = \"builder\"\nauditability = \"strict\"\n\n\
				 [verify]\nrepository = \"https://github.com/acme/scored\"\n\
				 deployment_keys = [\"{key}\"]\n\n\
				 [cloud]\nproject = \"scored\"\n\n\
				 [cloud.verify]\nenabled = true\nmode = \"witnessed\"\n"
			),
		)
		.unwrap();
		std::fs::create_dir_all(temp.path().join("src")).unwrap();
		std::fs::write(temp.path().join("src/lib.rs"), "pub fn ok() -> u8 { 1 }\n").unwrap();

		let resp = call(
			"verify_trust_score",
			&json!({ "path": temp.path().display().to_string() }),
		);
		assert!(resp.get("isError").is_none(), "unexpected error: {resp}");
		let text = resp["content"][0]["text"].as_str().unwrap();
		let parsed: Value = serde_json::from_str(text).unwrap();
		assert_eq!(parsed["authority"], "independently_computed");
		assert_eq!(parsed["tier"], "platform_witnessed");
		assert_eq!(parsed["dubious"], false);
		let score = parsed["score"].as_u64().unwrap();

		assert!(score >= 45, "expected score >= 45, got {score}");
		let recs = parsed["recommendations"].as_array().unwrap();
		assert!(
			recs.iter().any(|r| r["id"] == "mount_verifiable_routes"),
			"expected mount_verifiable_routes recommendation: {recs:?}"
		);
	}
}
