//! Things that stay in a hand: they are where it is in every step, however they
//! got there, and go on as fast as it when it lets go. The figure is made in
//! code; see `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;
#[path = "support/rig.rs"]
mod rig;

use std::sync::Arc;

use figure::TAKES_AFTER;
use figure::THROWS_AFTER;
use glam::Quat;
use glam::Vec3;
use leptoskit_game::Body;
use leptoskit_game::BodyKind;
use leptoskit_game::Character;
use leptoskit_game::CharacterController;
use leptoskit_game::Collider;
use leptoskit_game::Cue;
use leptoskit_game::Entity;
use leptoskit_game::Hand;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Parent;
use leptoskit_game::PhysicsPlugin;
use leptoskit_game::Reach;
use leptoskit_game::RigidBody;
use leptoskit_game::Touch;
use leptoskit_game::Transform3d;
use rig::Rig;
use rig::STEP;
use rig::follow_motion;
use rig::still;

/// Half of how high the fruit is, which a hand takes from above.
const FRUIT: f32 = 0.025;
/// Seconds after which everything is where it goes.
const SETTLES: f32 = 2.0;
/// How far apart two places may be and still be the same, in metres, and two
/// turns in radians.
const SAME: f32 = 2.0e-5;
const ALIKE: f32 = 5.0e-3;

fn person(size: f32) -> Character {
	let body = Arc::new(Body::new(&figure::working(size)).unwrap());
	let motions = [
		Motion::new("stand"),
		Motion::new("walk").between(1.0, 2.0),
		Motion::new("dance"),
		Motion::new("pick_up").once(),
		Motion::new("throw").once(),
	];
	let motions = motions.iter().fold(Motions::new(), |motions, motion| {
		motions.with(&body, motion).unwrap()
	});
	let mut character = Character::new(&body, &Arc::new(motions)).seed(4);
	character.set_idle_motion(0.0);

	character
}

fn playing(motion: &'static str) -> Rig {
	let mut rig = Rig::new(person(1.0).playing(motion), still);
	rig.app.add_plugin(PhysicsPlugin);
	rig.steps(1);

	rig
}

fn from_above(fruit: Entity) -> Touch {
	Touch::at(fruit)
		.facing(Vec3::Y)
		.pointing(Vec3::Z)
		.grip(FRUIT)
}

fn put(rig: &mut Rig, place: Transform3d) -> Entity {
	rig.app.world_mut().spawn((place,))
}

/// A fruit that falls and rolls.
fn put_solid(rig: &mut Rig, at: Vec3) -> Entity {
	rig.app.world_mut().spawn((
		Transform3d::from_translation(at),
		RigidBody::dynamic(0.25),
		Collider::sphere(FRUIT),
	))
}

fn place(rig: &Rig, thing: Entity) -> Transform3d {
	*rig.app.world().get_component::<Transform3d>(thing).unwrap()
}

/// Where a thing is in the right hand, and how it is turned there.
fn in_hand(rig: &Rig, thing: Entity, side: &str) -> (Vec3, Quat) {
	let hand = format!("hand_{side}");
	let back = rig.turn(&hand).conjugate();
	let place = place(rig, thing);

	(
		back * (place.translation - rig.bone(&hand)),
		back * place.rotation,
	)
}

fn assert_same((at, turn): (Vec3, Quat), (then, turned): (Vec3, Quat), what: &str) {
	let moved = at.distance(then);
	let turned = turn.angle_between(turned);
	assert!(moved < SAME, "{what}: it is {moved} m off");
	assert!(turned < ALIKE, "{what}: it is turned by {turned}");
}

/// How the bones of a hand's fingers are turned in it.
fn fingers(rig: &Rig, side: &str) -> Vec<Quat> {
	let back = rig.turn(&format!("hand_{side}")).conjugate();
	let digits = ["thumb", "index", "middle", "pinky"];
	let bones = digits.iter().flat_map(|digit| {
		["01", "02", "03"].map(|joint| back * rig.turn(&format!("{digit}_{joint}_{side}")))
	});

	bones.collect()
}

