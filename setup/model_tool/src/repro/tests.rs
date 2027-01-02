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
	assert!(wasm.peak_memory_bytes <= host::MAX_WASM_MEMORY_BYTES);
	assert!(wasm.fuel_consumed > 0);
	assert!(
		wasm.fuel_consumed.saturating_mul(10) <= host::MAX_WASM_FUEL,
		"expected >=10x fuel headroom: consumed {}, limit {}",
		wasm.fuel_consumed,
		host::MAX_WASM_FUEL
	);
	assert!(wasm.run_ms > 0.);

	Ok(())
}

#[cfg(feature = "host")]
const WASM_PAGE_BYTES: usize = 65_536;
#[cfg(feature = "host")]
const WASM_PAGE_BYTES_I32: i32 = 65_536;
#[cfg(feature = "host")]
const WASM_LOOP_TRAP_CEILING_SECS: u64 = 2;
#[cfg(feature = "host")]
const WASM_EPOCH_TEST_MS: u64 = 100;
#[cfg(feature = "host")]
const WASM_FUEL_TEST_LIMIT: u64 = 1_000_000;
#[cfg(feature = "host")]
const WASM_SEC_TYPE: u8 = 1;
#[cfg(feature = "host")]
const WASM_SEC_IMPORT: u8 = 2;
#[cfg(feature = "host")]
const WASM_SEC_FUNCTION: u8 = 3;
#[cfg(feature = "host")]
const WASM_SEC_TABLE: u8 = 4;
#[cfg(feature = "host")]
const WASM_SEC_MEMORY: u8 = 5;
#[cfg(feature = "host")]
const WASM_SEC_EXPORT: u8 = 7;
#[cfg(feature = "host")]
const WASM_SEC_START: u8 = 8;
#[cfg(feature = "host")]
const WASM_SEC_CODE: u8 = 10;
#[cfg(feature = "host")]
const WASM_HEADER: [u8; 8] = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
#[cfg(feature = "host")]
const WASM_TYPE_VOID_TO_I32: [u8; 5] = [0x01, 0x60, 0x00, 0x01, 0x7f];
#[cfg(feature = "host")]
const WASM_TYPE_EMIT_AND_RUN: [u8; 10] =
	[0x02, 0x60, 0x02, 0x7f, 0x7f, 0x00, 0x60, 0x00, 0x01, 0x7f];
#[cfg(feature = "host")]
const WASM_TABLE_FUNCREF_MIN1: [u8; 4] = [0x01, 0x70, 0x00, 0x01];
#[cfg(feature = "host")]
const WASM_INFINITE_LOOP_BODY: [u8; 9] = [0x00, 0x03, 0x40, 0x0c, 0x00, 0x0b, 0x41, 0x00, 0x0b];
#[cfg(feature = "host")]
const WASM_EMIT_SINGLE_TAIL: [u8; 5] = [0x10, 0x00, 0x41, 0x00, 0x0b];
#[cfg(feature = "host")]
const WASM_EMIT_LOOP_HEAD: [u8; 4] = [0x01, 0x01, 0x7f, 0x41];
#[cfg(feature = "host")]
const WASM_EMIT_LOOP_ENTER: [u8; 5] = [0x21, 0x00, 0x03, 0x40, 0x41];
#[cfg(feature = "host")]
const WASM_EMIT_LOOP_TAIL: [u8; 15] = [
	0x10, 0x00, 0x20, 0x00, 0x41, 0x01, 0x6b, 0x22, 0x00, 0x0d, 0x00, 0x0b, 0x41, 0x00, 0x0b,
];
#[cfg(feature = "host")]
const WASM_MEMORY_GROW_TAIL: [u8; 6] = [0x40, 0x00, 0x1a, 0x41, 0x00, 0x0b];
#[cfg(feature = "host")]
const WASM_TABLE_GROW_HEAD: [u8; 4] = [0x00, 0xd0, 0x70, 0x41];
#[cfg(feature = "host")]
const WASM_TABLE_GROW_TAIL: [u8; 7] = [0xfc, 0x0f, 0x00, 0x1a, 0x41, 0x00, 0x0b];

#[cfg(feature = "host")]
const LEB128_BITS: u32 = 7;

#[cfg(feature = "host")]
fn push_uleb128(mut value: u32, out: &mut Vec<u8>) {
	loop {
		let mut byte = (value & 0x7f) as u8;
		value >>= LEB128_BITS;

		if value != 0 {
			byte |= 0x80;
		}

		out.push(byte);

		if value == 0 {
			break;
		}
	}
}

