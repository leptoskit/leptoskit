use leptoskit_codepush::FileTransport;
use leptoskit_codepush::ObjectKey;
use leptoskit_codepush::ReleaseStore;
use leptoskit_codepush::apply_delta;
use leptoskit_codepush::bundle_directory_as;
use leptoskit_codepush::installed::InstalledBundles;
use leptoskit_codepush::installed::UpdateStatus;
use leptoskit_codepush::layout::release_name;
use serde_json::Value;
use serde_json::json;

use super::*;
use crate::release::tests::producer::strict_next;
use crate::release::tests::producer::strict_request;
use crate::release::tests::repo;

fn signer() -> ReleaseSigningKey {
	ReleaseSigningKey::from_seed(&[0x5a; 32])
}

fn args(dir: &Path, request: &Value, revision: u64) -> Args {
	let input = dir.join(format!("delivery-{revision}.json"));
	let bytes = serde_json::to_vec(request).unwrap();
	fs::write(&input, &bytes).unwrap();
	Args {
		input,
		request_sha256: hash_bytes(&bytes),
		store: dir.join("origin"),
		revision,
		expires_unix: 2_000_000_000,
		basis_points: 10_000,
		policy_approved: true,
	}
}

fn config(dir: &Path) -> UpdateConfiguration {
	serde_json::from_slice(&fs::read(dir.join("first/codepush.json")).unwrap()).unwrap()
}

fn index(store: &Path, app: &str, channel: &str) -> PathBuf {
	store.join(ObjectKey::index(app, channel).as_str())
}

#[test]
fn maintenance_delivers_only_the_pinned_guest_to_the_shipped_track() -> Result<()> {
	let repo = repo();
	let root = &repo.path().canonicalize()?;
	let temp = tempfile::tempdir()?;
	let dir = &temp.path().canonicalize()?;

	let request = strict_request(root, dir, "ios");
	let args = args(dir, &request, 1);
	let mut host = config(dir);

	let baseline = dir.join("embedded");
	fs::create_dir(&baseline)?;

	for name in ["app.wasm", "runtime.json"] {
		fs::copy(dir.join("first").join(name), baseline.join(name))?;
	}

	let embedded = dir.join("embedded.lkb");
	bundle_directory_as(
		&baseline,
		&embedded,
		&host.app,
		&host.channel,
		"1.0.0".parse()?,
		0,
	)?;
	let mut newer = host.track.clone().unwrap();
	newer.native_version = "2.0.0".parse()?;
	newer.native_build = 8;
	let other = newer.channel(&host.app, &host.runtime)?;
	let store = ReleaseStore::open(&args.store)?;
	let signer = signer();
	let keys = TrustedKeys::new([signer.public_key()])?;
	let track = Track {
		app: &host.app,
		channel: &other,
		keys: &keys,
	};
	store.ingest_directory(
		&signer,
		track.app,
		track.channel,
		&"2.1.0".parse()?,
		9,
		&baseline,
		false,
	)?;
	store.set_rollout(
		track,
		&signer,
		Rollout {
			revision: 10,
			expires_unix: args.expires_unix,
			basis_points: 100,
			status: Status::Running,
			requirement: Requirement::Optional,
		},
		now()?,
	)?;
	let newer_index = index(&args.store, track.app, track.channel);
	let before = fs::read(&newer_index)?;
	fs::write(dir.join("second/unapproved.txt"), "must not be signed")?;
	let result = args.deliver(root, || Ok(signer))?;
	assert_eq!(result.channel, host.channel);
	assert_eq!(fs::read(newer_index)?, before);
	let listed = store.index(&host.app, &host.channel)?.unwrap();
	assert_eq!(listed.format_version, 2);
	assert_eq!(listed.manifest.files.len(), 2);
	assert_eq!(listed.manifest.bundle_hash(), result.bundle_hash);
	assert_eq!(listed.manifest.build, 2);
	assert_eq!(listed.manifest.version.to_string(), "1.0.1");
	host.server = format!("file://{}", args.store.display());
	let mut installed = InstalledBundles::open(&dir.join("device"), &fs::read(embedded)?, host)?;
	assert_eq!(
		installed.sync_with(&mut FileTransport)?.status,
		UpdateStatus::Staged
	);
	let launch = installed.launch()?;
	assert!(launch.metadata.candidate);
	assert_eq!(launch.wasm, fs::read(dir.join("second/app.wasm"))?);
	installed.confirm(&launch.metadata.receipt)?;
	Ok(())
}

