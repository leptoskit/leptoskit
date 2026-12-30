//! Benchmarks for over-the-air (OTA) delta encoding, decoding, patching,
//! container packing, and release store lookup performance.

use std::io::Cursor;
use std::time::Instant;

use leptoskit_codepush::ReleaseSigningKey;
use leptoskit_codepush::ReleaseStore;
use leptoskit_codepush::RetentionPolicy;
use leptoskit_codepush::apply_binary_delta;
use leptoskit_codepush::apply_binary_delta_streaming;
use leptoskit_codepush::apply_delta;
use leptoskit_codepush::apply_delta_with_base_hash;
use leptoskit_codepush::bundle_directory;
use leptoskit_codepush::create_delta;
use leptoskit_codepush::hash_bytes;
use semver::Version;

fn synth_wasm_like(size: usize, seed: u64) -> Vec<u8> {
	let mut state = seed;
	let mut data = Vec::with_capacity(size);
	data.extend_from_slice(b"\0asm\x01\0\0\0");

	while data.len() < size {
		state ^= state << 13;
		state ^= state >> 7;
		state ^= state << 17;
		let chunk = state.to_le_bytes();

		let remaining = size - data.len();
		data.extend_from_slice(&chunk[..remaining.min(8)]);
	}

	data
}

fn mutate_scattered(base: &[u8], edit_count: usize, edit_len: usize, shift_at: usize) -> Vec<u8> {
	let mut target = base.to_vec();
	// Insert bytes in the middle to shift offsets (realistic Wasm/binary rebuild).
	let insert_pos = shift_at.min(target.len());
	target.splice(insert_pos..insert_pos, vec![0xAB; 384]);

	let stride = (target.len() / (edit_count + 1)).max(edit_len + 1);

	for i in 0..edit_count {
		let start = ((i + 1) * stride).min(target.len().saturating_sub(edit_len));

		for (j, byte) in target[start..start + edit_len].iter_mut().enumerate() {
			*byte = byte.wrapping_add((i as u8).wrapping_mul(31).wrapping_add(j as u8 + 1));
		}
	}

	target
}

fn main() {
	println!("=== LeptosKit OTA Performance Benchmark ===");

	let base_4m = synth_wasm_like(4 * 1024 * 1024, 0x9e37_79b9_7f4a_7c15);
	bench_4m_scattered(&base_4m);
	bench_4m_half_changed(&base_4m);
	bench_32m_streaming();

	let tmp = tempfile::tempdir().expect("tempdir");
	bench_bundle_directory(tmp.path(), &base_4m);
	bench_release_store(tmp.path());
}

