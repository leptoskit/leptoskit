//! Portable geometry, seam, tangent-frame, canonical-float, and digest checks.
//! Every check runs identically on native targets and Wasm32 and names the exact
//! defect, location, measured value, and expected value when a surface breaks.
use crate::{
	glb::STRIDE,
	kernel::{Corner, Mesh},
	package,
};
use glam::{Vec2, Vec3};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Minimum UV triangle determinant treated as non-degenerate.
const MIN_UV_DETERMINANT: f32 = 1e-12;
/// Maximum allowed deviation from unit length for corner tangent XYZ vectors.
const MAX_UNIT_ERROR: f32 = 1e-3;
/// Outward-facing area share floor for outward-wound surfaces.
const MIN_OUTWARD_SHARE: f64 = 0.99;
/// Outward-facing area share ceiling for inward-wound surfaces.
const MAX_INWARD_SHARE: f64 = 0.01;

/// A geometry or reproducibility defect caught by verification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SeamDefect {
	/// Two distinct point indices share identical coordinates instead of welding.
	UnweldedSeam,
	/// A closed surface has a directed edge without an opposing twin.
	OpenBoundary,
	/// Two faces cross the same directed edge in the same order.
	TangledEdge,
	/// A corner tangent is non-finite, non-unit, invalidly signed, or misaligned in U.
	InvalidTangent,
	/// A corner bitangent points opposite the texture's vertical axis.
	FlippedTangentHandedness,
	/// Face winding disagrees with the expected outward orientation or signed volume.
	InvertedWinding,
	/// A packed float buffer carries a negative zero or non-finite value.
	UncanonicalZero,
	/// A computed SHA-256 digest differs from the pinned or reference digest.
	DigestMismatch,
}

/// Structured diagnostic returned when a geometry or determinism check rejects input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
	pub defect: SeamDefect,
	pub location: String,
	pub message: String,
	pub measured: String,
	pub expected: String,
}

impl Diagnostic {
	pub fn new(
		defect: SeamDefect,
		location: impl Into<String>,
		message: impl Into<String>,
		measured: impl Into<String>,
		expected: impl Into<String>,
	) -> Self {
		Self {
			defect,
			location: location.into(),
			message: message.into(),
			measured: measured.into(),
			expected: expected.into(),
		}
	}
}

impl fmt::Display for Diagnostic {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			f,
			"{:?} at {}: {} (measured {}, expected {})",
			self.defect, self.location, self.message, self.measured, self.expected
		)
	}
}

impl std::error::Error for Diagnostic {}

/// Checks welded point uniqueness, half-edge manifoldness, and closed-surface boundaries.
pub fn check_mesh_seams(mesh: &Mesh, closed: bool) -> Result<(), Diagnostic> {
	check_welded_points(&mesh.points)?;
	let edges = directed_edges(mesh)?;

	if let Some((&(a, b), &count)) = edges.iter().find(|(_, count)| **count > 1) {
		return Err(Diagnostic::new(
			SeamDefect::TangledEdge,
			format!("edge({a}->{b})"),
			"multiple faces cross the same directed edge in one direction",
			format!("{count} faces"),
			"at most 1 face per directed half-edge",
		));
	}

	if closed {
		let open: Vec<_> = edges
			.keys()
			.copied()
			.filter(|&(a, b)| !edges.contains_key(&(b, a)))
			.collect();

		if let Some(&(a, b)) = open.first() {
			return Err(Diagnostic::new(
				SeamDefect::OpenBoundary,
				format!("edge({a}->{b})"),
				"closed surface has unwelded or open boundary edges",
				format!("{} open edges", open.len()),
				"0 open edges",
			));
		}
	}

	Ok(())
}

