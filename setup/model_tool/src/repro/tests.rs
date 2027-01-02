//! Reproducibility parity, thread-count invariance, memory/timing reporting, and
//! seam-breaking negative tests.
use super::*;
use crate::{
	kernel::Mesh,
	package::Buffers,
	recipe::{Op, Profile, Recipe},
	stone,
	verify::{self, SeamDefect},
};
use anyhow::{Context, Result};
use glam::Vec3;

fn build_stone_lod0() -> Result<Mesh> {
	let (_, segments, sections, _) = stone::LEVELS[0];
	kernel::rings(segments, sections, stone::point)
}

fn build_wall_lod0() -> Result<Mesh> {
	let recipe = Recipe::parse(WALL_RECIPE).map_err(|failure| anyhow!("{failure}"))?;
	let parts = recipe.resolve().map_err(|failure| anyhow!("{failure}"))?;
	parts[0]
		.shape
		.revolve()
		.context("a revolve")?
		.build(parts[0].node.level)
		.map_err(|flaw| anyhow!("{flaw:?}"))
}

#[test]
fn portable_suite_matches_all_pins_and_fixed_stone() -> Result<()> {
	let report = evaluate_suite()?;
	verify_pins(&report).map_err(|diags| anyhow!("pin drift: {diags:?}"))?;
	assert_eq!(report.inputs.len(), 2);
	assert_eq!(report.meshes.len(), 6);
	assert_eq!(report.textures.len(), 4);
	assert_eq!(report.solves.len(), 2);
	assert_eq!(report.fixed_stone.len(), 2);

	for mesh in &report.meshes {
		assert_eq!(mesh.tangled_edges, 0, "{}", mesh.file);

		if mesh.fixture == "beach_stone" || mesh.fixture == "spindle" {
			assert_eq!(mesh.boundary_edges, 0, "{}", mesh.file);
		} else {
			assert!(mesh.boundary_edges > 0, "open arc {}", mesh.file);
		}
	}

	Ok(())
}

#[test]
fn rejects_unwelded_pole_vertex() -> Result<()> {
	// Duplicate the bottom pole at the exact same coordinate for one wedge.
	let mut duplicate = build_stone_lod0()?;
	let clone_index = duplicate.points.len();
	let pole = duplicate.points[0];
	let pole_normal = duplicate.normals[0];
	duplicate.points.push(pole);
	duplicate.normals.push(pole_normal);
	let wedge = duplicate
		.faces
		.iter_mut()
		.find(|face| face.iter().any(|corner| corner.point == 0))
		.context("a pole wedge")?;

	for corner in wedge.iter_mut() {
		if corner.point == 0 {
			corner.point = clone_index;
		}
	}

	let diag = verify::check_mesh_seams(&duplicate, true).expect_err("unwelded pole");
	assert_eq!(diag.defect, SeamDefect::UnweldedSeam);
	assert!(diag.location.contains("points[0]"), "{diag}");

	// Perturb the split pole slightly so coordinates are distinct, leaving an open crack.
	let mut cracked = duplicate;
	cracked.points[clone_index] += Vec3::new(0., -1e-5, 0.);
	let diag = verify::check_mesh_seams(&cracked, true).expect_err("cracked pole");
	assert_eq!(diag.defect, SeamDefect::OpenBoundary);
	assert!(diag.measured.contains("open edges"), "{diag}");
	Ok(())
}

