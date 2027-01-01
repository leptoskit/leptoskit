//! A tree of boxes, so that a ray looks at the few triangles near its way and
//! not at all of them.
//!
//! [`BoxTree`] is the tree itself, for anything that has bounds. It is split
//! by the surface area heuristic (SAH) in eight bins, and goes through itself
//! without allocating. Every model has one for each of its primitives, from
//! when it loads, for picking.

use std::ops::Range;

use glam::Vec3;

use crate::asset::Aabb;
use crate::asset::Vertex;
use crate::raycast::ray_box;
use crate::raycast::ray_triangle;

/// Primitives with at most this many triangles skip tree construction and
/// test their triangles directly in local space.
const MIN_BVH_TRIANGLES: usize = 16;
/// As many things as this are not split any further.
const LEAF_THRESHOLD: usize = 4;
/// As many as this stay together when no split is worth it.
const LARGEST_LEAF: usize = 8;
/// Number of spatial SAH bins evaluated along each axis.
const SAH_BINS: usize = 8;
/// From this many splits down, each one halves what is left, whatever it
/// costs, so that no tree is deeper than [`DEEPEST`].
const HALVES_FROM: usize = 32;
/// How many splits there are at most between the whole and any part of it.
const DEEPEST: usize = 64;

/// One box of a tree, in 32 bytes.
///
/// When `count` is 0, it is split into the boxes at `left_or_first` and right
/// after it. Otherwise it holds `count` things from `left_or_first` on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Node {
	min: [f32; 3],
	left_or_first: u32,
	max: [f32; 3],
	count: u32,
}

impl Node {
	const fn items(&self) -> Range<usize> {
		let first = self.left_or_first as usize;
		first..first + self.count as usize
	}
}

/// Boxes in boxes, down to a few things each.
///
/// It knows the things only by their place in the order that
/// [`new`](Self::new) returns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoxTree {
	nodes: Vec<Node>,
}

impl BoxTree {
	/// A tree over things that lie between these corners, the lowest and the
	/// highest. Also returns the order to put the things in: the first in
	/// line is the one with the number that comes first.
	#[must_use]
	pub fn new(corners: impl IntoIterator<Item = [Vec3; 2]>) -> (Self, Vec<u32>) {
		let corners = corners.into_iter().enumerate();
		let mut items: Vec<Item> = corners
			.map(|(index, [min, max])| Item {
				index: index as u32,
				bounds: Aabb { min, max },
				middle: (min + max) * 0.5,
			})
			.collect();

		if items.is_empty() {
			return (Self::default(), Vec::new());
		}

		let mut nodes = Vec::with_capacity(items.len());
		nodes.push(Node::default());
		let everything = 0..items.len();
		split(&mut nodes, &mut items, 0, everything, 0);
		nodes.shrink_to_fit();

		(
			Self { nodes },
			items.iter().map(|item| item.index).collect(),
		)
	}