#[cfg(feature = "host")]
fn push_sleb128(mut value: i32, out: &mut Vec<u8>) {
	loop {
		let byte = (value & 0x7f) as u8;
		value >>= LEB128_BITS;
		let done = (value == 0 && (byte & 0x40) == 0) || (value == -1 && (byte & 0x40) != 0);

		if done {
			out.push(byte);
			break;
		}

		out.push(byte | 0x80);
	}
}

#[cfg(feature = "host")]
fn push_wasm_section(out: &mut Vec<u8>, id: u8, payload: &[u8]) {
	out.push(id);
	push_uleb128(payload.len() as u32, out);
	out.extend_from_slice(payload);
}

#[cfg(feature = "host")]
fn push_wasm_name(out: &mut Vec<u8>, name: &str) {
	push_uleb128(name.len() as u32, out);
	out.extend_from_slice(name.as_bytes());
}

#[cfg(feature = "host")]
fn push_wasm_exports(out: &mut Vec<u8>, run_func_idx: u8) {
	let mut exports = vec![0x02];
	push_wasm_name(&mut exports, "memory");
	exports.extend_from_slice(&[0x02, 0x00]);
	push_wasm_name(&mut exports, "repro_run");
	exports.extend_from_slice(&[0x00, run_func_idx]);
	push_wasm_section(out, WASM_SEC_EXPORT, &exports);
}

#[cfg(feature = "host")]
fn push_wasm_code_body(out: &mut Vec<u8>, body: &[u8]) {
	let mut code = vec![0x01];
	push_uleb128(body.len() as u32, &mut code);
	code.extend_from_slice(body);
	push_wasm_section(out, WASM_SEC_CODE, &code);
}

#[cfg(feature = "host")]
fn wasm_single_func_module(initial_pages: u32, include_table: bool, body: &[u8]) -> Vec<u8> {
	let mut module = WASM_HEADER.to_vec();
	push_wasm_section(&mut module, WASM_SEC_TYPE, &WASM_TYPE_VOID_TO_I32);
	push_wasm_section(&mut module, WASM_SEC_FUNCTION, &[0x01, 0x00]);

	if include_table {
		push_wasm_section(&mut module, WASM_SEC_TABLE, &WASM_TABLE_FUNCREF_MIN1);
	}

	let mut mem = vec![0x01, 0x00];
	push_uleb128(initial_pages, &mut mem);
	push_wasm_section(&mut module, WASM_SEC_MEMORY, &mem);
	push_wasm_exports(&mut module, 0x00);
	push_wasm_code_body(&mut module, body);

	module
}

#[cfg(feature = "host")]
fn wasm_infinite_loop_module() -> Vec<u8> {
	wasm_single_func_module(1, false, &WASM_INFINITE_LOOP_BODY)
}

#[cfg(feature = "host")]
fn wasm_start_infinite_loop_module() -> Vec<u8> {
	let mut module = WASM_HEADER.to_vec();
	// Type 0: () -> ()
	push_wasm_section(&mut module, WASM_SEC_TYPE, &[0x01, 0x60, 0x00, 0x00]);
	push_wasm_section(&mut module, WASM_SEC_FUNCTION, &[0x01, 0x00]);
	push_wasm_section(&mut module, WASM_SEC_MEMORY, &[0x01, 0x00, 0x01]);
	push_wasm_exports(&mut module, 0x00);
	push_wasm_section(&mut module, WASM_SEC_START, &[0x00]);
	// 0 locals; loop (empty); br 0; end; end
	push_wasm_code_body(&mut module, &[0x00, 0x03, 0x40, 0x0c, 0x00, 0x0b, 0x0b]);

	module
}

#[cfg(feature = "host")]
fn wasm_host_emit_body(ptr: i32, len: i32, repeats: i32) -> Vec<u8> {
	let mut body = Vec::new();

	if repeats <= 1 {
		body.extend_from_slice(&[0x00, 0x41]);
		push_sleb128(ptr, &mut body);
		body.push(0x41);
		push_sleb128(len, &mut body);
		body.extend_from_slice(&WASM_EMIT_SINGLE_TAIL);

		return body;
	}

	body.extend_from_slice(&WASM_EMIT_LOOP_HEAD);
	push_sleb128(repeats, &mut body);
	body.extend_from_slice(&WASM_EMIT_LOOP_ENTER);
	push_sleb128(ptr, &mut body);
	body.push(0x41);
	push_sleb128(len, &mut body);
	body.extend_from_slice(&WASM_EMIT_LOOP_TAIL);

	body
}