fn check_welded_points(points: &[Vec3]) -> Result<(), Diagnostic> {
	let mut seen: FxHashMap<[u32; 3], usize> = FxHashMap::default();
	seen.reserve(points.len());

	for (index, point) in points.iter().enumerate() {
		if !point.is_finite() {
			return Err(Diagnostic::new(
				SeamDefect::UncanonicalZero,
				format!("points[{index}]"),
				"point contains a non-finite coordinate",
				format!("{point:?}"),
				"finite coordinates",
			));
		}

		let key = point.to_array().map(|axis| (axis + 0.).to_bits());

		if let Some(first) = seen.insert(key, index) {
			return Err(Diagnostic::new(
				SeamDefect::UnweldedSeam,
				format!("points[{first}] == points[{index}]"),
				"distinct point indices occupy identical coordinates",
				format!("duplicate at {point:?}"),
				"one welded point index per position",
			));
		}
	}

	Ok(())
}

fn directed_edges(mesh: &Mesh) -> Result<FxHashMap<(usize, usize), usize>, Diagnostic> {
	let mut edges: FxHashMap<(usize, usize), usize> = FxHashMap::default();
	edges.reserve(mesh.faces.len() * 3);

	for (face_index, face) in mesh.faces.iter().enumerate() {
		for corner in face {
			if corner.point >= mesh.points.len() {
				return Err(Diagnostic::new(
					SeamDefect::UnweldedSeam,
					format!("faces[{face_index}]"),
					"corner references a point index past the point table",
					corner.point.to_string(),
					format!("< {}", mesh.points.len()),
				));
			}
		}

		for side in 0..3 {
			let a = face[side].point;
			let b = face[(side + 1) % 3].point;
			*edges.entry((a, b)).or_default() += 1;
		}
	}

	Ok(edges)
}

fn uv_directions(mesh: &Mesh, face: &[Corner; 3]) -> Option<(Vec3, Vec3)> {
	let corners = face.map(|corner| mesh.points[corner.point]);
	let tex_coords = face.map(|corner| Vec2::from_array(corner.uv));
	let edge1 = corners[1] - corners[0];
	let edge2 = corners[2] - corners[0];
	let uv1 = tex_coords[1] - tex_coords[0];
	let uv2 = tex_coords[2] - tex_coords[0];
	let determinant = uv1.perp_dot(uv2);

	if !determinant.is_finite() || determinant.abs() <= MIN_UV_DETERMINANT {
		return None;
	}

	let right = (edge1 * uv2.y - edge2 * uv1.y) / determinant;
	let down = (edge2 * uv1.x - edge1 * uv2.x) / determinant;
	Some((right.normalize(), down.normalize()))
}

fn check_corner_tangent(
	face_index: usize,
	corner_index: usize,
	normal: Vec3,
	tangent_raw: [f32; 4],
	(right, down): (Vec3, Vec3),
	min_alignment: f32,
) -> Result<(), Diagnostic> {
	let location = format!("faces[{face_index}][{corner_index}]");
	let finite = tangent_raw.iter().all(|v| v.is_finite());
	let tangent = Vec3::new(tangent_raw[0], tangent_raw[1], tangent_raw[2]);
	let handedness = tangent_raw[3];

	if !finite || handedness.abs() != 1. || (tangent.length() - 1.).abs() > MAX_UNIT_ERROR {
		return Err(Diagnostic::new(
			SeamDefect::InvalidTangent,
			location,
			"corner tangent is non-finite, non-unit, or has invalid handedness sign",
			format!("{tangent_raw:?}"),
			"unit XYZ with w in {-1, +1}",
		));
	}

	let u_dot = tangent.dot(right);

	if u_dot <= min_alignment {
		return Err(Diagnostic::new(
			SeamDefect::InvalidTangent,
			location,
			"corner tangent disagrees with triangle UV +U gradient",
			format!("dot={u_dot:.4}"),
			format!("> {min_alignment:.4}"),
		));
	}

	let bitangent = normal.cross(tangent) * handedness;
	let v_dot = bitangent.dot(-down);

	if v_dot <= min_alignment {
		return Err(Diagnostic::new(
			SeamDefect::FlippedTangentHandedness,
			location,
			"corner bitangent disagrees with normal-map +Y direction",
			format!("dot={v_dot:.4}, w={handedness}"),
			format!("> {min_alignment:.4}"),
		));
	}

	Ok(())
}

