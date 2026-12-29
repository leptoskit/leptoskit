//! Where a ray, a ball, or a capsule meets the triangles of a mesh. All of it
//! is in the mesh's own space.

use glam::Vec2;
use glam::Vec3;

use super::TriangleMesh;
use crate::collider_index::Sweep;
use crate::physics::closest_point_on_segment;
use crate::physics::closest_points_segments;

/// Neighbouring pieces of ground can lie a hair apart, or meet along edges
/// that are not divided alike. So that no ray slips through there, one that
/// passes an edge this closely meets it, in metres. It counts as that much
/// further away, so a triangle that the ray goes through comes first.
const SEAM: f32 = 1.0e-3;
/// A triangle that a ray passes at a flatter angle has no such seam, or a ray
/// along a wall would hit the wall. This is the sine of that angle.
const FLATTEST: f32 = 0.2;
/// What goes along an edge this closely meets only its ends. This is the square
/// of the sine of that angle, which is a tenth of a millimetre in ten metres.
const PARALLEL: f32 = 1.0e-10;
/// The least of a direction there is along each axis, so that one can divide
/// by it.
const LEAST: f32 = 1.0e-20;

/// Where something on its way touches a mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Touch {
	pub distance: f32,
	/// Away from the triangle, on the side that was touched.
	pub normal: Vec3,
	pub triangle: u32,
}

/// How a capsule is in the way of a mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Contact {
	/// Which way the capsule has to go, and how far.
	pub normal: Vec3,
	pub depth: f32,
	pub triangle: u32,
}

impl TriangleMesh {
	/// Tells `found` where `sweep` touches triangles within `furthest`, the
	/// nearer ones first by and large. `found` returns how far it is still of
	/// interest, which may be less each time.
	pub(crate) fn along(&self, sweep: &Sweep, furthest: f32, mut found: impl FnMut(&Touch) -> f32) {
		let inverse = away_from_zero(sweep.way).recip();
		let margin = sweep.radius + SEAM * 2.0;
		let distance = |lowest: Vec3, highest: Vec3| {
			let from = (lowest - margin - sweep.from) * inverse;
			let to = (highest + margin - sweep.from) * inverse;
			let enters = from.min(to).max_element().max(0.0);
			let leaves = from.max(to).min_element();

			if enters > leaves {
				f32::INFINITY
			} else if sweep.radius > 0.0 {
				// Many small boxes are as near as each other to a large ball,
				// save for their corners.
				let middle = lowest.midpoint(highest);
				enters.max(meets_ball(sweep, middle, margin + middle.distance(highest)))
			} else {
				enters
			}
		};
		let ray = Ray::new(sweep.from, sweep.way);
		let is_ray = sweep.radius <= 0.0;
		let mut furthest = furthest;

		self.tree.visit(furthest, distance, |places| {
			for index in places {
				let corners = self.corners_of(&self.triangles[index]);
				let hit = if is_ray {
					ray.meets(corners)
				} else if around(corners, distance) <= furthest {
					ball_meets(sweep, corners, furthest)
				} else {
					None
				};

				if let Some((distance, normal)) = hit
					&& distance <= furthest
				{
					furthest = found(&Touch {
						distance,
						normal,
						triangle: index as u32,
					});
				}
			}

			furthest
		});
	}

	/// The first place `sweep` touches it within `furthest`. Of two at once,
	/// that is the triangle with the lower number.
	pub(crate) fn first(&self, sweep: &Sweep, furthest: f32) -> Option<Touch> {
		let mut first: Option<Touch> = None;

		self.along(sweep, furthest, |touch| {
			let is_first = first.is_none_or(|first| {
				(touch.distance, touch.triangle) < (first.distance, first.triangle)
			});

			if is_first {
				first = Some(*touch);
			}

			first.map_or(furthest, |first| first.distance)
		});

		first
	}

	/// Where a capsule around the line between `ends` is deepest in the mesh.
	///
	/// It is on the side its middle is on. So what is on foot stays on top of
	/// the ground, even once its feet are below it.
	pub(crate) fn deepest(&self, ends: [Vec3; 2], radius: f32) -> Option<Contact> {
		let (lowest, highest) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
		let distance = |low: Vec3, high: Vec3| {
			let away = (low - highest).max(lowest - high).max(Vec3::ZERO).length();

			// The capsule may go right through what is in there.
			if away > 0.0 { away } else { f32::NEG_INFINITY }
		};
		let mut nearest = radius;
		let mut deepest = None;

		self.tree.visit(radius, distance, |places| {
			for index in places {
				let corners = self.corners_of(&self.triangles[index]);

				if around(corners, distance) >= nearest {
					continue;
				}

				if let Some((gap, normal)) = gap_between(ends, corners, nearest)
					&& gap < nearest
				{
					nearest = gap;
					deepest = Some(Contact {
						normal,
						depth: radius - gap,
						triangle: index as u32,
					});
				}
			}

			nearest
		});

		deepest
	}
}

