//! Hands that go to something: they get there, lie on it, stay on it, and say so
//! when they cannot. The figure is made in code; see `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;
#[path = "support/rig.rs"]
mod rig;

use std::sync::Arc;

use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_game::Body;
use leptoskit_game::Character;
use leptoskit_game::Entity;
use leptoskit_game::Gaze;
use leptoskit_game::Hand;
use leptoskit_game::Mesh3d;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Parts3d;
use leptoskit_game::Reach;
use leptoskit_game::Touch;
use leptoskit_game::Transform3d;
use rig::Rig;
use rig::STEP;
use rig::follow_motion;
use rig::still;

const HANDS: [(Hand, &str, f32); 2] = [(Hand::Left, "l", 1.0), (Hand::Right, "r", -1.0)];
const DIGITS: [&str; 4] = ["thumb", "index", "middle", "pinky"];
/// The radius of something to hold on to.
const HANDLE: f32 = 0.015;
/// Seconds after which everything is where it goes.
const SETTLES: f32 = 2.0;
/// Where the figure's left shoulder is while it stands.
const SHOULDER: Vec3 = Vec3::new(0.2, 1.39, 0.0);
/// Where a surface is from the left shoulder, and the way it faces.
type Place = ([f32; 3], [f32; 3]);
const WALL: Place = ([0.0, -0.05, 0.42], [0.0, 0.0, -1.0]);
const HIGH_WALL: Place = ([0.0, 0.03, 0.42], [0.0, 0.0, -1.0]);
const TABLE: Place = ([0.0, -0.4, 0.3], [0.0, 1.0, 0.0]);
const RAIL: Place = ([0.0, -0.2, 0.35], [0.0, 1.0, 0.0]);
/// A wall that is too far away for the arm alone.
const FAR_WALL: Place = ([0.0, -0.3, 0.6], [0.0, 0.0, -1.0]);
/// Before its other shoulder, where its wrist does not turn far enough.
const CROSSWISE: Place = ([-0.3, -0.19, 0.3], [0.0, 0.3, -1.0]);
/// The far side of something, where it does not bend far enough.
const FAR_SIDE: Place = ([-0.3, -0.1, 0.4], [0.0, 0.0, 1.0]);
/// Besides the first two: a post at the side, a shelf, a child's shoulder, and the
/// underside of something over its head.
const PLACES: [Place; 6] = [
	WALL,
	TABLE,
	([0.25, -0.1, 0.3], [-1.0, 0.0, 0.0]),
	([0.05, 0.1, 0.35], [0.0, 0.8, -0.6]),
	([0.25, -0.35, 0.15], [0.0, 1.0, 0.0]),
	([0.1, 0.35, 0.2], [0.0, -0.6, -0.8]),
];

fn person(model: &Arc<Asset>) -> Character {
	let body = Arc::new(Body::new(model).unwrap());
	let motions = [
		Motion::new("stand"),
		Motion::new("walk").between(1.0, 2.0),
		Motion::new("dance"),
		Motion::new("sit"),
	];
	let motions = motions.iter().fold(Motions::new(), |motions, motion| {
		motions.with(&body, motion).unwrap()
	});
	let mut character = Character::new(&body, &Arc::new(motions)).seed(4);
	character.set_idle_motion(0.0);

	character
}

fn playing(motion: &'static str) -> Rig {
	let mut rig = Rig::new(person(&figure::figure(1.0)).playing(motion), still);
	rig.steps(1);

	rig
}

/// A place for the hand on this side, and the way it faces, in the world.
fn place((at, faces): Place, side: f32) -> (Vec3, Vec3) {
	let mirror = Vec3::new(side, 1.0, 1.0);
	let at = SHOULDER + Vec3::from_array(at);

	(at * mirror, (Vec3::from_array(faces) * mirror).normalize())
}

fn on(surface: Place, side: f32) -> Touch {
	let (at, faces) = place(surface, side);
	Touch::at(at).facing(faces)
}

/// Brings a hand onto something, and waits until all is still.
fn reach(rig: &mut Rig, hand: Hand, touch: impl Into<Touch>) {
	rig.character_mut().reach_for(hand, touch);
	rig.seconds(SETTLES);
	assert_eq!(rig.character().hand(hand), Reach::There);
}

/// The skin of one bone of a hand, in the world.
fn skin(rig: &Rig, bone: &str) -> [Vec3; 8] {
	figure::corners(bone).map(|corner| rig.on_bone(bone, corner))
}

/// How far the skin of `bone` is over a surface that faces `out` at `at`, where
/// it is nearest.
fn over(rig: &Rig, bone: &str, (at, out): (Vec3, Vec3)) -> f32 {
	let heights = skin(rig, bone).map(|corner| (corner - at).dot(out));
	heights.into_iter().fold(f32::INFINITY, f32::min)
}

/// Says that a hand lies flat on a surface there: the palm, and every finger and
/// the thumb, and none of it is more than 5 mm inside.
fn assert_lies_flat(rig: &Rig, side: &str, surface: (Vec3, Vec3), what: &str) {
	let palm = over(rig, &format!("hand_{side}"), surface);
	assert!(
		(-0.005..0.001).contains(&palm),
		"{what}: the palm at {palm}"
	);

	for digit in DIGITS {
		let bones = ["01", "02", "03"].map(|joint| format!("{digit}_{joint}_{side}"));
		let heights = bones.map(|bone| over(rig, &bone, surface));
		let least = heights.into_iter().fold(f32::INFINITY, f32::min);
		assert!(least > -0.005, "{what}: the {digit} at {heights:?}");
		assert!(
			heights[2] < 0.008,
			"{what}: the tip of the {digit} at {heights:?}"
		);
	}
}

/// The middle of the palm, on the left hand, as far into the skin as flesh gives
/// way.
const PALM: Vec3 = Vec3::new(0.003 - figure::PALM, -0.55 * figure::KNUCKLES, 0.0);

