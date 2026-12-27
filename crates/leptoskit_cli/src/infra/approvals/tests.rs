use super::*;
const SHA256_HEX_LENGTH: usize = 64;
const COMMIT_HEX_LENGTH: usize = 40;
const NOW: u64 = 1_800_000_000;
fn signing(seed: u8) -> SigningKey {
	SigningKey::from_bytes(&[seed; 32])
}
fn fixture() -> (Evidence, Descriptor, Trust) {
	fixture_for(false)
}
fn fixture_for(website: bool) -> (Evidence, Descriptor, Trust) {
	fixture_contract(website, None)
}
fn fixture_contract(
	website: bool,
	contract: Option<serde_json::Value>,
) -> (Evidence, Descriptor, Trust) {
	let mut value = serde_json::json!({
		"format_version": 1, "kind": "leptoskit-verified-backend-image",
		"inventory_sha256": "a".repeat(SHA256_HEX_LENGTH),
		"recipe": {"repository": "https://github.com/example/backend", "commit": "a".repeat(COMMIT_HEX_LENGTH),
			"builder_image": format!("builder@sha256:{}", "a".repeat(SHA256_HEX_LENGTH)),
			"target": "aarch64-unknown-linux-musl", "package": "backend", "binary": "backend",
			"features": [], "no_default_features": false, "rustflags": []},
		"executable_sha256": "b".repeat(SHA256_HEX_LENGTH), "executable_mode": 493,
		"migrations": &"a".repeat(SHA256_HEX_LENGTH),
		"runtime_image": format!("runtime@sha256:{}", "a".repeat(SHA256_HEX_LENGTH)),
		"runtime_config_sha256": "c".repeat(SHA256_HEX_LENGTH),
		"engine_image_id": format!("sha256:{}", "d".repeat(SHA256_HEX_LENGTH)),
		"image_config_sha256": "e".repeat(SHA256_HEX_LENGTH), "platform": "linux/arm64",
		"assets": "not_applicable", "services": "unsupported",
		"rpc_contract": {"state": "not_applicable", "declaration": "operator_declares_no_rpc"},
		"native_guest_compatibility": "not_applicable", "runtime_attestation": "absent"
	});

	if website {
		value["format_version"] = serde_json::json!(2);
		value["recipe"]["target"] = serde_json::json!("aarch64-unknown-linux-gnu");
		value["recipe"]["website"] = serde_json::json!({"profile":"leptoskit-web-v1", "config_sha256":"a".repeat(64), "toolchain_sha256":"b".repeat(64), "output_name":"site"});
		value["assets"] = serde_json::json!({"reproduced": {"profile":"leptoskit-web-v1", "toolchain_sha256":"b".repeat(64), "entries": {
			"pkg": {"kind":"directory","mode":493},
			"pkg/site.js": {"kind":"file","mode":420,"size":1,"sha256":"c".repeat(64)},
			"pkg/site_bg.wasm": {"kind":"file","mode":420,"size":1,"sha256":"d".repeat(64)}
		}}});
	}

	if let Some(contract) = contract {
		value["format_version"] = serde_json::json!(3);

		value["rpc_contract"] = contract;
	}

	signed_fixture(serde_json::from_value(value).unwrap())
}

