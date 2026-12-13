//! Flat, cache-friendly 8-bin Surface Area Heuristic (SAH) Bounding Volume
//! Hierarchy for triangle meshes, built once per primitive at asset load time
//! and traversed with zero heap allocations in primitive local space.

use glam::Vec3;

use crate::asset::Aabb;
use crate::asset::Vertex;

/// Primitives with at most this many triangles skip tree construction and
/// test their triangles directly in local space.
const MIN_BVH_TRIANGLES: usize = 16;
/// Maximum triangles kept inside a BVH leaf node.
const LEAF_THRESHOLD: usize = 4;
/// Number of spatial SAH bins evaluated along each axis.
const SAH_BINS: usize = 8;

/// One 32-byte flat BVH node.
///
/// When `count == 0`, this is an interior node whose children live at
/// `left_or_first` and `left_or_first + 1`. When `count > 0`, this is a leaf
/// referencing `tri_indices[left_or_first..left_or_first + count]`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BvhNode {
	min: [f32; 3],
	left_or_first: u32,
	max: [f32; 3],
	count: u32,
}

impl BvhNode {
	#[inline]
	fn bounds(&self) -> Aabb {
		Aabb {
			min: Vec3::from(self.min),
			max: Vec3::from(self.max),
		}
	}
}

/// Flat SAH-BVH over one primitive's local-space triangles.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MeshBvh {
	nodes: Vec<BvhNode>,
	/// Indices of triangles (`0..tri_count`), partitioned in leaf order.
	tri_indices: Vec<u32>,
}

#[derive(Clone, Copy)]
struct TriInfo {
	index: u32,
	bounds: Aabb,
	centroid: Vec3,
}

#[derive(Clone, Copy)]
struct Bin {
	bounds: Aabb,
	count: u32,
}

impl Bin {
	const EMPTY: Self = Self {
		bounds: Aabb::EMPTY,
		count: 0,
	};
}

#[inline]
fn surface_area(bounds: &Aabb) -> f32 {
	if bounds.is_empty() {
		return 0.0;
	}

	let d = bounds.max - bounds.min;
	2.0 * (d.x * d.y + d.y * d.z + d.z * d.x)
}

#[inline]
fn axis_val(v: Vec3, axis: usize) -> f32 {
	match axis {
		0 => v.x,
		1 => v.y,
		_ => v.z,
	}
}

impl MeshBvh {
	/// Builds a flat SAH-BVH over `indices` (triangle list referencing
	/// `vertices[base_vertex..]`). Returns an empty BVH for tiny meshes
	/// (`<= 16` triangles) where direct local-space scanning is already optimal.
	#[must_use]
	pub fn build(vertices: &[Vertex], base_vertex: u32, indices: &[u32]) -> Self {
		let tri_count = indices.len() / 3;

		if tri_count <= MIN_BVH_TRIANGLES {
			return Self::default();
		}

		let mut tris = Vec::with_capacity(tri_count);
		let base = base_vertex as usize;

		for (tri_idx, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
			let a = Vec3::from(vertices[base + tri[0] as usize].position);
			let b = Vec3::from(vertices[base + tri[1] as usize].position);
			let c = Vec3::from(vertices[base + tri[2] as usize].position);
			let min = a.min(b).min(c);
			let max = a.max(b).max(c);

			tris.push(TriInfo {
				index: tri_idx as u32,
				bounds: Aabb { min, max },
				centroid: (min + max) * 0.5,
			});
		}

		let mut nodes = Vec::with_capacity(tri_count);
		nodes.push(BvhNode {
			min: [0.0; 3],
			left_or_first: 0,
			max: [0.0; 3],
			count: 0,
		});
		build_recursive(&mut nodes, &mut tris, 0, 0, tri_count);

		let tri_indices = tris.into_iter().map(|t| t.index).collect();
		Self { nodes, tri_indices }
	}

	/// Whether a BVH tree was built (false for tiny meshes).
	#[inline]
	pub fn is_empty(&self) -> bool {
		self.nodes.is_empty()
	}