/// The middle of the palm in the world.
fn palm(rig: &Rig, side: &str) -> Vec3 {
	let mirror = Vec3::new(if side == "l" { 1.0 } else { -1.0 }, 1.0, 1.0);
	rig.on_bone(&format!("hand_{side}"), PALM * mirror)
}

/// Says that the middle of a palm is on its place on a surface that faces `out`.
/// A hand whose wrist does not turn far enough is on one edge, and its palm a
/// little over it.
fn assert_is_on(rig: &Rig, side: &str, (at, out): (Vec3, Vec3), what: &str) {
	let way = palm(rig, side) - at;
	let (over, aside) = (way.dot(out), way.reject_from(out).length());
	assert!(aside < 0.0015, "{what}: the {side} palm is {aside} m aside");
	assert!(
		(-0.001..0.04).contains(&over),
		"{what}: the {side} palm is {over} m over it"
	);
}

/// The angle at a joint in degrees, 0 for one that is straight.
fn bend(rig: &Rig, bones: [&str; 3]) -> f32 {
	let [from, joint, to] = bones.map(|bone| rig.bone(bone));
	(joint - from).angle_between(to - joint).to_degrees()
}

/// How far a palm is turned about its forearm from where it faces the body, in
/// degrees.
fn roll(rig: &Rig, side: &str) -> f32 {
	let [upper, elbow, wrist] =
		["upperarm", "lowerarm", "hand"].map(|bone| rig.bone(&format!("{bone}_{side}")));
	let fore = (wrist - elbow).normalize();
	let hinge = (elbow - upper).cross(fore).normalize();
	let inwards = if side == "l" { Vec3::NEG_X } else { Vec3::X };
	let turn = rig.turn(&format!("hand_{side}"));
	let unbend = Quat::from_rotation_arc(turn * Vec3::NEG_Y, fore);
	let palm = unbend * (turn * inwards);
	let straight = if side == "l" { hinge } else { -hinge };

	fore.dot(straight.cross(palm))
		.atan2(straight.dot(palm))
		.to_degrees()
}

/// Moves on, and returns how the speed of a joint changed the most from one step
/// to the next, in metres per second.
fn jolt(rig: &mut Rig, joint: &str, seconds: f32, mut each: impl FnMut(&mut Rig, f32)) -> f32 {
	let mut places = vec![rig.bone(joint)];
	let mut most = 0.0_f32;

	for step in 0..(seconds / STEP).round() as usize {
		each(rig, step as f32 * STEP);
		rig.steps(1);
		places.push(rig.bone(joint));

		if let [.., before, then, now] = places[..] {
			most = most.max(((now - then) - (then - before)).length() / STEP);
		}
	}

	most
}

/// More than this between two steps looks like a jolt, in metres per second.
const JOLT: f32 = 0.45;

fn assert_same_pose(rig: &Rig, other: &Rig, but: &[&str]) {
	for (bone, (one, other)) in rig::JOINTS
		.iter()
		.zip(rig.joints().into_iter().zip(other.joints()))
	{
		assert!(
			but.contains(bone) || one.distance(other) < 1.0e-4,
			"{bone} is {} m off",
			one.distance(other)
		);
	}
}

#[test]
fn a_hand_gets_to_its_place_and_lies_flat_on_it() {
	for (hand, side, of) in HANDS {
		for spot in PLACES {
			let mut rig = playing("stand");
			let (at, faces) = place(spot, of);
			rig.character_mut()
				.reach_for(hand, Touch::at(at).facing(faces));
			assert_eq!(rig.character().hand(hand), Reach::Reaching);
			rig.seconds(SETTLES);

			let what = format!("{hand:?} on {spot:?}");
			assert_eq!(rig.character().hand(hand), Reach::There, "{what}");
			assert_is_on(&rig, side, (at, faces), &what);
			assert_lies_flat(&rig, side, (at, faces), &what);
		}
	}
}

#[test]
fn a_child_somewhere_in_the_world_reaches_as_well() {
	/// How large the model is, and how it is scaled in the world.
	const SIZES: [(f32, f32); 3] = [(0.6, 1.0), (1.0, 0.6), (1.0, 1.4)];
	/// In metres, however large they are.
	const ABOVE: f32 = 0.04;

	for (size, scale) in SIZES {
		let place = Transform3d {
			translation: Vec3::new(3.0, 1.0, -2.0),
			rotation: Quat::from_rotation_y(2.0),
			scale: Vec3::splat(scale),
		};
		let character = person(&figure::figure(size)).playing("stand");
		let mut rig = Rig::new(character, move |_, at| *at = place);
		rig.steps(1);
		let size = size * scale;
		let to_world = |at: Vec3| place.translation + place.rotation * at * size;
		let at = to_world(SHOULDER + Vec3::from_array(WALL.0));
		let faces = place.rotation * Vec3::NEG_Z;
		let touch = Touch::at(at - faces * ABOVE).above(ABOVE);
		reach(&mut rig, Hand::Left, touch.facing(faces));
		let knuckle = rig.bone("middle_01_l").distance(rig.bone("hand_l"));
		assert!((knuckle / size - figure::KNUCKLES).abs() < 1.0e-3);
		let at_palm = rig.on_bone("hand_l", PALM * (size / scale));
		assert!(at_palm.distance(at) < 0.005 * size, "{at_palm} on {at}");
	}
}

