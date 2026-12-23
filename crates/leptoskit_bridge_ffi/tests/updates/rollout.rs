//! Drive the public C ABI across real installer restarts. Only the network is fake.
use leptoskit_codepush::installed::{InstalledBundles, NativeTrack, UpdateConfiguration};
use leptoskit_codepush::rollout::{ReleaseVersion, Requirement, Rollout, Status};
use leptoskit_codepush::semver::Version;
use leptoskit_codepush::{
	CodePushError, ReleaseSigningKey, Transport, bundle_directory_as, read_container,
};
use serde_json::json;

use super::*;

struct Registry {
	index: Vec<u8>,
	bundle: Vec<u8>,
}

impl Transport for Registry {
	fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
		if url.ends_with("/index.json") {
			Ok(self.index.clone())
		} else {
			Ok(self.bundle.clone())
		}
	}
}

struct Track {
	root: TempDir,
	config: UpdateConfiguration,
	embedded: Vec<u8>,
	directory: String,
}

impl Track {
	fn new() -> Self {
		let protocol = json!({"guest_abi":1, "bridge":1});
		let (root, config, _, directory) = fixture_with(
			&json!({"abi":1,"shell":"test","plugins":[],"format_version":2,
				"requirements":{"format_version":1,"protocol":protocol,"required":[]}}),
			&json!({"abi":1,"shell":"test","plugins":[],"format_version":2,
				"host":{"format_version":1,"platform":"ios","flavor":"ios","experimental":false,
					"protocol":protocol,"capabilities":[],"plugins":[]}}),
		);
		let mut config: UpdateConfiguration = serde_json::from_slice(&config).unwrap();
		let track = NativeTrack {
			package_id: "org.example.demo".into(),
			distribution: "internal".into(),
			logical_channel: "production".into(),
			native_version: Version::new(1, 0, 0),
			native_build: 1,
		};
		config.channel = track.channel(&config.app, &config.runtime).unwrap();
		config.track = Some(track);
		config.enabled = true;
		config.public_keys = vec![publisher().public_key().to_hex()];
		let mut track = Self {
			root,
			config,
			embedded: Vec::new(),
			directory,
		};
		track.embedded = track.bundle(0);
		track
	}

	fn bundle(&self, build: u64) -> Vec<u8> {
		let output = self.root.path().join(format!("{build}.lkb"));
		bundle_directory_as(
			&self.root.path().join("demo/release"),
			&output,
			"demo",
			&self.config.channel,
			Version::new(1, build, 0),
			build,
		)
		.unwrap();
		fs::read(output).unwrap()
	}

	fn sync(&self, revision: u64, requirement: Requirement) {
		let bundle = self.bundle(revision);
		self.publish(bundle, revision, Status::Running, requirement);
	}

	fn publish(&self, bundle: Vec<u8>, revision: u64, status: Status, requirement: Requirement) {
		let manifest = read_container(&bundle).unwrap().manifest;
		let rollout = Rollout {
			revision,
			status,
			requirement,
			basis_points: 10_000,
			expires_unix: u64::MAX,
		};
		let index = serde_json::to_vec(&json!({"format_version":2, "manifest":manifest,
			"signature":publisher().sign(&manifest), "rollout":rollout.sign(&manifest,&publisher()).unwrap()})).unwrap();
		InstalledBundles::open(self.directory.as_ref(), &self.embedded, self.config.clone())
			.unwrap()
			.sync_with(&mut Registry { index, bundle })
			.unwrap();
	}

	fn open(&self) -> Owner {
		Owner(open_fixture(
			&serde_json::to_vec(&self.config).unwrap(),
			&self.embedded,
			&self.directory,
		))
	}
}

fn publisher() -> ReleaseSigningKey {
	ReleaseSigningKey::from_seed(&[42; 32])
}

struct Owner(*mut Updates);

impl Drop for Owner {
	fn drop(&mut self) {
		// SAFETY: The fixture exclusively owns this handle until destruction.
		unsafe { lk_updates_destroy(self.0) }
	}
}

impl Owner {
	fn launch(&mut self) -> bool {
		let mut wasm = MaybeUninit::uninit();
		let mut metadata = MaybeUninit::uninit();
		// SAFETY: Distinct outputs are initialized on success and released exactly once.
		unsafe {
			assert_eq!(
				lk_updates_launch(self.0, wasm.as_mut_ptr(), metadata.as_mut_ptr()),
				0
			);
			take(wasm.assume_init());
			let metadata: Value = serde_json::from_slice(&take(metadata.assume_init())).unwrap();
			metadata["candidate"].as_bool().unwrap()
		}
	}

