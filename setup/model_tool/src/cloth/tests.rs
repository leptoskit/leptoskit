//! Deterministic unit, full-pipeline, negative contact-failure, self-contact, cross-thread
//! parity, Wasm32 parity, asset-hygiene, and CLI tests for Modelling Engine Slice 7 (Cloth).
use super::*;
use crate::{
	cloth::{
		collider::{ColliderScene, ColliderTree, triangles_intersect},
		contact::{
			ContactDefect, ContactReport, ContactStatus, MAX_HARD_PIN_DRIFT_MM,
			MAX_P95_WARP_STRETCH_PCT, MIN_LOD_IOU, audit_self_crossings, build_contact_report,
			require_clean_contact,
		},
		fixtures::{SASH_COLS, SASH_ROWS, TASK_J_COLLIDER_TRIANGLES, seated_colliders},
		panel::{ClothPanel, grid_faces, grid_uvs},
		solver::{DEFAULT_FRAMES, SettleConfig, dihedral_angle_and_gradients, settle},
	},
	kernel::{self, Mesh},
	verify,
};
use anyhow::Result;
use glam::Vec3;
use std::collections::BTreeSet;

const EXPECTED_LOD_TRIS: [usize; 4] = [5_120, 1_512, 624, 224];
const BODY_TRIS: usize = 16_000;
const CHAIR_TRIS: usize = 4_000;
const PANEL_VERTS: usize = 2_597;
const SETTLED_TRIS: usize = 4_992;
const EXPECTED_SUBSTEPS: usize = 78;

const HINGE_P1_X: f32 = 0.025;
const HINGE_P1_Y: f32 = 0.002;
const HINGE_P1_Z: f32 = 0.001;
const HINGE_P2_X: f32 = 0.011;
const HINGE_P2_Y: f32 = 0.018;
const HINGE_P2_Z: f32 = 0.004;

const HINGE_P3_X: f32 = 0.014;
const HINGE_P3_Y: f32 = -0.016;
const HINGE_P3_Z: f32 = 0.006;
const FD_EPS: f32 = 1e-4;
const FD_TOL: f32 = 5e-2;
const MOMENTUM_TOL: f32 = 1e-4;

const SPHERE_SEGMENTS: usize = 32;
const SPHERE_SECTIONS: usize = 16;
const SPHERE_IN_X: f32 = 0.15;
const SPHERE_IN_Y: f32 = -0.2;
const SPHERE_IN_Z: f32 = 0.1;
const SPHERE_OUT_Y: f32 = 1.25;
const SPHERE_OUTSIDE_DIST: f32 = 0.25;

const COPLANAR_LO: f32 = -0.2;
const COPLANAR_HI: f32 = 0.4;
const COPLANAR_MID: f32 = 0.1;
const PEN_DEPTH_M: f32 = 0.025;
const PIN_DRIFT_INJECT_M: f32 = 0.006;

const CROSS_ALONG_STEP: f32 = 0.022;
const CROSS_ACROSS_STEP: f32 = 0.014;
const CROSS_PIERCE_IN: f32 = -0.024;
const CROSS_PIERCE_OUT: f32 = 0.018;
const INJECT_SPAN: usize = 3;

const FOLD_GRID_ROWS: usize = 11;
const FOLD_GRID_COLS: usize = 7;
const FOLD_STEP_M: f32 = 0.015;
const FOLD_GAP_M: f32 = 0.003;
const FOLD_FRAMES: usize = 4;

fn hinge_verts() -> [Vec3; 4] {
	[
		Vec3::ZERO,
		Vec3::new(HINGE_P1_X, HINGE_P1_Y, HINGE_P1_Z),
		Vec3::new(HINGE_P2_X, HINGE_P2_Y, HINGE_P2_Z),
		Vec3::new(HINGE_P3_X, HINGE_P3_Y, HINGE_P3_Z),
	]
}

fn coplanar_tri() -> [Vec3; 3] {
	[
		Vec3::new(COPLANAR_LO, 0., COPLANAR_LO),
		Vec3::new(COPLANAR_HI, 0., COPLANAR_LO),
		Vec3::new(COPLANAR_MID, 0., COPLANAR_HI),
	]
}

fn fold_strip_yz(row: usize, mid: usize) -> (f32, f32) {
	match row.cmp(&mid) {
		std::cmp::Ordering::Less => ((mid - row) as f32 * FOLD_STEP_M, FOLD_GAP_M * 0.5),
		std::cmp::Ordering::Equal => (0.0, 0.0),
		std::cmp::Ordering::Greater => ((row - mid) as f32 * FOLD_STEP_M, -FOLD_GAP_M * 0.5),
	}
}

