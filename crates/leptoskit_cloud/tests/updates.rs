//! End-to-end integration tests for LeptosKit Cloud hosted `CodePush` and native
//! desktop auto-updates: signing enforcement (macOS & Windows required, Linux
//! optional), streaming 200 OK `CodePush` delivery with `LKD2` binary deltas,
//! 307 presigned native artifact/delta delivery, background forced swap, and
//! automatic retention cleanup.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use leptoskit_cloud::archive::Digest;
use leptoskit_cloud::updates::codepush_base_url;
use leptoskit_cloud::updates::native_artifact_url;
use leptoskit_cloud::updates::native_delta_url;
use leptoskit_codepush::delta::create_delta_with_hashes;
use leptoskit_codepush::installed::InstalledBundles;
use leptoskit_codepush::installed::UpdateConfiguration;
use leptoskit_codepush::installed::UpdateStatus;
use leptoskit_codepush::layout::ChannelIndex;
use leptoskit_codepush::layout::INDEX_FORMAT_VERSION;
use leptoskit_codepush::manifest::bundle_directory_as;
use leptoskit_codepush::signing::ReleaseSigningKey;
use leptoskit_plugin_updater::ArtifactFormat;
use leptoskit_plugin_updater::AutoUpdater;
use leptoskit_plugin_updater::DefaultPlatformInstaller;
use leptoskit_plugin_updater::DeltaArtifact;
use leptoskit_plugin_updater::NoopOsSignatureVerifier;
use leptoskit_plugin_updater::PlatformArtifact;
use leptoskit_plugin_updater::ReleaseManifest;
use leptoskit_plugin_updater::RetentionPolicy;
use leptoskit_plugin_updater::SignedReleaseManifest;
use leptoskit_plugin_updater::SigningPolicy;
use leptoskit_plugin_updater::TargetPlatformId;
use leptoskit_plugin_updater::UpdateChannel;
use leptoskit_plugin_updater::UpdateMode;
use leptoskit_plugin_updater::UpdaterSigningKey;
use leptoskit_plugin_updater::signing::sha256_hex;
use semver::Version;
use serde_json::json;
use support::App;
use support::As;

async fn upload_blob(
	app: &App,
	caller: As<'_>,
	org: &str,
	project: &str,
	env: &str,
	kind: &str,
	bytes: &[u8],
) -> String {
	let digest = Digest::of(bytes);
	let answer = app
		.call(
			"begin_update_upload",
			json!({
				"organization": org,
				"project": project,
				"environment": env,
				"kind": kind,
				"digest": digest,
				"size": bytes.len() as u64,
			}),
			caller,
		)
		.await;
	answer.expect(200);
	let body = answer.json();
	let upload_id = body["upload_id"].as_str().expect("upload_id").to_owned();
	let url = body["ticket"]["url"].as_str().expect("ticket url");
	let headers = body["ticket"]["headers"]
		.as_object()
		.expect("ticket headers");

	let client = reqwest::Client::new();
	let mut req = client.put(url);

	for (k, v) in headers {
		req = req.header(k, v.as_str().expect("header string"));
	}

	let put = req.body(bytes.to_vec()).send().await.expect("PUT upload");
	assert!(
		put.status().is_success(),
		"presigned PUT failed: {} {}",
		put.status(),
		put.text().await.unwrap_or_default()
	);
	upload_id
}

