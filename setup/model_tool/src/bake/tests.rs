//! Deterministic unit, accuracy, alpha-coverage, thread-invariance, Wasm32 parity, and
//! CLI tests for the Slice 8 surface baker.
use super::*;
use crate::failure::Code;
use anyhow::Result;
use glam::Vec3;
use std::collections::{BTreeSet, VecDeque};

const PATCH_TEST_SIZE: [usize; 2] = [256, 256];
const CARD_SIZES: [usize; 2] = [256, 512];
const CAVITY_RADIUS_M: f64 = 0.0035;
const RIM_MIN_M: f64 = 0.06;
const MIN_RIM_AO: f64 = 0.95;
const MIN_CAVITY_CONTRAST: f64 = 0.15;
const MIN_PADDED_GUTTER_AO: u8 = 200;
const PADDING_LAYERS: usize = 6;
const TINY_CAGE_M: f32 = 0.0005;
const TINY_RAY_M: f32 = 0.001;
const SMALL_PATCH_SIDE: usize = 64;
const CAVITY_MISS_RADIUS_M: f64 = 0.003;
const MIN_CHECKED_MIPS: usize = 5;

const NEIGHBOR_STEPS: [(isize, isize); 8] = [
	(-1, -1),
	(0, -1),
	(1, -1),
	(-1, 0),
	(1, 0),
	(-1, 1),
	(0, 1),
	(1, 1),
];

fn patch_required_mask(size: [usize; 2]) -> Vec<bool> {
	let [width, height] = size;
	(0..width * height)
		.map(|idx| fixtures::patch_xz_from_texel(idx % width, idx / width, size).is_some())
		.collect()
}

fn chebyshev_distance_to_island(covered: &[bool], [width, height]: [usize; 2]) -> Vec<usize> {
	let mut dist = vec![usize::MAX; width * height];
	let mut queue = VecDeque::new();

	for (idx, &is_covered) in covered.iter().enumerate() {
		if is_covered {
			dist[idx] = 0;
			queue.push_back(idx);
		}
	}

	while let Some(current) = queue.pop_front() {
		let next_dist = dist[current] + 1;
		enqueue_unvisited(current, next_dist, [width, height], &mut dist, &mut queue);
	}

	dist
}

fn enqueue_unvisited(
	current: usize,
	next_dist: usize,
	[width, height]: [usize; 2],
	dist: &mut [usize],
	queue: &mut VecDeque<usize>,
) {
	let base_x = (current % width) as isize;
	let base_y = (current / width) as isize;

	for (step_x, step_y) in NEIGHBOR_STEPS {
		let col = base_x + step_x;
		let row = base_y + step_y;

		if col < 0 || col >= width as isize || row < 0 || row >= height as isize {
			continue;
		}

		let neighbor = (row as usize) * width + col as usize;

		if dist[neighbor] == usize::MAX {
			dist[neighbor] = next_dist;
			queue.push_back(neighbor);
		}
	}
}

fn cavity_and_rim_means(output: &BakeOutput) -> (f64, f64, usize, usize) {
	let width = output.size[0];
	let (mut cavity_sum, mut cavity_n) = (0_u64, 0_usize);
	let (mut rim_sum, mut rim_n) = (0_u64, 0_usize);

	for (idx, &is_covered) in output.covered.iter().enumerate() {
		if !is_covered {
			continue;
		}

		let Some([pos_x, pos_z]) =
			fixtures::patch_xz_from_texel(idx % width, idx / width, output.size)
		else {
			continue;
		};
		let dist_cavity = libm::hypot(
			pos_x - fixtures::CAVITY_CENTER[0],
			pos_z - fixtures::CAVITY_CENTER[1],
		);

		if dist_cavity <= CAVITY_RADIUS_M {
			cavity_sum += u64::from(output.ao[idx]);
			cavity_n += 1;
		} else if pos_x.abs().max(pos_z.abs()) >= RIM_MIN_M {
			rim_sum += u64::from(output.ao[idx]);
			rim_n += 1;
		}
	}

	let cavity_mean = cavity_sum as f64 / (cavity_n as f64 * 255.);
	let rim_mean = rim_sum as f64 / (rim_n as f64 * 255.);
	(cavity_mean, rim_mean, cavity_n, rim_n)
}

