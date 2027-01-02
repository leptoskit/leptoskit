//! Deterministic 4-wide SAH BVH for collider closest-point, exact signed-distance,
//! and AABB overlap queries.
//!
//! Closed oriented manifold colliders use Baerentzen & Aanaes angle-weighted pseudonormals
//! (exact sign across face interiors, shared edges, and vertices in one traversal).
pub use super::intersect::{
	ClosestTriPoint, TriFeature, closest_point_triangle, triangles_intersect,
};

use super::intersect::{TriPseudoNormals, compute_pseudonormals};
use crate::kernel::Mesh;
use glam::{Vec3, Vec4};
#[cfg(feature = "host")]
use rayon::prelude::*;

const WIDE: usize = 4;
const BINS: usize = 16;
const SPLIT_BY_COST: usize = 24;
const STACK: usize = (WIDE - 1) * (SPLIT_BY_COST + 32) + 1;

const ROOM: f32 = 1e-5;
const MIN_EXTENT: f32 = 1e-4;
const LEAF: u32 = 1 << 31;
const PUSH_EPS: f32 = 1e-7;
#[cfg(feature = "host")]
const PARALLEL_THRESHOLD: usize = 4096;
#[cfg(feature = "host")]
const PARALLEL_DEPTH: usize = 2;

type Wide = [Vec4; 3];

/// Closest-point and signed-distance result against one closed oriented collider.
#[derive(Clone, Copy, Debug)]
pub struct SignedHit {
	/// Negative when inside the collider, positive outside.
	pub signed_dist: f32,
	/// Nearest point on the collider triangle surface.
	pub closest_point: Vec3,
	/// Unit outward push normal pointing from inside to outside at `closest_point`.
	pub push_normal: Vec3,
	/// Collider triangle index (deterministic lowest-index tie-break).
	pub tri_index: u32,
}

#[derive(Clone, Copy)]
struct Bounds {
	min: Vec3,
	max: Vec3,
}

impl Bounds {
	const NONE: Self = Self {
		min: Vec3::INFINITY,
		max: Vec3::NEG_INFINITY,
	};

	fn with(self, other: Self) -> Self {
		Self {
			min: self.min.min(other.min),
			max: self.max.max(other.max),
		}
	}

	fn around(points: impl IntoIterator<Item = Vec3>) -> Self {
		points.into_iter().fold(Self::NONE, |all, point| {
			all.with(Self {
				min: point,
				max: point,
			})
		})
	}

	fn area(self) -> f32 {
		let size = (self.max - self.min).max(Vec3::ZERO);
		size.x * size.y + size.y * size.z + size.z * size.x
	}
}

#[derive(Clone, Copy)]
struct Node {
	min: Wide,
	max: Wide,
	children: [u32; WIDE],
}

#[derive(Clone, Copy)]
struct LeafPacket {
	count: u8,
	tris: [u32; WIDE],
	corners: [[Vec3; 3]; WIDE],
}

#[derive(Clone, Copy)]
struct Item {
	bounds: Bounds,
	middle: Vec3,
	index: u32,
}

struct Scale {
	axis: usize,
	low: f32,
	bins_each: f32,
}

impl Scale {
	fn bin(&self, item: &Item) -> usize {
		let along = (item.middle[self.axis] - self.low) * self.bins_each;
		(along as usize).min(BINS - 1)
	}
}

fn wide_vec(vectors: impl Iterator<Item = Vec3>, fallback: Vec3) -> Wide {
	let mut packed = [fallback; WIDE];

	for (slot, vector) in packed.iter_mut().zip(vectors) {
		*slot = vector;
	}

	[0, 1, 2].map(|axis| Vec4::from_array(packed.map(|vector| vector[axis])))
}

fn splat_vec(point: Vec3) -> Wide {
	point.to_array().map(Vec4::splat)
}

fn point_box_dist_sq(point: &Wide, node: &Node) -> Vec4 {
	let gap_x = (node.min[0] - point[0])
		.max(Vec4::ZERO)
		.max(point[0] - node.max[0]);
	let gap_y = (node.min[1] - point[1])
		.max(Vec4::ZERO)
		.max(point[1] - node.max[1]);
	let gap_z = (node.min[2] - point[2])
		.max(Vec4::ZERO)
		.max(point[2] - node.max[2]);
	gap_x * gap_x + gap_y * gap_y + gap_z * gap_z
}

