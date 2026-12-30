//! Canonical frontend asset and behavioral capability manifests.
//!
//! Both manifests have deterministic digests so signed deployment policies,
//! LeptosKit Cloud edge attestations, and `lk verify live` can verify every
//! served asset byte and every declared tracking/egress/secret claim.

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;
use sha2::Sha384;

/// Format version of [`FrontendAssetManifest`].
pub const FRONTEND_MANIFEST_VERSION: u32 = 1;
/// Kind identifier of [`FrontendAssetManifest`].
pub const FRONTEND_MANIFEST_KIND: &str = "leptoskit-frontend-assets";
/// Format version of [`CapabilityManifest`].
pub const CAPABILITY_MANIFEST_VERSION: u32 = 1;
/// Kind identifier of [`CapabilityManifest`].
pub const CAPABILITY_MANIFEST_KIND: &str = "leptoskit-capabilities";

const HASH_CHUNK_BYTES: usize = 64 * 1024;
const SRI_SHA384_PREFIX: &str = "sha384-";
const SRI_SHA384_LEN: usize = SRI_SHA384_PREFIX.len() + 64;

/// Computes a W3C Subresource Integrity attribute (`sha384-<base64>`).
#[must_use]
pub fn sri_sha384(bytes: &[u8]) -> String {
	encode_sri_sha384(&Sha384::digest(bytes))
}

/// Computes both the lowercase hex SHA-256 digest and the W3C SHA-384
/// Subresource Integrity attribute (`sha384-<base64>`) in a single
/// cache-friendly pass over `bytes`.
#[must_use]
pub fn hash_sha256_and_sri_sha384(bytes: &[u8]) -> (String, String) {
	let mut sha256 = Sha256::new();
	let mut sha384 = Sha384::new();

	for chunk in bytes.chunks(HASH_CHUNK_BYTES) {
		sha256.update(chunk);
		sha384.update(chunk);
	}

	(
		hex::encode(sha256.finalize()),
		encode_sri_sha384(&sha384.finalize()),
	)
}

fn encode_sri_sha384(digest: &[u8]) -> String {
	let mut out = String::with_capacity(SRI_SHA384_LEN);
	out.push_str(SRI_SHA384_PREFIX);
	STANDARD.encode_string(digest, &mut out);
	out
}

/// One static or generated frontend asset entry in [`FrontendAssetManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontendAssetEntry {
	/// Lowercase hex SHA-256 of the exact asset bytes.
	pub sha256: String,
	/// W3C Subresource Integrity hash (`sha384-<base64>`).
	pub sri_sha384: String,
	/// Exact uncompressed size in bytes.
	pub size: u64,
	/// Optional MIME content type expected when served.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub content_type: Option<String>,
}

impl FrontendAssetEntry {
	/// Hashes `bytes` in a single cache-friendly pass into a [`FrontendAssetEntry`].
	#[must_use]
	pub fn from_bytes(bytes: &[u8], content_type: Option<String>) -> Self {
		let (sha256, sri_sha384) = hash_sha256_and_sri_sha384(bytes);
		Self {
			sha256,
			sri_sha384,
			size: bytes.len() as u64,
			content_type,
		}
	}
}

/// Canonical manifest of every public frontend asset (HTML, JS, Wasm, CSS, chunks).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontendAssetManifest {
	/// Always [`FRONTEND_MANIFEST_VERSION`].
	pub format_version: u32,
	/// Always [`FRONTEND_MANIFEST_KIND`].
	pub kind: String,
	/// Sorted `/`-prefixed URL paths (e.g. `"/pkg/app.js"`) to asset digests.
	pub entries: BTreeMap<String, FrontendAssetEntry>,
}

impl FrontendAssetManifest {
	/// Creates a new manifest from sorted asset entries.
	#[must_use]
	pub fn new(entries: BTreeMap<String, FrontendAssetEntry>) -> Self {
		Self {
			format_version: FRONTEND_MANIFEST_VERSION,
			kind: FRONTEND_MANIFEST_KIND.to_owned(),
			entries,
		}
	}

