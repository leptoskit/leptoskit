use leptoskit_3d::Asset;
use leptoskit_3d::ProceduralMaterial;

use super::*;
use crate::collider_index::Sweep;

/// A mesh of these triangles.
pub(super) fn mesh_of(triangles: impl IntoIterator<Item = [Vec3; 3]>) -> TriangleMesh {
	let mut weld = Weld::default();
	let material = weld.material("clay");

	for corners in triangles {
		weld.add(corners, material);
	}

	weld.finish().unwrap()
}

/// Thirty metres of hills, `count` squares to each side.
pub(super) fn hills(count: usize) -> TriangleMesh {
	let corner = |x: usize, z: usize| {
		let [x, z] = [x, z].map(|at| at as f32 / count as f32 * 30.0 - 15.0);
		Vec3::new(x, (x * 0.7).sin() * 0.5 + (z * 1.3 + x).sin() * 0.3, z)
	};
	let squares = (0..count).flat_map(|x| (0..count).map(move |z| (x, z)));

	mesh_of(squares.flat_map(|(x, z)| {
		let [a, b] = [corner(x, z), corner(x, z + 1)];
		let [c, d] = [corner(x + 1, z + 1), corner(x + 1, z)];
		[[a, b, c], [a, c, d]]
	}))
}

/// A clay box in a wooden ball.
fn box_and_ball() -> [Asset; 2] {
	let [clay, wood] = ["clay", "wood"].map(|name| ProceduralMaterial::new().named(name));

	[
		Asset::box_mesh([2.0; 3], clay),
		Asset::sphere(4.0, 16, 8, wood),
	]
}

#[test]
fn takes_the_pieces_it_is_given() {
	let models = box_and_ball();
	let pieces = || models.iter().flat_map(Asset::pieces);
	let both = TriangleMesh::new(pieces()).unwrap();
	assert_eq!(both.materials().collect::<Vec<_>>(), ["clay", "wood"]);
	assert_eq!(both.corners(), [Vec3::splat(-4.0), Vec3::splat(4.0)]);

	for triangle in 0..both.triangle_count() as u32 {
		let corners = both.triangle(triangle).unwrap();
		let is_box = corners.iter().all(|corner| corner.length() < 2.0);
		let material = if is_box { "clay" } else { "wood" };
		assert_eq!(both.material(triangle), Some(material));
	}

	let outside = both.triangle_count() as u32;
	assert_eq!(
		(both.triangle(outside), both.material(outside)),
		(None, None)
	);

	let clay = TriangleMesh::new(pieces().filter(|piece| piece.material() == "clay")).unwrap();
	assert_eq!(clay.triangle_count(), 12);
	assert_eq!(clay.points.len(), 8, "a corner is one point");
	assert_eq!(clay.corners(), [Vec3::NEG_ONE, Vec3::ONE]);

	let ball = TriangleMesh::new(pieces().filter(|piece| piece.node() == "sphere")).unwrap();
	// Half of the squares at its poles are only a line.
	assert_eq!(ball.triangle_count(), 16 * 8 * 2 - 32);
	let none = TriangleMesh::new(pieces().filter(|piece| piece.node() == "cube"));
	assert_eq!(none, Err(TriangleMeshError::Empty));

	let [zero, minus] = [0.0, -0.0].map(|zero| Vec3::new(zero, 0.0, zero));
	let pair = mesh_of([[zero, Vec3::X, Vec3::Y], [minus, Vec3::Y, Vec3::Z]]);
	assert_eq!(pair.points.len(), 4, "zero has two signs, but is one place");
}

#[test]
fn is_the_same_from_bytes() {
	let models = box_and_ball();
	let mesh = TriangleMesh::new(models.iter().flat_map(Asset::pieces)).unwrap();
	let bytes = mesh.to_bytes();
	assert_eq!(TriangleMesh::from_bytes(&bytes).unwrap(), mesh);
	// It takes hardly more room than in memory.
	assert!((mesh.size()..mesh.size() + 64).contains(&bytes.len()));

	let mut newer = bytes.clone();
	newer[4] = 9;
	let error = TriangleMesh::from_bytes(&newer).unwrap_err();
	assert_eq!(error, TriangleMeshError::Version(9));
}

#[test]
fn bad_bytes_are_an_error_and_nothing_worse() {
	let bytes = hills(8).to_bytes();
	let down = Sweep::new(Vec3::Y * 9.0, Vec3::new(0.01, -1.0, 0.02), 0.0);
	let mut read = 0;

	for length in (0..bytes.len()).step_by(7) {
		let short = TriangleMesh::from_bytes(&bytes[..length]);
		assert_eq!(short, Err(TriangleMeshError::Malformed), "{length}");
	}

	assert!(TriangleMesh::from_bytes(&[&bytes[..], &[0]].concat()).is_err());
	let empty = [&bytes[..8], &[0; 16]].concat();
	assert!(
		TriangleMesh::from_bytes(&empty).is_err(),
		"nothing is in it"
	);

	// The first point comes right after the mark and the counts.
	for at in [24, 28, 32] {
		for wrong in [f32::NAN, f32::INFINITY] {
			let mut bytes = bytes.clone();
			bytes[at..at + 4].copy_from_slice(&wrong.to_le_bytes());
			let error = TriangleMesh::from_bytes(&bytes).unwrap_err();
			assert_eq!(error, TriangleMeshError::Malformed, "{at}: {wrong}");
		}
	}

	// Whatever a mesh that can be read holds, one can look for things in it.
	for index in 8..bytes.len() {
		for value in [0, 1, 0x7f, 0xff] {
			let mut bytes = bytes.clone();
			bytes[index] = value;

			if let Ok(mesh) = TriangleMesh::from_bytes(&bytes) {
				let _ = mesh.first(&down, 20.0);
				let _ = mesh.deepest([Vec3::ZERO, Vec3::Y], 0.5);
				read += 1;
			}
		}
	}

	assert!(read > 1_000, "{read} are hardly any");
}
