//! Native installed-release lifecycle: signed bytes, durable trial markers,
//! stale callbacks, compatibility, and offline recovery.

use std::fs;

use leptoskit_codepush::ChannelIndex;
use leptoskit_codepush::CodePushClient;
use leptoskit_codepush::CodePushError;
use leptoskit_codepush::ProvenanceConfiguration;
use leptoskit_codepush::ReleaseApprovals;
use leptoskit_codepush::ReleaseSigningKey;
use leptoskit_codepush::SignedApproval;
use leptoskit_codepush::SourceApproval;
use leptoskit_codepush::Transport;
use leptoskit_codepush::TrustedKeys;
use leptoskit_codepush::bundle_directory_as;
use leptoskit_codepush::installed::InstalledBundles;
use leptoskit_codepush::installed::MAX_BUNDLE_BYTES;
use leptoskit_codepush::installed::NativeTrack;
use leptoskit_codepush::installed::RuntimeContract;
use leptoskit_codepush::installed::UpdateConfiguration;
use leptoskit_codepush::installed::UpdateStatus;
use leptoskit_codepush::layout::INDEX_FORMAT_VERSION;
use leptoskit_codepush::read_container;
use leptoskit_codepush::rollout::*;
use semver::Version;

// Two valid modules: the replacement has an authenticated custom section.
const BASELINE: &[u8] = b"\0asm\x01\0\0\0";
const REPLACEMENT: &[u8] = b"\0asm\x01\0\0\0\0\x03\x01v2";

fn publisher() -> ReleaseSigningKey {
	ReleaseSigningKey::from_seed(&[19; 32])
}

fn contract() -> RuntimeContract {
	RuntimeContract {
		abi: 1,
		shell: "counter-shell-v1".to_owned(),
		plugins: vec!["clipboard".to_owned()],
		format_version: None,
		requirements: None,
		host: None,
	}
}

fn configuration() -> UpdateConfiguration {
	UpdateConfiguration {
		enabled: true,
		app: "counter".to_owned(),
		channel: "production".to_owned(),
		track: None,
		server: "https://updates.example".to_owned(),
		public_keys: vec![publisher().public_key().to_hex()],
		runtime: contract(),
		allow_http: false,
		provenance: None,
		activation: None,
	}
}

fn bundle(build: u64, wasm: Option<&[u8]>, runtime: Option<&[u8]>) -> Vec<u8> {
	bundle_on("production", Version::new(1, 0, 0), build, wasm, runtime)
}

fn bundle_on(
	channel: &str,
	version: Version,
	build: u64,
	wasm: Option<&[u8]>,
	runtime: Option<&[u8]>,
) -> Vec<u8> {
	let temporary = tempfile::tempdir().expect("bundle directory");
	let source = temporary.path().join("source");
	let output = temporary.path().join("app.lkb");
	fs::create_dir(&source).expect("source");

	if let Some(wasm) = wasm {
		fs::write(source.join("app.wasm"), wasm).expect("module");
	}

	if let Some(runtime) = runtime {
		fs::write(source.join("runtime.json"), runtime).expect("descriptor");
	}

	bundle_directory_as(&source, &output, "counter", channel, version, build).expect("bundle");
	fs::read(output).expect("container")
}

fn native_bundle(build: u64, wasm: &[u8]) -> Vec<u8> {
	bundle(
		build,
		Some(wasm),
		Some(&serde_json::to_vec(&contract()).expect("runtime")),
	)
}

struct Registry {
	index: ChannelIndex,
	rollout: Option<SignedRollout>,
	container: Vec<u8>,
	/// The release's approvals file; a 404 without one.
	approvals: Option<Vec<u8>>,
	interrupt: bool,
	/// Every URL fetched, in order.
	fetched: Vec<String>,
}

impl Registry {
	fn governed(container: Vec<u8>, revision: u64) -> Self {
		let mut registry = Self::new(container);
		registry.control(running(revision));
		registry
	}

	fn control(&mut self, policy: Rollout) {
		self.index.format_version = 2;
		self.rollout = Some(policy.sign(&self.index.manifest, &publisher()).unwrap());
	}

	fn index_bytes(&self) -> Vec<u8> {
		let mut index = serde_json::to_value(&self.index).unwrap();

		if let Some(control) = &self.rollout {
			index["rollout"] = serde_json::to_value(control).unwrap();
		}

		serde_json::to_vec(&index).unwrap()
	}

	fn new(container: Vec<u8>) -> Self {
		let parsed = read_container(&container).expect("container");
		let signature = publisher().sign(&parsed.manifest);
		Self {
			rollout: None,
			index: ChannelIndex {
				format_version: INDEX_FORMAT_VERSION,
				manifest: parsed.manifest,
				signature: Some(signature),
			},
			container,
			approvals: None,
			interrupt: false,
			fetched: Vec::new(),
		}
	}
}

impl Transport for Registry {
	fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
		self.fetched.push(url.to_owned());

		if url.ends_with("/index.json") {
			return Ok(self.index_bytes());
		}

		if url.contains("/approvals/") {
			return self
				.approvals
				.clone()
				.ok_or_else(|| CodePushError::NotFound(url.to_owned()));
		}

		if self.interrupt {
			return Err(CodePushError::Transport("interrupted download".to_owned()));
		}

		Ok(self.container.clone())
	}
}

#[test]
fn confirmed_candidate_survives_offline_restart_with_original_signature() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let replacement = native_bundle(1, REPLACEMENT);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let original = installed.launch().expect("baseline");
	assert_eq!(original.wasm, BASELINE);
	assert!(!original.metadata.candidate);

	let report = installed
		.sync_with(&mut Registry::new(replacement))
		.expect("download");
	assert_eq!(report.status, UpdateStatus::Staged);
	// A late healthy baseline callback must not discard the newly downloaded
	// trial.
	installed
		.confirm(&original.metadata.receipt)
		.expect("baseline ready");
	let candidate = installed.launch().expect("trial");
	assert_eq!(candidate.wasm, REPLACEMENT);
	assert!(candidate.metadata.candidate);
	installed
		.confirm(&candidate.metadata.receipt)
		.expect("healthy first frame");
	installed
		.confirm(&candidate.metadata.receipt)
		.expect("idempotent confirmation");

	drop(installed);

	let mut offline =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("offline open");
	let launch = offline.launch().expect("offline launch");
	assert_eq!(launch.wasm, REPLACEMENT);
	assert_eq!(launch.metadata.build, 1);
	assert!(!launch.metadata.candidate);
}

#[test]
fn replacement_owner_cannot_interrupt_a_live_update_or_erase_its_confirmation() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let (started, waiting) = std::sync::mpsc::channel();
	let (resume, proceed) = std::sync::mpsc::channel();

	struct DelayedRegistry {
		registry: Registry,
		started: std::sync::mpsc::Sender<()>,
		proceed: std::sync::mpsc::Receiver<()>,
		paused: bool,
	}

	impl Transport for DelayedRegistry {
		fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
			if !self.paused && !url.ends_with("/index.json") {
				self.paused = true;
				self.started.send(()).expect("download started");
				self.proceed.recv().expect("resume download");
			}

			self.registry.fetch(url)
		}
	}

	let registry = DelayedRegistry {
		registry: Registry::new(native_bundle(1, REPLACEMENT)),
		started,
		proceed,
		paused: false,
	};
	let worker = std::thread::spawn(move || {
		let mut registry = registry;
		installed.sync_with(&mut registry).expect("stage");
		let trial = installed.launch().expect("trial");
		(installed, trial)
	});
	waiting.recv().expect("download paused");
	let during_download = InstalledBundles::open(directory.path(), &baseline, configuration());
	// Always unblock and join the worker, including when the regression fails.
	resume.send(()).expect("resume");
	let (mut installed, trial) = worker.join().expect("update worker");
	assert!(
		matches!(during_download, Err(CodePushError::Activation(ref message)) if message.contains("already owned"))
	);
	let state = fs::read(directory.path().join("state.json")).expect("trial state");

	assert!(matches!(
		InstalledBundles::open(directory.path(), &baseline, configuration()),
		Err(CodePushError::Activation(message)) if message.contains("already owned")
	));
	assert_eq!(
		fs::read(directory.path().join("state.json")).unwrap(),
		state
	);
	installed.confirm(&trial.metadata.receipt).expect("confirm");
	drop(installed);

	let mut replacement =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("replacement");
	let launch = replacement.launch().expect("confirmed release");
	assert_eq!(launch.wasm, REPLACEMENT);
	assert!(!launch.metadata.candidate);
}

#[test]
fn failed_open_releases_the_directory_for_retry() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let selector = directory.path().join("state.json");
	fs::create_dir(&selector).expect("prevent selector reads");
	assert!(matches!(
		InstalledBundles::open(directory.path(), &baseline, configuration()),
		Err(CodePushError::Io(_))
	));
	fs::remove_dir(selector).expect("repair storage");
	let _retry =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("retry");
}

#[cfg(unix)]
#[test]
fn directory_aliases_share_ownership_but_other_stores_remain_independent() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let path = directory.path().join("store");
	let alias = directory.path().join("alias");
	let owner = InstalledBundles::open(&path, &baseline, configuration()).expect("owner");
	std::os::unix::fs::symlink(&path, &alias).expect("alias");
	assert!(matches!(
		InstalledBundles::open(&alias, &baseline, configuration()),
		Err(CodePushError::Activation(message)) if message.contains("already owned")
	));
	let _independent =
		InstalledBundles::open(&directory.path().join("other"), &baseline, configuration())
			.expect("independent");
	drop(owner);
	let _replacement =
		InstalledBundles::open(&alias, &baseline, configuration()).expect("replacement");
}

#[test]
fn ready_survives_restart_but_an_unconfirmed_trial_recovers_and_stays_refused() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let replacement = native_bundle(1, REPLACEMENT);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	installed
		.sync_with(&mut Registry::new(replacement.clone()))
		.expect("stage");
	drop(installed);

	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("ready reopen");
	let trial = installed.launch().expect("ready trial");
	assert!(trial.metadata.candidate);
	assert_eq!(trial.wasm, REPLACEMENT);
	drop(installed);

	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("crash reopen");
	assert!(
		installed
			.recovery_diagnostic()
			.expect("recovery reason")
			.contains("unconfirmed")
	);
	assert_eq!(installed.launch().expect("fallback").wasm, BASELINE);
	assert!(installed.confirm(&trial.metadata.receipt).is_err());
	// The registry still offers the failed release: the device stays on its
	// working release without downloading it again.
	let mut replay = Registry::new(replacement);
	let report = installed
		.sync_with(&mut replay)
		.expect("failed bundle replay");
	assert_eq!((report.status, report.build), (UpdateStatus::Current, 0));

	assert_eq!(
		replay.fetched,
		["https://updates.example/counter/production/index.json"],
		"only the index is fetched"
	);
	assert_eq!(
		installed
			.sync_with(&mut Registry::new(native_bundle(2, REPLACEMENT)))
			.expect("a fixed release may follow")
			.status,
		UpdateStatus::Staged
	);
}

#[test]
fn explicit_rejection_preserves_last_confirmed_download_and_stale_callbacks_fail() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	installed
		.sync_with(&mut Registry::new(native_bundle(1, REPLACEMENT)))
		.expect("stage first");
	let working = installed.launch().expect("first trial");
	installed
		.confirm(&working.metadata.receipt)
		.expect("first ready");
	installed
		.sync_with(&mut Registry::new(native_bundle(2, BASELINE)))
		.expect("stage bad startup");

	let bad = installed.launch().expect("second trial");
	assert!(installed.confirm(&working.metadata.receipt).is_err());
	installed
		.reject(&bad.metadata.receipt)
		.expect("native host reports startup failure");
	installed
		.reject(&bad.metadata.receipt)
		.expect("idempotent reject");
	assert!(installed.confirm(&bad.metadata.receipt).is_err());
	let fallback = installed.launch().expect("working fallback");
	assert_eq!(fallback.wasm, REPLACEMENT);
	assert_eq!(fallback.metadata.build, 1);

	assert!(!fallback.metadata.candidate);
	assert!(
		installed.reject(&fallback.metadata.receipt).is_err(),
		"working baseline failure must surface"
	);
}

#[test]
fn incompatible_or_missing_native_contract_and_entry_never_become_ready() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let mut incompatible_abi = contract();
	incompatible_abi.abi = 2;
	let mut incompatible_shell = contract();
	incompatible_shell.shell = "other-shell".to_owned();

	let mut missing_plugin = contract();
	missing_plugin.plugins.push("camera".to_owned());
	let descriptors = [
		serde_json::to_vec(&incompatible_abi).expect("abi"),
		serde_json::to_vec(&incompatible_shell).expect("shell"),
		serde_json::to_vec(&missing_plugin).expect("plugin"),
		br#"{"abi":1,"shell":"counter-shell-v1","plugins":[],"future":true}"#.to_vec(),
	];

	for descriptor in descriptors {
		let bytes = bundle(1, Some(REPLACEMENT), Some(&descriptor));
		assert!(installed.sync_with(&mut Registry::new(bytes)).is_err());
		assert_eq!(
			installed.launch().expect("unchanged baseline").wasm,
			BASELINE
		);
	}

	let runtime = serde_json::to_vec(&contract()).expect("runtime");

	for bytes in [
		bundle(1, Some(REPLACEMENT), None),
		bundle(1, None, Some(&runtime)),
		bundle(1, Some(b"not wasm"), Some(&runtime)),
	] {
		assert!(installed.sync_with(&mut Registry::new(bytes)).is_err());
		assert_eq!(
			installed
				.launch()
				.expect("unchanged baseline")
				.metadata
				.build,
			0
		);
	}
}

#[test]
fn an_incompatible_release_is_downloaded_once() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let mut incompatible = contract();
	incompatible.shell = "other-shell".to_owned();
	let runtime = serde_json::to_vec(&incompatible).expect("runtime");
	let mut registry = Registry::new(bundle(1, Some(REPLACEMENT), Some(&runtime)));

	assert!(installed.sync_with(&mut registry).is_err());
	// The signed container fails the same way every time, so later checks
	// read only the index instead of downloading it again.
	for _ in 0..2 {
		let report = installed.sync_with(&mut registry).expect("current");
		assert_eq!(report.status, UpdateStatus::Current);
	}

	drop(installed);
	let mut reopened =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	reopened.sync_with(&mut registry).expect("current");

	let downloads = registry
		.fetched
		.iter()
		.filter(|url| url.ends_with("/release.lkb"))
		.count();
	assert_eq!(downloads, 1, "{:?}", registry.fetched);

	// A new store build may support it, so the record does not outlive the
	// build that rejected it.
	let upgraded = native_bundle(0, b"\0asm\x01\0\0\0\0\x03\x01v0");
	drop(reopened);
	let mut upgraded =
		InstalledBundles::open(directory.path(), &upgraded, configuration()).expect("upgrade");
	assert!(upgraded.sync_with(&mut registry).is_err());
	let downloads = registry
		.fetched
		.iter()
		.filter(|url| url.ends_with("/release.lkb"))
		.count();
	assert_eq!(downloads, 2, "{:?}", registry.fetched);
}