	/// Deterministic SHA-256 root hash over every `(path, sha256, size)` in
	/// lexicographical order, independent of JSON whitespace.
	#[must_use]
	pub fn root_sha256(&self) -> String {
		let mut hasher = Sha256::new();
		hasher.update(b"leptoskit-frontend-assets-root-v1\0");

		for (path, entry) in &self.entries {
			hasher.update(path.as_bytes());
			hasher.update(b"\0");
			hasher.update(entry.sha256.as_bytes());
			hasher.update(b"\0");
			hasher.update(entry.size.to_le_bytes());
			hasher.update(b"\n");
		}

		hex::encode(hasher.finalize())
	}

	/// Deterministic SHA-256 digest of the canonical compact JSON bytes.
	pub fn canonical_sha256(&self) -> Result<String, serde_json::Error> {
		canonical_json_sha256(self, self.entries.len().saturating_mul(220) + 96)
	}

	/// Validates manifest format, version, paths, and digest syntax.
	pub fn validate(&self) -> Result<(), String> {
		if self.format_version != FRONTEND_MANIFEST_VERSION || self.kind != FRONTEND_MANIFEST_KIND {
			return Err("unsupported frontend asset manifest version or kind".to_owned());
		}

		for (path, entry) in &self.entries {
			if !path.starts_with('/') || path.contains("..") || path.contains('\\') {
				return Err(format!("unsafe frontend asset path `{path}`"));
			}

			if !is_lower_sha256(&entry.sha256) {
				return Err(format!("invalid sha256 for `{path}`"));
			}

			if !entry.sri_sha384.starts_with("sha384-") {
				return Err(format!("invalid sri_sha384 for `{path}`"));
			}
		}

		Ok(())
	}
}

/// One compile-time declared analytics event schema included in a
/// [`CapabilityManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredEvent {
	/// Event name as declared on `#[derive(Event)]`.
	pub name: String,
	/// Compile-time FNV-1a schema ID of the event fields.
	pub schema_id: u64,
	/// Property `(name, type)` pairs in declaration order.
	pub fields: Vec<(String, String)>,
}

/// Machine-verifiable behavioral, privacy, and egress contract for an app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityManifest {
	/// Always [`CAPABILITY_MANIFEST_VERSION`].
	pub format_version: u32,
	/// Always [`CAPABILITY_MANIFEST_KIND`].
	pub kind: String,
	/// Public GitHub repository URL.
	pub repository: String,
	/// Full Git commit SHA.
	pub commit: String,
	/// Tracking posture (`none`, `first_party_consent`, `first_party`, `third_party`).
	pub tracking: String,
	/// Canonical external origins permitted for outbound requests.
	pub egress_origins: Vec<String>,
	/// Declared cookie names.
	pub cookies: Vec<String>,
	/// Declared `localStorage` keys.
	pub local_storage: Vec<String>,
	/// Declared environment secret names mapped to human-readable purposes.
	pub secrets: BTreeMap<String, String>,
	/// Exhaustive list of compiled analytics event schemas, if any.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub analytics_events: Vec<DeclaredEvent>,
	/// Optional SHA-256 of the exported `leptoskit_rpc` `ApiSpec`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub rpc_spec_sha256: Option<String>,
	/// Whether strict CSP is enforced from these capabilities.
	pub strict_csp: bool,
	/// Whether Subresource Integrity hashes are emitted on web assets.
	pub sri_enabled: bool,
	/// Whether RFC 9421 + RFC 9530 signed HTTP receipts are enabled.
	pub receipts_enabled: bool,
}

impl CapabilityManifest {
	/// Deterministic SHA-256 digest of the canonical compact JSON bytes.
	pub fn canonical_sha256(&self) -> Result<String, serde_json::Error> {
		let est = 512
			+ self.egress_origins.len().saturating_mul(48)
			+ self.secrets.len().saturating_mul(64)
			+ self.analytics_events.len().saturating_mul(96);
		canonical_json_sha256(self, est)
	}

