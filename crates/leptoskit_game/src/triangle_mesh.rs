//! A model as something solid: its triangles, with a tree of boxes over them.

mod bytes;
mod touch;

use std::sync::Arc;

use glam::Vec3;
use leptoskit_3d::BoxTree;
use leptoskit_3d::Piece;

use crate::ecs::hash::FastMap;

/// Triangles thinner than this are left out, in metres. Rounding decides which
/// way they face, and the gap they leave is too narrow to fall through.
const THINNEST: f32 = 1.0e-5;

/// Why there is no [`TriangleMesh`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TriangleMeshError {
	/// There is nothing to stand on or bump into. Maybe no node has the name
	/// that was asked for.
	#[error("there are no triangles in it")]
	Empty,
	/// There are more triangles, or more corners, than can be counted.
	#[error("there are too many triangles in it")]
	TooLarge,
	/// These are not the bytes of a [`TriangleMesh`], or not all of them.
	#[error("these are not the bytes of a triangle mesh")]
	Malformed,
	/// Another version of leptoskit wrote these bytes. Build the mesh again.
	#[error("the bytes are of version {0} of the format, which this version does not read")]
	Version(u32),
}

/// The triangles of a model as something solid, for a [`MeshCollider`].
///
/// It is made from the [pieces](leptoskit_3d::Asset::pieces) of a model that
/// are to be solid, as they stand in its rest pose. A million triangles take
/// about half a second. A game that cannot spare that makes it in its own
/// build, stores it with [`to_bytes`](Self::to_bytes), and only reads it with
/// [`from_bytes`](Self::from_bytes).
///
/// ```
/// use leptoskit_game::TriangleMesh;
/// use leptoskit_game::leptoskit_3d::Asset;
/// use leptoskit_game::leptoskit_3d::ProceduralMaterial;
///
/// let hill = Asset::sphere(20.0, 64, 32, ProceduralMaterial::new());
/// let solid = TriangleMesh::new(hill.pieces())?;
/// assert_eq!(TriangleMesh::from_bytes(&solid.to_bytes())?, solid);
/// # Ok::<(), leptoskit_game::TriangleMeshError>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct TriangleMesh {
	points: Vec<Vec3>,
	/// In the tree's order.
	triangles: Vec<Triangle>,
	materials: Vec<String>,
	tree: BoxTree,
}

/// A triangle, by the numbers of its corners and of its material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Triangle {
	points: [u32; 3],
	material: u32,
}

impl TriangleMesh {
	/// The triangles of all these pieces of a model, or of several.
	///
	/// Triangles thinner than a hundredth of a millimetre are left out.
	///
	/// # Errors
	///
	/// When there are no triangles left, or more than can be counted.
	pub fn new<'a>(pieces: impl IntoIterator<Item = Piece<'a>>) -> Result<Self, TriangleMeshError> {
		let mut weld = Weld::default();

		for piece in pieces {
			let material = weld.material(piece.material());

			for corners in piece.triangles() {
				weld.add(corners, material);
			}
		}

		weld.finish()
	}

	/// How many triangles it has.
	#[must_use]
	pub const fn triangle_count(&self) -> usize {
		self.triangles.len()
	}

	/// The corners of a triangle, by the number a
	/// [hit](crate::PhysicsRaycastHit::triangle) gives. The numbers are its own,
	/// not those of the model.
	#[must_use]
	pub fn triangle(&self, triangle: u32) -> Option<[Vec3; 3]> {
		self.triangles
			.get(triangle as usize)
			.map(|triangle| self.corners_of(triangle))
	}

	/// The name of the material a triangle has in the model.
	#[must_use]
	pub fn material(&self, triangle: u32) -> Option<&str> {
		let triangle = self.triangles.get(triangle as usize)?;
		let name = self.materials.get(triangle.material as usize)?;
		Some(name)
	}

	/// The names of all its materials, each once.
	pub fn materials(&self) -> impl ExactSizeIterator<Item = &str> {
		self.materials.iter().map(String::as_str)
	}

	/// Its lowest and its highest corner.
	#[must_use]
	pub fn corners(&self) -> [Vec3; 2] {
		self.tree.corners()
	}

	/// How many bytes of memory it takes.
	#[must_use]
	pub fn size(&self) -> usize {
		size_of_val(self.points.as_slice())
			+ size_of_val(self.triangles.as_slice())
			+ self.materials.iter().map(String::len).sum::<usize>()
			+ self.tree.size()
	}

	fn corners_of(&self, triangle: &Triangle) -> [Vec3; 3] {
		triangle.points.map(|point| self.points[point as usize])
	}

	/// Visits every triangle whose bounding box overlaps `[low, high]` in
	/// mesh-local space, using the SAH [`BoxTree`] with zero heap allocation.
	pub(crate) fn visit_triangles_in_aabb(
		&self,
		low: Vec3,
		high: Vec3,
		mut found: impl FnMut(u32, [Vec3; 3]),
	) {
		let distance = |node_low: Vec3, node_high: Vec3| {
			if node_low.cmple(high).all() && node_high.cmpge(low).all() {
				0.0
			} else {
				f32::INFINITY
			}
		};

		self.tree.visit(0.0, distance, |places| {
			for index in places {
				let corners = self.corners_of(&self.triangles[index]);
				let tri_low = corners[0].min(corners[1]).min(corners[2]);
				let tri_high = corners[0].max(corners[1]).max(corners[2]);

				if tri_low.cmple(high).all() && tri_high.cmpge(low).all() {
					found(index as u32, corners);
				}
			}

			0.0
		});
	}
}

