//! Well-known full-stack verification endpoints and strict CSP helpers for
//! Axum applications.
//!
//! Serves the canonical `/.well-known/leptoskit/*` artifacts that external
//! verifiers (`lk verify live`, browser verifiers, and AI audit agents) inspect:
//! - `/.well-known/leptoskit/deployment.json` (signed DSSE Deployment Policy)
//! - `/.well-known/leptoskit/assets.json` (canonical [`FrontendAssetManifest`])
//! - `/.well-known/leptoskit/capabilities.json` (canonical [`CapabilityManifest`])
//! - `/.well-known/leptoskit/transparency.json` (signed Merkle checkpoint + proofs)
//! - `/.well-known/leptoskit/cloud-attestation.json` (cloud witness attestation)

use std::collections::BTreeSet;
use std::path::Path;

use axum::Router;
use axum::http::HeaderName;
use axum::http::HeaderValue;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use leptoskit_codepush::verify::CapabilityManifest;
use leptoskit_codepush::verify::FrontendAssetManifest;
use leptoskit_codepush::verify::TrustAuthority;
use leptoskit_codepush::verify::TrustScoreReport;
use leptoskit_codepush::verify::WELL_KNOWN_ASSETS;
use leptoskit_codepush::verify::WELL_KNOWN_CAPABILITIES;
use leptoskit_codepush::verify::WELL_KNOWN_CLOUD_ATTESTATION;
use leptoskit_codepush::verify::WELL_KNOWN_DEPLOYMENT;
use leptoskit_codepush::verify::WELL_KNOWN_TRANSPARENCY;
use leptoskit_codepush::verify::WELL_KNOWN_TRUST_SCORE;
use leptoskit_codepush::verify::manifest::CAPABILITY_MANIFEST_KIND;
use leptoskit_codepush::verify::manifest::CAPABILITY_MANIFEST_VERSION;
use leptoskit_config::CapabilitiesConfig;
use tower_http::set_header::SetResponseHeaderLayer;

/// Error returned while assembling [`VerificationAssets`] or CSP headers.
#[derive(Debug, thiserror::Error)]
pub enum VerificationRouterError {
	/// Serializing a manifest failed.
	#[error("failed to serialize verification artifact: {0}")]
	Serialize(#[from] serde_json::Error),
	/// Reading a verification artifact from disk failed.
	#[error("failed to read verification artifact `{path}`: {source}")]
	Io {
		/// File path.
		path: std::path::PathBuf,
		/// Underlying I/O error.
		source: std::io::Error,
	},
	/// A configured origin or nonce cannot safely be placed inside a CSP header.
	#[error("invalid CSP value `{value}`: {reason}")]
	InvalidCsp {
		/// Offending string.
		value: String,
		/// Validation message.
		reason: String,
	},
}

/// Collection of optional `/.well-known/leptoskit/*` JSON artifacts served by
/// [`verification_router`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerificationAssets {
	/// Signed DSSE deployment policy JSON (`/.well-known/leptoskit/deployment.json`).
	pub deployment_policy_json: Option<String>,
	/// Canonical frontend asset manifest JSON (`/.well-known/leptoskit/assets.json`).
	pub assets_manifest_json: Option<String>,
	/// Canonical capability manifest JSON (`/.well-known/leptoskit/capabilities.json`).
	pub capabilities_json: Option<String>,
	/// Signed transparency checkpoint and proof JSON (`/.well-known/leptoskit/transparency.json`).
	pub transparency_json: Option<String>,
	/// Cloud platform witness attestation JSON (`/.well-known/leptoskit/cloud-attestation.json`).
	pub cloud_attestation_json: Option<String>,
	/// Deployable Trust Score JSON (`/.well-known/leptoskit/trust-score.json`).
	pub trust_score_json: Option<String>,
}

