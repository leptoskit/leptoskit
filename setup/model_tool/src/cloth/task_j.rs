//! Task J benchmark runner (`bench cloth`): Worked Recipe 2 seated shoulder sash
//! (`2,597` vertices, `20,000` collider triangles, `13 × 6` XPBD substeps with `5 mm`
//! body/chair & self-contact, 4 fold-arc-length LOD resamples with `8 mm` clearance, and
//! full contact & fidelity report) against the `<= 2.0 s` ceiling.
use super::{
	ClothPipelineConfig,
	collider::ColliderScene,
	combine_pipeline_digest,
	contact::{ContactFailureError, ContactReport, build_contact_report, require_clean_contact},
	fixtures,
	host::millis,
	panel::generate_panel,
	resample::resample_lods,
	solver::settle,
};
use crate::{
	bench::{Turns, load_average},
	evaluate::peak_rss_kib,
	failure::{Code, Failure, Result},
	kernel::Mesh,
};
use serde_json::{Value, json};
use std::{env, time::Instant};

/// Performance contract ceiling for Task J in milliseconds (`2.0 s`).
pub const TASK_J_TARGET_MS: f64 = 2000.0;
/// Default recorded repetitions for `bench cloth` (30 repetitions after 3 warm-ups).
pub const CLOTH_REPETITIONS: usize = 30;

const STAGE_COUNT: usize = 5;
const PERCENTILE_MEDIAN: usize = 50;
const PERCENTILE_P95: usize = 95;

struct TurnSample {
	total_ms: f64,
	stage_ms: [f64; STAGE_COUNT],
	report: ContactReport,
	pipeline_sha256: String,
}

struct RecordedRuns {
	totals: Vec<f64>,
	stages: [Vec<f64>; STAGE_COUNT],
	last: TurnSample,
}

fn host_info(load_before: Option<[f64; 3]>) -> Value {
	json!({
		"logicalCores": std::thread::available_parallelism().map_or(0, usize::from),
		"system": format!("{} {}", env::consts::OS, env::consts::ARCH),
		"profile": if cfg!(debug_assertions) { "debug" } else { "release" },
		"loadAverage": { "before": load_before, "after": load_average() },
	})
}

fn rank(sorted: &[f64], percent: usize) -> f64 {
	sorted[(sorted.len() * percent).div_ceil(100).max(1) - 1]
}

fn median(sorted: &[f64]) -> f64 {
	f64::midpoint(rank(sorted, PERCENTILE_MEDIAN), sorted[sorted.len() / 2])
}

fn run_cloth_turn(body: &Mesh, chair: &Mesh, config: &ClothPipelineConfig) -> Result<TurnSample> {
	let turn_start = Instant::now();

	let bvh_start = Instant::now();
	let scene = ColliderScene::new(body, chair);
	let bvh_ms = millis(bvh_start.elapsed());

	let panel_start = Instant::now();
	let panel = generate_panel(config.panel, &scene).map_err(|err| {
		Failure::new(
			Code::InvalidGeometry,
			format!("cloth panel generation failed: {err:#}"),
			"report this error in the tool",
		)
	})?;
	let panel_ms = millis(panel_start.elapsed());

	let settle_start = Instant::now();
	let settled_state = settle(&panel, &scene, &config.settle);
	let settled_mesh = panel
		.to_shaded_mesh(&settled_state.positions)
		.map_err(|err| {
			Failure::new(
				Code::InvalidGeometry,
				format!("settled cloth shading failed: {err:#}"),
				"report this error in the tool",
			)
		})?;
	let settle_ms = millis(settle_start.elapsed());

	let resample_start = Instant::now();
	let lods = resample_lods(&panel, &settled_state.positions, &scene, &config.resample).map_err(
		|err| {
			Failure::new(
				Code::InvalidGeometry,
				format!("cloth LOD resampling failed: {err:#}"),
				"report this error in the tool",
			)
		},
	)?;
	let resample_ms = millis(resample_start.elapsed());

	let report_start = Instant::now();
	let report = build_contact_report(&panel, &settled_mesh, &lods, &scene, config.settle.frames);
	require_clean_contact(&report).map_err(ContactFailureError::into_cli_failure)?;
	let pipeline_sha256 = combine_pipeline_digest(&report);
	let report_ms = millis(report_start.elapsed());

	Ok(TurnSample {
		total_ms: millis(turn_start.elapsed()),
		stage_ms: [bvh_ms, panel_ms, settle_ms, resample_ms, report_ms],
		report,
		pipeline_sha256,
	})
}

