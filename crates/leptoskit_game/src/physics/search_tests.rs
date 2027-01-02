//! Casts and moves find what is around with a [`ColliderIndex`]. They must
//! come to the same as with a look at every collider, to the last bit.
//!
//! [`ColliderIndex`]: crate::collider_index::ColliderIndex

use super::*;
use crate::random_world::Dice;
use crate::random_world::happen;

/// How far away anything is in these worlds. Further off, there are metres
/// between one number and the next.
const FURTHEST: f32 = 1.0e6;

/// Every collider there is, as the index has them.
fn all_placed(world: &World) -> Vec<Placed> {
	let mut all = Vec::new();
	world.for_each_read::<(Entity, &Transform3d, &Collider)>(|(entity, place, collider)| {
		all.push(Placed::new(entity, place, collider));
	});
	world.for_each_read::<(Entity, &Transform3d, &MeshCollider)>(|(entity, place, collider)| {
		all.push(Placed::of_mesh(entity, place, collider));
	});
	all.sort_by_key(|placed| in_line(world, placed));

	all
}

/// [`first_touched`], from a look at every collider.
fn first_of_all(
	world: &World,
	sweep: &Sweep,
	max_distance: f32,
	layer_mask: u32,
) -> Option<PhysicsRaycastHit> {
	let mut furthest = max_distance;
	let mut best = None;

	for placed in all_placed(world) {
		if placed.layer & layer_mask == 0 {
			continue;
		}

		let hit = touch(&placed, sweep, furthest).filter(|(distance, ..)| *distance < furthest);

		if let Some((distance, normal, triangle)) = hit {
			furthest = distance;
			best = Some(PhysicsRaycastHit {
				entity: placed.whose.entity,
				distance,
				point: sweep.from + sweep.way * distance - normal * sweep.radius,
				normal,
				triangle,
			});
		}
	}

	best
}

/// Everything there is, as [`Around`] would have it.
fn everything(world: &World, entity: Entity) -> Around {
	let mut solids = all_placed(world);
	solids.retain(|solid| solid.whose.entity != entity && !solid.is_sensor);

	for solid in &mut solids {
		solid.turn = solid.turn.normalize();
	}

	Around {
		entity,
		lowest: Vec3::NEG_INFINITY,
		highest: Vec3::INFINITY,
		solids,
	}
}

/// Somewhere near one of `all`, or anywhere.
fn somewhere(world: &World, dice: &mut Dice, all: &[Entity]) -> Vec3 {
	let entity = all.get(dice.below(all.len().max(1)));
	let place = entity
		.filter(|_| dice.below(4) > 0)
		.and_then(|entity| world.get_component::<Transform3d>(*entity));
	let by = Vec3::new(
		dice.roll(-6.0, 6.0),
		dice.roll(-1.0, 6.0),
		dice.roll(-6.0, 6.0),
	);

	place.map_or_else(|| dice.point(), |place| place.translation) + by
}

/// Straight down, nearly so, along an axis, or any way.
fn some_way(dice: &mut Dice) -> Vec3 {
	match dice.below(6) {
		0 => Vec3::NEG_Y,
		1 => Vec3::new(dice.roll(-1.0e-4, 1.0e-4), -1.0, dice.roll(-1.0e-7, 1.0e-7)),
		2 => [Vec3::X, Vec3::NEG_Z][dice.below(2)],
		_ => Vec3::new(
			dice.roll(-1.0, 1.0),
			dice.roll(-0.4, 0.2),
			dice.roll(-1.0, 1.0),
		),
	}
}

/// Runs `check` in worlds in which something happened just before.
fn in_many_worlds(mut check: impl FnMut(&mut World, &mut Dice, &[Entity])) {
	for seed in 0..60 {
		let mut dice = Dice::new(seed, FURTHEST);
		let mut world = World::new();
		let mut all = Vec::new();

		// Some worlds have many colliders from the start, and some hardly any.
		for _ in 0..[0, 30, 300][dice.below(3)] {
			all.push(dice.spawn(&mut world));
		}

		for _ in 0..25 {
			(0..dice.below(6)).for_each(|_| happen(&mut world, &mut dice, &mut all));

			// A system may have run since, or not.
			if dice.below(2) == 0 {
				world.increment_change_tick();
			}

			check(&mut world, &mut dice, &all);
		}
	}
}