impl VerificationAssets {
	/// Starts an empty verification artifact set.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Sets raw signed deployment policy JSON.
	#[must_use]
	pub fn with_deployment_policy_json(mut self, json: impl Into<String>) -> Self {
		self.deployment_policy_json = Some(json.into());
		self
	}

	/// Loads raw signed deployment policy JSON from `path`.
	///
	/// # Errors
	///
	/// Returns [`VerificationRouterError::Io`] if reading fails.
	pub fn with_deployment_policy_file(
		mut self,
		path: impl AsRef<Path>,
	) -> Result<Self, VerificationRouterError> {
		let path = path.as_ref();
		let body = std::fs::read_to_string(path).map_err(|source| VerificationRouterError::Io {
			path: path.to_path_buf(),
			source,
		})?;
		self.deployment_policy_json = Some(body);
		Ok(self)
	}

	/// Serializes a canonical [`FrontendAssetManifest`] into `assets.json`.
	///
	/// # Errors
	///
	/// Returns [`VerificationRouterError::Serialize`] on JSON failure.
	pub fn with_assets_manifest(
		mut self,
		manifest: &FrontendAssetManifest,
	) -> Result<Self, VerificationRouterError> {
		self.assets_manifest_json = Some(serde_json::to_string(manifest)?);
		Ok(self)
	}

	/// Serializes a canonical [`CapabilityManifest`] into `capabilities.json`.
	///
	/// # Errors
	///
	/// Returns [`VerificationRouterError::Serialize`] on JSON failure.
	pub fn with_capabilities_manifest(
		mut self,
		manifest: &CapabilityManifest,
	) -> Result<Self, VerificationRouterError> {
		self.capabilities_json = Some(serde_json::to_string(manifest)?);
		Ok(self)
	}

	/// Builds a [`CapabilityManifest`] directly from `[verify.capabilities]` in
	/// `leptoskit.toml` together with the canonical repository URL and commit SHA.
	///
	/// # Errors
	///
	/// Returns [`VerificationRouterError::Serialize`] on JSON failure.
	pub fn with_capabilities_from_config(
		self,
		capabilities: &CapabilitiesConfig,
		repository: impl Into<String>,
		commit: impl Into<String>,
	) -> Result<Self, VerificationRouterError> {
		let manifest = capability_manifest_from_config(capabilities, repository, commit);
		self.with_capabilities_manifest(&manifest)
	}

	/// Sets raw transparency checkpoint/proof JSON.
	#[must_use]
	pub fn with_transparency_json(mut self, json: impl Into<String>) -> Self {
		self.transparency_json = Some(json.into());
		self
	}

	/// Sets raw cloud witness attestation DSSE JSON.
	#[must_use]
	pub fn with_cloud_attestation_json(mut self, json: impl Into<String>) -> Self {
		self.cloud_attestation_json = Some(json.into());
		self
	}

	/// Serializes a [`TrustScoreReport`] for `/.well-known/leptoskit/trust-score.json`,
	/// tagging its authority as [`TrustAuthority::SelfReported`] because an
	/// application serving its own score is always independently recomputed by
	/// external verifiers.
	///
	/// # Errors
	///
	/// Returns [`VerificationRouterError::Serialize`] on JSON failure.
	pub fn with_trust_score(
		mut self,
		report: &TrustScoreReport,
	) -> Result<Self, VerificationRouterError> {
		let published = report.clone().with_authority(TrustAuthority::SelfReported);
		self.trust_score_json = Some(serde_json::to_string(&published)?);
		Ok(self)
	}

	/// Sets raw Trust Score JSON for `/.well-known/leptoskit/trust-score.json`.
	#[must_use]
	pub fn with_trust_score_json(mut self, json: impl Into<String>) -> Self {
		self.trust_score_json = Some(json.into());
		self
	}

