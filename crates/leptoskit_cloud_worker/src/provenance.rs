//! Signed in-toto SLSA v1 provenance and deterministic web-asset root
//! generation for verified `LeptosKit` Cloud build workers.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::DateTime;
use chrono::Utc;
use ed25519_dalek::SigningKey;
use leptoskit_cloud::archive::Digest;
use leptoskit_cloud::verify::CloudVerificationMode;
use leptoskit_cloud::verify::SLSA_PROVENANCE_PAYLOAD_TYPE;
use leptoskit_cloud::verify::VerificationBundle;
use leptoskit_cloud::verify::sha256_prefixed;
use leptoskit_cloud::workers::WebAssets;
use leptoskit_codepush::verify::DsseEnvelope;
use leptoskit_codepush::verify::sign_dsse;
use serde::Deserialize;
use serde::Serialize;

use crate::command::BuildRequest;

/// in-toto Statement v1 schema identifier.
pub const IN_TOTO_STATEMENT_TYPE: &str = "https://in-toto.io/Statement/v1";

/// SLSA Provenance v1 predicate type URI.
pub const SLSA_PROVENANCE_V1_PREDICATE: &str = "https://slsa.dev/provenance/v1";

/// `LeptosKit` Cloud verified container build type URI.
pub const LEPTOSKIT_CLOUD_BUILD_TYPE: &str =
	"https://leptoskit.dev/cloud/verified-container-build/v1";

/// Default builder identity URI when none is explicitly configured.
pub const DEFAULT_BUILDER_ID: &str = "https://leptoskit.dev/cloud/builder/v1";

/// One subject artifact recorded in an in-toto Statement v1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InTotoSubject {
	/// Artifact name (for example the OCI image repository or asset manifest path).
	pub name: String,
	/// Digest map (`{"sha256": "<64 lowercase hex>"}`).
	pub digest: BTreeMap<String, String>,
}

/// Build definition section of a SLSA Provenance v1 predicate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlsaBuildDefinition {
	/// URI identifying the build recipe / process.
	pub build_type: String,
	/// External parameters supplied to the build worker.
	pub external_parameters: SlsaExternalParameters,
	/// Resolved input artifacts (source archive digest, etc.).
	pub resolved_dependencies: Vec<SlsaResourceDescriptor>,
}

/// External parameters bound into the SLSA v1 build definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlsaExternalParameters {
	/// Organisation slug.
	pub organization: String,
	/// Project slug.
	pub project: String,
	/// Environment slug.
	pub environment: String,
	/// Deployment number within the environment.
	pub deployment: u64,
	/// Rust toolchain requested.
	pub toolchain: String,
	/// Build targets (`server`, `web`, etc.).
	pub targets: Vec<String>,
	/// Whether verified double-build reproducibility was confirmed.
	pub reproducible_double_build: bool,
}

/// One resolved input dependency in SLSA Provenance v1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlsaResourceDescriptor {
	/// Logical URI identifying the dependency.
	pub uri: String,
	/// Digest map (`{"sha256": "<64 lowercase hex>"}`).
	pub digest: BTreeMap<String, String>,
}

/// Builder metadata block inside SLSA v1 `runDetails`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlsaBuilder {
	/// Builder URI.
	pub id: String,
}

/// Timing and invocation metadata inside SLSA v1 `runDetails`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlsaBuildMetadata {
	/// Deterministic invocation identifier.
	pub invocation_id: String,
	/// RFC 3339 build start timestamp.
	pub started_on: String,
	/// RFC 3339 build completion timestamp.
	pub finished_on: String,
}

/// `runDetails` block of SLSA Provenance v1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlsaRunDetails {
	/// Builder identity.
	pub builder: SlsaBuilder,
	/// Invocation timing metadata.
	pub metadata: SlsaBuildMetadata,
}

/// SLSA Provenance v1 predicate payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlsaProvenancePredicate {
	/// Build inputs and recipe identifier.
	pub build_definition: SlsaBuildDefinition,
	/// Builder identity and execution timestamps.
	pub run_details: SlsaRunDetails,
}