#[test]
fn no_bone_is_stretched_and_no_joint_bends_too_far_on_the_way() {
	for (hand, side, of) in HANDS {
		let names =
			["upperarm", "lowerarm", "hand", "middle_01"].map(|bone| format!("{bone}_{side}"));
		let [upper, fore, wrist, knuckle] = names.each_ref().map(String::as_str);
		let mut rig = playing("dance");

		for turn in 0..12 {
			// Anywhere around it, also where it does not get to.
			let around = Quat::from_rotation_y(turn as f32 * 2.4);
			let far = 0.2 + 0.05 * (turn % 5) as f32;
			let way = around * Vec3::new(0.0, 0.3 - 0.06 * turn as f32, far);
			let touch = Touch::at((SHOULDER + way) * Vec3::new(of, 1.0, 1.0));
			rig.character_mut().reach_for(hand, touch);

			for _ in 0..30 {
				rig.steps(1);
				let lengths = [(upper, fore, 0.28), (fore, wrist, 0.26)];
				for (from, to, length) in lengths {
					let now = rig.bone(from).distance(rig.bone(to));
					assert!((now - length).abs() < 1.0e-4, "{from} is {now} m long");
				}
				let elbow = bend(&rig, [upper, fore, wrist]);
				let hand = bend(&rig, [fore, wrist, knuckle]);
				assert!(elbow < 150.5, "the elbow is bent by {elbow}");
				// 75° back and 25° aside at once, and what the motion still adds.
				assert!(hand < 82.0, "the wrist is bent by {hand}");

				// A straight arm does not say how its forearm is rolled.
				if elbow > 10.0 {
					let roll = roll(&rig, side);
					assert!(roll.abs() < 85.0, "the forearm is rolled by {roll}");
				}
			}
		}
	}
}

#[test]
fn a_hand_whose_wrist_does_not_turn_that_far_rests_on_its_edge() {
	for (spot, fingers) in [(CROSSWISE, None), (FAR_SIDE, Some(Vec3::Y))] {
		let mut rig = playing("stand");
		let (at, faces) = place(spot, 1.0);
		let touch = Touch::at(at).facing(faces);
		let touch = fingers.map_or(touch.clone(), |way| touch.pointing(way));
		reach(&mut rig, Hand::Left, touch);
		let palm = over(&rig, "hand_l", (at, faces));
		assert!((-0.005..0.01).contains(&palm), "the palm is {palm} over it");
	}
}

#[test]
fn a_wrist_makes_an_effort_before_the_hand_tilts() {
	/// A wall at the height of the chest.
	const LOW_WALL: Place = ([0.1, -0.1, 0.4], [0.0, 0.0, -1.0]);
	let mut rig = playing("stand");
	let (at, faces) = place(LOW_WALL, 1.0);
	let touch = Touch::at(at).facing(faces).pointing(Vec3::Y).chest(0.0);
	reach(&mut rig, Hand::Left, touch);
	let bent = bend(&rig, ["lowerarm_l", "hand_l", "middle_01_l"]);
	assert!((66.0..76.0).contains(&bent), "the wrist is bent by {bent}");
	assert_lies_flat(&rig, "l", (at, faces), "wall");
}

#[test]
fn a_hand_sets_out_and_comes_back_softly() {
	for (hand, side, of) in HANDS {
		let mut rig = playing("stand");
		let mut other = playing("stand");
		rig.character_mut().reach_for(hand, on(WALL, of));
		let there = jolt(&mut rig, &format!("hand_{side}"), SETTLES, |_, _| {});
		rig.character_mut().let_go(hand);
		assert_eq!(rig.character().hand(hand), Reach::Free);
		let back = jolt(&mut rig, &format!("hand_{side}"), SETTLES, |_, _| {});
		other.seconds(2.0 * SETTLES);
		assert!(there < JOLT && back < JOLT, "{there} there, {back} back");

		assert_same_pose(&rig, &other, &[]);
	}
}

#[test]
fn a_hand_changes_its_mind_softly_at_any_time() {
	for after in [0.0, 0.05, 0.15, 0.3, 0.45] {
		let mut rig = playing("stand");
		let mut told = 0;
		rig.character_mut().reach_for(Hand::Left, on(WALL, 1.0));
		let jolt = jolt(&mut rig, "hand_l", 3.0, |rig, time| {
			let character = rig.character_mut();

			if told == 0 && time > after {
				character.let_go(Hand::Left);
				told = 1;
			} else if told == 1 && time > 1.5 * after {
				character.reach_for(Hand::Left, on(TABLE, 1.0));
				told = 2;
			} else if told == 2 && time > 2.5 * after {
				character.reach_for(Hand::Left, on(WALL, 1.0));
				told = 3;
			}
		});

		assert_eq!(rig.character().hand(Hand::Left), Reach::There);
		assert!(
			jolt < 1.5 * JOLT,
			"after {after} s it is jolted by {jolt} m/s"
		);
	}
}

#[test]
fn it_takes_as_long_as_it_is_told() {
	/// What it is told, and the least and the most it may take.
	const TAKES: [(Option<f32>, f32, f32); 3] = [
		(None, 0.3, 0.75),
		(Some(1.5), 1.45, 1.6),
		(Some(0.1), 0.05, 0.25),
	];

	for (seconds, at_least, at_most) in TAKES {
		let mut rig = playing("stand");
		let touch = seconds.map_or_else(|| on(WALL, 1.0), |seconds| on(WALL, 1.0).over(seconds));
		rig.character_mut().reach_for(Hand::Left, touch);
		let mut steps = 0;

		while rig.character().hand(Hand::Left) == Reach::Reaching {
			rig.steps(1);
			steps += 1;
		}

		let took = steps as f32 * STEP;
		assert!(
			(at_least..at_most).contains(&took),
			"{seconds:?} takes {took} s"
		);
	}
}

/// A thing without a shape of its own.
fn thing(rig: &mut Rig, at: Vec3) -> Entity {
	rig.app
		.world_mut()
		.spawn((Transform3d::from_translation(at),))
}

fn put(rig: &mut Rig, thing: Entity, place: Transform3d) {
	*rig.app
		.world_mut()
		.get_component_mut::<Transform3d>(thing)
		.unwrap() = place;
}

/// Half of how wide a basket is, and where two hands hold it.
const BASKET: f32 = 0.18;
const HELD_AT: Vec3 = Vec3::new(0.0, 1.1, 0.33);
/// How far it moves and turns as it sways.
const SWAYS: Vec3 = Vec3::new(0.08, 0.1, 0.0);
const TURNS: Vec3 = Vec3::new(0.0, 0.3, 0.2);

/// Where the basket is after `time` seconds.
fn swaying(time: f32) -> Transform3d {
	let [slow, fast] = [2.0, 3.0].map(|pace| (time * pace).sin());

	Transform3d {
		translation: HELD_AT + SWAYS * Vec3::new(fast, slow, 0.0),
		rotation: Quat::from_scaled_axis(TURNS * Vec3::new(0.0, slow, fast)),
		..Transform3d::IDENTITY
	}
}