/// How far any bone of a finger is turned from how it was.
fn unlike(one: &[Quat], other: &[Quat]) -> f32 {
	let turns = one
		.iter()
		.zip(other)
		.map(|(one, other)| one.angle_between(*other));
	turns.fold(0.0, f32::max)
}

#[test]
fn a_hand_holds_what_it_reached_for_without_moving_it() {
	let mut rig = playing("stand");
	let at = Vec3::new(-0.25, 1.1, 0.3);
	let fruit = put(&mut rig, Transform3d::from_translation(at));
	rig.character_mut()
		.reach_for(Hand::Right, from_above(fruit));
	rig.seconds(SETTLES);
	assert_eq!(rig.character().hand(Hand::Right), Reach::There);
	let (then, closed) = (in_hand(&rig, fruit, "r"), fingers(&rig, "r"));

	rig.character_mut().hold(Hand::Right, from_above(fruit));
	assert_eq!(rig.character().held(Hand::Right), Some(fruit));
	assert_eq!(rig.character().held(Hand::Left), None);
	let far = rig.bone("hand_r");

	for step in 0..120 {
		rig.steps(1);
		assert_same(in_hand(&rig, fruit, "r"), then, &format!("step {step}"));
		let opened = unlike(&fingers(&rig, "r"), &closed);
		assert!(opened < ALIKE, "a finger opens by {opened} in step {step}");
	}

	// The arm is the motion's again, and the fruit has gone with it.
	assert_eq!(rig.character().hand(Hand::Right), Reach::Free);
	let mut other = playing("stand");
	other.seconds(2.0 * SETTLES);
	assert!(rig.bone("hand_r").distance(other.bone("hand_r")) < 1.0e-3);
	assert!(rig.bone("hand_r").distance(far) > 0.3);
}

#[test]
fn it_goes_with_the_hand_in_the_same_step_wherever_that_goes() {
	for (hand, side) in [(Hand::Left, "l"), (Hand::Right, "r")] {
		for size in [1.0, 0.62] {
			let drive = |character: &mut Character, place: &mut Transform3d| {
				follow_motion(character, place);
				place.rotation *= Quat::from_rotation_y(0.03);
			};
			let mut rig = Rig::new(person(1.0).playing("walk"), drive);
			let world = rig.app.world_mut();
			let place = world.get_component_mut::<Transform3d>(rig.entity).unwrap();
			*place = Transform3d {
				translation: Vec3::new(8.0, 2.0, -5.0),
				rotation: Quat::from_rotation_y(2.0),
				scale: Vec3::splat(size),
			};
			rig.steps(1);
			let turned = Quat::from_rotation_z(0.7);
			let at = Transform3d::from_translation(rig.bone(&format!("hand_{side}")));
			let fruit = put(
				&mut rig,
				at.with_rotation(turned).with_scale(Vec3::splat(0.5)),
			);
			rig.character_mut().hold(hand, from_above(fruit));
			rig.seconds(0.3);
			let then = in_hand(&rig, fruit, side);

			for step in 0..90 {
				rig.steps(1);
				let what = format!("size {size}, hand {side}, step {step}");
				assert_same(in_hand(&rig, fruit, side), then, &what);
			}

			assert_eq!(self::place(&rig, fruit).scale, Vec3::splat(0.5));
			let knuckles = figure::KNUCKLES * size;
			assert!(
				(0.02..1.5 * knuckles).contains(&then.0.length()),
				"{then:?}"
			);
		}
	}
}

#[test]
fn what_a_touch_leaves_open_stays_as_it_is() {
	let mut rig = playing("stand");
	let turned = Quat::from_rotation_x(0.4) * Quat::from_rotation_y(1.1);
	let at = rig.bone("hand_r") + Vec3::new(0.05, -0.1, 0.02);
	let fruit = put(
		&mut rig,
		Transform3d::from_translation(at).with_rotation(turned),
	);
	let then = in_hand(&rig, fruit, "r");
	rig.character_mut()
		.hold(Hand::Right, Touch::at(fruit).grip(FRUIT));
	rig.seconds(SETTLES);
	let now = in_hand(&rig, fruit, "r");
	assert!(now.1.angle_between(then.1) < ALIKE, "nobody has turned it");

	// One that says how it lies turns it.
	rig.character_mut().hold(Hand::Right, from_above(fruit));
	rig.seconds(SETTLES);
	let turned = in_hand(&rig, fruit, "r");
	assert!(turned.1.angle_between(then.1) > 0.5);
	assert!(turned.0.distance(now.0) < 1.0e-4, "it stays in the grip");
}

