//! Cross-architecture and Wasm32 reproducibility suite for the portable kernel.
//!
//! Evaluates the committed beach-stone and house-wall recipes alongside the two
//! extra pinned shapes (`spindle` and `shell`) and the fit and warp of the clay portrait, hashes every intermediate stage
//! (inputs, positions, normals, `MikkTSpace` tangents, QBVH visibility ramps,
//! packed buffers, GLBs, per-mip RGBA levels, combined mips, and direct BC5/BC7
//! KTX2 files), and verifies pins and target parity.
#[cfg(feature = "host")]
pub mod host;
#[cfg(test)]
mod tests;

use crate::{
	basis::Basis,
	digest::sha256,
	fit, glb, kernel,
	package::{Buffers, Surface},
	pins,
	recipe::{Bound, Encoding, Op, Recipe, Resolved, Shape, Source, Texture},
	sitter::{self, Sitter},
	stone,
	strict::Fault,
	texture::Map,
	trace::Traces,
	verify::{self, Diagnostic, SeamDefect},
	warp,
};
use anyhow::{Context, Result, anyhow, ensure};
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const STONE_RECIPE: &str = include_str!("../recipes/beach_stone/recipe.json");
pub const STONE_LOCK: &str = include_str!("../recipes/beach_stone/inputs.lock.json");
pub const WALL_RECIPE: &str = include_str!("../recipes/house_wall/recipe.json");
pub const PORTRAIT_RECIPE: &str = include_str!("../recipes/clay_portrait/recipe.json");

/// Closed lathe with poles at both ends (pinned in `pins.rs`).
pub const SPINDLE_RECIPE: &str = r#"{"version": 1, "steps": [
	{"id": "body", "op": "revolve", "uv": {"origin": [0, 0], "size": [1, 1]}, "profile": {
		"curve": "rows", "levels": [{"segments": 5, "rows": [
			{"radiusM": 0, "heightM": 0, "v": 0}, {"radiusM": 0.3, "heightM": 0.2, "v": 0.4},
			{"radiusM": 0.2, "heightM": 0.7, "v": 0.8}, {"radiusM": 0, "heightM": 1, "v": 1}]}]}},
	{"id": "paint", "op": "material", "name": "paint", "roughness": 0.5}],
	"outputs": [{"file": "spindle.glb", "nodes": [
		{"name": "spindle", "mesh": "body", "material": "paint"}]}]}"#;

/// Open arc of a superellipse (pinned in `pins.rs`).
pub const SHELL_RECIPE: &str = r#"{"version": 1, "steps": [
	{"id": "body", "op": "revolve", "uv": {"origin": [0.1, 0.1], "size": [0.5, 0.8]},
		"arcDeg": {"start": 20, "sweep": 200}, "profile": {
		"curve": "superellipse", "wear": 0.7, "taper": 0.2, "halfSizeM": [0.5, 0.25, 0.4],
		"lobes": [{"amplitude": 0.05, "waves": 4, "wave": "sin"}],
		"levels": [{"segments": 6, "sections": 4}]}},
	{"id": "paint", "op": "material", "name": "paint", "roughness": 0.5}],
	"outputs": [{"file": "shell.glb", "nodes": [
		{"name": "shell", "mesh": "body", "material": "paint"}]}]}"#;

const FIXTURES: [(&str, &str, f32); 4] = [
	("beach_stone", STONE_RECIPE, std::f32::consts::FRAC_1_SQRT_2),
	("house_wall", WALL_RECIPE, std::f32::consts::FRAC_1_SQRT_2),
	("spindle", SPINDLE_RECIPE, 0.25),
	("shell", SHELL_RECIPE, 0.25),
];

/// Digest of one procedurally generated input image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputDigest {
	pub name: String,
	pub file: String,
	pub sha256: String,
	pub bytes: usize,
	pub width: usize,
	pub height: usize,
}

/// Stage-by-stage digests and topology counts for one evaluated mesh level.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshDigest {
	pub fixture: String,
	pub step: String,
	pub level: usize,
	pub file: String,
	pub points: usize,
	pub triangles: usize,
	pub vertices: usize,
	pub boundary_edges: usize,
	pub tangled_edges: usize,
	pub positions_sha256: String,
	pub normals_sha256: String,
	pub tangents_sha256: String,
	pub visibility_sha256: String,
	pub buffers_sha256: String,
	pub glb_sha256: String,
	pub glb_bytes: usize,
}

/// Per-mip and encoded KTX2 digests for one texture step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextureDigest {
	pub fixture: String,
	pub step: String,
	pub file: String,
	pub width: usize,
	pub height: usize,
	pub mip_level_sha256s: Vec<String>,
	pub all_mips_sha256: String,
	pub ktx2_sha256: String,
	pub ktx2_bytes: usize,
}