fn box_overlap_mask(bmin: &Wide, bmax: &Wide, node: &Node) -> u32 {
	let hit_x = node.min[0].cmple(bmax[0]) & node.max[0].cmpge(bmin[0]);
	let hit_y = node.min[1].cmple(bmax[1]) & node.max[1].cmpge(bmin[1]);
	let hit_z = node.min[2].cmple(bmax[2]) & node.max[2].cmpge(bmin[2]);
	(hit_x & hit_y & hit_z).bitmask()
}

fn cheapest_split(items: &[Item], middles: Bounds, axis: usize) -> Option<(f32, Scale, usize)> {
	let low = middles.min[axis];
	let length = middles.max[axis] - low;
	let scale = Scale {
		axis,
		low,
		bins_each: BINS as f32 / length,
	};

	if !(length > 0. && scale.bins_each.is_finite()) {
		return None;
	}

	let mut bins = [(0_usize, Bounds::NONE); BINS];

	for item in items {
		let (count, bounds) = &mut bins[scale.bin(item)];
		*count += 1;
		*bounds = bounds.with(item.bounds);
	}

	let mut beyond = [0.; BINS];
	let mut suffix = (0, Bounds::NONE);

	for slot in (1..BINS).rev() {
		suffix = (suffix.0 + bins[slot].0, suffix.1.with(bins[slot].1));
		beyond[slot] = suffix.0 as f32 * suffix.1.area();
	}

	let mut best: Option<(f32, usize)> = None;
	let mut prefix = (0, Bounds::NONE);

	for slot in 1..BINS {
		prefix = (prefix.0 + bins[slot - 1].0, prefix.1.with(bins[slot - 1].1));
		let cost = prefix.0 as f32 * prefix.1.area() + beyond[slot];

		if prefix.0 > 0 && prefix.0 < items.len() && best.is_none_or(|(least, _)| cost < least) {
			best = Some((cost, slot));
		}
	}

	best.map(|(cost, slot)| (cost, scale, slot))
}

fn partition_in_place(items: &mut [Item], left: impl Fn(&Item) -> bool) -> usize {
	let mut cursor = 0;

	for idx in 0..items.len() {
		if left(&items[idx]) {
			items.swap(cursor, idx);
			cursor += 1;
		}
	}

	cursor
}

fn split_items(items: &mut [Item], level: usize) -> usize {
	let middles = Bounds::around(items.iter().map(|item| item.middle));
	let best = (0..3)
		.filter_map(|axis| cheapest_split(items, middles, axis))
		.reduce(|first, second| if second.0 < first.0 { second } else { first });
	let half = items.len() / 2;

	let Some((_, scale, split_bin)) = best.filter(|_| level < SPLIT_BY_COST) else {
		return half;
	};

	let cut = partition_in_place(items, |item| scale.bin(item) < split_bin);

	if cut == 0 || cut == items.len() {
		half
	} else {
		cut
	}
}

fn held_bounds(items: &[Item]) -> Bounds {
	items
		.iter()
		.fold(Bounds::NONE, |all, item| all.with(item.bounds))
}

fn partition_wide(items: &mut [Item], level: usize) -> Vec<&mut [Item]> {
	let mut groups = vec![items];
	let cost = |part: &[Item]| part.len() as f32 * held_bounds(part).area();

	while groups.len() < WIDE {
		let dearest = (0..groups.len())
			.filter(|&slot| groups[slot].len() > WIDE)
			.max_by(|&first, &second| cost(groups[first]).total_cmp(&cost(groups[second])));
		let Some(slot) = dearest else {
			break;
		};
		let part = groups.remove(slot);
		let mid = split_items(part, level);
		let (near, far) = part.split_at_mut(mid);
		groups.insert(slot, far);
		groups.insert(slot, near);
	}

	groups
}

fn make_packet(triangles: &[[Vec3; 3]], items: &[Item]) -> LeafPacket {
	let mut tris = [u32::MAX; WIDE];
	let mut corners = [[Vec3::ZERO; 3]; WIDE];

	for (slot, item) in items.iter().enumerate() {
		tris[slot] = item.index;
		corners[slot] = triangles[item.index as usize];
	}

	LeafPacket {
		count: items.len() as u8,
		tris,
		corners,
	}
}

#[cfg(feature = "host")]
enum BuiltChild {
	Leaf(Box<LeafPacket>),
	Branch(Subtree),
}

