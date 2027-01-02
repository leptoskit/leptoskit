//! Hit testing against the scene in its current pose, on the CPU.
//!
//! A ray first tests each part's bounds, then the triangles of the parts it
//! meets. Skinned and morphed parts are posed vertex by vertex on demand, so
//! a ray costs nothing for parts it misses.

use glam::Mat4;
use glam::Vec3;

use crate::asset::Aabb;
use crate::asset::Asset;
use crate::asset::MorphRange;
use crate::asset::Primitive;
use crate::protocol::Hit;
use crate::protocol::NodeId;
use crate::sanitize::MAX_HITS;
use crate::world::Instance;
use crate::world::World;

/// Where a ray enters a box, if it does within `max`.
pub(crate) fn ray_box(origin: Vec3, inverse: Vec3, bounds: &Aabb, max: f32) -> Option<f32> {
	if bounds.is_empty() {
		return None;
	}

	let a = (bounds.min - origin) * inverse;
	let b = (bounds.max - origin) * inverse;
	let near = a.min(b).max_element().max(0.0);
	let far = a.max(b).min_element().min(max);
	(near <= far).then_some(near)
}

/// Plücker test for one edge. Both the edge and twice its midpoint relative
/// to the ray use only its two ends. Adjacent triangles therefore get opposite
/// signs for a shared edge even after rounding. A ray on the edge hits both.
fn outside_edge(facing: Vec3, twice_midpoint: Vec3, edge: Vec3) -> bool {
	twice_midpoint.cross(edge).dot(facing) < 0.0
}

/// Returns the ray parameter where the ray hits either face of the triangle.
pub(crate) fn ray_triangle(origin: Vec3, direction: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f32> {
	let ab = b - a;
	let ac = c - a;
	let normal = ab.cross(ac);
	let determinant = normal.dot(direction);

	if determinant.abs() < 1.0e-12 {
		return None;
	}

	let facing_sign = determinant.signum();
	let facing = direction * facing_sign;
	let to_a = a - origin;
	let to_b = b - origin;

	if outside_edge(facing, to_a + to_b, ab) {
		return None;
	}

	let to_c = c - origin;

	if outside_edge(facing, to_b + to_c, c - b) || outside_edge(facing, to_c + to_a, -ac) {
		return None;
	}

	let plane_distance = to_a.dot(normal) / determinant;
	(plane_distance >= 0.0).then_some(plane_distance)
}

/// Poses one vertex of a primitive: morph targets, then skin or the part's
/// matrix.
struct Poser<'a> {
	/// The model with the arrays of its meshes.
	arrays: &'a Asset,
	primitive: &'a Primitive,
	model: Mat4,
	joints: Option<&'a [Mat4]>,
	/// Where the morph targets put each vertex, if any are at work.
	morphed: Option<Vec<Vec3>>,
}

/// Where the morph targets of `primitive` put its vertices by these `weights`.
fn morphed(asset: &Asset, arrays: &Asset, primitive: &Primitive, weights: &[f32]) -> Vec<Vec3> {
	let count = primitive.vertex_count as usize;
	let vertices = &arrays.vertices[primitive.base_vertex as usize..][..count];
	let mut places: Vec<Vec3> = vertices
		.iter()
		.map(|vertex| Vec3::from(vertex.position))
		.collect();
	let targets = primitive.morph.map_or(0..0, MorphRange::targets);

	for (target, weight) in targets.zip(weights) {
		if *weight == 0.0 {
			continue;
		}

		asset.morphs.visit(target, 0..count, |first, deltas| {
			for (place, [x, y, z, ..]) in places[first..].iter_mut().zip(deltas) {
				*place += Vec3::new(*x, *y, *z) * *weight;
			}
		});
	}

	places
}

impl Poser<'_> {
	/// A vertex where the pose puts it, on the CPU as the shader does on
	/// the GPU: morph targets first, then the skin. A raycast tests the
	/// triangles the player sees, not the bind pose.
	fn position(&self, index: u32) -> Vec3 {
		let position = if let Some(morphed) = &self.morphed {
			morphed[index as usize]
		} else {
			let vertex = (self.primitive.base_vertex + index) as usize;
			Vec3::from(self.arrays.vertices[vertex].position)
		};

		match (self.joints, self.primitive.skin_base) {
			(Some(joints), Some(base)) => {
				let influence = self.arrays.skin_vertices[(base + index) as usize];
				let mut skinned = Vec3::ZERO;
				for slot in 0..4 {
					let weight = f32::from(influence.weights[slot]) / 65535.0;

					if weight > 0.0
						&& let Some(joint) = joints.get(usize::from(influence.joints[slot]))
					{
						skinned += joint.transform_point3(position) * weight;
					}
				}

				skinned
			}
			_ => self.model.transform_point3(position),
		}
	}
}

