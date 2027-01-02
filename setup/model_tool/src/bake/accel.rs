//! High-poly 4-wide SAH BVH specialised for cage closest-hit projection and bounded-radius
//! ambient-occlusion shadow queries.
//!
//! Traversal is exact and deterministic across threads and `wasm32`: `any_hit` returns a
//! pure boolean for `(0, max_dist]`, and `closest_hit` breaks distance ties by the lowest
//! triangle index so output never depends on traversal order.
use crate::kernel::{Corner, Mesh};
use glam::{Vec3, Vec4};
#[cfg(feature = "host")]
use rayon::prelude::*;

/// Four children per node and four triangles per leaf packet.
const WIDE: usize = 4;
/// Candidate split positions per axis during SAH binning.
const BINS: usize = 16;
/// Maximum depth using binned SAH before falling back to midpoint halving.
const SPLIT_BY_COST: usize = 24;
/// Fixed traversal stack capacity (depth <= 56, pushing up to 3 siblings per level).
const STACK: usize = (WIDE - 1) * (SPLIT_BY_COST + 32) + 1;
/// Box expansion fraction of overall mesh extent to prevent rounding misses.
const ROOM: f32 = 1e-4;
/// Minimum non-zero box padding floor for degenerate tiny meshes.
const MIN_EXTENT: f32 = 1e-4;
/// Conservative slab far-plane slack for floating-point rounding.
const LATER: f32 = 1. + 4. * f32::EPSILON;
/// Smallest non-zero direction component to avoid division by zero.
const LEAST: f32 = 1e-30;
/// Bit flag distinguishing leaf packets from interior nodes.
const LEAF: u32 = 1 << 31;
/// Minimum determinant magnitude for non-parallel Möller–Trumbore tests.
const ALONG: f32 = 1e-12;
/// Minimum subtree size that justifies parallel construction on host.
#[cfg(feature = "host")]
const PARALLEL_THRESHOLD: usize = 4096;
/// Maximum depth at which top-level subtrees are fanned out across threads.
#[cfg(feature = "host")]
const PARALLEL_DEPTH: usize = 2;

type Wide = [Vec4; 3];

fn dot(first: &Wide, second: &Wide) -> Vec4 {
	first[0] * second[0] + first[1] * second[1] + first[2] * second[2]
}

fn cross(first: &Wide, second: &Wide) -> Wide {
	[
		first[1] * second[2] - second[1] * first[2],
		first[2] * second[0] - second[2] * first[0],
		first[0] * second[1] - second[0] * first[1],
	]
}

fn minus(first: &Wide, second: &Wide) -> Wide {
	std::array::from_fn(|axis| first[axis] - second[axis])
}

fn splat(vector: Vec3) -> Wide {
	vector.to_array().map(Vec4::splat)
}

fn wide(vectors: impl Iterator<Item = Vec3>, fallback: Vec3) -> Wide {
	let mut packed = [fallback; WIDE];

	for (place, vector) in packed.iter_mut().zip(vectors) {
		*place = vector;
	}

	[0, 1, 2].map(|axis| Vec4::from_array(packed.map(|vector| vector[axis])))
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
	planes: [Wide; 2],
	children: [u32; WIDE],
}

/// Compact 4-triangle leaf packet kept separate from vertex normals so AO shadow rays
/// scan only geometry coordinates.
#[derive(Clone, Copy)]
struct Packet {
	corner: Wide,
	first: Wide,
	second: Wide,
}

/// Closest intersection found along a cage projection ray.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceHit {
	pub dist: f32,
	pub pos: Vec3,
	pub smooth_normal: Vec3,
	pub geom_normal: Vec3,
	pub tri_index: u32,
}

/// Raw closest hit inside one packet before normal interpolation.
#[derive(Clone, Copy)]
struct RawHit {
	dist: f32,
	bary_b: f32,
	bary_c: f32,
	tri_index: u32,
}

