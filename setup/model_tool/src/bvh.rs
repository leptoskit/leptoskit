//! Says whether anything stands in the way of a ray. The triangles sit in a tree of boxes
//! with four children each, so that one comparison settles four boxes or four triangles.
//!
//! The answer is that of testing every triangle, to the bit: the test does the same
//! arithmetic in the same order as `Triangle::hit`, which a test holds it to, and a box is a
//! little larger than what is in it, so that no rounding skips a triangle that the test
//! would take. Where a split goes decides only how long an answer takes.
use glam::{Vec3, Vec4};

/// Boxes or triangles that one comparison settles.
const WIDE: usize = 4;
/// Places along an axis where a split may go.
const BINS: usize = 16;
/// Below this many levels a split goes where it costs least. Any further down it halves
/// what is left, so that no arrangement of triangles makes a tree deeper than the stack.
const SPLIT_BY_COST: usize = 24;
/// Each level leaves at most three boxes for later, and halving ends within another 32.
const STACK: usize = (WIDE - 1) * (SPLIT_BY_COST + 32) + 1;
/// How much larger a box is than what is in it, as a share of the longest side of all.
const ROOM: f32 = 1e-4;
/// A box is left this much later than computed, for the rounding of the computation.
const LATER: f32 = 1. + 4. * f32::EPSILON;
/// The smallest part of a direction that is told from none, so that no division gives
/// infinity. At this size a ray does not leave its plane within any object.
const LEAST: f32 = 1e-30;
/// Marks a child that is a packet of triangles and not another node.
const LEAF: u32 = 1 << 31;
/// A determinant below this is a ray along the triangle.
const ALONG: f32 = 1e-12;

/// Three numbers for each of four things.
type Wide = [Vec4; 3];

// As `Vec3::dot` and `Vec3::cross` have it, in their order.
fn dot(a: &Wide, b: &Wide) -> Vec4 {
	a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: &Wide, b: &Wide) -> Wide {
	[
		a[1] * b[2] - b[1] * a[2],
		a[2] * b[0] - b[2] * a[0],
		a[0] * b[1] - b[0] * a[1],
	]
}

fn minus(a: &Wide, b: &Wide) -> Wide {
	std::array::from_fn(|axis| a[axis] - b[axis])
}

fn splat(vector: Vec3) -> Wide {
	vector.to_array().map(Vec4::splat)
}

// Turns up to four vectors on their side. Where there is none, `rest` stands.
fn wide(vectors: impl Iterator<Item = Vec3>, rest: Vec3) -> Wide {
	let mut all = [rest; WIDE];

	for (place, vector) in all.iter_mut().zip(vectors) {
		*place = vector;
	}

	[0, 1, 2].map(|axis| Vec4::from_array(all.map(|vector| vector[axis])))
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

	// Half the area, which is the chance that a ray meets the box.
	fn area(self) -> f32 {
		let size = (self.max - self.min).max(Vec3::ZERO);
		size.x * size.y + size.y * size.z + size.z * size.x
	}
}

/// Four boxes and what is in them. A box that is not there is inside out, and no ray
/// meets it.
struct Node {
	/// The low planes, then the high ones.
	planes: [Wide; 2],
	children: [u32; WIDE],
}

/// Up to four triangles: a corner of each, and the way from it to the other two. One that
/// is not there has no area, and no ray meets it.
struct Packet {
	corner: Wide,
	first: Wide,
	second: Wide,
}

impl Packet {
	// Two-sided Möller–Trumbore, as `Triangle::hit` has it.
	fn hit(&self, Beam { origin, ray, .. }: &Beam) -> bool {
		let cross_ray = cross(ray, &self.second);
		let det = dot(&self.first, &cross_ray);
		let delta = minus(origin, &self.corner);
		let weight_b = dot(&delta, &cross_ray) / det;
		let cross_delta = cross(&delta, &self.first);
		let weight_c = dot(ray, &cross_delta) / det;
		let away = dot(&self.second, &cross_delta) / det;
		let inside = weight_b.cmpge(Vec4::ZERO)
			& weight_b.cmple(Vec4::ONE)
			& weight_c.cmpge(Vec4::ZERO)
			& (weight_b + weight_c).cmple(Vec4::ONE);
		(inside & away.cmpgt(Vec4::ZERO) & det.abs().cmpge(Vec4::splat(ALONG))).any()
	}
}

/// A triangle as the tree is built: its box, and the middle of that.
#[derive(Clone, Copy)]
struct Item {
	bounds: Bounds,
	middle: Vec3,
	index: u32,
}

pub struct Tree {
	nodes: Vec<Node>,
	packets: Vec<Packet>,
}

// Where the middles of some items lie along an axis, as one of the bins.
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

// The place on one axis where a split costs least: the area of each side times what it
// holds. None when every middle is at one place.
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

	// What each place leaves on its far side, summed from the end.
	let mut beyond = [0.; BINS];
	let mut sum = (0, Bounds::NONE);

	for at in (1..BINS).rev() {
		sum = (sum.0 + bins[at].0, sum.1.with(bins[at].1));
		beyond[at] = sum.0 as f32 * sum.1.area();
	}

	let mut best: Option<(f32, usize)> = None;
	let mut before = (0, Bounds::NONE);

	for at in 1..BINS {
		before = (before.0 + bins[at - 1].0, before.1.with(bins[at - 1].1));
		let cost = before.0 as f32 * before.1.area() + beyond[at];
		let splits = before.0 > 0 && before.0 < items.len();

		if splits && best.is_none_or(|(least, _)| cost < least) {
			best = Some((cost, at));
		}
	}

	best.map(|(cost, at)| (cost, scale, at))
}