fn assert_padding_eliminates_gutter_seams(unpadded: &BakeOutput, padded: &BakeOutput) {
	let dist = chebyshev_distance_to_island(&padded.covered, padded.size);
	let mut checked_gutter = 0_usize;
	let mut checked_far = 0_usize;

	for (idx, &layers) in dist.iter().enumerate() {
		if (1..=PADDING_LAYERS).contains(&layers) {
			assert_eq!(unpadded.ao[idx], 0, "unpadded gutter starts black");
			assert!(
				padded.ao[idx] > MIN_PADDED_GUTTER_AO,
				"padded gutter at dist {layers} should carry rim AO, got {}",
				padded.ao[idx]
			);
			checked_gutter += 1;
		} else if layers > PADDING_LAYERS {
			assert_eq!(padded.ao[idx], 0, "texels beyond 6 px remain untouched");
			checked_far += 1;
		}
	}

	assert_eq!(checked_gutter, padded.counts.padded_texels);
	assert!(checked_far > 0);
}

#[test]
fn reference_patch_normal_rms_ao_cavity_and_padding() -> Result<()> {
	let (high, low) = fixtures::reference_patch_meshes()?;
	let required = patch_required_mask(PATCH_TEST_SIZE);
	let unpadded = bake_with_required(
		&high,
		&low,
		BakeConfig {
			size: PATCH_TEST_SIZE,
			padding_px: 0,
			..BakeConfig::task_k()
		},
		Some(&required),
	)?;
	let padded = bake_with_required(
		&high,
		&low,
		BakeConfig {
			size: PATCH_TEST_SIZE,
			padding_px: PADDING_LAYERS,
			..BakeConfig::task_k()
		},
		Some(&required),
	)?;

	assert_eq!(padded.counts.unmapped_texels, 0);
	assert_eq!(padded.counts.cage_missed_texels, 0);
	assert_eq!(padded.counts.uncovered_required_texels, 0);
	assert_eq!(padded.counts.unmapped_faces, 0);
	assert!(padded.counts.covered_texels > 0 && padded.counts.empty_texels > 0);

	let accuracy = evaluate_normal_accuracy(&padded, &low, |col, row, _| {
		let [pos_x, pos_z] = fixtures::patch_xz_from_texel(col, row, PATCH_TEST_SIZE)?;
		Some(fixtures::patch_height_and_normal(pos_x, pos_z).1)
	});
	assert_eq!(accuracy.samples, padded.counts.covered_texels);
	assert!(
		accuracy.within_gate && accuracy.rms_deg < 1.0,
		"expected normal RMS < 1 deg (gate <= 5 deg), got {accuracy:?}"
	);

	let (cavity_mean, rim_mean, cavity_n, rim_n) = cavity_and_rim_means(&padded);
	assert!(cavity_n > 20 && rim_n > 100);
	assert!(
		rim_mean > MIN_RIM_AO && cavity_mean < rim_mean - MIN_CAVITY_CONTRAST,
		"expected cavity ({cavity_mean:.3}) significantly darker than rim ({rim_mean:.3})"
	);

	assert_padding_eliminates_gutter_seams(&unpadded, &padded);

	let (normal_ktx2, ao_ktx2) = encode_ktx2(&padded)?;
	assert!(normal_ktx2.starts_with(&crate::ktx2::MAGIC));
	assert!(ao_ktx2.starts_with(&crate::ktx2::MAGIC));
	Ok(())
}

#[test]
fn reference_alpha_card_naive_fails_and_preserved_passes() -> Result<()> {
	let cutoff = alpha::DEFAULT_ALPHA_CUTOFF;
	let min_side = alpha::DEFAULT_MIN_MIP_SIDE;
	let max_drift = alpha::DEFAULT_MAX_DRIFT_PP;

	for size in CARD_SIZES {
		let rgba = fixtures::reference_alpha_card(size);
		let naive = alpha::build_naive_mips(&rgba, [size, size]);
		let naive_err = alpha::audit_mips(&naive, cutoff, min_side, max_drift)
			.expect_err("naive box mips must fail the 3pp coverage gate");
		assert_eq!(naive_err.detail().code, Code::CheckFailed);

		let naive_report = alpha::inspect_mips(&naive, cutoff, min_side, max_drift);
		assert!(naive_report.max_drift_pp > max_drift);

		let preserved = alpha::build_preserved_mips(&rgba, [size, size], cutoff);
		let report = alpha::audit_mips(&preserved, cutoff, min_side, max_drift)?;
		assert!(report.passed && report.max_drift_pp <= max_drift);
		assert!(report.levels.iter().filter(|level| level.checked).count() >= MIN_CHECKED_MIPS);
	}

	Ok(())
}