/// Complete in-toto Statement v1 carrying a SLSA Provenance v1 predicate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlsaProvenanceV1 {
	/// Always [`IN_TOTO_STATEMENT_TYPE`].
	#[serde(rename = "_type")]
	pub statement_type: String,
	/// Built artifact subjects (OCI image and optional static web asset manifest).
	pub subject: Vec<InTotoSubject>,
	/// Always [`SLSA_PROVENANCE_V1_PREDICATE`].
	pub predicate_type: String,
	/// SLSA v1 predicate.
	pub predicate: SlsaProvenancePredicate,
}

/// Extracts the deterministic `sha256:<64 hex>` root digest for offloaded static
/// web assets, if present and well-formed.
#[must_use]
pub fn web_assets_root_sha256(web_assets: Option<&WebAssets>) -> Option<String> {
	let Some(WebAssets::Offloaded(info)) = web_assets else {
		return None;
	};
	let raw = info.manifest_digest.trim();
	let normalized = if raw.starts_with("sha256:") {
		raw.to_ascii_lowercase()
	} else {
		format!("sha256:{}", raw.to_ascii_lowercase())
	};

	let hex_part = normalized.strip_prefix("sha256:")?;

	(hex_part.len() == 64
		&& hex_part
			.bytes()
			.all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
	.then_some(normalized)
}

/// Signs a [`SlsaProvenanceV1`] in-toto Statement into a DSSE envelope and
/// returns `(envelope, canonical_json, sha256_prefixed)`.
///
/// # Errors
///
/// Returns an error if serialization fails.
pub fn sign_slsa_provenance(
	statement: &SlsaProvenanceV1,
	signing_key: &SigningKey,
) -> Result<(DsseEnvelope, String, String), String> {
	let payload = serde_json::to_vec(statement)
		.map_err(|err| format!("failed to serialize SLSA v1 statement: {err}"))?;
	let envelope = sign_dsse(SLSA_PROVENANCE_PAYLOAD_TYPE, &payload, signing_key);
	let json = serde_json::to_string(&envelope)
		.map_err(|err| format!("failed to serialize SLSA DSSE envelope: {err}"))?;
	let digest = sha256_prefixed(json.as_bytes());
	Ok((envelope, json, digest))
}

/// Builds a complete signed [`VerificationBundle`] for a finished container
/// build so the control plane and edge witness can verify and anchor it.
///
/// # Errors
///
/// Returns an error if serialization or bundle self-validation fails.
#[allow(clippy::too_many_arguments)]
pub fn build_verification_bundle(
	request: &BuildRequest,
	image_digest: &Digest,
	web_assets: Option<&WebAssets>,
	mode: CloudVerificationMode,
	reproducible_double_build: bool,
	builder_id: &str,
	started_on: DateTime<Utc>,
	finished_on: DateTime<Utc>,
	signing_key: &SigningKey,
) -> Result<VerificationBundle, String> {
	let source_archive_sha256 = request.digest.to_string();
	let image_digest_str = image_digest.to_string();
	let image_hex = image_digest_str
		.strip_prefix("sha256:")
		.unwrap_or(&image_digest_str)
		.to_owned();
	let source_hex = source_archive_sha256
		.strip_prefix("sha256:")
		.unwrap_or(&source_archive_sha256)
		.to_owned();
	let web_assets_root = web_assets_root_sha256(web_assets);

	let mut subjects = vec![InTotoSubject {
		name: request.image_repository.clone(),
		digest: BTreeMap::from([("sha256".to_owned(), image_hex)]),
	}];

	if let Some(root) = &web_assets_root
		&& let Some(root_hex) = root.strip_prefix("sha256:")
	{
		subjects.push(InTotoSubject {
			name: "web-assets/manifest.json".to_owned(),
			digest: BTreeMap::from([("sha256".to_owned(), root_hex.to_owned())]),
		});
	}

	let statement = SlsaProvenanceV1 {
		statement_type: IN_TOTO_STATEMENT_TYPE.to_owned(),
		subject: subjects,
		predicate_type: SLSA_PROVENANCE_V1_PREDICATE.to_owned(),
		predicate: SlsaProvenancePredicate {
			build_definition: SlsaBuildDefinition {
				build_type: LEPTOSKIT_CLOUD_BUILD_TYPE.to_owned(),
				external_parameters: SlsaExternalParameters {
					organization: request.deployment.organization.clone(),
					project: request.deployment.project.clone(),
					environment: request.deployment.environment.clone(),
					deployment: request.deployment.number,
					toolchain: request.toolchain.clone(),
					targets: request.targets.clone(),
					reproducible_double_build,
				},
				resolved_dependencies: vec![SlsaResourceDescriptor {
					uri: format!(
						"leptoskit-source://{}/{}/{}/d-{}",
						request.deployment.organization,
						request.deployment.project,
						request.deployment.environment,
						request.deployment.number
					),
					digest: BTreeMap::from([("sha256".to_owned(), source_hex)]),
				}],
			},
			run_details: SlsaRunDetails {
				builder: SlsaBuilder {
					id: builder_id.to_owned(),
				},
				metadata: SlsaBuildMetadata {
					invocation_id: format!(
						"{}/{}/{}/d-{}",
						request.deployment.organization,
						request.deployment.project,
						request.deployment.environment,
						request.deployment.number
					),
					started_on: started_on.to_rfc3339(),
					finished_on: finished_on.to_rfc3339(),
				},
			},
		},
	};

	let (_envelope, provenance_dsse_json, provenance_sha256) =
		sign_slsa_provenance(&statement, signing_key)?;
	let bundle = VerificationBundle {
		mode,
		source_archive_sha256,
		image_digest: image_digest_str,
		web_assets_root_sha256: web_assets_root,
		provenance_dsse_json,
		provenance_sha256,
		witness_key_id: hex::encode(signing_key.verifying_key().as_bytes()),
		reproducible_double_build,
	};
	bundle
		.validate()
		.map_err(|err| format!("generated verification bundle failed validation: {err}"))?;
	Ok(bundle)
}

/// Loads a 32-byte Ed25519 signing key from `path` (accepting 64 hex chars or
/// raw 32 bytes).
///
/// # Errors
///
/// Returns an error if the file cannot be read or does not hold a valid 32-byte
/// Ed25519 signing key.
pub fn load_witness_signing_key(path: &Path) -> Result<SigningKey, String> {
	let raw = std::fs::read(path).map_err(|err| {
		format!(
			"couldn't read builder witness signing key `{}`: {err}",
			path.display()
		)
	})?;

	if raw.len() == 32 {
		let bytes: [u8; 32] = raw
			.try_into()
			.map_err(|_| "witness key must be 32 bytes".to_owned())?;

		return Ok(SigningKey::from_bytes(&bytes));
	}

	let text = std::str::from_utf8(&raw)
		.map_err(|_| "witness key file must be 32 raw bytes or 64 hex characters".to_owned())?
		.trim();
	let decoded = hex::decode(text)
		.map_err(|_| "witness key file is neither 32 raw bytes nor valid hex".to_owned())?;
	let bytes: [u8; 32] = decoded
		.try_into()
		.map_err(|_| "hex-encoded witness key must decode to 32 bytes".to_owned())?;
	Ok(SigningKey::from_bytes(&bytes))
}

#[cfg(test)]
mod tests {
	use leptoskit_cloud::deployments::AppFacts;
	use leptoskit_cloud::workers::DeploymentRef;
	use leptoskit_cloud::workers::OffloadedWebAssets;
	use leptoskit_codepush::verify::verify_dsse;

	use super::*;

	fn sample_request() -> BuildRequest {
		BuildRequest {
			deployment: DeploymentRef {
				organization: "acme".to_owned(),
				project: "notes".to_owned(),
				environment: "production".to_owned(),
				number: 7,
			},
			tenant: None,
			digest: Digest::parse(&format!("sha256:{}", "a".repeat(64))).unwrap(),
			toolchain: "1.85.0".to_owned(),
			targets: vec!["server".to_owned(), "web".to_owned()],
			image_repository: "registry.example.com/acme/notes".to_owned(),
			image_layout: None,
			app: AppFacts::default(),
		}
	}

	#[test]
	fn build_verification_bundle_signs_verifiable_slsa_v1_provenance() {
		let key = SigningKey::from_bytes(&[42; 32]);
		let req = sample_request();
		let image_digest = Digest::parse(&format!("sha256:{}", "b".repeat(64))).unwrap();
		let web_assets = WebAssets::Offloaded(Box::new(OffloadedWebAssets {
			prefix: "/pkg".to_owned(),
			manifest_digest: format!("sha256:{}", "c".repeat(64)),
			file_count: 4,
			total_bytes: 12_345,
			location: Some("s3://assets/notes".to_owned()),
		}));
		let t0 = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
		let t1 = DateTime::from_timestamp(1_700_000_060, 0).unwrap();

		let bundle = build_verification_bundle(
			&req,
			&image_digest,
			Some(&web_assets),
			CloudVerificationMode::Witnessed,
			true,
			DEFAULT_BUILDER_ID,
			t0,
			t1,
			&key,
		)
		.expect("signed bundle");

		assert_eq!(bundle.image_digest, image_digest.to_string());
		assert_eq!(
			bundle.web_assets_root_sha256.as_deref(),
			Some(format!("sha256:{}", "c".repeat(64)).as_str())
		);
		assert!(bundle.reproducible_double_build);

		let verified = verify_dsse(
			bundle.provenance_dsse_json.as_bytes(),
			SLSA_PROVENANCE_PAYLOAD_TYPE,
			&[key.verifying_key()],
		)
		.expect("DSSE signature verifies");
		let parsed: SlsaProvenanceV1 = serde_json::from_slice(&verified.payload).unwrap();
		assert_eq!(parsed.statement_type, IN_TOTO_STATEMENT_TYPE);
		assert_eq!(parsed.predicate_type, SLSA_PROVENANCE_V1_PREDICATE);
		assert_eq!(parsed.subject.len(), 2);
		assert_eq!(parsed.subject[0].name, "registry.example.com/acme/notes");
		assert_eq!(parsed.subject[0].digest["sha256"], "b".repeat(64));
		assert_eq!(parsed.subject[1].digest["sha256"], "c".repeat(64));

		assert_eq!(
			parsed
				.predicate
				.build_definition
				.external_parameters
				.deployment,
			7
		);

		// Deterministic output for identical inputs
		let bundle2 = build_verification_bundle(
			&req,
			&image_digest,
			Some(&web_assets),
			CloudVerificationMode::Witnessed,
			true,
			DEFAULT_BUILDER_ID,
			t0,
			t1,
			&key,
		)
		.expect("second bundle");
		assert_eq!(bundle, bundle2);
	}

	#[test]
	fn load_witness_signing_key_accepts_hex_and_raw_and_rejects_bad_files() {
		let dir = tempfile::tempdir().unwrap();
		let expected = SigningKey::from_bytes(&[7; 32]);

		let hex_path = dir.path().join("key.hex");
		std::fs::write(&hex_path, format!("{}\n", hex::encode([7_u8; 32]))).unwrap();
		assert_eq!(
			load_witness_signing_key(&hex_path).unwrap().verifying_key(),
			expected.verifying_key()
		);

		let raw_path = dir.path().join("key.raw");
		std::fs::write(&raw_path, [7_u8; 32]).unwrap();
		assert_eq!(
			load_witness_signing_key(&raw_path).unwrap().verifying_key(),
			expected.verifying_key()
		);

		let bad_path = dir.path().join("bad.key");
		std::fs::write(&bad_path, "not-a-valid-key").unwrap();
		assert!(load_witness_signing_key(&bad_path).is_err());
	}
}
