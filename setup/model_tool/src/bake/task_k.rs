//! Task K benchmark runner (`bench bake`): 200,000 high-poly to 20,000 low-poly triangles,
//! 1024 × 1024 maps, 16 cosine-weighted AO rays per covered texel, 0.2 m radius, 8 mm cage,
//! 6 px gutter padding, and RGB8 normal + L8 AO PNG disk output.
use super::{
	BakeConfig, BakeOutput,
	accel::BakeTree,
	apply_padding, encode_ktx2, fixtures,
	host::{encode_bake_pngs, millis},
	raster_and_bake,
};
use crate::{
	bench::{Turns, load_average},
	evaluate::peak_rss_kib,
	failure::{Code, Failure, Result},
	kernel::Mesh,
};
use serde_json::{Value, json};
use std::{env, fs, path::Path, time::Instant};

/// Target elapsed ceiling for Task K in milliseconds (`5.0 s`).
pub const TASK_K_TARGET_MS: f64 = 5000.0;
/// Default recorded repetitions for `bench bake` (matching the 30-run contract).
pub const BAKE_REPETITIONS: usize = 30;

const PERCENTILE_MEDIAN: usize = 50;
const PERCENTILE_P95: usize = 95;
const STAGE_COUNT: usize = 4;

struct TurnSample {
	output: BakeOutput,
	total_ms: f64,
	stage_ms: [f64; STAGE_COUNT],
	ktx2_ms: f64,
	png_bytes: [usize; 2],
	ktx2_bytes: [usize; 2],
}

struct RecordedRuns {
	totals: Vec<f64>,
	stages: [Vec<f64>; STAGE_COUNT],
	ktx2_times: Vec<f64>,
	write_ktx2: bool,
	last: TurnSample,
}

fn host_info(load_before: Option<[f64; 3]>) -> Value {
	json!({
		"logicalCores": std::thread::available_parallelism().map_or(0, usize::from),
		"system": format!("{} {}", env::consts::OS, env::consts::ARCH),
		"profile": if cfg!(debug_assertions) { "debug" } else { "release" },
		"loadAverage": {"before": load_before, "after": load_average()},
	})
}

fn rank(sorted: &[f64], percent: usize) -> f64 {
	sorted[(sorted.len() * percent).div_ceil(100).max(1) - 1]
}

fn median(sorted: &[f64]) -> f64 {
	f64::midpoint(rank(sorted, PERCENTILE_MEDIAN), sorted[sorted.len() / 2])
}

fn run_bake_turn(
	high: &Mesh,
	low: &Mesh,
	config: BakeConfig,
	scratch: &Path,
	write_ktx2: bool,
) -> Result<TurnSample> {
	let turn_start = Instant::now();

	let bvh_start = Instant::now();
	let tree = BakeTree::from_mesh(high);
	let bvh_ms = millis(bvh_start.elapsed());

	let bake_start = Instant::now();
	let mut output = raster_and_bake(&tree, low, config, None)?;
	let bake_ms = millis(bake_start.elapsed());

	let dilate_start = Instant::now();
	apply_padding(&mut output, config.padding_px);
	let dilate_ms = millis(dilate_start.elapsed());

	let png_start = Instant::now();
	let (normal_png, ao_png) = encode_bake_pngs(&output)?;
	let normal_path = scratch.join("normal.png");
	let ao_path = scratch.join("ao.png");
	fs::write(&normal_path, &normal_png).map_err(|err| Failure::io("write", &normal_path, &err))?;
	fs::write(&ao_path, &ao_png).map_err(|err| Failure::io("write", &ao_path, &err))?;
	let png_ms = millis(png_start.elapsed());

	let mut ktx2_bytes = [0_usize; 2];
	let mut ktx2_ms = 0.0_f64;

	if write_ktx2 {
		let ktx_start = Instant::now();
		let (normal_ktx, ao_ktx) = encode_ktx2(&output)?;
		let normal_ktx_path = scratch.join("normal.ktx2");
		let ao_ktx_path = scratch.join("ao.ktx2");
		fs::write(&normal_ktx_path, &normal_ktx)
			.map_err(|err| Failure::io("write", &normal_ktx_path, &err))?;
		fs::write(&ao_ktx_path, &ao_ktx).map_err(|err| Failure::io("write", &ao_ktx_path, &err))?;
		ktx2_bytes = [normal_ktx.len(), ao_ktx.len()];
		ktx2_ms = millis(ktx_start.elapsed());
	}

	Ok(TurnSample {
		output,
		total_ms: millis(turn_start.elapsed()),
		stage_ms: [bvh_ms, bake_ms, dilate_ms, png_ms],
		ktx2_ms,
		png_bytes: [normal_png.len(), ao_png.len()],
		ktx2_bytes,
	})
}