#[test]
fn interrupted_download_and_invalid_signature_leave_no_trial() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let mut interrupted = Registry::new(native_bundle(1, REPLACEMENT));
	interrupted.interrupt = true;
	assert!(installed.sync_with(&mut interrupted).is_err());
	let mut forged = Registry::new(native_bundle(1, REPLACEMENT));

	forged
		.index
		.signature
		.as_mut()
		.expect("signature")
		.signature = "00".repeat(64);
	assert!(matches!(
		installed.sync_with(&mut forged),
		Err(CodePushError::BadSignature(_))
	));
	let mut changed = Registry::new(native_bundle(1, REPLACEMENT));
	changed.container = native_bundle(2, REPLACEMENT);
	assert!(matches!(
		installed.sync_with(&mut changed),
		Err(CodePushError::HashMismatch { .. })
	));
	drop(installed);

	let mut reopened =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	assert_eq!(reopened.launch().expect("baseline").metadata.build, 0);
}

#[test]
fn offline_tampering_and_unknown_selector_recover_with_diagnostic() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let replacement = native_bundle(1, REPLACEMENT);
	let id = read_container(&replacement)
		.expect("parse")
		.manifest
		.bundle_hash();
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	installed
		.sync_with(&mut Registry::new(replacement))
		.expect("stage");
	let trial = installed.launch().expect("trial");

	installed.confirm(&trial.metadata.receipt).expect("confirm");
	drop(installed);
	fs::write(
		directory
			.path()
			.join("releases")
			.join(id)
			.join("release.sig"),
		b"{}",
	)
	.expect("tamper");
	let mut recovered =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("fallback");
	assert!(recovered.recovery_diagnostic().is_some());
	assert_eq!(recovered.launch().expect("baseline").wasm, BASELINE);
	drop(recovered);

	fs::write(directory.path().join("state.json"), br#"{"format":123}"#).expect("unknown selector");
	let mut recovered = InstalledBundles::open(directory.path(), &baseline, configuration())
		.expect("selector recovery");
	assert!(
		recovered
			.recovery_diagnostic()
			.expect("diagnostic")
			.contains("invalid installed selector")
	);
	assert_eq!(recovered.launch().expect("baseline").metadata.build, 0);
}

#[test]
fn newer_store_baseline_supersedes_confirmed_and_ready_downloads() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	installed
		.sync_with(&mut Registry::new(native_bundle(1, REPLACEMENT)))
		.expect("stage");
	let launch = installed.launch().expect("trial");
	installed
		.confirm(&launch.metadata.receipt)
		.expect("confirm");
	installed
		.sync_with(&mut Registry::new(native_bundle(2, REPLACEMENT)))
		.expect("stage next");

	drop(installed);
	let newer = native_bundle(3, BASELINE);
	let mut upgraded =
		InstalledBundles::open(directory.path(), &newer, configuration()).expect("store upgrade");
	let launch = upgraded.launch().expect("new store baseline");
	assert_eq!(launch.wasm, BASELINE);
	assert_eq!(launch.metadata.build, 3);
	assert!(!launch.metadata.candidate);
}

#[test]
fn disabled_updates_need_no_keys_and_make_no_transport_calls() {
	struct Unreachable;
	impl Transport for Unreachable {
		fn fetch(&mut self, _: &str) -> Result<Vec<u8>, CodePushError> {
			panic!("disabled transport")
		}
	}
	let directory = tempfile::tempdir().expect("installed");
	let mut config = configuration();
	config.enabled = false;
	config.public_keys.clear();
	let mut installed =
		InstalledBundles::open(directory.path(), &native_bundle(0, BASELINE), config)
			.expect("disabled baseline");
	assert_eq!(
		installed
			.sync_with(&mut Unreachable)
			.expect("disabled check")
			.status,
		UpdateStatus::Current
	);
}

#[test]
fn download_verification_does_not_advance_client_running_version() {
	let mut client = CodePushClient::new(
		Registry::new(native_bundle(1, REPLACEMENT)),
		"https://updates.example",
		"counter",
		"production",
		Version::new(1, 0, 0),
		0,
		native_bundle(0, BASELINE),
		TrustedKeys::new([publisher().public_key()]).expect("keys"),
	);
	assert_eq!(
		client
			.download_verified()
			.expect("verified")
			.expect("new release")
			.manifest
			.build,
		1
	);
	assert_eq!(client.current_version(), &Version::new(1, 0, 0));
	// Asking again must still request build 0 and accept the same signed offer.
	assert!(client.download_verified().expect("check again").is_some());
}

#[cfg(all(feature = "http", feature = "server"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_axum_tcp_download_activation_and_offline_restart() {
	let temporary = tempfile::tempdir().expect("fixture");
	let source = temporary.path().join("replacement");
	fs::create_dir(&source).expect("source");
	fs::write(source.join("app.wasm"), REPLACEMENT).expect("module");
	fs::write(
		source.join("runtime.json"),
		serde_json::to_vec(&contract()).expect("descriptor"),
	)
	.expect("runtime");
	let store =
		leptoskit_codepush::ReleaseStore::open(temporary.path().join("registry")).expect("store");
	store
		.ingest_directory(
			&publisher(),
			"counter",
			"production",
			&Version::new(1, 0, 0),
			1,
			&source,
			false,
		)
		.expect("publish");

	let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
		.await
		.expect("bind");
	let address = listener.local_addr().expect("address");
	let server = tokio::spawn(async move {
		axum::serve(listener, leptoskit_codepush::codepush_router(store))
			.await
			.expect("serve");
	});
	let installed_path = temporary.path().join("installed");
	let mut config = configuration();
	config.server = format!("http://{address}");
	config.allow_http = true;
	let (baseline, config) = tokio::task::spawn_blocking(move || {
		let baseline = native_bundle(0, BASELINE);
		let mut installed =
			InstalledBundles::open(&installed_path, &baseline, config.clone()).expect("open");
		assert_eq!(
			installed.sync().expect("real HTTP stage").status,
			UpdateStatus::Staged
		);
		let launch = installed.launch().expect("activate");
		assert_eq!(launch.wasm, REPLACEMENT);
		installed
			.confirm(&launch.metadata.receipt)
			.expect("first frame");
		(baseline, config)
	})
	.await
	.expect("worker");

	server.abort();
	let mut offline =
		InstalledBundles::open(&temporary.path().join("installed"), &baseline, config)
			.expect("offline reopen");
	let launch = offline.launch().expect("offline launch");
	assert_eq!(launch.wasm, REPLACEMENT);
	assert!(!launch.metadata.candidate);
}

#[cfg(feature = "http")]
#[test]
fn production_http_transport_rejects_cleartext_and_non_http_schemes() {
	let mut transport = leptoskit_codepush::installed::HttpTransport::new(false);

	for url in [
		"http://127.0.0.1:1",
		"file:///private/app.lkb",
		"ftp://example.com",
	] {
		assert!(
			transport
				.fetch(url)
				.expect_err("scheme")
				.to_string()
				.contains("HTTPS")
		);
	}
}

#[test]
fn failure_while_confirm_result_is_in_flight_restores_previous_selection() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	installed
		.sync_with(&mut Registry::new(native_bundle(1, REPLACEMENT)))
		.expect("stage");
	let trial = installed.launch().expect("trial");
	installed
		.confirm(&trial.metadata.receipt)
		.expect("disk confirmation wins worker race");
	installed
		.reject(&trial.metadata.receipt)
		.expect("UI refused handoff before confirmation callback");

	assert!(installed.confirm(&trial.metadata.receipt).is_err());
	drop(installed);
	let mut reopened =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("restart");
	assert_eq!(
		reopened.launch().expect("working baseline").metadata.build,
		0
	);
}

#[test]
fn previous_confirmation_cannot_be_rejected_after_another_launch_or_restart() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	installed
		.sync_with(&mut Registry::new(native_bundle(1, REPLACEMENT)))
		.expect("stage");
	let trial = installed.launch().expect("trial");
	installed.confirm(&trial.metadata.receipt).expect("confirm");
	drop(installed);

	let mut reopened =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("restart");
	assert!(
		reopened.reject(&trial.metadata.receipt).is_err(),
		"live rollback marker never persists"
	);
	let next = reopened.launch().expect("next launch");
	assert_ne!(trial.metadata.receipt, next.metadata.receipt);
	assert!(reopened.reject(&trial.metadata.receipt).is_err());
	assert_eq!(next.metadata.build, 1);
}

/// Stages and confirms `container`, the way a host does after a healthy frame.
fn install(installed: &mut InstalledBundles, container: Vec<u8>) {
	installed
		.sync_with(&mut Registry::new(container))
		.expect("stage");
	let trial = installed.launch().expect("trial");
	installed.confirm(&trial.metadata.receipt).expect("confirm");
}

fn release_entries(directory: &std::path::Path) -> usize {
	fs::read_dir(directory.join("releases"))
		.expect("releases")
		.count()
}

fn edit_state(directory: &std::path::Path, edit: impl FnOnce(&mut serde_json::Value)) {
	let path = directory.join("state.json");
	let mut state: serde_json::Value =
		serde_json::from_slice(&fs::read(&path).expect("state")).expect("state json");
	edit(&mut state);
	fs::write(path, serde_json::to_vec(&state).expect("state json")).expect("write state");
}

#[test]
fn truncated_download_stores_nothing_and_keeps_the_working_release() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let full = native_bundle(1, REPLACEMENT);

	for cut in [0, 8, full.len() / 2, full.len() - 1] {
		let mut truncated = Registry::new(full.clone());
		truncated.container.truncate(cut);

		assert!(
			installed.sync_with(&mut truncated).is_err(),
			"a container cut at {cut} bytes must not stage"
		);
	}

	assert_eq!(release_entries(directory.path()), 0);
	let launch = installed.launch().expect("working release");
	assert_eq!(launch.wasm, BASELINE);
	assert!(!launch.metadata.candidate);
	assert_eq!(
		installed
			.sync_with(&mut Registry::new(full))
			.expect("a complete retry")
			.status,
		UpdateStatus::Staged
	);
}

#[test]
fn signed_downgrades_and_replays_are_up_to_date() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, native_bundle(2, REPLACEMENT));

	for older in [native_bundle(1, BASELINE), native_bundle(2, REPLACEMENT)] {
		let report = installed
			.sync_with(&mut Registry::new(older))
			.expect("validly signed older release");
		assert_eq!(report.status, UpdateStatus::Current);

		assert_eq!(report.build, 2);
	}

	let launch = installed.launch().expect("still the newer release");
	assert_eq!(launch.metadata.build, 2);
	assert!(!launch.metadata.candidate);
}

/// The stored release's id and directory.
fn release_directory(directory: &std::path::Path, container: &[u8]) -> std::path::PathBuf {
	let id = read_container(container)
		.expect("parse")
		.manifest
		.bundle_hash();
	directory.join("releases").join(id)
}

/// Makes the stored container unreadable, as an I/O error rather than
/// damaged bytes: reading a directory fails on every platform.
fn make_unreadable(release: &std::path::Path) {
	let container = release.join("release.lkb");
	fs::remove_file(&container).expect("container");
	fs::create_dir(&container).expect("unreadable container");
}

fn assert_refused(installed: &mut InstalledBundles, older: Vec<u8>) {
	let report = installed
		.sync_with(&mut Registry::new(older))
		.expect("validly signed older release");
	assert_eq!(
		(report.status, report.build),
		(UpdateStatus::Current, 0),
		"an older release must not be staged"
	);
}

#[test]
fn an_unreadable_confirmed_release_keeps_the_version_floor() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let confirmed = native_bundle(2, REPLACEMENT);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, confirmed.clone());
	drop(installed);

	make_unreadable(&release_directory(directory.path(), &confirmed));
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	assert_eq!(installed.launch().expect("store baseline").wasm, BASELINE);
	// Still validly signed, and newer than the store baseline that runs now.
	assert_refused(&mut installed, native_bundle(1, BASELINE));
	assert_eq!(
		installed
			.sync_with(&mut Registry::new(native_bundle(3, REPLACEMENT)))
			.expect("a newer release")
			.status,
		UpdateStatus::Staged
	);
}

#[test]
fn the_version_floor_survives_restarts_without_the_confirmed_release() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let confirmed = native_bundle(2, REPLACEMENT);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, confirmed.clone());
	drop(installed);

	// A damaged release is dropped and removed at the next open, so later
	// restarts have no confirmed release left to read.
	fs::write(
		release_directory(directory.path(), &confirmed).join("release.lkb"),
		b"damaged",
	)
	.expect("damage");

	for restart in 0..3 {
		let mut installed =
			InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
		assert_eq!(release_entries(directory.path()), 0, "restart {restart}");
		assert_eq!(installed.launch().expect("store baseline").wasm, BASELINE);
		assert_refused(&mut installed, native_bundle(1, BASELINE));
	}

	// Either copy alone keeps the floor.
	edit_state(directory.path(), |state| {
		state["floor"] = serde_json::Value::Null;
	});
	let mut installed = InstalledBundles::open(directory.path(), &baseline, configuration())
		.expect("floor file only");
	assert_refused(&mut installed, native_bundle(1, BASELINE));
	drop(installed);
	fs::remove_file(directory.path().join("floor.json")).expect("floor file");
	let mut installed = InstalledBundles::open(directory.path(), &baseline, configuration())
		.expect("selector copy only");
	assert_refused(&mut installed, native_bundle(1, BASELINE));
}

#[test]
fn an_older_layout_derives_its_floor_from_the_confirmed_release() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, native_bundle(2, REPLACEMENT));
	drop(installed);

	// Stores written before the floor existed have neither copy.
	fs::remove_file(directory.path().join("floor.json")).expect("floor file");
	edit_state(directory.path(), |state| {
		state.as_object_mut().expect("selector").remove("floor");
	});
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("upgrade");
	assert!(installed.recovery_diagnostic().is_none());
	let floor: serde_json::Value =
		serde_json::from_slice(&fs::read(directory.path().join("floor.json")).expect("floor"))
			.expect("floor json");
	assert_eq!(floor["build"], 2);

	let report = installed
		.sync_with(&mut Registry::new(native_bundle(1, BASELINE)))
		.expect("validly signed older release");
	assert_eq!((report.status, report.build), (UpdateStatus::Current, 2));
}

#[test]
fn a_new_store_build_starts_a_new_version_floor() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, native_bundle(5, REPLACEMENT));
	drop(installed);

	// The new store build ships at build 1, below the release confirmed on
	// the previous one; releases made for it start above its own baseline.
	let store_build = native_bundle(1, REPLACEMENT);
	let mut upgraded =
		InstalledBundles::open(directory.path(), &store_build, configuration()).expect("upgrade");
	assert_eq!(upgraded.launch().expect("store build").metadata.build, 1);
	assert_eq!(
		upgraded
			.sync_with(&mut Registry::new(native_bundle(3, BASELINE)))
			.expect("a release for the new store build")
			.status,
		UpdateStatus::Staged
	);
}

#[test]
fn a_corrupt_version_floor_still_refuses_downgrades() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let confirmed = native_bundle(2, REPLACEMENT);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, confirmed.clone());
	drop(installed);
	let floor = directory.path().join("floor.json");

	// The floor file is torn and the confirmed release can't be read: the
	// copy in the selector still holds the floor.
	fs::write(&floor, b"{\"format\":1,\"emb").expect("torn floor");
	make_unreadable(&release_directory(directory.path(), &confirmed));
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	assert!(
		installed
			.recovery_diagnostic()
			.expect("diagnostic")
			.contains("installed release rejected")
	);
	assert_refused(&mut installed, native_bundle(1, BASELINE));
	drop(installed);
	let repaired: serde_json::Value =
		serde_json::from_slice(&fs::read(&floor).expect("floor")).expect("rewritten floor");
	assert_eq!(repaired["build"], 2);

	// A floor from an unknown format is no floor to trust either, and the
	// confirmed release still bounds what installs.
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	install(&mut installed, native_bundle(3, BASELINE));
	drop(installed);
	fs::write(&floor, br#"{"format":2}"#).expect("unknown floor");
	edit_state(directory.path(), |state| {
		state["floor"] = serde_json::Value::Null;
	});
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");

	assert!(
		installed
			.recovery_diagnostic()
			.expect("diagnostic")
			.contains("invalid version floor")
	);
	let report = installed
		.sync_with(&mut Registry::new(native_bundle(2, REPLACEMENT)))
		.expect("validly signed older release");
	assert_eq!((report.status, report.build), (UpdateStatus::Current, 3));
}

