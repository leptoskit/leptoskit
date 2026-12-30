use clap::Parser;

use super::*;

fn approved(root: &Path, input: &Value) -> (Value, String) {
	let mut request = input.clone();
	let commit = input["candidate"]["commit"].as_str().unwrap();
	let tree = git(root, &["rev-parse", &format!("{commit}^{{tree}}")]);
	request["candidate"]["commit"] = json!(format!("tree:{tree}"));
	(request, commit.into())
}

fn check(root: &Path, input: &Value, merged: &str) -> Result<Plan> {
	let file = root.join(".git/approval.json");
	let bytes = serde_json::to_vec_pretty(input)?;
	fs::write(&file, &bytes)?;
	let result = plan_input(root, &file, Some(&hash_bytes(&bytes)), Some(merged));
	assert_eq!(fs::read(file)?, bytes);
	result
}

pub(super) fn from_tree(root: &Path, input: &Value) -> Result<Plan> {
	let (tree, merged) = approved(root, input);
	git(root, &["update-ref", "HEAD", &merged]);
	check(root, &tree, &merged)
}

#[test]
fn pins_are_paired_and_bootstrap_requires_explicit_null() -> Result<()> {
	let dir = repo();
	let root = dir.path();
	let first = commit(root, None, "1.0.0", 1, false);
	let mut input = request("", &first);

	input["candidate"] = json!({"commit":first, "version":"1.0.0", "build":1});
	input["intent"] = json!("bootstrap");
	input["shipped"] = Value::Null;

	let planned = from_tree(root, &input)?;
	assert_eq!(planned.route, Route::Store);
	assert_eq!(planned.request.candidate.commit, first);
	assert_eq!(planned.release_id, decide(root, &input)?.release_id);

	let (mut tree, _) = approved(root, &input);
	tree.as_object_mut().unwrap().remove("shipped");
	assert!(check(root, &tree, &first).is_err());

	let file = root.join(".git/approval.json");
	let pin = hash_bytes(&fs::read(&file)?);
	assert!(plan_input(root, &file, Some(&pin), None).is_err());
	assert!(plan_input(root, &file, None, Some(&first)).is_err());
	assert!(plan_input(root, &file, None, None).is_err());

	// Direct plans retain their existing optional baseline.
	input.as_object_mut().unwrap().remove("shipped");
	fs::write(&file, serde_json::to_vec(&input)?)?;
	assert_eq!(plan_input(root, &file, None, None)?.route, Route::Store);

	for option in ["--merged-commit", "--request-sha256"] {
		assert!(
			crate::cli::Cli::try_parse_from([
				"lk",
				"release",
				"plan",
				"--input",
				"approved.json",
				option,
				"value"
			])
			.is_err()
		);
	}

	Ok(())
}

#[test]
fn only_exact_request_bytes_head_and_tree_can_be_resolved() -> Result<()> {
	let dir = repo();
	let root = dir.path();
	let base = commit(root, None, "1.0.0", 1, true);
	let next = commit(root, Some(&base), "1.0.1", 2, true);
	let input = request(&base, &next);
	let (tree, _) = approved(root, &input);

	git(root, &["update-ref", "HEAD", &next]);
	let file = root.join(".git/approval.json");
	let bytes = serde_json::to_vec(&tree)?;
	let pin = hash_bytes(&bytes);

	fs::write(&file, &bytes)?;
	assert!(plan_input(root, &file, Some(&pin.to_uppercase()), Some(&next)).is_err());
	fs::write(&file, serde_json::to_vec_pretty(&tree)?)?;
	assert!(plan_input(root, &file, Some(&pin), Some(&next)).is_err());

	for merged in [&base, "HEAD", &next[..12], &next.to_uppercase()] {
		assert!(check(root, &tree, merged).is_err());
	}

	let correct = tree["candidate"]["commit"].as_str().unwrap();

	for wrong in [
		&next,
		"tree:HEAD",
		"tree:HEAD^{tree}",
		&correct[..17],
		&correct.to_uppercase(),
		&format!("tree:{base}"),
	] {
		let mut bad = tree.clone();
		bad["candidate"]["commit"] = json!(wrong);
		assert!(check(root, &bad, &next).is_err(), "{wrong}");
	}
	let mut bad = tree.clone();
	bad["candidate"] = json!([correct, "1.0.1", 2, null]);
	assert!(check(root, &bad, &next).is_err());
	bad = tree.clone();
	bad["shipped"] = Value::Null;
	assert!(check(root, &bad, &next).is_err());
	bad.as_object_mut().unwrap().remove("shipped");
	assert!(check(root, &bad, &next).is_err());
	bad = tree.clone();
	bad["route"] = json!("ota");
	assert!(check(root, &bad, &next).is_err());
	// A replacement must not make a different commit look approved.
	git(root, &["update-ref", "HEAD", &base]);
	git(root, &["replace", &base, &next]);
	assert!(
		check(root, &tree, &base)
			.unwrap_err()
			.to_string()
			.contains("exact merged tree")
	);
	Ok(())
}

#[test]
fn approved_tree_still_checks_intent_native_inputs_and_dependencies() -> Result<()> {
	let dir = repo();
	let root = dir.path();
	let base = commit(root, None, "1.0.0", 1, true);
	let patch = commit(root, Some(&base), "1.0.1", 2, true);
	let mut input = request(&base, &patch);

	let result = from_tree(root, &input)?;
	assert_eq!(result.route, Route::Store);
	assert!(result.reasons.contains(&"missing_evidence"));

	input["intent"] = json!("minor");
	assert!(
		from_tree(root, &input)?
			.reasons
			.contains(&"version_or_intent_mismatch")
	);

	input["intent"] = json!("patch");
	let archive = root.join(".git");
	verified(&archive, &mut input);
	evidence(
		&archive,
		&mut input,
		"candidate",
		"permissions changed",
		"1",
		1,
	);
	let generated = from_tree(root, &input)?;
	assert_eq!(generated.route, Route::Reject);
	assert!(generated.reasons.contains(&"generated_native_change"));

	let lock = fs::read_to_string(root.join("Cargo.lock"))?;
	write(root, "Cargo.lock", &lock.replace("1.0.0", "2.0.0"));
	let dependency = object(root, Some(&base));
	write(root, "Cargo.lock", &lock);
	write(root, "platforms/ios/App.entitlements", "new capability");
	let native = object(root, Some(&base));

	for id in [dependency, native] {
		let plan = from_tree(root, &request(&base, &id))?;
		assert_eq!(plan.route, Route::Reject);
		assert!(plan.reasons.contains(&"native_change"));
		assert!(plan.reasons.contains(&"major_required"));
	}

	let major = commit(root, Some(&base), "2.0.0", 3, true);
	let mut upgrade = request(&base, &major);
	upgrade["intent"] = json!("major");
	upgrade["candidate"] = json!({"commit":major,"version":"2.0.0","build":3});
	assert_eq!(from_tree(root, &upgrade)?.route, Route::Store);
	Ok(())
}
