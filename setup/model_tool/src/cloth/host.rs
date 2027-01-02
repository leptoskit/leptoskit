//! Host-side CLI command handler (`cloth`) and optional GLB + contact report export.
use super::{
	ClothPipelineConfig,
	collider::ColliderScene,
	combine_pipeline_digest,
	contact::{ContactFailureError, ContactReport, build_contact_report, require_clean_contact},
	fixtures,
	panel::{ClothPanel, generate_panel},
	resample::{ResampledLod, resample_lods},
	solver::{SettledState, settle},
};
use crate::{
	digest,
	evaluate::peak_rss_kib,
	failure::{Code, Failure, Result},
	kernel::Mesh,
	package::{Buffers, Surface},
};
use glam::Vec3;
use serde_json::{Value, json};
use std::{
	fs,
	path::Path,
	time::{Duration, Instant},
};

const PENETRATION_DEPTH_M: f32 = 0.025;
const CROSS_ALONG_STEP_M: f32 = 0.022;
const CROSS_ACROSS_STEP_M: f32 = 0.014;
const CROSS_PIERCE_IN_M: f32 = -0.024;
const CROSS_PIERCE_OUT_M: f32 = 0.018;

const INJECT_PATCH_SPAN: usize = 3;
const COTTON_ROUGHNESS: f64 = 0.88;
const COTTON_COLOUR: [f64; 3] = [0.82, 0.78, 0.71];

/// CLI request parameters for the `cloth` command.
pub struct ClothRequest<'a> {
	pub out: Option<&'a Path>,
	pub fixture: &'a str,
	pub config: ClothPipelineConfig,
}

pub(super) fn millis(duration: Duration) -> f64 {
	duration.as_secs_f64() * 1000.
}

fn validate_config(config: &ClothPipelineConfig) -> Result<()> {
	if config.settle.frames == 0 || config.settle.substeps == 0 {
		return Err(Failure::new(
			Code::LimitExceeded,
			"frames and substeps must each be at least 1",
			"pass `--frames 13 --substeps 6` (or omit for defaults)",
		));
	}

	let non_negative = |val: f32| val.is_finite() && val >= 0.;

	if !non_negative(config.settle.gap_mm)
		|| !non_negative(config.settle.self_gap_mm)
		|| !non_negative(config.resample.clearance_mm)
	{
		return Err(Failure::new(
			Code::LimitExceeded,
			"gap and clearance millimetres must be finite and non-negative",
			"use positive millimetre values such as `--gap-mm 5 --self-gap-mm 5 --clearance-mm 8`",
		));
	}

	Ok(())
}

/// Intentionally drives a patch of interior vertices deep inside the body collider to exercise
/// `contact-failure` detection.
pub fn inject_body_penetration(
	positions: &mut [Vec3],
	rows: usize,
	cols: usize,
	scene: &ColliderScene,
) {
	let target_row = rows / 3;
	let target_col = cols / 2;

	for row_off in 0..INJECT_PATCH_SPAN {
		for col_off in 0..INJECT_PATCH_SPAN {
			let idx = (target_row + row_off) * cols + (target_col + col_off);

			if idx < positions.len() {
				let hit = scene.body.signed_distance(positions[idx]);
				positions[idx] = hit.closest_point - hit.push_normal * PENETRATION_DEPTH_M;
			}
		}
	}
}

fn cross_pierce_offset(row_off: usize, col_off: usize) -> f32 {
	if row_off == 1 && col_off == 1 {
		CROSS_PIERCE_IN_M
	} else {
		CROSS_PIERCE_OUT_M
	}
}