/// Plays `pick_up` over a fruit on the ground, and takes hold when the hand is
/// down. `each` sees every step and how long the clip has played.
fn pick_up(rig: &mut Rig, fruit: Entity, mut each: impl FnMut(&mut Rig, f32)) {
	rig.character_mut().play(Cue::new("pick_up").over(0.2));

	for step in 0..(2.0 * TAKES_AFTER / STEP) as usize {
		let time = step as f32 * STEP;

		if time >= TAKES_AFTER {
			rig.character_mut().hold(Hand::Right, from_above(fruit));
		}

		rig.steps(1);
		each(rig, time);
	}
}

/// Where the hand of `pick_up` is when it is down.
fn low() -> Vec3 {
	let mut rig = playing("pick_up");
	rig.seconds(TAKES_AFTER);
	let knuckles = rig.on_bone("hand_r", Vec3::NEG_Y * figure::KNUCKLES);
	assert!((0.02..0.2).contains(&knuckles.y), "{knuckles}");

	knuckles
}

#[test]
fn a_clip_brings_the_hand_down_and_the_thing_up() {
	let on_the_ground = low().with_y(FRUIT) + Vec3::X * 0.03;
	let mut rig = playing("stand");
	let fruit = put(&mut rig, Transform3d::from_translation(on_the_ground));
	let mut places = vec![on_the_ground; 2];
	let mut jolt = 0.0_f32;

	pick_up(&mut rig, fruit, |rig, time| {
		let at = place(rig, fruit).translation;

		if time < TAKES_AFTER {
			assert_eq!(at, on_the_ground);
		}

		let [before, then] = places[places.len() - 2..] else {
			unreachable!();
		};
		jolt = jolt.max(((at - then) - (then - before)).length() / STEP);
		places.push(at);
	});

	assert!(jolt < 0.25, "it is taken with a jolt of {jolt} m/s");
	assert!(place(&rig, fruit).translation.y > 0.7);
	let then = in_hand(&rig, fruit, "r");
	rig.character_mut().play("walk");
	rig.seconds(1.0);
	assert_same(in_hand(&rig, fruit, "r"), then, "on the way home");
}

#[test]
fn a_hand_that_is_guided_there_takes_it_as_it_lies() {
	let on_the_ground = low().with_y(0.09) + Vec3::new(-0.05, 0.0, -0.04);
	let mut rig = playing("stand");
	let fruit = put(&mut rig, Transform3d::from_translation(on_the_ground));
	let mut taken = None;
	rig.character_mut().play(Cue::new("pick_up").over(0.2));

	for step in 0..120 {
		if rig.character().hand(Hand::Right) == Reach::There {
			taken = Some((step, in_hand(&rig, fruit, "r")));
			assert_eq!(place(&rig, fruit).translation, on_the_ground);
			rig.character_mut().hold(Hand::Right, from_above(fruit));
		} else {
			rig.character_mut()
				.reach_for(Hand::Right, from_above(fruit));
		}

		rig.steps(1);
	}

	let (step, then) = taken.expect("the hand gets there");
	assert!((45..80).contains(&step), "it is taken in step {step}");
	let now = in_hand(&rig, fruit, "r");
	assert!(now.0.distance(then.0) < 2.0e-3, "{then:?}, then {now:?}");
	assert!(now.1.angle_between(then.1) < 0.02, "{then:?}, then {now:?}");
	assert!(place(&rig, fruit).translation.y > 0.7);
}