/// What the fit and the warp of one recipe found, and the files they started from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SolveDigest {
	pub fixture: String,
	pub step: String,
	pub points: usize,
	pub basis_sha256: String,
	pub traces_sha256: String,
	/// The numbers and the report, as the store keeps them.
	pub found_sha256: String,
	pub buffers_sha256: String,
}

/// Digest of the slice-1 fixed beach-stone export path (`kernel::rings` + `glb::encode`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixedStoneDigest {
	pub file: String,
	pub glb_sha256: String,
	pub glb_bytes: usize,
}

/// Ordered digests matching `pins::{REVOLVE, TEXTURE, DIRECT, GLB}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinSummary {
	pub revolve: Vec<String>,
	pub fit: Vec<String>,
	pub warp: Vec<String>,
	pub texture: Vec<String>,
	pub direct: Vec<String>,
	pub glb: Vec<String>,
}

/// Complete deterministic digest report produced by both Native and Wasm32.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteReport {
	pub inputs: Vec<InputDigest>,
	pub meshes: Vec<MeshDigest>,
	pub textures: Vec<TextureDigest>,
	pub solves: Vec<SolveDigest>,
	pub fixed_stone: Vec<FixedStoneDigest>,
	pub pins: PinSummary,
}

#[derive(Deserialize)]
struct LockDoc {
	inputs: BTreeMap<String, LockEntry>,
}

#[derive(Deserialize)]
struct LockEntry {
	file: String,
	sha256: String,
	width: usize,
	height: usize,
}

fn canonical_f32_sha256(values: impl Iterator<Item = f32>) -> String {
	let mut bytes = Vec::new();

	for value in values {
		let canonical = value + 0.;
		bytes.extend(canonical.to_le_bytes());
	}

	sha256(&bytes)
}

fn map_of(encoding: Encoding) -> Map {
	match encoding {
		Encoding::Colour => Map::Colour,
		Encoding::Normal => Map::Normal,
		Encoding::Data => Map::Visibility,
	}
}

fn surface_of<'a>(part: &Resolved<'a>) -> Surface<'a> {
	let file = |bound: Option<Bound<'a>>| bound.map(|bound| bound.texture.file.as_str());
	Surface {
		name: &part.material.name,
		roughness: part.material.roughness,
		colour_factor: part.material.colour_factor,
		colour: file(part.maps.colour),
		normal: file(part.maps.normal),
		visibility: file(part.maps.visibility),
	}
}

type PixelMap = BTreeMap<String, (Vec<[u8; 3]>, [usize; 2])>;

fn evaluate_inputs() -> Result<(Vec<InputDigest>, PixelMap)> {
	let lock: LockDoc = serde_json::from_str(STONE_LOCK).context("parse beach_stone lock")?;
	let [colour, normal] = stone::maps(stone::DEFAULT_SEED);
	let size = [stone::WIDTH, stone::HEIGHT];
	let mut digests = Vec::new();
	let mut pixels_by_name = BTreeMap::new();

	for (name, pixels) in [("pigmentColour", colour), ("pigmentNormal", normal)] {
		let entry = lock
			.inputs
			.get(name)
			.with_context(|| format!("missing `{name}` in lock"))?;
		let bytes = pixels.as_flattened();
		let found = sha256(bytes);
		ensure!(
			found == entry.sha256 && entry.width == size[0] && entry.height == size[1],
			"generated `{name}` ({found}) does not match lock ({})",
			entry.sha256
		);
		digests.push(InputDigest {
			name: name.to_owned(),
			file: entry.file.clone(),
			sha256: found,
			bytes: bytes.len(),
			width: size[0],
			height: size[1],
		});
		pixels_by_name.insert(name.to_owned(), (pixels, size));
	}

	Ok((digests, pixels_by_name))
}