#[test]
fn store_routes_tampering_and_unapproved_requests_never_sign() -> Result<()> {
	let repo = repo();
	let root = &repo.path().canonicalize()?;
	let temp = tempfile::tempdir()?;
	let dir = &temp.path().canonicalize()?;

	let request = strict_request(root, dir, "android");
	let refuse = |a: &Args| {
		assert!(a.deliver(root, || panic!("must not load a key")).is_err());
		assert!(!a.store.exists());
	};

	let mut bootstrap = request.clone();
	bootstrap["shipped"] = Value::Null;
	bootstrap["intent"] = json!("bootstrap");
	bootstrap["candidate"] = request["shipped"].clone();
	refuse(&args(dir, &bootstrap, 1));

	let mut incompatible = request.clone();
	incompatible["intent"] = json!("breaking");
	refuse(&args(dir, &incompatible, 1));

	let mut store = request.clone();
	store["distribution"] = json!("google-play");
	refuse(&args(dir, &store, 1));
	let mut missing = request.clone();
	missing["candidate"]["evidence"] = Value::Null;
	refuse(&args(dir, &missing, 1));
	let mut a = args(dir, &request, 1);
	a.policy_approved = false;
	refuse(&a);
	a.policy_approved = true;
	a.expires_unix = 1;
	refuse(&a);
	a.expires_unix = 2_000_000_000;
	assert!(
		a.deliver(root, || Ok(ReleaseSigningKey::from_seed(&[7; 32])))
			.is_err()
	);
	assert!(!a.store.exists());
	for name in [
		"first/codepush.json",
		"second/codepush.json",
		"second/app.wasm",
		"second/runtime.json",
		"second/receipt.json",
		"second/host.json",
	] {
		let path = dir.join(name);
		let old = fs::read(&path)?;
		fs::write(&path, "tampered")?;
		refuse(&a);
		fs::write(path, old)?;
	}
	// A valid receipt pin for an incompatible data schema must fail
	// during replanning even when the request digest was updated too.
	let mut changed = request.clone();
	let path = dir.join("second/receipt.json");
	let mut receipt: Value = serde_json::from_slice(&fs::read(&path)?)?;
	let data = br#"{"schema":2}"#;
	fs::write(dir.join("second/data.json"), data)?;
	receipt["data_sha256"] = json!(hash_bytes(data));
	let encoded = serde_json::to_vec(&receipt)?;
	fs::write(path, &encoded)?;
	changed["candidate"]["evidence"]["sha256"] = json!(hash_bytes(&encoded));
	let rejected = plan(root, dir, serde_json::from_value(changed.clone())?)?;
	assert_eq!(rejected.route, Route::Reject);
	assert!(rejected.reasons.contains(&"data_change"));
	refuse(&args(dir, &changed, 2));
	fs::write(&a.input, b"{}")?;
	refuse(&a);
	Ok(())
}

#[test]
fn recover_both_publication_boundaries_and_refuse_changed_decisions() -> Result<()> {
	let repo = repo();
	let root = &repo.path().canonicalize()?;
	let temp = tempfile::tempdir()?;
	let dir = &temp.path().canonicalize()?;

	let request = strict_request(root, dir, "android");
	let mut a = args(dir, &request, 1);
	let delivered = a.deliver(root, || Ok(signer()))?;

	let path = index(&a.store, &delivered.app, &delivered.channel);
	let original = fs::read(&path)?;
	let claim = a.store.join(".deliver").join(&delivered.release_id);
	let release = path.with_file_name(release_name(&delivered.version, delivered.build));

	// Restore the exact durable state after reserving the decision, then
	// after moving only the immutable release into the public channel.
	fs::rename(&path, claim.join("index.json"))?;
	fs::rename(&release, claim.join("release"))?;
	a.basis_points = 999;
	assert!(a.deliver(root, || Ok(signer())).is_err());
	assert!(!path.exists());
	a.basis_points = 10_000;
	assert_eq!(
		a.deliver(root, || Ok(signer()))?.bundle_hash,
		delivered.bundle_hash
	);
	fs::rename(&path, claim.join("index.json"))?;
	a.deliver(root, || Ok(signer()))?;
	a.deliver(root, || Ok(signer()))?;
	assert_eq!(fs::read(&path)?, original);
	a.revision = 2;
	assert!(a.deliver(root, || Ok(signer())).is_err());
	a.revision = 1;
	let changed = serde_json::to_vec_pretty(&request)?;
	fs::write(&a.input, &changed)?;
	a.request_sha256 = hash_bytes(&changed);
	assert!(a.deliver(root, || Ok(signer())).is_err());
	assert_eq!(fs::read(&path)?, original);
	Ok(())
}