#[test]
fn a_thing_is_put_down_where_the_hand_is() {
	let mut rig = playing("stand");
	let fruit = put(&mut rig, Transform3d::from_translation(low()));
	rig.character_mut().hold(Hand::Right, from_above(fruit));
	rig.seconds(SETTLES);
	rig.character_mut().play(Cue::new("pick_up").over(0.2));
	rig.seconds(TAKES_AFTER);
	let (then, closed) = (place(&rig, fruit), fingers(&rig, "r"));
	assert!(then.translation.y < 0.1, "{then:?}");

	rig.character_mut().let_go(Hand::Right);
	assert_eq!(rig.character().held(Hand::Right), None);
	rig.seconds(SETTLES);
	assert_eq!(place(&rig, fruit), then);
	assert!(rig.bone("hand_r").y > 0.7);
	assert!(
		unlike(&fingers(&rig, "r"), &closed) > 0.5,
		"the hand is open"
	);
}

#[test]
fn a_hand_that_reaches_brings_what_it_holds() {
	let mut rig = playing("stand");
	let fruit = put(&mut rig, Transform3d::from_xyz(-0.2, 0.8, 0.1));
	rig.character_mut().hold(Hand::Right, from_above(fruit));
	rig.seconds(SETTLES);
	let closed = fingers(&rig, "r");
	let shelf = Vec3::new(-0.25, 1.1 + FRUIT, 0.3);

	for _ in 0..90 {
		let there = Touch::at(shelf).facing(Vec3::Y).pointing(Vec3::Z);
		rig.character_mut().reach_for(Hand::Right, there);
		// It has that already.
		rig.character_mut().reach_for(Hand::Right, fruit);
		rig.steps(1);
		assert!(unlike(&fingers(&rig, "r"), &closed) < ALIKE);
	}

	assert_eq!(rig.character().hand(Hand::Right), Reach::There);
	let place = place(&rig, fruit);
	let off = place.translation.distance(shelf);
	assert!(off < 1.0e-3, "it is {off} m from its place");
	assert!(place.rotation.angle_between(Quat::IDENTITY) < 1.0e-2);
	rig.character_mut().let_go(Hand::Right);
	rig.seconds(SETTLES);
	assert_eq!(self::place(&rig, fruit), place);
}

#[test]
fn it_is_thrown_as_fast_as_the_hand_goes() {
	let mut rig = playing("stand");
	let at = rig.bone("hand_r");
	let fruit = put_solid(&mut rig, at);
	rig.character_mut().hold(Hand::Right, from_above(fruit));
	rig.seconds(0.5);
	rig.character_mut().play(Cue::new("throw").over(0.1));
	rig.seconds(THROWS_AFTER);
	let mut places = vec![place(&rig, fruit)];
	rig.steps(1);
	places.push(place(&rig, fruit));
	rig.character_mut().let_go(Hand::Right);

	for _ in 0..30 {
		rig.steps(1);
		places.push(place(&rig, fruit));
	}

	let speeds: Vec<Vec3> = places
		.windows(2)
		.map(|two| (two[1].translation - two[0].translation) / STEP)
		.collect();
	assert!(speeds[0].length() > 5.0, "{:?}", speeds[0]);

	// It falls from then on, a step later, and nothing else happens to it.
	for (step, two) in speeds.windows(2).enumerate() {
		let change = two[1] - two[0];
		let falls = match step {
			0 => -0.001..0.001,
			1 => -0.17..-0.1,
			_ => -0.17..-0.15,
		};
		assert!(
			falls.contains(&change.y) && change.with_y(0.0).length() < 0.01,
			"its speed changes by {change} in step {step}"
		);
	}

	let turns = |two: &[Transform3d]| two[0].rotation.angle_between(two[1].rotation) / STEP;
	let (held, free) = (turns(&places[..2]), turns(&places[10..12]));
	assert!(held > 5.0, "{held}");
	assert!((held - free).abs() < 0.1 * held, "{held} and then {free}");
}

#[test]
fn nothing_moves_what_is_held_or_bumps_into_it() {
	let mut rig = playing("stand");
	let fruit = put_solid(&mut rig, Vec3::new(-0.2, 0.8, 0.1));
	let world = rig.app.world_mut();
	world.insert_component(rig.entity, CharacterController::default());
	let look = |rig: &Rig| {
		let world = rig.app.world();
		let body = world.get_component::<RigidBody>(fruit).unwrap();
		let collider = world.get_component::<Collider>(fruit).unwrap();
		(body.kind, collider.is_sensor)
	};
	rig.character_mut().hold(Hand::Right, from_above(fruit));
	assert_eq!(look(&rig), (BodyKind::Dynamic, false));
	rig.seconds(0.5);
	assert_eq!(look(&rig), (BodyKind::Kinematic, true));
	rig.character_mut().let_go(Hand::Right);
	rig.steps(1);
	assert_eq!(look(&rig), (BodyKind::Dynamic, false));
	let height = place(&rig, fruit).translation.y;
	rig.seconds(0.3);
	assert!(place(&rig, fruit).translation.y < height - 0.3, "it falls");
}