impl Packet {
	fn any_hit(&self, beam: &Beam, max_dist: Vec4) -> bool {
		let cross_ray = cross(&beam.ray, &self.second);
		let det = dot(&self.first, &cross_ray);
		let valid_det = det.abs().cmpge(Vec4::splat(ALONG));

		if !valid_det.any() {
			return false;
		}

		let inv_det = Vec4::ONE / det;
		let delta = minus(&beam.origin, &self.corner);
		let weight_b = dot(&delta, &cross_ray) * inv_det;
		let valid_b = valid_det & weight_b.cmpge(Vec4::ZERO) & weight_b.cmple(Vec4::ONE);

		if !valid_b.any() {
			return false;
		}

		let cross_delta = cross(&delta, &self.first);
		let weight_c = dot(&beam.ray, &cross_delta) * inv_det;
		let away = dot(&self.second, &cross_delta) * inv_det;
		let inside = valid_b & weight_c.cmpge(Vec4::ZERO) & (weight_b + weight_c).cmple(Vec4::ONE);

		(inside & away.cmpgt(Vec4::ZERO) & away.cmple(max_dist)).any()
	}

	fn closest_hit(&self, tris: [u32; WIDE], beam: &Beam, best: &mut Option<RawHit>, max_t: f32) {
		let cross_ray = cross(&beam.ray, &self.second);
		let det = dot(&self.first, &cross_ray);
		let valid_det = det.abs().cmpge(Vec4::splat(ALONG));

		if !valid_det.any() {
			return;
		}

		let inv_det = Vec4::ONE / det;
		let delta = minus(&beam.origin, &self.corner);
		let weight_b = dot(&delta, &cross_ray) * inv_det;
		let valid_b = valid_det & weight_b.cmpge(Vec4::ZERO) & weight_b.cmple(Vec4::ONE);

		if !valid_b.any() {
			return;
		}

		let cross_delta = cross(&delta, &self.first);
		let weight_c = dot(&beam.ray, &cross_delta) * inv_det;
		let away = dot(&self.second, &cross_delta) * inv_det;
		let inside = valid_b
			& weight_c.cmpge(Vec4::ZERO)
			& (weight_b + weight_c).cmple(Vec4::ONE)
			& away.cmpge(Vec4::ZERO)
			& away.cmple(Vec4::splat(max_t));
		let mask = inside.bitmask();

		if mask == 0 {
			return;
		}

		let lane_hits = LaneHits {
			mask,
			tris,
			dists: away.to_array(),
			bary_b: weight_b.to_array(),
			bary_c: weight_c.to_array(),
		};

		update_best_lanes(&lane_hits, best);
	}
}

struct LaneHits {
	mask: u32,
	tris: [u32; WIDE],
	dists: [f32; WIDE],
	bary_b: [f32; WIDE],
	bary_c: [f32; WIDE],
}

fn update_best_lanes(hits: &LaneHits, best: &mut Option<RawHit>) {
	for lane in 0..WIDE {
		if (hits.mask >> lane) & 1 == 0 || hits.tris[lane] == u32::MAX {
			continue;
		}

		let candidate = RawHit {
			dist: hits.dists[lane],
			bary_b: hits.bary_b[lane],
			bary_c: hits.bary_c[lane],
			tri_index: hits.tris[lane],
		};
		let nearer = best.is_none_or(|prev| {
			candidate.dist < prev.dist
				|| (candidate.dist == prev.dist && candidate.tri_index < prev.tri_index)
		});

		if nearer {
			*best = Some(candidate);
		}
	}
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

fn cheapest(items: &[Item], middles: Bounds, axis: usize) -> Option<(f32, Scale, usize)> {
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
		let splits = prefix.0 > 0 && prefix.0 < items.len();

		if splits && best.is_none_or(|(least, _)| cost < least) {
			best = Some((cost, slot));
		}
	}

	best.map(|(cost, slot)| (cost, scale, slot))
}

/// Deterministic in-place Lomuto partition returning the count of elements satisfying `left`.
fn partition_in_place(items: &mut [Item], left: impl Fn(&Item) -> bool) -> usize {
	let mut cursor = 0;

	for index in 0..items.len() {
		if left(&items[index]) {
			items.swap(cursor, index);
			cursor += 1;
		}
	}

	cursor
}