fn signed_fixture(descriptor: Descriptor) -> (Evidence, Descriptor, Trust) {
	let bytes = serde_json::to_string_pretty(&descriptor).unwrap();
	let policy = serde_json::json!({
"format_version":2,"kind":"leptoskit-deployment-policy","repository":descriptor.recipe.repository,
"deployment":"production","origins":["https://example.com"],"sequence":5,"issued_at":NOW-60,"expires_at":NOW+60,
"releases":[{"commit":descriptor.recipe.commit,"inventory_sha256":descriptor.inventory_sha256,"executable_sha256":descriptor.executable_sha256,
"backend":{"descriptor_sha256":hash(bytes.as_bytes()),"engine_image_id":descriptor.engine_image_id}}]});
	let envelope = deployment::sign(&serde_json::to_vec(&policy).unwrap(), &signing(3)).unwrap();
	let evidence = Evidence {
		format_version: 1,
		approvals: vec![
			sign(bytes.as_bytes(), &signing(1)).unwrap(),
			sign(bytes.as_bytes(), &signing(2)).unwrap(),
		],
		descriptor: bytes,
		deployment_policy: serde_json::to_string(&envelope).unwrap(),
	};
	let trust = Trust {
		configuration: Configuration {
			format_version: 1,
			repository: descriptor.recipe.repository.clone(),
			deployment: "production".into(),
			publisher: hex::encode(signing(4).verifying_key().as_bytes()),
			approvers: vec![],
			threshold: 2,
			deployment_keys: vec![],
			rpc_contracts: vec![],
		},
		approvers: vec![signing(1).verifying_key(), signing(2).verifying_key()],
		deployment_keys: vec![signing(3).verifying_key()],
	};
	(evidence, descriptor, trust)
}
fn check(
	evidence: &Evidence,
	descriptor: &Descriptor,
	trust: &Trust,
) -> Result<deployment::Verified> {
	verify(evidence, descriptor, trust, "https://example.com", NOW)
}
#[test]
fn independent_approvals_and_exact_policy_pass() {
	let (evidence, descriptor, trust) = fixture();
	check(&evidence, &descriptor, &trust).unwrap();
	evidence
		.check_pin(&hash(evidence.descriptor.as_bytes()))
		.unwrap();
	assert!(
		evidence
			.check_pin(&hash(format!("{} ", evidence.descriptor).as_bytes()))
			.is_err()
	);
}

fn window_fixture(website: bool) -> (Evidence, Descriptor, Trust) {
	let (_, descriptor, _) = fixture_for(website);
	let mut value = serde_json::to_value(descriptor).unwrap();
	let (window, fingerprint) = super::super::schema_window_fixture::evidence();
	value["format_version"] = serde_json::json!(4);
	value["schema_window"] = window;
	value["migrations"] = serde_json::json!(fingerprint);
	signed_fixture(serde_json::from_value(value).unwrap())
}

#[test]
fn backend_and_website_windows_require_exact_descriptor_approval_and_policy() {
	for website in [false, true] {
		let (evidence, descriptor, trust) = window_fixture(website);
		check(&evidence, &descriptor, &trust).unwrap();

		for field in ["window", "contract"] {
			let mut value = serde_json::to_value(&descriptor).unwrap();
			let text = format!("{}\n", value["schema_window"][field].as_str().unwrap());
			value["schema_window"][format!("{field}_sha256")] =
				serde_json::json!(hash(text.as_bytes()));

			value["schema_window"][field] = serde_json::json!(text);
			let replacement: Descriptor = serde_json::from_value(value).unwrap();
			// These are valid, semantically identical inputs with different
			// exact bytes. Internal digest checks cannot replace authorization.
			replacement.validate().unwrap();
			let mut changed = evidence.clone();
			changed.descriptor = serde_json::to_string_pretty(&replacement).unwrap();
			assert!(
				check(&changed, &replacement, &trust)
					.unwrap_err()
					.to_string()
					.contains("approval descriptor digest differs")
			);
			changed.approvals = vec![
				sign(changed.descriptor.as_bytes(), &signing(1)).unwrap(),
				sign(changed.descriptor.as_bytes(), &signing(2)).unwrap(),
			];
			assert!(
				check(&changed, &replacement, &trust)
					.unwrap_err()
					.to_string()
					.contains("policy lacks exact backend descriptor/image authorization")
			);

			let (approved, replacement, trust) = signed_fixture(replacement);
			check(&approved, &replacement, &trust).unwrap();
		}
	}
}

