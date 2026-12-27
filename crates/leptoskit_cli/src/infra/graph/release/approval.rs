//! Cryptographic quorum authorization for `--policy strict` graph releases.
//!
//! Strict mode requires independently pinned operator trust (`--approval-trust`
//! and `--approval-trust-sha256`) and a signed approval bundle (`--approval`
//! and `--approval-sha256`) committing to the exact manifest digest, host trust
//! digest, release version, repository, Git commit, and sorted selected units.
use std::collections::BTreeSet;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_codepush::ed25519_dalek::Signature;
use leptoskit_codepush::ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

const DOMAIN: &[u8] = b"leptoskit-graph-release-approval-v1\0";
const KIND: &str = "leptoskit-graph-release-approval";
const MAX_APPROVAL_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GraphApprovalTrust {
	pub format_version: u32,
	pub repository: String,
	pub publisher: String,
	pub approvers: Vec<String>,
	pub threshold: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GraphApprovalStatement {
	pub format_version: u32,
	pub kind: String,
	pub manifest_sha256: String,
	pub trust_sha256: String,
	pub version: String,
	pub repository: String,
	pub commit: String,
	pub units: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SignedGraphApproval {
	pub statement: String,
	pub public_key: String,
	pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GraphApprovalBundle {
	pub format_version: u32,
	pub approvals: Vec<SignedGraphApproval>,
}

/// Verified quorum authorization retained across preparation for TOCTOU recheck.
pub(super) struct VerifiedApproval {
	approval_bytes: Vec<u8>,
	trust_bytes: Vec<u8>,
	pub approval_sha256: String,
	pub approval_trust_sha256: String,
	pub commit: String,
	pub approvers_verified: usize,
}

fn parse_key(text: &str) -> Result<VerifyingKey> {
	let bytes: [u8; 32] = hex::decode(text)?
		.try_into()
		.map_err(|_| anyhow::anyhow!("invalid Ed25519 public key length"))?;
	Ok(VerifyingKey::from_bytes(&bytes)?)
}

fn domain_message(statement: &str) -> Vec<u8> {
	[DOMAIN, statement.as_bytes()].concat()
}

fn valid_commit(commit: &str) -> bool {
	commit.len() == 40
		&& commit
			.bytes()
			.all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn parse_trust(bytes: &[u8]) -> Result<(GraphApprovalTrust, Vec<VerifyingKey>)> {
	let trust: GraphApprovalTrust = serde_json::from_slice(bytes)?;
	ensure!(
		trust.format_version == 1,
		"unsupported graph approval trust format_version"
	);
	ensure!(
		!trust.repository.trim().is_empty(),
		"graph approval trust requires a non-empty repository"
	);
	let publisher = parse_key(&trust.publisher)?;
	let approvers = trust
		.approvers
		.iter()
		.map(|value| parse_key(value))
		.collect::<Result<Vec<_>>>()?;
	let unique: BTreeSet<_> = approvers.iter().map(VerifyingKey::to_bytes).collect();
	ensure!(
		unique.len() == approvers.len(),
		"duplicate graph approver key aliases"
	);
	ensure!(
		!approvers.contains(&publisher),
		"publisher cannot be an independent graph approver"
	);

	ensure!(
		trust.threshold > 0 && trust.threshold <= unique.len(),
		"invalid graph approval threshold"
	);
	Ok((trust, approvers))
}

/// Verifies independently pinned strict-mode graph approvals against the
/// checked manifest digest, host trust digest, release version, and selected
/// units.
pub(super) fn verify_strict(args: &super::Args, inventory: &Value) -> Result<VerifiedApproval> {
	let approval_path = args
		.approval
		.as_deref()
		.context("strict graph release policy requires --approval and --approval-sha256")?;
	let approval_pin = args
		.approval_sha256
		.as_deref()
		.context("strict graph release policy requires --approval and --approval-sha256")?;
	let trust_path = args.approval_trust.as_deref().context(
		"strict graph release policy requires --approval-trust and --approval-trust-sha256",
	)?;
	let trust_pin = args.approval_trust_sha256.as_deref().context(
		"strict graph release policy requires --approval-trust and --approval-trust-sha256",
	)?;

	let approval_bytes = super::pinned(approval_path, approval_pin, MAX_APPROVAL_BYTES)?;
	let trust_bytes = super::pinned(trust_path, trust_pin, MAX_APPROVAL_BYTES)?;
	let (commit, approvers_verified) = verify_bytes(
		&approval_bytes,
		&trust_bytes,
		&args.sha256,
		&args.trust_sha256,
		&args.version,
		inventory,
	)?;

	Ok(VerifiedApproval {
		approval_bytes,
		trust_bytes,
		approval_sha256: approval_pin.to_owned(),
		approval_trust_sha256: trust_pin.to_owned(),
		commit,
		approvers_verified,
	})
}

/// Re-reads and re-pins the approval inputs immediately before activation so no
/// input can change between preparation and promotion.
pub(super) fn recheck_strict(args: &super::Args, verified: &VerifiedApproval) -> Result<()> {
	let approval_path = args
		.approval
		.as_deref()
		.context("strict approval path missing")?;
	let trust_path = args
		.approval_trust
		.as_deref()
		.context("strict approval trust path missing")?;
	let current_approval =
		super::pinned(approval_path, &verified.approval_sha256, MAX_APPROVAL_BYTES)?;
	let current_trust = super::pinned(
		trust_path,
		&verified.approval_trust_sha256,
		MAX_APPROVAL_BYTES,
	)?;
	ensure!(
		current_approval == verified.approval_bytes && current_trust == verified.trust_bytes,
		"strict approval inputs changed during preparation; candidates remain inactive"
	);
	Ok(())
}

fn verify_bytes(
	approval_bytes: &[u8],
	trust_bytes: &[u8],
	manifest_sha256: &str,
	trust_sha256: &str,
	version: &str,
	inventory: &Value,
) -> Result<(String, usize)> {
	let (trust, approvers) = parse_trust(trust_bytes)?;
	let bundle: GraphApprovalBundle = serde_json::from_slice(approval_bytes)?;
	ensure!(
		bundle.format_version == 1,
		"unsupported graph approval bundle format_version"
	);

	let mut expected_units: Vec<String> = inventory
		.as_object()
		.context("release inventory missing")?
		.keys()
		.cloned()
		.collect();
	expected_units.sort();

	let mut counted = BTreeSet::new();
	let mut agreed_commit: Option<String> = None;

	for approval in &bundle.approvals {
		let signer = parse_key(&approval.public_key)?;

		if !approvers.contains(&signer) {
			continue;
		}

		let sig_bytes: [u8; 64] = hex::decode(&approval.signature)?
			.try_into()
			.map_err(|_| anyhow::anyhow!("invalid graph approval signature length"))?;
		signer.verify_strict(
			&domain_message(&approval.statement),
			&Signature::from_bytes(&sig_bytes),
		)?;
		let statement: GraphApprovalStatement = serde_json::from_str(&approval.statement)?;
		ensure!(
			statement.format_version == 1 && statement.kind == KIND,
			"unsupported graph approval statement kind or version"
		);
		ensure!(
			statement.repository == trust.repository,
			"graph approval repository differs from operator trust"
		);

		ensure!(
			valid_commit(&statement.commit),
			"graph approval commit must be a 40-character lowercase hex SHA-1"
		);
		ensure!(
			statement.manifest_sha256 == manifest_sha256,
			"graph approval manifest digest differs from checked bundle"
		);
		ensure!(
			statement.trust_sha256 == trust_sha256,
			"graph approval host trust digest differs"
		);
		ensure!(
			statement.version == version,
			"graph approval version differs from requested release"
		);
		let mut statement_units = statement.units.clone();
		statement_units.sort();
		statement_units.dedup();
		ensure!(
			statement_units == expected_units,
			"graph approval unit selection differs from requested units"
		);

		match &agreed_commit {
			Some(existing) => ensure!(
				*existing == statement.commit,
				"conflicting commit commitments across graph approvals"
			),
			None => agreed_commit = Some(statement.commit),
		}

		counted.insert(signer.to_bytes());
	}

	ensure!(
		counted.len() >= trust.threshold,
		"independent graph approval threshold not met ({} of {} verified)",
		counted.len(),
		trust.threshold
	);
	let commit = agreed_commit.context("no verified graph approval commit")?;
	Ok((commit, counted.len()))
}

#[cfg(test)]
mod tests {
	use leptoskit_codepush::ed25519_dalek::Signer as _;
	use leptoskit_codepush::ed25519_dalek::SigningKey;
	use serde_json::json;

	use super::*;

	fn key(seed: u8) -> SigningKey {
		SigningKey::from_bytes(&[seed; 32])
	}

	fn sign_statement(
		statement: &GraphApprovalStatement,
		signer: &SigningKey,
	) -> SignedGraphApproval {
		let encoded = serde_json::to_string(statement).unwrap();
		SignedGraphApproval {
			signature: hex::encode(signer.sign(&domain_message(&encoded)).to_bytes()),
			public_key: hex::encode(signer.verifying_key().as_bytes()),
			statement: encoded,
		}
	}

	fn base_statement() -> GraphApprovalStatement {
		GraphApprovalStatement {
			format_version: 1,
			kind: KIND.to_owned(),
			manifest_sha256: "a".repeat(64),
			trust_sha256: "b".repeat(64),
			version: "v2026_12_06".to_owned(),
			repository: "https://github.com/example/app".to_owned(),
			commit: "c".repeat(40),
			units: vec!["frontends.web".to_owned(), "services.api".to_owned()],
		}
	}

	#[test]
	fn strict_quorum_approvals_verify_and_reject_tampering() {
		let publisher = key(1);
		let reviewer_a = key(2);
		let reviewer_b = key(3);
		let outsider = key(4);

		let trust = GraphApprovalTrust {
			format_version: 1,
			repository: "https://github.com/example/app".to_owned(),
			publisher: hex::encode(publisher.verifying_key().as_bytes()),
			approvers: vec![
				hex::encode(reviewer_a.verifying_key().as_bytes()),
				hex::encode(reviewer_b.verifying_key().as_bytes()),
			],
			threshold: 2,
		};
		let trust_bytes = serde_json::to_vec(&trust).unwrap();
		let inventory = json!({"frontends.web": {}, "services.api": {}});
		let statement = base_statement();

		// Valid 2-of-2 quorum succeeds (even with an extra untrusted signature ignored).
		let valid_bundle = serde_json::to_vec(&GraphApprovalBundle {
			format_version: 1,
			approvals: vec![
				sign_statement(&statement, &outsider),
				sign_statement(&statement, &reviewer_a),
				sign_statement(&statement, &reviewer_b),
			],
		})
		.unwrap();
		let (commit, count) = verify_bytes(
			&valid_bundle,
			&trust_bytes,
			&statement.manifest_sha256,
			&statement.trust_sha256,
			&statement.version,
			&inventory,
		)
		.unwrap();
		assert_eq!(commit, statement.commit);
		assert_eq!(count, 2);

		// Duplicate signer (even uppercase hex alias) cannot satisfy threshold 2.
		let mut dup_approval = sign_statement(&statement, &reviewer_a);
		dup_approval.public_key = dup_approval.public_key.to_ascii_uppercase();
		let dup_bundle = serde_json::to_vec(&GraphApprovalBundle {
			format_version: 1,
			approvals: vec![sign_statement(&statement, &reviewer_a), dup_approval],
		})
		.unwrap();
		assert!(
			verify_bytes(
				&dup_bundle,
				&trust_bytes,
				&statement.manifest_sha256,
				&statement.trust_sha256,
				&statement.version,
				&inventory,
			)
			.is_err()
		);

		// Publisher listed as approver is rejected.
		let mut bad_trust = trust.clone();
		bad_trust
			.approvers
			.push(hex::encode(publisher.verifying_key().as_bytes()));
		assert!(parse_trust(&serde_json::to_vec(&bad_trust).unwrap()).is_err());

		// Wrong manifest digest, trust digest, version, or unit selection fails.
		assert!(
			verify_bytes(
				&valid_bundle,
				&trust_bytes,
				&"f".repeat(64),
				&statement.trust_sha256,
				&statement.version,
				&inventory,
			)
			.is_err()
		);
		assert!(
			verify_bytes(
				&valid_bundle,
				&trust_bytes,
				&statement.manifest_sha256,
				&statement.trust_sha256,
				"v2",
				&inventory,
			)
			.is_err()
		);
		assert!(
			verify_bytes(
				&valid_bundle,
				&trust_bytes,
				&statement.manifest_sha256,
				&statement.trust_sha256,
				&statement.version,
				&json!({"frontends.web": {}}),
			)
			.is_err()
		);

		// Conflicting commits across reviewers are rejected.
		let mut other_commit = statement.clone();
		other_commit.commit = "d".repeat(40);
		let split_bundle = serde_json::to_vec(&GraphApprovalBundle {
			format_version: 1,
			approvals: vec![
				sign_statement(&statement, &reviewer_a),
				sign_statement(&other_commit, &reviewer_b),
			],
		})
		.unwrap();
		assert!(
			verify_bytes(
				&split_bundle,
				&trust_bytes,
				&statement.manifest_sha256,
				&statement.trust_sha256,
				&statement.version,
				&inventory,
			)
			.is_err()
		);
	}
}