#[cfg(unix)]
#[test]
fn disk_full_while_staging_keeps_the_working_release() {
	use std::os::unix::fs::PermissionsExt;

	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, native_bundle(1, REPLACEMENT));
	let releases = directory.path().join("releases");
	// Refusing writes to the release store fails the same calls a full disk
	// does: creating the release directory and its files.
	fs::set_permissions(&releases, fs::Permissions::from_mode(0o555)).expect("read only");
	let failed = installed.sync_with(&mut Registry::new(native_bundle(2, BASELINE)));

	fs::set_permissions(&releases, fs::Permissions::from_mode(0o755)).expect("writable");
	assert!(matches!(failed, Err(CodePushError::Io(_))), "{failed:?}");

	let launch = installed.launch().expect("working release");
	assert_eq!(launch.metadata.build, 1);
	assert!(!launch.metadata.candidate);
	drop(installed);
	let mut reopened =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	assert_eq!(reopened.launch().expect("working").metadata.build, 1);
	assert_eq!(
		reopened
			.sync_with(&mut Registry::new(native_bundle(2, BASELINE)))
			.expect("space is back")
			.status,
		UpdateStatus::Staged
	);
}

#[test]
fn power_loss_at_each_persistence_step_recovers_the_working_release() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, native_bundle(1, REPLACEMENT));
	let before = fs::read(directory.path().join("state.json")).expect("selector");

	// Power fails after the release files are durable but before the selector
	// names them: the orphan is ignored, and the same release stages again.
	installed
		.sync_with(&mut Registry::new(native_bundle(2, BASELINE)))
		.expect("stage");
	drop(installed);
	fs::write(directory.path().join("state.json"), &before).expect("lose selector write");
	// An interrupted selector write leaves only its temporary file behind,
	// which the next open clears away.
	let torn = directory.path().join(".state.json.4242.0.0.tmp");
	fs::write(&torn, b"{\"torn").expect("torn write");
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	assert!(!torn.exists());

	let launch = installed.launch().expect("working release");
	assert_eq!(launch.metadata.build, 1);
	assert!(!launch.metadata.candidate);
	installed
		.sync_with(&mut Registry::new(native_bundle(2, BASELINE)))
		.expect("restage over the orphan");

	// Power fails between activation and the host's confirmation.
	let trial = installed.launch().expect("trial");
	assert!(trial.metadata.candidate);
	drop(installed);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reboot");
	assert!(installed.confirm(&trial.metadata.receipt).is_err());
	let launch = installed.launch().expect("working release");
	assert_eq!(launch.metadata.build, 1);

	assert!(!launch.metadata.candidate);
}

#[test]
fn a_torn_staged_release_is_rejected_with_a_diagnostic() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let staged = native_bundle(1, REPLACEMENT);
	let id = read_container(&staged)
		.expect("parse")
		.manifest
		.bundle_hash();
	installed
		.sync_with(&mut Registry::new(staged.clone()))
		.expect("stage");
	drop(installed);

	let file = directory
		.path()
		.join("releases")
		.join(&id)
		.join("release.lkb");
	fs::write(&file, &staged[..staged.len() / 2]).expect("torn container");

	let mut recovered =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("recover");
	assert!(
		recovered
			.recovery_diagnostic()
			.expect("diagnostic")
			.contains("staged release rejected")
	);
	let launch = recovered.launch().expect("baseline");
	assert_eq!(launch.wasm, BASELINE);
	assert!(!launch.metadata.candidate);
	assert_eq!(
		recovered
			.sync_with(&mut Registry::new(staged))
			.expect("a release that failed on disk stays refused")
			.status,
		UpdateStatus::Current
	);
}

#[test]
fn startup_trap_rolls_back_and_a_second_update_still_installs() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, native_bundle(1, REPLACEMENT));

	installed
		.sync_with(&mut Registry::new(native_bundle(2, BASELINE)))
		.expect("stage the trapping release");
	let trapped = installed.launch().expect("trial");
	installed.reject(&trapped.metadata.receipt).expect("trap");
	let fallback = installed.launch().expect("rollback");
	assert_eq!(fallback.metadata.build, 1);
	assert!(!fallback.metadata.candidate);
	installed
		.confirm(&fallback.metadata.receipt)
		.expect("working release renders");

	install(&mut installed, native_bundle(3, REPLACEMENT));
	drop(installed);
	let mut reopened =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	let launch = reopened.launch().expect("second update");
	assert_eq!(launch.metadata.build, 3);
	assert!(!launch.metadata.candidate);
}

#[test]
fn staged_and_trying_states_gate_further_checks() {
	struct Unreachable;
	impl Transport for Unreachable {
		fn fetch(&mut self, _: &str) -> Result<Vec<u8>, CodePushError> {
			panic!("a staged release needs no network")
		}
	}
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	installed
		.sync_with(&mut Registry::new(native_bundle(1, REPLACEMENT)))
		.expect("stage");
	let staged = installed.sync_with(&mut Unreachable).expect("still staged");
	assert_eq!((staged.status, staged.build), (UpdateStatus::Staged, 1));

	installed.launch().expect("trial");
	assert!(
		installed
			.sync_with(&mut Unreachable)
			.expect_err("outstanding trial")
			.to_string()
			.contains("outstanding trial")
	);
}

#[test]
fn hostile_selectors_never_escape_the_release_store() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let release = native_bundle(1, REPLACEMENT);
	let confirmed = read_container(&release)
		.expect("parse")
		.manifest
		.bundle_hash();
	install(&mut installed, release);
	drop(installed);

	// A genuine signed release filed under another release's identifier.
	let impostor = "f".repeat(64);
	let releases = directory.path().join("releases");
	fs::create_dir(releases.join(&impostor)).expect("impostor");

	for file in ["release.lkb", "release.sig"] {
		fs::copy(
			releases.join(&confirmed).join(file),
			releases.join(&impostor).join(file),
		)
		.expect("copy");
	}

	edit_state(directory.path(), |state| {
		state["confirmed"] = impostor.clone().into();
	});
	let mut recovered =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("impostor");

	assert!(
		recovered
			.recovery_diagnostic()
			.expect("diagnostic")
			.contains("does not match")
	);
	assert_eq!(recovered.launch().expect("baseline").metadata.build, 0);
	drop(recovered);

	edit_state(directory.path(), |state| {
		state["confirmed"] = "../../../etc".into();
	});
	let mut recovered =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("traversal");
	assert!(
		recovered
			.recovery_diagnostic()
			.expect("diagnostic")
			.contains("invalid installed release identifier")
	);
	assert_eq!(recovered.launch().expect("baseline").metadata.build, 0);
}

#[test]
fn store_baselines_must_be_for_this_app_and_within_size_limits() {
	let directory = tempfile::tempdir().expect("installed");
	let mut other = configuration();
	other.app = "other".to_owned();
	assert!(matches!(
		InstalledBundles::open(directory.path(), &native_bundle(0, BASELINE), other),
		Err(CodePushError::WrongTarget { .. })
	));

	let oversized = vec![0; usize::try_from(MAX_BUNDLE_BYTES).expect("fits") + 1];
	assert!(
		InstalledBundles::open(directory.path(), &oversized, configuration())
			.err()
			.expect("oversized container")
			.to_string()
			.contains("container exceeds")
	);

	// Declared expansion is rejected before anything is decompressed.
	let container = native_bundle(0, BASELINE);
	let manifest_len = usize::try_from(u64::from_le_bytes(
		container[4..12].try_into().expect("length"),
	))
	.expect("fits");
	let mut manifest: serde_json::Value =
		serde_json::from_slice(&container[12..12 + manifest_len]).expect("manifest");
	manifest["files"][0]["size"] = (MAX_BUNDLE_BYTES + 1).into();
	let manifest = serde_json::to_vec(&manifest).expect("manifest");
	let mut bomb = container[..4].to_vec();
	bomb.extend((manifest.len() as u64).to_le_bytes());

	bomb.extend(&manifest);
	bomb.extend(&container[12 + manifest_len..]);
	assert!(
		InstalledBundles::open(directory.path(), &bomb, configuration())
			.err()
			.expect("declared bomb")
			.to_string()
			.contains("expanded bundle exceeds")
	);
}

#[cfg(all(feature = "http", feature = "server"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_statuses_classify_missing_failed_and_redirected_responses() {
	use axum::http::StatusCode;
	use axum::response::Redirect;
	use axum::routing::get;
	use leptoskit_codepush::installed::HttpTransport;

	let router = axum::Router::new()
		.route("/ok", get(|| async { "body" }))
		.route(
			"/broken",
			get(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
		)
		.route("/moved", get(|| async { Redirect::temporary("/ok") }));
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
		.await
		.expect("bind");
	let base = format!("http://{}", listener.local_addr().expect("address"));
	let server = tokio::spawn(async move { axum::serve(listener, router).await });
	let results = tokio::task::spawn_blocking(move || {
		let mut transport = HttpTransport::new(true);
		["ok", "missing", "broken", "moved"].map(|path| transport.fetch(&format!("{base}/{path}")))
	})
	.await
	.expect("worker");
	server.abort();

	let [ok, missing, broken, moved] = results;
	assert_eq!(ok.expect("success"), b"body");
	assert!(
		matches!(missing, Err(CodePushError::NotFound(_))),
		"{missing:?}"
	);
	assert!(
		matches!(&broken, Err(CodePushError::Transport(message)) if message.contains("500")),
		"{broken:?}"
	);
	assert!(
		matches!(&moved, Err(CodePushError::Transport(message)) if message.contains("307")),
		"redirects are never followed: {moved:?}"
	);
}

#[cfg(all(feature = "http", feature = "server"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_reads_stop_at_the_requested_bound() {
	use axum::routing::get;
	use leptoskit_codepush::installed::HttpTransport;

	let router = axum::Router::new().route("/big", get(|| async { vec![b'x'; 3 * 1024 * 1024] }));
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
		.await
		.expect("bind");
	let base = format!("http://{}", listener.local_addr().expect("address"));
	let server = tokio::spawn(async move { axum::serve(listener, router).await });
	let (bounded, unbounded) = tokio::task::spawn_blocking(move || {
		let mut transport = HttpTransport::new(true);
		let url = format!("{base}/big");
		(
			transport.fetch_within(&url, 2 * 1024 * 1024),
			transport.fetch(&url),
		)
	})
	.await
	.expect("worker");
	server.abort();

	assert!(
		matches!(&bounded, Err(CodePushError::Transport(_))),
		"{:?}",
		bounded.as_ref().map(Vec::len)
	);
	assert_eq!(
		unbounded.expect("within the bundle limit").len(),
		3 * 1024 * 1024
	);
}

#[cfg(all(feature = "http", feature = "server"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_channel_without_releases_is_up_to_date_over_real_http() {
	let temporary = tempfile::tempdir().expect("fixture");
	let store =
		leptoskit_codepush::ReleaseStore::open(temporary.path().join("registry")).expect("store");
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
		.await
		.expect("bind");
	let address = listener.local_addr().expect("address");
	let server = tokio::spawn(async move {
		axum::serve(listener, leptoskit_codepush::codepush_router(store)).await
	});
	let installed_path = temporary.path().join("installed");
	let mut config = configuration();

	config.server = format!("http://{address}");
	config.allow_http = true;
	let report = tokio::task::spawn_blocking(move || {
		InstalledBundles::open(&installed_path, &native_bundle(0, BASELINE), config)
			.expect("open")
			.sync()
	})
	.await
	.expect("worker");
	server.abort();
	assert_eq!(report.expect("empty channel").status, UpdateStatus::Current);
}

#[test]
fn a_new_store_build_supersedes_downloads_even_at_the_same_version() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, native_bundle(2, REPLACEMENT));
	installed
		.sync_with(&mut Registry::new(native_bundle(3, BASELINE)))
		.expect("stage");
	drop(installed);

	// Same app version and build number, different store-shipped code.
	let store_fix = native_bundle(0, REPLACEMENT);
	let mut upgraded =
		InstalledBundles::open(directory.path(), &store_fix, configuration()).expect("upgrade");
	let launch = upgraded.launch().expect("store build");
	assert_eq!(launch.wasm, REPLACEMENT);
	assert_eq!(launch.metadata.build, 0);
	assert!(!launch.metadata.candidate);
	assert_eq!(
		release_entries(directory.path()),
		0,
		"superseded downloads are removed"
	);
}

#[test]
fn only_the_working_and_staged_releases_stay_on_disk() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");

	for build in 1..=3 {
		install(&mut installed, native_bundle(build, REPLACEMENT));
	}

	installed
		.sync_with(&mut Registry::new(native_bundle(4, BASELINE)))
		.expect("stage the trapping release");
	let trapped = installed.launch().expect("trial");

	installed.reject(&trapped.metadata.receipt).expect("trap");
	installed
		.sync_with(&mut Registry::new(native_bundle(5, REPLACEMENT)))
		.expect("stage the next release");
	assert_eq!(
		release_entries(directory.path()),
		2,
		"the confirmed release and the staged one"
	);
	drop(installed);

	let mut reopened =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	assert_eq!(release_entries(directory.path()), 2);
	let trial = reopened.launch().expect("trial");
	reopened.confirm(&trial.metadata.receipt).expect("confirm");
	drop(reopened);
	InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	assert_eq!(release_entries(directory.path()), 1);
}

#[test]
fn deltas_cannot_rebuild_more_than_the_client_allows() {
	struct DeltaRegistry {
		index: ChannelIndex,
		delta: Vec<u8>,
		container: Vec<u8>,
	}
	impl Transport for DeltaRegistry {
		fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
			if url.ends_with("/index.json") {
				return Ok(serde_json::to_vec(&self.index)?);
			}

			if url.contains("/deltas/") {
				return Ok(self.delta.clone());
			}

			Ok(self.container.clone())
		}
	}

	let running = native_bundle(0, BASELINE);
	let target = native_bundle(1, REPLACEMENT);
	let honest = leptoskit_codepush::create_delta(&running, &target);
	// Copies the running container over and over: far more output than the
	// container it claims to rebuild.
	let hostile = leptoskit_codepush::Delta {
		ops: vec![
			leptoskit_codepush::DeltaOp::Copy {
				offset: 0,
				len: running.len() as u64,
			};
			target.len() / running.len() + 2
		],
		..honest.clone()
	};
	let client = |delta: &leptoskit_codepush::Delta, limit: u64| {
		CodePushClient::new(
			DeltaRegistry {
				index: Registry::new(target.clone()).index,
				delta: serde_json::to_vec(delta).expect("delta"),
				container: target.clone(),
			},
			"https://updates.example",
			"counter",
			"production",
			Version::new(1, 0, 0),
			0,
			running.clone(),
			TrustedKeys::new([publisher().public_key()]).expect("keys"),
		)
		.with_max_container_bytes(limit)
	};

	let generous = client(&honest, MAX_BUNDLE_BYTES)
		.download_verified()
		.expect("download")
		.expect("offer");
	assert!(generous.used_delta);
	// A delta that would rebuild more than the cap is refused before it
	// allocates, and the full download, within the cap, replaces it.
	let capped = client(&hostile, target.len() as u64)
		.download_verified()
		.expect("download")
		.expect("offer");
	assert!(!capped.used_delta);
	assert_eq!(capped.container, target);
	assert!(format!("{capped:?}").contains("container_len"));
	// A container over the cap is refused whichever way it would arrive.
	let result = client(&honest, target.len() as u64 - 1).download_verified();
	assert!(
		matches!(&result, Err(CodePushError::Malformed(message)) if message.contains("limit")),
		"{result:?}"
	);
}

