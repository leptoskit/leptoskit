//! `[verify]`: declarative release verification, behavioral capabilities, and
//! transparency log settings in `leptoskit.toml`.
//!
//! Keeping these settings in the committed configuration lets `lk verify init`,
//! `lk verify build`, `lk verify live`, `lk verify audit`, and LeptosKit Cloud
//! agree on the canonical repository, trusted keys, declared tracking posture,
//! egress allowlist, and secret names without hand-written JSON boilerplate.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use serde::Deserialize;
use serde::Serialize;

/// Top-level `[verify]` configuration in `leptoskit.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct VerifyConfig {
	/// Canonical public GitHub repository URL: `https://github.com/<owner>/<repo>`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub repository: Option<String>,
	/// Deployment name, such as `production` or `staging`.
	pub deployment: String,
	/// Canonical `https://host[:port]` origins serving this deployment.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub origins: Vec<String>,
	/// Digest-pinned builder container image (`<image>@sha256:<64 hex>`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub builder_image: Option<String>,
	/// Digest-pinned runtime base container image (`<image>@sha256:<64 hex>`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub runtime_image: Option<String>,
	/// Hex-encoded Ed25519 public keys authorized to sign deployment policies.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	#[cfg_attr(
		feature = "schema",
		schemars(schema_with = "crate::schema::public_keys")
	)]
	pub deployment_keys: Vec<String>,
	/// Hex-encoded Ed25519 public keys of independent rebuild reviewers.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	#[cfg_attr(
		feature = "schema",
		schemars(schema_with = "crate::schema::public_keys")
	)]
	pub approvers: Vec<String>,
	/// Minimum number of distinct approvers required when `approvers` is set.
	#[serde(skip_serializing_if = "is_zero")]
	pub threshold: usize,
	/// Optional transparency log anchoring for split-view and rollback defense.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub transparency_log: Option<TransparencyLogConfig>,
	/// Declared privacy, tracking, egress, and security capabilities.
	#[serde(skip_serializing_if = "CapabilitiesConfig::is_default")]
	pub capabilities: CapabilitiesConfig,
}

impl Default for VerifyConfig {
	fn default() -> Self {
		Self {
			repository: None,
			deployment: "production".to_owned(),
			origins: Vec::new(),
			builder_image: None,
			runtime_image: None,
			deployment_keys: Vec::new(),
			approvers: Vec::new(),
			threshold: 0,
			transparency_log: None,
			capabilities: CapabilitiesConfig::default(),
		}
	}
}

/// `[verify.transparency_log]`: public append-only Merkle log anchoring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TransparencyLogConfig {
	/// Canonical `https://host[:port]` origin of the transparency log.
	pub origin: String,
	/// Hex-encoded Ed25519 public key verifying log checkpoints.
	pub public_key: String,
	/// Whether verifiers must reject deployments missing a valid inclusion proof.
	#[serde(default = "default_true")]
	pub required: bool,
}

/// `[verify.capabilities]`: machine-verifiable behavioral and privacy contract.
///
/// Exported by the server binary and enforced by `lk lint`, CSP generation, and
/// LeptosKit Cloud `NetworkPolicy` rules so users and AI agents can audit what
/// an application tracks, stores, and contacts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CapabilitiesConfig {
	/// Declared analytics and tracking posture.
	pub tracking: TrackingPolicy,
	/// Canonical `https://host[:port]` external origins this app may contact.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub egress: Vec<String>,
	/// Cookie names this application is permitted to set.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub cookies: Vec<String>,
	/// Browser `localStorage` keys this application is permitted to write.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub local_storage: Vec<String>,
	/// Environment variable names mapped to their human-readable purpose.
	/// Never store secret values here.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub secrets: BTreeMap<String, String>,
	/// Emit Subresource Integrity (`integrity="sha384-..."`) on web assets.
	pub sri: bool,
	/// Emit a strict Content-Security-Policy derived from declared capabilities.
	pub strict_csp: bool,
	/// Sign API responses with RFC 9421 + RFC 9530 HTTP message receipts.
	pub receipts: bool,
}

impl Default for CapabilitiesConfig {
	fn default() -> Self {
		Self {
			tracking: TrackingPolicy::None,
			egress: Vec::new(),
			cookies: Vec::new(),
			local_storage: Vec::new(),
			secrets: BTreeMap::new(),
			sri: true,
			strict_csp: true,
			receipts: false,
		}
	}
}

impl CapabilitiesConfig {
	/// Whether every capability setting holds its default value.
	#[must_use]
	pub fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// Declared user-tracking and analytics posture for an application.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TrackingPolicy {
	/// No analytics or behavioral tracking telemetry is collected.
	#[default]
	None,
	/// First-party analytics collected strictly after explicit user consent.
	FirstPartyConsent,
	/// First-party analytics collected without third-party data sharing.
	FirstParty,
	/// Third-party analytics or tracking endpoints are declared in `egress`.
	ThirdParty,
}