fn bench_4m_scattered(base_4m: &[u8]) {
	let target_4m = mutate_scattered(base_4m, 20, 2048, 1_500_000);
	let base_4m_hash = hash_bytes(base_4m);

	let t0 = Instant::now();
	let delta = create_delta(base_4m, &target_4m);
	let encode_ms = t0.elapsed().as_secs_f64() * 1000.0;

	let t1 = Instant::now();
	let json_bytes = serde_json::to_vec(&delta).expect("json encode");
	let json_ser_ms = t1.elapsed().as_secs_f64() * 1000.0;

	let t2 = Instant::now();
	let decoded: leptoskit_codepush::Delta =
		serde_json::from_slice(&json_bytes).expect("json decode");
	let json_de_ms = t2.elapsed().as_secs_f64() * 1000.0;

	let t3 = Instant::now();
	let patched = apply_delta(base_4m, &decoded).expect("apply delta");
	let apply_ms = t3.elapsed().as_secs_f64() * 1000.0;
	assert_eq!(patched, target_4m);

	let t3b = Instant::now();
	let patched_cached = apply_delta_with_base_hash(
		base_4m,
		&base_4m_hash,
		&decoded,
		leptoskit_codepush::delta::MAX_DELTA_OUTPUT,
	)
	.expect("apply delta cached base");
	let apply_cached_ms = t3b.elapsed().as_secs_f64() * 1000.0;
	assert_eq!(patched_cached, target_4m);

	let t4 = Instant::now();
	let lkd2_bytes = delta.encode_binary().expect("lkd2 encode");
	let lkd2_ser_ms = t4.elapsed().as_secs_f64() * 1000.0;

	let t5 = Instant::now();
	let patched_bin = apply_binary_delta(
		base_4m,
		Some(&base_4m_hash),
		&lkd2_bytes,
		leptoskit_codepush::delta::MAX_DELTA_OUTPUT,
	)
	.expect("lkd2 apply");
	let lkd2_apply_ms = t5.elapsed().as_secs_f64() * 1000.0;
	assert_eq!(patched_bin, target_4m);

	let t6 = Instant::now();
	let mut base_cursor = Cursor::new(base_4m);
	let mut stream_out = Vec::with_capacity(target_4m.len());
	let summary = apply_binary_delta_streaming(
		&mut base_cursor,
		base_4m.len() as u64,
		Some(&base_4m_hash),
		Cursor::new(&lkd2_bytes),
		&mut stream_out,
		leptoskit_codepush::delta::MAX_DELTA_OUTPUT,
	)
	.expect("lkd2 stream apply");
	let lkd2_stream_ms = t6.elapsed().as_secs_f64() * 1000.0;
	assert_eq!(stream_out, target_4m);
	assert_eq!(summary.target_bytes, target_4m.len() as u64);

	println!(
		"[4 MiB scattered + shift] create_delta: {encode_ms:.2} ms ({:.1} MiB/s) | ops: {}",
		4.0 / (encode_ms / 1000.0),
		delta.ops.len(),
	);
	println!(
		"  .jsondelta wire: {:.1} KiB | ser: {json_ser_ms:.2} ms | de: {json_de_ms:.2} ms | \
		 apply: {apply_ms:.2} ms (cached-base: {apply_cached_ms:.2} ms)",
		json_bytes.len() as f64 / 1024.0,
	);
	println!(
		"  .lkdelta   wire: {:.1} KiB ({:.1}% smaller) | ser: {lkd2_ser_ms:.2} ms | apply: \
		 {lkd2_apply_ms:.2} ms | streaming(64KiB RAM): {lkd2_stream_ms:.2} ms",
		lkd2_bytes.len() as f64 / 1024.0,
		(1.0 - (lkd2_bytes.len() as f64 / json_bytes.len() as f64)) * 100.0,
	);
}

fn bench_4m_half_changed(base_4m: &[u8]) {
	let mut target_half = base_4m.to_vec();

	for (i, b) in target_half[..2 * 1024 * 1024].iter_mut().enumerate() {
		*b ^= (i.wrapping_mul(17) as u8).wrapping_add(0x55);
	}

	let t0 = Instant::now();
	let delta_half = create_delta(base_4m, &target_half);
	let half_ms = t0.elapsed().as_secs_f64() * 1000.0;
	assert_eq!(
		apply_delta(base_4m, &delta_half).expect("apply"),
		target_half
	);
	println!(
		"[4 MiB 50% changed]       create_delta: {half_ms:.2} ms ({:.1} MiB/s) | ops: {}",
		4.0 / (half_ms / 1000.0),
		delta_half.ops.len(),
	);
}