	/// Validates manifest format, tracking posture, and optional RPC digest.
	pub fn validate(&self) -> Result<(), String> {
		if self.format_version != CAPABILITY_MANIFEST_VERSION
			|| self.kind != CAPABILITY_MANIFEST_KIND
		{
			return Err("unsupported capability manifest version or kind".to_owned());
		}

		if !matches!(
			self.tracking.as_str(),
			"none" | "first_party_consent" | "first_party" | "third_party"
		) {
			return Err(format!("unknown tracking posture `{}`", self.tracking));
		}

		if self.tracking == "none" && !self.analytics_events.is_empty() {
			return Err(
				"tracking posture `none` conflicts with declared analytics_events".to_owned(),
			);
		}

		if let Some(digest) = &self.rpc_spec_sha256
			&& !is_lower_sha256(digest)
		{
			return Err("invalid rpc_spec_sha256".to_owned());
		}

		Ok(())
	}
}

fn canonical_json_sha256<T: Serialize>(
	value: &T,
	estimated_bytes: usize,
) -> Result<String, serde_json::Error> {
	let mut bytes = Vec::with_capacity(estimated_bytes);
	serde_json::to_writer(&mut bytes, value)?;
	Ok(hex::encode(Sha256::digest(&bytes)))
}

fn is_lower_sha256(value: &str) -> bool {
	value.len() == 64
		&& value
			.bytes()
			.all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn frontend_manifest_root_changes_on_any_mutation() {
		let mut entries = BTreeMap::new();
		entries.insert(
			"/pkg/app.js".to_owned(),
			FrontendAssetEntry::from_bytes(b"export default 1;", Some("text/javascript".into())),
		);
		entries.insert(
			"/pkg/app_bg.wasm".to_owned(),
			FrontendAssetEntry::from_bytes(b"\0asm", Some("application/wasm".into())),
		);
		let first = FrontendAssetManifest::new(entries.clone());
		first.validate().unwrap();
		assert!(entries["/pkg/app.js"].sri_sha384.starts_with("sha384-"));

		entries.insert(
			"/pkg/app.js".to_owned(),
			FrontendAssetEntry::from_bytes(b"export default 2;", Some("text/javascript".into())),
		);
		let second = FrontendAssetManifest::new(entries);
		assert_ne!(first.root_sha256(), second.root_sha256());
	}

	#[test]
	fn capability_manifest_rejects_contradictory_tracking() {
		let manifest = CapabilityManifest {
			format_version: CAPABILITY_MANIFEST_VERSION,
			kind: CAPABILITY_MANIFEST_KIND.to_owned(),
			repository: "https://github.com/example/app".to_owned(),
			commit: "a".repeat(40),
			tracking: "none".to_owned(),
			egress_origins: Vec::new(),
			cookies: Vec::new(),
			local_storage: Vec::new(),
			secrets: BTreeMap::new(),
			analytics_events: vec![DeclaredEvent {
				name: "page_view".to_owned(),
				schema_id: 1,
				fields: Vec::new(),
			}],
			rpc_spec_sha256: None,
			strict_csp: true,
			sri_enabled: true,
			receipts_enabled: false,
		};
		assert!(manifest.validate().is_err());
	}

	#[test]
	fn single_pass_dual_hash_matches_independent_hashers() {
		let large: Vec<u8> = (0..(HASH_CHUNK_BYTES * 2 + 137))
			.map(|i| (i % 251) as u8)
			.collect();

		for sample in [&[][..], b"hello leptoskit", large.as_slice()] {
			let (actual_sha256, actual_sri) = hash_sha256_and_sri_sha384(sample);
			assert_eq!(actual_sha256, hex::encode(Sha256::digest(sample)));
			assert_eq!(actual_sri, sri_sha384(sample));
		}
	}
}