#[test]
fn both_hands_stay_on_what_moves_in_the_same_step() {
	let mut rig = playing("stand");
	let basket = thing(&mut rig, swaying(0.0).translation);

	for (hand, _, of) in HANDS {
		let side = Touch::at(basket).offset(Vec3::X * BASKET * of);
		rig.character_mut()
			.reach_for(hand, side.facing(Vec3::X * of));
	}

	rig.seconds(1.0);

	for step in 0..240 {
		let place = swaying(step as f32 * STEP);
		put(&mut rig, basket, place);
		rig.steps(1);

		for (hand, side, of) in HANDS {
			let at = place.translation + place.rotation * Vec3::X * BASKET * of;
			assert_eq!(rig.character().hand(hand), Reach::There, "in step {step}");
			let surface = (at, place.rotation * Vec3::X * of);
			assert_is_on(&rig, side, surface, &format!("step {step}"));
		}
	}
}

#[test]
fn who_cannot_reach_it_says_how_far_off_it_is_and_does_nothing() {
	let mut rig = playing("dance");
	let mut other = playing("dance");
	const AWAY: Vec3 = Vec3::new(0.3, 0.0, 1.5);
	let at = |nearer: f32| SHOULDER + AWAY - Vec3::Z * nearer;
	rig.character_mut()
		.reach_for(Hand::Left, Touch::at(at(0.0)));
	rig.seconds(0.5);
	other.seconds(0.5);
	assert_same_pose(&rig, &other, &[]);

	let Reach::OutOfReach(metres) = rig.character().hand(Hand::Left) else {
		panic!("it does not get there");
	};
	assert!((0.5..1.1).contains(&metres), "{metres} m");

	// So much nearer it does, wherever the dance has the shoulder.
	reach(&mut rig, Hand::Left, Touch::at(at(metres + 0.15)));
}

#[test]
fn a_hand_lets_go_softly_of_what_moves_away() {
	let mut rig = playing("stand");
	let mut other = playing("stand");
	let start = SHOULDER + Vec3::from_array(WALL.0);
	let post = thing(&mut rig, start);
	rig.character_mut()
		.reach_for(Hand::Left, Touch::at(post).facing(Vec3::NEG_Z));
	rig.seconds(1.0);
	let mut changes = Vec::new();

	let jolt = jolt(&mut rig, "hand_l", 3.0, |rig, time| {
		// It starts softly itself.
		let away = Vec3::Z * 0.15 * time * time;
		put(rig, post, Transform3d::from_translation(start + away));
		let state = rig.character().hand(Hand::Left);
		let state = std::mem::discriminant(&state);

		if changes.last() != Some(&state) {
			changes.push(state);
		}
	});
	other.seconds(4.0);

	assert_eq!(changes.len(), 2, "it is there, and then out of reach");
	assert!(matches!(
		rig.character().hand(Hand::Left),
		Reach::OutOfReach(_)
	));
	assert!(jolt < JOLT, "it is jolted by {jolt} m/s");
	assert_same_pose(&rig, &other, &[]);
}

#[test]
fn a_hand_does_not_dither_at_the_edge_of_its_reach() {
	/// Metres a second, and metres.
	const SLOWLY: f32 = 0.006;
	const TREMBLES: f32 = 0.005;
	let mut rig = playing("stand");
	// Slowly through the edge, trembling by half a centimetre.
	let edge = |time: f32| {
		place(FAR_WALL, 1.0).0 + Vec3::Z * (time * SLOWLY + (time * 42.0).sin() * TREMBLES)
	};
	let post = thing(&mut rig, edge(0.0));
	rig.character_mut()
		.reach_for(Hand::Left, Touch::at(post).facing(Vec3::NEG_Z));
	let mut lets_go = 0;
	let mut had_it = false;

	for step in 0..1200 {
		let at = edge(step as f32 * STEP);
		put(&mut rig, post, Transform3d::from_translation(at));
		rig.steps(1);
		let is_on_it = !matches!(rig.character().hand(Hand::Left), Reach::OutOfReach(_));
		lets_go += usize::from(had_it && !is_on_it);
		had_it = is_on_it;
	}

	assert_eq!(lets_go, 1);
}

#[test]
fn a_hand_goes_anew_to_what_jumps() {
	const JUMP: Vec3 = Vec3::new(-0.15, 0.1, -0.05);
	let mut rig = playing("stand");
	let (first, faces) = place(WALL, 1.0);
	let second = first + JUMP;
	let post = thing(&mut rig, first);
	rig.character_mut()
		.reach_for(Hand::Left, Touch::at(post).facing(faces));
	rig.seconds(1.0);
	assert_eq!(rig.character().hand(Hand::Left), Reach::There);

	put(&mut rig, post, Transform3d::from_translation(second));
	rig.steps(1);
	assert_eq!(rig.character().hand(Hand::Left), Reach::Reaching);
	let jolt = jolt(&mut rig, "hand_l", 1.0, |_, _| {});
	assert!(jolt < JOLT, "it is jolted by {jolt} m/s");
	assert_eq!(rig.character().hand(Hand::Left), Reach::There);
	assert_is_on(&rig, "l", (second, faces), "the second place");
}

#[test]
fn what_is_gone_or_has_no_such_part_is_out_of_reach() {
	let mut rig = playing("stand");
	let mut other = playing("stand");
	let post = thing(&mut rig, SHOULDER + Vec3::from_array(WALL.0));
	let gone = |rig: &Rig| rig.character().hand(Hand::Left) == Reach::OutOfReach(f32::INFINITY);

	for touch in [
		Touch::on(post, "handle"),
		Touch::on_bone(post, "hand_l"),
		Touch::on_bone(rig.entity, "tail"),
	] {
		rig.character_mut().reach_for(Hand::Left, touch);
		rig.steps(1);
		assert!(gone(&rig));
	}

	rig.character_mut().reach_for(Hand::Left, post);
	rig.seconds(1.0);
	assert_eq!(rig.character().hand(Hand::Left), Reach::There);
	rig.app.world_mut().despawn(post);
	let jolt = jolt(&mut rig, "hand_l", SETTLES, |_, _| {});
	assert!(gone(&rig) && jolt < JOLT, "it is jolted by {jolt} m/s");
	other.steps(3 + 60 + 120);
	assert_same_pose(&rig, &other, &[]);
}

