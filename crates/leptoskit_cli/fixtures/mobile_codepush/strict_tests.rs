use axum::body::Body;
use leptoskit_codepush::ChannelIndex;
use leptoskit_codepush::CodePushError;
use leptoskit_codepush::Transport;
use leptoskit_codepush::UpdateOffer;
use leptoskit_codepush::bundle_directory_as;
use leptoskit_codepush::installed::UpdateStatus;
use leptoskit_codepush::rollout::Action;
use leptoskit_codepush::rollout::Connectivity;
use leptoskit_codepush::rollout::RolloutState;
use leptoskit_codepush::rollout::SignedRollout;
use leptoskit_codepush::rollout::Work;
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[test]
fn fresh_native_scaffold_accepts_internal_track_and_counter_versions() -> Result<()> {
	let root = tempfile::tempdir()?;
	let app = root.path().join("app");
	leptoskit_cli::new_project::run_with_sdk(
		path(&app)?,
		leptoskit_config::Platform::Native,
		Some(APP),
		Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")),
	)?;
	let key = super::super::ephemeral_signer()?;
	let mut config = super::super::codepush_config(&app, "http://127.0.0.1:1234", &key)?;
	assert!(config["codepush"].get("native_track").is_none());
	configure_track(&app, &mut config)?;

	for version in ["1.0.0", "1.0.1", "1.0.2", "2.2.0", "2.0.0"] {
		prepare_counter(&app, &mut config, version, 1, false, false)?;
		let loaded = leptoskit_config::LeptoskitConfig::load_from(&app)?;
		assert_eq!(loaded.app.version, Version::parse(version)?);
		assert_eq!(
			loaded.codepush.native_track.unwrap().distribution,
			"internal"
		);
		assert_eq!(loaded.codepush.public_keys, [key.public_key().to_hex()]);
		assert!(loaded.codepush.enabled && loaded.codepush.allow_http);
		let manifest: toml::Value = toml::from_str(&fs::read_to_string(
			app.join(format!("{APP}_app/Cargo.toml")),
		)?)?;
		assert_eq!(manifest["package"]["version"].as_str(), Some(version));
		let counter: serde_json::Value =
			serde_json::from_slice(&fs::read(app.join("build.json"))?)?;
		assert_eq!(counter, json!({"build": 1}));
	}

	let source = app.join(format!("{APP}_app/src/lib.rs"));
	prepare_counter(&app, &mut config, "1.0.0", 1, false, true)?;
	assert_eq!(
		fs::read_to_string(&source)?,
		include_str!("protected_work.rs")
	);
	prepare_counter(&app, &mut config, "1.0.1", 10, false, true)?;
	let hotfix = fs::read_to_string(source)?;
	assert!(hotfix.contains("Counter 1.0.1"));
	assert!(hotfix.contains("const STEP: u32 = 10;"));
	Ok(())
}

// Exercise the same routes and SDK as a device, without a socket or native build.
struct Local {
	runtime: tokio::runtime::Runtime,
	router: Router,
	requests: Vec<String>,
}

impl Transport for Local {
	fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
		self.requests.push(url.to_owned());
		let request = Request::get(url).body(Body::empty()).unwrap();
		self.runtime.block_on(async {
			let response = self.router.clone().oneshot(request).await.unwrap();
			match response.status() {
				StatusCode::OK => Ok(to_bytes(response.into_body(), 1 << 20)
					.await
					.unwrap()
					.to_vec()),
				StatusCode::NOT_FOUND => Err(CodePushError::NotFound(url.into())),
				status => Err(CodePushError::Transport(status.to_string())),
			}
		})
	}
}

// A Wasm v1 module with a custom section named after the five-byte version.
fn module(version: &str) -> Vec<u8> {
	[b"\0asm\x01\0\0\0\0\x06\x05".as_slice(), version.as_bytes()].concat()
}