	/// Whether there is nothing in it.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		self.nodes.is_empty()
	}

	/// The lowest and the highest corner of everything in it.
	#[must_use]
	pub fn corners(&self) -> [Vec3; 2] {
		self.nodes.first().map_or([Vec3::ZERO; 2], |root| {
			[Vec3::from(root.min), Vec3::from(root.max)]
		})
	}

	/// How many bytes it takes.
	#[must_use]
	pub const fn size(&self) -> usize {
		size_of::<Node>() * self.nodes.len()
	}

	/// Shows `found` the things in every box that is no further than
	/// `furthest`, the nearer boxes first.
	///
	/// `distance` says how far a box is, from its lowest and highest corner,
	/// or [`f32::INFINITY`] when it is of no interest. `found` gets places in
	/// the order that [`new`](Self::new) returned, and returns how far a box is
	/// still of interest, which may be less each time.
	pub fn visit(
		&self,
		furthest: f32,
		distance: impl Fn(Vec3, Vec3) -> f32,
		mut found: impl FnMut(Range<usize>) -> f32,
	) {
		let away = |node: &Node| distance(Vec3::from(node.min), Vec3::from(node.max));
		let mut furthest = furthest.min(f32::MAX);
		let mut waiting = [(0_u32, 0.0_f32); DEEPEST + 1];
		let mut count = 0;

		if let Some(root) = self.nodes.first() {
			waiting[0] = (0, away(root));
			count = 1;
		}

		while count > 0 {
			count -= 1;
			let (index, at) = waiting[count];

			if at > furthest {
				continue;
			}

			let mut node = &self.nodes[index as usize];

			while node.count == 0 {
				let left = node.left_or_first;
				let pair = [left, left + 1].map(|child| (child, away(&self.nodes[child as usize])));
				let [near, far] = if pair[0].1 <= pair[1].1 {
					pair
				} else {
					[pair[1], pair[0]]
				};

				if far.1 <= furthest {
					waiting[count] = far;
					count += 1;
				}

				if near.1 > furthest {
					break;
				}

				node = &self.nodes[near.0 as usize];
			}

			if node.count > 0 {
				furthest = found(node.items()).min(furthest);
			}
		}
	}

	/// Its boxes as numbers to store, eight for each, and back with
	/// [`from_words`](Self::from_words).
	pub fn words(&self) -> impl ExactSizeIterator<Item = [u32; 8]> {
		self.nodes.iter().map(|node| {
			let [min, max] = [node.min, node.max].map(|corner| corner.map(f32::to_bits));

			[
				min[0],
				min[1],
				min[2],
				node.left_or_first,
				max[0],
				max[1],
				max[2],
				node.count,
			]
		})
	}

	/// A tree over `items` things from its [`words`](Self::words). `None` when
	/// they are not those of a tree that can be gone through: each box is in
	/// one other, the first is in none, and all their corners are finite.
	#[must_use]
	pub fn from_words(words: impl IntoIterator<Item = [u32; 8]>, items: usize) -> Option<Self> {
		let corner = |x, y, z| [x, y, z].map(f32::from_bits);
		let nodes: Vec<Node> = words
			.into_iter()
			.map(|[a, b, c, left_or_first, x, y, z, count]| Node {
				min: corner(a, b, c),
				left_or_first,
				max: corner(x, y, z),
				count,
			})
			.collect();
		let mut depths = vec![0; nodes.len()];

		for (index, node) in nodes.iter().enumerate() {
			let is_finite = node.min.iter().chain(&node.max).all(|at| at.is_finite());
			// Whatever a box is in comes before it, so its depth is known here.
			let is_in_one = index == 0 || depths[index] > 0;

			if !is_finite || !is_in_one {
				return None;
			}

			if node.count > 0 {
				let end = u64::from(node.left_or_first) + u64::from(node.count);

				if end > items as u64 {
					return None;
				}

				continue;
			}

			// The two halves of a box come after it, so there is no way round,
			// and are in no other, so there is one way to each.
			let left = node.left_or_first as usize;
			let depth = depths[index] + 1;
			let halves = depths.get_mut(left..left.checked_add(2)?)?;

			if left <= index || depth > DEEPEST || halves.iter().any(|depth| *depth > 0) {
				return None;
			}

			halves.fill(depth);
		}

		Some(Self { nodes })
	}
}

/// Something in a tree, while it is built.
#[derive(Clone, Copy)]
struct Item {
	index: u32,
	bounds: Aabb,
	middle: Vec3,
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

	fn with(self, other: Self) -> Self {
		Self {
			bounds: self.bounds.union(other.bounds),
			count: self.count + other.count,
		}
	}

	/// How much it costs to look into it: something for each thing in it, as
	/// often as a ray comes by.
	fn cost(&self) -> f32 {
		surface_area(&self.bounds) * self.count as f32
	}
}

/// How the things along an axis are sorted into bins.
#[derive(Clone, Copy)]
struct Bins {
	axis: usize,
	from: f32,
	/// How many there are to a metre.
	scale: f32,
}

impl Bins {
	fn of(self, item: &Item) -> usize {
		let along = (item.middle[self.axis] - self.from) * self.scale;
		(along as usize).min(SAH_BINS - 1)
	}
}

#[inline]
fn surface_area(bounds: &Aabb) -> f32 {
	if bounds.is_empty() {
		return 0.0;
	}

	let d = bounds.max - bounds.min;
	2.0 * (d.x * d.y + d.y * d.z + d.z * d.x)
}