#[test]
fn window_history_cannot_downgrade_or_discard_approved_evidence() {
	for website in [false, true] {
		let (evidence, descriptor, trust) = window_fixture(website);
		let mut value = serde_json::to_value(&descriptor).unwrap();

		value["format_version"] = serde_json::json!(if website { 2 } else { 1 });
		let downgraded: Descriptor = serde_json::from_value(value.clone()).unwrap();
		assert!(downgraded.validate().is_err());
		value["schema_window"] = serde_json::Value::Null;
		let stripped: Descriptor = serde_json::from_value(value).unwrap();

		stripped.validate().unwrap();
		let mut changed = evidence;
		changed.descriptor = serde_json::to_string_pretty(&stripped).unwrap();
		assert!(check(&changed, &stripped, &trust).is_err());
		let mut invalid = serde_json::to_value(descriptor).unwrap();
		invalid["schema_window"] = serde_json::Value::Null;
		let invalid: Descriptor = serde_json::from_value(invalid).unwrap();
		assert!(invalid.validate().is_err());
	}
}

fn rpc_fixture(website: bool) -> (Evidence, Descriptor, Trust) {
	let specification = leptoskit_rpc_codegen::ApiSpec::empty("Published", "1")
		.to_json()
		.unwrap();
	let pin = hash(specification.as_bytes());
	let contract = serde_json::json!({"state":"exported", "sha256":pin,
		"compatibility":{"checked":{"algorithm":"leptoskit-rpc-structural-v1", "specification":specification,
		"baselines":[{"sha256":pin, "specification":specification}]}}});
	let (evidence, descriptor, mut trust) = fixture_contract(website, Some(contract));
	trust.configuration.format_version = 2;
	trust.configuration.rpc_contracts = vec![pin];
	(evidence, descriptor, trust)
}

#[test]
fn signed_backend_and_website_contracts_satisfy_only_the_operator_window() {
	for website in [false, true] {
		let (evidence, descriptor, mut trust) = rpc_fixture(website);
		check(&evidence, &descriptor, &trust).unwrap();
		trust.configuration.rpc_contracts = vec!["f".repeat(64)];
		assert!(check(&evidence, &descriptor, &trust).is_err());
	}
}

#[test]
fn legacy_approval_cannot_bypass_a_new_operator_contract_requirement() {
	let (evidence, descriptor, mut trust) = fixture();
	trust.configuration.format_version = 2;
	trust.configuration.rpc_contracts = vec!["f".repeat(64)];
	assert!(check(&evidence, &descriptor, &trust).is_err());
}

#[test]
fn replacing_a_valid_checked_baseline_requires_new_approval() {
	let (mut evidence, descriptor, mut trust) = rpc_fixture(false);
	let mut value = serde_json::to_value(descriptor).unwrap();
	let baseline = &mut value["rpc_contract"]["compatibility"]["checked"]["baselines"][0];
	let specification = format!("{} ", baseline["specification"].as_str().unwrap());
	let pin = hash(specification.as_bytes());
	baseline["specification"] = serde_json::json!(specification);
	baseline["sha256"] = serde_json::json!(pin);
	let replacement: Descriptor = serde_json::from_value(value).unwrap();

	replacement.validate().unwrap();
	// Even a newly allowed, structurally identical baseline is different
	// approved evidence. Keep the old signatures to prove this binding.
	trust.configuration.rpc_contracts = vec![pin];
	evidence.descriptor = serde_json::to_string_pretty(&replacement).unwrap();
	let error = check(&evidence, &replacement, &trust).unwrap_err();
	assert!(
		error
			.to_string()
			.contains("approval descriptor digest differs")
	);
}

#[test]
fn contract_policy_cannot_use_a_legacy_version_empty_window_or_duplicate_pins() {
	let (_, _, mut trust) = rpc_fixture(false);
	trust.configuration.format_version = 1;
	assert!(trust.configuration.validate_rpc_policy().is_err());
	trust.configuration.format_version = 2;
	let pin = trust.configuration.rpc_contracts[0].clone();
	trust.configuration.rpc_contracts.push(pin);
	assert!(trust.configuration.validate_rpc_policy().is_err());
	trust.configuration.rpc_contracts.clear();

	assert!(trust.configuration.validate_rpc_policy().is_err());
}