/// The skin's joint matrices in world space, or `None` for an unskinned part.
pub(crate) fn joint_matrices(asset: &Asset, instance: &Instance, node: usize) -> Option<Vec<Mat4>> {
	let skin = &asset.skins[asset.nodes[node].skin?];
	Some(
		skin.joints
			.iter()
			.zip(&skin.inverse_bind)
			.map(|(joint, inverse)| instance.world[*joint] * *inverse)
			.collect(),
	)
}

/// Writes the skin's joint matrices in world space into `out` without
/// allocating, returning `true` if `node` has a skin.
pub(crate) fn write_joint_matrices(
	asset: &Asset,
	instance: &Instance,
	node: usize,
	out: &mut Vec<Mat4>,
) -> bool {
	out.clear();
	let Some(skin_idx) = asset.nodes[node].skin else {
		return false;
	};
	let skin = &asset.skins[skin_idx];
	out.extend(
		skin.joints
			.iter()
			.zip(&skin.inverse_bind)
			.map(|(joint, inverse)| instance.world[*joint] * *inverse),
	);
	true
}

/// The bounds of a skinned part in its current pose, from its joints'
/// reach.
pub(crate) fn skinned_bounds(asset: &Asset, instance: &Instance, node: usize) -> Option<Aabb> {
	let skin = &asset.skins[asset.nodes[node].skin?];
	let mut bounds = Aabb::EMPTY;

	for (joint, radius) in skin.joints.iter().zip(&skin.joint_radius) {
		let world = instance.world[*joint];
		let scale = world
			.x_axis
			.truncate()
			.length_squared()
			.max(world.y_axis.truncate().length_squared())
			.max(world.z_axis.truncate().length_squared())
			.sqrt();
		let center = world.w_axis.truncate();
		let reach = Vec3::splat(radius * scale);
		bounds.grow(center - reach);

		bounds.grow(center + reach);
	}

	Some(bounds)
}

/// Tests a rigid (unskinned, unmorphed) primitive in its own local space via
/// its prebuilt SAH-BVH (or direct local-space scan for tiny meshes), avoiding
/// per-triangle matrix transforms. Both it and `arrays` have to be of a whole model.
fn raycast_rigid_local(
	arrays: &Asset,
	primitive: &Primitive,
	model: &Mat4,
	inv_model: &Mat4,
	world_origin: Vec3,
	world_direction: Vec3,
	limit: f32,
) -> Option<(f32, [Vec3; 3])> {
	let local_origin = inv_model.transform_point3(world_origin);
	let local_dir = inv_model.transform_vector3(world_direction);

	let vertices = &arrays.vertices[primitive.base_vertex as usize..];
	let indices = &arrays.indices
		[primitive.first_index as usize..(primitive.first_index + primitive.index_count) as usize];

	let local_hit = if primitive.bvh.is_empty() {
		let mut best_t = limit;
		let mut best_tri: Option<[Vec3; 3]> = None;

		for triangle in indices.as_chunks::<3>().0 {
			let corners = triangle.map(|index| Vec3::from(vertices[index as usize].position));

			if let Some(t) = ray_triangle(local_origin, local_dir, corners)
				&& t <= best_t
			{
				best_t = t;
				best_tri = Some(corners);
			}
		}

		best_tri.map(|tri| (best_t, tri))
	} else {
		(primitive.bvh).raycast(local_origin, local_dir, limit, vertices, indices)
	};

	local_hit.map(|(t, [a, b, c])| {
		(
			t,
			[
				model.transform_point3(a),
				model.transform_point3(b),
				model.transform_point3(c),
			],
		)
	})
}