/// Two people, and something in the right hand of the first.
fn two_people() -> (Rig, Entity, Entity) {
	let mut rig = playing("stand");
	let place = Transform3d::from_xyz(0.0, 0.0, 0.7);
	let other = (place, person(1.0).playing("dance"));
	let other = rig.app.world_mut().spawn(other);
	let fruit = put_solid(&mut rig, Vec3::new(-0.2, 0.8, 0.1));
	rig.character_mut().hold(Hand::Right, from_above(fruit));
	rig.seconds(0.5);

	(rig, other, fruit)
}

fn of(rig: &mut Rig, person: Entity) -> &mut Character {
	rig.app.world_mut().get_component_mut(person).unwrap()
}

#[test]
fn it_goes_from_hand_to_hand() {
	for (gives, turns_round) in [(true, false), (false, false), (true, true), (false, true)] {
		let (mut rig, other, fruit) = two_people();
		let mut hands = [(rig.entity, Hand::Right), (other, Hand::Left)];

		if turns_round {
			// The one who steps last has it first.
			let [(first, right), (second, left)] = hands;
			of(&mut rig, second).hold(left, from_above(fruit));
			rig.seconds(0.5);
			hands = [(second, left), (first, right)];
		}

		let [(giver, from), (taker, to)] = hands;
		assert_eq!(of(&mut rig, giver).held(from), Some(fruit));
		of(&mut rig, taker).hold(to, from_above(fruit));

		if gives {
			of(&mut rig, giver).let_go(from);
		}

		rig.seconds(0.5);
		let what = format!("it is given: {gives}, turned round: {turns_round}");
		assert_eq!(of(&mut rig, giver).held(from), None, "{what}");
		assert_eq!(of(&mut rig, taker).held(to), Some(fruit), "{what}");
		let hand = if to == Hand::Left { "hand_l" } else { "hand_r" };
		let hand = of(&mut rig, taker).bone(hand).unwrap().translation;
		let away = place(&rig, taker).translation + hand - place(&rig, fruit).translation;
		assert!(away.length() < 0.12, "{what}: it is {away} away");

		// In the end it is what it was.
		of(&mut rig, taker).let_go(to);
		rig.steps(1);
		let body = rig.app.world().get_component::<RigidBody>(fruit).unwrap();
		assert_eq!(body.kind, BodyKind::Dynamic, "{what}");
	}
}

/// So a clip for whoever gives and one for whoever takes need nothing but to
/// begin in the same step.
#[test]
fn who_begins_together_stays_together() {
	let (mut rig, other, _) = two_people();
	let one = rig.entity;
	of(&mut rig, one).play("walk");
	rig.seconds(0.4);
	of(&mut rig, one).play(Cue::new("throw").over(0.3));
	of(&mut rig, other).play("pick_up");

	for step in 1..=60_u8 {
		rig.steps(1);
		let seconds = f32::from(step) * STEP;
		let thrown = of(&mut rig, one).phase();
		// It is twice as long.
		let picked = of(&mut rig, other).phase() * 2.0;
		assert!((thrown - picked).abs() < 1.0e-5, "step {step}");
		assert!((thrown - seconds).abs() < 1.0e-4, "step {step}");
	}
}

#[test]
fn what_is_far_away_is_in_the_hand_at_once() {
	let mut rig = playing("walk");
	let fruit = put(&mut rig, Transform3d::from_xyz(40.0, 0.0, 9.0));
	rig.character_mut().hold(Hand::Right, from_above(fruit));
	rig.steps(1);
	let then = in_hand(&rig, fruit, "r");
	assert!(then.0.length() < 0.12, "{then:?}");
	rig.steps(20);
	assert_same(in_hand(&rig, fruit, "r"), then, "later on");
}