#[test]
fn every_download_is_bounded_by_its_own_object_limit() {
	struct Bounded {
		index: ChannelIndex,
		delta: Vec<u8>,
		container: Vec<u8>,
		bounds: Vec<(String, u64)>,
	}
	impl Transport for Bounded {
		fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
			self.fetch_within(url, u64::MAX)
		}

		fn fetch_within(&mut self, url: &str, max_bytes: u64) -> Result<Vec<u8>, CodePushError> {
			self.bounds.push((url.to_owned(), max_bytes));

			if url.ends_with("/index.json") {
				return Ok(serde_json::to_vec(&self.index)?);
			}

			if url.contains("/deltas/") {
				return Ok(self.delta.clone());
			}

			Ok(self.container.clone())
		}
	}

	let running = native_bundle(0, BASELINE);
	let target = native_bundle(1, REPLACEMENT);
	let mut transport = Bounded {
		index: Registry::new(target.clone()).index,
		delta: b"not a delta".to_vec(),
		container: target.clone(),
		bounds: Vec::new(),
	};
	let mut client = CodePushClient::new(
		&mut transport,
		"https://updates.example",
		"counter",
		"production",
		Version::new(1, 0, 0),
		0,
		running,
		TrustedKeys::new([publisher().public_key()]).expect("keys"),
	);
	let download = client
		.download_verified()
		.expect("download")
		.expect("offer");
	assert_eq!(download.container, target);
	drop(client);
	// The unsigned index is read on every check and has the tightest bound;
	// without a configured cap, a delta or release can never be larger than
	// the biggest container a client reads.
	let bounds = &transport.bounds;

	assert_eq!(bounds.len(), 3, "{bounds:?}");

	for (url, max_bytes) in bounds {
		let expected = if url.ends_with("/index.json") {
			2 * 1024 * 1024
		} else {
			MAX_BUNDLE_BYTES
		};

		assert_eq!(*max_bytes, expected, "{url}");
	}
}

#[test]
fn a_failed_selector_write_leaves_no_temporary_file() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	// The new selector is written and synced, but cannot replace the old one.
	let selector = directory.path().join("state.json");
	fs::remove_file(&selector).expect("selector");
	fs::create_dir(&selector).expect("blocking directory");
	fs::write(selector.join("keep"), b"").expect("non-empty");

	assert!(matches!(installed.launch(), Err(CodePushError::Io(_))));
	let mut entries: Vec<_> = fs::read_dir(directory.path())
		.expect("installed")
		.map(|entry| entry.expect("entry").file_name())
		.collect();
	entries.sort();
	assert_eq!(
		entries,
		["floor.json", "installed.lock", "releases", "state.json"]
	);
}

#[test]
fn launch_falls_back_past_releases_damaged_while_running() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let confirmed = native_bundle(1, REPLACEMENT);
	let confirmed_id = read_container(&confirmed)
		.expect("parse")
		.manifest
		.bundle_hash();
	install(&mut installed, confirmed.clone());
	let staged = native_bundle(2, BASELINE);

	let staged_id = read_container(&staged)
		.expect("parse")
		.manifest
		.bundle_hash();
	installed
		.sync_with(&mut Registry::new(staged.clone()))
		.expect("stage");
	let releases = directory.path().join("releases");

	// The staged release is damaged after it was verified: the confirmed one
	// runs, and the damaged release is refused from then on.
	fs::write(releases.join(&staged_id).join("release.lkb"), b"damaged").expect("damage");
	let launch = installed.launch().expect("confirmed release");
	assert_eq!(launch.metadata.build, 1);
	assert!(!launch.metadata.candidate);
	assert!(
		installed
			.recovery_diagnostic()
			.expect("diagnostic")
			.contains("installed release rejected")
	);
	installed
		.confirm(&launch.metadata.receipt)
		.expect("renders");
	let replay = installed
		.sync_with(&mut Registry::new(staged))
		.expect("damaged release replay");
	assert_eq!((replay.status, replay.build), (UpdateStatus::Current, 1));

	// The confirmed release is damaged too: the store baseline runs.
	fs::write(releases.join(&confirmed_id).join("release.lkb"), b"damaged").expect("damage");
	let launch = installed.launch().expect("store baseline");
	assert_eq!(launch.wasm, BASELINE);
	assert_eq!(launch.metadata.build, 0);
}

#[test]
fn the_store_entry_module_is_verified_without_an_update_store() {
	let container = native_bundle(0, REPLACEMENT);
	assert_eq!(
		leptoskit_codepush::installed::entry_module(&container).expect("entry"),
		REPLACEMENT
	);
	let mut tampered = container.clone();
	let last = tampered.len() - 1;
	tampered[last] ^= 0xff;
	assert!(leptoskit_codepush::installed::entry_module(&tampered).is_err());
	assert!(
		leptoskit_codepush::installed::entry_module(&bundle(0, Some(b"not wasm"), None))
			.expect_err("not a module")
			.to_string()
			.contains("WebAssembly")
	);
	assert!(
		leptoskit_codepush::installed::entry_module(&bundle(0, None, None))
			.expect_err("no entry")
			.to_string()
			.contains("entry is missing")
	);
}

#[test]
fn a_second_launch_abandons_an_unconfirmed_trial() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let staged = native_bundle(1, REPLACEMENT);
	installed
		.sync_with(&mut Registry::new(staged.clone()))
		.expect("stage");
	let trial = installed.launch().expect("trial");
	assert!(trial.metadata.candidate);

	// The host launched again without reporting the trial's outcome.
	let fallback = installed.launch().expect("working release");
	assert_eq!(fallback.wasm, BASELINE);
	assert!(!fallback.metadata.candidate);
	assert!(
		installed
			.recovery_diagnostic()
			.expect("diagnostic")
			.contains("unconfirmed trial")
	);
	assert!(installed.confirm(&trial.metadata.receipt).is_err());
	assert_eq!(
		installed
			.sync_with(&mut Registry::new(staged))
			.expect("abandoned release replay")
			.status,
		UpdateStatus::Current
	);
}

// Source approvals: with a provenance policy, a host installs only releases
// that enough of its approvers rebuilt, file for file, from one commit of the
// policy's repository.
const REPOSITORY: &str = "https://github.com/example/counter";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const OTHER_COMMIT: &str = "89abcdef0123456789abcdef0123456789abcdef";

fn approver(seed: u8) -> ReleaseSigningKey {
	ReleaseSigningKey::from_seed(&[seed; 32])
}

/// The app's configuration, requiring `threshold` of two approvers.
fn approving_configuration(threshold: usize) -> UpdateConfiguration {
	UpdateConfiguration {
		provenance: Some(ProvenanceConfiguration {
			repository: REPOSITORY.to_owned(),
			approvers: vec![
				approver(31).public_key().to_hex(),
				approver(32).public_key().to_hex(),
			],
			threshold,
		}),
		..configuration()
	}
}

fn approval(
	signer: &ReleaseSigningKey,
	container: &[u8],
	repository: &str,
	commit: &str,
) -> SignedApproval {
	let manifest = read_container(container).expect("container").manifest;
	let statement = SourceApproval::new(&manifest, repository, commit).expect("statement");
	SignedApproval::sign(&statement, signer).expect("sign")
}

fn approvals_file(approvals: Vec<SignedApproval>) -> Vec<u8> {
	let mut file = ReleaseApprovals::empty();
	file.approvals = approvals;
	file.to_vec().expect("approvals file")
}

/// A registry serving `container` with approvals from the approvers seeded
/// `signers`, all naming [`COMMIT`].
fn approved_registry(container: Vec<u8>, signers: &[u8]) -> Registry {
	let approvals = signers
		.iter()
		.map(|seed| approval(&approver(*seed), &container, REPOSITORY, COMMIT))
		.collect();
	let mut registry = Registry::new(container);
	registry.approvals = Some(approvals_file(approvals));
	registry
}

fn stored_approvals(directory: &std::path::Path, container: &[u8]) -> std::path::PathBuf {
	let id = read_container(container)
		.expect("container")
		.manifest
		.bundle_hash();
	directory.join("releases").join(id).join("approvals.json")
}

#[test]
fn approved_releases_install_and_the_store_baseline_needs_no_approvals() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let replacement = native_bundle(1, REPLACEMENT);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, approving_configuration(2))
			.expect("open");
	// The store build is part of the installed host: nothing approves it.
	let original = installed.launch().expect("baseline");
	assert_eq!(original.wasm, BASELINE);
	installed.confirm(&original.metadata.receipt).expect("ok");

	let report = installed
		.sync_with(&mut approved_registry(replacement.clone(), &[31, 32]))
		.expect("approved release");
	assert_eq!(report.status, UpdateStatus::Staged);
	assert!(stored_approvals(directory.path(), &replacement).is_file());
	let trial = installed.launch().expect("trial");
	assert_eq!(trial.wasm, REPLACEMENT);
	installed.confirm(&trial.metadata.receipt).expect("healthy");
	drop(installed);

	// Offline, the stored approvals verify again.
	let mut offline =
		InstalledBundles::open(directory.path(), &baseline, approving_configuration(2))
			.expect("offline open");
	assert_eq!(offline.recovery_diagnostic(), None);
	assert_eq!(offline.launch().expect("offline").wasm, REPLACEMENT);
}

/// Syncs `registry` under a policy of two approvers, threshold `threshold`,
/// and checks that it fails without downloading or storing the container.
fn refused(threshold: usize, mut registry: Registry) -> CodePushError {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed = InstalledBundles::open(
		directory.path(),
		&baseline,
		approving_configuration(threshold),
	)
	.expect("open");
	let error = installed
		.sync_with(&mut registry)
		.expect_err("an unapproved release must not stage");
	assert!(
		registry
			.fetched
			.iter()
			.all(|url| !url.ends_with("release.lkb") && !url.contains("/deltas/")),
		"nothing is downloaded before approvals verify: {:?}",
		registry.fetched
	);
	assert_eq!(release_entries(directory.path()), 0, "nothing is stored");
	assert_eq!(installed.launch().expect("working").wasm, BASELINE);
	error
}

fn assert_unapproved(error: &CodePushError, approvals: usize, threshold: usize) {
	assert!(
		matches!(
			error,
			CodePushError::Unapproved { approvals: counted, threshold: required, .. }
				if *counted == approvals && *required == threshold
		),
		"expected {approvals} of {threshold} approvals, got {error}"
	);
}

#[test]
fn releases_without_enough_trusted_approvals_never_download() {
	let release = native_bundle(1, REPLACEMENT);

	// No approvals file at all.
	assert_unapproved(&refused(1, Registry::new(release.clone())), 0, 1);
	// One of the two required.
	assert_unapproved(&refused(2, approved_registry(release.clone(), &[31])), 1, 2);
	// One approver, twice, is still one approver.
	assert_unapproved(
		&refused(2, approved_registry(release.clone(), &[31, 31])),
		1,
		2,
	);

	let with = |approvals: Vec<SignedApproval>| {
		let mut registry = Registry::new(release.clone());
		registry.approvals = Some(approvals_file(approvals));
		registry
	};
	// The publisher can sign an approval, but it is not an approver.
	let by_publisher = approval(&publisher(), &release, REPOSITORY, COMMIT);
	assert_unapproved(&refused(1, with(vec![by_publisher])), 0, 1);
	// Built from somewhere else.
	let fork = approval(
		&approver(31),
		&release,
		"https://github.com/example/fork",
		COMMIT,
	);
	assert_unapproved(&refused(1, with(vec![fork])), 0, 1);
	// Approvals of another build, and of a release with other files.
	let other_build = approval(
		&approver(31),
		&native_bundle(2, REPLACEMENT),
		REPOSITORY,
		COMMIT,
	);
	let other_files = approval(
		&approver(32),
		&native_bundle(1, BASELINE),
		REPOSITORY,
		COMMIT,
	);
	assert_unapproved(&refused(1, with(vec![other_build, other_files])), 0, 1);

	// Statement bytes changed after signing.
	let mut tampered = approval(&approver(31), &release, REPOSITORY, COMMIT);
	tampered.statement = tampered.statement.replace(COMMIT, OTHER_COMMIT);
	assert_unapproved(&refused(1, with(vec![tampered])), 0, 1);
	// The publisher's release signature presented as an approval.
	let manifest = read_container(&release).expect("container").manifest;
	let release_signature = approver(31).sign(&manifest);
	let replayed = SignedApproval {
		statement: serde_json::to_string(
			&SourceApproval::new(&manifest, REPOSITORY, COMMIT).expect("statement"),
		)
		.expect("statement"),
		public_key: release_signature.public_key,
		signature: release_signature.signature,
	};
	assert_unapproved(&refused(1, with(vec![replayed])), 0, 1);
	// An approvals file that does not parse is an error too.
	let mut garbage = Registry::new(release);

	garbage.approvals = Some(b"not json".to_vec());
	refused(1, garbage);
}

#[test]
fn approvers_naming_different_commits_refuse_the_release() {
	let release = native_bundle(1, REPLACEMENT);
	let mut registry = Registry::new(release.clone());
	registry.approvals = Some(approvals_file(vec![
		approval(&approver(31), &release, REPOSITORY, COMMIT),
		approval(&approver(32), &release, REPOSITORY, OTHER_COMMIT),
	]));
	let error = refused(1, registry);
	assert!(
		matches!(&error, CodePushError::ConflictingApprovals { .. }),
		"{error}"
	);
}

#[test]
fn approval_files_inside_the_bundle_count_for_nothing() {
	let temporary = tempfile::tempdir().expect("bundle directory");
	let source = temporary.path().join("source");
	fs::create_dir_all(source.join("approvals")).expect("source");
	fs::write(source.join("app.wasm"), REPLACEMENT).expect("module");
	fs::write(
		source.join("runtime.json"),
		serde_json::to_vec(&contract()).expect("runtime"),
	)
	.expect("descriptor");
	// Real approvals of another release, under the names a host might look
	// for. Only the registry's approvals file counts.
	let approved = native_bundle(1, REPLACEMENT);
	let inside = approvals_file(vec![
		approval(&approver(31), &approved, REPOSITORY, COMMIT),
		approval(&approver(32), &approved, REPOSITORY, COMMIT),
	]);
	fs::write(source.join("approvals.json"), &inside).expect("approvals");

	fs::write(source.join("approvals/release.json"), &inside).expect("approvals");
	let output = temporary.path().join("app.lkb");
	bundle_directory_as(
		&source,
		&output,
		"counter",
		"production",
		Version::new(1, 0, 0),
		1,
	)
	.expect("bundle");
	let release = fs::read(output).expect("container");

	assert_unapproved(&refused(1, Registry::new(release.clone())), 0, 1);
	let mut registry = Registry::new(release);
	registry.approvals = Some(inside);
	assert_unapproved(&refused(1, registry), 0, 1);
}