#[test]
fn a_hand_on_somebody_is_exact_in_every_step() {
	/// How large the second of them is, and where they are.
	const CHILD: f32 = 0.7;
	const BESIDE: Vec3 = Vec3::new(0.25, 0.0, 0.35);
	/// The same when the first one is touched.
	const BEHIND: Vec3 = Vec3::new(-0.05, 0.55, -0.25);
	const SKIN: f32 = 0.03;

	// Of the two entities the one who is touched is the last, and the first.
	for later in [false, true] {
		let mut rig = playing("stand");
		let friend = person(&figure::figure(CHILD)).playing("dance");
		let at = Transform3d::from_translation(BESIDE);
		let friend = rig.app.world_mut().spawn((at, friend));
		let (dad, boy) = if later {
			(friend, rig.entity)
		} else {
			(rig.entity, friend)
		};

		if later {
			// They change places and motions.
			let world = rig.app.world_mut();
			*world.get_component_mut::<Transform3d>(dad).unwrap() =
				Transform3d::from_translation(BEHIND);
			world
				.get_component_mut::<Character>(boy)
				.unwrap()
				.play("dance");
			world
				.get_component_mut::<Character>(dad)
				.unwrap()
				.play("stand");
		}

		let shoulder = Touch::on_bone(boy, "upperarm_l")
			.facing(Vec3::Y)
			.above(SKIN);
		let world = rig.app.world_mut();
		world
			.get_component_mut::<Character>(dad)
			.unwrap()
			.reach_for(Hand::Left, shoulder);
		rig.seconds(SETTLES);

		for _ in 0..60 {
			rig.steps(1);
			let (father, son) = (seen(&rig, dad), seen(&rig, boy));
			assert_eq!(father.0.hand(Hand::Left), Reach::There, "{later}");
			let joint = son.0.bone("upperarm_l").unwrap();
			let up = joint.rotation * Vec3::Y;
			let place = son.1.translation + joint.translation + up * SKIN;
			let hand = father.0.bone("hand_l").unwrap();
			let size = if later { CHILD } else { 1.0 };
			let palm = PALM * size;
			let palm = father.1.translation + hand.translation + hand.rotation * palm;
			assert!(
				palm.distance(place) < 0.002,
				"{} m off",
				palm.distance(place)
			);
		}
	}
}

fn seen(rig: &Rig, entity: Entity) -> (&Character, Transform3d) {
	let world = rig.app.world();
	(
		world.get_component::<Character>(entity).unwrap(),
		*world.get_component::<Transform3d>(entity).unwrap(),
	)
}

#[test]
fn a_named_part_says_where_the_hand_goes_and_how_it_lies() {
	let mut rig = playing("stand");
	// Any model will do as the thing. The figure faces along +Z, and its head is
	// at 1.52 m. As high as the shoulder, the hand lies with its fingers up.
	let (head, faces) = place(HIGH_WALL, 1.0);
	let scale = 0.5;
	let thing = Transform3d {
		translation: head - Vec3::Y * 1.52 * scale,
		rotation: Quat::from_rotation_y(std::f32::consts::PI),
		scale: Vec3::splat(scale),
	};
	let mesh = Mesh3d::new(figure::figure(1.0));
	let thing = rig.app.world_mut().spawn((thing, mesh));
	reach(&mut rig, Hand::Left, Touch::on(thing, "head"));
	assert_is_on(&rig, "l", (head, faces), "head");
	assert_lies_flat(&rig, "l", (head, faces), "head");
	let fingers = rig.bone("middle_01_l") - rig.bone("hand_l");
	assert!(fingers.normalize().y > 0.95, "the fingers go up: {fingers}");
}

#[test]
fn a_hand_stays_on_a_part_that_the_game_moves() {
	const TURN: f32 = 0.4;
	const RISES: f32 = 0.05;
	/// Where the figure's chest and its head are in the model.
	const CHEST: Vec3 = Vec3::new(0.0, 1.22, 0.0);
	const HEAD: Vec3 = Vec3::new(0.0, 0.3, 0.0);

	let mut rig = playing("stand");
	let (place, faces) = place(WALL, 1.0);
	let thing = Transform3d {
		translation: place - CHEST - HEAD,
		..Transform3d::IDENTITY
	};
	let mesh = Mesh3d::new(figure::figure(1.0));
	let thing = rig.app.world_mut().spawn((thing, mesh, Parts3d::default()));
	let head = Touch::on(thing, "head").facing(faces);
	reach(&mut rig, Hand::Left, head);

	for step in 0..60 {
		let share = step as f32 / 60.0;
		let turn = Quat::from_rotation_y(TURN * share) * Quat::from_rotation_x(-TURN * share);
		let up = Vec3::Y * RISES * share;
		let world = rig.app.world_mut();
		let parts = world.get_component_mut::<Parts3d>(thing).unwrap();
		parts.part("spine_02").rotation = turn;
		parts.part("head").translation = up;
		rig.steps(1);

		// What hangs from a part goes with it, and moves within it.
		let head = place - HEAD + turn * (HEAD + up);
		assert_eq!(rig.character().hand(Hand::Left), Reach::There);
		assert_is_on(&rig, "l", (head, faces), "the head");
	}
}

#[test]
fn a_hand_without_orders_lies_on_the_near_side() {
	for (hand, side, of) in HANDS {
		let mut rig = playing("stand");
		let (at, _) = place(WALL, of);
		rig.character_mut().reach_for(hand, at);
		rig.seconds(SETTLES);
		assert_eq!(rig.character().hand(hand), Reach::There);
		let out = rig.turn(&format!("hand_{side}")) * Vec3::X * of;
		assert!(out.dot((SHOULDER * Vec3::new(of, 1.0, 1.0) - at).normalize()) > 0.9);
	}
}