fn format_bench_report(
	turns: Turns,
	config: BakeConfig,
	load_before: Option<[f64; 3]>,
	mut runs: RecordedRuns,
) -> Value {
	runs.totals.sort_by(f64::total_cmp);

	for times in &mut runs.stages {
		times.sort_by(f64::total_cmp);
	}

	let median_ms = median(&runs.totals);
	let p95_ms = rank(&runs.totals, PERCENTILE_P95);
	let total_rays = (runs.last.output.counts.covered_texels * (1 + config.ao_rays)) as u64;
	let rays_per_sec = if median_ms > 0. {
		(total_rays as f64 / (median_ms / 1000.)).round()
	} else {
		0.
	};

	let mut stages_json = json!({
		"bvhBuild": median(&runs.stages[0]),
		"rasterAndBake": median(&runs.stages[1]),
		"dilate": median(&runs.stages[2]),
		"encodeAndWritePng": median(&runs.stages[3]),
	});

	if runs.write_ktx2 {
		runs.ktx2_times.sort_by(f64::total_cmp);
		stages_json["encodeAndWriteKtx2"] = json!(median(&runs.ktx2_times));
	}

	let mut report = json!({
		"timed": "build high-poly SAH BVH, rasterize low-poly UV tiles, project 8 mm cage normal \
			rays, trace 16 cosine-weighted 0.2 m AO rays per covered texel, dilate 6 px gutter \
			padding, encode and write normal RGB8 + AO L8 PNGs",
		"warmups": turns.warmups,
		"repetitions": turns.repetitions,
		"failures": 0,
		"medianMs": median_ms,
		"p95Ms": p95_ms,
		"minMs": runs.totals[0],
		"maxMs": runs.totals[runs.totals.len() - 1],
		"targetMs": TASK_K_TARGET_MS,
		"withinTarget": p95_ms <= TASK_K_TARGET_MS,
		"stagesMedianMs": stages_json,
		"config": config,
		"counts": runs.last.output.counts,
		"aoStats": runs.last.output.ao_stats,
		"totalRays": total_rays,
		"raysPerSecond": rays_per_sec,
		"normalPngBytes": runs.last.png_bytes[0],
		"aoPngBytes": runs.last.png_bytes[1],
		"normalSha256": runs.last.output.normal_sha256,
		"aoSha256": runs.last.output.ao_sha256,
		"threads": rayon::current_num_threads(),
		"peakRssKiB": peak_rss_kib(),
		"host": host_info(load_before),
	});

	if runs.write_ktx2 {
		report["normalKtx2Bytes"] = json!(runs.last.ktx2_bytes[0]);
		report["aoKtx2Bytes"] = json!(runs.last.ktx2_bytes[1]);
	}

	report
}

/// Times Task K: `200,000` high-poly -> `20,000` low-poly, `1024²`, `16` cosine AO rays per
/// covered texel, `0.2 m` radius, `8 mm` cage, `6 px` padding, writing both PNGs on disk.
pub fn bench_bake(turns: Turns, size: usize, ao_rays: usize, write_ktx2: bool) -> Result<Value> {
	if turns.repetitions == 0 {
		return Err(Failure::new(
			Code::Usage,
			"`--repetitions` must be at least 1",
			"omit `--repetitions` for the default",
		));
	}

	let config = BakeConfig {
		size: [size, size],
		ao_rays,
		..BakeConfig::task_k()
	};
	config.validate()?;
	let load_before = load_average();
	let (high, low) = fixtures::task_k_meshes().map_err(|err| {
		Failure::new(
			Code::InvalidGeometry,
			format!("task-k mesh fixture failed: {err:#}"),
			"report this mistake in the tool",
		)
	})?;
	let scratch =
		tempfile::tempdir().map_err(|err| Failure::io("create", Path::new("scratch dir"), &err))?;

	let mut totals = Vec::with_capacity(turns.repetitions);
	let mut stages: [Vec<f64>; STAGE_COUNT] = Default::default();
	let mut ktx2_times = Vec::with_capacity(turns.repetitions);
	let mut last: Option<TurnSample> = None;

	for turn in 0..turns.warmups + turns.repetitions {
		let sample = run_bake_turn(&high, &low, config, scratch.path(), write_ktx2)?;

		if let Some(ref prev) = last
			&& (prev.output.normal_sha256 != sample.output.normal_sha256
				|| prev.output.ao_sha256 != sample.output.ao_sha256)
		{
			return Err(Failure::new(
				Code::CheckFailed,
				"two bake turns produced different digests",
				"report nondeterminism in the bake pipeline",
			));
		}

		if turn >= turns.warmups {
			totals.push(sample.total_ms);

			for (bucket, value) in stages.iter_mut().zip(sample.stage_ms) {
				bucket.push(value);
			}

			if write_ktx2 {
				ktx2_times.push(sample.ktx2_ms);
			}
		}

		last = Some(sample);
	}

	let runs = RecordedRuns {
		totals,
		stages,
		ktx2_times,
		write_ktx2,
		last: last.expect("at least one repetition"),
	};
	Ok(format_bench_report(turns, config, load_before, runs))
}