fn cross_pierce_z(row_off: usize, col_off: usize) -> f32 {
	if row_off == 1 && col_off == 1 {
		CROSS_PIERCE_IN
	} else {
		CROSS_PIERCE_OUT
	}
}

#[test]
fn colliders_are_closed_manifold_with_exact_20000_triangles() -> Result<()> {
	let (body, chair) = seated_colliders()?;
	assert_eq!(body.faces.len(), BODY_TRIS);
	assert_eq!(chair.faces.len(), CHAIR_TRIS);
	assert_eq!(
		body.faces.len() + chair.faces.len(),
		TASK_J_COLLIDER_TRIANGLES
	);

	verify::check_mesh_seams(&body, true)?;
	verify::check_winding(&body, true, true)?;
	verify::check_mesh_seams(&chair, true)?;

	let chair_tris: Vec<[Vec3; 3]> = chair
		.faces
		.iter()
		.map(|face| face.map(|corner| chair.points[corner.point]))
		.collect();
	let chair_measured = crate::package::measure_triangles(&chair_tris, chair.points.len());
	assert_eq!(chair_measured.boundary_edges, 0);
	assert_eq!(chair_measured.tangled_edges, 0);
	assert!(chair_measured.volume_m3.is_some_and(|vol| vol > 0.01));

	let chair_tree = ColliderTree::from_mesh("chair", &chair);
	assert!(
		chair_tree
			.signed_distance(Vec3::new(0., 0.405, 0.05))
			.signed_dist
			< -0.01
	);
	assert!(
		chair_tree
			.signed_distance(Vec3::new(0., 0.70, 0.05))
			.signed_dist
			> 0.15
	);

	let mut overlaps = 0_usize;

	for face in &body.faces {
		let tri = face.map(|corner| body.points[corner.point]);
		let bmin = tri[0].min(tri[1]).min(tri[2]);
		let bmax = tri[0].max(tri[1]).max(tri[2]);
		chair_tree.aabb_query(bmin, bmax, |_, other| {
			if triangles_intersect(tri, other) {
				overlaps += 1;
			}
		});
	}

	assert_eq!(overlaps, 0, "body and chair colliders must not overlap");
	Ok(())
}

#[test]
fn dihedral_gradients_match_finite_differences_and_conserve_momentum() {
	let verts = hinge_verts();
	let (theta, grads) = dihedral_angle_and_gradients(verts[0], verts[1], verts[2], verts[3])
		.expect("non-degenerate hinge");
	assert!(theta.is_finite() && theta.abs() > 0.1);

	let linear_sum: Vec3 = grads.iter().copied().sum();
	assert!(linear_sum.length() < MOMENTUM_TOL);

	let torque: Vec3 = verts
		.iter()
		.zip(&grads)
		.map(|(&pos, &grad)| pos.cross(grad))
		.sum();
	assert!(torque.length() < MOMENTUM_TOL);

	for vert in 0..4 {
		for axis in 0..3 {
			let mut plus = verts;
			let mut minus = verts;
			plus[vert][axis] += FD_EPS;
			minus[vert][axis] -= FD_EPS;

			let angle_plus = dihedral_angle_and_gradients(plus[0], plus[1], plus[2], plus[3])
				.expect("plus")
				.0;
			let angle_minus = dihedral_angle_and_gradients(minus[0], minus[1], minus[2], minus[3])
				.expect("minus")
				.0;
			let numeric = (angle_plus - angle_minus) / (2. * FD_EPS);
			let err = (grads[vert][axis] - numeric).abs();
			assert!(err < FD_TOL, "grad[{vert}][{axis}] err={err}");
		}
	}
}