/// Fills in the node at `index` for the things in `range`, and splits them on.
fn split(
	nodes: &mut Vec<Node>,
	items: &mut [Item],
	index: usize,
	range: Range<usize>,
	depth: usize,
) {
	let mut bounds = Aabb::EMPTY;
	let mut middles = Aabb::EMPTY;

	for item in &items[range.clone()] {
		bounds = bounds.union(item.bounds);
		middles.grow(item.middle);
	}

	let count = range.len();
	let plane = (count > LEAF_THRESHOLD && depth < HALVES_FROM)
		.then(|| best_plane(&items[range.clone()], &bounds, &middles))
		.flatten();
	let is_leaf = count <= LEAF_THRESHOLD || (plane.is_none() && count <= LARGEST_LEAF);
	let left = nodes.len() as u32;
	nodes[index] = Node {
		min: bounds.min.to_array(),
		left_or_first: if is_leaf { range.start as u32 } else { left },
		max: bounds.max.to_array(),
		count: if is_leaf { count as u32 } else { 0 },
	};

	if is_leaf {
		return;
	}

	let middle = range.start + divide(&mut items[range.clone()], plane, &middles);
	nodes.extend([Node::default(); 2]);
	split(nodes, items, left as usize, range.start..middle, depth + 1);
	split(
		nodes,
		items,
		left as usize + 1,
		middle..range.end,
		depth + 1,
	);
}

/// Puts what is in the bins below `plane` first, or the lower half when there
/// is none, and returns how many that are.
fn divide(items: &mut [Item], plane: Option<(Bins, usize)>, middles: &Aabb) -> usize {
	let Some((bins, plane)) = plane else {
		let half = items.len() / 2;
		let axis = (middles.max - middles.min).max_position();
		items.select_nth_unstable_by(half, |a, b| a.middle[axis].total_cmp(&b.middle[axis]));

		return half;
	};

	let (mut below, mut end) = (0, items.len());

	while below < end {
		if bins.of(&items[below]) < plane {
			below += 1;
		} else {
			end -= 1;
			items.swap(below, end);
		}
	}

	below
}

/// The bins to split `items` by, and the first one of the upper part, if that
/// is cheaper than to look at all of them. There is something in both parts.
fn best_plane(items: &[Item], bounds: &Aabb, middles: &Aabb) -> Option<(Bins, usize)> {
	let area = surface_area(bounds);
	let mut best = None;
	let mut least = items.len() as f32;

	if area <= 1.0e-12 {
		return None;
	}

	for axis in 0..3 {
		let from = middles.min[axis];
		let span = middles.max[axis] - from;

		if span <= 1.0e-6 {
			continue;
		}

		let mut bins = [Bin::EMPTY; SAH_BINS];
		let sorted = Bins {
			axis,
			from,
			scale: SAH_BINS as f32 / span,
		};

		for item in items {
			let bin = sorted.of(item);
			bins[bin] = bins[bin].with(Bin {
				bounds: item.bounds,
				count: 1,
			});
		}

		// What is on the upper side of each plane, from the last one down.
		let mut above = [Bin::EMPTY; SAH_BINS + 1];

		for bin in (0..SAH_BINS).rev() {
			above[bin] = above[bin + 1].with(bins[bin]);
		}

		let mut below = Bin::EMPTY;

		for plane in 1..SAH_BINS {
			below = below.with(bins[plane - 1]);
			let above = above[plane];
			let cost = 0.5 + (below.cost() + above.cost()) / area;

			if below.count > 0 && above.count > 0 && cost < least {
				least = cost;
				best = Some((sorted, plane));
			}
		}
	}

	best
}

/// Flat SAH-BVH over one primitive's local-space triangles.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MeshBvh {
	tree: BoxTree,
	/// Indices of triangles (`0..tri_count`), partitioned in leaf order.
	tri_indices: Vec<u32>,
}

impl MeshBvh {
	/// Builds a flat SAH-BVH over `indices` (triangle list referencing
	/// `vertices[base_vertex..]`). Returns an empty BVH for tiny meshes
	/// (`<= 16` triangles) where direct local-space scanning is already optimal.
	#[must_use]
	pub fn build(vertices: &[Vertex], base_vertex: u32, indices: &[u32]) -> Self {
		if indices.len() / 3 <= MIN_BVH_TRIANGLES {
			return Self::default();
		}

		let base = base_vertex as usize;
		let corners = indices.as_chunks::<3>().0.iter().map(|triangle| {
			let [a, b, c] =
				triangle.map(|index| Vec3::from(vertices[base + index as usize].position));

			[a.min(b).min(c), a.max(b).max(c)]
		});
		let (tree, tri_indices) = BoxTree::new(corners);

		Self { tree, tri_indices }
	}

	/// Whether a BVH tree was built (false for tiny meshes).
	#[inline]
	pub const fn is_empty(&self) -> bool {
		self.tree.is_empty()
	}