	/// Traverses the BVH in primitive local space using a zero-allocation stack
	/// and front-to-back child ordering, returning `(t, [a, b, c])` for the
	/// nearest hit within `max_t`.
	#[allow(clippy::too_many_arguments)]
	pub fn raycast(
		&self,
		origin: Vec3,
		direction: Vec3,
		inv_dir: Vec3,
		max_t: f32,
		vertices: &[Vertex],
		base_vertex: u32,
		indices: &[u32],
		first_index: u32,
		ray_box: fn(Vec3, Vec3, &Aabb, f32) -> Option<f32>,
		ray_triangle: fn(Vec3, Vec3, [Vec3; 3]) -> Option<f32>,
	) -> Option<(f32, [Vec3; 3])> {
		if self.nodes.is_empty() {
			return None;
		}

		ray_box(origin, inv_dir, &self.nodes[0].bounds(), max_t)?;

		let base = base_vertex as usize;
		let idx_base = first_index as usize;
		let mut nearest_t = max_t;
		let mut nearest_tri: Option<[Vec3; 3]> = None;

		let mut stack = [0_u32; 64];
		let mut sp = 1_usize;

		while sp > 0 {
			sp -= 1;
			let node = &self.nodes[stack[sp] as usize];

			if node.count > 0 {
				let start = node.left_or_first as usize;
				let end = start + node.count as usize;

				for &tri_idx in &self.tri_indices[start..end] {
					let off = idx_base + tri_idx as usize * 3;
					let a = Vec3::from(vertices[base + indices[off] as usize].position);

					let b = Vec3::from(vertices[base + indices[off + 1] as usize].position);
					let c = Vec3::from(vertices[base + indices[off + 2] as usize].position);

					if let Some(t) = ray_triangle(origin, direction, [a, b, c])
						&& t <= nearest_t
					{
						nearest_t = t;
						nearest_tri = Some([a, b, c]);
					}
				}

				continue;
			}

			let left = node.left_or_first;
			let right = left + 1;
			let hit_l = ray_box(
				origin,
				inv_dir,
				&self.nodes[left as usize].bounds(),
				nearest_t,
			);
			let hit_r = ray_box(
				origin,
				inv_dir,
				&self.nodes[right as usize].bounds(),
				nearest_t,
			);

			match (hit_l, hit_r) {
				(Some(tl), Some(tr)) => {
					// Push farther child first so nearer child pops first and tightens `nearest_t`.
					if sp + 2 <= stack.len() {
						if tl <= tr {
							stack[sp] = right;
							stack[sp + 1] = left;
						} else {
							stack[sp] = left;
							stack[sp + 1] = right;
						}

						sp += 2;
					}
				}
				(Some(_), None) => {
					if sp < stack.len() {
						stack[sp] = left;
						sp += 1;
					}
				}
				(None, Some(_)) => {
					if sp < stack.len() {
						stack[sp] = right;
						sp += 1;
					}
				}
				(None, None) => {}
			}
		}

		nearest_tri.map(|tri| (nearest_t, tri))
	}
}