/// A change to a staged release's stored approvals, and its name.
type StoredEdit = (&'static str, fn(&std::path::Path));

#[test]
fn a_staged_release_whose_stored_approvals_change_never_launches() {
	let baseline = native_bundle(0, BASELINE);
	let release = native_bundle(1, REPLACEMENT);
	let edits: [StoredEdit; 3] = [
		("altered", |path| {
			let altered = String::from_utf8(fs::read(path).expect("approvals"))
				.expect("utf-8")
				.replace(COMMIT, OTHER_COMMIT);
			fs::write(path, altered).expect("alter");
		}),
		("removed", |path| fs::remove_file(path).expect("remove")),
		("oversized", |path| {
			fs::write(path, vec![b' '; 2 * 1024 * 1024]).expect("grow");
		}),
	];

	for (edit, apply) in edits {
		let directory = tempfile::tempdir().expect("installed");
		let mut installed =
			InstalledBundles::open(directory.path(), &baseline, approving_configuration(2))
				.expect("open");
		installed
			.sync_with(&mut approved_registry(release.clone(), &[31, 32]))
			.expect("stage");
		apply(&stored_approvals(directory.path(), &release));

		// On this run, and on the next.
		let launch = installed.launch().expect("working release");
		assert_eq!(launch.wasm, BASELINE, "{edit}");
		assert!(!launch.metadata.candidate, "{edit}");
		assert!(installed.recovery_diagnostic().is_some(), "{edit}");
		drop(installed);
		let mut reopened =
			InstalledBundles::open(directory.path(), &baseline, approving_configuration(2))
				.expect("reopen");
		assert_eq!(
			reopened.launch().expect("baseline").wasm,
			BASELINE,
			"{edit}"
		);
	}

	// A confirmed release whose approvals change falls back to the baseline
	// at the next open.
	let directory = tempfile::tempdir().expect("installed");
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, approving_configuration(2))
			.expect("open");
	installed
		.sync_with(&mut approved_registry(release.clone(), &[31, 32]))
		.expect("stage");
	let trial = installed.launch().expect("trial");
	installed.confirm(&trial.metadata.receipt).expect("confirm");
	drop(installed);
	let path = stored_approvals(directory.path(), &release);

	let mut approvals =
		ReleaseApprovals::from_slice(&fs::read(&path).expect("approvals")).expect("parse");
	approvals.approvals.pop();
	fs::write(&path, approvals.to_vec().expect("bytes")).expect("drop one approval");
	let mut reopened =
		InstalledBundles::open(directory.path(), &baseline, approving_configuration(2))
			.expect("reopen");
	assert!(
		reopened
			.recovery_diagnostic()
			.expect("diagnostic")
			.contains("source approvals")
	);
	assert_eq!(reopened.launch().expect("baseline").wasm, BASELINE);
}

#[test]
fn a_store_build_that_adds_a_policy_drops_unapproved_downloads() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	install(&mut installed, native_bundle(1, REPLACEMENT));
	drop(installed);

	let mut approving =
		InstalledBundles::open(directory.path(), &baseline, approving_configuration(1))
			.expect("open with a policy");
	assert!(approving.recovery_diagnostic().is_some());
	assert_eq!(approving.launch().expect("baseline").wasm, BASELINE);
}

#[test]
fn without_a_policy_no_approvals_are_fetched_or_stored() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let release = native_bundle(1, REPLACEMENT);
	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	let mut registry = Registry::new(release.clone());
	assert_eq!(
		installed.sync_with(&mut registry).expect("stage").status,
		UpdateStatus::Staged
	);
	assert!(
		registry
			.fetched
			.iter()
			.all(|url| !url.contains("/approvals/")),
		"{:?}",
		registry.fetched
	);

	assert!(!stored_approvals(directory.path(), &release).exists());
	assert_eq!(installed.launch().expect("trial").wasm, REPLACEMENT);
}

#[test]
fn policies_must_be_valid_and_independent_of_the_publisher() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let invalid = |edit: fn(&mut ProvenanceConfiguration)| {
		let mut config = approving_configuration(1);
		edit(config.provenance.as_mut().expect("policy"));
		config
	};

	for (what, config) in [
		("zero threshold", invalid(|policy| policy.threshold = 0)),
		(
			"unreachable threshold",
			invalid(|policy| policy.threshold = 3),
		),
		("no approvers", invalid(|policy| policy.approvers.clear())),
		(
			"bad approver",
			invalid(|policy| policy.approvers.push("zz".to_owned())),
		),
		(
			"repeated approver",
			invalid(|policy| policy.approvers.push(policy.approvers[0].clone())),
		),
		(
			"not GitHub",
			invalid(|policy| policy.repository = "https://example.com/a/b".to_owned()),
		),
		(
			"publisher as approver",
			invalid(|policy| policy.approvers.push(publisher().public_key().to_hex())),
		),
	] {
		assert!(
			InstalledBundles::open(directory.path(), &baseline, config).is_err(),
			"{what} must not open"
		);
	}

	// Hosts get the policy as JSON, which rejects unknown fields.
	let mut json = serde_json::to_value(approving_configuration(1)).expect("json");
	json["provenance"]["threshold_hint"] = 1.into();
	assert!(serde_json::from_value::<UpdateConfiguration>(json).is_err());
	let mut json = serde_json::to_value(configuration()).expect("json");
	assert!(json.get("provenance").is_none(), "absent, not null");
	json["provenance"] = serde_json::Value::Null;
	assert!(
		serde_json::from_value::<UpdateConfiguration>(json)
			.expect("null policy")
			.provenance
			.is_none()
	);
}

// Versioned capability contracts: a guest's requirements are signed with its
// bundle and checked against the installed host's own descriptor before the
// release is staged or activated.
use leptoskit_codepush::capability::CAP_HOST_PLUGIN_RUST_ASYNC;
use leptoskit_codepush::capability::CAP_HOST_PLUGIN_RUST_SYNC;
use leptoskit_codepush::capability::CAPABILITY_CONTRACT_VERSION;
use leptoskit_codepush::capability::CapabilityEntry;
use leptoskit_codepush::capability::CapabilityState;
use leptoskit_codepush::capability::ContractCompatibility;
use leptoskit_codepush::capability::HostCapabilityDescriptor;
use leptoskit_codepush::capability::PluginCapability;
use leptoskit_codepush::capability::ProtocolVersions;
use leptoskit_codepush::capability::RUNTIME_CONTRACT_VERSION;
use leptoskit_codepush::capability::RuntimeRequirements;

fn host_descriptor() -> HostCapabilityDescriptor {
	HostCapabilityDescriptor {
		format_version: CAPABILITY_CONTRACT_VERSION,
		platform: "ios".to_owned(),
		flavor: "ios".to_owned(),
		experimental: false,
		protocol: ProtocolVersions {
			guest_abi: 1,
			bridge: 1,
		},
		capabilities: vec![
			CapabilityEntry {
				id: CAP_HOST_PLUGIN_RUST_SYNC.to_owned(),
				state: CapabilityState::Available,
				detail: None,
			},
			CapabilityEntry {
				id: CAP_HOST_PLUGIN_RUST_ASYNC.to_owned(),
				state: CapabilityState::Available,
				detail: None,
			},
			CapabilityEntry {
				id: "host.plugin.native.android".to_owned(),
				state: CapabilityState::Unsupported,
				detail: Some("an iOS host has no Android plugin dispatcher".to_owned()),
			},
		],
		plugins: vec![PluginCapability {
			name: "clipboard".to_owned(),
			state: CapabilityState::Available,
			implementation: Some("rust.sync".to_owned()),
			option_keys: Vec::new(),
			options_sha256: None,
			detail: None,
		}],
	}
}

fn host_runtime() -> RuntimeContract {
	RuntimeContract {
		abi: 1,
		shell: "counter-shell-v1".to_owned(),
		plugins: vec!["clipboard".to_owned()],
		format_version: Some(RUNTIME_CONTRACT_VERSION),
		requirements: None,
		host: Some(host_descriptor()),
	}
}

fn guest_runtime(required: Vec<&str>, optional: Vec<&str>) -> RuntimeContract {
	RuntimeContract {
		abi: 1,
		shell: "counter-shell-v1".to_owned(),
		plugins: vec!["clipboard".to_owned()],
		format_version: Some(RUNTIME_CONTRACT_VERSION),
		requirements: Some(RuntimeRequirements {
			format_version: CAPABILITY_CONTRACT_VERSION,
			protocol: ProtocolVersions {
				guest_abi: 1,
				bridge: 1,
			},
			required: required.into_iter().map(str::to_owned).collect(),
			optional: optional.into_iter().map(str::to_owned).collect(),
		}),
		host: None,
	}
}

fn configuration_with(runtime: RuntimeContract) -> UpdateConfiguration {
	let mut configuration = configuration();
	configuration.runtime = runtime;
	configuration
}

fn guest_bundle(build: u64, wasm: &[u8], runtime: &RuntimeContract) -> Vec<u8> {
	bundle(
		build,
		Some(wasm),
		Some(&serde_json::to_vec(runtime).expect("runtime")),
	)
}

#[test]
fn versioned_guest_requirements_are_verified_against_the_host_descriptor() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let guest = guest_runtime(
		vec!["plugin.clipboard", CAP_HOST_PLUGIN_RUST_ASYNC],
		vec!["plugin.optional-not-built"],
	);
	let replacement = guest_bundle(1, REPLACEMENT, &guest);
	let mut installed = InstalledBundles::open(
		directory.path(),
		&baseline,
		configuration_with(host_runtime()),
	)
	.expect("open");

	let report = installed
		.sync_with(&mut Registry::new(replacement))
		.expect("compatible guest");
	assert_eq!(report.status, UpdateStatus::Staged);
	assert_eq!(report.contract, ContractCompatibility::Verified);
	// Optional omissions never block staging.
	installed.launch().expect("trial");
}

#[test]
fn a_missing_required_capability_rejects_a_release_before_it_is_stored() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let guest = guest_runtime(vec!["plugin.haptics"], Vec::new());
	let replacement = guest_bundle(1, REPLACEMENT, &guest);
	let mut installed = InstalledBundles::open(
		directory.path(),
		&baseline,
		configuration_with(host_runtime()),
	)
	.expect("open");

	let error = installed
		.sync_with(&mut Registry::new(replacement))
		.expect_err("unsupported required capability");
	assert!(
		matches!(&error, CodePushError::InvalidCapabilityContract(message)
			if message.contains("plugin.haptics") && message.contains("does not describe")),
		"{error}"
	);
	// The failed release is remembered and the working baseline still runs.
	assert_eq!(installed.launch().expect("baseline").wasm, BASELINE);
	assert!(installed.recovery_diagnostic().is_none());
}

#[test]
fn an_unsupported_required_capability_names_the_host_state() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let guest = guest_runtime(vec!["host.plugin.native.android"], Vec::new());
	let replacement = guest_bundle(1, REPLACEMENT, &guest);
	let mut installed = InstalledBundles::open(
		directory.path(),
		&baseline,
		configuration_with(host_runtime()),
	)
	.expect("open");

	let error = installed
		.sync_with(&mut Registry::new(replacement))
		.expect_err("unsupported host capability");
	assert!(
		matches!(&error, CodePushError::InvalidCapabilityContract(message)
			if message.contains("host.plugin.native.android") && message.contains("Unsupported")),
		"{error}"
	);
}

#[test]
fn a_guest_cannot_declare_host_capabilities_or_an_unknown_contract_version() {
	let host = host_runtime();
	let legacy = contract();
	let mut guessed_host = guest_runtime(Vec::new(), Vec::new());
	guessed_host.host = Some(host_descriptor());
	assert!(
		guessed_host
			.verify_guest(&host)
			.expect_err("a guest cannot describe the host")
			.to_string()
			.contains("cannot declare host capabilities")
	);

	let mut future = guest_runtime(Vec::new(), Vec::new());
	future.format_version = Some(RUNTIME_CONTRACT_VERSION + 1);
	assert!(matches!(
		future.verify_guest(&host),
		Err(CodePushError::UnsupportedContractVersion(_))
	));

	// A legacy host cannot verify a versioned guest, and a legacy guest is
	// decoded as legacy rather than claimed compatible.
	assert!(
		guest_runtime(Vec::new(), Vec::new())
			.verify_guest(&legacy)
			.expect_err("no host descriptor")
			.to_string()
			.contains("no capability descriptor")
	);
	assert_eq!(
		legacy.verify_guest(&host).expect("legacy guest"),
		ContractCompatibility::Legacy
	);
}

#[test]
fn a_legacy_release_reports_legacy_compatibility_not_verified() {
	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let mut installed = InstalledBundles::open(
		directory.path(),
		&baseline,
		configuration_with(host_runtime()),
	)
	.expect("open");

	let report = installed
		.sync_with(&mut Registry::new(native_bundle(1, REPLACEMENT)))
		.expect("legacy guest");
	assert_eq!(report.status, UpdateStatus::Staged);
	assert_eq!(report.contract, ContractCompatibility::Legacy);
}

#[test]
fn a_host_descriptor_with_the_wrong_abi_or_version_is_rejected() {
	let mut wrong_abi = host_runtime();
	wrong_abi.host.as_mut().unwrap().protocol.guest_abi = 2;
	assert!(matches!(
		wrong_abi.validate_host(),
		Err(CodePushError::InvalidCapabilityContract(message)) if message.contains("ABI")
	));

	let mut future = host_runtime();

	if let Some(host) = &mut future.host {
		host.format_version = CAPABILITY_CONTRACT_VERSION + 1;
	}

	assert!(matches!(
		future.validate_host(),
		Err(CodePushError::UnsupportedContractVersion(_))
	));

	let mut requirements = host_runtime();
	requirements.requirements = Some(RuntimeRequirements {
		format_version: CAPABILITY_CONTRACT_VERSION,
		protocol: ProtocolVersions {
			guest_abi: 1,
			bridge: 1,
		},
		required: Vec::new(),
		optional: Vec::new(),
	});
	assert!(requirements.validate_host().is_err());
}

#[test]
fn a_signed_guest_with_a_different_bridge_protocol_keeps_the_working_baseline() {
	let directory = tempfile::tempdir().unwrap();
	let baseline = native_bundle(0, BASELINE);
	let mut guest = guest_runtime(Vec::new(), Vec::new());
	guest.requirements.as_mut().unwrap().protocol.bridge += 1;
	let replacement = guest_bundle(1, REPLACEMENT, &guest);
	let mut installed = InstalledBundles::open(
		directory.path(),
		&baseline,
		configuration_with(host_runtime()),
	)
	.unwrap();
	let error = installed
		.sync_with(&mut Registry::new(replacement))
		.unwrap_err();
	assert!(
		matches!(error, CodePushError::InvalidCapabilityContract(message) if message.contains("protocols"))
	);

	assert_eq!(installed.launch().unwrap().wasm, BASELINE);
}

#[test]
fn contract_verification_also_enforces_legacy_abi_shell_and_plugin_requirements() {
	let host = host_runtime();

	for original in [contract(), guest_runtime(Vec::new(), Vec::new())] {
		assert!(original.verify_guest(&host).is_ok());
		let mut changed = original.clone();
		changed.abi += 1;
		assert!(changed.verify_guest(&host).is_err());
		changed = original.clone();
		changed.shell.push_str("-incompatible");

		assert!(changed.verify_guest(&host).is_err());
		changed = original;
		changed.plugins.push("missing-plugin".into());
		assert!(changed.verify_guest(&host).is_err());
	}
}

