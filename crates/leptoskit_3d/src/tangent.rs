//! MikkTSpace-compatible orthogonalized vertex tangent generation and
//! compact `Snorm8x4` packing for tangent-space normal mapping and
//! anisotropic PBR shading.

use glam::Vec2;
use glam::Vec3;
use glam::Vec4;

/// Packs a unit tangent vector `xyz` and bitangent handedness `w` (`±1.0`)
/// into four signed normalized bytes (`wgpu::VertexFormat::Snorm8x4`).
#[must_use]
pub(crate) fn pack_tangent(tangent: Vec4) -> [i8; 4] {
	let dir = Vec3::new(tangent.x, tangent.y, tangent.z);
	let unit = if dir.is_finite() {
		dir.try_normalize().unwrap_or(Vec3::X)
	} else {
		Vec3::X
	};
	let sign = if tangent.w < 0.0 { -127_i8 } else { 127_i8 };
	[
		(unit.x.clamp(-1.0, 1.0) * 127.0).round() as i8,
		(unit.y.clamp(-1.0, 1.0) * 127.0).round() as i8,
		(unit.z.clamp(-1.0, 1.0) * 127.0).round() as i8,
		sign,
	]
}

/// Unpacks a `Snorm8x4` packed tangent back into a normalized `Vec4` (`w ∈ {-1, +1}`).
#[must_use]
#[cfg(test)]
pub(crate) fn unpack_tangent(packed: [i8; 4]) -> Vec4 {
	let x = f32::from(packed[0]) / 127.0;
	let y = f32::from(packed[1]) / 127.0;
	let z = f32::from(packed[2]) / 127.0;
	let w = if packed[3] < 0 { -1.0 } else { 1.0 };
	let dir = Vec3::new(x, y, z).try_normalize().unwrap_or(Vec3::X);
	Vec4::new(dir.x, dir.y, dir.z, w)
}

/// Deterministic fallback tangent perpendicular to `normal` (Frisvad basis)
/// used whenever a vertex's UVs are missing or degenerate.
#[must_use]
pub(crate) fn fallback_tangent(normal: Vec3) -> Vec3 {
	let n = normal.try_normalize().unwrap_or(Vec3::Y);
	let ref_axis = if n.z.abs() < 0.999 { Vec3::Z } else { Vec3::X };
	n.cross(ref_axis).try_normalize().unwrap_or(Vec3::X)
}