fn evaluate_mesh(fixture: &str, part: &Resolved<'_>, min_alignment: f32) -> Result<MeshDigest> {
	let shape = part.shape.revolve().context("a revolved fixture")?;
	let mesh = shape.build(part.node.level).map_err(|flaw| {
		anyhow!(
			"{fixture} {}[{}]: {flaw:?}",
			part.node.mesh,
			part.node.level
		)
	})?;
	let closed = shape.arc_deg.is_none();
	verify::check_mesh_seams(&mesh, closed)?;
	verify::check_tangent_frames(&mesh, min_alignment)?;
	verify::check_winding(&mesh, closed, true)?;
	let visibility = kernel::visibility(&mesh);
	let buffers = Buffers::from_visibility(&mesh, &visibility);
	verify::check_canonical_floats(buffers.vertices())?;
	let glb_bytes = buffers.glb(&part.node.name, &surface_of(part));
	let triangles: Vec<_> = mesh
		.faces
		.iter()
		.map(|face| face.map(|corner| mesh.points[corner.point]))
		.collect();
	let measured =
		crate::package::measure_triangles(&triangles, buffers.vertices().len() / glb::STRIDE);

	Ok(MeshDigest {
		fixture: fixture.to_owned(),
		step: part.node.mesh.clone(),
		level: part.node.level,
		file: part.output.file.clone(),
		points: mesh.points.len(),
		triangles: mesh.faces.len(),
		vertices: measured.vertices,
		boundary_edges: measured.boundary_edges,
		tangled_edges: measured.tangled_edges,
		positions_sha256: canonical_f32_sha256(mesh.points.iter().flat_map(glam::Vec3::to_array)),
		normals_sha256: canonical_f32_sha256(mesh.normals.iter().flat_map(glam::Vec3::to_array)),
		tangents_sha256: canonical_f32_sha256(
			mesh.faces
				.iter()
				.flatten()
				.flat_map(|corner| corner.tangent),
		),
		visibility_sha256: canonical_f32_sha256(visibility.into_iter()),
		buffers_sha256: sha256(&buffers.to_bytes()),
		glb_sha256: sha256(&glb_bytes),
		glb_bytes: glb_bytes.len(),
	})
}

fn evaluate_texture(
	fixture: &str,
	step_id: &str,
	texture: &Texture,
	inputs: &PixelMap,
	ramp: &[[u8; 3]],
) -> Result<TextureDigest> {
	let (pixels, size) = match &texture.source {
		Source::Input { name } => {
			let (pixels, size) = inputs
				.get(name)
				.with_context(|| format!("missing input `{name}`"))?;
			(pixels.as_slice(), *size)
		}
		Source::VisibilityRamp {} => (ramp, [kernel::RAMP_WIDTH; 2]),
	};
	let map = map_of(texture.encoding);
	let levels = map.levels(pixels, size);
	let mip_level_sha256s: Vec<_> = levels
		.iter()
		.map(|level| sha256(level.pixels.as_flattened()))
		.collect();
	let all_bytes: Vec<u8> = levels
		.iter()
		.flat_map(|level| level.pixels.as_flattened())
		.copied()
		.collect();
	let encoded = map.direct(pixels, size)?;

	Ok(TextureDigest {
		fixture: fixture.to_owned(),
		step: step_id.to_owned(),
		file: texture.file.clone(),
		width: size[0],
		height: size[1],
		mip_level_sha256s,
		all_mips_sha256: sha256(&all_bytes),
		ktx2_sha256: sha256(&encoded),
		ktx2_bytes: encoded.len(),
	})
}

fn evaluate_fixed_stone() -> Result<Vec<FixedStoneDigest>> {
	let mut out = Vec::new();

	for (file, segments, sections, _) in stone::LEVELS {
		let mesh = kernel::rings(segments, sections, stone::point)?;
		verify::check_mesh_seams(&mesh, true)?;
		verify::check_tangent_frames(&mesh, std::f32::consts::FRAC_1_SQRT_2)?;
		verify::check_winding(&mesh, true, true)?;
		let bytes = glb::encode(&mesh);
		out.push(FixedStoneDigest {
			file: file.to_owned(),
			glb_sha256: sha256(&bytes),
			glb_bytes: bytes.len(),
		});
	}

	Ok(out)
}