/// Splits `items` by minimum SAH cost while shallow, falling back to midpoint halving once
/// deep so no degenerate triangle distribution can overflow the fixed traversal stack.
fn split(items: &mut [Item], level: usize) -> usize {
	let middles = Bounds::around(items.iter().map(|item| item.middle));
	let best = (0..3)
		.filter_map(|axis| cheapest(items, middles, axis))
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

fn held(items: &[Item]) -> Bounds {
	items
		.iter()
		.fold(Bounds::NONE, |all, item| all.with(item.bounds))
}

fn parts(items: &mut [Item], level: usize) -> Vec<&mut [Item]> {
	let mut groups = vec![items];
	let cost = |part: &[Item]| part.len() as f32 * held(part).area();

	while groups.len() < WIDE {
		let dearest = (0..groups.len())
			.filter(|&slot| groups[slot].len() > WIDE)
			.max_by(|&first, &second| cost(groups[first]).total_cmp(&cost(groups[second])));
		let Some(slot) = dearest else {
			break;
		};
		let part = groups.remove(slot);
		let middle = split(part, level);
		let (near, far) = part.split_at_mut(middle);
		groups.insert(slot, far);
		groups.insert(slot, near);
	}

	groups
}

#[cfg(feature = "host")]
enum BuiltChild {
	Leaf(Packet, [u32; WIDE]),
	Branch(Subtree),
}

struct Subtree {
	nodes: Vec<Node>,
	packets: Vec<Packet>,
	packet_tris: Vec<[u32; WIDE]>,
}

impl Subtree {
	fn build(triangles: &[[Vec3; 3]], items: &mut [Item], level: usize) -> Self {
		let mut sub = Self {
			nodes: Vec::with_capacity(items.len() / 2 + 1),
			packets: Vec::with_capacity(items.len() / 2 + 1),
			packet_tris: Vec::with_capacity(items.len() / 2 + 1),
		};
		sub.add_node(triangles, items, level);
		sub
	}

	fn add_node(&mut self, triangles: &[[Vec3; 3]], items: &mut [Item], level: usize) -> u32 {
		let slices = parts(items, level);
		let bounds: Vec<_> = slices.iter().map(|part| held(part)).collect();
		let here = self.nodes.len();
		self.nodes.push(Node {
			planes: [
				wide(
					bounds.iter().map(|box_bounds| box_bounds.min),
					Vec3::INFINITY,
				),
				wide(
					bounds.iter().map(|box_bounds| box_bounds.max),
					Vec3::NEG_INFINITY,
				),
			],
			children: [0; WIDE],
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
			.map(|part| build_child(triangles, part, level + 1))
			.collect();

		for (slot, child) in built.into_iter().enumerate() {
			self.nodes[here].children[slot] = self.append_child(child);
		}
	}

	#[cfg(feature = "host")]
	fn append_child(&mut self, child: BuiltChild) -> u32 {
		match child {
			BuiltChild::Leaf(packet, tris) => {
				let idx = self.packets.len() as u32;
				self.packets.push(packet);
				self.packet_tris.push(tris);
				LEAF | idx
			}
			BuiltChild::Branch(sub) => self.merge(sub),
		}
	}

	#[cfg(feature = "host")]
	fn merge(&mut self, sub: Self) -> u32 {
		let node_base = self.nodes.len() as u32;
		let packet_base = self.packets.len() as u32;

		for mut node in sub.nodes {
			offset_children(&mut node.children, node_base, packet_base);
			self.nodes.push(node);
		}

		self.packets.extend(sub.packets);
		self.packet_tris.extend(sub.packet_tris);
		node_base
	}

	fn add_packet(&mut self, triangles: &[[Vec3; 3]], items: &[Item]) -> u32 {
		let (packet, tris) = make_packet(triangles, items);
		self.packets.push(packet);
		self.packet_tris.push(tris);
		LEAF | (self.packets.len() - 1) as u32
	}
}

#[cfg(feature = "host")]
fn build_child(triangles: &[[Vec3; 3]], part: &mut [Item], level: usize) -> BuiltChild {
	if part.len() <= WIDE {
		let (packet, tris) = make_packet(triangles, part);
		BuiltChild::Leaf(packet, tris)
	} else {
		BuiltChild::Branch(Subtree::build(triangles, part, level))
	}
}

#[cfg(feature = "host")]
fn offset_children(children: &mut [u32; WIDE], node_base: u32, packet_base: u32) {
	for child in children {
		*child = if *child & LEAF == 0 {
			*child + node_base
		} else {
			LEAF | ((*child & !LEAF) + packet_base)
		};
	}
}

fn make_packet(triangles: &[[Vec3; 3]], items: &[Item]) -> (Packet, [u32; WIDE]) {
	let corners = items.iter().map(|item| triangles[item.index as usize]);
	let packet = Packet {
		corner: wide(corners.clone().map(|[first, ..]| first), Vec3::ZERO),
		first: wide(
			corners.clone().map(|[first, second, _]| second - first),
			Vec3::ZERO,
		),
		second: wide(corners.map(|[first, _, third]| third - first), Vec3::ZERO),
	};
	let mut tris = [u32::MAX; WIDE];

	for (slot, item) in tris.iter_mut().zip(items) {
		*slot = item.index;
	}

	(packet, tris)
}

struct Beam {
	origin: Wide,
	ray: Wide,
	inverse: Wide,
	first: [usize; 3],
}

impl Beam {
	fn new(origin: Vec3, ray: Vec3) -> Self {
		let inverse = ray.to_array().map(|part| {
			let least = LEAST.copysign(part);
			(if part.abs() < LEAST { least } else { part }).recip()
		});
		Self {
			origin: splat(origin),
			ray: splat(ray),
			inverse: inverse.map(Vec4::splat),
			first: inverse.map(|part| usize::from(part < 0.)),
		}
	}

	fn slab_times(&self, node: &Node, max_dist: Vec4) -> (Vec4, u32) {
		let reach = |far: usize| -> Wide {
			std::array::from_fn(|axis| {
				let plane = node.planes[self.first[axis] ^ far][axis];
				(plane - self.origin[axis]) * self.inverse[axis]
			})
		};
		let (near, far) = (reach(0), reach(1));
		let enters = near[0].max(near[1]).max(near[2]).max(Vec4::ZERO);
		let leaves = far[0].min(far[1]).min(far[2]).min(max_dist);
		let mask = enters.cmple(leaves * LATER).bitmask();
		(enters, mask)
	}
}

/// High-poly spatial acceleration tree for cage closest-hit and bounded-radius AO queries.
pub struct BakeTree {
	nodes: Vec<Node>,
	packets: Vec<Packet>,
	packet_tris: Vec<[u32; WIDE]>,
	face_normals: Vec<[Vec3; 3]>,
	geom_normals: Vec<Vec3>,
}

impl BakeTree {
	/// Builds a bake tree directly from a shaded `Mesh`.
	pub fn from_mesh(mesh: &Mesh) -> Self {
		let triangles: Vec<[Vec3; 3]> = mesh
			.faces
			.iter()
			.map(|face: &[Corner; 3]| face.map(|corner| mesh.points[corner.point]))
			.collect();
		let normals: Vec<[Vec3; 3]> = mesh
			.faces
			.iter()
			.map(|face: &[Corner; 3]| face.map(|corner| mesh.normals[corner.point]))
			.collect();
		Self::new(&triangles, &normals)
	}

	/// Builds a bake tree from triangle positions and per-corner smooth normals.
	pub fn new(triangles: &[[Vec3; 3]], face_normals: &[[Vec3; 3]]) -> Self {
		assert_eq!(triangles.len(), face_normals.len());
		let geom_normals = triangles
			.iter()
			.map(|&[first, second, third]| {
				(second - first).cross(third - first).normalize_or_zero()
			})
			.collect();

		if triangles.is_empty() {
			return Self {
				nodes: Vec::new(),
				packets: Vec::new(),
				packet_tris: Vec::new(),
				face_normals: Vec::new(),
				geom_normals,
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
		let sub = Subtree::build(triangles, &mut items, 0);
		Self {
			nodes: sub.nodes,
			packets: sub.packets,
			packet_tris: sub.packet_tris,
			face_normals: face_normals.to_vec(),
			geom_normals,
		}
	}

	/// Number of triangles indexed by this tree.
	pub const fn triangle_count(&self) -> usize {
		self.face_normals.len()
	}

	/// Returns `true` if the ray intersects any triangle strictly within `(0, max_dist]`.
	pub fn any_hit(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> bool {
		if self.nodes.is_empty() || !max_dist.is_finite() || max_dist <= 0. {
			return false;
		}

		let beam = Beam::new(origin, dir);
		let max_vec = Vec4::splat(max_dist);
		let mut stack = [0_u32; STACK];
		let mut waiting = 1;

		while waiting > 0 {
			waiting -= 1;

			if self.visit_any_node(stack[waiting], &beam, max_vec, &mut stack, &mut waiting) {
				return true;
			}
		}

		false
	}

	fn visit_any_node(
		&self,
		node_idx: u32,
		beam: &Beam,
		max_vec: Vec4,
		stack: &mut [u32; STACK],
		waiting: &mut usize,
	) -> bool {
		let node = &self.nodes[node_idx as usize];
		let (_, mask) = beam.slab_times(node, max_vec);

		for slot in 0..WIDE {
			if (mask >> slot) & 1 == 0 {
				continue;
			}

			let child = node.children[slot];

			if child & LEAF == 0 {
				stack[*waiting] = child;
				*waiting += 1;
				continue;
			}

			if self.packets[(child & !LEAF) as usize].any_hit(beam, max_vec) {
				return true;
			}
		}

		false
	}

	/// Finds the nearest intersection in `[0, max_dist]` along `(origin, dir)`, breaking
	/// distance ties deterministically by lowest triangle index.
	pub fn closest_hit(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<SurfaceHit> {
		if self.nodes.is_empty() || !max_dist.is_finite() || max_dist < 0. {
			return None;
		}

		let beam = Beam::new(origin, dir);
		let mut best: Option<RawHit> = None;
		let mut best_dist = max_dist;
		let mut stack = [(0_u32, 0.0_f32); STACK];
		let mut waiting = 1;

		while waiting > 0 {
			waiting -= 1;
			let (node_idx, near_dist) = stack[waiting];

			if near_dist > best_dist * LATER {
				continue;
			}

			let (pending, count) =
				self.visit_closest_node(node_idx, &beam, &mut best, &mut best_dist);
			push_near_branches(&pending[..count], best_dist, &mut stack, &mut waiting);
		}

		best.map(|hit| self.resolve_hit(origin, dir, hit))
	}

	fn visit_closest_node(
		&self,
		node_idx: u32,
		beam: &Beam,
		best: &mut Option<RawHit>,
		best_dist: &mut f32,
	) -> ([(u32, f32); WIDE], usize) {
		let node = &self.nodes[node_idx as usize];
		let (enters, mask) = beam.slab_times(node, Vec4::splat(*best_dist));
		let enter_arr = enters.to_array();
		let mut pending = [(0_u32, 0.0_f32); WIDE];
		let mut count = 0;

		for (slot, &enter_dist) in enter_arr.iter().enumerate() {
			if (mask >> slot) & 1 == 0 {
				continue;
			}

			let child = node.children[slot];

			if child & LEAF == 0 {
				pending[count] = (child, enter_dist);
				count += 1;
				continue;
			}

			let idx = (child & !LEAF) as usize;
			self.packets[idx].closest_hit(self.packet_tris[idx], beam, best, *best_dist);

			if let Some(hit) = *best {
				*best_dist = hit.dist;
			}
		}

		sort_descending(&mut pending[..count]);
		(pending, count)
	}

	fn resolve_hit(&self, origin: Vec3, dir: Vec3, hit: RawHit) -> SurfaceHit {
		let idx = hit.tri_index as usize;
		let [norm_a, norm_b, norm_c] = self.face_normals[idx];
		let weight_a = 1. - hit.bary_b - hit.bary_c;
		let smooth =
			(norm_a * weight_a + norm_b * hit.bary_b + norm_c * hit.bary_c).normalize_or_zero();
		let raw_geom = self.geom_normals[idx];

		let geom_normal = if raw_geom.dot(smooth) < 0. {
			-raw_geom
		} else {
			raw_geom
		};
		let smooth_normal = if smooth.length_squared() > 0. {
			smooth
		} else {
			geom_normal
		};

		SurfaceHit {
			dist: hit.dist,
			pos: origin + dir * hit.dist,
			smooth_normal,
			geom_normal,
			tri_index: hit.tri_index,
		}
	}
}

/// Pushes farthest children first so the nearest branch pops first off the LIFO stack.
fn push_near_branches(
	pending: &[(u32, f32)],
	best_dist: f32,
	stack: &mut [(u32, f32); STACK],
	waiting: &mut usize,
) {
	for &(child, near) in pending {
		if near <= best_dist * LATER {
			stack[*waiting] = (child, near);
			*waiting += 1;
		}
	}
}

/// Insertion sort of up to 4 `(child, distance)` entries, descending by distance.
fn sort_descending(entries: &mut [(u32, f32)]) {
	for i in 1..entries.len() {
		let mut cursor = i;

		while cursor > 0 && entries[cursor].1 > entries[cursor - 1].1 {
			entries.swap(cursor, cursor - 1);
			cursor -= 1;
		}
	}
}