#[cfg(feature = "host")]
fn wasm_host_emit_module(ptr: i32, len: i32, repeats: i32) -> Vec<u8> {
	let mut module = WASM_HEADER.to_vec();
	push_wasm_section(&mut module, WASM_SEC_TYPE, &WASM_TYPE_EMIT_AND_RUN);

	let mut imports = vec![0x01];
	push_wasm_name(&mut imports, "env");
	push_wasm_name(&mut imports, "host_emit");
	imports.extend_from_slice(&[0x00, 0x00]);
	push_wasm_section(&mut module, WASM_SEC_IMPORT, &imports);

	push_wasm_section(&mut module, WASM_SEC_FUNCTION, &[0x01, 0x01]);
	push_wasm_section(&mut module, WASM_SEC_MEMORY, &[0x01, 0x00, 0x01]);
	push_wasm_exports(&mut module, 0x01);

	let body = wasm_host_emit_body(ptr, len, repeats);
	push_wasm_code_body(&mut module, &body);

	module
}

#[cfg(feature = "host")]
fn wasm_memory_grow_module(initial_pages: u32, delta_pages: i32) -> Vec<u8> {
	let mut body = vec![0x00, 0x41];
	push_sleb128(delta_pages, &mut body);
	body.extend_from_slice(&WASM_MEMORY_GROW_TAIL);

	wasm_single_func_module(initial_pages, false, &body)
}

#[cfg(feature = "host")]
fn wasm_table_grow_module(delta_elements: i32) -> Vec<u8> {
	let mut body = WASM_TABLE_GROW_HEAD.to_vec();
	push_sleb128(delta_elements, &mut body);
	body.extend_from_slice(&WASM_TABLE_GROW_TAIL);

	wasm_single_func_module(1, true, &body)
}

#[cfg(feature = "host")]
#[test]
fn wasm_infinite_loop_traps_promptly_within_execution_budget() {
	use crate::failure::Code;
	use std::time::{Duration, Instant};

	let ceiling = Duration::from_secs(WASM_LOOP_TRAP_CEILING_SECS);
	let module = wasm_infinite_loop_module();

	// Fuel budget traps `repro_run = loop { br 0 }` deterministically well under 2 s.
	let fuel_start = Instant::now();
	let failure = host::run_wasm_with_limits(&module, WASM_FUEL_TEST_LIMIT, host::WASM_TIMEOUT)
		.expect_err("infinite loop must trap on fuel");
	let fuel_elapsed = fuel_start.elapsed();
	assert_eq!(failure.detail().code, Code::LimitExceeded, "{failure}");
	assert!(failure.detail().message.contains("fuel"), "{failure}");
	assert!(
		fuel_elapsed < ceiling,
		"fuel trap took too long ({fuel_elapsed:?})"
	);

	// Epoch-interruption watchdog traps `loop { br 0 }` under the full production fuel ceiling.
	let deadline = Duration::from_millis(WASM_EPOCH_TEST_MS);
	let deadline_start = Instant::now();
	let failure = host::run_wasm_with_limits(&module, host::MAX_WASM_FUEL, deadline)
		.expect_err("infinite loop must trap on epoch deadline");
	let deadline_elapsed = deadline_start.elapsed();
	assert_eq!(failure.detail().code, Code::LimitExceeded, "{failure}");
	assert!(failure.detail().message.contains("deadline"), "{failure}");
	assert!(
		deadline_elapsed < ceiling,
		"epoch deadline took too long ({deadline_elapsed:?})"
	);

	// Infinite loop inside a Wasm `start` section traps during instantiation too.
	let start_loop = wasm_start_infinite_loop_module();
	let start_begin = Instant::now();
	let failure = host::run_wasm_with_limits(&start_loop, WASM_FUEL_TEST_LIMIT, host::WASM_TIMEOUT)
		.expect_err("start-section infinite loop must trap on fuel");
	assert_eq!(failure.detail().code, Code::LimitExceeded, "{failure}");
	assert!(
		failure.detail().message.contains("instantiation"),
		"{failure}"
	);
	assert!(start_begin.elapsed() < ceiling);
}