	/// Loads a Trust Score JSON artifact written by `lk verify score --write-artifact`
	/// from `path`.
	///
	/// # Errors
	///
	/// Returns [`VerificationRouterError::Io`] if reading fails.
	pub fn with_trust_score_file(
		mut self,
		path: impl AsRef<Path>,
	) -> Result<Self, VerificationRouterError> {
		let path = path.as_ref();
		let body = std::fs::read_to_string(path).map_err(|source| VerificationRouterError::Io {
			path: path.to_path_buf(),
			source,
		})?;
		self.trust_score_json = Some(body);
		Ok(self)
	}
}

/// Converts [`CapabilitiesConfig`] from `leptoskit.toml` into the canonical
/// wire [`CapabilityManifest`] served at `/.well-known/leptoskit/capabilities.json`.
#[must_use]
pub fn capability_manifest_from_config(
	config: &CapabilitiesConfig,
	repository: impl Into<String>,
	commit: impl Into<String>,
) -> CapabilityManifest {
	let mut egress_origins = config.egress.clone();
	egress_origins.sort();
	egress_origins.dedup();

	let mut cookies = config.cookies.clone();
	cookies.sort();
	cookies.dedup();

	let mut local_storage = config.local_storage.clone();
	local_storage.sort();
	local_storage.dedup();

	CapabilityManifest {
		format_version: CAPABILITY_MANIFEST_VERSION,
		kind: CAPABILITY_MANIFEST_KIND.to_owned(),
		repository: repository.into(),
		commit: commit.into(),
		tracking: config.tracking.as_str().to_owned(),
		egress_origins,
		cookies,
		local_storage,
		secrets: config.secrets.clone(),
		analytics_events: Vec::new(),
		rpc_spec_sha256: None,
		strict_csp: config.strict_csp,
		sri_enabled: config.sri,
		receipts_enabled: config.receipts,
	}
}

/// Mounts all configured `/.well-known/leptoskit/*` verification routes.
///
/// Responses include `Content-Type: application/json`,
/// `Cache-Control: no-store`, and `X-Content-Type-Options: nosniff` so
/// intermediaries cannot cache stale policies or sniff content types.
pub fn verification_router<S>(assets: VerificationAssets) -> Router<S>
where
	S: Clone + Send + Sync + 'static,
{
	let mut router = Router::new();

	if let Some(body) = assets.deployment_policy_json {
		router = router.route(
			WELL_KNOWN_DEPLOYMENT,
			get(move || std::future::ready(verification_json_response(body.clone()))),
		);
	}

	if let Some(body) = assets.assets_manifest_json {
		router = router.route(
			WELL_KNOWN_ASSETS,
			get(move || std::future::ready(verification_json_response(body.clone()))),
		);
	}

	if let Some(body) = assets.capabilities_json {
		router = router.route(
			WELL_KNOWN_CAPABILITIES,
			get(move || std::future::ready(verification_json_response(body.clone()))),
		);
	}

	if let Some(body) = assets.transparency_json {
		router = router.route(
			WELL_KNOWN_TRANSPARENCY,
			get(move || std::future::ready(verification_json_response(body.clone()))),
		);
	}

	if let Some(body) = assets.cloud_attestation_json {
		router = router.route(
			WELL_KNOWN_CLOUD_ATTESTATION,
			get(move || std::future::ready(verification_json_response(body.clone()))),
		);
	}

	if let Some(body) = assets.trust_score_json {
		router = router.route(
			WELL_KNOWN_TRUST_SCORE,
			get(move || std::future::ready(verification_json_response(body.clone()))),
		);
	}

	router
}