#[cfg(feature = "host")]
fn offset_node_children(children: &mut [u32; WIDE], node_base: u32, packet_base: u32) {
	for child in children {
		if *child == u32::MAX {
			continue;
		}

		*child = if *child & LEAF == 0 {
			*child + node_base
		} else {
			LEAF | ((*child & !LEAF) + packet_base)
		};
	}
}

#[cfg(feature = "host")]
fn build_child_branch(triangles: &[[Vec3; 3]], part: &mut [Item], level: usize) -> BuiltChild {
	if part.len() <= WIDE {
		BuiltChild::Leaf(Box::new(make_packet(triangles, part)))
	} else {
		BuiltChild::Branch(Subtree::build(triangles, part, level))
	}
}

struct Subtree {
	nodes: Vec<Node>,
	packets: Vec<LeafPacket>,
}

impl Subtree {
	fn build(triangles: &[[Vec3; 3]], items: &mut [Item], level: usize) -> Self {
		let mut sub = Self {
			nodes: Vec::with_capacity(items.len() / 2 + 1),
			packets: Vec::with_capacity(items.len() / 2 + 1),
		};
		sub.add_node(triangles, items, level);
		sub
	}

	fn add_node(&mut self, triangles: &[[Vec3; 3]], items: &mut [Item], level: usize) -> u32 {
		let slices = partition_wide(items, level);
		let boxes: Vec<_> = slices.iter().map(|part| held_bounds(part)).collect();
		let here = self.nodes.len();
		self.nodes.push(Node {
			min: wide_vec(boxes.iter().map(|box_b| box_b.min), Vec3::INFINITY),
			max: wide_vec(boxes.iter().map(|box_b| box_b.max), Vec3::NEG_INFINITY),
			children: [u32::MAX; WIDE],
		});

		#[cfg(feature = "host")]
		if level < PARALLEL_DEPTH && slices.iter().any(|part| part.len() >= PARALLEL_THRESHOLD) {
			self.attach_parallel(here, triangles, slices, level);

			return here as u32;
		}

		for (slot, part) in slices.into_iter().enumerate() {
			self.nodes[here].children[slot] = match part.len() {
				0..=WIDE => self.add_packet(triangles, part),
				_ => self.add_node(triangles, part, level + 1),
			};
		}

		here as u32
	}

	#[cfg(feature = "host")]
	fn attach_parallel(
		&mut self,
		here: usize,
		triangles: &[[Vec3; 3]],
		mut slices: Vec<&mut [Item]>,
		level: usize,
	) {
		let built: Vec<BuiltChild> = slices
			.par_iter_mut()
			.map(|part| build_child_branch(triangles, part, level + 1))
			.collect();

		for (slot, child) in built.into_iter().enumerate() {
			self.nodes[here].children[slot] = match child {
				BuiltChild::Leaf(packet) => {
					let idx = self.packets.len() as u32;
					self.packets.push(*packet);
					LEAF | idx
				}
				BuiltChild::Branch(sub) => self.merge(sub),
			};
		}
	}

	/// Relocates a parallel-built child subtree into this tree's flat node and packet pools.
	#[cfg(feature = "host")]
	fn merge(&mut self, sub: Self) -> u32 {
		let node_base = self.nodes.len() as u32;
		let packet_base = self.packets.len() as u32;

		for mut node in sub.nodes {
			offset_node_children(&mut node.children, node_base, packet_base);
			self.nodes.push(node);
		}

		self.packets.extend(sub.packets);
		node_base
	}

	fn add_packet(&mut self, triangles: &[[Vec3; 3]], items: &[Item]) -> u32 {
		let packet = make_packet(triangles, items);
		self.packets.push(packet);
		LEAF | (self.packets.len() - 1) as u32
	}
}

/// 4-wide SAH BVH over a closed oriented manifold collider mesh.
pub struct ColliderTree {
	name: String,
	nodes: Vec<Node>,
	packets: Vec<LeafPacket>,
	triangles: Vec<[Vec3; 3]>,
	pseudo: Vec<TriPseudoNormals>,
}

#[derive(Clone, Copy)]
struct BestClosest {
	dist_sq: f32,
	point: Vec3,
	feature: TriFeature,
	tri_index: u32,
}

struct ClosestCursor {
	stack: [(u32, f32); STACK],
	waiting: usize,
	best: BestClosest,
}

struct OverlapCursor<F> {
	bounds: [Vec3; 2],
	stack: [u32; STACK],
	waiting: usize,
	visitor: F,
}