#[test]
fn triangle_intersection_and_signed_distance_are_exact() -> Result<()> {
	let base = [
		Vec3::new(-1., 0., -1.),
		Vec3::new(1., 0., -1.),
		Vec3::new(0., 0., 1.),
	];
	let crossing = [
		Vec3::new(0., -1., 0.),
		Vec3::new(0., 1., 0.),
		Vec3::new(0.5, 0., 0.),
	];
	let disjoint = [
		Vec3::new(-1., 0.5, -1.),
		Vec3::new(1., 0.5, -1.),
		Vec3::new(0., 0.5, 1.),
	];
	assert!(triangles_intersect(base, crossing));
	assert!(!triangles_intersect(base, disjoint));
	assert!(triangles_intersect(base, coplanar_tri()));

	let sphere = kernel::rings(SPHERE_SEGMENTS, SPHERE_SECTIONS, |angle, frac| {
		let lat = std::f64::consts::PI * frac;
		let rad = libm::sin(lat);
		Vec3::new(
			(rad * libm::cos(angle)) as f32,
			(-libm::cos(lat)) as f32,
			(-rad * libm::sin(angle)) as f32,
		)
	})?;
	let tree = ColliderTree::from_mesh("sphere", &sphere);

	let inside = tree.signed_distance(Vec3::new(SPHERE_IN_X, SPHERE_IN_Y, SPHERE_IN_Z));
	assert!(inside.signed_dist < -0.5);

	let outside = tree.signed_distance(Vec3::new(0.0, SPHERE_OUT_Y, 0.0));
	assert!((outside.signed_dist - SPHERE_OUTSIDE_DIST).abs() < 0.02);
	Ok(())
}

fn assert_lod_gates(report: &ContactReport) {
	assert_eq!(report.lods.len(), EXPECTED_LOD_TRIS.len());

	for (lod, expected_tris) in report.lods.iter().zip(EXPECTED_LOD_TRIS) {
		assert_eq!(lod.contact.triangles, expected_tris);
		assert_eq!(lod.contact.body_penetrations, 0, "L{} body pen", lod.level);
		assert_eq!(
			lod.contact.chair_penetrations, 0,
			"L{} chair pen",
			lod.level
		);
		assert_eq!(
			lod.contact.self_crossings, 0,
			"L{} self crossing",
			lod.level
		);
		assert!(lod.contact.verify_clean, "L{} verify clean", lod.level);
		assert!(
			lod.min_iou >= MIN_LOD_IOU,
			"L{} min IoU {:.4} < {:.2}",
			lod.level,
			lod.min_iou,
			MIN_LOD_IOU
		);
	}
}

#[test]
fn seated_sash_full_pipeline_meets_all_gates() -> Result<()> {
	let config = ClothPipelineConfig::default();
	let output = run_seated_sash(&config)?;
	let report = &output.report;

	assert_eq!(output.panel.rows, SASH_ROWS);
	assert_eq!(output.panel.cols, SASH_COLS);
	assert_eq!(output.panel.vertex_count(), PANEL_VERTS);
	assert_eq!(output.settled_mesh.faces.len(), SETTLED_TRIS);
	assert_eq!(report.collider_triangles, TASK_J_COLLIDER_TRIANGLES);
	assert_eq!(output.settled_state.substeps_executed, EXPECTED_SUBSTEPS);
	assert!(output.settled_state.collider_contacts > 100);

	assert!(report.mean_free_displacement_mm > 0.5 && report.max_free_displacement_mm > 2.0);
	assert_eq!(report.max_hard_pin_drift_mm, 0.0);
	assert!(report.max_hard_pin_drift_mm <= MAX_HARD_PIN_DRIFT_MM);
	assert!(report.p95_warp_stretch_pct <= MAX_P95_WARP_STRETCH_PCT);

	assert_eq!(report.settled.body_penetrations, 0);
	assert_eq!(report.settled.chair_penetrations, 0);
	assert_eq!(report.settled.self_crossings, 0);
	assert!(report.settled.verify_clean);

	assert_lod_gates(report);
	assert_eq!(report.status, ContactStatus::Pass);
	assert!(report.passed);
	require_clean_contact(report)?;
	Ok(())
}