/// Generates area- and angle-weighted MikkTSpace-compatible vertex tangents
/// (`xyz` unit tangent + `w` bitangent handedness `±1.0`), packed as `Snorm8x4`.
///
/// Matches glTF 2.0's `TANGENT` convention: `B = cross(N, T.xyz) * T.w`. `B`
/// points up the image, as a normal map's green does. Texture coordinates run
/// down it.
#[must_use]
pub(crate) fn generate_tangents(
	positions: &[Vec3],
	normals: &[Vec3],
	uvs: &[Vec2],
	indices: &[u32],
) -> Vec<[i8; 4]> {
	let count = positions.len();
	let mut tan1 = vec![Vec3::ZERO; count];
	let mut tan2 = vec![Vec3::ZERO; count];

	for tri in indices.as_chunks::<3>().0 {
		let [i0, i1, i2] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];

		if i0 >= count || i1 >= count || i2 >= count {
			continue;
		}

		let p0 = positions[i0];
		let p1 = positions[i1];
		let p2 = positions[i2];
		let w0 = uvs[i0];
		let w1 = uvs[i1];

		let w2 = uvs[i2];

		let e1 = p1 - p0;
		let e2 = p2 - p0;
		let du1 = w1.x - w0.x;
		let dv1 = w1.y - w0.y;
		let du2 = w2.x - w0.x;
		let dv2 = w2.y - w0.y;

		let det = du1 * dv2 - du2 * dv1;

		if !det.is_finite() || det.abs() < 1.0e-12 {
			continue;
		}

		let inv_det = 1.0 / det;
		let sdir = (e1 * dv2 - e2 * dv1) * inv_det;
		let tdir = (e2 * du1 - e1 * du2) * inv_det;

		if !(sdir.is_finite() && tdir.is_finite()) {
			continue;
		}

		// Weight by triangle area (|e1 × e2|) and vertex interior angle so
		// skinny sliver triangles cannot dominate smooth tangent seams.
		let area_w = e1.cross(e2).length().max(1.0e-8);
		let edges = [(i0, e1, e2), (i1, p2 - p1, p0 - p1), (i2, p0 - p2, p1 - p2)];

		for (vi, a, b) in edges {
			let denom = (a.length() * b.length()).max(1.0e-12);
			let angle = (a.dot(b) / denom).clamp(-1.0, 1.0).acos();
			let weight = area_w * angle.max(1.0e-4);
			tan1[vi] += sdir * weight;
			tan2[vi] += tdir * weight;
		}
	}

	let mut out = Vec::with_capacity(count);

	for i in 0..count {
		let n = normals[i].try_normalize().unwrap_or(Vec3::Y);
		let t = tan1[i];
		let ortho = t - n * n.dot(t);

		if let Some(unit_t) = ortho.try_normalize() {
			let up_the_image = -tan2[i];
			let handedness = if n.cross(unit_t).dot(up_the_image) < 0.0 {
				-1.0
			} else {
				1.0
			};

			out.push(pack_tangent(Vec4::new(
				unit_t.x, unit_t.y, unit_t.z, handedness,
			)));
		} else {
			let fb = fallback_tangent(n);
			out.push(pack_tangent(Vec4::new(fb.x, fb.y, fb.z, 1.0)));
		}
	}

	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn generates_orthogonal_tangents_and_flips_handedness_for_mirrored_uvs() {
		let positions = [
			Vec3::new(0.0, 0.0, 0.0),
			Vec3::new(1.0, 0.0, 0.0),
			Vec3::new(1.0, 1.0, 0.0),
			Vec3::new(0.0, 1.0, 0.0),
		];
		let normals = [Vec3::Z; 4];
		// The image stands upright on the square, so its first row is at the top.
		let uvs_standard = [
			Vec2::new(0.0, 1.0),
			Vec2::new(1.0, 1.0),
			Vec2::new(1.0, 0.0),
			Vec2::new(0.0, 0.0),
		];
		let uvs_mirrored = [
			Vec2::new(1.0, 1.0),
			Vec2::new(0.0, 1.0),
			Vec2::new(0.0, 0.0),
			Vec2::new(1.0, 0.0),
		];
		let indices = [0, 1, 2, 0, 2, 3];

		let std_t = generate_tangents(&positions, &normals, &uvs_standard, &indices);
		let mir_t = generate_tangents(&positions, &normals, &uvs_mirrored, &indices);

		for (s, m) in std_t.iter().zip(&mir_t) {
			let sv = unpack_tangent(*s);
			let mv = unpack_tangent(*m);
			assert!(sv.truncate().dot(Vec3::Z).abs() < 0.02);
			assert!((sv.x - 1.0).abs() < 0.02);
			assert!(sv.w > 0.0);
			assert!((mv.x + 1.0).abs() < 0.02);
			assert!(mv.w < 0.0);
		}
	}

	#[test]
	fn handles_degenerate_uvs_without_nans() {
		let positions = [Vec3::ZERO, Vec3::X, Vec3::Y];
		let normals = [Vec3::Z; 3];
		let uvs = [Vec2::ZERO; 3];
		let indices = [0, 1, 2];
		let tangents = generate_tangents(&positions, &normals, &uvs, &indices);

		for t in tangents {
			let v = unpack_tangent(t);
			assert!(v.is_finite());

			assert!((v.truncate().length() - 1.0).abs() < 0.02);
			assert!(v.truncate().dot(Vec3::Z).abs() < 0.02);
		}
	}
}