	fn request(&mut self, mut request: Value) -> Result<Value, String> {
		if request["connectivity"].is_null() {
			request["connectivity"] = "offline".into();
		}
		let bytes = serde_json::to_vec(&request).unwrap();
		let mut output = MaybeUninit::uninit();
		// SAFETY: The input stays live. Only consume the output on success.
		unsafe {
			if lk_updates_observe_rollout(self.0, bytes.as_ptr(), bytes.len(), output.as_mut_ptr())
				!= 0
			{
				return Err(String::from_utf8(take(lk_updates_error(self.0))).unwrap());
			}
			Ok(serde_json::from_slice(&take(output.assume_init())).unwrap())
		}
	}

	fn snooze(&mut self, until: u64) {
		// SAFETY: The test holds the live owner exclusively.
		unsafe { assert_eq!(lk_updates_snooze_rollout_until(self.0, until), 0) }
	}

	fn notice(&mut self) -> Value {
		self.request(json!({"work":"notice"})).unwrap()["eligible"].clone()
	}

	fn checkpoint(&mut self) -> Value {
		let report = self.request(json!({"work":"capture_recovery"})).unwrap();
		assert!(report["decision"].is_null());
		let token = report["token"].as_str().unwrap();
		assert_eq!(token.len(), 32);
		json!({"work":"acknowledge_recovery","token":token})
	}
}

#[test]
fn recovery_requires_the_current_unused_receipt_of_a_launched_strict_session() {
	let track = Track::new();
	let mut app = track.open();
	assert!(app.request(json!({"work":"capture_recovery"})).is_err());
	assert!(!app.launch());

	for invalid in [
		json!({"work":"capture_recovery","connectivity":"online"}),
		json!({"work":"capture_recovery","token":"unexpected"}),
		json!({"work":"capture_recovery","sensitive":false}),
		json!({"work":"acknowledge_recovery"}),
	] {
		assert!(app.request(invalid).is_err());
	}

	let first = app.checkpoint();
	let current = app.checkpoint();
	assert!(app.request(first).is_err());
	let fabricated = json!({"work":"acknowledge_recovery","token":"0".repeat(32)});
	assert!(app.request(fabricated).is_err());
	assert!(
		app.request(json!({"work":"completed","token":current["token"]}))
			.is_err()
	);
	assert_eq!(
		app.request(current.clone()).unwrap(),
		json!({"decision":null})
	);
	assert!(app.request(current).is_err());

	let prior = app.checkpoint();
	assert!(!app.launch());
	assert!(app.request(prior).is_err());
	let next = app.checkpoint();
	app.request(json!({"work":"saved_or_recovered"})).unwrap();
	assert!(app.request(next).is_err());

	let prior = app.checkpoint();
	drop(app);
	let mut reopened = track.open();
	assert!(!reopened.launch());
	let current = reopened.checkpoint();
	assert!(reopened.request(prior).is_err());
	reopened.request(current).unwrap();
}

#[test]
fn a_grant_during_reconciliation_keeps_the_hold_even_after_settlement_and_restart() {
	let track = Track::new();
	let mut app = track.open();
	assert!(!app.launch());
	let stale = app.checkpoint();
	let edit = app
		.request(json!({"work":"unsaved","sensitive":false}))
		.unwrap();
	assert!(app.request(json!({"work":"capture_recovery"})).is_err());
	app.request(json!({"work":"completed","token":edit["token"]}))
		.unwrap();
	assert!(app.request(stale).is_err());
	assert!(
		app.request(json!({"work":"acknowledge_recovery","token":edit["token"]}))
			.is_err()
	);
	let pending = app.checkpoint();
	let operation = app
		.request(json!({"work":"in_flight","sensitive":true}))
		.unwrap();
	assert!(app.request(pending).is_err());
	app.request(json!({"work":"completed","token":operation["token"]}))
		.unwrap();
	drop(app);

	track.sync(1, Requirement::Optional);
	let mut app = track.open();
	assert!(!app.launch());
	let record = std::path::Path::new(&track.directory).join("rollout.json");
	let before = fs::read(&record).unwrap();
	let current = app.checkpoint();
	assert_eq!(fs::read(&record).unwrap(), before);
	assert!(app.notice().is_null());
	let safe = app.request(json!({"work":"safe_point"})).unwrap();
	assert_eq!(safe["decision"]["action"], "save_or_recover");
	assert_eq!(safe["decision"]["prompt"], true);

	app.request(current).unwrap();
	assert!(app.notice().is_string());
	assert!(!app.launch());
	drop(app);
	assert!(track.open().launch());
}