#[test]
fn checked_contract_evidence_cannot_be_labeled_as_a_legacy_descriptor() {
	let (_, descriptor, _) = rpc_fixture(false);
	let mut value = serde_json::to_value(descriptor).unwrap();
	value["format_version"] = serde_json::json!(1);
	let downgraded: Descriptor = serde_json::from_value(value).unwrap();
	assert!(downgraded.validate().is_err());
	let (_, legacy, _) = fixture();
	let mut value = serde_json::to_value(legacy).unwrap();
	value["format_version"] = serde_json::json!(3);

	let promoted: Descriptor = serde_json::from_value(value).unwrap();
	assert!(promoted.validate().is_err());
}
#[test]
fn duplicates_and_publisher_only_do_not_count() {
	let (mut evidence, descriptor, trust) = fixture();
	evidence.approvals[1] = evidence.approvals[0].clone();
	assert!(check(&evidence, &descriptor, &trust).is_err());
	evidence.approvals = vec![sign(evidence.descriptor.as_bytes(), &signing(4)).unwrap()];
	assert!(check(&evidence, &descriptor, &trust).is_err());
}
#[test]
fn all_descriptor_fields_are_bound() {
	let (evidence, descriptor, trust) = fixture();
	for field in [
		"inventory_sha256",
		"executable_sha256",
		"migrations",
		"image_config_sha256",
		"runtime_config_sha256",
		"engine_image_id",
		"rpc_contract",
		"recipe",
	] {
		let mut value = serde_json::to_value(&descriptor).unwrap();

		match field {
			"recipe" => value[field]["commit"] = serde_json::json!("f".repeat(COMMIT_HEX_LENGTH)),
			"rpc_contract" => {
				value[field] = serde_json::json!({"state":"exported","sha256":"f".repeat(SHA256_HEX_LENGTH),
		"compatibility":"not_checked"});
			}
			"engine_image_id" => {
				value[field] =
					serde_json::json!(format!("sha256:{}", "f".repeat(SHA256_HEX_LENGTH)));
			}
			_ => value[field] = serde_json::json!("f".repeat(SHA256_HEX_LENGTH)),
		}

		let changed: Descriptor = serde_json::from_value(value).unwrap();
		assert!(check(&evidence, &changed, &trust).is_err(), "{field}");
		let mut changed_e = evidence.clone();
		changed_e.descriptor = serde_json::to_string(&changed).unwrap();
		assert!(check(&changed_e, &changed, &trust).is_err(), "{field}");
	}
	let mut whitespace = evidence.clone();
	whitespace.descriptor.push(' ');
	assert!(check(&whitespace, &descriptor, &trust).is_err());
}
// Re-sign each altered statement so these cases test domain and commitment
// rejection independently of ordinary signature tampering.
#[test]
fn wrong_domain_kind_and_conflicting_commit_fail() {
	let (evidence, descriptor, trust) = fixture();

	for change in ["domain", "kind", "commit"] {
		let mut altered = evidence.clone();
		let approval = &mut altered.approvals[0];
		let mut statement: Statement = serde_json::from_str(&approval.statement).unwrap();

		if change == "kind" {
			statement.kind = "leptoskit-source-approval".into();
		}

		if change == "commit" {
			statement.commit = "f".repeat(COMMIT_HEX_LENGTH);
		}

		approval.statement = serde_json::to_string(&statement).unwrap();
		let msg = if change == "domain" {
			approval.statement.as_bytes().to_vec()
		} else {
			message(&approval.statement)
		};

		approval.signature = hex::encode(signing(1).sign(&msg).to_bytes());
		assert!(check(&altered, &descriptor, &trust).is_err());
	}
}
#[test]
fn expired_wrong_origin_and_legacy_policies_fail() {
	let (mut evidence, descriptor, trust) = fixture();
	assert!(
		verify(
			&evidence,
			&descriptor,
			&trust,
			"https://elsewhere.example",
			NOW
		)
		.is_err()
	);
	assert!(
		verify(
			&evidence,
			&descriptor,
			&trust,
			"https://example.com",
			NOW + 60
		)
		.is_err()
	);
	let legacy = serde_json::json!({"format_version":1,
		"kind":"leptoskit-deployment-policy",
		"repository":descriptor.recipe.repository,
		"deployment":"production",
		"origins":["https://example.com"],
		"sequence":6,
		"issued_at":NOW-60,
		"expires_at":NOW+60,
		"releases":[{"commit":descriptor.recipe.commit,"inventory_sha256":descriptor.inventory_sha256,"executable_sha256":descriptor.executable_sha256}]});
	evidence.deployment_policy = serde_json::to_string(
		&deployment::sign(&serde_json::to_vec(&legacy).unwrap(), &signing(3)).unwrap(),
	)
	.unwrap();
	assert!(check(&evidence, &descriptor, &trust).is_err());
}
#[test]
fn configured_policy_never_falls_back_to_pin_mode() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(dir.path().join("backend-trust.json"), "{}").unwrap();
	assert!(authorize(dir.path(), "example.com", None, None).is_err());
	let (evidence, descriptor, _) = fixture();
	std::fs::remove_file(dir.path().join("backend-trust.json")).unwrap();
	assert!(
		authorize(
			dir.path(),
			"example.com",
			Some(&descriptor),
			Some(&evidence)
		)
		.is_err()
	);
}
#[test]
fn key_aliases_and_publisher_overlap_rejected() {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("trust.json");
	let public = hex::encode(signing(1).verifying_key().as_bytes());
	for (publisher, approvers) in [
		(
			hex::encode(signing(4).verifying_key().as_bytes()),
			vec![public.clone(), public.to_uppercase()],
		),
		(public.clone(), vec![public.clone()]),
	] {
		std::fs::write(
			&path,
			serde_json::to_vec(&serde_json::json!({"format_version":1,
		"repository":"https://github.com/example/backend",
		"deployment":"production",
		"publisher":publisher,
		"approvers":approvers,
		"threshold":1,
		"deployment_keys":[public]}))
			.unwrap(),
		)
		.unwrap();
		assert!(Trust::read(&path).is_err());
	}
}