fn fixture(root: &Path) -> Result<(Registry, UpdateConfiguration, Local)> {
	let key = super::super::ephemeral_signer()?;
	let protocol = json!({"guest_abi": 1, "bridge": 1});
	let host = |major| -> Result<UpdateConfiguration> {
		let mut host: UpdateConfiguration = serde_json::from_value(json!({
			"app": APP, "enabled": true, "allow_http": true, "server": "http://127.0.0.1:1234",
			"public_keys": [key.public_key().to_hex()], "channel": "",
			"track": {"package_id": "com.leptoskit.mobilecodepush", "distribution": "internal",
				"logical_channel": CHANNEL, "native_version": format!("{major}.0.0"), "native_build": 1},
			"runtime": {"abi": 1, "shell": "mobile-v1/ios", "plugins": [], "format_version": 2,
				"host": {"format_version": 1, "platform": "ios", "flavor": "ios-simulator",
					"experimental": false, "protocol": protocol, "capabilities": [], "plugins": []}}
		}))?;
		host.channel = host.track.as_ref().unwrap().channel(APP, &host.runtime)?;
		Ok(host)
	};
	let old = host(1)?;
	let new = host(2)?;
	let runtime = json!({"abi": 1, "shell": "mobile-v1/ios", "plugins": [], "format_version": 2,
		"requirements": {"format_version": 1, "protocol": protocol, "required": []}});

	for version in ["1.0.0", "1.0.1", "1.0.2", "2.0.0", "2.2.0"] {
		let dir = root.join(version);
		fs::create_dir(&dir)?;
		fs::write(dir.join("runtime.json"), serde_json::to_vec(&runtime)?)?;

		fs::write(dir.join("app.wasm"), module(version))?;
	}

	let (registry, router) = Registry::start(root, key, old, &new)?;
	let local = Local {
		runtime: tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()?,
		router,
		requests: vec![],
	};
	Ok((registry, new, local))
}

fn open(root: &Path, host: &UpdateConfiguration) -> Result<InstalledBundles> {
	let version = &host.track.as_ref().unwrap().native_version;
	let file = root.join(format!("{version}.lkb"));

	if !file.exists() {
		bundle_directory_as(
			&root.join(version.to_string()),
			&file,
			APP,
			&host.channel,
			version.clone(),
			0,
		)?;
	}

	Ok(InstalledBundles::open(
		&root.join("installed"),
		&fs::read(file)?,
		host.clone(),
	)?)
}

#[test]
fn controls_sign_the_exact_track_and_advance_revisions() -> Result<()> {
	let root = tempfile::tempdir()?;
	let (mut registry, new, mut local) = fixture(root.path())?;
	let host = registry.old.clone();
	let mut tampered = host.clone();
	tampered
		.track
		.as_mut()
		.unwrap()
		.package_id
		.push_str(".other");
	assert!(open(root.path(), &tampered).is_err());
	assert!(registry.ingest(&host, "2.2.0", "2.2.0").is_err());
	let keys = TrustedKeys::from_hex(&host.public_keys)?;

	let track = Track {
		app: APP,
		channel: &host.channel,
		keys: &keys,
	};
	let mut state = RolloutState::default();
	assert!(registry.command("publish").is_err());
	for (command, revision, status) in [
		("resume", 2, Status::Running),
		("pause", 3, Status::Paused),
		("withdraw", 4, Status::Withdrawn),
	] {
		registry.command(command)?;
		let bytes = local.fetch(&format!(
			"{}/{APP}/{}/index.json",
			host.server, host.channel
		))?;
		let index: ChannelIndex = serde_json::from_slice(&bytes)?;
		assert_eq!(index.format_version, 2);
		host.verify_target(&index.manifest)?;
		assert!(new.verify_target(&index.manifest).is_err());
		let control: SignedRollout = serde_json::from_value(
			serde_json::from_slice::<serde_json::Value>(&bytes)?["rollout"].clone(),
		)?;
		let offer = UpdateOffer {
			manifest: index.manifest,
			signature: index.signature,
			download_url: String::new(),
			delta_url: None,
			binary_delta_url: None,
			delta_base_hash: None,
		};
		let policy = state.accept(
			track,
			&offer,
			&control,
			SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
		)?;
		assert_eq!((policy.status, policy.revision), (status, revision));
	}
	Ok(())
}