#[test]
fn overlapping_work_survives_completion_and_restart_until_explicit_checkpoint() {
	let track = Track::new();
	let mut app = track.open();
	assert!(!app.launch());
	let edit = app
		.request(json!({"work":"unsaved","sensitive":false}))
		.unwrap();
	let payment = app
		.request(json!({"work":"in_flight","sensitive":true}))
		.unwrap();
	assert!(edit["decision"].is_null());
	assert_ne!(edit["token"], payment["token"]);
	let complete = json!({"work":"completed","token":payment["token"]});
	app.request(complete.clone()).unwrap();
	assert!(app.request(complete.clone()).is_err());
	let saved = json!({"work":"saved_or_recovered"});
	assert!(app.request(saved.clone()).is_err());
	app.request(json!({"work":"completed","token":edit["token"]}))
		.unwrap();
	drop(app);
	track.sync(1, Requirement::Optional);
	let mut app = track.open();
	assert!(!app.launch());
	let safe = json!({"work":"safe_point"});
	assert!(app.notice().is_null());
	assert!(app.notice().is_null());
	assert_eq!(
		app.request(safe.clone()).unwrap()["decision"],
		json!({"action":"save_or_recover","urgency":"optional","prompt":true})
	);
	assert_eq!(
		app.request(safe.clone()).unwrap()["decision"]["prompt"],
		false
	);
	let token = app
		.request(json!({"work":"in_flight","sensitive":true}))
		.unwrap()["token"]
		.clone();
	assert!(app.request(complete).is_err());
	assert_eq!(app.request(safe).unwrap()["decision"]["action"], "defer");
	assert!(app.notice().is_null());
	app.request(json!({"work":"completed","token":token}))
		.unwrap();
	app.snooze(u64::MAX);
	assert_eq!(app.request(saved).unwrap()["decision"]["action"], "defer");
	assert!(app.notice().is_null());
	drop(app);
	let mut app = track.open();
	assert!(!app.launch());
	app.snooze(0);
	let bytes = fs::read(track.root.path().join("1.lkb")).unwrap();
	let hash = read_container(&bytes).unwrap().manifest.bundle_hash();
	assert_eq!(app.notice(), hash);
	assert_eq!(app.notice(), hash);
	assert_eq!(
		app.request(json!({"work":"safe_point"})).unwrap()["decision"]["action"],
		"activate"
	);
	assert!(!app.launch());
	drop(app);
	assert!(track.open().launch());
}

#[test]
fn interrupted_work_holds_an_already_staged_trial_and_failed_writes_never_admit_work() {
	let track = Track::new();
	let mut app = track.open();
	assert!(!app.launch());
	app.snooze(u64::MAX);
	drop(app);
	track.sync(1, Requirement::Optional);
	let mut app = track.open();
	assert!(!app.launch());
	app.snooze(0);
	let begin = json!({"work":"in_flight", "sensitive":false});
	assert!(app.notice().is_string());
	let first = app.request(begin.clone()).unwrap();
	assert!(app.notice().is_null());
	assert!(first["token"].is_string());
	drop(app);

	let mut app = track.open();
	assert!(!app.launch());
	let second = app.request(begin.clone()).unwrap();
	assert_ne!(second["token"], first["token"]);
	assert!(
		app.request(json!({"work":"completed", "token":first["token"]}))
			.is_err()
	);
	assert!(app.request(json!({"work":"saved_or_recovered"})).is_err());
	app.request(json!({"work":"completed", "token":second["token"]}))
		.unwrap();
	app.request(json!({"work":"saved_or_recovered"})).unwrap();

	// Occupy the pending record path so a new dirty marker cannot be committed.
	fs::create_dir(std::path::Path::new(&track.directory).join("rollout.next")).unwrap();
	assert!(app.request(begin).is_err());
}