impl ColliderTree {
	/// Builds a collider BVH from a closed outward-wound `Mesh`.
	pub fn from_mesh(name: impl Into<String>, mesh: &Mesh) -> Self {
		let triangles: Vec<[Vec3; 3]> = mesh
			.faces
			.iter()
			.map(|face| face.map(|corner| mesh.points[corner.point]))
			.collect();
		let pseudo = compute_pseudonormals(mesh);

		if triangles.is_empty() {
			return Self {
				name: name.into(),
				nodes: Vec::new(),
				packets: Vec::new(),
				triangles,
				pseudo,
			};
		}

		let all = Bounds::around(triangles.iter().flatten().copied());
		let room = Vec3::splat(ROOM * (all.max - all.min).max_element().max(MIN_EXTENT));
		let mut items: Vec<_> = triangles
			.iter()
			.zip(0_u32..)
			.map(|(corners, index)| {
				let Bounds { min, max } = Bounds::around(*corners);
				Item {
					bounds: Bounds {
						min: min - room,
						max: max + room,
					},
					middle: (min + max) * 0.5,
					index,
				}
			})
			.collect();
		let sub = Subtree::build(&triangles, &mut items, 0);

		Self {
			name: name.into(),
			nodes: sub.nodes,
			packets: sub.packets,
			triangles,
			pseudo,
		}
	}

	/// Collider identifier (for example `"body"` or `"chair"`).
	pub fn name(&self) -> &str {
		&self.name
	}

	/// Number of triangles indexed by this collider.
	pub const fn triangle_count(&self) -> usize {
		self.triangles.len()
	}

	/// Triangle coordinates by index.
	pub fn triangle(&self, index: usize) -> [Vec3; 3] {
		self.triangles[index]
	}

	/// Exact signed distance and outward push normal from `point` to this collider.
	pub fn signed_distance(&self, point: Vec3) -> SignedHit {
		if self.nodes.is_empty() {
			return SignedHit {
				signed_dist: f32::INFINITY,
				closest_point: Vec3::ZERO,
				push_normal: Vec3::Y,
				tri_index: u32::MAX,
			};
		}

		let query = splat_vec(point);
		let mut cursor = ClosestCursor {
			stack: [(0_u32, 0.0_f32); STACK],
			waiting: 1,
			best: BestClosest {
				dist_sq: f32::INFINITY,
				point: Vec3::ZERO,
				feature: TriFeature::Face,
				tri_index: u32::MAX,
			},
		};

		while cursor.waiting > 0 {
			cursor.waiting -= 1;
			let (node_idx, box_dist_sq) = cursor.stack[cursor.waiting];

			if box_dist_sq <= cursor.best.dist_sq {
				self.visit_closest(node_idx, point, &query, &mut cursor);
			}
		}

		self.finalize_signed_hit(point, cursor.best)
	}

	/// Evaluates 4-wide child AABB distances, scans leaf packets immediately to tighten
	/// `best.dist_sq`, and pushes remaining interior branches nearest-first onto the stack.
	fn visit_closest(&self, node_idx: u32, point: Vec3, query: &Wide, cursor: &mut ClosestCursor) {
		let node = &self.nodes[node_idx as usize];
		let dists = point_box_dist_sq(query, node).to_array();
		let mut pending = [(0_u32, 0.0_f32); WIDE];
		let mut count = 0;

		for (slot, &child_dist_sq) in dists.iter().enumerate() {
			let child = node.children[slot];

			if child == u32::MAX || child_dist_sq > cursor.best.dist_sq {
				continue;
			}

			if child & LEAF != 0 {
				Self::scan_packet(
					&self.packets[(child & !LEAF) as usize],
					point,
					&mut cursor.best,
				);
				continue;
			}

			pending[count] = (child, child_dist_sq);
			count += 1;
		}

		sort_descending(&mut pending[..count]);

		for &(child, near_sq) in &pending[..count] {
			if near_sq <= cursor.best.dist_sq {
				cursor.stack[cursor.waiting] = (child, near_sq);
				cursor.waiting += 1;
			}
		}
	}

	fn scan_packet(packet: &LeafPacket, point: Vec3, best: &mut BestClosest) {
		for lane in 0..usize::from(packet.count) {
			let candidate = closest_point_triangle(point, packet.corners[lane]);
			let tri_index = packet.tris[lane];
			let better = candidate.dist_sq < best.dist_sq
				|| (candidate.dist_sq == best.dist_sq && tri_index < best.tri_index);

			if better {
				*best = BestClosest {
					dist_sq: candidate.dist_sq,
					point: candidate.point,
					feature: candidate.feature,
					tri_index,
				};
			}
		}
	}