fn bench_32m_streaming() {
	let base_32m = synth_wasm_like(32 * 1024 * 1024, 0x5555_aaaa_1234_5678);
	let target_32m = mutate_scattered(&base_32m, 40, 4096, 12_000_000);
	let base_32m_hash = hash_bytes(&base_32m);
	let t0 = Instant::now();
	let delta_32m = create_delta(&base_32m, &target_32m);
	let enc_32_ms = t0.elapsed().as_secs_f64() * 1000.0;
	let lkd2_32 = delta_32m.encode_binary().expect("encode 32m");
	let t1 = Instant::now();

	let mut base_32_cursor = Cursor::new(&base_32m);
	let mut out_32 = Vec::with_capacity(target_32m.len());
	let s32 = apply_binary_delta_streaming(
		&mut base_32_cursor,
		base_32m.len() as u64,
		Some(&base_32m_hash),
		Cursor::new(&lkd2_32),
		&mut out_32,
		leptoskit_codepush::delta::MAX_DELTA_OUTPUT,
	)
	.expect("stream 32m");
	let apply_32_ms = t1.elapsed().as_secs_f64() * 1000.0;
	assert_eq!(out_32, target_32m);
	println!(
		"[32 MiB native binary]    create_delta: {enc_32_ms:.2} ms ({:.1} MiB/s) | .lkdelta: \
		 {:.1} KiB ({:.2}% of full) | stream apply: {apply_32_ms:.2} ms ({:.1} MiB/s, copied \
		 {:.1} MiB)",
		32.0 / (enc_32_ms / 1000.0),
		lkd2_32.len() as f64 / 1024.0,
		(lkd2_32.len() as f64 / target_32m.len() as f64) * 100.0,
		32.0 / (apply_32_ms / 1000.0),
		s32.copied_bytes as f64 / (1024.0 * 1024.0),
	);
}

fn bench_bundle_directory(tmp: &std::path::Path, base_4m: &[u8]) {
	let src_dir = tmp.join("src");
	std::fs::create_dir_all(&src_dir).expect("mkdir");
	std::fs::write(src_dir.join("app.wasm"), base_4m).expect("write wasm");
	let out_lkb = tmp.join("out.lkb");
	let t0 = Instant::now();
	let _manifest = bundle_directory(&src_dir, &out_lkb).expect("bundle");
	let pack_ms = t0.elapsed().as_secs_f64() * 1000.0;

	println!(
		"[4 MiB bundle_directory]  pack: {pack_ms:.2} ms | lkb_size: {:.1} KiB",
		std::fs::metadata(&out_lkb).unwrap().len() as f64 / 1024.0
	);
}

fn bench_release_store(tmp: &std::path::Path) {
	let store_dir = tmp.join("store");
	let store = ReleaseStore::open(&store_dir).expect("open store");
	let signer = ReleaseSigningKey::from_seed(&[7u8; 32]);
	let mut payload = synth_wasm_like(512 * 1024, 0x1234_5678_9abc_def0);
	let rel_src = tmp.join("rel_src");
	std::fs::create_dir_all(&rel_src).expect("mkdir");

	for build in 1..=25u64 {
		payload[100 + build as usize] ^= 0xff;

		std::fs::write(rel_src.join("app.wasm"), &payload).expect("write");
		store
			.ingest_directory(
				&signer,
				"bench",
				"production",
				&Version::new(1, 0, 0),
				build,
				&rel_src,
				false,
			)
			.expect("ingest");
	}

	let t0 = Instant::now();

	for _ in 0..10 {
		let latest = store
			.latest("bench", "production")
			.expect("latest")
			.expect("some");
		assert_eq!(latest.manifest.build, 25);
	}

	let latest_ms = t0.elapsed().as_secs_f64() * 1000.0 / 10.0;

	let t1 = Instant::now();
	let manifests = store
		.list_manifests("bench", "production")
		.expect("manifests");
	let list_manifests_ms = t1.elapsed().as_secs_f64() * 1000.0;
	assert_eq!(manifests.len(), 25);

	let t2 = Instant::now();
	let pruned = store
		.prune(
			"bench",
			"production",
			&RetentionPolicy {
				keep_previous: 2,
				max_age_secs: None,
			},
		)
		.expect("prune");
	let prune_ms = t2.elapsed().as_secs_f64() * 1000.0;
	println!(
		"[25x 512 KiB store]       latest: {latest_ms:.2} ms/call | list_manifests(25): \
		 {list_manifests_ms:.2} ms | prune(keep=2): {prune_ms:.2} ms (removed {}, freed {:.1} \
		 MiB)",
		pruned.removed_releases,
		pruned.bytes_reclaimed as f64 / (1024.0 * 1024.0),
	);
}
