#![cfg(all(feature = "http", feature = "server"))]

//! End-to-end integration tests for the native desktop auto-updater on Linux,
//! macOS, and Windows.
//!
//! Compiles real native executables (`v1.0.0` and `v2.0.0`) with `rustc` and
//! proves the entire runtime replacement and relaunch pipeline:
//! 1. **Direct `updater_router` + `LKD2` delta + `ForceBackground` + real
//!    process relaunch + automatic cleanup**: verifies the newly swapped
//!    `v2.0.0` binary actually spawns, receives `LEPTOSKIT_UPDATED_FROM=1.0.0`,
//!    writes its marker file, and cleans up old backups / `.old` files on
//!    `confirm_and_cleanup()`.
//! 2. **Simulated LeptosKit Cloud → GitHub Releases `307 Temporary Redirect` +
//!    `Prompt` mode + real process relaunch**: verifies `check()` ->
//!    `Status::Available` -> `download()` (following `307` to a separate mock
//!    GitHub Releases server) -> `Status::Ready` -> `install_and_restart()`
//!    with Ed25519 + SHA-256 verification and real v2.0.0 execution.
//! 3. **macOS `.app` bundle `.tar.gz` atomic swap**: verifies safe archive
//!    extraction and atomic directory replacement of `DemoApp.app` across all
//!    host OSes.
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use axum::Router;
use axum::extract::Path as AxumPath;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use flate2::Compression;
use flate2::write::GzEncoder;
use leptoskit_plugin_updater::ArtifactFormat;
use leptoskit_plugin_updater::AutoUpdater;
use leptoskit_plugin_updater::Backend;
use leptoskit_plugin_updater::DefaultPlatformInstaller;
use leptoskit_plugin_updater::NativeReleaseStore;
use leptoskit_plugin_updater::NoopOsSignatureVerifier;
use leptoskit_plugin_updater::PlatformArtifact;
use leptoskit_plugin_updater::PublishArtifactInput;
use leptoskit_plugin_updater::PublishReleaseOptions;
use leptoskit_plugin_updater::ReleaseManifest;
use leptoskit_plugin_updater::RetentionPolicy;
use leptoskit_plugin_updater::SigningPolicy;
use leptoskit_plugin_updater::Status;
use leptoskit_plugin_updater::TargetPlatformId;
use leptoskit_plugin_updater::UpdateChannel;
use leptoskit_plugin_updater::UpdateMode;
use leptoskit_plugin_updater::UpdaterSigningKey;
use leptoskit_plugin_updater::feed::sha256_hex;
use leptoskit_plugin_updater::install::UPDATED_FROM_ENV;
use leptoskit_plugin_updater::updater_router;
use tempfile::TempDir;

/// Compiles a small standalone native executable for `version` that writes
/// `version=<version>\nupdated_from=<LEPTOSKIT_UPDATED_FROM>\n` atomically to
/// the file path passed in `argv[1]`.
///
/// Includes a deterministic 64 KiB static buffer shared across versions so
/// `v1.0.0 -> v2.0.0` produces a compact `LKD2` binary delta.
fn compile_real_app_binary(dir: &Path, name: &str, version: &str) -> PathBuf {
	let src_path = dir.join(format!("{name}_{}.rs", version.replace('.', "_")));
	let bin_name = if cfg!(windows) {
		format!("{name}.exe")
	} else {
		name.to_owned()
	};

	let out_path = dir.join(bin_name);

	let src = format!(
		r#"
use std::env;
use std::fs;
use std::path::PathBuf;

// Shared deterministic payload across versions so LKD2 deltas stay small.
#[used]
static SHARED_PAD: [u8; 65536] = [0x5Au8; 65536];

fn main() {{
	let _ = SHARED_PAD[0];
	let Some(marker) = env::args_os().nth(1) else {{
		return;
	}};
	let marker = PathBuf::from(marker);
	let from = env::var("{UPDATED_FROM_ENV}").unwrap_or_default();
	let tmp = marker.with_extension("tmp");
	let payload = format!("version={version}\nupdated_from={{from}}\n");
	fs::write(&tmp, payload.as_bytes()).expect("write marker tmp");
	fs::rename(&tmp, &marker).expect("commit marker");
}}
"#
	);
	fs::write(&src_path, src).expect("write helper rust source");

	let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
	let status = Command::new(rustc)
		.arg(&src_path)
		.arg("-O")
		.arg("-C")
		.arg("debuginfo=0")
		.arg("-o")
		.arg(&out_path)
		.status()
		.expect("invoke rustc to build real native test executable");
	assert!(
		status.success(),
		"rustc failed building test app binary for v{version}"
	);
	out_path
}