/// Intentionally folds a patch of cloth back through a non-adjacent sheet region to exercise
/// self-crossing `contact-failure` detection.
pub fn inject_self_crossing(positions: &mut [Vec3], rows: usize, cols: usize) {
	let src_row = rows / 4;
	let dst_row = (rows * 3) / 4;
	let mid_col = cols / 2;

	if dst_row + 2 >= rows || mid_col + 2 >= cols {
		return;
	}

	let anchor = positions[dst_row * cols + mid_col];
	let across = (positions[dst_row * cols + mid_col + 1] - anchor).normalize_or_zero();
	let along = (positions[(dst_row + 1) * cols + mid_col] - anchor).normalize_or_zero();
	let normal = across.cross(along).normalize_or_zero();

	for row_off in 0..INJECT_PATCH_SPAN {
		for col_off in 0..INJECT_PATCH_SPAN {
			let idx = (src_row + row_off) * cols + (mid_col + col_off);
			let offset_along = (row_off as f32 - 1.0) * CROSS_ALONG_STEP_M;
			let offset_across = (col_off as f32 - 1.0) * CROSS_ACROSS_STEP_M;
			let pierce = cross_pierce_offset(row_off, col_off);
			positions[idx] =
				anchor + along * offset_along + across * offset_across + normal * pierce;
		}
	}
}

fn write_artifact(path: &Path, bytes: &[u8]) -> Result<Value> {
	fs::write(path, bytes).map_err(|err| Failure::io("write", path, &err))?;
	Ok(json!({
		"file": path,
		"bytes": bytes.len(),
		"sha256": digest::sha256(bytes),
	}))
}

fn export_outputs(
	out: &Path,
	settled: &Mesh,
	lods: &[ResampledLod],
	report_json: &Value,
) -> Result<Value> {
	fs::create_dir_all(out).map_err(|err| Failure::io("create", out, &err))?;
	let surface = Surface {
		name: "cotton",
		roughness: COTTON_ROUGHNESS,
		colour_factor: Some(COTTON_COLOUR),
		colour: None,
		normal: None,
		visibility: None,
	};

	let settled_glb = Buffers::of(settled).glb("sash_settled", &surface);
	let mut files = json!({
		"settledGlb": write_artifact(&out.join("sash_settled.glb"), &settled_glb)?,
	});

	for lod in lods {
		let file_name = format!("sash_L{}.glb", lod.level);
		let node_name = format!("sash_L{}", lod.level);
		let bytes = Buffers::of(&lod.mesh).glb(&node_name, &surface);
		files[format!("lod{}Glb", lod.level)] = write_artifact(&out.join(file_name), &bytes)?;
	}

	let report_bytes = serde_json::to_vec_pretty(report_json).map_err(|err| {
		Failure::new(
			Code::Io,
			format!("failed to serialize contact report: {err}"),
			"report this error in the tool",
		)
	})?;
	files["contactReport"] = write_artifact(&out.join("contact_report.json"), &report_bytes)?;
	Ok(files)
}

struct TimedClothRun {
	settled_state: SettledState,
	settled_mesh: Mesh,
	lods: Vec<ResampledLod>,
	report: ContactReport,
	pipeline_sha256: String,
	stage_ms: [f64; 5],
	total_ms: f64,
}

fn prepare_scene_and_panel(
	config: &ClothPipelineConfig,
) -> Result<(ColliderScene, ClothPanel, f64, f64)> {
	let (body, chair) = fixtures::seated_colliders().map_err(|err| {
		Failure::new(
			Code::InvalidGeometry,
			format!("seated collider fixture failed: {err:#}"),
			"report this error in the tool",
		)
	})?;

	let bvh_start = Instant::now();
	let scene = ColliderScene::new(&body, &chair);
	let bvh_ms = millis(bvh_start.elapsed());

	let panel_start = Instant::now();
	let panel = generate_panel(config.panel, &scene).map_err(|err| {
		Failure::new(
			Code::InvalidGeometry,
			format!("cloth panel generation failed: {err:#}"),
			"check panel rows, cols, and sizeM",
		)
	})?;
	let panel_ms = millis(panel_start.elapsed());

	Ok((scene, panel, bvh_ms, panel_ms))
}

fn apply_fixture_perturbation(
	fixture: &str,
	positions: &mut [Vec3],
	panel: &ClothPanel,
	scene: &ColliderScene,
) {
	match fixture {
		"penetrating" => inject_body_penetration(positions, panel.rows, panel.cols, scene),
		"self-crossing" => inject_self_crossing(positions, panel.rows, panel.cols),
		_ => {}
	}
}