#[test]
fn rejects_unwelded_longitude_seam_vertex() -> Result<()> {
	// Point 1 sits on the longitude seam (shared between u=0 and u=1 corners).
	let mut split = build_stone_lod0()?;
	let seam_clone = split.points.len();
	let seam_pos = split.points[1];
	let seam_norm = split.normals[1];
	split.points.push(seam_pos);
	split.normals.push(seam_norm);
	let mut rewound = 0;

	for face in &mut split.faces {
		for corner in face.iter_mut() {
			if corner.point == 1 && corner.uv[0] > 0.5 {
				corner.point = seam_clone;
				rewound += 1;
			}
		}
	}

	assert!(rewound > 0, "expected seam corners at u=1");
	let diag = verify::check_mesh_seams(&split, true).expect_err("duplicate seam point");
	assert_eq!(diag.defect, SeamDefect::UnweldedSeam);
	assert!(diag.location.contains("points[1]"), "{diag}");

	// Opening a 1e-5 m gap along the seam creates open boundary edges and destroys volume.
	split.points[seam_clone] += Vec3::new(1e-5, 0., 0.);
	let diag = verify::check_mesh_seams(&split, true).expect_err("open seam crack");
	assert_eq!(diag.defect, SeamDefect::OpenBoundary);
	let winding_diag = verify::check_winding(&split, true, true).expect_err("lost closed volume");
	assert_eq!(winding_diag.defect, SeamDefect::OpenBoundary);
	Ok(())
}

#[test]
fn rejects_flipped_tangent_handedness_and_broken_uv_seam() -> Result<()> {
	// Flip tangent handedness on a single corner along the seam of the stone.
	let mut flipped_stone = build_stone_lod0()?;
	let (face_idx, corner_idx) = flipped_stone
		.faces
		.iter()
		.enumerate()
		.find_map(|(f, face)| {
			face.iter()
				.enumerate()
				.find(|(_, c)| c.point == 1 && c.uv[0] > 0.5)
				.map(|(c, _)| (f, c))
		})
		.context("seam corner")?;
	flipped_stone.faces[face_idx][corner_idx].tangent[3] *= -1.;
	let diag = verify::check_tangent_frames(&flipped_stone, std::f32::consts::FRAC_1_SQRT_2)
		.expect_err("flipped handedness on stone");
	assert_eq!(diag.defect, SeamDefect::FlippedTangentHandedness);
	assert_eq!(diag.location, format!("faces[{face_idx}][{corner_idx}]"));

	// Flip tangent handedness on the house wall.
	let mut flipped_wall = build_wall_lod0()?;
	flipped_wall.faces[0][0].tangent[3] *= -1.;
	let diag = verify::check_tangent_frames(&flipped_wall, std::f32::consts::FRAC_1_SQRT_2)
		.expect_err("flipped handedness on wall");
	assert_eq!(diag.defect, SeamDefect::FlippedTangentHandedness);

	// Zero or NaN handedness / tangent components are rejected as InvalidTangent.
	let mut invalid = build_wall_lod0()?;
	invalid.faces[0][0].tangent[3] = 0.;
	assert_eq!(
		verify::check_tangent_frames(&invalid, 0.5)
			.expect_err("zero w")
			.defect,
		SeamDefect::InvalidTangent
	);
	invalid.faces[0][0].tangent = [f32::NAN, 0., 0., 1.];
	assert_eq!(
		verify::check_tangent_frames(&invalid, 0.5)
			.expect_err("nan tangent")
			.defect,
		SeamDefect::InvalidTangent
	);

	// Replacing u=1.0 with u=0.0 across the wrap seam reverses the UV gradient across the seam.
	let mut wrapped = build_stone_lod0()?;

	for face in &mut wrapped.faces {
		for corner in face.iter_mut() {
			if corner.uv[0] > 0.99 {
				corner.uv[0] = 0.;
			}
		}
	}

	let diag = verify::check_tangent_frames(&wrapped, std::f32::consts::FRAC_1_SQRT_2)
		.expect_err("broken UV wrap");
	assert!(
		matches!(
			diag.defect,
			SeamDefect::InvalidTangent | SeamDefect::FlippedTangentHandedness
		),
		"{diag}"
	);
	Ok(())
}

