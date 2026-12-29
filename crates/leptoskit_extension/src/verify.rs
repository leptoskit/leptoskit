//! Independent out-of-page browser verification helper for `LeptosKit`
//! `WebExtensions`.
//!
//! Compiles on both host targets and `wasm32-unknown-unknown` so an extension's
//! background service worker or toolbar popup can verify a visited site's
//! signed deployment policy, Merkle transparency proof, and fetched frontend
//! bundles completely outside the page's DOM trust boundary.

pub use leptoskit_codepush::verify::BrowserTransparencyInput;
pub use leptoskit_codepush::verify::BrowserVerificationInput;
pub use leptoskit_codepush::verify::BrowserVerificationReport;
pub use leptoskit_codepush::verify::BrowserVerifier;
pub use leptoskit_codepush::verify::TrustLevel;
use serde::Deserialize;
use serde::Serialize;

/// Extension toolbar badge status derived from [`BrowserVerificationReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionVerificationBadge {
	/// Policy, optional transparency proof, and every fetched frontend asset verified.
	Verified,
	/// Verification failed or assets were tampered/missing.
	Tampered,
	/// No verification evidence was checked yet.
	Unverified,
}

impl ExtensionVerificationBadge {
	/// Short 2–4 character toolbar badge text suitable for `action::set_badge_text`.
	#[must_use]
	pub const fn badge_text(self) -> &'static str {
		match self {
			Self::Verified => "OK",
			Self::Tampered => "FAIL",
			Self::Unverified => "?",
		}
	}

	/// Hex toolbar badge background color suitable for `action::set_badge_background_color`.
	#[must_use]
	pub const fn badge_color(self) -> &'static str {
		match self {
			Self::Verified => "#16a34a",
			Self::Tampered => "#dc2626",
			Self::Unverified => "#6b7280",
		}
	}
}

/// Complete verification result prepared for an extension popup or side panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionVerificationResult {
	/// Toolbar badge status.
	pub badge: ExtensionVerificationBadge,
	/// Full structured report from [`BrowserVerifier`].
	pub report: BrowserVerificationReport,
}

/// Runs independent verification over fetched origin evidence outside page DOM
/// and produces an [`ExtensionVerificationResult`] ready for toolbar badge and
/// popup rendering.
#[must_use]
pub fn verify_origin_evidence(input: &BrowserVerificationInput) -> ExtensionVerificationResult {
	let report = BrowserVerifier::verify(input);
	let badge = if report.is_verified() {
		ExtensionVerificationBadge::Verified
	} else {
		ExtensionVerificationBadge::Tampered
	};

	ExtensionVerificationResult { badge, report }
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;

	use leptoskit_codepush::ed25519_dalek::SigningKey;
	use leptoskit_codepush::verify::DEPLOYMENT_POLICY_PAYLOAD_TYPE;
	use leptoskit_codepush::verify::FrontendAssetEntry;
	use leptoskit_codepush::verify::FrontendAssetManifest;
	use leptoskit_codepush::verify::sign_dsse;

	use super::*;

	#[test]
	fn extension_verifier_maps_honest_and_tampered_evidence_to_badges() {
		let key = SigningKey::from_bytes(&[17; 32]);
		let wasm = b"\0asm\x01\0\0\0".to_vec();
		let mut entries = BTreeMap::new();
		entries.insert(
			"/pkg/app.wasm".to_owned(),
			FrontendAssetEntry::from_bytes(&wasm, Some("application/wasm".to_owned())),
		);
		let manifest = FrontendAssetManifest::new(entries);
		let payload = serde_json::json!({
			"format_version": 3,
			"kind": "leptoskit-deployment-policy",
			"repository": "https://github.com/acme/notes",
			"deployment": "production",
			"origins": ["https://notes.example.com"],
			"sequence": 1,
			"issued_at": 1000,
			"expires_at": 2000,
			"releases": [{
				"commit": "a".repeat(40),
				"frontend_manifest_sha256": manifest.canonical_sha256().unwrap(),
			}]
		});
		let envelope = sign_dsse(
			DEPLOYMENT_POLICY_PAYLOAD_TYPE,
			&serde_json::to_vec(&payload).unwrap(),
			&key,
		);

		let input = BrowserVerificationInput {
			origin: "https://notes.example.com".to_owned(),
			expected_repository: "https://github.com/acme/notes".to_owned(),
			trusted_keys: vec![key.verifying_key()],
			policy_envelope_bytes: serde_json::to_vec(&envelope).unwrap(),
			assets_manifest_json: Some(serde_json::to_vec(&manifest).unwrap()),
			fetched_assets: BTreeMap::from([("/pkg/app.wasm".to_owned(), wasm)]),
			transparency: None,
			now_unix: 1500,
		};

		let ok = verify_origin_evidence(&input);
		assert_eq!(ok.badge, ExtensionVerificationBadge::Verified);
		assert_eq!(ok.badge.badge_text(), "OK");
		assert!(ok.report.is_verified());

		let mut bad_input = input;
		bad_input
			.fetched_assets
			.insert("/pkg/app.wasm".to_owned(), b"tampered".to_vec());
		let bad = verify_origin_evidence(&bad_input);
		assert_eq!(bad.badge, ExtensionVerificationBadge::Tampered);
		assert_eq!(bad.badge.badge_text(), "FAIL");
		assert!(!bad.report.is_verified());
	}
}