// A common half-megabyte custom section makes an SDK delta worthwhile.
fn large_guest(dir: &Path, request: &mut Value) -> Result<()> {
	let pin = &mut request["candidate"]["evidence"];
	let receipt = dir.join(pin["path"].as_str().unwrap());
	let path = receipt.with_file_name("app.wasm");
	let mut wasm = fs::read(&path)?;

	// Section id 0, length 524289 in unsigned LEB128, empty name.
	wasm.extend_from_slice(&[0, 0x81, 0x80, 0x20, 0]);

	for i in 0..8192_u32 {
		wasm.extend_from_slice(hash_bytes(&i.to_le_bytes()).as_bytes());
	}

	fs::write(path, &wasm)?;
	let mut contents: Value = serde_json::from_slice(&fs::read(&receipt)?)?;
	contents["wasm_sha256"] = json!(hash_bytes(&wasm));
	let bytes = serde_json::to_vec(&contents)?;
	fs::write(receipt, &bytes)?;
	pin["sha256"] = json!(hash_bytes(&bytes));
	Ok(())
}

#[test]
fn continuation_requires_the_actual_predecessor_and_a_fresh_revision() -> Result<()> {
	let repo = repo();
	let root = &repo.path().canonicalize()?;
	let temp = tempfile::tempdir()?;
	let dir = &temp.path().canonicalize()?;

	let mut first = strict_request(root, dir, "ios");
	large_guest(dir, &mut first)?;
	let mut next = strict_next(root, dir, &first);
	large_guest(dir, &mut next)?;

	let a = args(dir, &first, 4);
	let mut b = args(dir, &next, 5);
	assert!(b.deliver(root, || Ok(signer())).is_err());
	let old = a.deliver(root, || Ok(signer()))?;
	let path = index(&a.store, &old.app, &old.channel);
	let before = fs::read(&path)?;
	b.revision = 4;
	assert!(b.deliver(root, || Ok(signer())).is_err());
	assert_eq!(fs::read(&path)?, before);
	assert!(!path.with_file_name("1.0.2+3").exists());
	b.revision = 5;
	let new = b.deliver(root, || Ok(signer()))?;
	let store = ReleaseStore::open(&a.store)?;
	let records = store.list(&new.app, &new.channel)?;
	let base = &records[1].container;
	let delta = store
		.delta(
			&new.app,
			&new.channel,
			&new.version,
			new.build,
			&hash_bytes(base),
		)?
		.context("expected a delta from the previous guest")?;
	assert_eq!(apply_delta(base, &delta)?, records[0].container);
	let after = fs::read(&path)?;
	// A crash after the second release is durable leaves the old signed
	// index intact. Retry checks both the old and the new manifest.
	fs::rename(
		&path,
		a.store
			.join(".deliver")
			.join(&new.release_id)
			.join("index.json"),
	)?;
	fs::write(&path, before)?;
	assert_eq!(
		b.deliver(root, || Ok(signer()))?.bundle_hash,
		new.bundle_hash
	);
	assert!(a.deliver(root, || Ok(signer())).is_err());
	assert_eq!(fs::read(&path)?, after);
	fs::write(path.with_file_name("1.0.1+2").join("release.sig"), b"null")?;
	assert!(b.deliver(root, || Ok(signer())).is_err());
	assert_eq!(fs::read(path)?, after);
	Ok(())
}

#[test]
fn concurrent_approvals_cannot_change_the_initial_cohort() -> Result<()> {
	let repo = repo();
	let root = &repo.path().canonicalize()?;
	let temp = tempfile::tempdir()?;
	let dir = &temp.path().canonicalize()?;

	let request = strict_request(root, dir, "ios");
	let all = args(dir, &request, 1);
	let mut pilot = args(dir, &request, 1);
	pilot.basis_points = 100;

	let start = std::sync::Barrier::new(2);
	let deliver = |a: &Args| {
		start.wait();
		a.deliver(root, || Ok(signer()))
	};
	let (one, two) = std::thread::scope(|scope| {
		let first = scope.spawn(|| deliver(&all));
		let second = deliver(&pilot);
		(first.join().unwrap(), second)
	});
	assert_ne!(one.is_ok(), two.is_ok());
	let winner = one.or(two)?;
	let store = ReleaseStore::open(&all.store)?;
	assert_eq!(store.list(&winner.app, &winner.channel)?.len(), 1);
	let control: Value =
		serde_json::from_slice(&fs::read(index(&all.store, &winner.app, &winner.channel))?)?;
	let statement: Value = serde_json::from_str(control["rollout"]["statement"].as_str().unwrap())?;
	assert_eq!(
		statement["rollout"]["basis_points"],
		winner.rollout.basis_points
	);
	Ok(())
}