/// Adds an instance's nearest hit per part. Each part is tested against
/// its bounds first, then via its prebuilt local-space SAH-BVH for rigid
/// meshes or posed triangle-by-triangle for skinned/morphed meshes.
fn instance_hits(
	id: NodeId,
	instance: &Instance,
	origin: Vec3,
	direction: Vec3,
	max_distance: f32,
	hits: &mut Vec<Hit>,
) {
	let (Some(asset), Some(pose)) = (&instance.asset, &instance.pose) else {
		return;
	};
	let inverse = direction.recip();

	for (index, node) in asset.nodes.iter().enumerate() {
		let Some(mesh) = node.mesh else {
			continue;
		};

		if instance.hidden[index] || instance.overrides[index].opacity <= 0.0 {
			continue;
		}

		let joints = joint_matrices(asset, instance, index);
		let model = instance.world[index];
		let inv_model = (model.determinant().abs() > 1.0e-12).then(|| model.inverse());
		let skinned = skinned_bounds(asset, instance, index);
		let weights = &pose.weights[index];
		let mut nearest: Option<(f32, [Vec3; 3])> = None;

		for (place, primitive) in asset.meshes[mesh].primitives.iter().enumerate() {
			let is_skinned = skinned.is_some() && primitive.skin_base.is_some();

			let bounds = match (skinned, primitive.skin_base) {
				(Some(bounds), Some(_)) => bounds,
				_ => primitive.bounds.transformed(&model),
			};

			let limit = nearest.map_or(max_distance, |(distance, _)| distance);

			if ray_box(origin, inverse, &bounds, limit).is_none() {
				continue;
			}

			// It may have to load them first.
			let arrays = asset.whole();
			let has_active_morph = primitive.morph.is_some_and(|morph| {
				weights
					.iter()
					.take(morph.targets as usize)
					.any(|weight| *weight != 0.0)
			});

			if !is_skinned
				&& !has_active_morph
				&& let Some(inv) = inv_model
			{
				let primitive = &arrays.meshes[mesh].primitives[place];

				if let Some(hit) =
					raycast_rigid_local(&arrays, primitive, &model, &inv, origin, direction, limit)
				{
					nearest = Some(hit);
				}
				continue;
			}

			let poser = Poser {
				arrays: &arrays,
				primitive,
				model,
				joints: joints.as_deref(),
				morphed: has_active_morph.then(|| morphed(asset, &arrays, primitive, weights)),
			};
			let indices = &arrays.indices[primitive.first_index as usize
				..(primitive.first_index + primitive.index_count) as usize];

			for triangle in indices.as_chunks::<3>().0 {
				let corners =
					[triangle[0], triangle[1], triangle[2]].map(|vertex| poser.position(vertex));

				if let Some(distance) = ray_triangle(origin, direction, corners)
					&& distance <= nearest.map_or(max_distance, |(nearest, _)| nearest)
				{
					nearest = Some((distance, corners));
				}
			}
		}

		if let Some((distance, [a, b, c])) = nearest {
			let mut normal = (b - a).cross(c - a).normalize_or_zero();

			if normal.dot(direction) > 0.0 {
				normal = -normal;
			}

			hits.push(Hit {
				node: id,
				part: node.name.clone(),
				distance,
				point: (origin + direction * distance).to_array(),
				normal: normal.to_array(),
			});
		}
	}
}

/// Casts a ray through every visible instance. `direction` is unit length.
pub(crate) fn raycast(world: &World, origin: Vec3, direction: Vec3, max_distance: f32) -> Vec<Hit> {
	let mut hits = Vec::new();
	let mut ids: Vec<&NodeId> = world.nodes.keys().collect();
	ids.sort_unstable();

	for id in ids {
		let node = &world.nodes[id];

		if node.hidden {
			continue;
		}

		if let Some(instance) = &node.instance {
			instance_hits(*id, instance, origin, direction, max_distance, &mut hits);
		}
	}

	hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
	hits.truncate(MAX_HITS);
	hits
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rays_meet_triangles_from_either_side() {
		let triangle = [
			Vec3::new(-1.0, -1.0, 0.0),
			Vec3::new(1.0, -1.0, 0.0),
			Vec3::new(0.0, 1.0, 0.0),
		];
		assert_eq!(
			ray_triangle(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, triangle),
			Some(5.0)
		);
		assert_eq!(
			ray_triangle(Vec3::new(0.0, 0.0, -2.0), Vec3::Z, triangle),
			Some(2.0)
		);
		assert_eq!(
			ray_triangle(Vec3::new(3.0, 0.0, 5.0), Vec3::NEG_Z, triangle),
			None
		);
		assert_eq!(
			ray_triangle(Vec3::new(0.0, 0.0, 5.0), Vec3::Z, triangle),
			None
		);
		assert_eq!(
			ray_triangle(Vec3::new(0.0, 0.0, 5.0), Vec3::X, triangle),
			None
		);
	}

	#[test]
	fn a_ray_cannot_slip_between_the_triangles_of_a_face() {
		// A ray at the middle of a rotated box, in the box's own frame.
		const HALF: Vec3 = Vec3::new(50.0, 30.0, 10.0);
		const DIRECTION: Vec3 = Vec3::new(0.00003, 99.99998, -0.00001);
		let center = Vec3::NEG_Y * HALF.y;
		let origin = center - Vec3::Y;
		let right = Vec3::X * HALF.x;
		let front = Vec3::Z * HALF.z;
		let a = center - right - front;
		let b = center + right - front;
		let c = center + right + front;
		let d = center - right + front;

		for face in [[[a, b, c], [a, c, d]], [[c, b, a], [d, c, a]]] {
			assert!(
				face.into_iter()
					.any(|triangle| ray_triangle(origin, DIRECTION, triangle).is_some())
			);
		}
	}

	#[test]
	fn rays_enter_boxes_within_range() {
		let bounds = Aabb {
			min: Vec3::splat(-1.0),
			max: Vec3::splat(1.0),
		};
		let origin = Vec3::new(0.0, 0.0, 5.0);
		let inverse = Vec3::NEG_Z.recip();
		assert_eq!(ray_box(origin, inverse, &bounds, 10.0), Some(4.0));
		assert_eq!(ray_box(origin, inverse, &bounds, 3.0), None);
		assert_eq!(ray_box(Vec3::ZERO, inverse, &bounds, 3.0), Some(0.0));
		assert_eq!(ray_box(origin, inverse, &Aabb::EMPTY, 10.0), None);
	}
}