	fn finalize_signed_hit(&self, point: Vec3, best: BestClosest) -> SignedHit {
		let pseudo = &self.pseudo[best.tri_index as usize];
		let feature_normal = match best.feature {
			TriFeature::Face => pseudo.face,
			TriFeature::EdgeAb => pseudo.edges[0],
			TriFeature::EdgeBc => pseudo.edges[1],
			TriFeature::EdgeCa => pseudo.edges[2],
			TriFeature::VertexA => pseudo.verts[0],
			TriFeature::VertexB => pseudo.verts[1],
			TriFeature::VertexC => pseudo.verts[2],
		};

		let diff = point - best.point;
		let dist = best.dist_sq.sqrt();
		let inside = diff.dot(feature_normal) < 0.;
		let signed_dist = if inside { -dist } else { dist };
		let push_normal = if dist > PUSH_EPS {
			if inside { -diff / dist } else { diff / dist }
		} else {
			feature_normal.normalize_or_zero()
		};

		SignedHit {
			signed_dist,
			closest_point: best.point,
			push_normal,
			tri_index: best.tri_index,
		}
	}

	/// Visits every collider triangle whose AABB overlaps `[box_min, box_max]`.
	pub fn aabb_query(&self, box_min: Vec3, box_max: Vec3, visitor: impl FnMut(u32, [Vec3; 3])) {
		if self.nodes.is_empty() {
			return;
		}

		let qmin = splat_vec(box_min);
		let qmax = splat_vec(box_max);
		let mut cursor = OverlapCursor {
			bounds: [box_min, box_max],
			stack: [0_u32; STACK],
			waiting: 1,
			visitor,
		};

		while cursor.waiting > 0 {
			cursor.waiting -= 1;
			let node = &self.nodes[cursor.stack[cursor.waiting] as usize];
			let mask = box_overlap_mask(&qmin, &qmax, node);
			self.visit_overlap_node(node, mask, &mut cursor);
		}
	}

	fn visit_overlap_node<F: FnMut(u32, [Vec3; 3])>(
		&self,
		node: &Node,
		mask: u32,
		cursor: &mut OverlapCursor<F>,
	) {
		for slot in 0..WIDE {
			let child = node.children[slot];

			if (mask >> slot) & 1 == 0 || child == u32::MAX {
				continue;
			}

			if child & LEAF == 0 {
				cursor.stack[cursor.waiting] = child;
				cursor.waiting += 1;
				continue;
			}

			visit_packet_overlaps(
				&self.packets[(child & !LEAF) as usize],
				cursor.bounds,
				&mut cursor.visitor,
			);
		}
	}
}

fn visit_packet_overlaps(
	packet: &LeafPacket,
	[box_min, box_max]: [Vec3; 2],
	visitor: &mut impl FnMut(u32, [Vec3; 3]),
) {
	for lane in 0..usize::from(packet.count) {
		let tri = packet.corners[lane];
		let tmin = tri[0].min(tri[1]).min(tri[2]);
		let tmax = tri[0].max(tri[1]).max(tri[2]);

		if tmax.cmpge(box_min).all() && tmin.cmple(box_max).all() {
			visitor(packet.tris[lane], tri);
		}
	}
}

fn sort_descending(entries: &mut [(u32, f32)]) {
	for idx in 1..entries.len() {
		let key = entries[idx];
		let mut cursor = idx;

		while cursor > 0 && entries[cursor - 1].1 < key.1 {
			entries[cursor] = entries[cursor - 1];
			cursor -= 1;
		}

		entries[cursor] = key;
	}
}

/// Multi-collider collection (for example posed `body` + `chair`).
pub struct ColliderScene {
	pub body: ColliderTree,
	pub chair: ColliderTree,
}

impl ColliderScene {
	/// Builds deterministic BVHs for the posed body and chair collider meshes.
	pub fn new(body: &Mesh, chair: &Mesh) -> Self {
		Self {
			body: ColliderTree::from_mesh("body", body),
			chair: ColliderTree::from_mesh("chair", chair),
		}
	}

	/// Total triangle count across body and chair colliders.
	pub const fn total_triangles(&self) -> usize {
		self.body.triangle_count() + self.chair.triangle_count()
	}
}