fn away_from_zero(way: Vec3) -> Vec3 {
	let least = Vec3::splat(LEAST).copysign(way);

	Vec3::select(way.abs().cmplt(Vec3::splat(LEAST)), least, way)
}

/// The `distance` of the box around a triangle.
fn around([a, b, c]: [Vec3; 3], distance: impl Fn(Vec3, Vec3) -> f32) -> f32 {
	distance(a.min(b).min(c), a.max(b).max(c))
}

/// How far on `sweep` enters a ball around `middle`, or never.
fn meets_ball(sweep: &Sweep, middle: Vec3, radius: f32) -> f32 {
	let away = middle - sweep.from;
	let along = away.dot(sweep.way);
	let beside = (away - sweep.way * along).length_squared();
	let half = radius * radius - beside;

	if half < 0.0 {
		f32::INFINITY
	} else {
		along - half.sqrt()
	}
}

/// The direction a triangle faces, for one that has any area.
fn facing([a, b, c]: [Vec3; 3]) -> Vec3 {
	(b - a).cross(c - a).normalize_or_zero()
}

/// A ray, seen along the axis it goes along most. The other two are across.
struct Ray {
	from: Vec3,
	way: Vec3,
	along: usize,
	across: [usize; 2],
	/// How far it goes across for each metre along.
	slope: Vec2,
}

impl Ray {
	fn new(from: Vec3, way: Vec3) -> Self {
		let along = way.abs().max_position();
		let across = [(along + 1) % 3, (along + 2) % 3];
		let slope = Vec2::new(way[across[0]], way[across[1]]) / way[along];

		Self {
			from,
			way,
			along,
			across,
			slope,
		}
	}

	/// How far a point is off the ray, and how far along it.
	fn off(&self, point: Vec3) -> (Vec2, f32) {
		let away = point - self.from;
		let along = away[self.along];
		let across = Vec2::new(away[self.across[0]], away[self.across[1]]);

		(across - self.slope * along, along / self.way[self.along])
	}

	/// How far on it meets the triangle, and the normal there.
	///
	/// Two triangles agree about which side of a shared edge it passes, so it
	/// never slips through between them.
	fn meets(&self, corners: [Vec3; 3]) -> Option<(f32, Vec3)> {
		let [a, b, c] = corners.map(|corner| self.off(corner));
		let shares = [b.0.perp_dot(c.0), c.0.perp_dot(a.0), a.0.perp_dot(b.0)];
		let whole = shares[0] + shares[1] + shares[2];
		let is_through = whole != 0.0 && shares.iter().all(|share| share * whole >= 0.0);

		let distance = if is_through {
			Vec3::new(a.1, b.1, c.1).dot(Vec3::from(shares)) / whole
		} else {
			passes_edge([[a, b], [b, c], [c, a]])?
		};

		let normal = facing(corners);
		let slant = normal.dot(self.way);
		let is_met = distance >= 0.0 && (is_through || slant.abs() > FLATTEST);

		is_met.then_some((distance, normal * -slant.signum()))
	}
}

/// How far on a ray passes one of these edges so closely that it meets it. Of
/// each end, how far it is off the ray, and how far along.
fn passes_edge(edges: [[(Vec2, f32); 2]; 3]) -> Option<f32> {
	edges.iter().find_map(|[one, other]| {
		let edge = other.0 - one.0;
		let share = (-one.0.dot(edge) / edge.length_squared()).clamp(0.0, 1.0);
		let beside = one.0 + edge * share;
		let along = one.1 + (other.1 - one.1) * share;

		(beside.length_squared() < SEAM * SEAM).then_some(along + SEAM)
	})
}