// The committed recipe on the small lattice: what it does to the large one takes ten times
// as long and shows nothing more.
fn evaluate_solves() -> Result<Vec<SolveDigest>> {
	let refused = |failure: crate::failure::Failure| anyhow!("clay_portrait: {failure}");
	let recipe = Recipe::parse(PORTRAIT_RECIPE).map_err(refused)?;
	let sitter = Sitter::of(sitter::SMALL)?;
	let [(_, basis_bytes), (_, traces_bytes)] = sitter.files();
	let read = |fault: Fault| anyhow!("{}: {}", fault.path, fault.message);
	let basis = Basis::read(&basis_bytes).map_err(read)?;
	let traces = Traces::read(&traces_bytes).map_err(read)?;
	let digest = |step: &str, found: &[u8], points: &[DVec3]| -> Result<SolveDigest> {
		let buffers = basis.pack(points).map_err(|why| anyhow!("{step}: {why}"))?;
		Ok(SolveDigest {
			fixture: "clay_portrait".to_owned(),
			step: step.to_owned(),
			points: points.len(),
			basis_sha256: sha256(&basis_bytes),
			traces_sha256: sha256(&traces_bytes),
			found_sha256: sha256(found),
			buffers_sha256: sha256(&buffers.to_bytes()),
		})
	};
	let mut out = Vec::new();

	for (index, step) in recipe.steps.iter().enumerate() {
		let Some(Shape::Solved(solve)) = recipe.shape(index).map_err(refused)? else {
			continue;
		};
		let solved = fit::solve(&basis, &traces, solve.fit).map_err(refused)?;

		let (points, found) = if let Some(warp) = solve.warp {
			let (points, warped) =
				warp::apply(&basis, &traces, solve.fit, warp, &solved).map_err(refused)?;
			(points, serde_json::to_vec(&warped)?)
		} else {
			(basis.shape(&solved.amounts), serde_json::to_vec(&solved)?)
		};
		out.push(digest(&step.id, &found, &points)?);
	}

	Ok(out)
}

/// Evaluates all pinned fixtures purely on CPU without touching the filesystem.
pub fn evaluate_suite() -> Result<SuiteReport> {
	let (inputs, pixels_by_name) = evaluate_inputs()?;
	let ramp = crate::texture::visibility_ramp();
	let mut meshes = Vec::new();
	let mut textures = Vec::new();

	for (name, text, min_alignment) in FIXTURES {
		let recipe = Recipe::parse(text).map_err(|failure| anyhow!("{name}: {failure}"))?;

		for part in recipe
			.resolve()
			.map_err(|failure| anyhow!("{name}: {failure}"))?
		{
			meshes.push(evaluate_mesh(name, &part, min_alignment)?);
		}

		for step in &recipe.steps {
			if let Op::Texture(texture) = &step.op {
				textures.push(evaluate_texture(
					name,
					&step.id,
					texture,
					&pixels_by_name,
					&ramp,
				)?);
			}
		}
	}

	let fixed_stone = evaluate_fixed_stone()?;
	let solves = evaluate_solves()?;
	let pinned = |index: usize| {
		let solve: &SolveDigest = &solves[index];
		vec![solve.found_sha256.clone(), solve.buffers_sha256.clone()]
	};
	let pins = PinSummary {
		revolve: meshes.iter().map(|m| m.buffers_sha256.clone()).collect(),
		fit: pinned(0),
		warp: pinned(1),
		texture: textures.iter().map(|t| t.all_mips_sha256.clone()).collect(),
		direct: textures.iter().map(|t| t.ktx2_sha256.clone()).collect(),
		glb: meshes.iter().map(|m| m.glb_sha256.clone()).collect(),
	};

	Ok(SuiteReport {
		inputs,
		meshes,
		textures,
		solves,
		fixed_stone,
		pins,
	})
}

fn check_pin_list(
	name: &str,
	expected: &[&str],
	actual: &[String],
	diagnostics: &mut Vec<Diagnostic>,
) {
	if expected.len() != actual.len() {
		diagnostics.push(Diagnostic::new(
			SeamDefect::DigestMismatch,
			format!("pins::{name}"),
			"pin count differs from evaluated fixtures",
			actual.len().to_string(),
			expected.len().to_string(),
		));
		return;
	}

	for (index, (&want, got)) in expected.iter().zip(actual).enumerate() {
		if let Err(diag) = verify::check_digest(&format!("pins::{name}[{index}]"), want, got) {
			diagnostics.push(diag);
		}
	}
}

/// Verifies every pin in `pins.rs` against an evaluated report.
pub fn verify_pins(report: &SuiteReport) -> std::result::Result<(), Vec<Diagnostic>> {
	let mut diagnostics = Vec::new();
	check_pin_list(
		"REVOLVE",
		pins::REVOLVE.digests,
		&report.pins.revolve,
		&mut diagnostics,
	);
	check_pin_list("FIT", pins::FIT.digests, &report.pins.fit, &mut diagnostics);
	check_pin_list(
		"WARP",
		pins::WARP.digests,
		&report.pins.warp,
		&mut diagnostics,
	);
	check_pin_list(
		"TEXTURE",
		pins::TEXTURE.digests,
		&report.pins.texture,
		&mut diagnostics,
	);
	check_pin_list(
		"DIRECT",
		pins::DIRECT.digests,
		&report.pins.direct,
		&mut diagnostics,
	);
	check_pin_list("GLB", pins::GLB.digests, &report.pins.glb, &mut diagnostics);

	// Fixed slice-1 export must also match the beach_stone recipe outputs byte for byte.
	for (fixed, mesh) in report.fixed_stone.iter().zip(&report.meshes) {
		if let Err(diag) = verify::check_digest(
			&format!("fixed_stone.{}", fixed.file),
			&mesh.glb_sha256,
			&fixed.glb_sha256,
		) {
			diagnostics.push(diag);
		}
	}

	if diagnostics.is_empty() {
		Ok(())
	} else {
		Err(diagnostics)
	}
}