	/// The nearest triangle a ray in primitive local space meets within
	/// `max_t`, and where. `vertices` start with the primitive's own, and
	/// `indices` are its own.
	pub fn raycast(
		&self,
		origin: Vec3,
		direction: Vec3,
		max_t: f32,
		vertices: &[Vertex],
		indices: &[u32],
	) -> Option<(f32, [Vec3; 3])> {
		let inverse = direction.recip();
		let mut nearest = max_t;
		let mut hit = None;
		let triangles = indices.as_chunks::<3>().0;
		let position = |index: u32| Vec3::from(vertices[index as usize].position);
		let distance =
			|min, max| ray_box(origin, inverse, &Aabb { min, max }, max_t).unwrap_or(f32::INFINITY);

		self.tree.visit(max_t, distance, |places| {
			for index in &self.tri_indices[places] {
				let [a, b, c] = triangles[*index as usize];
				let corners = [position(a), position(b), position(c)];

				if let Some(t) = ray_triangle(origin, direction, corners)
					&& t <= nearest
				{
					nearest = t;
					hit = Some(corners);
				}
			}

			nearest
		});

		hit.map(|corners| (nearest, corners))
	}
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
		let hit = bvh.raycast(origin, dir, 100.0, &vertices, &indices);
		let (t, _) = hit.expect("should hit grid");
		assert!((t - 5.0).abs() < 1e-4, "expected t=5.0, got {t}");