impl TrackingPolicy {
	/// Stable lowercase identifier for manifests and reports.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::None => "none",
			Self::FirstPartyConsent => "first_party_consent",
			Self::FirstParty => "first_party",
			Self::ThirdParty => "third_party",
		}
	}
}

/// Preset profile for `[lint] auditability` anti-obfuscation rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AuditabilityProfile {
	/// Warn on obfuscation, cloaking, and undeclared dynamic escapes.
	Standard,
	/// Deny obfuscation, cloaking, dynamic eval, and undeclared escapes.
	Strict,
}

impl VerifyConfig {
	/// Returns the first configuration error, or `None` when valid.
	#[must_use]
	pub fn problem(&self) -> Option<String> {
		if let Some(repo) = &self.repository
			&& !is_github_repository(repo)
		{
			return Some(format!(
				"repository `{repo}` must be a canonical https://github.com/<owner>/<repo> URL"
			));
		}

		if !is_plain_name(&self.deployment, b"-_.") {
			return Some("deployment must be a plain identifier such as `production`".to_owned());
		}

		if let Some(err) = validate_origins("origins", &self.origins) {
			return Some(err);
		}

		if let Some(err) = validate_optional_pinned("builder_image", self.builder_image.as_deref())
		{
			return Some(err);
		}

		if let Some(err) = validate_optional_pinned("runtime_image", self.runtime_image.as_deref())
		{
			return Some(err);
		}

		if let Some(err) = validate_keys(&self.deployment_keys, &self.approvers, self.threshold) {
			return Some(err);
		}

		if let Some(log) = &self.transparency_log
			&& let Some(err) = validate_transparency_log(log)
		{
			return Some(err);
		}

		self.capabilities.problem()
	}
}

impl CapabilitiesConfig {
	/// Returns the first capability validation error, or `None` when valid.
	#[must_use]
	pub fn problem(&self) -> Option<String> {
		if let Some(err) = validate_origins("capabilities.egress", &self.egress) {
			return Some(err);
		}

		if self.tracking == TrackingPolicy::ThirdParty && self.egress.is_empty() {
			return Some(
				"capabilities.tracking = \"third_party\" requires declaring third-party origins in \
				 capabilities.egress"
					.to_owned(),
			);
		}

		for (name, purpose) in &self.secrets {
			if !is_env_var_name(name) {
				return Some(format!(
					"capabilities.secrets key `{name}` must be an uppercase ASCII env var name"
				));
			}

			if purpose.trim().is_empty() {
				return Some(format!(
					"capabilities.secrets.`{name}` must describe the secret's purpose"
				));
			}
		}

		for (field, names) in [
			("capabilities.cookies", &self.cookies),
			("capabilities.local_storage", &self.local_storage),
		] {
			if let Some(err) = validate_storage_names(field, names) {
				return Some(err);
			}
		}

		None
	}
}

const fn default_true() -> bool {
	true
}

#[expect(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes field values by reference"
)]
const fn is_zero(value: &usize) -> bool {
	*value == 0
}

fn validate_optional_pinned(field: &str, image: Option<&str>) -> Option<String> {
	let image = image?;

	if !is_pinned_image(image) {
		return Some(format!(
			"{field} must be pinned by digest (`<image>@sha256:<64 lowercase hex>`)"
		));
	}

	None
}

fn validate_keys(
	deployment_keys: &[String],
	approvers: &[String],
	threshold: usize,
) -> Option<String> {
	if let Some(err) = validate_hex_key_list("deployment_keys", deployment_keys) {
		return Some(err);
	}

	if let Some(err) = validate_hex_key_list("approvers", approvers) {
		return Some(err);
	}

	if approvers.is_empty() && threshold > 0 {
		return Some("threshold requires at least one key in approvers".to_owned());
	}

	if !approvers.is_empty() && (threshold == 0 || threshold > approvers.len()) {
		return Some(format!(
			"threshold must be between 1 and {} (the number of approvers)",
			approvers.len()
		));
	}

	None
}

fn validate_hex_key_list(field: &str, keys: &[String]) -> Option<String> {
	let mut seen = BTreeSet::new();

	for key in keys {
		if !is_hex_len(key, 64) {
			return Some(format!(
				"{field} entries must be 64 hex characters (32-byte Ed25519 public key)"
			));
		}

		if !seen.insert(key.to_ascii_lowercase()) {
			return Some(format!("{field} contains a duplicate public key"));
		}
	}

	None
}

fn validate_transparency_log(log: &TransparencyLogConfig) -> Option<String> {
	if !is_canonical_https_origin(&log.origin) {
		return Some(format!(
			"transparency_log.origin `{}` must be a canonical https://host[:port] origin",
			log.origin
		));
	}

	if !is_hex_len(&log.public_key, 64) {
		return Some(
			"transparency_log.public_key must be 64 hex characters (Ed25519 public key)".to_owned(),
		);
	}

	None
}