#[test]
fn casts_find_what_a_look_at_every_collider_finds() {
	let mut hits = 0;

	in_many_worlds(|world, dice, all| {
		for _ in 0..6 {
			let from = somewhere(world, dice, all);
			let way = some_way(dice).normalize();
			let most = [0.5, 3.0, 20.0, 150.0, 2.0e3, f32::INFINITY][dice.below(6)];
			let layers = [1, 2, u32::MAX][dice.below(3)];
			let radius = [0.05, 0.4, 3.0][dice.below(3)];
			let sweep = |radius| Sweep::new(from, way.normalize(), radius);
			let ray = physics_raycast(world, from, way, most, layers);
			assert_eq!(
				ray,
				first_of_all(world, &sweep(0.0), most, layers),
				"a ray from {from} along {way}, for {most}"
			);
			let ball = physics_sphere_cast(world, from, radius, way, most, layers);
			assert_eq!(
				ball,
				first_of_all(world, &sweep(radius), most, layers),
				"a ball of {radius} from {from} along {way}, for {most}"
			);
			hits += usize::from(ray.is_some()) + usize::from(ball.is_some());
		}
	});

	assert!(hits > 5_000, "{hits} are hardly any");
}

#[test]
fn a_character_moves_as_with_a_look_at_every_collider() {
	let (mut bumped, mut stepped_up) = (0, 0);

	in_many_worlds(|world, dice, all| {
		let at = Transform3d::from_translation(somewhere(world, dice, all));
		let controller = CharacterController {
			radius: [0.35, 3.0][dice.below(2)],
			step_height: [0.0, 0.3, 0.9][dice.below(3)],
			..CharacterController::default()
		};
		let walker = world.spawn((at, controller, Collider::capsule(0.35, 0.5)));

		for _ in 0..4 {
			let by = Vec3::new(
				dice.roll(-0.3, 0.3),
				dice.roll(-0.2, 0.05),
				dice.roll(-0.3, 0.3),
			);
			let start = *world.get_component::<Transform3d>(walker).unwrap();

			// Between two that hold it from both sides, it can end up anywhere.
			if start.translation.abs().max_element() > FURTHEST {
				break;
			}

			let all = everything(world, walker);
			let expected = collide_and_slide(world, by, all).unwrap();
			world.insert_component(walker, start);
			let moved = move_character(world, walker, by).unwrap();
			assert_eq!(moved, expected, "from {start:?} by {by}");
			bumped += usize::from(moved.translation != by);
			stepped_up += usize::from(moved.stepped_up);
		}

		world.despawn(walker);
	});

	assert!(bumped > 1_000, "{bumped} are hardly any");
	assert!(stepped_up > 10, "{stepped_up} are hardly any");
}

#[test]
fn of_two_at_once_the_one_queries_come_to_first_is_hit() {
	let mut world = World::new();
	let block = (Transform3d::IDENTITY, Collider::cuboid(Vec3::ONE));
	let [first, second, _] = [0, 1, 2].map(|_| world.spawn(block));
	let hit = |world: &World| {
		physics_raycast(world, Vec3::Y * 5.0, Vec3::NEG_Y, 9.0, u32::MAX).map(|hit| hit.entity)
	};
	assert_eq!(hit(&world), Some(first));

	// It is the last one to be looked at again, and still the first of them.
	world
		.get_component_mut::<Transform3d>(first)
		.unwrap()
		.rotation = Quat::IDENTITY;
	assert_eq!(hit(&world), Some(first));

	// Now it is with those that have a controller, which come later.
	world.insert_component(first, CharacterController::default());
	let last = hit(&world).unwrap();
	assert!(last != first && last != second, "the last took its place");
}

#[test]
fn a_cast_sees_what_was_written_just_before() {
	let mut world = World::new();
	let down = |world: &World| {
		physics_raycast(world, Vec3::Y * 5.0, Vec3::NEG_Y, 9.0, u32::MAX).map(|hit| hit.distance)
	};
	assert_eq!(down(&world), None);
	let block = world.spawn((Transform3d::IDENTITY, Collider::cuboid(Vec3::ONE)));
	assert_eq!(down(&world), Some(4.0));

	for height in [1.0, 2.0] {
		world
			.get_component_mut::<Transform3d>(block)
			.unwrap()
			.translation
			.y = height;
		assert_eq!(down(&world), Some(4.0 - height));
	}

	world.get_component_mut::<Collider>(block).unwrap().shape =
		ColliderShape::Sphere { radius: 0.5 };
	assert_eq!(down(&world), Some(2.5));
	world.despawn(block);
	assert_eq!(down(&world), None);
}