/// Checks every corner's tangent validity and handedness against triangle UV gradients.
pub fn check_tangent_frames(mesh: &Mesh, min_alignment: f32) -> Result<(), Diagnostic> {
	for (face_index, face) in mesh.faces.iter().enumerate() {
		let Some(axes) = uv_directions(mesh, face) else {
			return Err(Diagnostic::new(
				SeamDefect::InvalidTangent,
				format!("faces[{face_index}]"),
				"degenerate UV triangle has no tangent frame",
				"determinant ~ 0",
				"nonzero UV area",
			));
		};

		for (corner_index, corner) in face.iter().enumerate() {
			let normal = mesh.normals[corner.point];
			check_corner_tangent(
				face_index,
				corner_index,
				normal,
				corner.tangent,
				axes,
				min_alignment,
			)?;
		}
	}

	Ok(())
}

/// Checks outward facing share and closed signed volume for consistent row winding.
pub fn check_winding(mesh: &Mesh, closed: bool, expect_outward: bool) -> Result<(), Diagnostic> {
	let triangles: Vec<_> = mesh
		.faces
		.iter()
		.map(|face| face.map(|corner| mesh.points[corner.point]))
		.collect();
	let measured = package::measure_triangles(&triangles, mesh.points.len());
	let ok_share = if expect_outward {
		measured.outward_share >= MIN_OUTWARD_SHARE
	} else {
		measured.outward_share <= MAX_INWARD_SHARE
	};

	if !ok_share {
		return Err(Diagnostic::new(
			SeamDefect::InvertedWinding,
			"surface.outwardShare",
			"surface winding faces the wrong side",
			format!("{:.6}", measured.outward_share),
			if expect_outward {
				format!(">= {MIN_OUTWARD_SHARE}")
			} else {
				format!("<= {MAX_INWARD_SHARE}")
			},
		));
	}

	if closed {
		let Some(volume) = measured.volume_m3 else {
			return Err(Diagnostic::new(
				SeamDefect::OpenBoundary,
				"surface.volumeM3",
				"closed solid has no enclosed volume due to open or tangled edges",
				format!(
					"boundary={}, tangled={}",
					measured.boundary_edges, measured.tangled_edges
				),
				"0 boundary and 0 tangled edges",
			));
		};
		let ok_volume = if expect_outward {
			volume > 0.
		} else {
			volume < 0.
		};

		if !ok_volume {
			return Err(Diagnostic::new(
				SeamDefect::InvertedWinding,
				"surface.volumeM3",
				"closed solid has inverted signed volume",
				format!("{volume:.9}"),
				if expect_outward { "> 0" } else { "< 0" },
			));
		}
	}

	Ok(())
}

/// Rejects negative zero (`-0.0`) or non-finite floats in packed vertex buffers.
pub fn check_canonical_floats(vertex_bytes: &[u8]) -> Result<(), Diagnostic> {
	if !vertex_bytes.len().is_multiple_of(STRIDE) {
		return Err(Diagnostic::new(
			SeamDefect::UncanonicalZero,
			"vertices.bytes",
			"vertex buffer length is not a multiple of vertex stride",
			vertex_bytes.len().to_string(),
			format!("multiple of {STRIDE}"),
		));
	}

	let neg_zero = (-0.0_f32).to_bits();

	for (vertex, chunk) in vertex_bytes.as_chunks::<STRIDE>().0.iter().enumerate() {
		for (field, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
			let bits = u32::from_le_bytes(*word);
			let value = f32::from_bits(bits);

			if !value.is_finite() || bits == neg_zero {
				return Err(Diagnostic::new(
					SeamDefect::UncanonicalZero,
					format!("vertices[{vertex}].field[{field}]"),
					"packed float is non-finite or uncanonical negative zero",
					format!("0x{bits:08x} ({value})"),
					"finite float with +0.0 canonical zero",
				));
			}
		}
	}

	Ok(())
}

/// Compares a stage's SHA-256 digest against its reference or pinned value.
pub fn check_digest(stage: &str, expected: &str, actual: &str) -> Result<(), Diagnostic> {
	if expected == actual {
		return Ok(());
	}

	Err(Diagnostic::new(
		SeamDefect::DigestMismatch,
		stage,
		"SHA-256 digest drifted from pinned/reference value",
		actual,
		expected,
	))
}
