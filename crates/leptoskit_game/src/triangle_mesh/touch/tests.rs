//! What a ray, a ball, and a capsule meet, against slow ways to work out the
//! same with twice the digits.

use glam::DVec3;
use glam::Quat;
use leptoskit_3d::Asset;
use leptoskit_3d::ProceduralMaterial;

use super::super::tests::hills;
use super::super::tests::mesh_of;
use super::*;
use crate::random_world::Dice;

/// How exact a place has to be, in metres.
const EXACT: f64 = 1.0e-3;

/// The point nearest to `point` on the edges of a triangle.
fn on_edges(point: DVec3, [a, b, c]: [DVec3; 3]) -> DVec3 {
	[(a, b), (b, c), (c, a)]
		.map(|(one, other)| {
			let edge = other - one;
			let share = (point - one).dot(edge) / edge.length_squared();
			one + edge * share.clamp(0.0, 1.0)
		})
		.into_iter()
		.min_by(|one, other| {
			one.distance_squared(point)
				.total_cmp(&other.distance_squared(point))
		})
		.unwrap()
}

/// The point of a triangle nearest to `point`.
fn nearest(point: DVec3, [a, b, c]: [DVec3; 3]) -> DVec3 {
	let normal = (b - a).cross(c - a);
	let is_inside = [(a, b), (b, c), (c, a)]
		.iter()
		.all(|(one, other)| (*other - *one).cross(point - *one).dot(normal) >= 0.0);

	if is_inside {
		point - normal * (point - a).dot(normal) / normal.length_squared()
	} else {
		on_edges(point, [a, b, c])
	}
}

/// The least of how far the points between `from` and `to` are from a
/// triangle, and where that is. It has only one valley, so it is found by
/// thirds.
fn least(from: DVec3, to: DVec3, corners: [DVec3; 3]) -> (f64, f64) {
	let away = |share: f64| {
		let point = from.lerp(to, share);
		point.distance(nearest(point, corners))
	};
	let (mut low, mut high) = (0.0, 1.0);

	for _ in 0..40 {
		let third = (high - low) / 3.0;

		if away(low + third) < away(high - third) {
			high -= third;
		} else {
			low += third;
		}
	}

	(away(low), low)
}

fn corner(dice: &mut Dice, size: f32) -> Vec3 {
	[(); 3].map(|()| dice.roll(-size, size)).into()
}

/// A triangle from a centimetre to metres wide. Some are very thin.
fn triangle(dice: &mut Dice) -> [Vec3; 3] {
	let size = [0.01, 0.3, 3.0][dice.below(3)];
	let middle = corner(dice, 2.0);
	let mut corners = [(); 3].map(|()| middle + corner(dice, size));

	if dice.below(5) == 0 {
		corners[2] = corners[0].lerp(corners[1], 0.7) + corner(dice, size * 0.01);
	}

	corners
}

fn exact(corners: [Vec3; 3]) -> [DVec3; 3] {
	corners.map(Vec3::as_dvec3)
}

#[test]
fn a_ball_stops_where_it_first_touches() {
	let mut dice = Dice::new(1, 0.0);
	let (mut hits, mut misses, mut inside) = (0, 0, 0);

	for _ in 0..40_000 {
		let corners = triangle(&mut dice);
		let radius = [0.02, 0.3, 1.5][dice.below(3)];
		let mut from = corner(&mut dice, 5.0);
		let toward = corners[0].lerp(corners[1], 0.4) + corner(&mut dice, radius * 1.5);
		let mut way = (toward - from).normalize();

		if dice.below(8) == 0 {
			// Along an edge, or nearly so.
			let beside = corner(&mut dice, 1.0) * [0.0, 1.0e-5, 1.0e-3][dice.below(3)];
			way = ((corners[1] - corners[0]).normalize() + beside).normalize();
			from = toward - way * 4.0;
		}

		let ball = Sweep::new(from, way, radius);
		let hit = ball_meets(&ball, corners, 20.0);
		let exact = exact(corners);
		let away = |distance: f32| {
			let middle = from.as_dvec3() + way.as_dvec3() * f64::from(distance);
			middle - nearest(middle, exact)
		};
		let radius = f64::from(radius);

		let Some((distance, normal)) = hit else {
			let to = from.as_dvec3() + way.as_dvec3() * 20.0;
			let (gap, _) = least(from.as_dvec3(), to, exact);
			assert!(gap > radius - EXACT, "it goes through {corners:?}, {gap}");
			misses += 1;
			continue;
		};

		if distance == 0.0 {
			assert!(away(0.0).length() < radius + EXACT);
			inside += 1;
			continue;
		}

		let gap = away(distance);
		assert!((gap.length() - radius).abs() < EXACT, "{gap} for {radius}");
		assert!(gap.normalize().distance(normal.as_dvec3()) < 0.02);
		// It is further off the earlier it is, if it is further off before.
		let before = away(distance - distance.min(0.02)).length();
		assert!(before > gap.length() - EXACT * 0.01, "it is not the first");
		hits += 1;

		// It does not get through from where it was stopped either.
		if way.dot(normal) < -0.1 {
			let ball = Sweep::new(from + way * distance, way, ball.radius);
			let (distance, _) = ball_meets(&ball, corners, 20.0).expect("it still touches it");
			assert!((0.0..1.0e-3).contains(&distance), "{distance} further");
		}
	}

	assert!(
		hits.min(misses) > 5_000 && inside > 100,
		"{hits} {misses} {inside}"
	);
}