#[test]
fn unclassified_plugin_grants_do_not_prove_plugin_availability() {
	for state in [CapabilityState::Unsupported, CapabilityState::Unknown] {
		let mut host = host_runtime();
		let plugin = &mut host.host.as_mut().unwrap().plugins[0];
		plugin.state = state;
		plugin.implementation = None;
		let guest = guest_runtime(Vec::new(), Vec::new());
		assert_eq!(
			guest.verify_guest(&host).unwrap(),
			ContractCompatibility::Incomplete
		);
		// A grant alone never satisfies an explicit availability requirement.
		let required = guest_runtime(vec!["plugin.clipboard"], Vec::new());

		assert!(required.verify_guest(&host).is_err());
		// Explicit optionality declares a fallback and removes the old grant
		// requirement. It does not pretend the plugin is available.
		let mut optional = guest_runtime(Vec::new(), vec!["plugin.clipboard"]);
		optional.plugins.clear();
		assert_eq!(
			optional.verify_guest(&host).unwrap(),
			ContractCompatibility::Verified
		);
	}

	assert_eq!(
		guest_runtime(Vec::new(), Vec::new())
			.verify_guest(&host_runtime())
			.unwrap(),
		ContractCompatibility::Verified
	);
}

#[test]
fn a_signed_release_with_unclassified_missing_plugins_reports_incomplete() {
	let directory = tempfile::tempdir().unwrap();
	let baseline = native_bundle(0, BASELINE);
	let guest = guest_runtime(Vec::new(), Vec::new());
	let replacement = guest_bundle(1, REPLACEMENT, &guest);
	let mut host = host_runtime();
	let plugin = &mut host.host.as_mut().unwrap().plugins[0];
	plugin.state = CapabilityState::Unsupported;
	plugin.implementation = None;

	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration_with(host)).unwrap();
	let report = installed
		.sync_with(&mut Registry::new(replacement))
		.unwrap();
	assert_eq!(report.status, UpdateStatus::Staged);
	assert_eq!(report.contract, ContractCompatibility::Incomplete);
	assert_eq!(
		serde_json::to_value(&report).unwrap()["contract"],
		"incomplete"
	);
	// Preserve the old missing-plugin policy while reporting its evidence
	// accurately. Explicit required plugins would have rejected this release.
	assert_eq!(installed.launch().unwrap().wasm, REPLACEMENT);
}

#[test]
fn a_versioned_host_cannot_confuse_plugin_grants_with_resolved_support() {
	let mut missing_entry = host_runtime();
	missing_entry.host.as_mut().unwrap().plugins.clear();
	assert!(missing_entry.validate_host().is_err());

	let mut ungranted_entry = host_runtime();
	ungranted_entry.plugins.clear();
	assert!(ungranted_entry.validate_host().is_err());

	let mut duplicate_grant = host_runtime();
	duplicate_grant.plugins.push("clipboard".into());
	assert!(duplicate_grant.validate_host().is_err());

	let mut invalid_grant = host_runtime();
	invalid_grant.plugins[0] = "Clipboard".into();
	invalid_grant.host.as_mut().unwrap().plugins[0].name = "Clipboard".into();
	assert!(invalid_grant.validate_host().is_err());

	let mut guessed_plugin = host_runtime();
	guessed_plugin
		.host
		.as_mut()
		.unwrap()
		.capabilities
		.push(CapabilityEntry {
			id: "plugin.guessed".into(),
			state: CapabilityState::Available,
			detail: None,
		});
	assert!(guessed_plugin.validate_host().is_err());
	// An unresolved declaration may be recorded, but cannot satisfy a guest.
	guessed_plugin
		.host
		.as_mut()
		.unwrap()
		.capabilities
		.last_mut()
		.unwrap()
		.state = CapabilityState::Unknown;
	guessed_plugin.validate_host().unwrap();
	assert!(
		guest_runtime(vec!["plugin.guessed"], Vec::new())
			.verify_guest(&guessed_plugin)
			.is_err()
	);
}

fn running(revision: u64) -> Rollout {
	Rollout {
		revision,
		status: Status::Running,
		requirement: Requirement::Optional,
		basis_points: 10_000,
		expires_unix: u64::MAX,
	}
}

fn govern(store: &leptoskit_codepush::ReleaseStore, host: &UpdateConfiguration) {
	let keys = TrustedKeys::from_hex(&host.public_keys).unwrap();
	let track = Track {
		app: &host.app,
		channel: &host.channel,
		keys: &keys,
	};
	store
		.set_rollout(track, &publisher(), running(1), 1)
		.unwrap();
}

fn strict_host(major: u64) -> UpdateConfiguration {
	let mut config = configuration_with(host_runtime());
	let track = NativeTrack {
		package_id: "org.example.counter".into(),
		distribution: "internal".into(),
		logical_channel: "production".into(),
		native_version: Version::new(major, 0, 0),
		native_build: 42,
	};
	config.channel = track.channel(&config.app, &config.runtime).unwrap();
	config.track = Some(track);
	config
}

fn strict_guest(channel: &str, version: &str, build: u64) -> Vec<u8> {
	let guest = guest_runtime(vec![], vec![]);
	bundle_on(
		channel,
		Version::parse(version).unwrap(),
		build,
		Some(if build == 0 { BASELINE } else { REPLACEMENT }),
		Some(&serde_json::to_vec(&guest).unwrap()),
	)
}

#[test]
fn strict_track_canonicalizes_capabilities_and_preserves_field_boundaries() {
	let host = strict_host(1);
	let mut reordered = host.runtime.clone();
	reordered.host.as_mut().unwrap().capabilities.reverse();
	let mut track = host.track.unwrap();
	assert_eq!(host.channel, track.channel(&host.app, &reordered).unwrap());
	track.package_id = "beta-org.example.counter".into();
	let first = track.channel(&host.app, &host.runtime).unwrap();
	track.package_id = "org.example.counter".into();

	assert_ne!(first, track.channel("counter-beta", &host.runtime).unwrap());
}

#[test]
fn strict_distributions_fail_closed_at_generation_and_installation() {
	use leptoskit_codepush::native_distribution_allowed;

	for (platform, distribution) in [
		("ios", "internal"),
		("android", "internal"),
		("android", "direct"),
		("macos", "internal"),
		("macos", "direct"),
		("linux", "internal"),
		("linux", "direct"),
		("windows", "internal"),
		("windows", "direct"),
	] {
		assert!(
			native_distribution_allowed(platform, distribution),
			"{platform}/{distribution} should be allowed"
		);
	}

	for (platform, distribution) in [
		("ios", "app-store"),
		("ios", "app_store"),
		("ios", "direct"),
		("android", "play"),
		("android", "google-play"),
		("android", "unknown"),
		("android", "Internal"),
		("android", "direct "),
		("ios", ""),
		("quest", "internal"),
		("macos", "mac-app-store"),
		("windows", "microsoft-store"),
		("linux", "snap-store"),
	] {
		assert!(!native_distribution_allowed(platform, distribution));
		let mut host = strict_host(1);
		host.runtime.host.as_mut().unwrap().platform = platform.into();
		let track = host.track.as_mut().unwrap();
		track.distribution = distribution.into();
		assert!(track.channel(&host.app, &host.runtime).is_err());
		let directory = tempfile::tempdir().unwrap();
		let embedded = strict_guest(&host.channel, "1.0.0", 0);
		let error = InstalledBundles::open(directory.path(), &embedded, host)
			.err()
			.unwrap();
		assert!(error.to_string().contains("distributions"));
		assert!(!directory.path().join("state.json").exists());
	}
}

#[test]
fn android_internal_and_direct_have_separate_signed_tracks() {
	let mut host = strict_host(1);
	let descriptor = host.runtime.host.as_mut().unwrap();
	descriptor.platform = "android".into();
	descriptor.flavor = "android".into();
	let track = host.track.as_mut().unwrap();
	host.channel = track.channel(&host.app, &host.runtime).unwrap();
	let mut direct = track.clone();
	direct.distribution = "direct".into();

	let direct_channel = direct.channel(&host.app, &host.runtime).unwrap();
	let directory = tempfile::tempdir().unwrap();
	let embedded = strict_guest(&host.channel, "1.0.0", 0);
	let mut installed = InstalledBundles::open(directory.path(), &embedded, host).unwrap();
	let mut copied = Registry::governed(strict_guest(&direct_channel, "1.1.0", 1), 1);
	assert!(matches!(
		installed.sync_with(&mut copied),
		Err(CodePushError::WrongTarget { .. })
	));
	assert_eq!(copied.fetched.len(), 1);
}

#[test]
fn strict_track_rejects_copied_signed_indexes_before_any_payload() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let embedded = strict_guest(&host.channel, "1.0.0", 0);
	let mut installed = InstalledBundles::open(directory.path(), &embedded, host.clone()).unwrap();
	let track = host.track.as_ref().unwrap();
	let mut android = host.runtime.clone();
	android.host.as_mut().unwrap().platform = "android".into();
	let mut other_runtime = host.runtime.clone();

	other_runtime.shell.push_str("-new");
	let mut other_protocol = host.runtime.clone();
	other_protocol.host.as_mut().unwrap().protocol.bridge += 1;
	let mut channels = vec![
		"production".to_owned(),
		track.channel(&host.app, &android).unwrap(),
		track.channel(&host.app, &other_runtime).unwrap(),
		track.channel(&host.app, &other_protocol).unwrap(),
		track.channel("other", &host.runtime).unwrap(),
	];
	for other in [
		NativeTrack {
			package_id: "org.example.other".into(),
			..track.clone()
		},
		NativeTrack {
			logical_channel: "staging".into(),
			..track.clone()
		},
		NativeTrack {
			native_build: 43,
			..track.clone()
		},
		NativeTrack {
			native_version: Version::new(1, 0, 1),
			..track.clone()
		},
	] {
		channels.push(other.channel(&host.app, &host.runtime).unwrap());
	}

	for channel in channels {
		let mut copied = Registry::governed(strict_guest(&channel, "1.1.0", 1), 1);
		assert!(matches!(
			installed.sync_with(&mut copied),
			Err(CodePushError::WrongTarget { .. })
		));
		assert_eq!(
			copied.fetched,
			[format!(
				"{}/counter/{}/index.json",
				host.server, host.channel
			)]
		);
	}

	for version in ["1.0.0-rc.1", "2.2.0"] {
		let mut wrong = Registry::governed(strict_guest(&host.channel, version, 1), 1);
		assert!(matches!(
			installed.sync_with(&mut wrong),
			Err(CodePushError::Activation(_))
		));
		assert_eq!(wrong.fetched.len(), 1);
	}

	let mut tampered = Registry::governed(strict_guest(&strict_host(2).channel, "2.2.0", 1), 1);
	tampered.index.manifest.channel.clone_from(&host.channel);
	assert!(matches!(
		installed.sync_with(&mut tampered),
		Err(CodePushError::BadSignature(_))
	));
	assert_eq!(tampered.fetched.len(), 1);
	assert_eq!(release_entries(directory.path()), 0);
}

#[test]
fn strict_tracks_keep_a_hotfix_beside_a_new_major_in_one_static_store() {
	let root = tempfile::tempdir().unwrap();
	let store = leptoskit_codepush::ReleaseStore::open(root.path()).unwrap();
	let mut old = strict_host(1);
	let mut new = strict_host(2);

	for host in [&mut old, &mut new] {
		host.server = root.path().display().to_string();
	}

	let directory = tempfile::tempdir().unwrap();
	let baseline = strict_guest(&old.channel, "1.0.0", 0);

	let mut installed = InstalledBundles::open(directory.path(), &baseline, old.clone()).unwrap();
	let publish = |host: &UpdateConfiguration, version: &str| {
		let bytes = strict_guest(&host.channel, version, 1);
		let signature = publisher().sign(&read_container(&bytes).unwrap().manifest);
		store.import_release(&bytes, &signature).unwrap();
		govern(&store, host);
	};
	publish(&new, "2.2.0");
	assert_eq!(
		installed
			.sync_with(&mut leptoskit_codepush::FileTransport)
			.unwrap()
			.status,
		UpdateStatus::Current
	);
	publish(&old, "1.0.1");
	let other = tempfile::tempdir().unwrap();
	let mut newer =
		InstalledBundles::open(other.path(), &strict_guest(&new.channel, "2.0.0", 0), new).unwrap();

	for (app, version) in [(&mut installed, "1.0.1"), (&mut newer, "2.2.0")] {
		let report = app
			.sync_with(&mut leptoskit_codepush::FileTransport)
			.unwrap();
		assert_eq!(report.status, UpdateStatus::Staged);
		assert_eq!(report.version.to_string(), version);
	}
}

#[test]
fn strict_track_recovers_from_partial_download_and_crashed_trial() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut installed = open();
	let hotfix = strict_guest(&host.channel, "1.0.0", 1);
	let mut partial = Registry::governed(hotfix.clone(), 1);
	partial.container.truncate(partial.container.len() / 2);
	assert!(installed.sync_with(&mut partial).is_err());

	drop(installed);
	let mut installed = open();
	assert_eq!(installed.launch().unwrap().wasm, BASELINE);
	installed
		.sync_with(&mut Registry::governed(hotfix, 1))
		.unwrap();
	// No live swap in the baseline session.
	assert_eq!(installed.launch().unwrap().wasm, BASELINE);
	drop(installed);
	let mut installed = open();
	let trial = installed.launch().unwrap();

	assert!(trial.metadata.candidate);
	installed.confirm(&trial.metadata.receipt).unwrap();
	let candidate = strict_guest(&host.channel, "1.1.0", 1);
	installed
		.sync_with(&mut Registry::governed(candidate.clone(), 2))
		.unwrap();
	drop(installed);
	let mut installed = open();
	assert!(installed.launch().unwrap().metadata.candidate);
	drop(installed);
	let mut installed = open();
	let recovered = installed.launch().unwrap();
	assert_eq!(recovered.metadata.version, Version::new(1, 0, 0));
	assert_eq!(recovered.metadata.build, 1);
	assert!(!recovered.metadata.candidate);
	assert_eq!(
		installed
			.sync_with(&mut Registry::governed(candidate, 2))
			.unwrap()
			.status,
		UpdateStatus::Current
	);
}

#[test]
fn strict_track_rechecks_signed_files_referenced_by_a_tampered_selector() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	drop(open());
	for bytes in [
		strict_guest(&strict_host(2).channel, "2.2.0", 1),
		strict_guest(&host.channel, "2.2.0", 1),
	] {
		let manifest = read_container(&bytes).unwrap().manifest;
		let id = manifest.bundle_hash();
		let dir = release_directory(directory.path(), &bytes);
		fs::create_dir_all(&dir).unwrap();
		fs::write(dir.join("release.lkb"), bytes).unwrap();
		fs::write(
			dir.join("release.sig"),
			serde_json::to_vec(&publisher().sign(&manifest)).unwrap(),
		)
		.unwrap();
		edit_state(directory.path(), |state| {
			state["confirmed"] = serde_json::json!(id);
			state["candidate"] = serde_json::json!({"status": "ready", "release": id});
		});
		let mut installed = open();
		assert!(installed.recovery_diagnostic().is_some());
		assert_eq!(installed.launch().unwrap().wasm, BASELINE);
	}
}