/// Verifies spatial-hash self-contact detects and pushes apart a closely folded two-layer
/// cloth strip within `selfGapMm = 5 mm` so the layers settle without crossing.
#[test]
fn self_contact_prevents_crossing_under_fold_compression() -> Result<()> {
	let mut positions = Vec::with_capacity(FOLD_GRID_ROWS * FOLD_GRID_COLS);
	let mut pin_weights = vec![0.0_f32; FOLD_GRID_ROWS * FOLD_GRID_COLS];
	let mid = FOLD_GRID_ROWS / 2;

	for row in 0..FOLD_GRID_ROWS {
		let (pos_y, pos_z) = fold_strip_yz(row, mid);

		for col in 0..FOLD_GRID_COLS {
			positions.push(Vec3::new(col as f32 * FOLD_STEP_M, pos_y, pos_z));

			if row == 0 || row + 1 == FOLD_GRID_ROWS {
				pin_weights[row * FOLD_GRID_COLS + col] = 1.0;
			}
		}
	}

	let panel = ClothPanel {
		rows: FOLD_GRID_ROWS,
		cols: FOLD_GRID_COLS,
		size_m: [
			(FOLD_GRID_COLS - 1) as f32 * FOLD_STEP_M,
			(FOLD_GRID_ROWS - 1) as f32 * FOLD_STEP_M,
		],
		positions,
		rest_uv: grid_uvs(FOLD_GRID_ROWS, FOLD_GRID_COLS),
		pin_weights,
		faces: grid_faces(FOLD_GRID_ROWS, FOLD_GRID_COLS),
		rest_warp_len: FOLD_STEP_M,
		rest_weft_len: FOLD_STEP_M,
		rest_diag_len: libm::hypotf(FOLD_STEP_M, FOLD_STEP_M),
	};

	let empty_mesh = Mesh {
		points: Vec::new(),
		normals: Vec::new(),
		faces: Vec::new(),
	};
	let scene = ColliderScene::new(&empty_mesh, &empty_mesh);
	let settle_cfg = SettleConfig {
		frames: FOLD_FRAMES,
		..SettleConfig::default()
	};
	let settled = settle(&panel, &scene, &settle_cfg);
	assert!(settled.self_contacts_resolved > 0);

	let mesh = panel.to_shaded_mesh(&settled.positions)?;
	let (crossings, _) = audit_self_crossings(&mesh, "folded", FOLD_FRAMES);
	assert_eq!(crossings, 0);
	Ok(())
}

fn perturb_body_penetration(base: &ClothPipelineOutput, scene: &ColliderScene) -> Vec<Vec3> {
	let mut positions = base.settled_state.positions.clone();
	let mid_row = base.panel.rows / 3;
	let mid_col = base.panel.cols / 2;

	for row_off in 0..INJECT_SPAN {
		for col_off in 0..INJECT_SPAN {
			let idx = (mid_row + row_off) * base.panel.cols + (mid_col + col_off);
			let hit = scene.body.signed_distance(positions[idx]);
			positions[idx] = hit.closest_point - hit.push_normal * PEN_DEPTH_M;
		}
	}

	positions
}

fn perturb_self_crossing(base: &ClothPipelineOutput) -> Vec<Vec3> {
	let mut positions = base.settled_state.positions.clone();
	let cols = base.panel.cols;
	let src_row = base.panel.rows / 4;
	let dst_row = (base.panel.rows * 3) / 4;
	let mid_col = cols / 2;

	let anchor = positions[dst_row * cols + mid_col];
	let across = (positions[dst_row * cols + mid_col + 1] - anchor).normalize_or_zero();
	let along = (positions[(dst_row + 1) * cols + mid_col] - anchor).normalize_or_zero();
	let normal = across.cross(along).normalize_or_zero();

	for row_off in 0..INJECT_SPAN {
		for col_off in 0..INJECT_SPAN {
			let idx = (src_row + row_off) * cols + (mid_col + col_off);
			let off_along = (row_off as f32 - 1.) * CROSS_ALONG_STEP;
			let off_across = (col_off as f32 - 1.) * CROSS_ACROSS_STEP;
			let pierce = cross_pierce_z(row_off, col_off);
			positions[idx] = anchor + along * off_along + across * off_across + normal * pierce;
		}
	}

	positions
}

fn assert_injected_failure(
	base: &ClothPipelineOutput,
	scene: &ColliderScene,
	perturbed: &[Vec3],
	expected_defect: ContactDefect,
) -> Result<ContactReport> {
	let mesh = base.panel.to_shaded_mesh(perturbed)?;
	let report = build_contact_report(&base.panel, &mesh, &base.lods, scene, DEFAULT_FRAMES);
	assert_eq!(report.status, ContactStatus::ContactFailure);
	assert!(!report.passed);
	assert!(
		report
			.issues
			.iter()
			.any(|issue| issue.defect == expected_defect)
	);
	let err = require_clean_contact(&report).expect_err("injected defect must fail");
	assert_eq!(err.code, "contact-failure");
	Ok(report)
}

#[test]
fn negative_contact_failure_detects_body_penetration_self_crossing_and_pin_drift() -> Result<()> {
	let (body, chair) = seated_colliders()?;
	let scene = ColliderScene::new(&body, &chair);
	let base = run_pipeline_with_scene(&scene, &ClothPipelineConfig::default())?;

	let pen_report = assert_injected_failure(
		&base,
		&scene,
		&perturb_body_penetration(&base, &scene),
		ContactDefect::BodyPenetration,
	)?;
	assert!(pen_report.settled.body_penetrations > 0);

	let cross_report = assert_injected_failure(
		&base,
		&scene,
		&perturb_self_crossing(&base),
		ContactDefect::SelfCrossing,
	)?;
	assert!(cross_report.settled.self_crossings > 0);

	let mut drift_pos = base.settled_state.positions.clone();
	drift_pos[0] += Vec3::new(0.0, PIN_DRIFT_INJECT_M, 0.0);
	let drift_report =
		assert_injected_failure(&base, &scene, &drift_pos, ContactDefect::PinDriftExceeded)?;
	assert!(drift_report.max_hard_pin_drift_mm > MAX_HARD_PIN_DRIFT_MM);
	Ok(())
}