#[test]
fn the_chest_helps_only_an_arm_that_is_too_short() {
	let legs = [
		"pelvis", "spine_01", "thigh_l", "calf_l", "foot_l", "thigh_r", "calf_r", "foot_r",
	];
	let arm = ["lowerarm_l", "hand_l"];
	let near = on(WALL, 1.0);
	let far = on(FAR_WALL, 1.0);
	let mut other = playing("stand");
	other.seconds(SETTLES);

	let mut rig = playing("stand");
	rig.character_mut().reach_for(Hand::Left, near);
	rig.seconds(SETTLES);
	assert_same_pose(&rig, &other, &arm);

	let mut rig = playing("stand");
	reach(&mut rig, Hand::Left, far.clone());
	let turned = other.turn("spine_02").angle_between(rig.turn("spine_02"));
	assert!(
		(0.1..0.45).contains(&turned),
		"the chest is turned by {turned}"
	);

	for bone in legs {
		assert!(
			rig.bone(bone).distance(other.bone(bone)) < 1.0e-4,
			"{bone} moved"
		);
	}

	let mut rig = playing("stand");
	rig.character_mut().reach_for(Hand::Left, far.chest(0.0));
	rig.seconds(SETTLES);
	assert!(matches!(
		rig.character().hand(Hand::Left),
		Reach::OutOfReach(_)
	));
	assert_same_pose(&rig, &other, &[]);
}

#[test]
fn who_looks_and_reaches_does_both() {
	let mut rig = playing("stand");
	const TARGET: Vec3 = Vec3::new(-1.5, 1.2, 1.5);
	let far = on(FAR_WALL, 1.0);
	let mut alone = playing("stand");
	alone.character_mut().reach_for(Hand::Left, far.clone());
	alone.seconds(3.0);
	rig.character_mut().look_at(Gaze::at(TARGET).chest(1.0));
	rig.character_mut().reach_for(Hand::Left, far);
	rig.seconds(3.0);

	assert_eq!(rig.character().hand(Hand::Left), Reach::There);
	let looks = ["eye_l", "eye_r"].map(|eye| rig.turn(eye) * Vec3::Z);
	let way = TARGET - (rig.bone("eye_l") + rig.bone("eye_r")) / 2.0;
	let off = (looks[0] + looks[1]).angle_between(way).to_degrees();
	assert!(off < 1.0, "it looks {off} degrees past it");
	// The chest is the hand's.
	assert!(rig.turn("spine_02").angle_between(alone.turn("spine_02")) < 1.0e-3);
}

#[test]
fn a_hand_stays_where_it_is_while_the_body_sits_down() {
	let mut rig = playing("stand");
	const LOW_TABLE: Vec3 = Vec3::new(0.3, 0.95, 0.35);
	reach(&mut rig, Hand::Left, Touch::at(LOW_TABLE).facing(Vec3::Y));
	rig.character_mut().play("sit");

	for _ in 0..90 {
		rig.steps(1);
		assert_eq!(rig.character().hand(Hand::Left), Reach::There);
		assert_is_on(&rig, "l", (LOW_TABLE, Vec3::Y), "table");
	}

	assert!(rig.bone("pelvis").y < 0.6, "it sits");
}

#[test]
fn a_hand_stays_on_a_rail_while_its_owner_walks_past() {
	const AHEAD: Vec3 = Vec3::new(0.4, 1.05, 0.8);
	let walker = person(&figure::figure(1.0)).playing("walk");
	let mut rig = Rig::new(walker, follow_motion);
	rig.seconds(0.5);
	let at = rig.place().translation + AHEAD;
	rig.character_mut()
		.reach_for(Hand::Left, Touch::at(at).facing(Vec3::Y));
	let mut held = 0;

	let jolt = jolt(&mut rig, "hand_l", 1.5, |rig, _| {
		if rig.character().hand(Hand::Left) == Reach::There {
			assert_is_on(rig, "l", (at, Vec3::Y), "rail");
			held += 1;
		}
	});

	assert!(held > 5, "it was on it for {held} steps");
	assert!(jolt < 1.5 * JOLT, "it is jolted by {jolt} m/s");
	assert!(matches!(
		rig.character().hand(Hand::Left),
		Reach::OutOfReach(_)
	));
}

#[test]
fn the_same_orders_end_in_the_same_pose() {
	let run = || {
		let mut rig = playing("dance");
		rig.character_mut().reach_for(Hand::Left, on(WALL, 1.0));
		rig.character_mut().reach_for(Hand::Right, on(WALL, -1.0));
		rig.seconds(1.0);
		rig.joints()
	};
	assert_eq!(run(), run());
}

/// The skin of one bone of a finger on the side of the palm, along its middle,
/// on the left hand.
fn pads(rig: &Rig, bone: &str) -> [Vec3; 7] {
	std::array::from_fn(|step| {
		let along = figure::FINGER * step as f32 / 6.0;
		rig.on_bone(bone, Vec3::new(-figure::PAD, -along, 0.0))
	})
}

/// A hand around a bar with this `radius`, and the middle of that.
fn hold(hand: Hand, mirror: f32, radius: f32) -> (Rig, Vec3) {
	let mut rig = playing("stand");
	let middle = place(RAIL, mirror).0 - Vec3::Y * radius;
	let bar = Touch::at(middle).facing(Vec3::Y).pointing(Vec3::Z);
	reach(&mut rig, hand, bar.grip(radius));

	(rig, middle)
}