/// How far on a ball meets the triangle within `furthest`, and the direction
/// from there to its middle. One that begins in the triangle meets it at once.
fn ball_meets(ball: &Sweep, corners: [Vec3; 3], furthest: f32) -> Option<(f32, Vec3)> {
	let (from, way, radius) = (ball.from, ball.way, ball.radius);
	let facing = facing(corners);
	let height = (from - corners[0]).dot(facing);
	let normal = if height < 0.0 { -facing } else { facing };
	let height = height.abs();
	let is_clear = height >= radius;
	// How far it is until it is as near to the plane as it is large.
	let start = if is_clear {
		(height - radius) / -way.dot(normal)
	} else {
		0.0
	};

	// It may also go away from the plane, or along it.
	if !(0.0..=furthest).contains(&start) {
		return None;
	}

	let touched = from + way * start - normal * radius;

	if is_over(touched, corners, facing) {
		return Some((start, normal));
	}

	if !is_clear {
		let away = from - nearest_on_edges(from, corners);

		if away.length_squared() < radius * radius {
			return Some((0.0, away.normalize_or(normal)));
		}
	}

	// It passes the face, so an edge is first, or a corner, where two end.
	edges_of(corners)
		.into_iter()
		.filter_map(|edge| {
			let distance = meets_edge(ball, edge)?.max(start);
			let middle = from + way * distance;
			let away = middle - closest_point_on_segment(edge[0], edge[1], middle);

			Some((distance, away.normalize_or(normal)))
		})
		.min_by(|one, other| one.0.total_cmp(&other.0))
}

/// How far on a ball meets the line between two points, or the first of them.
/// The other one is where the triangle's next edge begins.
fn meets_edge(ball: &Sweep, [one, other]: [Vec3; 2]) -> Option<f32> {
	let edge = other - one;
	// Reckoned from where it is nearest, because squares of far away places
	// are coarse.
	let nearest = (one.midpoint(other) - ball.from).dot(ball.way);
	let from = ball.from + ball.way * nearest - one;
	let square = ball.radius * ball.radius;
	let length = edge.length_squared();
	let across = ball.way.cross(edge);
	let slant = across.length_squared();
	let mut met = None;

	if slant > length * PARALLEL {
		let apart = from.dot(across);
		let root = length * (slant * square - apart * apart);

		if root < 0.0 {
			return None;
		}

		// Where it meets a rod without ends, if that is between them.
		let distance = (-across.dot(from.cross(edge)) - root.sqrt()) / slant;
		let at = edge.dot(from + ball.way * distance);
		met = (at > 0.0 && at < length).then_some(distance);
	}

	let distance = met.or_else(|| {
		let root = square - from.cross(ball.way).length_squared();
		(root >= 0.0).then(|| -from.dot(ball.way) - root.sqrt())
	})?;

	// Where it only just touches, that may be a little behind it.
	Some(nearest + distance).filter(|distance| *distance > -SEAM)
}

const fn edges_of([a, b, c]: [Vec3; 3]) -> [[Vec3; 2]; 3] {
	[[a, b], [b, c], [c, a]]
}

/// Whether `point` is straight over or under the triangle.
fn is_over(point: Vec3, corners: [Vec3; 3], facing: Vec3) -> bool {
	edges_of(corners)
		.iter()
		.all(|[one, other]| (other - one).cross(point - one).dot(facing) >= 0.0)
}

/// The point on the triangle's edges that is nearest to `point`.
fn nearest_on_edges(point: Vec3, corners: [Vec3; 3]) -> Vec3 {
	let [first, second, third] =
		edges_of(corners).map(|[one, other]| closest_point_on_segment(one, other, point));
	let nearer = |one: Vec3, other: Vec3| {
		if other.distance_squared(point) < one.distance_squared(point) {
			other
		} else {
			one
		}
	};

	nearer(nearer(first, second), third)
}

/// How far the line between `ends` is from the triangle if that is less than
/// `nearest`, and the direction to go to be further away.
///
/// Where the line goes through the triangle, that is less than nothing: how
/// far the shorter side of it sticks out.
fn gap_between(ends: [Vec3; 2], corners: [Vec3; 3], nearest: f32) -> Option<(f32, Vec3)> {
	let facing = facing(corners);
	let heights = ends.map(|end| (end - corners[0]).dot(facing));
	let side = (heights[0] + heights[1]).signum();
	let (low, height) = if heights[0] * side <= heights[1] * side {
		(ends[0], heights[0] * side)
	} else {
		(ends[1], heights[1] * side)
	};

	if height >= nearest {
		return None;
	}

	// Where the line is nearest to the plane, or goes through it.
	let on_plane = if height < 0.0 {
		let share = heights[0] / (heights[0] - heights[1]);
		ends[0].lerp(ends[1], share)
	} else {
		low
	};

	if is_over(on_plane, corners, facing) {
		return Some((height, facing * side));
	}

	let (away, square) = edges_of(corners)
		.map(|[one, other]| {
			let (on_line, on_edge) = closest_points_segments(ends[0], ends[1], one, other);
			let away = on_line - on_edge;
			(away, away.length_squared())
		})
		.into_iter()
		.min_by(|one, other| one.1.total_cmp(&other.1))?;

	Some((square.sqrt(), away.normalize_or(facing * side)))
}

#[cfg(test)]
mod tests;