#[test]
fn rejects_inverted_row_winding_and_tangled_seam_edges() -> Result<()> {
	// Reversing row order in the house wall flips all normals inward.
	let mut recipe = Recipe::parse(WALL_RECIPE).map_err(|failure| anyhow!("{failure}"))?;

	if let Op::Revolve(shape) = &mut recipe.steps[0].op
		&& let Profile::Rows(rows) = &mut shape.profile
	{
		rows.levels[0].rows.reverse();
	}

	let parts = recipe.resolve().map_err(|failure| anyhow!("{failure}"))?;
	let inverted_wall = parts[0]
		.shape
		.revolve()
		.context("a revolve")?
		.build(0)
		.map_err(|flaw| anyhow!("{flaw:?}"))?;
	let diag = verify::check_winding(&inverted_wall, false, true).expect_err("inverted wall");
	assert_eq!(diag.defect, SeamDefect::InvertedWinding);
	assert!(diag.location.contains("outwardShare"), "{diag}");

	// Inverting every face of the closed stone flips signed volume negative.
	let mut inside_out = build_stone_lod0()?;

	for face in &mut inside_out.faces {
		face.swap(1, 2);
	}

	let diag = verify::check_winding(&inside_out, true, true).expect_err("inside-out stone");
	assert_eq!(diag.defect, SeamDefect::InvertedWinding);

	// Flipping a single face across a seam creates tangled half-edges.
	let mut tangled = build_stone_lod0()?;
	tangled.faces[0].swap(1, 2);
	let diag = verify::check_mesh_seams(&tangled, true).expect_err("tangled seam face");
	assert_eq!(diag.defect, SeamDefect::TangledEdge);
	Ok(())
}

#[test]
fn rejects_perturbed_float_rounding_and_uncanonical_zero() -> Result<()> {
	let baseline = evaluate_suite()?;

	// 1 ULP perturbation in a single vertex position must be caught across stage hashes and pins.
	let mut perturbed_mesh = build_stone_lod0()?;
	perturbed_mesh.points[1].x = f32::from_bits(perturbed_mesh.points[1].x.to_bits() + 1);
	let perturbed_vis = kernel::visibility(&perturbed_mesh);
	let perturbed_buffers = Buffers::from_visibility(&perturbed_mesh, &perturbed_vis);
	let drifted_positions =
		canonical_f32_sha256(perturbed_mesh.points.iter().flat_map(Vec3::to_array));
	let mut drifted = baseline.clone();
	drifted.meshes[0].positions_sha256 = drifted_positions;
	drifted.meshes[0].buffers_sha256 = sha256(&perturbed_buffers.to_bytes());
	drifted.pins.revolve[0] = drifted.meshes[0].buffers_sha256.clone();

	let diags = compare_reports(&baseline, &drifted, "perturbed-1ulp").expect_err("1 ULP drift");
	assert!(
		diags
			.iter()
			.any(|d| d.defect == SeamDefect::DigestMismatch && d.location.ends_with(".positions")),
		"{diags:?}"
	);
	assert!(
		diags
			.iter()
			.any(|d| d.defect == SeamDefect::DigestMismatch && d.location.ends_with(".buffers")),
		"{diags:?}"
	);
	let pin_diags = verify_pins(&drifted).expect_err("pin drift");
	assert!(
		pin_diags
			.iter()
			.any(|d| d.location == "pins::REVOLVE[0]" && d.defect == SeamDefect::DigestMismatch),
		"{pin_diags:?}"
	);

	// 1 LSB perturbation in a single texel (simulating divergent mip rounding) must fail mip & KTX2.
	let [mut colour, _] = stone::maps(stone::DEFAULT_SEED);
	colour[0][0] = colour[0][0].wrapping_add(1);
	let size = [stone::WIDTH, stone::HEIGHT];
	let levels = Map::Colour.levels(&colour, size);
	let ktx2 = Map::Colour.direct(&colour, size)?;
	let mut drifted_tex = baseline.clone();
	drifted_tex.textures[0].mip_level_sha256s[0] = sha256(levels[0].pixels.as_flattened());
	drifted_tex.textures[0].ktx2_sha256 = sha256(&ktx2);
	let tex_diags =
		compare_reports(&baseline, &drifted_tex, "perturbed-texel").expect_err("1 LSB texel drift");
	assert!(
		tex_diags
			.iter()
			.any(|d| d.location.ends_with(".mip[0]") && d.defect == SeamDefect::DigestMismatch),
		"{tex_diags:?}"
	);
	assert!(
		tex_diags.iter().any(|d| {
			d.location.rsplit('.').next() == Some("ktx2") && d.defect == SeamDefect::DigestMismatch
		}),
		"{tex_diags:?}"
	);

	// Injecting an uncanonical `-0.0` into packed vertex bytes must be rejected immediately.
	let mesh = build_stone_lod0()?;
	let buffers = Buffers::of(&mesh);
	let mut raw = buffers.vertices().to_vec();
	raw[0..4].copy_from_slice(&(-0.0_f32).to_le_bytes());
	let diag = verify::check_canonical_floats(&raw).expect_err("uncanonical negative zero");
	assert_eq!(diag.defect, SeamDefect::UncanonicalZero);
	assert_eq!(diag.location, "vertices[0].field[0]");
	Ok(())
}