#[test]
fn strict_track_requires_the_original_host_and_versioned_guest() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let mut changed = host.clone();
	changed.runtime.host.as_mut().unwrap().protocol.bridge += 1;
	assert!(InstalledBundles::open(directory.path(), &baseline, changed).is_err());
	let wrong = strict_guest(&host.channel, "1.1.0", 0);
	assert!(InstalledBundles::open(directory.path(), &wrong, host.clone()).is_err());

	let mut installed = InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	for (revision, runtime) in [
		contract(),
		RuntimeContract {
			shell: "other".into(),
			..guest_runtime(vec![], vec![])
		},
	]
	.into_iter()
	.enumerate()
	{
		let bytes = bundle_on(
			&host.channel,
			Version::new(1, 1, 0),
			1,
			Some(REPLACEMENT),
			Some(&serde_json::to_vec(&runtime).unwrap()),
		);
		let mut registry = Registry::governed(bytes, revision as u64 + 1);
		assert!(installed.sync_with(&mut registry).is_err());
		assert!(registry.fetched.len() > 1);
	}
	assert_eq!(release_entries(directory.path()), 0);
}

#[test]
fn strict_publisher_checks_the_archived_track_before_transferring_releases() {
	use leptoskit_codepush::Bucket;
	use leptoskit_codepush::ObjectKey;
	use leptoskit_codepush::StaticObject;

	#[derive(Default)]
	struct Mirror {
		files: std::collections::HashMap<String, Vec<u8>>,
		reads: Vec<String>,
	}

	impl Bucket for Mirror {
		fn get(&mut self, key: &ObjectKey) -> Result<Option<Vec<u8>>, CodePushError> {
			self.reads.push(key.as_str().into());
			Ok(self.files.get(key.as_str()).cloned())
		}

		fn put(&mut self, object: &StaticObject) -> Result<(), CodePushError> {
			self.files
				.insert(object.key.as_str().into(), object.bytes.clone());
			Ok(())
		}
	}

	let root = tempfile::tempdir().unwrap();
	let store = leptoskit_codepush::ReleaseStore::open(root.path().join("store")).unwrap();
	let pulled = leptoskit_codepush::ReleaseStore::open(root.path().join("mirror")).unwrap();
	let host = strict_host(1);
	let keys = TrustedKeys::from_hex(&host.public_keys).unwrap();
	let mut mirror = Mirror::default();
	for (platform, distribution) in [
		("ios", "app-store"),
		("android", "play"),
		("ios", "unknown"),
	] {
		let mut denied = host.clone();
		denied.runtime.host.as_mut().unwrap().platform = platform.into();
		denied.track.as_mut().unwrap().distribution = distribution.into();
		assert!(
			denied
				.publish_channel(&store, &mut mirror)
				.unwrap_err()
				.to_string()
				.contains("distributions")
		);
		assert!(denied.pull_channel(&pulled, &mut mirror, &keys).is_err());
		assert!(mirror.reads.is_empty() && mirror.files.is_empty());
	}
	let bytes = strict_guest(&host.channel, "1.1.0", 1);

	let signature = publisher().sign(&read_container(&bytes).unwrap().manifest);
	store.import_release(&bytes, &signature).unwrap();
	assert!(host.publish_channel(&store, &mut mirror).is_err());
	assert!(mirror.files.is_empty());
	govern(&store, &host);
	host.publish_channel(&store, &mut mirror).unwrap();
	host.pull_channel(&pulled, &mut mirror, &keys).unwrap();
	assert_eq!(
		pulled
			.latest(&host.app, &host.channel)
			.unwrap()
			.unwrap()
			.container,
		bytes
	);

	let key = ObjectKey::index(&host.app, &host.channel);

	for channel in [&strict_host(2).channel, &host.channel] {
		let wrong = Registry::governed(strict_guest(channel, "2.2.0", 1), 1);
		mirror
			.files
			.insert(key.as_str().into(), wrong.index_bytes());
		mirror.reads.clear();
		assert!(host.pull_channel(&pulled, &mut mirror, &keys).is_err());
		assert_eq!(mirror.reads, [key.as_str()]);
		assert!(matches!(
			host.publish_channel(&store, &mut mirror),
			Err(CodePushError::WrongTarget { .. } | CodePushError::Activation(_))
		));
	}
}

#[test]
fn strict_tracks_require_governance_even_via_a_raw_channel() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let mut installed = InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut legacy = host.clone();
	legacy.track = None;
	assert!(
		InstalledBundles::open(tempfile::tempdir().unwrap().path(), &baseline, legacy).is_err()
	);
	let mut registry = Registry::new(strict_guest(&host.channel, "1.1.0", 1));

	assert!(installed.sync_with(&mut registry).is_err());
	assert_eq!(registry.fetched.len(), 1);
	let keys = TrustedKeys::from_hex(&host.public_keys).unwrap();
	let mut client = CodePushClient::new(
		&mut registry,
		&host.server,
		&host.app,
		&host.channel,
		Version::new(1, 0, 0),
		0,
		baseline,
		keys,
	);
	assert!(client.check().is_err());
	assert!(client.latest_with_rollout(1).is_err());
	assert!(client.download_verified().is_err());
	assert!(
		registry
			.fetched
			.iter()
			.all(|url| url.ends_with("index.json"))
	);

	registry.control(running(1));
	registry.index.signature = None;
	assert!(installed.sync_with(&mut registry).is_err());
	assert_eq!(release_entries(directory.path()), 0);
}

#[test]
fn strict_same_release_pauses_replays_resumes_and_withdraws_offline() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut registry = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 1);
	let mut app = open();
	assert_eq!(
		app.sync_with(&mut registry).unwrap().status,
		UpdateStatus::Staged
	);
	registry.fetched.clear();

	registry.control(Rollout {
		status: Status::Paused,
		..running(2)
	});
	assert_eq!(
		app.sync_with(&mut registry).unwrap().status,
		UpdateStatus::Current
	);
	drop(app);
	let mut app = open();

	for revision in [1, 2] {
		registry.control(running(revision));
		assert!(app.sync_with(&mut registry).is_err());
	}

	assert_eq!(app.launch().unwrap().wasm, BASELINE);
	assert_eq!(release_entries(directory.path()), 1);
	registry.control(running(3));
	assert_eq!(
		app.sync_with(&mut registry).unwrap().status,
		UpdateStatus::Staged
	);
	assert_eq!(
		app.observe_rollout(Work::SafePoint, Connectivity::Offline)
			.unwrap()
			.unwrap()
			.action,
		Action::Activate
	);
	assert_eq!(app.launch().unwrap().wasm, BASELINE);
	registry.control(Rollout {
		status: Status::Withdrawn,
		..running(4)
	});
	app.sync_with(&mut registry).unwrap();

	assert_eq!(release_entries(directory.path()), 0);
	drop(app);
	let mut app = open();
	registry.control(running(3));
	assert!(app.sync_with(&mut registry).is_err());
	assert_eq!(app.launch().unwrap().wasm, BASELINE);
	assert!(
		registry
			.fetched
			.iter()
			.all(|url| url.ends_with("index.json"))
	);
}

#[test]
fn strict_checkpoint_survives_restart_before_first_offer_and_snooze() {
	for work in [Work::Unsaved, Work::InFlight] {
		let directory = tempfile::tempdir().unwrap();
		let host = strict_host(1);
		let baseline = strict_guest(&host.channel, "1.0.0", 0);
		let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
		let mut registry = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 1);
		let mut app = open();
		assert!(
			app.observe_rollout(work, Connectivity::Online)
				.unwrap()
				.is_none()
		);

		app.sync_with(&mut registry).unwrap();
		drop(app);
		let mut app = open();
		assert_eq!(app.launch().unwrap().wasm, BASELINE);
		let save = app
			.observe_rollout(Work::SafePoint, Connectivity::Offline)
			.unwrap()
			.unwrap();
		assert_eq!(save.action, Action::SaveOrRecover);
		assert!(save.prompt);
		drop(app);

		let mut app = open();
		assert!(
			!app.observe_rollout(Work::SafePoint, Connectivity::Offline)
				.unwrap()
				.unwrap()
				.prompt
		);
		app.snooze_rollout_until(u64::MAX).unwrap();
		assert_eq!(
			app.observe_rollout(Work::SavedOrRecovered, Connectivity::Offline)
				.unwrap()
				.unwrap()
				.action,
			Action::Defer
		);
		drop(app);
		let mut app = open();
		assert_eq!(app.launch().unwrap().wasm, BASELINE);
		app.snooze_rollout_until(0).unwrap();
		drop(app);
		let trial = open().launch().unwrap();
		assert!(trial.metadata.candidate);
	}
}

#[test]
fn strict_control_is_durable_before_download_and_cannot_be_reset_by_damage() {
	for file in ["rollout.json", "state.json"] {
		for delete in [false, true] {
			let directory = tempfile::tempdir().unwrap();
			let host = strict_host(1);
			let baseline = strict_guest(&host.channel, "1.0.0", 0);
			let open =
				|| InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
			let mut registry = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 7);
			registry.interrupt = true;

			assert!(open().sync_with(&mut registry).is_err());
			assert!(registry.fetched.len() > 1);
			registry.interrupt = false;
			registry.control(running(6));
			registry.fetched.clear();
			assert!(open().sync_with(&mut registry).is_err());
			assert_eq!(registry.fetched.len(), 1);
			registry.control(running(7));

			open().sync_with(&mut registry).unwrap();
			let path = directory.path().join(file);

			if delete {
				fs::remove_file(path).unwrap();
			} else {
				fs::write(path, b"{}").unwrap();
			}

			registry.control(running(6));

			for _ in 0..2 {
				let mut app = open();
				assert!(app.recovery_diagnostic().is_some());
				assert!(app.sync_with(&mut registry).is_err());
				assert_eq!(app.launch().unwrap().wasm, BASELINE);
			}
		}
	}
}

#[test]
fn strict_cohort_and_signed_native_deadline_persist_without_a_download() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut registry = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 1);
	registry.control(Rollout {
		basis_points: 0,
		..running(1)
	});
	assert_eq!(
		open().sync_with(&mut registry).unwrap().status,
		UpdateStatus::Current
	);
	let identity = || {
		serde_json::from_slice::<serde_json::Value>(
			&fs::read(directory.path().join("rollout.json")).unwrap(),
		)
		.unwrap()["installation"]
			.clone()
	};

	let original = identity();
	registry.control(Rollout {
		requirement: Requirement::Security {
			minimum_native: Some(ReleaseVersion {
				version: Version::new(1, 0, 0),
				build: 43,
			}),
			minimum_bundle: None,
			deadline_unix: 1,
		},
		..running(2)
	});
	open().sync_with(&mut registry).unwrap();
	let mut app = open();
	let offline = app
		.observe_rollout(Work::SafePoint, Connectivity::Offline)
		.unwrap()
		.unwrap();
	assert_eq!(offline.action, Action::Recovery);
	assert_eq!(offline.urgency, Urgency::RestrictNewSensitiveOperations);
	let store = app
		.observe_rollout(Work::SafePoint, Connectivity::StoreAvailable)
		.unwrap()
		.unwrap();

	assert_eq!(store.action, Action::UpgradeViaStore);
	assert!(store.prompt);
	assert_eq!(identity(), original);
	assert!(
		registry
			.fetched
			.iter()
			.all(|url| url.ends_with("index.json"))
	);
}

// Model a previously valid, now expired control without sleeping. Update the
// selector too so the installer checks the record itself, beyond its digest.
fn edit_rollout(directory: &std::path::Path, edit: impl FnOnce(&mut serde_json::Value)) {
	let path = directory.join("rollout.json");
	let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
	edit(&mut record);
	let bytes = serde_json::to_vec(&record).unwrap();
	fs::write(path, &bytes).unwrap();
	edit_state(directory, |s| {
		s["rollout_hash"] = serde_json::json!(leptoskit_codepush::hash_bytes(&bytes));
	});
}

fn expire_rollout(directory: &std::path::Path, registry: &mut Registry, policy: Rollout) {
	registry.control(Rollout {
		expires_unix: 2,
		..policy
	});
	edit_rollout(directory, |record| {
		record["state"]["accepted"] = serde_json::to_value(&registry.rollout).unwrap();
	});
}

#[test]
fn strict_expired_work_survives_restart_until_settled_and_renewed() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut registry = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 2);
	open().sync_with(&mut registry).unwrap();
	expire_rollout(directory.path(), &mut registry, running(2));

	let recovery = Some(Decision {
		action: Action::Recovery,
		urgency: Urgency::Optional,
		prompt: false,
	});

	for work in [Work::Unsaved, Work::InFlight, Work::SafePoint] {
		assert_eq!(
			open().observe_rollout(work, Connectivity::Offline).unwrap(),
			recovery
		);
	}

	let mut app = open();
	assert!(app.eligible_staged_release().is_err());
	assert_eq!(app.launch().unwrap().wasm, BASELINE);

	for revision in [1, 2] {
		registry.control(running(revision));
		assert!(app.sync_with(&mut registry).is_err());
	}

	registry.control(running(3));
	app.sync_with(&mut registry).unwrap();

	let save = app
		.observe_rollout(Work::SafePoint, Connectivity::Offline)
		.unwrap()
		.unwrap();
	assert_eq!(save.action, Action::SaveOrRecover);
	assert!(save.prompt);
	drop(app);

	expire_rollout(directory.path(), &mut registry, running(3));
	assert_eq!(
		open()
			.observe_rollout(Work::SavedOrRecovered, Connectivity::Offline)
			.unwrap(),
		recovery
	);
	assert_eq!(open().launch().unwrap().wasm, BASELINE);
	registry.control(running(4));
	open().sync_with(&mut registry).unwrap();
	assert!(open().launch().unwrap().metadata.candidate);
}

#[test]
fn strict_expiry_preserves_only_applicable_security_restrictions() {
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let minimum = |build| ReleaseVersion {
		version: Version::new(1, 0, 0),
		build,
	};
	let restricted = Urgency::RestrictNewSensitiveOperations;
	let optional = Urgency::Optional;
	for (status, coverage, native, bundle, expected) in [
		(Status::Running, 10_000, 43, 0, restricted),
		(Status::Running, 10_000, 42, 1, restricted),
		(Status::Running, 10_000, 42, 0, optional),
		(Status::Running, 0, 43, 1, optional),
		(Status::Paused, 10_000, 43, 1, optional),
		(Status::Withdrawn, 10_000, 43, 1, optional),
	] {
		let directory = tempfile::tempdir().unwrap();
		let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
		let mut registry = Registry::new(strict_guest(&host.channel, "1.1.0", 1));
		let policy = Rollout {
			status,
			basis_points: coverage,
			requirement: Requirement::Security {
				minimum_native: Some(minimum(native)),
				minimum_bundle: Some(minimum(bundle)),
				deadline_unix: 1,
			},
			..running(1)
		};
		registry.control(policy.clone());
		open().sync_with(&mut registry).unwrap();
		expire_rollout(directory.path(), &mut registry, policy);

		let mut app = open();
		for (work, connection) in [
			(Work::InFlight, Connectivity::Offline),
			(Work::SavedOrRecovered, Connectivity::StoreAvailable),
		] {
			assert_eq!(
				app.observe_rollout(work, connection).unwrap(),
				Some(Decision {
					action: Action::Recovery,
					urgency: expected,
					prompt: false,
				})
			);
		}
	}
}