// Parts items in two and says how many are in the first part. Both hold some.
fn split(items: &mut [Item], level: usize) -> usize {
	let middles = Bounds::around(items.iter().map(|item| item.middle));
	let best = (0..3)
		.filter_map(|axis| cheapest(items, middles, axis))
		.reduce(|a, b| if b.0 < a.0 { b } else { a });
	let half = items.len() / 2;

	match best {
		Some((_, scale, at)) if level < SPLIT_BY_COST => {
			// Kept in order, so that one list of triangles makes one tree.
			items.sort_by_key(|item| scale.bin(item) >= at);
			items.partition_point(|item| scale.bin(item) < at)
		}
		_ => half,
	}
}

// What holds some items, each with its own room around it.
fn held(items: &[Item]) -> Bounds {
	items
		.iter()
		.fold(Bounds::NONE, |all, item| all.with(item.bounds))
}

// Items in up to four parts, for the four children of a node. Of the parts that hold too
// many for a packet, the one that costs most is split next.
fn parts(items: &mut [Item], level: usize) -> Vec<&mut [Item]> {
	let mut parts = vec![items];
	let cost = |part: &[Item]| part.len() as f32 * held(part).area();

	while parts.len() < WIDE {
		let dearest = (0..parts.len())
			.filter(|&at| parts[at].len() > WIDE)
			.max_by(|&a, &b| cost(parts[a]).total_cmp(&cost(parts[b])));
		let Some(at) = dearest else {
			break;
		};
		let part = parts.remove(at);
		let middle = split(part, level);
		let (near, far) = part.split_at_mut(middle);
		parts.insert(at, far);
		parts.insert(at, near);
	}

	parts
}

/// A ray made ready for many boxes.
struct Beam {
	origin: Wide,
	ray: Wide,
	inverse: Wide,
	/// Which of the two planes of each axis it comes to first.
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

	// A bit for each child of a node whose box the ray goes through.
	fn met(&self, node: &Node) -> u32 {
		let reach = |far: usize| -> Wide {
			std::array::from_fn(|axis| {
				let plane = node.planes[self.first[axis] ^ far][axis];
				(plane - self.origin[axis]) * self.inverse[axis]
			})
		};
		let (near, far) = (reach(0), reach(1));
		let enters = near[0].max(near[1]).max(near[2]).max(Vec4::ZERO);
		let leaves = far[0].min(far[1]).min(far[2]);
		enters.cmple(leaves * LATER).bitmask()
	}
}

impl Tree {
	/// Of triangles by their corners.
	pub fn new(triangles: &[[Vec3; 3]]) -> Self {
		let all = Bounds::around(triangles.iter().flatten().copied());
		let room = Vec3::splat(ROOM * (all.max - all.min).max_element());
		let item = |(corners, index): (&[Vec3; 3], u32)| {
			let Bounds { min, max } = Bounds::around(*corners);
			let bounds = Bounds {
				min: min - room,
				max: max + room,
			};
			Item {
				bounds,
				middle: (min + max) / 2.,
				index,
			}
		};
		let mut items: Vec<_> = triangles.iter().zip(0..).map(item).collect();
		let mut tree = Self {
			nodes: Vec::with_capacity(triangles.len() / 2 + 1),
			packets: Vec::with_capacity(triangles.len() / 2 + 1),
		};
		tree.node(triangles, &mut items, 0);
		tree
	}

	// Adds a node with everything below it and returns its place. The root is at 0.
	fn node(&mut self, triangles: &[[Vec3; 3]], items: &mut [Item], level: usize) -> u32 {
		let parts = parts(items, level);
		let bounds: Vec<_> = parts.iter().map(|part| held(part)).collect();
		let here = self.nodes.len();
		self.nodes.push(Node {
			planes: [
				wide(bounds.iter().map(|b| b.min), Vec3::INFINITY),
				wide(bounds.iter().map(|b| b.max), Vec3::NEG_INFINITY),
			],
			children: [0; WIDE],
		});

		for (at, part) in parts.into_iter().enumerate() {
			self.nodes[here].children[at] = match part.len() {
				0..=WIDE => self.packet(triangles, part),
				_ => self.node(triangles, part, level + 1),
			};
		}

		here as u32
	}

	fn packet(&mut self, triangles: &[[Vec3; 3]], items: &[Item]) -> u32 {
		let corners = items.iter().map(|item| triangles[item.index as usize]);
		self.packets.push(Packet {
			corner: wide(corners.clone().map(|[a, ..]| a), Vec3::ZERO),
			first: wide(corners.clone().map(|[a, b, _]| b - a), Vec3::ZERO),
			second: wide(corners.map(|[a, _, c]| c - a), Vec3::ZERO),
		});
		LEAF | (self.packets.len() - 1) as u32
	}

	/// Whether a ray from `origin` meets any triangle, however far away.
	pub fn blocks(&self, origin: Vec3, ray: Vec3) -> bool {
		let beam = Beam::new(origin, ray);
		let mut stack = [0; STACK];
		let mut waiting = 1;

		while waiting > 0 {
			waiting -= 1;
			let node = &self.nodes[stack[waiting] as usize];
			let met = beam.met(node);

			for at in (0..WIDE).filter(|at| met >> at & 1 == 1) {
				let child = node.children[at];

				if child & LEAF == 0 {
					stack[waiting] = child;
					waiting += 1;
					continue;
				}

				if self.packets[(child & !LEAF) as usize].hit(&beam) {
					return true;
				}
			}
		}

		false
	}
}

#[cfg(all(test, feature = "host"))]
mod tests;