fn compare_mesh(label: &str, a: &MeshDigest, b: &MeshDigest, out: &mut Vec<Diagnostic>) {
	let prefix = format!("{label}.{}.{}", a.fixture, a.file);

	for (stage, expected, actual) in [
		("positions", &a.positions_sha256, &b.positions_sha256),
		("normals", &a.normals_sha256, &b.normals_sha256),
		("tangents", &a.tangents_sha256, &b.tangents_sha256),
		("visibility", &a.visibility_sha256, &b.visibility_sha256),
		("buffers", &a.buffers_sha256, &b.buffers_sha256),
		("glb", &a.glb_sha256, &b.glb_sha256),
	] {
		if let Err(diag) = verify::check_digest(&format!("{prefix}.{stage}"), expected, actual) {
			out.push(diag);
		}
	}
}

fn compare_texture(label: &str, a: &TextureDigest, b: &TextureDigest, out: &mut Vec<Diagnostic>) {
	let prefix = format!("{label}.{}.{}", a.fixture, a.file);

	for (mip, (expected, actual)) in a
		.mip_level_sha256s
		.iter()
		.zip(&b.mip_level_sha256s)
		.enumerate()
	{
		if let Err(diag) = verify::check_digest(&format!("{prefix}.mip[{mip}]"), expected, actual) {
			out.push(diag);
		}
	}

	for (stage, expected, actual) in [
		("allMips", &a.all_mips_sha256, &b.all_mips_sha256),
		("ktx2", &a.ktx2_sha256, &b.ktx2_sha256),
	] {
		if let Err(diag) = verify::check_digest(&format!("{prefix}.{stage}"), expected, actual) {
			out.push(diag);
		}
	}
}

fn compare_solve(label: &str, a: &SolveDigest, b: &SolveDigest, out: &mut Vec<Diagnostic>) {
	let prefix = format!("{label}.{}.{}", a.fixture, a.step);

	for (stage, expected, actual) in [
		("basis", &a.basis_sha256, &b.basis_sha256),
		("traces", &a.traces_sha256, &b.traces_sha256),
		("found", &a.found_sha256, &b.found_sha256),
		("buffers", &a.buffers_sha256, &b.buffers_sha256),
	] {
		if let Err(diag) = verify::check_digest(&format!("{prefix}.{stage}"), expected, actual) {
			out.push(diag);
		}
	}
}

/// Compares two reports stage-by-stage and returns every digest divergence with context.
pub fn compare_reports(
	reference: &SuiteReport,
	candidate: &SuiteReport,
	label: &str,
) -> std::result::Result<(), Vec<Diagnostic>> {
	let mut diagnostics = Vec::new();

	for (a, b) in reference.inputs.iter().zip(&candidate.inputs) {
		if let Err(diag) =
			verify::check_digest(&format!("{label}.input.{}", a.name), &a.sha256, &b.sha256)
		{
			diagnostics.push(diag);
		}
	}

	for (a, b) in reference.meshes.iter().zip(&candidate.meshes) {
		compare_mesh(label, a, b, &mut diagnostics);
	}

	for (a, b) in reference.textures.iter().zip(&candidate.textures) {
		compare_texture(label, a, b, &mut diagnostics);
	}

	for (a, b) in reference.solves.iter().zip(&candidate.solves) {
		compare_solve(label, a, b, &mut diagnostics);
	}

	for (a, b) in reference.fixed_stone.iter().zip(&candidate.fixed_stone) {
		if let Err(diag) = verify::check_digest(
			&format!("{label}.fixedStone.{}", a.file),
			&a.glb_sha256,
			&b.glb_sha256,
		) {
			diagnostics.push(diag);
		}
	}

	if diagnostics.is_empty() && reference != candidate {
		diagnostics.push(Diagnostic::new(
			SeamDefect::DigestMismatch,
			label,
			"reports differ in metadata or fixture counts",
			format!(
				"{} meshes, {} textures",
				candidate.meshes.len(),
				candidate.textures.len()
			),
			format!(
				"{} meshes, {} textures",
				reference.meshes.len(),
				reference.textures.len()
			),
		));
	}

	if diagnostics.is_empty() {
		Ok(())
	} else {
		Err(diagnostics)
	}
}
