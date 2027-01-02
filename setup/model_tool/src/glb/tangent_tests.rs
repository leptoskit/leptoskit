use super::*;
use crate::{kernel::Corner, stone};
use glam::{Vec2, Vec4};
use leptoskit_3d::ProceduralMaterial;

struct Vertex {
	position: Vec3,
	uv: Vec2,
	normal: Vec3,
	tangent: Vec4,
}

fn attribute<const N: usize>(bytes: &[u8], offset: usize) -> [f32; N] {
	let (words, _) = bytes[offset..].as_chunks::<4>();
	std::array::from_fn(|index| f32::from_le_bytes(words[index]))
}

fn decode_vertex(bytes: &[u8; STRIDE]) -> Vertex {
	Vertex {
		position: Vec3::from_array(attribute(bytes, 0)),
		uv: Vec2::from_array(attribute(bytes, UV0_OFFSET)),
		normal: Vec3::from_array(attribute(bytes, NORMAL_OFFSET)),
		tangent: Vec4::from_array(attribute(bytes, TANGENT_OFFSET)),
	}
}

fn uv_directions([origin, first, second]: &[Vertex; 3]) -> (Vec3, Vec3) {
	let edge1 = first.position - origin.position;
	let edge2 = second.position - origin.position;
	let uv1 = first.uv - origin.uv;
	let uv2 = second.uv - origin.uv;

	// Keep the determinant's sign because mirrored faces reverse orientation.
	let determinant = uv1.perp_dot(uv2);
	let right = (edge1 * uv2.y - edge2 * uv1.y) / determinant;
	let down = (edge2 * uv1.x - edge1 * uv2.x) / determinant;
	(right.normalize(), down.normalize())
}

fn assert_uv_frame(mesh: &Mesh, min_alignment: f32) {
	let visibility = vec![1.; mesh.points.len()];
	let (data, indices) = vertex_data(mesh, &visibility).expect("few vertices");
	let (vertices, _) = data.as_chunks::<STRIDE>();
	let (triangles, _) = indices.as_chunks::<3>();

	for triangle in triangles {
		let corners = triangle.map(|index| decode_vertex(&vertices[usize::from(index)]));
		let (right, down) = uv_directions(&corners);

		for vertex in corners {
			let tangent = vertex.tangent.truncate();
			let bitangent = vertex.normal.cross(tangent) * vertex.tangent.w;

			// glTF image V increases downwards, but the normal map's +Y points up.
			assert!(tangent.dot(right) > min_alignment, "{triangle:?} U");
			assert!(bitangent.dot(-down) > min_alignment, "{triangle:?} V");
		}
	}
}

#[test]
fn stone_uv_frames() -> Result<()> {
	for (_, segments, sections, _) in crate::LEVELS {
		let mesh = kernel::rings(segments, sections, stone::point)?;
		// Smoothing and skew allow some deviation. Each axis must stay
		// within 45 degrees of its triangle's gradient.
		assert_uv_frame(&mesh, std::f32::consts::FRAC_1_SQRT_2);
	}

	Ok(())
}

fn cube_uvs(triangle: usize) -> [[f32; 2]; 3] {
	// Mirror U on alternate faces so both handednesses are required.
	let face = triangle / 2;
	let [left, right] = if face.is_multiple_of(2) {
		[0., 1.]
	} else {
		[1., 0.]
	};

	if triangle.is_multiple_of(2) {
		[[left, 1.], [right, 1.], [right, 0.]]
	} else {
		[[left, 1.], [right, 0.], [left, 0.]]
	}
}

fn mirrored_cube() -> Result<Mesh> {
	let cube = Asset::box_mesh([1.; 3], ProceduralMaterial::default());
	let triangles = cube.pieces().flat_map(|piece| piece.triangles());
	let mut mesh = Mesh {
		points: vec![],
		normals: vec![],
		faces: vec![],
	};

	for (index, [origin, first, second]) in triangles.enumerate() {
		let normal = (first - origin).cross(second - origin).normalize();
		let start = mesh.points.len();
		let uvs = cube_uvs(index);
		let face = std::array::from_fn(|corner| Corner {
			point: start + corner,
			uv: uvs[corner],
			tangent: [0.; 4],
		});

		mesh.points.extend([origin, first, second]);
		mesh.normals.extend([normal; 3]);
		mesh.faces.push(face);
	}

	bevy_mikktspace::generate_tangents(&mut mesh)?;
	Ok(mesh)
}

#[test]
fn cube_uv_frames() -> Result<()> {
	assert_uv_frame(&mirrored_cube()?, 0.9999);
	Ok(())
}