/// Derives a deterministic, strict `Content-Security-Policy` header string
/// directly from `[verify.capabilities]`, locking `connect-src` strictly to
/// `'self'` plus `capabilities.egress`.
///
/// # Errors
///
/// Returns [`VerificationRouterError::InvalidCsp`] if any egress origin or
/// nonce contains wildcards, semicolons, quotes, whitespace, or control bytes.
pub fn strict_csp_from_capabilities(
	capabilities: &CapabilitiesConfig,
	nonce: Option<&str>,
) -> Result<String, VerificationRouterError> {
	let mut connect_origins = BTreeSet::new();

	for origin in &capabilities.egress {
		validate_csp_token(origin, "egress origin")?;
		connect_origins.insert(origin.as_str());
	}

	let script_src = if let Some(nonce) = nonce {
		validate_csp_token(nonce, "nonce")?;
		format!("script-src 'self' 'wasm-unsafe-eval' 'nonce-{nonce}'")
	} else {
		String::from("script-src 'self' 'wasm-unsafe-eval'")
	};

	let style_src = if let Some(nonce) = nonce {
		format!("style-src 'self' 'nonce-{nonce}'")
	} else {
		String::from("style-src 'self'")
	};

	let mut connect_parts = vec!["'self'"];
	connect_parts.extend(connect_origins);

	Ok([
		String::from("default-src 'self'"),
		script_src,
		style_src,
		format!("connect-src {}", connect_parts.join(" ")),
		String::from("img-src 'self' data:"),
		String::from("font-src 'self' data:"),
		String::from("object-src 'none'"),
		String::from("base-uri 'self'"),
		String::from("form-action 'self'"),
		String::from("frame-ancestors 'none'"),
	]
	.join("; "))
}

/// Builds a Tower [`SetResponseHeaderLayer`] attaching a strict
/// `Content-Security-Policy` header derived from `capabilities`.
///
/// # Errors
///
/// Returns [`VerificationRouterError::InvalidCsp`] if the rendered CSP cannot
/// be encoded as an HTTP header value.
pub fn strict_csp_layer(
	capabilities: &CapabilitiesConfig,
	nonce: Option<&str>,
) -> Result<SetResponseHeaderLayer<HeaderValue>, VerificationRouterError> {
	let policy = strict_csp_from_capabilities(capabilities, nonce)?;
	let value =
		HeaderValue::from_str(&policy).map_err(|err| VerificationRouterError::InvalidCsp {
			value: policy,
			reason: err.to_string(),
		})?;
	Ok(SetResponseHeaderLayer::if_not_present(
		HeaderName::from_static("content-security-policy"),
		value,
	))
}

fn validate_csp_token(value: &str, label: &str) -> Result<(), VerificationRouterError> {
	if value.is_empty()
		|| value.contains('*')
		|| value.contains(';')
		|| value.contains('\'')
		|| value
			.bytes()
			.any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
	{
		return Err(VerificationRouterError::InvalidCsp {
			value: value.to_owned(),
			reason: format!("{label} contains forbidden characters"),
		});
	}
	Ok(())
}