#[test]
fn a_ray_meets_a_triangle_where_it_goes_through() {
	let mut dice = Dice::new(2, 0.0);
	let (mut hits, mut misses) = (0, 0);

	for _ in 0..40_000 {
		let corners = triangle(&mut dice);
		let from = corner(&mut dice, 5.0);
		let shares = [dice.roll(-0.2, 1.0), dice.roll(-0.2, 1.0)];
		let aim = corners[0]
			+ (corners[1] - corners[0]) * shares[0]
			+ (corners[2] - corners[0]) * shares[1];
		let way = (aim - from).normalize();
		let hit = Ray::new(from, way).meets(corners);
		let exact = exact(corners);
		let normal = (exact[1] - exact[0]).cross(exact[2] - exact[0]).normalize();
		let slant = normal.dot(way.as_dvec3());
		let distance = (exact[0] - from.as_dvec3()).dot(normal) / slant;
		let through = from.as_dvec3() + way.as_dvec3() * distance;
		let outside = through.distance(nearest(through, exact));
		// So far from the edges, seen from the ray, that rounding does not matter.
		let inside = through.distance(on_edges(through, exact)) * slant.abs();

		if outside > f64::from(SEAM) * 1.8 / slant.abs() {
			assert_eq!(hit, None, "it passes {outside} beside");
			misses += 1;
		} else if outside < 1.0e-9 && inside > 1.0e-5 {
			let (found, facing) = hit.expect("it goes through");
			assert!((f64::from(found) - distance).abs() < EXACT * 1.5);
			assert!((facing.as_dvec3() * -slant.signum()).distance(normal) < 0.02);
			hits += 1;
		}
	}

	assert!(hits.min(misses) > 5_000, "{hits} {misses}");
}

#[test]
fn a_capsule_is_free_once_it_went_the_way_out() {
	let mut dice = Dice::new(3, 0.0);
	let (mut free, mut near, mut through) = (0, 0, 0);

	for _ in 0..40_000 {
		let corners = triangle(&mut dice);
		let radius = [0.05, 0.3, 1.0][dice.below(3)];
		let middle = corners[2].lerp(corners[1], 0.4) + corner(&mut dice, radius * 1.4);
		let mut up = corner(&mut dice, 1.0) * [0.0, 0.2, 0.8][dice.below(3)];

		if dice.below(8) == 0 {
			up = (corners[1] - corners[0]) * dice.roll(0.1, 1.0);
		}

		let ends = [middle - up, middle + up];
		let exact = exact(corners);
		let [from, to] = ends.map(Vec3::as_dvec3);
		let (gap, _) = least(from, to, exact);
		let radius_exact = f64::from(radius);
		let Some((found, normal)) = gap_between(ends, corners, radius).filter(|gap| gap.0 < radius)
		else {
			assert!(gap > radius_exact - EXACT, "{gap} is less than {radius}");
			free += 1;
			continue;
		};

		if found > 0.0 {
			assert!((f64::from(found) - gap).abs() < EXACT, "{found} for {gap}");
			near += 1;
		} else {
			assert!(gap < EXACT, "it is {gap} away");
			assert!(
				up.length() * 2.0 >= -found,
				"that is further than it is long"
			);
			through += 1;
		}

		let out = (normal * (radius - found)).as_dvec3();
		let (left, _) = least(from + out, to + out, exact);
		assert!(left > radius_exact - EXACT, "{left} is less than {radius}");
		// The middle stays on its side.
		let facing = (exact[1] - exact[0]).cross(exact[2] - exact[0]);
		let side = (middle.as_dvec3() - exact[0]).dot(facing);
		assert!(found > 0.0 || side * normal.as_dvec3().dot(facing) >= -EXACT);
	}

	assert!(
		free.min(near).min(through) > 2_000,
		"{free} {near} {through}"
	);
}

#[test]
fn nothing_gets_out_of_a_closed_model_between_two_triangles() {
	let ball = Asset::sphere(3.0, 24, 12, ProceduralMaterial::new());
	let mesh = TriangleMesh::new(ball.pieces()).unwrap();
	let mut dice = Dice::new(4, 0.0);
	let turn = Quat::from_euler(glam::EulerRot::XYZ, 0.3, 1.1, -0.4);

	for index in 0..mesh.triangle_count() {
		let [a, b, c] = mesh.triangle(index as u32).unwrap();

		for aim in [a, a.midpoint(b), b.lerp(c, dice.roll(0.0, 1.0)), c] {
			let from = turn * corner(&mut dice, 0.5);
			let way = (aim - from).normalize();
			let out = mesh.first(&Sweep::new(from, way, 0.0), 9.0);
			let out = out.expect("there is no way out").distance;
			assert!((out - from.distance(aim)).abs() < 3.0e-3, "{out} to {aim}");
		}
	}
}