fn validate_origins(field: &str, origins: &[String]) -> Option<String> {
	let mut seen = BTreeSet::new();

	for origin in origins {
		if !is_canonical_https_origin(origin) {
			return Some(format!(
				"{field} entry `{origin}` must be a canonical https://host[:port] origin"
			));
		}

		if !seen.insert(origin.as_str()) {
			return Some(format!("{field} contains duplicate origin `{origin}`"));
		}
	}

	None
}

fn validate_storage_names(field: &str, names: &[String]) -> Option<String> {
	let mut seen = BTreeSet::new();

	for name in names {
		if name.is_empty() || name.chars().any(char::is_control) || name.contains(';') {
			return Some(format!("{field} contains invalid identifier `{name}`"));
		}

		if !seen.insert(name.as_str()) {
			return Some(format!("{field} contains duplicate identifier `{name}`"));
		}
	}

	None
}

fn is_plain_name(value: &str, extra: &[u8]) -> bool {
	!value.is_empty()
		&& !value.starts_with('-')
		&& value
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

fn is_hex_len(value: &str, len: usize) -> bool {
	value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_lower_hex_len(value: &str, len: usize) -> bool {
	value.len() == len
		&& value
			.bytes()
			.all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_pinned_image(image: &str) -> bool {
	image.rsplit_once("@sha256:").is_some_and(|(name, digest)| {
		!name.is_empty()
			&& name
				.bytes()
				.all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
			&& is_lower_hex_len(digest, 64)
	})
}

fn is_github_repository(value: &str) -> bool {
	value
		.strip_prefix("https://github.com/")
		.and_then(|path| path.split_once('/'))
		.is_some_and(|(owner, repo)| {
			is_plain_name(owner, b"-")
				&& is_plain_name(repo, b"-_.")
				&& !matches!(repo, "." | "..")
				&& repo
					.rsplit_once('.')
					.is_none_or(|(_, ext)| !ext.eq_ignore_ascii_case("git"))
		})
}

fn is_canonical_https_origin(value: &str) -> bool {
	let Some(authority) = value.strip_prefix("https://") else {
		return false;
	};

	if authority.is_empty()
		|| authority.contains('/')
		|| authority.contains('?')
		|| authority.contains('#')
		|| authority.contains('@')
		|| authority.ends_with(":443")
	{
		return false;
	}

	let (host, port) = match authority.rsplit_once(':') {
		Some((h, p)) => (h, Some(p)),
		None => (authority, None),
	};

	if host.is_empty()
		|| !host
			.bytes()
			.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.'))
	{
		return false;
	}

	port.is_none_or(|p| p.parse::<u16>().is_ok_and(|n| n > 0 && n != 443))
}

fn is_env_var_name(name: &str) -> bool {
	!name.is_empty()
		&& name.bytes().enumerate().all(|(idx, byte)| {
			byte == b'_' || byte.is_ascii_uppercase() || (idx > 0 && byte.is_ascii_digit())
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn valid_verify_config_passes_validation() {
		let cfg = VerifyConfig {
			repository: Some("https://github.com/example/app".to_owned()),
			deployment: "production".to_owned(),
			origins: vec!["https://example.com".to_owned()],
			builder_image: Some(format!("docker.io/library/rust@sha256:{}", "a".repeat(64))),
			runtime_image: Some(format!("gcr.io/distroless/cc@sha256:{}", "b".repeat(64))),
			deployment_keys: vec!["1".repeat(64)],
			approvers: vec!["2".repeat(64), "3".repeat(64)],
			threshold: 2,
			transparency_log: Some(TransparencyLogConfig {
				origin: "https://tlog.leptoskit.dev".to_owned(),
				public_key: "4".repeat(64),
				required: true,
			}),
			capabilities: CapabilitiesConfig {
				tracking: TrackingPolicy::None,
				egress: vec!["https://api.stripe.com".to_owned()],
				cookies: vec!["session".to_owned()],
				local_storage: vec!["theme".to_owned()],
				secrets: BTreeMap::from([(
					"DATABASE_URL".to_owned(),
					"Primary Postgres connection".to_owned(),
				)]),
				sri: true,
				strict_csp: true,
				receipts: true,
			},
		};
		assert_eq!(cfg.problem(), None);
	}

	#[test]
	fn invalid_verify_fields_fail_closed() {
		let mut cfg = VerifyConfig {
			repository: Some("https://github.com/example/app.git".to_owned()),
			..VerifyConfig::default()
		};
		assert!(cfg.problem().is_some());

		cfg.repository = Some("https://github.com/example/app".to_owned());
		cfg.builder_image = Some("rust:latest".to_owned());
		assert!(cfg.problem().is_some());

		cfg.builder_image = None;
		cfg.origins = vec!["https://example.com:443".to_owned()];
		assert!(cfg.problem().is_some());

		cfg.origins = vec!["https://example.com".to_owned()];
		cfg.approvers = vec!["a".repeat(64)];
		cfg.threshold = 2;
		assert!(cfg.problem().is_some());

		cfg.threshold = 1;
		cfg.capabilities.tracking = TrackingPolicy::ThirdParty;
		assert!(cfg.problem().is_some());
	}
}