fn verification_json_response(body: String) -> Response {
	let mut response = body.into_response();
	let headers = response.headers_mut();
	headers.insert(
		header::CONTENT_TYPE,
		HeaderValue::from_static("application/json"),
	);
	headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	headers.insert(
		header::X_CONTENT_TYPE_OPTIONS,
		HeaderValue::from_static("nosniff"),
	);
	response
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;

	use axum::body::Body;
	use axum::http::Request;
	use axum::http::StatusCode;
	use http_body_util::BodyExt as _;
	use leptoskit_codepush::verify::FrontendAssetEntry;
	use leptoskit_config::TrackingPolicy;
	use tower::ServiceExt as _;

	use super::*;

	#[tokio::test]
	async fn verification_router_serves_configured_well_known_endpoints() {
		let mut capabilities = CapabilitiesConfig {
			tracking: TrackingPolicy::None,
			egress: vec!["https://api.example.com".to_owned()],
			..CapabilitiesConfig::default()
		};
		capabilities
			.secrets
			.insert("DATABASE_URL".to_owned(), "primary database".to_owned());

		let mut entries = BTreeMap::new();
		entries.insert(
			"/pkg/app.js".to_owned(),
			FrontendAssetEntry::from_bytes(
				b"export function hydrate() {}",
				Some("application/javascript".to_owned()),
			),
		);
		let manifest = FrontendAssetManifest::new(entries);

		let assets = VerificationAssets::new()
			.with_deployment_policy_json(r#"{"payloadType":"test","payload":"","signatures":[]}"#)
			.with_assets_manifest(&manifest)
			.expect("assets")
			.with_capabilities_from_config(
				&capabilities,
				"https://github.com/acme/demo",
				"0123456789abcdef0123456789abcdef01234567",
			)
			.expect("capabilities");

		let app: Router = verification_router(assets);

		let resp = app
			.clone()
			.oneshot(
				Request::builder()
					.uri(WELL_KNOWN_ASSETS)
					.body(Body::empty())
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(resp.status(), StatusCode::OK);
		assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-store");
		assert_eq!(resp.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
		let body = resp.into_body().collect().await.unwrap().to_bytes();
		let parsed: FrontendAssetManifest = serde_json::from_slice(&body).unwrap();
		assert_eq!(parsed.entries.len(), 1);

		let missing = app
			.oneshot(
				Request::builder()
					.uri(WELL_KNOWN_TRANSPARENCY)
					.body(Body::empty())
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(missing.status(), StatusCode::NOT_FOUND);
	}

	#[test]
	fn strict_csp_binds_connect_src_to_declared_egress() {
		let mut capabilities = CapabilitiesConfig::default();
		capabilities
			.egress
			.push("https://api.example.com".to_owned());

		let header = strict_csp_from_capabilities(&capabilities, Some("nonce42")).unwrap();
		assert!(header.contains("script-src 'self' 'wasm-unsafe-eval' 'nonce-nonce42'"));
		assert!(header.contains("connect-src 'self' https://api.example.com"));
		assert!(header.contains("frame-ancestors 'none'"));
	}

	#[tokio::test]
	async fn verification_router_serves_trust_score_as_self_reported() {
		use leptoskit_codepush::verify::DeploymentAttestationInput;
		use leptoskit_codepush::verify::RoutesHardeningInput;
		use leptoskit_codepush::verify::SourceAuditInput;
		use leptoskit_codepush::verify::SupplyChainInput;
		use leptoskit_codepush::verify::TrustScoreMachine;

		let mut machine = TrustScoreMachine::new(
			Some("demo".to_owned()),
			Some("https://demo.example.com".to_owned()),
			Some("https://github.com/acme/demo".to_owned()),
		);
		machine
			.evaluate_source(&SourceAuditInput {
				verdict_clean: true,
				auditability_strict: true,
				markup_builder: true,
				capabilities_declared: true,
				secrets_documented: true,
				has_cargo_lock: true,
				..SourceAuditInput::default()
			})
			.unwrap();
		machine
			.evaluate_routes(&RoutesHardeningInput {
				well_known_wired: true,
				..RoutesHardeningInput::default()
			})
			.unwrap();
		machine
			.evaluate_supply_chain(&SupplyChainInput::default())
			.unwrap();
		machine
			.evaluate_deployment(&DeploymentAttestationInput::default())
			.unwrap();
		let computed = machine
			.finalize(TrustAuthority::IndependentlyComputed)
			.unwrap();

		let assets = VerificationAssets::new()
			.with_trust_score(&computed)
			.expect("serialize trust score");
		let app: Router = verification_router(assets);

		let resp = app
			.oneshot(
				Request::builder()
					.uri(WELL_KNOWN_TRUST_SCORE)
					.body(Body::empty())
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(resp.status(), StatusCode::OK);
		assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-store");
		assert_eq!(resp.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");

		let body = resp.into_body().collect().await.unwrap().to_bytes();
		let parsed: TrustScoreReport = serde_json::from_slice(&body).unwrap();
		assert_eq!(parsed.authority, TrustAuthority::SelfReported);
		assert_eq!(parsed.score, computed.score);
		assert_eq!(parsed.project.as_deref(), Some("demo"));
	}
}