/// Level ground of two tiles with a gap between them, and a wall at its end.
fn tiles(gap: f32) -> TriangleMesh {
	let tile = |from: f32| {
		let [a, b, c, d] = [
			(from, 0.0),
			(from, 4.0),
			(from + 4.0, 4.0),
			(from + 4.0, 0.0),
		]
		.map(|(x, z)| Vec3::new(x, 0.0, z));
		[[a, b, c], [a, c, d]]
	};
	let [low, high] = [-1.0, 1.0].map(|y| Vec3::new(-4.0, y, 0.0));
	let wall = [low, high, high + Vec3::Z * 4.0];
	mesh_of([tile(-4.0), tile(gap)].concat().into_iter().chain([wall]))
}

#[test]
fn a_ray_falls_through_a_gap_but_not_through_a_crack() {
	let down = |mesh: &TriangleMesh, x: f32| {
		let ray = Sweep::new(Vec3::new(x, 1.5, 2.0), Vec3::NEG_Y, 0.0);
		mesh.first(&ray, 3.0).map(|touch| touch.distance)
	};
	assert_eq!(down(&tiles(0.001), 0.0005), Some(1.5 + SEAM), "a crack");
	assert_eq!(down(&tiles(0.01), 0.005), None, "a gap");
	// The wall is not as wide as it is high, however near a ray goes past.
	assert_eq!(down(&tiles(0.0), -3.9995), Some(1.5));
	assert_eq!(down(&tiles(0.0), -4.0005), Some(1.5 + SEAM), "the rim");
	assert_eq!(down(&tiles(0.0), -4.01), None);
}

#[test]
fn a_ray_along_an_axis_meets_what_ends_right_there() {
	let mesh = tiles(0.0);

	for (x, z) in [(0.0, 0.0), (-4.0, 0.0), (4.0, 4.0), (0.0, 4.0), (2.0, 2.0)] {
		let ray = Sweep::new(Vec3::new(x, 2.0, z), Vec3::NEG_Y, 0.0);
		let touch = mesh.first(&ray, f32::INFINITY).unwrap();
		assert_eq!((touch.distance, touch.normal), (2.0, Vec3::Y), "{x} {z}");
	}
}

#[test]
fn the_tree_leaves_nothing_out() {
	let hills = hills(24);
	let hills = (0..).map_while(|index| hills.triangle(index));
	// Something long can go through both of these at once.
	let mesh =
		mesh_of(hills.flat_map(|corners| [corners, corners.map(|corner| corner + Vec3::Y * 0.4)]));
	let mut dice = Dice::new(5, 0.0);
	let (mut hits, mut contacts) = (0, 0);
	let all = || {
		let triangles = mesh.triangles.iter().zip(0..);
		triangles.map(|(triangle, index): (_, u32)| (mesh.corners_of(triangle), index))
	};

	for _ in 0..1_500 {
		let from = Vec3::new(
			dice.roll(-16.0, 16.0),
			dice.roll(-1.0, 3.0),
			dice.roll(-16.0, 16.0),
		);
		let way = [
			Vec3::NEG_Y,
			Vec3::new(
				dice.roll(-1.0, 1.0),
				dice.roll(-0.3, 0.1),
				dice.roll(-1.0, 1.0),
			),
		][dice.below(2)];
		let radius = [0.0, 0.0, 0.1, 0.6][dice.below(4)];
		let furthest = [2.0, 9.0, f32::INFINITY][dice.below(3)];
		let sweep = Sweep::new(from, way.normalize(), radius);
		let ray = Ray::new(from, sweep.way);
		let first = all()
			.filter_map(|(corners, triangle)| {
				let hit = if radius > 0.0 {
					ball_meets(&sweep, corners, furthest)
				} else {
					ray.meets(corners)
				};
				let (distance, normal) = hit.filter(|(distance, _)| *distance <= furthest)?;

				Some(Touch {
					distance,
					normal,
					triangle,
				})
			})
			.min_by(|one, other| one.distance.total_cmp(&other.distance));
		assert_eq!(mesh.first(&sweep, furthest), first, "{from} {way} {radius}");
		hits += usize::from(first.is_some());

		let ends = [from, from + Vec3::Y * [0.0, 1.0][dice.below(2)]];
		let radius = radius.max(0.3);
		let deepest = all()
			.filter_map(|(corners, _)| gap_between(ends, corners, radius))
			.map(|(gap, _)| radius - gap)
			.filter(|depth| *depth > 0.0)
			.max_by(f32::total_cmp);
		let found = mesh.deepest(ends, radius).map(|contact| contact.depth);
		assert_eq!(found, deepest, "{ends:?} {radius}");
		contacts += usize::from(deepest.is_some());
	}

	assert!(hits > 500 && contacts > 150, "{hits} {contacts}");
}