fn settle_and_shade(
	req: &ClothRequest<'_>,
	panel: &ClothPanel,
	scene: &ColliderScene,
) -> Result<(SettledState, Mesh, f64)> {
	let settle_start = Instant::now();
	let mut settled_state = settle(panel, scene, &req.config.settle);
	apply_fixture_perturbation(req.fixture, &mut settled_state.positions, panel, scene);

	let settled_mesh = panel
		.to_shaded_mesh(&settled_state.positions)
		.map_err(|err| {
			Failure::new(
				Code::InvalidGeometry,
				format!("settled cloth shading failed: {err:#}"),
				"inspect settled cloth for degenerate faces",
			)
		})?;
	let settle_ms = millis(settle_start.elapsed());

	Ok((settled_state, settled_mesh, settle_ms))
}

fn execute_cloth_stages(req: &ClothRequest<'_>) -> Result<TimedClothRun> {
	let total_start = Instant::now();
	let (scene, panel, bvh_ms, panel_ms) = prepare_scene_and_panel(&req.config)?;
	let (settled_state, settled_mesh, settle_ms) = settle_and_shade(req, &panel, &scene)?;

	let resample_start = Instant::now();
	let lods = resample_lods(
		&panel,
		&settled_state.positions,
		&scene,
		&req.config.resample,
	)
	.map_err(|err| {
		Failure::new(
			Code::InvalidGeometry,
			format!("cloth LOD resampling failed: {err:#}"),
			"check resample cell counts and clearance",
		)
	})?;
	let resample_ms = millis(resample_start.elapsed());

	let report_start = Instant::now();
	let report = build_contact_report(
		&panel,
		&settled_mesh,
		&lods,
		&scene,
		req.config.settle.frames,
	);
	let pipeline_sha256 = combine_pipeline_digest(&report);
	let report_ms = millis(report_start.elapsed());

	Ok(TimedClothRun {
		settled_state,
		settled_mesh,
		lods,
		report,
		pipeline_sha256,
		stage_ms: [bvh_ms, panel_ms, settle_ms, resample_ms, report_ms],
		total_ms: millis(total_start.elapsed()),
	})
}

/// Runs the `cloth` CLI subcommand and returns its structured JSON report (or fails with
/// `contact-failure` when any contact or fidelity gate is breached).
pub fn command_cloth(req: &ClothRequest<'_>) -> Result<Value> {
	validate_config(&req.config)?;

	if !matches!(req.fixture, "seated" | "penetrating" | "self-crossing") {
		return Err(Failure::new(
			Code::Usage,
			format!("unknown cloth fixture `{}`", req.fixture),
			"use `--fixture seated`, `--fixture penetrating`, or `--fixture self-crossing`",
		)
		.allowed(json!(["seated", "penetrating", "self-crossing"])));
	}

	let run = execute_cloth_stages(req)?;
	require_clean_contact(&run.report).map_err(ContactFailureError::into_cli_failure)?;

	let mut reply = json!({
		"fixture": req.fixture,
		"config": req.config,
		"report": run.report,
		"pipelineSha256": run.pipeline_sha256,
		"solverStats": {
			"substeps": run.settled_state.substeps_executed,
			"colliderContacts": run.settled_state.collider_contacts,
			"selfContactsResolved": run.settled_state.self_contacts_resolved,
		},
		"stagesMs": {
			"colliderBvh": run.stage_ms[0],
			"panel": run.stage_ms[1],
			"settle": run.stage_ms[2],
			"resample": run.stage_ms[3],
			"contactReport": run.stage_ms[4],
			"total": run.total_ms,
		},
		"threads": rayon::current_num_threads(),
		"peakRssKiB": peak_rss_kib(),
	});

	if let Some(out) = req.out {
		reply["files"] = export_outputs(out, &run.settled_mesh, &run.lods, &reply["report"])?;
	}

	Ok(reply)
}
