//! Release-mode benchmark for native desktop auto-updater OTA operations:
//! - Hardware-accelerated streaming SHA-256 vs legacy full-buffer hashing
//! - Signed `ReleaseManifest` creation + strict Ed25519 verification
//! - 32 MiB native desktop binary `LKD2` delta generation + streaming 64 KiB
//!   RAM delta patch + atomic swap + automatic old-version cleanup.
//!
//! Run with:
//! `CARGO_BUILD_JOBS=4 cargo run --release -p leptoskit_plugin_updater --all-features --example updater_bench`

use std::time::Instant;

use leptoskit_plugin_updater::ArtifactFormat;
use leptoskit_plugin_updater::DefaultPlatformInstaller;
use leptoskit_plugin_updater::Ed25519Verifier;
use leptoskit_plugin_updater::InstallRequest;
use leptoskit_plugin_updater::NativeReleaseStore;
use leptoskit_plugin_updater::NoopOsSignatureVerifier;
use leptoskit_plugin_updater::PlatformInstaller;
use leptoskit_plugin_updater::PlatformSigningPolicy;
use leptoskit_plugin_updater::PublishArtifactInput;
use leptoskit_plugin_updater::PublishReleaseOptions;
use leptoskit_plugin_updater::RetentionPolicy;
use leptoskit_plugin_updater::TargetPlatformId;
use leptoskit_plugin_updater::UpdateChannel;
use leptoskit_plugin_updater::UpdaterSigningKey;
use leptoskit_plugin_updater::VersionStore;
use leptoskit_plugin_updater::signing::sha256_file;
use leptoskit_plugin_updater::signing::sha256_hex;

fn make_native_binary(size: usize, seed: u64) -> Vec<u8> {
	let mut out = vec![0u8; size];
	let mut state = seed;

	for chunk in out.chunks_mut(8) {
		state ^= state << 13;
		state ^= state >> 7;
		state ^= state << 17;
		let bytes = state.to_le_bytes();

		for (dst, src) in chunk.iter_mut().zip(bytes) {
			*dst = src;
		}
	}

	out
}

const BINARY_SIZE: usize = 32 * 1024 * 1024;

fn main() {
	println!("=== LeptosKit Native Desktop Auto-Updater Benchmark ===");

	let tmp = tempfile::tempdir().expect("tempdir");
	let (v1_path, v2_path) = write_test_binaries(tmp.path());
	bench_sha256(&v2_path);

	let (signed_v2, verifier) = bench_publish_and_delta(tmp.path(), &v1_path, &v2_path);
	bench_signature_verification(&signed_v2, &verifier);
	bench_stream_patch_swap_and_cleanup(tmp.path(), &v1_path, &signed_v2);
}

fn write_test_binaries(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
	let v1 = make_native_binary(BINARY_SIZE, 0x000A_11CE_CAFE_1234);
	let mut v2 = v1.clone();

	// Simulate 16 scattered code/resource patches totaling ~128 KiB.
	for i in 0..16 {
		let start = 512 * 1024 + i * (1536 * 1024);

		for (j, byte) in v2[start..start + 8192].iter_mut().enumerate() {
			*byte ^= ((i * 29 + j * 7) & 0xFF) as u8;
		}
	}

	let v1_path = dir.join("desktop-app-v1");
	let v2_path = dir.join("desktop-app-v2");
	std::fs::write(&v1_path, &v1).expect("write v1");
	std::fs::write(&v2_path, &v2).expect("write v2");

	(v1_path, v2_path)
}

fn bench_sha256(v2_path: &std::path::Path) {
	let v2 = std::fs::read(v2_path).expect("read v2");
	let t0 = Instant::now();
	let (sha_file, len_file) = sha256_file(v2_path).expect("sha256_file");
	let sha_file_ms = t0.elapsed().as_secs_f64() * 1000.0;
	let t1 = Instant::now();
	let sha_mem = sha256_hex(&v2);
	let sha_mem_ms = t1.elapsed().as_secs_f64() * 1000.0;
	assert_eq!(sha_file, sha_mem);
	assert_eq!(len_file as usize, BINARY_SIZE);

	println!(
		"[32 MiB SHA-256]      in-mem: {sha_mem_ms:.2} ms ({:.1} MiB/s) | streaming file (64KiB \
		 RAM): {sha_file_ms:.2} ms ({:.1} MiB/s)",
		32.0 / (sha_mem_ms / 1000.0),
		32.0 / (sha_file_ms / 1000.0),
	);
}

