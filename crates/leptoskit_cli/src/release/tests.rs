pub(super) mod producer;

use std::fs;

use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

use super::*;

fn git(root: &Path, args: &[&str]) -> String {
	let out = crate::git::command(root).args(args).output().unwrap();
	assert!(
		out.status.success(),
		"{args:?} {}",
		String::from_utf8_lossy(&out.stderr)
	);
	String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn write(root: &Path, path: &str, content: &str) {
	let path = root.join(path);
	fs::create_dir_all(path.parent().unwrap()).unwrap();
	fs::write(path, content).unwrap();
}

pub(super) fn repo() -> TempDir {
	let dir = tempfile::tempdir().unwrap();
	let root = dir.path();
	git(root, &["init", "-q"]);
	write(
		root,
		"crates/product/Cargo.toml",
		"[package]\nname='product'\nversion.workspace=true",
	);
	write(root, "platforms/ios/App.entitlements", "grant");
	dir
}

fn commit(root: &Path, parent: Option<&str>, version: &str, build: u64, enabled: bool) -> String {
	write(
		root,
		"leptoskit.toml",
		&format!(
			r#"
[app]
version="{version}"
[native]
package_id="example.app"
[targets.ios]
platform="ios"
frontend="app"
[targets.desktop]
platform="macos"
frontend="app"
[targets.desktop.native]
package_id="example.desktop"
[targets.android]
platform="android"
frontend="app"
[frontends.app]
package="product"
[codepush]
enabled={enabled}
"#
		),
	);
	write(root, "build.json", &json!({"build":build}).to_string());
	write(
		root,
		"Cargo.toml",
		&format!("[workspace.package]\nversion='{version}'"),
	);
	write(
		root,
		"Cargo.lock",
		&format!(
			"[[package]]\nname='product'\nversion='{version}'\n[[package]]\nname='dep'\nversion='1.0.0'\nsource='registry+https://example.invalid'\n"
		),
	);
	write(
		root,
		"crates/product/src/lib.rs",
		&format!("const BUILD:u64 = {build};"),
	);
	object(root, parent)
}

// Write synthetic loose objects directly, leaving the developer's Git
// identity, hooks, signing agent, refs and checked-out branch untouched.
fn object(root: &Path, parent: Option<&str>) -> String {
	git(root, &["add", "-f", "."]);
	let tree = git(root, &["write-tree"]);
	let line = parent.map_or_else(String::new, |id| format!("parent {id}\n"));
	let ident = "Fixture <fixture@example.invalid> 1700000000 +0000";
	write(
		root,
		".git/fixture",
		&format!("tree {tree}\n{line}author {ident}\ncommitter {ident}\n\nfixture\n"),
	);
	git(root, &["hash-object", "-w", "-t", "commit", ".git/fixture"])
}

fn request(base: &str, next: &str) -> Value {
	json!({
		"app_id":"example.app","target":"ios","platform":"ios","distribution":"internal","intent":"patch",
		"candidate":{"commit":next,"version":"1.0.1","build":2},
		"shipped":{"commit":base,"version":"1.0.0","build":1}
	})
}

fn evidence(dir: &Path, input: &mut Value, key: &str, native: &str, data: &str, abi: u32) {
	let shell = format!("app/{}", input["platform"].as_str().unwrap());
	let mut runtime = json!({"abi":abi,"plugins":[],"shell":shell,"format_version":2});
	let data = json!({"schema":data}).to_string();
	let protocol = json!({"guest_abi":abi,"bridge":1});

	if key == "shipped" {
		runtime["host"] = json!({"format_version":1,"platform":input["platform"],"flavor":"device","experimental":false,
			"protocol":protocol,"capabilities":[{"id":"host.update.codepush","state":"available"}],"plugins":[]});
	} else {
		runtime["requirements"] = json!({"format_version":1,"protocol":protocol,"required":[]});
	}

	let runtime = runtime.to_string();
	let root = dir.join(key);
	write(&root, "native/app", native);
	write(&root, "runtime.json", &runtime);
	write(&root, "data.json", &data);
	let receipt = json!({
		"app_id":input["app_id"], "commit":input[key]["commit"], "platform":input["platform"],
		"target":input["target"],"distribution":input["distribution"],
		"native":{"app":hash_bytes(native.as_bytes())},
		"data_sha256":hash_bytes(data.as_bytes()),"runtime_sha256":hash_bytes(runtime.as_bytes())
	})
	.to_string();
	write(&root, "receipt.json", &receipt);
	input[key]["evidence"] =
		json!({"path":format!("{key}/receipt.json"),"sha256":hash_bytes(receipt.as_bytes())});
}

fn verified(dir: &Path, input: &mut Value) {
	for key in ["shipped", "candidate"] {
		evidence(dir, input, key, "native", "1", 1);
	}
}

fn decide(root: &Path, input: &Value) -> Result<Plan> {
	plan(
		root,
		&root.join(".git"),
		serde_json::from_value(input.clone())?,
	)
}

#[test]
fn disabled_and_first_store_builds_are_never_ota() {
	let repo = repo();
	let root = repo.path();
	let first = commit(root, None, "1.0.0", 1, false);
	let next = commit(root, Some(&first), "1.0.1", 2, false);
	let mut input = request(&first, &next);
	verified(&root.join(".git"), &mut input);
	let disabled = decide(root, &input).unwrap();
	assert_eq!(disabled.route, Route::Store);

	assert!(disabled.reasons.contains(&"codepush_disabled"));

	input["candidate"]["evidence"] = Value::Null;
	input["shipped"] = Value::Null;
	input["intent"] = json!("bootstrap");
	input["target"] = json!("desktop");
	input["platform"] = json!("macos");
	input["distribution"] = json!("mac-app-store");
	assert!(decide(root, &input).is_err());
	input["app_id"] = json!("example.desktop");

	let bootstrap = decide(root, &input).unwrap();
	assert_eq!(bootstrap.route, Route::Store);
	assert!(bootstrap.reasons.contains(&"bootstrap"));
}

#[test]
fn maintenance_is_bound_to_its_shipped_lineage_and_retries_are_stable() {
	let repo = repo();
	let root = repo.path();
	let base = commit(root, None, "1.0.0", 1, true);
	let next = commit(root, Some(&base), "1.0.1", 2, true);
	let pending = commit(root, Some(&base), "2.0.0", 3, true);
	git(root, &["tag", "latest", &pending]);
	let mut input = request(&base, &next);
	let unknown = decide(root, &input).unwrap();

	assert_eq!(unknown.route, Route::Store);
	verified(&root.join(".git"), &mut input);
	let fix = decide(root, &input).unwrap();
	assert_eq!(fix.route, Route::Store);
	assert!(fix.reasons.contains(&"unverified_native_track"));
	assert_eq!(fix.release_id, unknown.release_id);
	assert_eq!(
		serde_json::to_vec(&fix).unwrap(),
		serde_json::to_vec(&decide(root, &input).unwrap()).unwrap()
	);

	input["candidate"] = json!({"commit":pending,"version":"2.0.0","build":3});
	input["intent"] = json!("major");
	verified(&root.join(".git"), &mut input);
	let major = decide(root, &input).unwrap();
	assert_eq!(major.route, Route::Store);
	assert_ne!(fix.release_id, major.release_id);
	let update = commit(root, Some(&pending), "2.2.0", 4, true);
	input["candidate"] = json!({"commit":update,"version":"2.2.0","build":4});

	input["intent"] = json!("minor");
	verified(&root.join(".git"), &mut input);
	assert_eq!(decide(root, &input).unwrap().route, Route::Reject);
	input["shipped"] = json!({"commit":pending,"version":"2.0.0","build":3});
	verified(&root.join(".git"), &mut input);
	assert!(
		decide(root, &input)
			.unwrap()
			.reasons
			.contains(&"unverified_native_track")
	);
	input["shipped"] = json!({"commit":next,"version":"1.0.1","build":2});
	assert!(decide(root, &input).is_err());
}

#[test]
fn policy_never_infers_an_exception_for_a_verified_guest() {
	let repo = repo();
	let root = repo.path();
	let base = commit(root, None, "1.0.0", 1, true);
	let next = commit(root, Some(&base), "1.0.1", 2, true);
	for (target, platform, distribution) in [
		("ios", "ios", "app-store"),
		("desktop", "macos", "mac-app-store"),
		("android", "android", "google-play"),
		("android", "android", "other"),
		("ios", "ios", "direct"),
	] {
		let mut input = request(&base, &next);
		input["target"] = json!(target);
		input["platform"] = json!(platform);
		input["distribution"] = json!(distribution);

		if target == "desktop" {
			input["app_id"] = json!("example.desktop");
		}

		verified(&root.join(".git"), &mut input);
		let result = decide(root, &input).unwrap();
		assert_eq!(result.route, Route::Store);
		assert!(result.reasons.contains(&"distribution_review"));
	}
}

#[test]
fn untrusted_labels_claims_and_changed_inputs_fail_closed() {
	let repo = repo();
	let root = repo.path();
	let base = commit(root, None, "1.0.0", 1, true);
	let next = commit(root, Some(&base), "1.0.1", 2, true);
	let mut input = request(&base, &next);

	for key in ["changes", "safe", "guest_globs"] {
		input[key] = json!(["**"]);
		assert!(decide(root, &input).is_err());

		input.as_object_mut().unwrap().remove(key);
	}
	for id in [
		"HEAD",
		&next[..12],
		&"f".repeat(40),
		&git(root, &["write-tree"]),
	] {
		input["candidate"]["commit"] = json!(id);
		assert!(decide(root, &input).is_err());
	}
	input["candidate"]["commit"] = json!(next);

	for (key, value) in [("version", json!("2.0.0")), ("build", json!(20))] {
		let mut forged = input.clone();
		forged["candidate"][key] = value;
		assert!(decide(root, &forged).is_err());
	}

	input["intent"] = json!("breaking");
	assert_eq!(decide(root, &input).unwrap().route, Route::Reject);
	input["intent"] = json!("patch");
	let dir = root.join(".git");
	verified(&dir, &mut input);
	let mut replay = input.clone();
	replay["candidate"]["evidence"] = input["shipped"]["evidence"].clone();
	assert!(decide(root, &replay).is_err());
	for path in [
		"runtime.json",
		"data.json",
		"receipt.json",
		"native/app",
		"native/unlisted",
	] {
		verified(&dir, &mut input);
		write(&dir.join("candidate"), path, "tampered");
		assert!(decide(root, &input).is_err(), "{path}");
	}
}

#[test]
fn a_patch_cannot_change_generated_inputs_data_or_abi() {
	let repo = repo();
	let root = repo.path();
	let base = commit(root, None, "1.0.0", 1, true);
	let next = commit(root, Some(&base), "1.0.1", 2, true);
	let mut input = request(&base, &next);
	let dir = root.join(".git");
	verified(&dir, &mut input);

	for (native, data, abi) in [("new", "1", 1), ("native", "2", 1), ("native", "1", 2)] {
		evidence(&dir, &mut input, "candidate", native, data, abi);
		let result = decide(root, &input).unwrap();
		assert_eq!(result.route, Route::Reject);
		assert!(result.reasons.contains(&"major_required"));
	}
}

#[test]
fn both_sides_of_moves_and_real_dependency_changes_require_a_major() {
	let repo = repo();
	let root = repo.path();
	let base = commit(root, None, "1.0.0", 1, true);
	let patch = commit(root, Some(&base), "1.0.1", 2, true);
	let mut input = request(&base, &patch);
	write(root, "unclassified.txt", "?");
	let unknown = object(root, Some(&base));
	input["candidate"]["commit"] = json!(unknown);

	verified(&root.join(".git"), &mut input);
	let result = decide(root, &input).unwrap();
	assert_eq!(result.route, Route::Store);
	assert!(result.reasons.contains(&"unknown_change"));
	fs::remove_file(root.join("unclassified.txt")).unwrap();
	let entitlements = root.join("platforms/ios/App.entitlements");
	fs::rename(&entitlements, root.join("crates/product/src/moved.rs")).unwrap();
	let moved = object(root, Some(&base));
	fs::remove_file(root.join("crates/product/src/moved.rs")).unwrap();
	let deleted = object(root, Some(&base));
	fs::write(entitlements, "grant").unwrap();
	let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
	write(root, "Cargo.lock", &lock.replace("1.0.0", "1.0.1"));
	let dependency = object(root, Some(&base));

	for id in [moved, deleted, dependency] {
		input["candidate"]["commit"] = json!(id);
		verified(&root.join(".git"), &mut input);
		let plan = decide(root, &input).unwrap();
		assert_eq!(plan.route, Route::Reject);
		assert!(plan.reasons.contains(&"native_change"));
	}
}

#[test]
fn an_enabled_store_upgrade_can_become_the_next_baseline() {
	let repo = repo();
	let root = repo.path();
	producer::release(root, None, "android", 1, "1.0.0", "direct");
	let config = fs::read_to_string(root.join("leptoskit.toml")).unwrap();
	write(
		root,
		"leptoskit.toml",
		&config.replace("enabled=true", "enabled=false"),
	);
	let first = object(root, None);
	let mut input = producer::release(root, Some(&first), "android", 2, "2.0.0", "direct");
	input["shipped"] = json!({"commit":first,"version":"1.0.0","build":1});

	input["intent"] = json!("major");
	producer::pin(root, &mut input);
	let store = decide(root, &input).unwrap();
	assert_eq!(store.route, Route::Store);
	assert!(store.reasons.contains(&"native_change"));
	assert!(store.reasons.contains(&"codepush_disabled"));

	let mut next = producer::release(
		root,
		input["candidate"]["commit"].as_str(),
		"android",
		3,
		"2.1.0",
		"direct",
	);
	next["shipped"] = input["candidate"].clone();
	next["intent"] = json!("minor");
	producer::pin(root, &mut next);
	assert_eq!(decide(root, &next).unwrap().route, Route::Ota);
}

#[test]
fn replacement_refs_and_a_clean_worktree_cannot_hide_native_edits() {
	let repo = repo();
	let root = repo.path();
	let base = commit(root, None, "1.0.0", 1, true);
	let clean = commit(root, Some(&base), "1.0.1", 2, true);
	write(
		root,
		"crates/product/src/native.rs",
		"unsafe extern \"C\" {}",
	);
	let edited = object(root, Some(&base));
	fs::remove_file(root.join("crates/product/src/native.rs")).unwrap();
	git(root, &["replace", &edited, &clean]);

	let input = request(&base, &edited);
	let result = decide(root, &input).unwrap();
	assert_eq!(result.route, Route::Reject);
	assert!(result.reasons.contains(&"major_required"));
}

mod approved;
mod monochange;