fn format_bench_report(
	turns: Turns,
	config: &ClothPipelineConfig,
	load_before: Option<[f64; 3]>,
	mut runs: RecordedRuns,
) -> Value {
	runs.totals.sort_by(f64::total_cmp);

	for bucket in &mut runs.stages {
		bucket.sort_by(f64::total_cmp);
	}

	let median_ms = median(&runs.totals);
	let p95_ms = rank(&runs.totals, PERCENTILE_P95);

	json!({
		"timed": "build 20,000-triangle body+chair collider BVH, generate 53x49 draped cloth panel, \
			run 13x6 XPBD substeps with woven cotton constraints, body/chair collision (gapMm=5) \
			and spatial-hash self-contact (selfGapMm=5), resample 4 fold-arc-length LODs \
			(64x40, 36x21, 24x13, 14x8) with 8 mm clearance, shade tangents, and verify contact + IoU",
		"warmups": turns.warmups,
		"repetitions": turns.repetitions,
		"failures": 0,
		"medianMs": median_ms,
		"p95Ms": p95_ms,
		"minMs": runs.totals[0],
		"maxMs": runs.totals[runs.totals.len() - 1],
		"targetMs": TASK_J_TARGET_MS,
		"withinTarget": p95_ms <= TASK_J_TARGET_MS,
		"stagesMedianMs": {
			"colliderBvh": median(&runs.stages[0]),
			"panel": median(&runs.stages[1]),
			"settle": median(&runs.stages[2]),
			"resample": median(&runs.stages[3]),
			"contactReport": median(&runs.stages[4]),
		},
		"config": config,
		"report": runs.last.report,
		"pipelineSha256": runs.last.pipeline_sha256,
		"threads": rayon::current_num_threads(),
		"peakRssKiB": peak_rss_kib(),
		"host": host_info(load_before),
	})
}

/// Times Task J: `2,597`-vertex (`53 × 49`) shoulder sash, `20,000`-triangle body + chair
/// collider, `13 × 6` XPBD substeps with self-contact, 4 fold-arc-length LOD resamples
/// (`64×40`, `36×21`, `24×13`, `14×8`) with `8 mm` clearance, and full contact report.
pub fn bench_cloth(turns: Turns, config: &ClothPipelineConfig) -> Result<Value> {
	if turns.repetitions == 0 {
		return Err(Failure::new(
			Code::Usage,
			"`--repetitions` must be at least 1",
			"omit `--repetitions` for the default",
		));
	}

	let load_before = load_average();
	let (body, chair) = fixtures::seated_colliders().map_err(|err| {
		Failure::new(
			Code::InvalidGeometry,
			format!("task-j collider fixture failed: {err:#}"),
			"report this error in the tool",
		)
	})?;

	let mut totals = Vec::with_capacity(turns.repetitions);
	let mut stages: [Vec<f64>; STAGE_COUNT] = Default::default();
	let mut last: Option<TurnSample> = None;

	for turn in 0..turns.warmups + turns.repetitions {
		let sample = run_cloth_turn(&body, &chair, config)?;

		if let Some(ref prev) = last
			&& prev.pipeline_sha256 != sample.pipeline_sha256
		{
			return Err(Failure::new(
				Code::CheckFailed,
				"two cloth bench turns produced different digests",
				"report nondeterminism in the cloth solver pipeline",
			));
		}

		if turn >= turns.warmups {
			totals.push(sample.total_ms);

			for (bucket, value) in stages.iter_mut().zip(sample.stage_ms) {
				bucket.push(value);
			}
		}

		last = Some(sample);
	}

	let runs = RecordedRuns {
		totals,
		stages,
		last: last.expect("at least one repetition"),
	};
	Ok(format_bench_report(turns, config, load_before, runs))
}