#[test]
fn passive_notice_requires_a_valid_current_authorization_and_a_verified_download() {
	let track = Track::new();
	let bundle = track.bundle(1);
	track.publish(bundle.clone(), 1, Status::Running, Requirement::Optional);
	let mut app = track.open();
	let hash = app.notice().as_str().unwrap().to_owned();
	drop(app);
	track.publish(bundle.clone(), 2, Status::Paused, Requirement::Optional);
	let mut app = track.open();
	assert!(!app.launch());
	assert!(app.notice().is_null());
	drop(app);
	track.publish(bundle, 3, Status::Running, Requirement::Optional);
	let mut app = track.open();
	assert_eq!(app.notice(), hash);
	let releases = std::path::Path::new(&track.directory).join("releases");
	fs::remove_dir_all(releases.join(hash)).unwrap();
	assert!(app.request(json!({"work":"notice"})).is_err());
}

#[test]
fn security_deadline_only_denies_new_sensitive_work_and_requires_confirmed_store_access() {
	let track = Track::new();
	let requirement = |deadline_unix| Requirement::Security {
		minimum_native: Some(ReleaseVersion {
			version: Version::new(1, 0, 0),
			build: 2,
		}),
		minimum_bundle: None,
		deadline_unix,
	};
	track.sync(1, requirement(4_000_000_000));
	let mut app = track.open();
	assert!(!app.launch());
	let begin = json!({"work":"in_flight","sensitive":true});
	let grace = app.request(begin.clone()).unwrap();
	assert!(grace["token"].is_string());
	assert_eq!(grace["decision"]["urgency"], "grace");
	assert_eq!(grace["decision"]["deadline_unix"], 4_000_000_000_u64);
	drop(app);
	track.sync(2, requirement(1));
	let mut app = track.open();
	assert!(!app.launch());
	let blocked = app.request(begin).unwrap();
	assert!(blocked.get("token").is_none());
	assert_eq!(
		blocked["decision"],
		json!({"action":"recovery","urgency":"restrict_new_sensitive_operations","prompt":false})
	);
	let edit = app
		.request(json!({"work":"unsaved","sensitive":false}))
		.unwrap();
	assert!(edit["token"].is_string());
	app.request(json!({"work":"completed","token":edit["token"]}))
		.unwrap();
	app.request(json!({"work":"saved_or_recovered"})).unwrap();
	app.snooze(u64::MAX);
	assert_eq!(
		app.request(json!({"work":"safe_point","connectivity":"online"}))
			.unwrap()["decision"]["action"],
		"recovery"
	);
	let store = json!({"work":"safe_point","connectivity":"store_available"});
	assert!(app.notice().is_null());
	let offer = app.request(store.clone()).unwrap();
	assert_eq!(offer["decision"]["action"], "upgrade_via_store");
	assert_eq!(offer["decision"]["prompt"], true);
	assert_eq!(app.request(store).unwrap()["decision"]["prompt"], false);
}

#[test]
fn invalid_observations_fail_without_consuming_outputs_and_legacy_has_no_decision() {
	let (_root, config, embedded, directory) = fixture();
	let mut app = Owner(open_fixture(&config, &embedded, &directory));
	let mut output = MaybeUninit::uninit();
	// SAFETY: No invalid inputs may be dereferenced. No output is consumed on failure.
	unsafe {
		assert_eq!(
			lk_updates_observe_rollout(ptr::null_mut(), ptr::null(), 0, output.as_mut_ptr()),
			-1
		);
		assert_eq!(lk_updates_snooze_rollout_until(ptr::null_mut(), 1), -1);
		assert_eq!(
			lk_updates_observe_rollout(app.0, ptr::null(), 1, output.as_mut_ptr()),
			-1
		);
		assert_eq!(
			lk_updates_observe_rollout(app.0, ptr::null(), usize::MAX, output.as_mut_ptr()),
			-1
		);
		assert_eq!(
			lk_updates_observe_rollout(app.0, ptr::null(), 0, ptr::null_mut()),
			-1
		);
	}
	for request in [
		json!({"work":"notice","token":"stale"}),
		json!({"work":"notice","connectivity":"online"}),
		json!({"work":"in_flight"}),
		json!({"work":"completed"}),
		json!({"work":"saved_or_recovered","token":"stale"}),
		json!({"work":"running","connectivity":"unknown"}),
	] {
		assert!(app.request(request).is_err());
	}
	app.snooze(1);
	assert!(app.notice().is_null());
	assert!(!app.launch());
	assert!(app.request(json!({"work":"capture_recovery"})).is_err());
	assert_eq!(
		app.request(json!({"work":"running"})).unwrap(),
		json!({"decision":null})
	);
}