#[test]
fn cage_miss_falls_back_to_flat_normal_and_counts_unmapped() -> Result<()> {
	let (high, low) = fixtures::reference_patch_meshes()?;
	let cfg = BakeConfig {
		size: [SMALL_PATCH_SIDE, SMALL_PATCH_SIDE],
		cage_m: TINY_CAGE_M,
		max_ray_m: TINY_RAY_M,
		ao_rays: 4,
		padding_px: 0,
		..BakeConfig::task_k()
	};
	let output = bake(&high, &low, cfg)?;
	assert!(output.counts.cage_missed_texels > 0);
	assert_eq!(
		output.counts.unmapped_texels,
		output.counts.cage_missed_texels
	);

	let mut saw_flat = false;

	for row in 0..SMALL_PATCH_SIDE {
		for col in 0..SMALL_PATCH_SIDE {
			let Some([pos_x, pos_z]) =
				fixtures::patch_xz_from_texel(col, row, [SMALL_PATCH_SIDE, SMALL_PATCH_SIDE])
			else {
				continue;
			};
			let dist = libm::hypot(
				pos_x - fixtures::CAVITY_CENTER[0],
				pos_z - fixtures::CAVITY_CENTER[1],
			);

			if dist < CAVITY_MISS_RADIUS_M {
				assert_eq!(
					output.normals[row * SMALL_PATCH_SIDE + col],
					raster::FLAT_NORMAL
				);
				saw_flat = true;
			}
		}
	}

	assert!(saw_flat);
	Ok(())
}

#[test]
fn bvh_any_hit_and_closest_hit_match_bruteforce() {
	let mid_y = 0.25_f32;
	let high_y = 0.5_f32;
	let ray_origin_y = 0.6_f32;
	let expected_dist = ray_origin_y - mid_y;
	let triangles = vec![
		[
			Vec3::new(-1., 0., -1.),
			Vec3::new(-1., 0., 1.),
			Vec3::new(1., 0., -1.),
		],
		[
			Vec3::new(1., 0., -1.),
			Vec3::new(-1., 0., 1.),
			Vec3::new(1., 0., 1.),
		],
		[
			Vec3::new(-0.5, mid_y, -0.5),
			Vec3::new(-0.5, mid_y, 0.5),
			Vec3::new(0.5, mid_y, -0.5),
		],
		[
			Vec3::new(-0.5, -mid_y, -0.5),
			Vec3::new(-0.5, -mid_y, 0.5),
			Vec3::new(0.5, -mid_y, -0.5),
		],
		[
			Vec3::new(0.2, high_y, 0.2),
			Vec3::new(0.2, high_y, 0.8),
			Vec3::new(0.8, high_y, 0.2),
		],
	];
	let normals = vec![[Vec3::Y; 3]; triangles.len()];
	let tree = BakeTree::new(&triangles, &normals);

	let origin = Vec3::new(-0.1, ray_origin_y, -0.1);
	let hit = tree
		.closest_hit(origin, Vec3::NEG_Y, 1.0)
		.expect("hit tri 2");
	assert_eq!(hit.tri_index, 2);
	assert!((hit.dist - expected_dist).abs() < 1e-5);
	assert!(!tree.any_hit(origin, Vec3::NEG_Y, expected_dist - 0.05));
	assert!(tree.any_hit(origin, Vec3::NEG_Y, expected_dist + 0.05));
}

#[test]
fn task_k_fixture_has_exact_triangle_counts() -> Result<()> {
	let (high, low) = fixtures::task_k_meshes()?;
	assert_eq!(high.faces.len(), 200_000);
	assert_eq!(low.faces.len(), 20_000);
	Ok(())
}