fn wait_for_marker(path: &Path, timeout: Duration) -> String {
	let deadline = Instant::now() + timeout;

	while Instant::now() < deadline {
		if path.is_file()
			&& let Ok(text) = fs::read_to_string(path)
			&& !text.is_empty()
		{
			return text;
		}
		std::thread::sleep(Duration::from_millis(25));
	}

	panic!(
		"timed out after {:?} waiting for relaunched process to write {}",
		timeout,
		path.display()
	);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn live_force_background_lkd2_delta_swap_relaunch_and_cleanup() {
	let target =
		TargetPlatformId::current().expect("host must be Linux, macOS, or Windows desktop target");

	let temp = TempDir::new().expect("tempdir");
	let build_dir = temp.path().join("builds");
	let store_dir = temp.path().join("release-store");
	let install_dir = temp.path().join("installed");
	let updater_dir = temp.path().join("updater-data");
	fs::create_dir_all(&build_dir).unwrap();
	fs::create_dir_all(&install_dir).unwrap();

	// 1. Compile genuine native v1.0.0 and v2.0.0 executables for this OS.
	let v1_built = compile_real_app_binary(&build_dir, "demo-v1", "1.0.0");
	let v2_built = compile_real_app_binary(&build_dir, "demo-v2", "2.0.0");
	let live_name = if cfg!(windows) {
		"demo-app.exe"
	} else {
		"demo-app"
	};

	let live_path = install_dir.join(live_name);
	fs::copy(&v1_built, &live_path).expect("install v1.0.0");

	// Sanity check: run v1.0.0 directly before updating.
	let marker_v1 = temp.path().join("marker-v1.txt");
	let run_v1 = Command::new(&live_path)
		.arg(&marker_v1)
		.status()
		.expect("run live v1.0.0");
	assert!(run_v1.success());
	assert_eq!(
		fs::read_to_string(&marker_v1).unwrap(),
		"version=1.0.0\nupdated_from=\n"
	);

	// 2. Start a real HTTP updater_router server serving signed releases + LKD2 delta.
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
		.await
		.expect("bind updater server");
	let addr = listener.local_addr().unwrap();
	let base_url = format!("http://{addr}");

	let key = UpdaterSigningKey::from_seed(&[77u8; 32]);
	let pub_hex = key.public_key_hex();
	let release_store = NativeReleaseStore::open(&store_dir).expect("open release store");

	let format = if cfg!(windows) {
		ArtifactFormat::Exe
	} else {
		ArtifactFormat::Binary
	};

	release_store
		.publish(
			&PublishReleaseOptions {
				version: "1.0.0".into(),
				channel: UpdateChannel::Stable,
				notes: Some("Initial release".into()),
				mandatory: false,
				minimum_version: None,
				rollout_percent: Some(100),
				public_base_url: base_url.clone(),
				allow_http: true,
				generate_deltas: false,
				signing_policy: SigningPolicy::default(),
			},
			&[PublishArtifactInput {
				target,
				file_path: v1_built.clone(),
				format: Some(format),
				os_signed: true,
			}],
			Some(&key),
		)
		.expect("publish v1.0.0");

	let published_v2 = release_store
		.publish(
			&PublishReleaseOptions {
				version: "2.0.0".into(),
				channel: UpdateChannel::Stable,
				notes: Some("Live on-the-fly upgrade".into()),
				mandatory: true,
				minimum_version: None,
				rollout_percent: Some(100),
				public_base_url: base_url.clone(),
				allow_http: true,
				generate_deltas: true,
				signing_policy: SigningPolicy::default(),
			},
			&[PublishArtifactInput {
				target,
				file_path: v2_built.clone(),
				format: Some(format),
				os_signed: true,
			}],
			Some(&key),
		)
		.expect("publish v2.0.0");

	let v2_art = published_v2
		.manifest
		.artifacts
		.get(&target)
		.expect("v2 artifact for host target");
	assert!(
		!v2_art.deltas.is_empty(),
		"expected LKD2 binary delta between real v1.0.0 and v2.0.0 executables"
	);

	let router = updater_router(release_store);
	let server_task = tokio::spawn(async move {
		let _ = axum::serve(listener, router).await;
	});

	// 3. Run AutoUpdater in ForceBackground with relaunch_on_install(true)!
	let marker_v2 = temp.path().join("marker-v2.txt");
	let marker_v2_arg = marker_v2.display().to_string();
	let live_for_worker = live_path.clone();
	let store_for_worker = updater_dir.clone();
	let pub_for_worker = pub_hex.clone();
	let url_for_worker = base_url.clone();

	let applied_status = tokio::task::spawn_blocking(move || {
		let updater = AutoUpdater::builder("1.0.0", &store_for_worker)
			.server(url_for_worker)
			.channel(UpdateChannel::Stable)
			.target(target)
			.mode(UpdateMode::ForceBackground)
			.signing(SigningPolicy::default())
			.public_keys([pub_for_worker])
			.allow_http(true)
			.install_target(&live_for_worker)
			.installer(DefaultPlatformInstaller::with_os_verifier(
				NoopOsSignatureVerifier,
			))
			.relaunch_on_install(true)
			.relaunch_args([marker_v2_arg])
			.build()
			.expect("build AutoUpdater");
		updater
			.check_and_apply_policy()
			.expect("download, verify, swap, and relaunch v2.0.0")
	})
	.await
	.expect("join worker");

	assert!(
		matches!(applied_status, Status::Applying { ref version } if version == "2.0.0"),
		"expected Status::Applying(2.0.0), got {applied_status:?}"
	);

	// 4. Verify the REAL newly relaunched v2.0.0 process executed and saw LEPTOSKIT_UPDATED_FROM=1.0.0!
	let observed = wait_for_marker(&marker_v2, Duration::from_secs(15));
	assert_eq!(observed, "version=2.0.0\nupdated_from=1.0.0\n");

	// 5. Simulate v2.0.0 startup confirming the trial and pruning old backups / Windows .old files.
	let live_for_cleanup = live_path.clone();
	let store_for_cleanup = updater_dir.clone();
	let cleanup = tokio::task::spawn_blocking(move || {
		let v2_updater = AutoUpdater::builder("2.0.0", &store_for_cleanup)
			.server(base_url)
			.channel(UpdateChannel::Stable)
			.target(target)
			.public_keys([pub_hex])
			.allow_http(true)
			.install_target(&live_for_cleanup)
			.retention(RetentionPolicy {
				retain_previous_versions: 0,
				..RetentionPolicy::default()
			})
			.build()
			.expect("build v2 AutoUpdater");
		v2_updater
			.confirm_and_cleanup()
			.expect("confirm v2.0.0 and clean up old versions")
	})
	.await
	.expect("join cleanup");

	assert!(
		cleanup.removed_backups >= 1 || cleanup.removed_temp_files >= 1,
		"expected cleanup to reclaim old version backup or .old binary: {cleanup:?}"
	);

	server_task.abort();
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn live_prompt_mode_cloud_307_github_releases_redirect_swap_and_relaunch() {
	let target =
		TargetPlatformId::current().expect("host must be Linux, macOS, or Windows desktop target");

	let temp = TempDir::new().expect("tempdir");
	let build_dir = temp.path().join("builds");
	let install_dir = temp.path().join("installed");
	let updater_dir = temp.path().join("updater-data");
	fs::create_dir_all(&build_dir).unwrap();
	fs::create_dir_all(&install_dir).unwrap();

	let v1_built = compile_real_app_binary(&build_dir, "gh-v1", "1.0.0");
	let v2_built = compile_real_app_binary(&build_dir, "gh-v2", "2.0.0");
	let v2_bytes = fs::read(&v2_built).expect("read v2 bytes");
	let live_name = if cfg!(windows) {
		"gh-app.exe"
	} else {
		"gh-app"
	};

	let live_path = install_dir.join(live_name);
	fs::copy(&v1_built, &live_path).expect("install v1.0.0");

	// 1. Start mock GitHub Releases server holding the real v2.0.0 executable.
	let gh_hits = Arc::new(AtomicUsize::new(0));
	let gh_hits_srv = Arc::clone(&gh_hits);
	let gh_bytes = Arc::new(v2_bytes.clone());
	let gh_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let gh_addr = gh_listener.local_addr().unwrap();
	let gh_filename = if cfg!(windows) {
		"gh-app-2.0.0.exe"
	} else {
		"gh-app-2.0.0"
	};

	let gh_download_url =
		format!("http://{gh_addr}/acme/gh-app/releases/download/v2.0.0/{gh_filename}");

	let gh_router = Router::new().route(
		"/acme/gh-app/releases/download/v2.0.0/{filename}",
		get(move |AxumPath(_filename): AxumPath<String>| {
			let hits = Arc::clone(&gh_hits_srv);
			let payload = Arc::clone(&gh_bytes);
			async move {
				hits.fetch_add(1, Ordering::SeqCst);
				(
					StatusCode::OK,
					[(header::CONTENT_TYPE, "application/octet-stream")],
					(*payload).clone(),
				)
			}
		}),
	);
	let gh_task = tokio::spawn(async move {
		let _ = axum::serve(gh_listener, gh_router).await;
	});

	// 2. Start mock LeptosKit Cloud feed server that serves signed manifest.json
	//    and returns `307 Temporary Redirect` -> mock GitHub Releases URL!
	let cloud_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let cloud_addr = cloud_listener.local_addr().unwrap();
	let cloud_origin = format!("http://{cloud_addr}");
	let cloud_feed_base = format!("{cloud_origin}/_leptoskit/updates/acme/gh-app/production");
	let cloud_artifact_url = format!(
		"{cloud_feed_base}/stable/releases/2.0.0/artifacts/{}/{gh_filename}",
		target.as_str()
	);

	let key = UpdaterSigningKey::from_seed(&[88u8; 32]);
	let pub_hex = key.public_key_hex();
	let v2_sha = sha256_hex(&v2_bytes);
	let format = if cfg!(windows) {
		ArtifactFormat::Exe
	} else {
		ArtifactFormat::Binary
	};

	let mut artifacts = BTreeMap::new();
	artifacts.insert(
		target,
		PlatformArtifact {
			url: cloud_artifact_url,
			sha256_hex: v2_sha.clone(),
			size_bytes: v2_bytes.len() as u64,
			signature: Some(key.sign_sha256(&v2_sha)),
			format,
			filename: Some(gh_filename.to_owned()),
			os_signed: true,
			deltas: Vec::new(),
		},
	);
	let signed_manifest = key
		.sign_manifest(ReleaseManifest {
			version: "2.0.0".into(),
			channel: UpdateChannel::Stable,
			notes: Some("Forwarded from GitHub Releases".into()),
			published_unix: Some(1_770_000_000),
			mandatory: false,
			minimum_version: None,
			rollout_percent: Some(100),
			artifacts,
		})
		.expect("sign manifest");
	let manifest_json = Arc::new(serde_json::to_string(&signed_manifest).unwrap());
	let redirect_target = Arc::new(gh_download_url.clone());

	let manifest_for_route = Arc::clone(&manifest_json);
	let redirect_for_route = Arc::clone(&redirect_target);
	let cloud_router = Router::new()
		.route(
			"/_leptoskit/updates/acme/gh-app/production/stable/manifest.json",
			get(move || {
				let body = Arc::clone(&manifest_for_route);
				async move {
					(
						StatusCode::OK,
						[(header::CONTENT_TYPE, "application/json")],
						(*body).clone(),
					)
				}
			}),
		)
		.route(
			"/_leptoskit/updates/acme/gh-app/production/stable/releases/2.0.0/artifacts/{target}/{filename}",
			get(move || {
				let loc = Arc::clone(&redirect_for_route);
				async move {
					Response::builder()
						.status(StatusCode::TEMPORARY_REDIRECT)
						.header(header::LOCATION, loc.as_str())
						.body(axum::body::Body::empty())
						.unwrap()
						.into_response()
				}
			}),
		);
	let cloud_task = tokio::spawn(async move {
		let _ = axum::serve(cloud_listener, cloud_router).await;
	});

	// 3. Drive Prompt mode: check -> Available -> download (307 -> GitHub) -> Ready -> install_and_restart!
	let marker_v2 = temp.path().join("marker-gh-v2.txt");
	let marker_arg = marker_v2.display().to_string();

	let (s_check, s_dl, s_apply) = tokio::task::spawn_blocking(move || {
		let mut updater = AutoUpdater::builder("1.0.0", &updater_dir)
			.cloud(&cloud_origin, "acme", "gh-app", "production")
			.channel(UpdateChannel::Stable)
			.target(target)
			.mode(UpdateMode::Prompt)
			.signing(SigningPolicy::default())
			.public_keys([pub_hex])
			.allow_http(true)
			.install_target(&live_path)
			.installer(DefaultPlatformInstaller::with_os_verifier(
				NoopOsSignatureVerifier,
			))
			.relaunch_on_install(true)
			.relaunch_args([marker_arg])
			.build()
			.expect("build prompt AutoUpdater");

		let s1 = updater.check().expect("check");
		let s2 = updater.download().expect("download via 307 redirect");
		updater.install_and_restart().expect("install and restart");
		let s3 = updater.status();
		(s1, s2, s3)
	})
	.await
	.expect("join prompt updater");

	assert!(
		matches!(s_check, Status::Available { ref version, mandatory: false, .. } if version == "2.0.0"),
		"expected Available(2.0.0), got {s_check:?}"
	);
	assert!(
		matches!(s_dl, Status::Ready { ref version, .. } if version == "2.0.0"),
		"expected Ready(2.0.0), got {s_dl:?}"
	);
	assert!(
		matches!(s_apply, Status::Applying { ref version } if version == "2.0.0"),
		"expected Applying(2.0.0), got {s_apply:?}"
	);
	assert_eq!(
		gh_hits.load(Ordering::SeqCst),
		1,
		"expected exactly one download hit on the forwarded GitHub Releases server"
	);

	// 4. Confirm the relaunched v2.0.0 process executed cleanly!
	let observed = wait_for_marker(&marker_v2, Duration::from_secs(15));
	assert_eq!(observed, "version=2.0.0\nupdated_from=1.0.0\n");

	cloud_task.abort();
	gh_task.abort();
}

#[test]
fn macos_app_bundle_tar_gz_atomic_swap_and_backup_verification() {
	let temp = TempDir::new().expect("tempdir");
	let app_v1 = temp.path().join("Applications/Demo.app");
	fs::create_dir_all(app_v1.join("Contents/MacOS")).unwrap();
	fs::write(app_v1.join("Contents/Info.plist"), "<plist>1.0.0</plist>").unwrap();
	fs::write(app_v1.join("Contents/MacOS/Demo"), b"macho-v1").unwrap();

	// Package v2.0.0 Demo.app into a real `.tar.gz` archive.
	let archive_path = temp.path().join("Demo-2.0.0-macos-aarch64.tar.gz");
	{
		let file = fs::File::create(&archive_path).unwrap();
		let gz = GzEncoder::new(file, Compression::default());
		let mut tar = tar::Builder::new(gz);

		let v2_src = temp.path().join("v2-stage/Demo.app");
		fs::create_dir_all(v2_src.join("Contents/MacOS")).unwrap();
		fs::write(v2_src.join("Contents/Info.plist"), "<plist>2.0.0</plist>").unwrap();
		fs::write(v2_src.join("Contents/MacOS/Demo"), b"macho-v2").unwrap();
		tar.append_dir_all("Demo.app", &v2_src).unwrap();
		tar.finish().unwrap();
	}

	let key = UpdaterSigningKey::from_seed(&[33u8; 32]);
	let store_dir = temp.path().join("store");
	let release_store = NativeReleaseStore::open(&store_dir).unwrap();
	let archive_bytes = fs::read(&archive_path).unwrap();
	let sha = sha256_hex(&archive_bytes);
	let mut store =
		leptoskit_plugin_updater::staging::VersionStore::open(temp.path().join("device-updater"))
			.unwrap();

	let request = leptoskit_plugin_updater::install::InstallRequest {
		target: TargetPlatformId::MacosAarch64,
		current_version: "1.0.0".into(),
		target_version: "2.0.0".into(),
		format: ArtifactFormat::TarGz,
		artifact_path: archive_path.clone(),
		install_target: app_v1.clone(),
		signing_policy: leptoskit_plugin_updater::PlatformSigningPolicy::Required,
		relaunch: false,
		relaunch_args: Vec::new(),
	};

	let installer = DefaultPlatformInstaller::with_os_verifier(NoopOsSignatureVerifier);
	let outcome = leptoskit_plugin_updater::install::PlatformInstaller::install(
		&installer, &request, &mut store,
	)
	.expect("atomic Demo.app bundle swap");
	assert_eq!(outcome.installed_path, app_v1);
	assert_eq!(
		fs::read_to_string(app_v1.join("Contents/Info.plist")).unwrap(),
		"<plist>2.0.0</plist>"
	);
	assert_eq!(
		fs::read(app_v1.join("Contents/MacOS/Demo")).unwrap(),
		b"macho-v2"
	);
	let backup_dir = outcome.backup_dir.expect("v1 backup dir");
	assert_eq!(
		fs::read_to_string(backup_dir.join("Demo.app/Contents/Info.plist")).unwrap(),
		"<plist>1.0.0</plist>"
	);

	// Keep unused vars exercised.
	let _ = (key, release_store, sha);
}