#[test]
fn fingers_close_around_a_bar_of_any_thickness() {
	// A handle, a rail, a branch, and a barrel.
	for radius in [0.012, 0.02, 0.05, 0.3] {
		let (rig, middle) = hold(Hand::Left, 1.0, radius);
		let over = |point: Vec3| (point - middle).reject_from(Vec3::X).length() - radius;

		for finger in ["index", "middle", "pinky"] {
			let bones = ["01", "02", "03"].map(|joint| format!("{finger}_{joint}_l"));
			let heights = bones.map(|bone| {
				let pads = pads(&rig, &bone).map(over);
				pads.into_iter().fold(f32::INFINITY, f32::min)
			});
			let what = format!("the {finger} on a bar of {radius} m: {heights:?}");
			assert!(
				heights.iter().all(|over| (-0.004..0.012).contains(over)),
				"{what}"
			);
			assert!(heights[1] < 0.004, "{what}");
		}

		// The thumb goes down the near side of what it can hold, and lies on top of
		// what it cannot.
		let thumb = ["thumb_02_l", "thumb_03_l"].map(|bone| rig.bone(bone) - middle);
		let down = thumb.map(|joint| radius - joint.y);
		assert!(thumb[0].z < 0.0, "{thumb:?} on {radius} m");
		assert_eq!(down[1] > 0.01, radius < 0.04, "{down:?} on {radius} m");
		let is_beside = (rig.bone("index_01_l").x - middle.x - thumb[1].x).abs() > 0.03;
		assert_eq!(is_beside, radius > 0.04, "{thumb:?} on {radius} m");
	}
}

/// Points along the middle of one of the last two bones of the thumb or of a
/// finger.
fn inside(rig: &Rig, bone: &str) -> [Vec3; 9] {
	let along = if bone.starts_with("thumb") {
		figure::thumb_lies(bone.ends_with('r')) * Vec3::NEG_Y
	} else {
		Vec3::NEG_Y
	};

	// Its end is round: the skin goes on from there for half of how thick it is.
	let length = figure::FINGER - figure::PAD;
	std::array::from_fn(|step| rig.on_bone(bone, along * (length * step as f32 / 8.0)))
}

#[test]
fn the_thumb_faces_the_fingers_across_what_it_can_hold() {
	for (hand, side, mirror) in HANDS {
		for radius in [0.02, 0.025, 0.03] {
			let (rig, middle) = hold(hand, mirror, radius);
			let [root, second, last] =
				["01", "02", "03"].map(|joint| format!("thumb_{joint}_{side}"));
			let over = |point: Vec3| (point - middle).reject_from(Vec3::X).length() - radius;
			let heights = [&second, &last].map(|bone| {
				let heights = skin(&rig, bone).map(over);
				heights.into_iter().fold(f32::INFINITY, f32::min)
			});
			let what = format!("the {side} thumb on {radius} m");

			assert!(
				heights.iter().all(|over| (-0.005..0.002).contains(over)),
				"{what} is {heights:?} over it"
			);

			// It ends across from the first two fingers and between them.
			let [.., tip] = inside(&rig, &last);
			let [index, long] =
				["index", "middle"].map(|finger| rig.bone(&format!("{finger}_03_{side}")));
			assert!(
				(tip.x - index.x) * (tip.x - long.x) < 0.0,
				"{what} ends at {tip}, and they are at {index} and {long}"
			);
			assert!(rig.bone(&last).z < middle.z && middle.z < index.z, "{what}");

			// Its pads are on the bar, not one of its sides.
			let pads = figure::thumb_lies(side == "r") * Vec3::NEG_Z;
			let pads = rig.turn(&last) * pads;
			let there = (middle - tip).reject_from(Vec3::X);
			let off = pads.angle_between(there).to_degrees();
			assert!(off < 45.0, "{what} has its pads {off} degrees off");

			// No further than a thumb goes.
			let first = rig.bone(&second) - rig.bone(&root);
			let out = first.angle_between(Vec3::NEG_Y).to_degrees();
			let bends = [
				bend(&rig, [&root, &second, &last]),
				rig.turn(&second)
					.angle_between(rig.turn(&last))
					.to_degrees(),
			];
			assert!((12.0..60.0).contains(&out), "{what}: {out} degrees");
			assert!(bends.iter().all(|bend| *bend < 70.0), "{what}: {bends:?}");
		}
	}
}

#[test]
fn the_thumb_lies_on_fingers_that_are_all_around_a_thin_thing() {
	for (hand, side, mirror) in HANDS {
		// Its fingertips come round to the thumb's own root on what is thinnest.
		for (radius, into) in [
			(0.006, 0.008),
			(0.01, 0.006),
			(0.015, 0.002),
			(0.017, 0.001),
		] {
			let (rig, _) = hold(hand, mirror, radius);
			let bones = |digits: &[&str]| -> Vec<Vec3> {
				let bones = digits
					.iter()
					.flat_map(|digit| ["02", "03"].map(|joint| format!("{digit}_{joint}_{side}")));
				bones.flat_map(|bone| inside(&rig, &bone)).collect()
			};
			let (thumb, fingers) = (bones(&["thumb"]), bones(&["index", "middle"]));
			let apart = thumb.iter().flat_map(|here| {
				let apart = fingers.iter().map(|there| here.distance(*there));
				apart.collect::<Vec<_>>()
			});
			let apart = apart.fold(f32::INFINITY, f32::min) - 2.0 * figure::PAD;
			assert!(
				(-into..0.004).contains(&apart),
				"the {side} thumb is {apart} m from them on {radius} m"
			);
		}
	}
}

#[test]
fn a_relaxed_hand_rests_on_its_heel_and_its_fingertips() {
	let mut rig = playing("stand");
	let (at, faces) = place(TABLE, 1.0);
	let table = Touch::at(at).facing(faces).pointing(Vec3::Z);
	reach(&mut rig, Hand::Left, table.relaxed());

	let palm = over(&rig, "hand_l", (at, faces));
	assert!(
		(-0.005..0.002).contains(&palm),
		"the heel is {palm} over it"
	);

	for digit in DIGITS {
		let tip = over(&rig, &format!("{digit}_03_l"), (at, faces));
		assert!(
			(-0.006..0.012).contains(&tip),
			"the {digit} ends {tip} over it"
		);
	}

	let bones = ["hand_l", "middle_01_l", "middle_02_l", "middle_03_l"];
	let bends = [
		bend(&rig, [bones[0], bones[1], bones[2]]),
		bend(&rig, [bones[1], bones[2], bones[3]]),
	];
	assert!(
		bends.iter().all(|bend| (10.0..50.0).contains(bend)),
		"{bends:?}"
	);
}