fn make_codepush_bundle(
	app: &str,
	channel: &str,
	version: &str,
	build: u64,
	wasm: &[u8],
	key: &ReleaseSigningKey,
) -> (Vec<u8>, String, String) {
	let dir = tempfile::tempdir().expect("tempdir");
	let src = dir.path().join("src");
	std::fs::create_dir_all(&src).expect("create src");
	std::fs::write(src.join("app.wasm"), wasm).expect("write wasm");
	std::fs::write(
		src.join("runtime.json"),
		serde_json::to_vec(&json!({
			"abi": 1,
			"shell": "desk-macos",
			"plugins": []
		}))
		.expect("runtime json"),
	)
	.expect("write runtime.json");
	let out = dir.path().join("release.lkb");
	let manifest = bundle_directory_as(
		&src,
		&out,
		app,
		channel,
		Version::parse(version).expect("semver"),
		build,
	)
	.expect("bundle directory");
	let container = std::fs::read(&out).expect("read container");

	let signature = key.sign(&manifest);
	let index = ChannelIndex {
		format_version: INDEX_FORMAT_VERSION,
		manifest,
		signature: Some(signature.clone()),
	};
	(
		container,
		serde_json::to_string(&index).expect("index json"),
		serde_json::to_string(&signature).expect("sig json"),
	)
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn cloud_codepush_end_to_end_desktop_delta_hot_refresh_and_retention() {
	let app = support::app().await;
	let session = app.sign_in("codepush@example.com").await;
	let caller = As::Session(&session);
	let org = app.personal(caller).await;
	app.call(
		"create_project",
		json!({ "organization": org, "slug": "desk", "name": "Desk" }),
		caller,
	)
	.await
	.expect(200);

	let key = ReleaseSigningKey::from_seed(&[7u8; 32]);
	let mut state = 0x1234_5678_9abc_def0_u64;
	let mut base_wasm: Vec<u8> = (0..128 * 1024)
		.map(|_| {
			state = state
				.wrapping_mul(6_364_136_223_846_793_005)
				.wrapping_add(1_442_695_040_888_963_407);
			(state >> 32) as u8
		})
		.collect();
	base_wasm[..8].copy_from_slice(b"\0asm\x01\0\0\0");
	let mut v2_wasm = base_wasm.clone();
	v2_wasm[120 * 1024..120 * 1024 + 36].copy_from_slice(&[0x5A; 36]);
	let mut v3_wasm = v2_wasm.clone();
	v3_wasm[124 * 1024..124 * 1024 + 48].copy_from_slice(&[0xA5; 48]);

	let (c1, idx1, sig1) = make_codepush_bundle("desk", "production", "1.0.0", 1, &base_wasm, &key);
	let (c2, idx2, sig2) = make_codepush_bundle("desk", "production", "1.0.1", 2, &v2_wasm, &key);
	let (c3, idx3, sig3) = make_codepush_bundle("desk", "production", "1.0.2", 3, &v3_wasm, &key);

	let c1_hash = sha256_hex(&c1);
	let c3_hash = sha256_hex(&c3);
	let delta_1_to_3 = create_delta_with_hashes(&c1, &c3, c1_hash.clone(), c3_hash)
		.encode_binary()
		.expect("encode binary delta");
	assert!(
		delta_1_to_3.len() < c3.len() / 5,
		"expected compact LKD2 delta ({} bytes vs {} bytes)",
		delta_1_to_3.len(),
		c3.len()
	);

	// Publish v1, v2, and v3 (v3 carries an LKD2 binary delta from v1 -> v3).
	for (version, build, container, idx, sig, deltas) in [
		("1.0.0", 1u64, &c1, &idx1, &sig1, Vec::new()),
		("1.0.1", 2u64, &c2, &idx2, &sig2, Vec::new()),
		(
			"1.0.2",
			3u64,
			&c3,
			&idx3,
			&sig3,
			vec![(format!("{c1_hash}.lkdelta"), delta_1_to_3.as_slice())],
		),
	] {
		let bundle_id = upload_blob(
			&app,
			caller,
			&org,
			"desk",
			"production",
			"codepush-bundle",
			container,
		)
		.await;
		let mut delta_inputs = Vec::new();

		for (filename, bytes) in deltas {
			let delta_id = upload_blob(
				&app,
				caller,
				&org,
				"desk",
				"production",
				"codepush-delta",
				bytes,
			)
			.await;
			delta_inputs.push(json!({ "filename": filename, "upload_id": delta_id }));
		}

		let published = app
			.call(
				"publish_codepush_release",
				json!({
					"organization": org,
					"project": "desk",
					"environment": "production",
					"app": "desk",
					"channel": "production",
					"version": version,
					"build": build,
					"bundle_upload_id": bundle_id,
					"index_json": idx,
					"signature_json": sig,
					"deltas": delta_inputs,
				}),
				caller,
			)
			.await;
		published.expect(200);
	}

	// Verify a desktop client running v1 syncs v3 directly from LeptosKit Cloud
	// (200 OK direct streaming, zero redirects) and hot-refreshes in-app!
	let server_url = codepush_base_url(&app.origin, &org, "desk", "production");
	let key_hex = key.public_key().to_hex();
	let v3_expected = v3_wasm.clone();
	let sync_result = tokio::task::spawn_blocking(move || {
		let dir = tempfile::tempdir().expect("tempdir");
		let config_json = serde_json::to_vec(&json!({
			"enabled": true,
			"app": "desk",
			"channel": "production",
			"server": server_url,
			"public_keys": [key_hex],
			"allow_http": true,
			"activation": "in-app",
			"runtime": {
				"abi": 1,
				"shell": "desk-macos",
				"plugins": []
			}
		}))
		.expect("config json");
		let config = UpdateConfiguration::from_json(&config_json).expect("parse config");

		let mut bundles = InstalledBundles::open(dir.path(), &c1, config).expect("open bundles");
		let first = bundles.launch().expect("launch embedded v1");
		assert_eq!(first.metadata.build, 1);
		bundles
			.confirm(&first.metadata.receipt)
			.expect("confirm v1");

		let outcome = bundles.sync().expect("sync v3 from Cloud");
		assert_eq!(outcome.status, UpdateStatus::Staged, "{outcome:?}");

		let refreshed = bundles
			.launch_staged_in_app()
			.expect("hot refresh in-app")
			.expect("staged v3 ready");
		assert_eq!(refreshed.metadata.build, 3);
		assert_eq!(refreshed.wasm.as_slice(), v3_expected.as_slice());
		bundles
			.confirm(&refreshed.metadata.receipt)
			.expect("confirm v3");
		bundles.cleanup().expect("cleanup old on device")
	})
	.await
	.expect("blocking task");
	let _ = sync_result;

	// Configure retention to keep 1 previous release, then run the Cloud sweeper.
	app.call(
		"set_update_retention",
		json!({
			"organization": org,
			"project": "desk",
			"environment": "production",
			"codepush_keep_previous": 1,
			"native_keep_previous": 1,
		}),
		caller,
	)
	.await
	.expect(200);

	let swept = app.control.sweep().await.expect("sweep");
	assert!(
		swept.updates >= 1,
		"expected sweeper to prune old v1: {swept:?}"
	);

	let remaining = app
		.call(
			"codepush_releases",
			json!({
				"organization": org,
				"project": "desk",
				"environment": "production",
				"app": "desk",
				"channel": "production",
			}),
			caller,
		)
		.await;
	remaining.expect(200);
	let list = remaining.json();
	let versions: Vec<&str> = list
		.as_array()
		.expect("array")
		.iter()
		.map(|r| r["version"].as_str().unwrap())
		.collect();
	assert_eq!(versions, vec!["1.0.2", "1.0.1"]);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn cloud_native_updater_signing_enforcement_delta_forced_swap_and_cleanup() {
	let app = support::app().await;
	let session = app.sign_in("updater@example.com").await;
	let caller = As::Session(&session);
	let org = app.personal(caller).await;
	app.call(
		"create_project",
		json!({ "organization": org, "slug": "desk", "name": "Desk" }),
		caller,
	)
	.await
	.expect(200);

	let signing_key = UpdaterSigningKey::from_seed(&[19u8; 32]);
	let pub_hex = signing_key.public_key_hex();

	// 1. Unsigned macOS release MUST be rejected (`signature_required`).
	let mac_bytes = b"fake-macos-unsigned".to_vec();
	let mac_upload = upload_blob(
		&app,
		caller,
		&org,
		"desk",
		"production",
		"native-artifact",
		&mac_bytes,
	)
	.await;
	let mut mac_artifacts = BTreeMap::new();
	mac_artifacts.insert(
		TargetPlatformId::MacosAarch64,
		PlatformArtifact {
			url: native_artifact_url(
				&app.origin,
				&org,
				"desk",
				"production",
				"stable",
				"0.9.0",
				"macos-aarch64",
				"desk.tar.gz",
			),
			sha256_hex: sha256_hex(&mac_bytes),
			size_bytes: mac_bytes.len() as u64,
			signature: None,
			format: ArtifactFormat::TarGz,
			filename: Some("desk.tar.gz".into()),
			os_signed: false,
			deltas: Vec::new(),
		},
	);
	let unsigned_mac = SignedReleaseManifest::unsigned(ReleaseManifest {
		version: "0.9.0".into(),
		channel: UpdateChannel::Stable,
		notes: Some("unsigned mac".into()),
		published_unix: Some(1_767_000_000),
		mandatory: false,
		minimum_version: None,
		rollout_percent: Some(100),
		artifacts: mac_artifacts,
	});
	let rejected = app
		.call(
			"publish_native_release",
			json!({
				"organization": org,
				"project": "desk",
				"environment": "production",
				"channel": "stable",
				"manifest_json": serde_json::to_string(&unsigned_mac).unwrap(),
				"objects": [{
					"kind": "artifact",
					"target": "macos-aarch64",
					"filename": "desk.tar.gz",
					"upload_id": mac_upload,
				}],
			}),
			caller,
		)
		.await;
	assert_eq!(rejected.status, 400, "{}", rejected.text);
	assert!(
		rejected.text.contains("signature_required"),
		"{}",
		rejected.text
	);

	// 2. Unsigned Linux release MUST be allowed (Linux signing defaults to optional).
	let linux_bytes = b"unsigned-linux-bin".to_vec();
	let linux_upload = upload_blob(
		&app,
		caller,
		&org,
		"desk",
		"production",
		"native-artifact",
		&linux_bytes,
	)
	.await;
	let mut linux_artifacts = BTreeMap::new();
	linux_artifacts.insert(
		TargetPlatformId::LinuxX86_64,
		PlatformArtifact {
			url: native_artifact_url(
				&app.origin,
				&org,
				"desk",
				"production",
				"beta",
				"0.9.1-beta.1",
				"linux-x86_64",
				"desk",
			),
			sha256_hex: sha256_hex(&linux_bytes),
			size_bytes: linux_bytes.len() as u64,
			signature: None,
			format: ArtifactFormat::Binary,
			filename: Some("desk".into()),
			os_signed: false,
			deltas: Vec::new(),
		},
	);
	let unsigned_linux = SignedReleaseManifest::unsigned(ReleaseManifest {
		version: "0.9.1-beta.1".into(),
		channel: UpdateChannel::Beta,
		notes: Some("unsigned linux beta".into()),
		published_unix: Some(1_767_000_000),
		mandatory: false,
		minimum_version: None,
		rollout_percent: Some(100),
		artifacts: linux_artifacts,
	});
	app.call(
		"publish_native_release",
		json!({
			"organization": org,
			"project": "desk",
			"environment": "production",
			"channel": "beta",
			"manifest_json": serde_json::to_string(&unsigned_linux).unwrap(),
			"objects": [{
				"kind": "artifact",
				"target": "linux-x86_64",
				"filename": "desk",
				"upload_id": linux_upload,
			}],
		}),
		caller,
	)
	.await
	.expect(200);

	// 3. Publish signed 1.0.0, 1.1.0, and 1.2.0 (mandatory) with an LKD2 binary
	//    delta from 1.0.0 -> 1.2.0 on the host's current target!
	let target = TargetPlatformId::current().expect("supported desktop test host");
	let target_str = target.as_str();
	let mut v1_bin = vec![0x42u8; 512 * 1024];

	for (i, b) in v1_bin.iter_mut().enumerate() {
		*b = ((i.wrapping_mul(31) ^ (i >> 5)) & 0xff) as u8;
	}

	let mut v2_bin = v1_bin.clone();
	v2_bin[1000..1128].fill(0x11);
	let mut v3_bin = v1_bin.clone();
	v3_bin[4096..4224].fill(0xEE);

	v3_bin[250_000..250_064].fill(0x77);

	let v1_sha = sha256_hex(&v1_bin);
	let v3_sha = sha256_hex(&v3_bin);
	let delta_1_to_3 = create_delta_with_hashes(&v1_bin, &v3_bin, v1_sha.clone(), v3_sha)
		.encode_binary()
		.expect("encode binary delta");
	assert!(
		delta_1_to_3.len() < 16 * 1024,
		"expected tiny LKD2 binary delta, got {} bytes",
		delta_1_to_3.len()
	);

	for (version, bin, mandatory, delta_opt) in [
		("1.0.0", &v1_bin, false, None),
		("1.1.0", &v2_bin, false, None),
		(
			"1.2.0",
			&v3_bin,
			true,
			Some((v1_sha.clone(), delta_1_to_3.as_slice())),
		),
	] {
		let art_upload = upload_blob(
			&app,
			caller,
			&org,
			"desk",
			"production",
			"native-artifact",
			bin,
		)
		.await;
		let mut objects = vec![json!({
			"kind": "artifact",
			"target": target_str,
			"filename": "desk-bin",
			"upload_id": art_upload,
		})];
		let mut deltas_meta = Vec::new();

		if let Some((from_sha, delta_bytes)) = delta_opt {
			let delta_name = "from-1.0.0.lkdelta".to_owned();
			let delta_upload = upload_blob(
				&app,
				caller,
				&org,
				"desk",
				"production",
				"native-delta",
				delta_bytes,
			)
			.await;
			objects.push(json!({
				"kind": "delta",
				"target": target_str,
				"filename": delta_name,
				"upload_id": delta_upload,
			}));
			let delta_sha = sha256_hex(delta_bytes);
			deltas_meta.push(DeltaArtifact {
				base_sha256: from_sha,
				url: native_delta_url(
					&app.origin,
					&org,
					"desk",
					"production",
					"stable",
					version,
					target_str,
					&delta_name,
				),
				sha256_hex: delta_sha.clone(),
				size_bytes: delta_bytes.len() as u64,
				signature: Some(signing_key.sign_sha256(&delta_sha)),
			});
		}

		let sha = sha256_hex(bin);
		let mut artifacts = BTreeMap::new();
		artifacts.insert(
			target,
			PlatformArtifact {
				url: native_artifact_url(
					&app.origin,
					&org,
					"desk",
					"production",
					"stable",
					version,
					target_str,
					"desk-bin",
				),
				sha256_hex: sha.clone(),
				size_bytes: bin.len() as u64,
				signature: Some(signing_key.sign_sha256(&sha)),
				format: ArtifactFormat::Binary,
				filename: Some("desk-bin".into()),
				os_signed: true,
				deltas: deltas_meta,
			},
		);
		let signed = signing_key
			.sign_manifest(ReleaseManifest {
				version: version.into(),
				channel: UpdateChannel::Stable,
				notes: Some(format!("Release {version}")),
				published_unix: Some(1_767_000_000),
				mandatory,
				minimum_version: None,
				rollout_percent: Some(100),
				artifacts,
			})
			.expect("sign manifest");
		app.call(
			"publish_native_release",
			json!({
				"organization": org,
				"project": "desk",
				"environment": "production",
				"channel": "stable",
				"manifest_json": serde_json::to_string(&signed).unwrap(),
				"objects": objects,
			}),
			caller,
		)
		.await
		.expect(200);
	}

	// Verify Electron-style `/check/{target}/{current_version}` endpoint.
	let client = reqwest::Client::new();
	let check_same = client
		.get(format!(
			"{}/_leptoskit/updates/{org}/desk/production/stable/check/{target_str}/1.2.0",
			app.origin
		))
		.send()
		.await
		.expect("check 1.2.0");
	assert_eq!(check_same.status().as_u16(), 204);

	let check_older = client
		.get(format!(
			"{}/_leptoskit/updates/{org}/desk/production/stable/check/{target_str}/1.0.0",
			app.origin
		))
		.send()
		.await
		.expect("check 1.0.0");
	assert_eq!(check_older.status().as_u16(), 200);

	// 4. Run the real AutoUpdater against LeptosKit Cloud: downloads LKD2 delta
	//    via 307 redirect, patches in 64 KiB RAM, forces background swap, and
	//    cleans up backups post-boot!
	let origin = app.origin.clone();
	let org_clone = org.clone();
	let v1_copy = v1_bin.clone();
	let v3_copy = v3_bin.clone();
	let (transferred, final_bytes) = tokio::task::spawn_blocking(move || {
		let dir = tempfile::tempdir().expect("tempdir");
		let live_bin = dir.path().join("desk-bin");
		std::fs::write(&live_bin, &v1_copy).expect("write live v1");
		let store_dir = dir.path().join("updater-store");

		let bytes_transferred = Arc::new(std::sync::atomic::AtomicU64::new(0));
		let counter = Arc::clone(&bytes_transferred);
		let updater = AutoUpdater::builder("1.0.0", &store_dir)
			.cloud(&origin, &org_clone, "desk", "production")
			.channel(UpdateChannel::Stable)
			.mode(UpdateMode::ForceBackground)
			.signing(SigningPolicy::strict_all())
			.public_keys([pub_hex.clone()])
			.allow_http(true)
			.install_target(&live_bin)
			.installer(DefaultPlatformInstaller::with_os_verifier(
				NoopOsSignatureVerifier,
			))
			.relaunch_on_install(false)
			.retention(RetentionPolicy {
				retain_previous_versions: 0,
				..RetentionPolicy::default()
			})
			.on_event(move |event| {
				if let leptoskit_plugin_updater::UpdateEvent::Ready {
					used_delta,
					bytes_transferred,
					..
				} = event
				{
					assert!(used_delta, "expected LKD2 delta from Cloud");
					counter.store(bytes_transferred, std::sync::atomic::Ordering::SeqCst);
				}
			})
			.build()
			.expect("build updater");

		updater
			.check_and_apply_policy()
			.expect("background forced swap");
		let updated_bytes = std::fs::read(&live_bin).expect("read swapped live binary");
		assert_eq!(updated_bytes, v3_copy);

		// Simulate post-restart startup: confirm 1.2.0 and clean up backup!
		let restarted = AutoUpdater::builder("1.2.0", &store_dir)
			.cloud(&origin, &org_clone, "desk", "production")
			.public_keys([pub_hex])
			.allow_http(true)
			.install_target(&live_bin)
			.retention(RetentionPolicy {
				retain_previous_versions: 0,
				..RetentionPolicy::default()
			})
			.build()
			.expect("build restarted updater");
		let cleanup = restarted
			.confirm_and_cleanup()
			.expect("post-boot confirm and cleanup");
		assert!(
			cleanup.removed_backups >= 1,
			"expected old backup cleaned up"
		);
		(
			bytes_transferred.load(std::sync::atomic::Ordering::SeqCst),
			updated_bytes,
		)
	})
	.await
	.expect("blocking updater");

	assert!(
		transferred > 0 && transferred < 16 * 1024,
		"expected compact delta transfer from Cloud, got {transferred} bytes"
	);
	assert_eq!(final_bytes, v3_bin);

	// 5. Prune old native releases on Cloud (keep active 1.2.0 + 1 previous 1.1.0 -> removes 1.0.0).
	let pruned = app
		.call(
			"prune_native_releases",
			json!({
				"organization": org,
				"project": "desk",
				"environment": "production",
				"channel": "stable",
				"keep_previous": 1,
			}),
			caller,
		)
		.await;
	pruned.expect(200);
	let report = pruned.json();
	assert_eq!(report["removed_releases"], 1);
	assert!(report["bytes_reclaimed"].as_u64().unwrap() >= v1_bin.len() as u64);
}

async fn spawn_mock_github_releases_server(asset_path: String, payload: Vec<u8>) -> String {
	use leptoskit_axum::axum::Router;
	use leptoskit_axum::axum::http::StatusCode;
	use leptoskit_axum::axum::http::header;
	use leptoskit_axum::axum::response::IntoResponse;
	use leptoskit_axum::axum::routing::get;

	let bytes = Arc::new(payload);
	let router = Router::new().route(
		&asset_path,
		get(move || {
			let bytes = Arc::clone(&bytes);
			async move {
				(
					StatusCode::OK,
					[(header::CONTENT_TYPE, "application/octet-stream")],
					(*bytes).clone(),
				)
					.into_response()
			}
		}),
	);
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
		.await
		.expect("bind mock github server");
	let addr = listener.local_addr().expect("local addr");
	tokio::spawn(async move {
		let _ = leptoskit_axum::axum::serve(listener, router).await;
	});
	format!("http://{addr}{asset_path}")
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn native_updates_cloud_forwards_github_releases_with_zero_storage_uploads() {
	let app = support::app().await;
	let alice = app.sign_in("alice-gh@example.com").await;
	let caller = As::Session(&alice);
	let org = app.personal(caller).await;
	app.call(
		"create_project",
		json!({ "organization": org, "slug": "ghdesk", "name": "GHDesk" }),
		caller,
	)
	.await
	.expect(200);

	let key = UpdaterSigningKey::generate().expect("updater key");
	let target = TargetPlatformId::LinuxX86_64;
	let v1_bin = vec![0x22u8; 32 * 1024];
	let v2_bin = vec![0x77u8; 32 * 1024];

	let github_asset_url = spawn_mock_github_releases_server(
		"/acme/ghdesk/releases/download/v2.0.0/ghdesk-2.0.0-linux-x86_64".to_owned(),
		v2_bin.clone(),
	)
	.await;

	let origin = app.origin.clone();
	let cloud_artifact_url = native_artifact_url(
		&origin,
		&org,
		"ghdesk",
		"production",
		"stable",
		"2.0.0",
		target.as_str(),
		"ghdesk-2.0.0-linux-x86_64",
	);

	let v2_sha = sha256_hex(&v2_bin);
	let mut artifacts = BTreeMap::new();
	artifacts.insert(
		target,
		PlatformArtifact {
			url: cloud_artifact_url,
			sha256_hex: v2_sha.clone(),
			size_bytes: v2_bin.len() as u64,
			signature: Some(key.sign_sha256(&v2_sha)),
			format: ArtifactFormat::Binary,
			os_signed: false,
			filename: Some("ghdesk-2.0.0-linux-x86_64".to_owned()),
			deltas: Vec::new(),
		},
	);
	let manifest = ReleaseManifest {
		version: "2.0.0".to_owned(),
		channel: UpdateChannel::Stable,
		published_unix: Some(1_770_000_000),
		notes: Some("Hosted on GitHub Releases via LeptosKit Cloud redirect".to_owned()),
		mandatory: true,
		minimum_version: None,
		rollout_percent: Some(100),
		artifacts,
	};
	let signed = key.sign_manifest(manifest).expect("sign");
	let manifest_json = serde_json::to_string(&signed).expect("manifest json");

	// Reject insecure non-HTTP(S) external URLs before accepting valid ones.
	let bad = app
		.call(
			"publish_native_release",
			json!({
				"organization": org,
				"project": "ghdesk",
				"environment": "production",
				"channel": "stable",
				"manifest_json": manifest_json,
				"objects": [{
					"kind": "artifact",
					"target": target.as_str(),
					"filename": "ghdesk-2.0.0-linux-x86_64",
					"external_url": "file:///etc/passwd",
				}],
			}),
			caller,
		)
		.await;
	bad.expect(400);

	// Publish with zero S3 uploads — only external_url pointing to mock GitHub Releases.
	let published = app
		.call(
			"publish_native_release",
			json!({
				"organization": org,
				"project": "ghdesk",
				"environment": "production",
				"channel": "stable",
				"manifest_json": manifest_json,
				"objects": [{
					"kind": "artifact",
					"target": target.as_str(),
					"filename": "ghdesk-2.0.0-linux-x86_64",
					"external_url": github_asset_url,
				}],
			}),
			caller,
		)
		.await;
	published.expect(200);

	// Confirm the Cloud artifact endpoint returns 307 directly to the GitHub URL.
	let no_redirect = reqwest::Client::builder()
		.redirect(reqwest::redirect::Policy::none())
		.build()
		.expect("no-redirect client");
	let redir = no_redirect
		.get(native_artifact_url(
			&origin,
			&org,
			"ghdesk",
			"production",
			"stable",
			"2.0.0",
			target.as_str(),
			"ghdesk-2.0.0-linux-x86_64",
		))
		.send()
		.await
		.expect("GET artifact redirect");
	assert_eq!(redir.status(), reqwest::StatusCode::TEMPORARY_REDIRECT);
	assert_eq!(
		redir
			.headers()
			.get(reqwest::header::LOCATION)
			.and_then(|v| v.to_str().ok()),
		Some(github_asset_url.as_str())
	);

	// Run real AutoUpdater against LeptosKit Cloud: follows 307 -> mock GitHub, verifies Ed25519 + SHA-256, swaps live binary.
	let device = tempfile::tempdir().expect("device tempdir");
	let live_bin = device.path().join("ghdesk");
	std::fs::write(&live_bin, &v1_bin).expect("write v1 bin");
	let store_dir = device.path().join("updater-store");
	let pub_hex = key.public_key_hex();
	let org_clone = org.clone();
	let expected = v2_bin.clone();

	let swapped = tokio::task::spawn_blocking(move || {
		let updater = AutoUpdater::builder("1.0.0", &store_dir)
			.cloud(&origin, &org_clone, "ghdesk", "production")
			.channel(UpdateChannel::Stable)
			.target(target)
			.mode(UpdateMode::ForceBackground)
			.signing(SigningPolicy::default())
			.public_keys([pub_hex])
			.allow_http(true)
			.install_target(&live_bin)
			.installer(DefaultPlatformInstaller::with_os_verifier(
				NoopOsSignatureVerifier,
			))
			.relaunch_on_install(false)
			.build()
			.expect("build updater");
		updater
			.check_and_apply_policy()
			.expect("apply redirected update");
		std::fs::read(&live_bin).expect("read swapped live binary")
	})
	.await
	.expect("blocking redirect swap");

	assert_eq!(swapped, expected);
}