#[test]
fn website_tree_and_recipe_changes_invalidate_approvals_and_policy() {
	let (evidence, descriptor, trust) = fixture_for(true);
	check(&evidence, &descriptor, &trust).unwrap();
	for pointer in [
		"/assets/reproduced/entries/pkg~1site.js/sha256",
		"/assets/reproduced/entries/pkg~1site_bg.wasm/sha256",
		"/recipe/website/config_sha256",
	] {
		let mut value = serde_json::to_value(&descriptor).unwrap();
		*value.pointer_mut(pointer).unwrap() = serde_json::json!("f".repeat(64));
		let changed: Descriptor = serde_json::from_value(value).unwrap();
		let mut replacement = evidence.clone();
		replacement.descriptor = serde_json::to_string(&changed).unwrap();
		assert!(check(&replacement, &changed, &trust).is_err());
		// Even fresh approvals cannot reuse a policy bound to the old tree.
		replacement.approvals = vec![
			sign(replacement.descriptor.as_bytes(), &signing(1)).unwrap(),
			sign(replacement.descriptor.as_bytes(), &signing(2)).unwrap(),
		];
		assert!(check(&replacement, &changed, &trust).is_err());
	}
	for assets in [
		serde_json::json!("not_applicable"),
		serde_json::json!({"reproduced":{"profile":"leptoskit-web-v1","toolchain_sha256":"b".repeat(64),"entries":{}}}),
	] {
		let mut value = serde_json::to_value(&descriptor).unwrap();
		value["assets"] = assets;
		let invalid: Descriptor = serde_json::from_value(value).unwrap();
		assert!(invalid.validate().is_err());
	}
}