#[test]
fn held_update_waits_for_recovery_and_another_cold_start() -> Result<()> {
	let root = tempfile::tempdir()?;
	let (mut registry, _, mut local) = fixture(root.path())?;
	let old = registry.old.clone();
	let mut first = open(root.path(), &old)?;
	let baseline = first.launch()?;
	first.confirm(&baseline.metadata.receipt)?;
	assert_eq!(first.sync_with(&mut local)?.status, UpdateStatus::Current);
	assert_eq!(
		first
			.observe_rollout(Work::InFlight, Connectivity::Online)?
			.unwrap()
			.action,
		Action::Defer
	);

	// The host reports Running on token completion. Only recovery clears the hold.
	assert_eq!(
		first
			.observe_rollout(Work::Running, Connectivity::Online)?
			.unwrap()
			.action,
		Action::Defer
	);
	drop(first);

	registry.command("resume")?;
	let mut second = open(root.path(), &old)?;
	let launch = second.launch()?;
	assert_eq!(launch.wasm, baseline.wasm);
	second.confirm(&launch.metadata.receipt)?;
	assert_eq!(second.sync_with(&mut local)?.status, UpdateStatus::Staged);
	assert!(second.eligible_staged_release()?.is_none());
	assert_eq!(
		second
			.observe_rollout(Work::SafePoint, Connectivity::Online)?
			.unwrap()
			.action,
		Action::SaveOrRecover
	);

	drop(second);

	let mut third = open(root.path(), &old)?;
	let held = third.launch()?;
	assert_eq!(held.wasm, baseline.wasm);
	third.confirm(&held.metadata.receipt)?;
	assert_eq!(
		third
			.observe_rollout(Work::SafePoint, Connectivity::Online)?
			.unwrap()
			.action,
		Action::SaveOrRecover
	);
	assert_eq!(
		third
			.observe_rollout(Work::SavedOrRecovered, Connectivity::Online)?
			.unwrap()
			.action,
		Action::Activate
	);
	assert!(third.eligible_staged_release()?.is_some());
	assert_eq!(third.launch()?.wasm, baseline.wasm);

	drop(third);
	assert_eq!(open(root.path(), &old)?.launch()?.wasm, module("1.0.1"));
	Ok(())
}

#[test]
fn native_tracks_reject_misdirection_and_faults_then_recover_on_cold_start() -> Result<()> {
	let root = tempfile::tempdir()?;
	let (mut registry, new, mut local) = fixture(root.path())?;
	let old = &registry.old.clone();
	let mut first = open(root.path(), old)?;
	assert_eq!(first.launch()?.wasm, module("1.0.0"));
	assert_eq!(first.sync_with(&mut local)?.status, UpdateStatus::Current);
	registry.command("mismatch")?;
	assert!(matches!(
		first.sync_with(&mut local),
		Err(CodePushError::WrongTarget { .. })
	));

	assert_eq!(local.requests.len(), 2);
	registry.command("resume")?;

	for fault in ["partial", "invalid"] {
		registry.command(fault)?;
		assert!(first.sync_with(&mut local).is_err());
		assert!(local.requests.last().unwrap().ends_with("/release.lkb"));
		drop(first);
		first = open(root.path(), old)?;
		assert_eq!(first.launch()?.wasm, module("1.0.0"));
	}

	registry.command("online")?;
	assert_eq!(first.sync_with(&mut local)?.status, UpdateStatus::Staged);
	assert_eq!(first.launch()?.wasm, module("1.0.0"));
	drop(first);
	let mut second = open(root.path(), old)?;
	let trial = second.launch()?;
	assert_eq!(trial.wasm, module("1.0.1"));
	second.confirm(&trial.metadata.receipt)?;
	registry.command("broken")?;
	assert_eq!(second.sync_with(&mut local)?.status, UpdateStatus::Staged);
	drop(second);
	let mut third = open(root.path(), old)?;
	let failed = third.launch()?;
	assert_eq!(failed.wasm, module("1.0.2"));
	third.reject(&failed.metadata.receipt)?;
	assert_eq!(third.launch()?.wasm, module("1.0.1"));
	assert_eq!(third.sync_with(&mut local)?.status, UpdateStatus::Current);
	registry.command("rollback")?;
	assert_eq!(third.sync_with(&mut local)?.status, UpdateStatus::Staged);
	drop(third);
	let mut fourth = open(root.path(), old)?;
	let restored = fourth.launch()?;
	assert_eq!(restored.wasm, module("1.0.0"));
	assert_eq!(restored.metadata.version, Version::new(1, 0, 3));
	fourth.confirm(&restored.metadata.receipt)?;
	registry.command("offline")?;
	assert!(fourth.sync_with(&mut local).is_err());
	drop(fourth);

	// Installing the new host over the old one preserves the installation directory.
	registry.command("online")?;
	let mut other = open(root.path(), &new)?;
	assert_eq!(other.launch()?.wasm, module("2.0.0"));
	assert_eq!(other.sync_with(&mut local)?.version, Version::new(2, 2, 0));
	drop(other);
	assert_eq!(open(root.path(), &new)?.launch()?.wasm, module("2.2.0"));
	Ok(())
}