#[test]
fn bake_modules_name_no_asset() {
	let banned: BTreeSet<&str> = [
		"stone",
		"wall",
		"pebble",
		"house",
		"beach",
		"pigment",
		"skin",
		"prop",
		"lod1",
		"earth",
		"plaster",
		"likeness",
		"bust",
		"plasticine",
		"portrait",
	]
	.into();

	for (module, source) in [
		("bake", include_str!("../bake.rs")),
		("bake/accel", include_str!("accel.rs")),
		("bake/alpha", include_str!("alpha.rs")),
		("bake/ao", include_str!("ao.rs")),
		("bake/dilate", include_str!("dilate.rs")),
		("bake/fixtures", include_str!("fixtures.rs")),
		("bake/host", include_str!("host.rs")),
		("bake/raster", include_str!("raster.rs")),
		("bake/task_k", include_str!("task_k.rs")),
	] {
		let lower = source.to_lowercase();
		let words: BTreeSet<_> = lower
			.split(|ch: char| !ch.is_ascii_alphanumeric())
			.collect();

		for word in &banned {
			assert!(
				!words.contains(*word),
				"{module}.rs must not mention asset word `{word}`"
			);
		}
	}
}

#[test]
fn portable_patch_and_card_digests_are_deterministic() -> Result<()> {
	let first = evaluate_portable_repro()?;
	let second = evaluate_portable_repro()?;
	assert_eq!(first, second);
	assert_eq!(first.unmapped_texels, 0);
	Ok(())
}

#[cfg(feature = "host")]
#[test]
fn patch_bake_matches_bit_for_bit_across_thread_counts() -> Result<()> {
	let (high, low) = fixtures::reference_patch_meshes()?;
	let cfg = BakeConfig {
		size: [REPRO_PATCH_SIDE, REPRO_PATCH_SIDE],
		..BakeConfig::task_k()
	};
	let mut baseline: Option<BakeOutput> = None;

	for threads in [1_usize, 2, 4] {
		let pool = rayon::ThreadPoolBuilder::new()
			.num_threads(threads)
			.build()?;
		let out = pool.install(|| bake(&high, &low, cfg))?;

		if let Some(ref expected) = baseline {
			assert_eq!(
				out.normal_sha256, expected.normal_sha256,
				"{threads} threads"
			);
			assert_eq!(out.ao_sha256, expected.ao_sha256, "{threads} threads");
			assert_eq!(out.normals, expected.normals);
			assert_eq!(out.ao, expected.ao);
		} else {
			baseline = Some(out);
		}
	}

	Ok(())
}

#[cfg(feature = "host")]
#[test]
fn native_and_wasm32_bake_digests_match_bit_for_bit() -> Result<()> {
	use wasmtime::{Caller, Config, Engine, Linker, Module, Store};

	if !crate::repro::host::has_wasm32_target()
		&& std::env::var_os(crate::repro::host::WASM_ENV).is_none()
	{
		return Ok(());
	}

	let native = evaluate_portable_repro()?;
	let wasm_bytes = crate::repro::host::load_wasm_probe(None)
		.map_err(|failure| anyhow::anyhow!("{failure}"))?;
	let wasm_err = |err: wasmtime::Error| anyhow::anyhow!("{err:#}");
	let mut config = Config::new();
	config.cranelift_nan_canonicalization(true);
	let engine = Engine::new(&config).map_err(wasm_err)?;
	let module = Module::new(&engine, &wasm_bytes).map_err(wasm_err)?;
	let mut linker: Linker<Vec<u8>> = Linker::new(&engine);
	linker
		.func_wrap(
			"env",
			"host_emit",
			|mut caller: Caller<'_, Vec<u8>>, ptr: i32, len: i32| -> wasmtime::Result<()> {
				let Some(wasmtime::Extern::Memory(memory)) = caller.get_export("memory") else {
					wasmtime::bail!("missing memory");
				};
				let mut bytes = vec![0_u8; usize::try_from(len)?];
				memory.read(&caller, usize::try_from(ptr)?, &mut bytes)?;
				*caller.data_mut() = bytes;
				Ok(())
			},
		)
		.map_err(wasm_err)?;

	let mut store = Store::new(&engine, Vec::new());
	let instance = linker.instantiate(&mut store, &module).map_err(wasm_err)?;
	let entry = instance
		.get_typed_func::<(), i32>(&mut store, "bake_repro_run")
		.map_err(wasm_err)?;
	assert_eq!(entry.call(&mut store, ()).map_err(wasm_err)?, 0);

	let wasm: BakeReproDigest = serde_json::from_slice(&store.into_data())?;
	assert_eq!(native, wasm, "native vs wasm32 bake digests diverged");
	Ok(())
}