fn bench_publish_and_delta(
	dir: &std::path::Path,
	v1_path: &std::path::Path,
	v2_path: &std::path::Path,
) -> (
	leptoskit_plugin_updater::SignedReleaseManifest,
	Ed25519Verifier,
) {
	let key = UpdaterSigningKey::from_seed(&[9u8; 32]);
	let verifier = Ed25519Verifier::from_hex_keys([key.public_key_hex()]).expect("verifier");
	let store = NativeReleaseStore::open(dir.join("store")).expect("open store");

	let opts1 = PublishReleaseOptions::new(
		"1.0.0",
		UpdateChannel::Stable,
		"https://updates.example.com",
	);
	store
		.publish(
			&opts1,
			&[PublishArtifactInput {
				target: TargetPlatformId::LinuxX86_64,
				file_path: v1_path.to_path_buf(),
				format: Some(ArtifactFormat::Binary),
				os_signed: false,
			}],
			Some(&key),
		)
		.expect("publish v1");

	let mut opts2 = PublishReleaseOptions::new(
		"2.0.0",
		UpdateChannel::Stable,
		"https://updates.example.com",
	);
	opts2.mandatory = true;
	let t2 = Instant::now();
	let signed_v2 = store
		.publish(
			&opts2,
			&[PublishArtifactInput {
				target: TargetPlatformId::LinuxX86_64,
				file_path: v2_path.to_path_buf(),
				format: Some(ArtifactFormat::Binary),
				os_signed: false,
			}],
			Some(&key),
		)
		.expect("publish v2");
	let publish_ms = t2.elapsed().as_secs_f64() * 1000.0;

	let art_v2 = signed_v2
		.manifest
		.artifact_for(TargetPlatformId::LinuxX86_64)
		.expect("v2 artifact");
	let delta_meta = &art_v2.deltas[0];
	let savings_pct = 100.0 * (1.0 - (delta_meta.size_bytes as f64 / BINARY_SIZE as f64));
	println!(
		"[32 MiB publish+delta] publish: {publish_ms:.2} ms | delta wire: {:.1} KiB \
		 ({savings_pct:.2}% bandwidth saved)",
		delta_meta.size_bytes as f64 / 1024.0,
	);

	(signed_v2, verifier)
}

fn bench_signature_verification(
	signed_v2: &leptoskit_plugin_updater::SignedReleaseManifest,
	verifier: &Ed25519Verifier,
) {
	let art_v2 = signed_v2
		.manifest
		.artifact_for(TargetPlatformId::LinuxX86_64)
		.expect("v2 artifact");
	let iters = 1000usize;
	let t3 = Instant::now();

	for _ in 0..iters {
		verifier
			.verify_manifest(signed_v2, PlatformSigningPolicy::Required)
			.expect("verify manifest");
		verifier
			.verify_digest_signature(
				&art_v2.sha256_hex,
				art_v2.signature.as_deref().expect("sig"),
			)
			.expect("verify sig");
	}

	let verify_us = (t3.elapsed().as_secs_f64() * 1_000_000.0) / iters as f64;
	println!("[Ed25519 verify x2]   manifest + artifact digest: {verify_us:.1} µs/check");
}

fn bench_stream_patch_swap_and_cleanup(
	dir: &std::path::Path,
	v1_path: &std::path::Path,
	signed_v2: &leptoskit_plugin_updater::SignedReleaseManifest,
) {
	let art_v2 = signed_v2
		.manifest
		.artifact_for(TargetPlatformId::LinuxX86_64)
		.expect("v2 artifact");
	let delta_meta = &art_v2.deltas[0];
	let delta_file_path = dir
		.join("store/stable/releases/2.0.0/deltas/linux-x86_64")
		.join(format!("{}.lkdelta", delta_meta.base_sha256));
	let patched_path = dir.join("patched-v2");
	let t4 = Instant::now();
	{
		let mut base_f = std::fs::File::open(v1_path).expect("open base");
		let delta_f = std::fs::File::open(&delta_file_path).expect("open delta");
		let mut out_f = std::fs::File::create(&patched_path).expect("create out");
		let summary = leptoskit_codepush::delta::apply_binary_delta_streaming(
			&mut base_f,
			BINARY_SIZE as u64,
			Some(&delta_meta.base_sha256),
			delta_f,
			&mut out_f,
			BINARY_SIZE as u64,
		)
		.expect("streaming patch");

		assert_eq!(summary.target_hash, art_v2.sha256_hex);
	}
	let patch_ms = t4.elapsed().as_secs_f64() * 1000.0;

	let live_dir = dir.join("live");
	std::fs::create_dir_all(&live_dir).expect("mkdir live");
	let live_bin = live_dir.join("desktop-app");
	std::fs::copy(v1_path, &live_bin).expect("install v1");

	let mut vstore = VersionStore::open(dir.join("client-store"))
		.expect("open vstore")
		.with_installed_binary(live_bin.clone());
	let installer = DefaultPlatformInstaller::with_os_verifier(NoopOsSignatureVerifier);
	let t5 = Instant::now();
	installer
		.install(
			&InstallRequest {
				target: TargetPlatformId::LinuxX86_64,
				current_version: "1.0.0".into(),
				target_version: "2.0.0".into(),
				format: ArtifactFormat::Binary,
				artifact_path: patched_path,
				install_target: live_bin,
				signing_policy: PlatformSigningPolicy::Optional,
				relaunch: false,
				relaunch_args: Vec::new(),
			},
			&mut vstore,
		)
		.expect("atomic swap");
	let swap_ms = t5.elapsed().as_secs_f64() * 1000.0;

	let t6 = Instant::now();
	let cleaned = vstore
		.confirm_running_version(
			"2.0.0",
			&RetentionPolicy {
				retain_previous_versions: 0,
				max_cache_bytes: 512 * 1024 * 1024,
				max_staging_age_secs: 0,
				auto_cleanup: true,
			},
		)
		.expect("confirm & cleanup");
	let cleanup_ms = t6.elapsed().as_secs_f64() * 1000.0;

	println!(
		"[32 MiB stream patch] apply (64KiB RAM): {patch_ms:.2} ms ({:.1} MiB/s) | atomic swap: \
		 {swap_ms:.2} ms | post-boot cleanup: {cleanup_ms:.2} ms (freed {:.1} MiB)",
		32.0 / (patch_ms / 1000.0),
		cleaned.freed_bytes as f64 / (1024.0 * 1024.0),
	);
}