		// Ray missing the grid returns None.
		let miss = bvh.raycast(Vec3::new(50.0, 50.0, 5.0), dir, 100.0, &vertices, &indices);
		assert!(miss.is_none());
	}

	/// Boxes at random, from tiny to large, and some all in one place.
	fn boxes(count: usize) -> Vec<[Vec3; 2]> {
		let mut state = 1_u64;
		let mut roll = |most: f32| {
			state = state
				.wrapping_mul(0x5851_f42d_4c95_7f2d)
				.wrapping_add(0x1405_7b7e_f767_814f);
			(state >> 40) as f32 / (1_u64 << 24) as f32 * most
		};

		(0..count)
			.map(|index| {
				let from = if index % 5 == 0 {
					Vec3::ONE
				} else {
					Vec3::new(roll(50.0), roll(5.0), roll(50.0))
				};
				let size = [0.01, 1.0, 20.0][index % 3];
				[from, from + Vec3::new(roll(size), roll(size), roll(size))]
			})
			.collect()
	}

	/// How far a box is from the origin.
	fn away(min: Vec3, max: Vec3) -> f32 {
		min.max(-max).max(Vec3::ZERO).length()
	}

	#[test]
	fn everything_is_in_the_tree_once_and_in_its_boxes() {
		for count in [0, 1, 4, 5, 9, 1_000] {
			let boxes = boxes(count);
			let (tree, order) = BoxTree::new(boxes.iter().copied());
			let mut sorted = order.clone();
			sorted.sort_unstable();
			assert!(sorted.into_iter().eq(0..count as u32));
			assert_eq!(tree.is_empty(), count == 0);

			let mut seen = Vec::new();
			tree.visit(f32::INFINITY, away, |places| {
				seen.extend(places);
				f32::INFINITY
			});
			seen.sort_unstable();
			assert!(seen.into_iter().eq(0..count));

			for node in tree.nodes.iter().filter(|node| node.count > 0) {
				for place in node.items() {
					let [min, max] = boxes[order[place] as usize];
					assert!(min.cmpge(Vec3::from(node.min)).all());
					assert!(max.cmple(Vec3::from(node.max)).all());
				}
			}
		}
	}

	#[test]
	fn only_what_is_near_enough_is_looked_at() {
		let boxes = boxes(3_000);
		let (tree, order) = BoxTree::new(boxes.iter().copied());
		let near = |place: usize| {
			let [min, max] = boxes[order[place] as usize];
			away(min, max)
		};
		let mut seen = Vec::new();
		tree.visit(9.0, away, |places| {
			seen.extend(places.filter(|place| near(*place) <= 9.0));
			9.0
		});
		let there = (0..boxes.len()).filter(|place| near(*place) <= 9.0);
		seen.sort_unstable();
		assert!(seen.len() > 50 && seen.into_iter().eq(there));

		// The nearest one is found without a look at most of the others.
		let mut nearest = f32::INFINITY;
		let mut looked_at = 0;
		tree.visit(nearest, away, |places| {
			looked_at += places.len();
			nearest = places.map(near).fold(nearest, f32::min);
			nearest
		});
		let least = (0..boxes.len()).map(near).fold(f32::INFINITY, f32::min);
		assert_eq!(nearest, least);
		assert!(looked_at < 300, "{looked_at}");

		// From either end, what is near comes first.
		for from in [-60.0, 60.0] {
			let away = |min: Vec3, max: Vec3| (min.x - from).max(from - max.x);
			let mut first = None;
			tree.visit(f32::INFINITY, away, |mut places| {
				first = first.or_else(|| places.next());
				f32::INFINITY
			});
			let [min, max] = boxes[order[first.unwrap()] as usize];
			let least = boxes.iter().map(|[min, max]| away(*min, *max));
			let least = least.fold(f32::INFINITY, f32::min);
			assert!(away(min, max) < least + 5.0, "{min} {max} from {from}");
		}
	}

	/// How many splits there are from the root of these nodes to the deepest.
	fn deepest(nodes: &[Node]) -> usize {
		let mut depths = vec![0; nodes.len()];

		for (index, node) in nodes.iter().enumerate() {
			let depth = depths[index] + 1;

			if node.count == 0 {
				depths[node.left_or_first as usize..][..2].fill(depth);
			}
		}

		depths.into_iter().max().unwrap()
	}

	#[test]
	fn far_down_each_split_halves_what_is_left() {
		let from = |depth: usize| {
			let items = boxes(1_000).into_iter().map(|[min, max]| Item {
				index: 0,
				bounds: Aabb { min, max },
				middle: (min + max) * 0.5,
			});
			let mut nodes = vec![Node::default()];
			split(
				&mut nodes,
				&mut items.collect::<Vec<_>>(),
				0,
				0..1_000,
				depth,
			);
			deepest(&nodes)
		};
		// A thousand things are eight or fewer after seven halves.
		assert_eq!(from(HALVES_FROM), 7);
		assert!(from(0) > 10, "{} splits by what is cheapest", from(0));
	}

	#[test]
	fn is_the_same_from_words_and_refuses_others() {
		let (tree, _) = BoxTree::new(boxes(500));
		let words: Vec<_> = tree.words().collect();
		assert_eq!(BoxTree::from_words(words.clone(), 500), Some(tree));
		assert_eq!(BoxTree::from_words(words.clone(), 499), None, "one too few");
		assert_eq!(BoxTree::from_words([], 0), Some(BoxTree::default()));

		let with = |index: usize, left_or_first: u32| {
			let mut words = words.clone();
			words[index][3] = left_or_first;
			BoxTree::from_words(words, 500)
		};
		let last = words.len() as u32 - 1;
		assert_eq!(with(0, 0), None, "it would go round");
		assert_eq!(with(0, last), None, "half of it is not there");
		assert_eq!(with(0, u32::MAX), None);

		let leaf = [0, 0, 0, 0, 0, 0, 0, 1];
		let split = |left: u32| [0, 0, 0, left, 0, 0, 0, 0];
		let read = |boxes: Vec<[u32; 8]>| BoxTree::from_words(boxes, 1);
		// The first of each pair is split into the next pair.
		let down = |pairs: Range<u32>| pairs.flat_map(|pair| [split(pair * 2 + 3), leaf]);
		let chain = |depth: usize| {
			let mut boxes = vec![split(1)];
			boxes.extend(down(0..depth as u32 - 1));
			boxes.extend([leaf; 2]);
			read(boxes)
		};
		assert!(chain(DEEPEST).is_some());
		assert_eq!(chain(DEEPEST + 1), None, "further down than any");

		// A hundred deep. But a box near the top that comes later has the pair
		// in the middle as well, and from there it looks as if it were 63.
		let mut boxes = vec![split(1), split(3), split(81)];
		boxes.extend(down(1..39));
		boxes.extend([split(83), leaf, split(83), leaf]);
		boxes.extend(down(41..101));
		boxes.extend([leaf; 2]);
		assert!(read(boxes).is_none(), "there is a longer way");

		// Both of each pair are split into the same two, which doubles the ways
		// down each time.
		let pairs = (0..DEEPEST as u32 - 1).flat_map(|pair| [split(pair * 2 + 3); 2]);
		let boxes = [split(1)].into_iter().chain(pairs).chain([leaf; 2]);
		assert!(read(boxes.collect()).is_none(), "it would take for ever");
		assert!(read(vec![leaf; 2]).is_none(), "one is in no other");

		for corner in [0, 1, 2, 4, 5, 6] {
			for wrong in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
				let mut words = words.clone();
				words[7][corner] = wrong.to_bits();
				let tree = BoxTree::from_words(words, 500);
				assert!(tree.is_none(), "{corner}: {wrong}");
			}
		}
	}
}