#[cfg(feature = "host")]
#[test]
fn thread_counts_produce_zero_drift() -> Result<()> {
	let (report, timings) =
		host::run_thread_sweep(&host::THREAD_COUNTS).map_err(|failure| anyhow!("{failure}"))?;
	verify_pins(&report).map_err(|diags| anyhow!("pin drift: {diags:?}"))?;
	assert_eq!(timings.len(), host::THREAD_COUNTS.len());

	for timing in timings {
		assert!(timing.elapsed_ms > 0., "{timing:?}");
	}

	Ok(())
}

#[cfg(feature = "host")]
#[test]
fn native_and_wasm32_match_bit_for_bit() -> Result<()> {
	if !host::has_wasm32_target() && std::env::var_os(host::WASM_ENV).is_none() {
		assert!(
			std::env::var_os("CI").is_none(),
			"CI requires target `wasm32-unknown-unknown` to run Wasm32 reproducibility checks"
		);
		eprintln!("skipping Wasm32 parity test: `wasm32-unknown-unknown` target is not installed");
		return Ok(());
	}

	let native = evaluate_suite()?;
	let wasm_bytes = host::load_wasm_probe(None).map_err(|failure| anyhow!("{failure}"))?;
	let wasm = host::run_wasm(&wasm_bytes).map_err(|failure| anyhow!("{failure}"))?;
	verify_pins(&wasm.report).map_err(|diags| anyhow!("wasm pin drift: {diags:?}"))?;
	compare_reports(&native, &wasm.report, "wasm32-unknown-unknown")
		.map_err(|diags| anyhow!("native vs wasm32 drift: {diags:?}"))?;
	assert_eq!(native, wasm.report);
	assert!(wasm.module_bytes > 0);
	assert!(wasm.peak_memory_bytes >= wasm.initial_memory_bytes);
	assert!(wasm.peak_memory_bytes > 0);
	assert!(wasm.run_ms > 0.);
	Ok(())
}

#[cfg(feature = "host")]
#[test]
fn reproducibility_cli_command_reports_hashes_memory_and_timings() -> Result<()> {
	if !host::has_wasm32_target() && std::env::var_os(host::WASM_ENV).is_none() {
		assert!(
			std::env::var_os("CI").is_none(),
			"CI requires target `wasm32-unknown-unknown`"
		);
		return Ok(());
	}

	let args = vec!["reproducibility".to_owned()];
	let reply = crate::cli::reply(&args, &crate::EXAMPLES, &crate::FIXED)
		.context("a CLI reply")?
		.map_err(|failure| anyhow!("{failure}"))?;
	assert_eq!(reply["pinsMatch"], true);
	assert_eq!(reply["threadsMatch"], true);
	assert_eq!(reply["wasmMatch"], true);
	assert_eq!(
		reply["native"]["threadTimings"].as_array().map(Vec::len),
		Some(3)
	);
	assert!(
		reply["wasm32"]["peakMemoryBytes"]
			.as_u64()
			.is_some_and(|bytes| bytes > 0)
	);
	assert_eq!(reply["report"]["meshes"].as_array().map(Vec::len), Some(6));
	assert_eq!(
		reply["report"]["textures"].as_array().map(Vec::len),
		Some(4)
	);
	Ok(())
}