#[cfg(feature = "host")]
#[test]
fn wasm_host_emit_rejects_oversized_and_oob_before_allocation() {
	use crate::failure::Code;

	// Attack 1: 2 GiB single emit must fail immediately on MAX_EMIT_BYTES before allocating.
	let huge = wasm_host_emit_module(0, i32::MAX, 1);
	let failure = host::run_wasm(&huge).expect_err("host_emit(0, i32::MAX) must fail");
	assert_eq!(failure.detail().code, Code::LimitExceeded, "{failure}");
	assert!(failure.detail().message.contains("host_emit"), "{failure}");

	// Attack 2: Within 16 MiB cap, but larger than 1-page (64 KiB) linear memory.
	let oob_len = wasm_host_emit_module(0, 2 * WASM_PAGE_BYTES_I32, 1);
	let failure = host::run_wasm(&oob_len).expect_err("oob host_emit length must fail");
	assert_eq!(failure.detail().code, Code::CheckFailed, "{failure}");
	assert!(
		failure.detail().message.contains("linear memory"),
		"{failure}"
	);

	// Attack 3: Pointer + length overflow / out-of-bounds.
	let oob_ptr = wasm_host_emit_module(i32::MAX, 1, 1);
	let failure = host::run_wasm(&oob_ptr).expect_err("overflowing ptr host_emit must fail");
	assert_eq!(failure.detail().code, Code::CheckFailed, "{failure}");

	// Attack 4: Cumulative emit bytes across repeated calls exceeding MAX_EMIT_BYTES (16 MiB).
	let repeats = i32::try_from(host::MAX_EMIT_BYTES / WASM_PAGE_BYTES + 1).expect("fits i32");
	let cumulative = wasm_host_emit_module(0, WASM_PAGE_BYTES_I32, repeats);
	let failure = host::run_wasm(&cumulative).expect_err("cumulative host_emit must fail");
	assert_eq!(failure.detail().code, Code::LimitExceeded, "{failure}");
	assert!(failure.detail().message.contains("host_emit"), "{failure}");
}

#[cfg(feature = "host")]
#[test]
fn wasm_resource_limiter_caps_memory_and_table_growth() {
	use crate::failure::Code;

	let max_pages = i32::try_from(host::MAX_WASM_MEMORY_BYTES / WASM_PAGE_BYTES).expect("fits i32");

	// Runtime memory.grow crossing MAX_WASM_MEMORY_BYTES (1 + max_pages > max_pages).
	let grow_past_cap = wasm_memory_grow_module(1, max_pages);
	let failure = host::run_wasm(&grow_past_cap).expect_err("memory.grow past ceiling must fail");
	assert_eq!(failure.detail().code, Code::LimitExceeded, "{failure}");
	assert!(
		failure.detail().message.contains("linear memory"),
		"{failure}"
	);

	// Runtime memory.grow overflowing 32-bit address space (triggers memory_grow_failed).
	let grow_overflow = wasm_memory_grow_module(1, i32::MAX);
	let failure = host::run_wasm(&grow_overflow).expect_err("overflowing memory.grow must fail");
	assert_eq!(failure.detail().code, Code::LimitExceeded, "{failure}");

	// Initial memory declaration exceeding ceiling fails at instantiation.
	let oversized_pages = u32::try_from(max_pages + 1).expect("fits u32");
	let initial_too_large = wasm_memory_grow_module(oversized_pages, 0);
	let failure =
		host::run_wasm(&initial_too_large).expect_err("oversized initial memory must fail");
	assert_eq!(failure.detail().code, Code::LimitExceeded, "{failure}");

	// Runtime table.grow crossing MAX_WASM_TABLE_ELEMENTS.
	let max_elements = i32::try_from(host::MAX_WASM_TABLE_ELEMENTS).expect("fits i32");
	let table_grow = wasm_table_grow_module(max_elements);
	let failure = host::run_wasm(&table_grow).expect_err("table.grow past ceiling must fail");
	assert_eq!(failure.detail().code, Code::LimitExceeded, "{failure}");
	assert!(failure.detail().message.contains("table"), "{failure}");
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
	assert!(
		reply["wasm32"]["fuelConsumed"]
			.as_u64()
			.is_some_and(|fuel| fuel > 0 && fuel < host::MAX_WASM_FUEL)
	);
	assert_eq!(reply["wasm32"]["fuelLimit"], host::MAX_WASM_FUEL);
	assert_eq!(
		reply["wasm32"]["memoryLimitBytes"],
		host::MAX_WASM_MEMORY_BYTES
	);
	assert_eq!(reply["report"]["meshes"].as_array().map(Vec::len), Some(6));
	assert_eq!(
		reply["report"]["textures"].as_array().map(Vec::len),
		Some(4)
	);

	Ok(())
}