fn build_recursive(
	nodes: &mut Vec<BvhNode>,
	tris: &mut [TriInfo],
	node_idx: usize,
	start: usize,
	end: usize,
) {
	let count = end - start;
	let mut bounds = Aabb::EMPTY;
	let mut centroid_bounds = Aabb::EMPTY;

	for tri in &tris[start..end] {
		bounds = bounds.union(tri.bounds);
		centroid_bounds.grow(tri.centroid);
	}

	nodes[node_idx].min = bounds.min.to_array();
	nodes[node_idx].max = bounds.max.to_array();

	if count <= LEAF_THRESHOLD {
		nodes[node_idx].left_or_first = start as u32;
		nodes[node_idx].count = count as u32;

		return;
	}

	let parent_area = surface_area(&bounds);
	let mut best_axis = None;
	let mut best_split = 0.0_f32;
	let mut best_cost = count as f32; // Leaf cost baseline (1.0 per triangle).

	if parent_area > 1e-12 {
		for axis in 0..3 {
			let c_min = axis_val(centroid_bounds.min, axis);
			let c_max = axis_val(centroid_bounds.max, axis);
			let span = c_max - c_min;

			if span <= 1e-6 {
				continue;
			}

			let mut bins = [Bin::EMPTY; SAH_BINS];
			let scale = SAH_BINS as f32 / span;

			for tri in &tris[start..end] {
				let b =
					(((axis_val(tri.centroid, axis) - c_min) * scale) as usize).min(SAH_BINS - 1);
				bins[b].count += 1;
				bins[b].bounds = bins[b].bounds.union(tri.bounds);
			}

			let mut left_area = [0.0_f32; SAH_BINS - 1];
			let mut left_count = [0_u32; SAH_BINS - 1];
			let mut acc_bounds = Aabb::EMPTY;
			let mut acc_count = 0_u32;

			for i in 0..SAH_BINS - 1 {
				acc_count += bins[i].count;
				acc_bounds = acc_bounds.union(bins[i].bounds);
				left_count[i] = acc_count;

				left_area[i] = surface_area(&acc_bounds);
			}

			acc_bounds = Aabb::EMPTY;
			acc_count = 0;

			for i in (0..SAH_BINS - 1).rev() {
				acc_count += bins[i + 1].count;
				acc_bounds = acc_bounds.union(bins[i + 1].bounds);

				if left_count[i] == 0 || acc_count == 0 {
					continue;
				}

				let cost = 0.5
					+ (left_area[i] * left_count[i] as f32
						+ surface_area(&acc_bounds) * acc_count as f32)
						/ parent_area;

				if cost < best_cost {
					best_cost = cost;
					best_axis = Some(axis);
					best_split = c_min + (i + 1) as f32 * (span / SAH_BINS as f32);
				}
			}
		}
	}

	let mid = if let Some(axis) = best_axis {
		let mut left = start;
		let mut right = end;

		while left < right {
			if axis_val(tris[left].centroid, axis) < best_split {
				left += 1;
			} else {
				right -= 1;

				tris.swap(left, right);
			}
		}

		if left == start || left == end {
			start + count / 2
		} else {
			left
		}
	} else {
		// Degenerate centroids or SAH prefers leaf: split by longest centroid axis if large.
		if count <= 8 {
			nodes[node_idx].left_or_first = start as u32;
			nodes[node_idx].count = count as u32;

			return;
		}

		let extent = centroid_bounds.max - centroid_bounds.min;
		let axis = if extent.x >= extent.y && extent.x >= extent.z {
			0
		} else if extent.y >= extent.z {
			1
		} else {
			2
		};

		let mid_idx = start + count / 2;
		tris[start..end].select_nth_unstable_by(count / 2, |a, b| {
			axis_val(a.centroid, axis).total_cmp(&axis_val(b.centroid, axis))
		});
		mid_idx
	};

	let left_idx = nodes.len();
	nodes[node_idx].left_or_first = left_idx as u32;
	nodes[node_idx].count = 0;
	let empty_node = BvhNode {
		min: [0.0; 3],
		left_or_first: 0,
		max: [0.0; 3],
		count: 0,
	};
	nodes.push(empty_node);
	nodes.push(empty_node);

	build_recursive(nodes, tris, left_idx, start, mid);
	build_recursive(nodes, tris, left_idx + 1, mid, end);
}

#[cfg(test)]
mod tests {
	use super::*;

	fn make_grid_mesh(nx: u32, ny: u32) -> (Vec<Vertex>, Vec<u32>) {
		let mut vertices = Vec::with_capacity(((nx + 1) * (ny + 1)) as usize);

		for y in 0..=ny {
			for x in 0..=nx {
				vertices.push(Vertex {
					position: [x as f32, y as f32, 0.0],
					normal: [0.0, 0.0, 1.0],
					uv: [0.0, 0.0, 0.0, 0.0],
					color: [255; 4],
					tangent: [127, 0, 0, 127],
				});
			}
		}

		let mut indices = Vec::with_capacity((nx * ny * 6) as usize);
		let stride = nx + 1;

		for y in 0..ny {
			for x in 0..nx {
				let v0 = y * stride + x;
				let v1 = v0 + 1;
				let v2 = v0 + stride;
				let v3 = v2 + 1;
				indices.extend_from_slice(&[v0, v1, v3, v0, v3, v2]);
			}
		}

		(vertices, indices)
	}

	#[test]
	fn sah_bvh_matches_exact_ray_triangle_hits_on_dense_grid() {
		let (vertices, indices) = make_grid_mesh(40, 40); // 3,200 triangles.
		let bvh = MeshBvh::build(&vertices, 0, &indices);
		assert!(!bvh.is_empty());

		let origin = Vec3::new(17.3, 24.6, 5.0);
		let dir = Vec3::NEG_Z;
		let hit = bvh.raycast(
			origin,
			dir,
			dir.recip(),
			100.0,
			&vertices,
			0,
			&indices,
			0,
			crate::raycast::ray_box,
			crate::raycast::ray_triangle,
		);
		let (t, _) = hit.expect("should hit grid");
		assert!((t - 5.0).abs() < 1e-4, "expected t=5.0, got {t}");

		// Ray missing the grid returns None.
		let miss = bvh.raycast(
			Vec3::new(50.0, 50.0, 5.0),
			dir,
			dir.recip(),
			100.0,
			&vertices,
			0,
			&indices,
			0,
			crate::raycast::ray_box,
			crate::raycast::ray_triangle,
		);
		assert!(miss.is_none());
	}
}