/// A model that is solid and stands still: people walk on it, their feet lie
/// on it, dynamic [`RigidBody`](crate::RigidBody) objects collide and rest on
/// it, and rays and spheres stop at it.
///
/// It is where its entity's [`Transform3d`](crate::Transform3d) says, and like
/// any collider it does not mind the scale of that. Both sides of each
/// triangle are solid, and there is nothing inside: whoever is in a closed
/// model walks around in it.
///
/// ```
/// use std::sync::Arc;
///
/// use leptoskit_game::MeshCollider;
/// use leptoskit_game::Transform3d;
/// use leptoskit_game::TriangleMesh;
/// use leptoskit_game::World;
/// use leptoskit_game::glam::Vec3;
/// use leptoskit_game::leptoskit_3d::Asset;
/// use leptoskit_game::leptoskit_3d::ProceduralMaterial;
/// use leptoskit_game::physics_raycast;
///
/// let grass = ProceduralMaterial::new().named("grass");
/// let hill = Asset::sphere(20.0, 64, 32, grass);
/// let solid = TriangleMesh::new(hill.pieces())?;
/// let mut world = World::new();
/// world.spawn((Transform3d::IDENTITY, MeshCollider::new(Arc::new(solid))));
///
/// let hit = physics_raycast(&world, Vec3::Y * 25.0, Vec3::NEG_Y, 10.0, u32::MAX);
/// let hit = hit.expect("the hill is under it");
/// assert!((hit.distance - 5.0).abs() < 0.01);
/// assert_eq!(hit.material(&world), Some("grass"));
/// # Ok::<(), leptoskit_game::TriangleMeshError>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct MeshCollider {
	/// The triangles, which any number of entities can share.
	pub mesh: Arc<TriangleMesh>,
	/// The layers it is on, one for each bit, as for a
	/// [`Collider`](crate::Collider::layer).
	pub layer: u32,
}

impl MeshCollider {
	/// A collider on the first layer.
	#[must_use]
	pub const fn new(mesh: Arc<TriangleMesh>) -> Self {
		Self { mesh, layer: 1 }
	}

	/// Puts it on these layers instead, one for each bit.
	#[must_use]
	pub const fn on_layers(mut self, layers: u32) -> Self {
		self.layer = layers;
		self
	}
}

/// Triangles on their way into a mesh, with one point for each place.
#[derive(Default)]
struct Weld {
	points: Vec<Vec3>,
	triangles: Vec<Triangle>,
	materials: Vec<String>,
	places: FastMap<[u32; 3], u32>,
}

impl Weld {
	fn material(&mut self, name: &str) -> u32 {
		let known = self.materials.iter().position(|known| known == name);

		known.unwrap_or_else(|| {
			self.materials.push(name.to_owned());
			self.materials.len() - 1
		}) as u32
	}

	fn add(&mut self, corners: [Vec3; 3], material: u32) {
		let [a, b, c] = corners;
		let area = (b - a).cross(c - a).length();
		let longest = a.distance(b).max(b.distance(c)).max(c.distance(a));

		if area > longest * THINNEST {
			let points = corners.map(|corner| self.point(corner));
			self.triangles.push(Triangle { points, material });
		}
	}

	fn point(&mut self, point: Vec3) -> u32 {
		// Zero has two signs, but is one place.
		let place = (point + 0.0).to_array().map(f32::to_bits);

		*self.places.entry(place).or_insert_with(|| {
			self.points.push(point);
			(self.points.len() - 1) as u32
		})
	}

	fn finish(self) -> Result<TriangleMesh, TriangleMeshError> {
		if self.triangles.is_empty() {
			return Err(TriangleMeshError::Empty);
		}

		if self.triangles.len().max(self.points.len()) > u32::MAX as usize {
			return Err(TriangleMeshError::TooLarge);
		}

		let (tree, order) = BoxTree::new(self.triangles.iter().map(|triangle| {
			let [a, b, c] = triangle.points.map(|point| self.points[point as usize]);
			[a.min(b).min(c), a.max(b).max(c)]
		}));
		// Points that are used together lie together, which is quicker to read.
		let mut points = Vec::with_capacity(self.points.len());
		let mut moved = vec![None; self.points.len()];
		let mut place = |point: u32| {
			*moved[point as usize].get_or_insert_with(|| {
				points.push(self.points[point as usize]);
				(points.len() - 1) as u32
			})
		};
		let triangles = order
			.iter()
			.map(|index| {
				let Triangle { points, material } = self.triangles[*index as usize];
				let points = points.map(&mut place);
				Triangle { points, material }
			})
			.collect();

		Ok(TriangleMesh {
			points,
			triangles,
			materials: self.materials,
			tree,
		})
	}
}

#[cfg(test)]
mod tests;