#[test]
fn cloth_modules_name_no_asset() {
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
		("cloth", include_str!("../cloth.rs")),
		("cloth/collider", include_str!("collider.rs")),
		("cloth/constraints", include_str!("constraints.rs")),
		("cloth/contact", include_str!("contact.rs")),
		("cloth/fixtures", include_str!("fixtures.rs")),
		("cloth/host", include_str!("host.rs")),
		("cloth/intersect", include_str!("intersect.rs")),
		("cloth/panel", include_str!("panel.rs")),
		("cloth/resample", include_str!("resample.rs")),
		("cloth/self_contact", include_str!("self_contact.rs")),
		("cloth/silhouette", include_str!("silhouette.rs")),
		("cloth/solver", include_str!("solver.rs")),
		("cloth/task_j", include_str!("task_j.rs")),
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

#[cfg(feature = "host")]
#[test]
fn cloth_matches_bit_for_bit_across_thread_counts() -> Result<()> {
	let mut baseline: Option<ClothReproDigest> = None;

	for threads in [1_usize, 2, 4] {
		let pool = rayon::ThreadPoolBuilder::new()
			.num_threads(threads)
			.build()?;
		let digest = pool.install(evaluate_portable_repro)?;
		assert!(digest.passed);

		if let Some(ref expected) = baseline {
			assert_eq!(
				digest, *expected,
				"cloth digest drifted on {threads} threads"
			);
		} else {
			baseline = Some(digest);
		}
	}

	Ok(())
}

#[cfg(feature = "host")]
#[test]
fn native_and_wasm32_cloth_digests_match_bit_for_bit() -> Result<()> {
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
		.get_typed_func::<(), i32>(&mut store, "cloth_repro_run")
		.map_err(wasm_err)?;
	assert_eq!(entry.call(&mut store, ()).map_err(wasm_err)?, 0);

	let wasm: ClothReproDigest = serde_json::from_slice(&store.into_data())?;
	assert_eq!(native, wasm, "native vs wasm32 cloth digests diverged");
	Ok(())
}

#[cfg(feature = "host")]
fn run_cli(args: &[&str]) -> crate::failure::Result<serde_json::Value> {
	let owned: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
	crate::cli::reply(&owned, &crate::EXAMPLES, &crate::FIXED).expect("CLI reply")
}

#[cfg(feature = "host")]
#[test]
fn cli_cloth_describe_negative_and_bench_smoke() -> Result<()> {
	use crate::failure::Code;

	let desc = run_cli(&["describe", "cloth"])?;
	assert_eq!(desc["defaults"]["rows"], SASH_ROWS);
	assert_eq!(desc["defaults"]["cols"], SASH_COLS);

	let dir = tempfile::tempdir()?;
	let reply = run_cli(&["cloth", "--out", dir.path().to_str().unwrap()])?;
	assert_eq!(reply["report"]["passed"], true);
	assert_eq!(reply["report"]["status"], "pass");
	assert!(dir.path().join("sash_settled.glb").exists());
	assert!(dir.path().join("sash_L0.glb").exists());
	assert!(dir.path().join("sash_L3.glb").exists());
	assert!(dir.path().join("contact_report.json").exists());

	let pen_err =
		run_cli(&["cloth", "--fixture", "penetrating"]).expect_err("penetrating must fail");
	assert_eq!(pen_err.detail().code, Code::CheckFailed);
	assert!(pen_err.detail().message.contains("contact-failure"));

	let self_err =
		run_cli(&["cloth", "--fixture", "self-crossing"]).expect_err("self-crossing must fail");
	assert_eq!(self_err.detail().code, Code::CheckFailed);
	assert!(self_err.detail().message.contains("contact-failure"));

	let bench_reply = run_cli(&["bench", "cloth", "--warmups", "0", "--repetitions", "1"])?;
	assert_eq!(bench_reply["report"]["passed"], true);
	assert_eq!(
		bench_reply["report"]["colliderTriangles"],
		TASK_J_COLLIDER_TRIANGLES
	);
	Ok(())
}