#[test]
fn the_fingers_go_back_to_what_the_motion_does() {
	let mut rig = playing("stand");
	let rail = on(RAIL, 1.0);
	rig.character_mut().reach_for(Hand::Left, rail.grip(HANDLE));
	rig.seconds(SETTLES);
	let bones = ["hand_l", "index_01_l", "index_02_l"];
	assert!(bend(&rig, bones) > 40.0, "it holds on");
	rig.character_mut().let_go(Hand::Left);
	rig.seconds(SETTLES);
	let index = rig.turn("hand_l").angle_between(rig.turn("index_03_l"));
	assert!(index < 1.0e-3, "the finger is bent by {index}");
}

#[test]
fn a_hand_comes_down_on_a_surface() {
	let mut rig = playing("stand");
	let (at, faces) = place(TABLE, 1.0);
	let from = palm(&rig, "l");
	rig.character_mut()
		.reach_for(Hand::Left, Touch::at(at).facing(faces));
	let mut most = 0.0_f32;

	while rig.character().hand(Hand::Left) != Reach::There {
		rig.steps(1);
		let now = palm(&rig, "l");
		let straight = at - from;
		let share = (now - from).dot(straight) / straight.length_squared();
		most = most.max((now - from - straight * share).dot(faces));
	}

	assert!(most > 0.03, "it is only {most} m over the straight way");
}

#[test]
fn a_hand_sets_out_softly_for_what_moves() {
	let mut rig = playing("stand");
	const START: Vec3 = Vec3::new(0.0, 1.2, 0.35);
	const SPEED: Vec3 = Vec3::new(0.4, 0.0, 0.0);
	let ball = thing(&mut rig, START);
	rig.steps(10);
	let jolt = jolt(&mut rig, "hand_l", 1.0, |rig, time| {
		put(
			rig,
			ball,
			Transform3d::from_translation(START + SPEED * time),
		);

		if time == 0.0 {
			let touch = Touch::at(ball).facing(Vec3::NEG_Z);
			rig.character_mut().reach_for(Hand::Left, touch);
		}
	});

	assert_eq!(rig.character().hand(Hand::Left), Reach::There);
	assert!(jolt < 0.3, "it is jolted by {jolt} m/s");
}

#[test]
fn an_elbow_that_is_bent_a_little_goes_on_from_there() {
	let mut rig = playing("dance");
	let mut told = false;
	let jolt = jolt(&mut rig, "lowerarm_l", 2.0, |rig, time| {
		if time > 0.5 && !told {
			rig.character_mut().reach_for(Hand::Left, on(WALL, 1.0));
			told = true;
		} else if time > 1.2 {
			rig.character_mut().let_go(Hand::Left);
		}
	});

	assert!(jolt < 1.25 * JOLT, "the elbow is jolted by {jolt} m/s");
}

#[test]
fn a_forearm_twists_along_with_its_hand() {
	let mut rig = playing("stand");
	let (at, faces) = place(TABLE, 1.0);
	rig.character_mut()
		.reach_for(Hand::Left, Touch::at(at).facing(faces));
	rig.seconds(SETTLES);
	let fore = rig.turn("lowerarm_l").conjugate();
	let along = |bone: &str| {
		let turn = fore * rig.turn(bone);
		2.0 * (turn.y / turn.w).atan()
	};
	let (hand, twist) = (along("hand_l"), along("lowerarm_twist_01_l"));

	assert!(hand.abs() > 0.3, "the hand is turned by {hand}");
	assert!((twist / hand - 0.65).abs() < 0.01, "{twist} of {hand}");
}

#[test]
fn what_is_on_a_bone_faces_as_if_its_owner_stood_upright() {
	const AHEAD: Vec3 = Vec3::new(0.05, 0.0, 0.4);
	let mut rig = playing("stand");
	let friend = person(&figure::figure(1.0)).playing("stand");
	// Somebody ahead who faces the same way. Their pocket is turned on its own.
	let at = Transform3d::from_translation(AHEAD);
	let friend = rig.app.world_mut().spawn((at, friend));
	let pocket = Touch::on_bone(friend, "pocket").facing(Vec3::NEG_Z);
	reach(&mut rig, Hand::Left, pocket);
	let (friend, at) = seen(&rig, friend);
	let pocket = at.translation + friend.bone("pocket").unwrap().translation;
	assert_is_on(&rig, "l", (pocket, Vec3::NEG_Z), "pocket");
	assert_lies_flat(&rig, "l", (pocket, Vec3::NEG_Z), "pocket");
}

#[test]
fn a_hand_that_is_told_to_hold_what_it_touches_closes() {
	let mut rig = playing("stand");
	let rail = on(RAIL, 1.0);
	let bones = ["hand_l", "index_01_l", "index_02_l"];
	rig.character_mut().reach_for(Hand::Left, rail.clone());
	rig.seconds(SETTLES);
	assert!(bend(&rig, bones) < 25.0, "it is flat");
	rig.character_mut().reach_for(Hand::Left, rail.grip(HANDLE));
	rig.seconds(SETTLES);
	assert!(bend(&rig, bones) > 40.0, "it holds on");
}

#[test]
fn a_new_order_in_the_very_next_step_is_followed_softly() {
	let mut rig = playing("stand");
	let (at, faces) = place(WALL, 1.0);
	let jolt = jolt(&mut rig, "hand_l", 1.0, |rig, time| {
		let aside = Vec3::X * if time == 0.0 { 0.12 } else { 0.0 };
		let touch = Touch::at(at + aside).facing(faces).pointing(Vec3::Y);
		rig.character_mut().reach_for(Hand::Left, touch);
	});

	assert_eq!(rig.character().hand(Hand::Left), Reach::There);
	assert!(jolt < JOLT, "it is jolted by {jolt} m/s");
}