#[test]
fn it_does_not_fly_after_a_leap_or_when_the_game_has_put_it_away() {
	let (mut rig, _, fruit) = two_people();
	let leaps = |rig: &mut Rig| {
		let world = rig.app.world_mut();
		let place = world.get_component_mut::<Transform3d>(rig.entity).unwrap();
		place.translation.x += 30.0;
		rig.steps(1);
	};
	let speed = |rig: &Rig| {
		let body = rig.app.world().get_component::<RigidBody>(fruit);
		body.unwrap().linear_velocity.length()
	};
	leaps(&mut rig);
	assert!(place(&rig, fruit).translation.x > 29.0, "it leaps as well");
	rig.character_mut().let_go(Hand::Right);
	rig.steps(1);
	assert!(speed(&rig) < 0.1, "it flies at {} m/s", speed(&rig));

	rig.character_mut().hold(Hand::Right, from_above(fruit));
	rig.steps(5);
	let bag = Vec3::new(1.0, 2.0, 3.0);
	rig.character_mut().let_go(Hand::Right);
	rig.app
		.world_mut()
		.insert_component(fruit, Transform3d::from_translation(bag));
	rig.steps(1);
	assert_eq!(place(&rig, fruit).translation, bag);
}

#[test]
fn a_hand_has_one_thing_at_a_time() {
	let (mut rig, _, fruit) = two_people();
	let at = rig.bone("hand_r");
	let stone = put_solid(&mut rig, at);
	rig.character_mut().hold(Hand::Right, from_above(stone));
	assert_eq!(rig.character().held(Hand::Right), Some(stone));
	rig.seconds(0.4);
	assert!(place(&rig, fruit).translation.y < 0.4, "the fruit falls");
	assert!(place(&rig, stone).translation.y > 0.7);
}

#[test]
fn it_falls_when_whoever_has_it_is_gone() {
	let (mut rig, _, fruit) = two_people();
	let height = place(&rig, fruit).translation.y;
	rig.app.world_mut().despawn(rig.entity);
	rig.seconds(0.3);
	assert!(place(&rig, fruit).translation.y < height - 0.3);
}

#[test]
fn a_hand_opens_when_what_it_holds_is_gone() {
	let (mut rig, _, fruit) = two_people();
	let closed = fingers(&rig, "r");
	rig.app.world_mut().despawn(fruit);
	rig.steps(1);
	assert_eq!(rig.character().held(Hand::Right), None);
	rig.seconds(SETTLES);
	assert!(unlike(&fingers(&rig, "r"), &closed) > 0.5);

	// What was never there, or is nothing to hold, is not in it either.
	for nothing in [
		Touch::at(fruit),
		Touch::at(Vec3::ZERO),
		Touch::on_bone(rig.entity, "head"),
	] {
		rig.character_mut().hold(Hand::Right, nothing);
		rig.steps(2);
		assert_eq!(rig.character().held(Hand::Right), None);
	}
}

#[test]
fn it_may_hang_from_something_that_moves() {
	let mut rig = playing("dance");
	let cart = put(&mut rig, Transform3d::from_xyz(3.0, 0.0, 1.0));
	let fruit = put(&mut rig, Transform3d::IDENTITY);
	rig.app.world_mut().insert_component(fruit, Parent(cart));
	rig.character_mut().hold(Hand::Right, from_above(fruit));
	let mut then = None;

	for step in 0..60 {
		let above = Transform3d {
			translation: Vec3::new(3.0 - 0.02 * step as f32, 0.1, 1.0),
			rotation: Quat::from_rotation_y(0.05 * step as f32),
			scale: Vec3::splat(2.0),
		};
		rig.app.world_mut().insert_component(cart, above);
		rig.steps(1);
		let local = place(&rig, fruit).translation;
		let world = above.translation + above.rotation * (local * above.scale);
		let back = rig.turn("hand_r").conjugate();
		let at = back * (world - rig.bone("hand_r"));
		let first = *then.get_or_insert(at);
		assert!(
			at.distance(first) < SAME,
			"{at} in step {step}, not {first}"
		);
	}
}