#[test]
fn strict_expired_offer_cannot_be_accepted_or_staged() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let mut app = InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut registry = Registry::new(strict_guest(&host.channel, "1.1.0", 1));
	registry.control(Rollout {
		expires_unix: 2,
		..running(5)
	});
	assert!(app.sync_with(&mut registry).is_err());
	assert_eq!(registry.fetched.len(), 1);

	assert_eq!(release_entries(directory.path()), 0);
	assert_eq!(
		app.observe_rollout(Work::SafePoint, Connectivity::Offline)
			.unwrap(),
		None
	);
}

#[test]
fn strict_expired_observations_require_authentic_bound_offers_on_this_track() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut registry = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 1);
	open().sync_with(&mut registry).unwrap();
	expire_rollout(directory.path(), &mut registry, running(1));
	let path = directory.path().join("rollout.json");

	let original: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
	let reject = |record: serde_json::Value| {
		edit_rollout(directory.path(), |cached| *cached = record);
		assert!(
			open()
				.observe_rollout(Work::SavedOrRecovered, Connectivity::Offline)
				.is_err()
		);
	};

	let mut bad_control = original.clone();
	bad_control["state"]["accepted"]["signature"] = "00".repeat(64).into();
	reject(bad_control);
	let mut bad_release = original.clone();
	bad_release["offer"]["signature"]["signature"] = "00".repeat(64).into();
	reject(bad_release);

	// A valid signature on another release cannot substitute for the binding.
	let mut mismatch = original.clone();
	let other = Registry::new(strict_guest(&host.channel, "1.2.0", 1));
	mismatch["offer"]["manifest"] = serde_json::to_value(other.index.manifest).unwrap();
	mismatch["offer"]["signature"] = serde_json::to_value(other.index.signature).unwrap();
	reject(mismatch);

	for channel in [&strict_host(2).channel, &host.channel] {
		// Even a correctly bound, signed pair must satisfy the pinned target and major.
		let mut other = Registry::new(strict_guest(channel, "2.0.0", 1));
		other.control(Rollout {
			expires_unix: 2,
			..running(1)
		});
		let mut wrong = original.clone();
		wrong["offer"]["manifest"] = serde_json::to_value(other.index.manifest).unwrap();
		wrong["offer"]["signature"] = serde_json::to_value(other.index.signature).unwrap();
		wrong["state"]["accepted"] = serde_json::to_value(other.rollout).unwrap();
		reject(wrong);
	}
}

#[test]
fn strict_expired_offline_trial_and_tampered_cache_keep_the_confirmed_guest() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut app = open();
	let mut initial = Registry::governed(strict_guest(&host.channel, "1.0.1", 1), 1);
	app.sync_with(&mut initial).unwrap();
	let trial = app.launch().unwrap();

	app.confirm(&trial.metadata.receipt).unwrap();
	let mut candidate = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 2);
	app.sync_with(&mut candidate).unwrap();
	drop(app);
	expire_rollout(directory.path(), &mut candidate, running(2));
	let path = directory.path().join("rollout.json");
	let bytes = fs::read(&path).unwrap();
	let mut app = open();

	let fallback = app.launch().unwrap();
	assert!(!fallback.metadata.candidate);
	assert_eq!(fallback.metadata.version, Version::new(1, 0, 1));
	assert!(app.recovery_diagnostic().unwrap().contains("expired"));
	candidate.control(running(1));
	assert!(app.sync_with(&mut candidate).is_err());
	candidate.control(running(3));
	app.sync_with(&mut candidate).unwrap();
	drop(app);
	// Replacing just the policy file with an older valid snapshot fails closed.
	fs::write(&path, bytes).unwrap();
	let mut app = open();
	assert!(
		app.observe_rollout(Work::InFlight, Connectivity::Offline)
			.is_err()
	);
	assert!(app.sync_with(&mut candidate).is_err());
	assert_eq!(
		app.launch().unwrap().metadata.version,
		Version::new(1, 0, 1)
	);
}

#[test]
fn strict_confirmation_rechecks_protected_work_and_rolls_back() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let mut app = InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut registry = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 1);
	app.sync_with(&mut registry).unwrap();
	let trial = app.launch().unwrap();
	assert!(trial.metadata.candidate);

	app.observe_rollout(Work::InFlight, Connectivity::Offline)
		.unwrap();
	assert!(app.confirm(&trial.metadata.receipt).is_err());
	app.reject(&trial.metadata.receipt).unwrap();
	assert_eq!(app.launch().unwrap().wasm, BASELINE);
}

#[test]
fn strict_crash_between_selector_commit_and_record_rename_preserves_a_pause() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut registry = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 1);
	let mut app = open();
	app.sync_with(&mut registry).unwrap();
	let path = directory.path().join("rollout.json");

	let old = fs::read(&path).unwrap();
	registry.control(Rollout {
		status: Status::Paused,
		..running(2)
	});
	app.sync_with(&mut registry).unwrap();
	drop(app);

	fs::rename(&path, directory.path().join("rollout.next")).unwrap();
	fs::write(&path, old).unwrap();
	let mut app = open();
	assert_eq!(app.launch().unwrap().wasm, BASELINE);
	registry.control(running(1));
	assert!(app.sync_with(&mut registry).is_err());
	assert!(!directory.path().join("rollout.next").exists());
}

#[test]
fn strict_rejected_trial_cannot_return_through_a_stale_candidate_pointer() {
	let directory = tempfile::tempdir().unwrap();
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let open = || InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	let mut registry = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 1);
	let mut app = open();
	app.sync_with(&mut registry).unwrap();
	let trial = app.launch().unwrap();

	app.reject(&trial.metadata.receipt).unwrap();
	drop(app);
	let release = registry.index.manifest.bundle_hash();
	edit_state(directory.path(), |state| {
		state["candidate"] = serde_json::json!({"status": "ready", "release": release});
	});
	assert_eq!(open().launch().unwrap().wasm, BASELINE);
}

#[test]
fn upgrading_a_legacy_installation_to_a_strict_track_starts_with_the_new_baseline() {
	let directory = tempfile::tempdir().unwrap();
	let mut legacy = InstalledBundles::open(
		directory.path(),
		&native_bundle(0, BASELINE),
		configuration(),
	)
	.unwrap();
	install(&mut legacy, native_bundle(1, REPLACEMENT));
	drop(legacy);
	let host = strict_host(1);
	let baseline = strict_guest(&host.channel, "1.0.0", 0);
	let mut app = InstalledBundles::open(directory.path(), &baseline, host.clone()).unwrap();
	assert_eq!(app.launch().unwrap().wasm, BASELINE);

	let mut registry = Registry::governed(strict_guest(&host.channel, "1.1.0", 1), 1);
	assert_eq!(
		app.sync_with(&mut registry).unwrap().status,
		UpdateStatus::Staged
	);
}

#[test]
fn installed_conditional_polling_persists_etag_and_reuses_304_across_restarts() {
	use leptoskit_codepush::FetchOutcome;

	struct EtagRegistry {
		inner: Registry,
		index_bytes_sent: usize,
		not_modified_hits: usize,
	}

	impl Transport for EtagRegistry {
		fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
			self.inner.fetch(url)
		}

		fn fetch_if_modified(
			&mut self,
			url: &str,
			max_bytes: u64,
			if_none_match: Option<&str>,
		) -> Result<FetchOutcome, CodePushError> {
			let body = self.inner.fetch_within(url, max_bytes)?;
			if !url.ends_with("/index.json") {
				return Ok(FetchOutcome::Modified { body, etag: None });
			}

			let etag = format!("\"{}\"", leptoskit_codepush::hash_bytes(&body));
			if if_none_match == Some(etag.as_str()) {
				self.not_modified_hits += 1;
				return Ok(FetchOutcome::NotModified);
			}

			self.index_bytes_sent += body.len();
			Ok(FetchOutcome::Modified {
				body,
				etag: Some(etag),
			})
		}
	}

	let directory = tempfile::tempdir().expect("installed");
	let baseline = native_bundle(0, BASELINE);
	let v1 = native_bundle(1, REPLACEMENT);

	let mut registry = EtagRegistry {
		inner: Registry::new(v1),
		index_bytes_sent: 0,
		not_modified_hits: 0,
	};

	let mut installed =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("open");
	assert_eq!(
		installed.sync_with(&mut registry).expect("stage").status,
		UpdateStatus::Staged
	);
	let trial = installed.launch().expect("trial");
	installed.confirm(&trial.metadata.receipt).expect("confirm");

	let sent_after_install = registry.index_bytes_sent;
	assert!(sent_after_install > 0);

	// In-memory conditional poll transfers 0 bytes on 304.
	assert_eq!(
		installed.sync_with(&mut registry).expect("poll 1").status,
		UpdateStatus::Current
	);
	assert_eq!(registry.index_bytes_sent, sent_after_install);
	assert_eq!(registry.not_modified_hits, 1);
	drop(installed);

	// Cold restart loads `index_etag` from `state.json` and still gets 304.
	let mut reopened =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("reopen");
	assert_eq!(
		reopened.sync_with(&mut registry).expect("poll 2").status,
		UpdateStatus::Current
	);
	assert_eq!(registry.index_bytes_sent, sent_after_install);
	assert_eq!(registry.not_modified_hits, 2);
	drop(reopened);

	// Changing the configured server URL invalidates the persisted ETag scope.
	let mut relocated_config = configuration();
	relocated_config.server = "https://other-registry.example".to_owned();
	let mut relocated =
		InstalledBundles::open(directory.path(), &baseline, relocated_config).expect("relocated");
	assert_eq!(
		relocated
			.sync_with(&mut registry)
			.expect("relocated poll")
			.status,
		UpdateStatus::Current
	);
	assert!(registry.index_bytes_sent > sent_after_install);
	let sent_after_relocate = registry.index_bytes_sent;
	drop(relocated);

	// Legacy `state.json` without `index_etag` remains deserializable.
	edit_state(directory.path(), |state| {
		let object = state.as_object_mut().expect("state object");
		object.remove("index_etag");
		object.remove("index_etag_scope");
	});
	let mut legacy =
		InstalledBundles::open(directory.path(), &baseline, configuration()).expect("legacy open");
	assert_eq!(
		legacy.sync_with(&mut registry).expect("legacy poll").status,
		UpdateStatus::Current
	);
	assert!(registry.index_bytes_sent > sent_after_relocate);
}

#[cfg(all(feature = "http", feature = "server"))]
fn gzip_test_router(
	store: leptoskit_codepush::ReleaseStore,
	small_payload: &[u8],
	seen_gzip_header: std::sync::Arc<std::sync::atomic::AtomicUsize>,
) -> axum::Router {
	use std::io::Write as _;
	use std::sync::Arc;
	use std::sync::atomic::Ordering;

	use axum::http::HeaderMap;
	use axum::http::HeaderValue;
	use axum::http::StatusCode;
	use axum::http::header;
	use axum::response::IntoResponse;
	use axum::routing::get;
	use flate2::Compression;
	use flate2::write::GzEncoder;

	fn gzip_bytes(data: &[u8]) -> Vec<u8> {
		let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
		encoder.write_all(data).expect("write");
		encoder.finish().expect("finish")
	}

	let small_gzipped = gzip_bytes(small_payload);
	let bomb_gzipped = gzip_bytes(&vec![b'A'; 64 * 1024]);

	leptoskit_codepush::codepush_router(store)
		.route(
			"/gzip",
			get(move |headers: HeaderMap| {
				let seen = Arc::clone(&seen_gzip_header);
				let body = small_gzipped.clone();
				async move {
					if headers
						.get(header::ACCEPT_ENCODING)
						.and_then(|value| value.to_str().ok())
						.is_some_and(|value| value.contains("gzip"))
					{
						seen.fetch_add(1, Ordering::Relaxed);
					}
					(
						StatusCode::OK,
						[(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"))],
						body,
					)
						.into_response()
				}
			}),
		)
		.route(
			"/bomb",
			get(move || {
				let body = bomb_gzipped.clone();
				async move {
					(
						StatusCode::OK,
						[(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"))],
						body,
					)
						.into_response()
				}
			}),
		)
}

#[cfg(all(feature = "http", feature = "server"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_transport_negotiates_gzip_bounds_expansion_and_handles_304() {
	use std::sync::Arc;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	use leptoskit_codepush::FetchOutcome;
	use leptoskit_codepush::installed::HttpTransport;

	let seen_gzip_header = Arc::new(AtomicUsize::new(0));
	let small_payload = b"hello compressed codepush world".repeat(16);

	let temporary = tempfile::tempdir().expect("fixture");
	let source = temporary.path().join("replacement");
	fs::create_dir(&source).expect("source");
	fs::write(source.join("app.wasm"), REPLACEMENT).expect("module");
	fs::write(
		source.join("runtime.json"),
		serde_json::to_vec(&contract()).expect("descriptor"),
	)
	.expect("runtime");
	let store =
		leptoskit_codepush::ReleaseStore::open(temporary.path().join("registry")).expect("store");
	store
		.ingest_directory(
			&publisher(),
			"counter",
			"production",
			&Version::new(1, 0, 0),
			1,
			&source,
			false,
		)
		.expect("publish");

	let router = gzip_test_router(store, &small_payload, Arc::clone(&seen_gzip_header));
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
		.await
		.expect("bind");
	let address = listener.local_addr().expect("address");
	let server = tokio::spawn(async move {
		axum::serve(listener, router).await.expect("serve");
	});

	let base = format!("http://{address}");
	let expected_small = small_payload.clone();
	let installed_path = temporary.path().join("installed");
	let mut config = configuration();
	config.server = base.clone();
	config.allow_http = true;

	tokio::task::spawn_blocking(move || {
		let mut transport = HttpTransport::new(true);

		// 1. Gzip negotiation + decompression.
		let decoded = transport
			.fetch_within(&format!("{base}/gzip"), 4096)
			.expect("gzip fetch");
		assert_eq!(decoded, expected_small);

		// 2. Bounded gzip decompression rejects expansion over `max_bytes`.
		let bomb_err = transport
			.fetch_within(&format!("{base}/bomb"), 4096)
			.expect_err("gzip bomb must be rejected");
		assert!(
			matches!(bomb_err, CodePushError::Transport(_)),
			"{bomb_err:?}"
		);

		// 3. Real `codepush_router` `ETag` + `If-None-Match` -> `304 Not Modified`.
		let index_url = format!("{base}/counter/production/index.json");
		let FetchOutcome::Modified { body, etag } = transport
			.fetch_if_modified(&index_url, 2 * 1024 * 1024, None)
			.expect("initial index")
		else {
			panic!("expected 200 Modified on initial fetch");
		};
		assert!(!body.is_empty());
		let etag = etag.expect("server must emit ETag");
		assert_eq!(
			transport
				.fetch_if_modified(&index_url, 2 * 1024 * 1024, Some(&etag))
				.expect("conditional index"),
			FetchOutcome::NotModified
		);

		// 4. `InstalledBundles::sync()` reuses its pooled `HttpTransport` across calls.
		let baseline = native_bundle(0, BASELINE);
		let mut installed =
			InstalledBundles::open(&installed_path, &baseline, config).expect("open");
		assert_eq!(
			installed.sync().expect("first sync").status,
			UpdateStatus::Staged
		);
		let launch = installed.launch().expect("launch");
		installed
			.confirm(&launch.metadata.receipt)
			.expect("confirm");
		assert_eq!(
			installed.sync().expect("repeat sync").status,
			UpdateStatus::Current
		);
	})
	.await
	.expect("worker");

	server.abort();
	assert_eq!(seen_gzip_header.load(Ordering::Relaxed), 1);
}