#[cfg(feature = "host")]
fn run_cli(args: &[&str]) -> crate::failure::Result<serde_json::Value> {
	let owned: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
	crate::cli::reply(&owned, &crate::EXAMPLES, &crate::FIXED).expect("CLI reply")
}

#[cfg(feature = "host")]
#[test]
fn cli_bake_patch_and_glb_roundtrip() -> Result<()> {
	use crate::package::{Buffers, Surface};

	let dir = tempfile::tempdir()?;
	assert!(run_cli(&["describe", "bake"])?["defaults"]["cageM"].is_number());
	assert!(run_cli(&["describe", "coverage"])?["defaults"]["maxDriftPp"].is_number());

	let patch_out = dir.path().join("patch");
	let reply = run_cli(&[
		"bake",
		"--out",
		patch_out.to_str().unwrap(),
		"--fixture",
		"patch",
		"--size",
		"128",
		"--ktx2",
	])?;
	assert_eq!(reply["counts"]["unmappedTexels"], 0);
	assert_eq!(reply["normalError"]["withinGate"], true);
	assert!(patch_out.join("normal.png").exists());
	assert!(patch_out.join("ao.png").exists());
	assert!(patch_out.join("normal.ktx2").exists());
	assert!(patch_out.join("ao.ktx2").exists());

	let (high, low) = fixtures::reference_patch_meshes()?;
	let surface = Surface {
		name: "plain",
		roughness: 0.5,
		colour_factor: None,
		colour: None,
		normal: None,
		visibility: None,
	};
	let high_glb = dir.path().join("high.glb");
	let low_glb = dir.path().join("low.glb");
	std::fs::write(&high_glb, Buffers::of(&high).glb("high", &surface))?;
	std::fs::write(&low_glb, Buffers::of(&low).glb("low", &surface))?;

	let glb_out = dir.path().join("glb_bake");
	let glb_reply = run_cli(&[
		"bake",
		"--out",
		glb_out.to_str().unwrap(),
		"--high",
		high_glb.to_str().unwrap(),
		"--low",
		low_glb.to_str().unwrap(),
		"--size",
		"64",
		"--ao-rays",
		"4",
	])?;
	assert_eq!(glb_reply["counts"]["unmappedTexels"], 0);
	Ok(())
}

#[cfg(feature = "host")]
#[test]
fn cli_coverage_and_bench_bake_smoke() -> Result<()> {
	let dir = tempfile::tempdir()?;
	let naive_args = ["query", "coverage", "--mode", "naive", "--size", "256"];
	let naive_err = run_cli(&naive_args).expect_err("naive coverage must fail");
	assert_eq!(naive_err.detail().code, Code::CheckFailed);

	let preserved_args = ["query", "coverage", "--mode", "preserved", "--size", "256"];
	assert_eq!(run_cli(&preserved_args)?["coverage"]["passed"], true);

	let compare_args = ["query", "coverage", "--mode", "compare", "--size", "256"];
	let compared = run_cli(&compare_args)?;
	assert_eq!(compared["naiveRejected"], true);
	assert_eq!(compared["preservedPassed"], true);

	let card_out = dir.path().join("card");
	let card_reply = run_cli(&[
		"bake",
		"--out",
		card_out.to_str().unwrap(),
		"--fixture",
		"card",
		"--size",
		"256",
	])?;
	assert_eq!(card_reply["preserved"]["passed"], true);

	let card_png = card_out.join("card_mip0.png");
	let from_file = run_cli(&[
		"query",
		"coverage",
		"--file",
		card_png.to_str().unwrap(),
		"--mode",
		"preserved",
	])?;
	assert_eq!(from_file["coverage"]["passed"], true);

	let bench_reply = run_cli(&[
		"bench",
		"bake",
		"--warmups",
		"0",
		"--repetitions",
		"1",
		"--size",
		"128",
		"--ao-rays",
		"4",
	])?;
	assert_eq!(bench_reply["counts"]["highTriangles"], 200_000);
	assert_eq!(bench_reply["counts"]["lowTriangles"], 20_000);
	assert_eq!(bench_reply["counts"]["unmappedTexels"], 0);
	Ok(())
}
