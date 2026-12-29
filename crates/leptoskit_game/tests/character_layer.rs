//! Motions that lie over another one: they turn the bones of their own clip and
//! no other, keep pace with what is under them, and come and go without a jump.
//! The figure is made in code; see `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;
#[path = "support/rig.rs"]
mod rig;

use std::sync::Arc;

use figure::CARRY;
use figure::GRIP;
use figure::PALM_DOWN;
use figure::PALM_UP;
use figure::is_in_finger;
use figure::turns;
use glam::Quat;
use glam::Vec3;
use leptoskit_game::Body;
use leptoskit_game::Character;
use leptoskit_game::Cue;
use leptoskit_game::Hand;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Reach;
use leptoskit_game::Touch;
use leptoskit_game::Transform3d;
use rig::Rig;
use rig::follow_motion;

/// How far apart two turns may be and still be the same, in radians.
const SAME: f32 = 1.0e-3;
/// Seconds a layer takes to come or go.
const FADE: f32 = 0.3;
/// The most a hand may stray in a step from where it was going, in metres. One
/// that is put somewhere else at once does by 40 cm.
const SMOOTH: f32 = 0.012;

/// Someone who walks, and has `layers` over it from the first step on.
fn walking(layers: &[&str]) -> Rig {
	let body = Arc::new(Body::new(&figure::layered()).unwrap());
	let motions = [
		Motion::new("walk").between(1.0, 2.0),
		Motion::new("stop").clip("stand").between(0.3, 1.1).once(),
		Motion::new(CARRY),
		Motion::new(GRIP),
		Motion::new(PALM_UP),
		Motion::new(PALM_DOWN),
		Motion::new("dance"),
	];
	let motions = motions.iter().fold(Motions::new(), |motions, motion| {
		motions.with(&body, motion).unwrap()
	});
	let mut character = Character::new(&body, &Arc::new(motions)).playing("walk");
	character.set_idle_motion(0.0);

	for layer in layers {
		character.set_layer(layer, 1.0, 0.0);
	}

	Rig::new(character, follow_motion)
}

/// How a bone is turned in the one it hangs from.
fn turn(rig: &Rig, bone: &str) -> Quat {
	let model = Arc::clone(rig.character().body().model());
	let part = model.parts().find(|part| part.name == bone).unwrap();
	let parent = part.parent.and_then(|parent| model.parts().nth(parent));
	let above = parent.and_then(|parent| rig.character().bone(parent.name));
	let above = above.map_or(Quat::IDENTITY, |above| above.rotation);

	above.conjugate() * rig.character().bone(bone).unwrap().rotation
}

/// How a clip has it at the moment that the motion of `rig` is at.
fn turn_in(clip: &str, rig: &Rig, bone: &str) -> Quat {
	let model = rig.character().body().model();
	let time = model.clip_duration(clip).unwrap() * rig.character().phase();
	let part = model.parts().position(|part| part.name == bone).unwrap();

	model.clip_pose(clip, time).unwrap()[part].rotation
}

fn apart(one: Quat, other: Quat) -> f32 {
	let other = if one.dot(other) < 0.0 { -other } else { other };
	2.0 * (one - other).length()
}

fn bones(rig: &Rig) -> Vec<String> {
	let names = rig.character().body().bone_names();
	names.map(str::to_owned).collect()
}

/// Has the bones of `rig` that `layer` turns where that has them, and all others
/// where `plain` has them.
fn assert_lies_over(rig: &Rig, layer: &str, plain: &Rig, what: &str) {
	for bone in bones(rig) {
		let there = if turns(layer, &bone) {
			turn_in(layer, rig, &bone)
		} else {
			turn(plain, &bone)
		};
		let off = apart(turn(rig, &bone), there);
		assert!(off < SAME, "{what}: {bone} is {off} off");
	}

	assert_eq!(rig.bone("pelvis"), plain.bone("pelvis"), "{what}");
}

/// The furthest the right hand strays in a step from where it was going, beside
/// the body, while `each` says what to do before every one of them.
fn strays(rig: &mut Rig, steps: usize, mut each: impl FnMut(&mut Character, usize)) -> f32 {
	let hand = |rig: &mut Rig| {
		rig.steps(1);
		rig.character().bone("hand_r").unwrap().translation
	};
	let mut last = [hand(rig), hand(rig)];
	let mut most = 0.0_f32;

	for step in 0..steps {
		each(rig.character_mut(), step);
		let hand = hand(rig);
		most = most.max(hand.distance(last[1] * 2.0 - last[0]));
		last = [last[1], hand];
	}

	most
}

#[test]
fn only_the_bones_of_its_clip_move() {
	for layer in [CARRY, GRIP] {
		let (mut rig, mut plain) = (walking(&[layer]), walking(&[]));
		let mut unmoved = bones(&rig);
		unmoved.retain(|bone| turns(layer, bone));
		assert!(!unmoved.is_empty());

		for step in 0..70 {
			rig.steps(1);
			plain.steps(1);
			assert_lies_over(&rig, layer, &plain, &format!("{layer}, step {step}"));
			unmoved.retain(|bone| apart(turn(&rig, bone), turn(&plain, bone)) < 0.1);
		}

		assert!(unmoved.is_empty(), "{layer} leaves {unmoved:?} alone");
	}
}

#[test]
fn it_goes_along_with_what_is_under_it_from_a_walk_to_a_stop() {
	let (mut rig, mut plain) = (walking(&[CARRY]), walking(&[]));
	// The arm sways back just then, and is at the front as the stop begins.
	let half_way = 28;
	let stop = |character: &mut Character, step: usize| {
		if step == half_way {
			assert!((character.phase() - 0.5).abs() < 0.03);
			character.play(Cue::new("stop").over(0.25));
		}
	};
	let strayed = strays(&mut rig, half_way + 20, stop);
	strays(&mut plain, half_way + 20, stop);
	assert!(strayed < SMOOTH, "the hand strays by {strayed} m");

	for step in 0..40 {
		assert_lies_over(&rig, CARRY, &plain, &format!("step {step}"));
		rig.steps(1);
		plain.steps(1);
	}

	assert!(rig.character().is_finished());
}

#[test]
fn it_comes_and_goes_without_a_jump() {
	// How much of it there should be, from which step on.
	let orders = [
		(3, 1.0),
		(40, 0.0),
		(49, 1.0),
		(55, 0.0),
		(90, 0.4),
		(120, 0.0),
	];
	let mut rig = walking(&[]);
	let strayed = strays(&mut rig, 119, |character, step| {
		let order = orders.iter().rev().find(|(from, _)| step >= *from);
		// It is told so in every step, which changes nothing.
		character.set_layer(CARRY, order.map_or(0.0, |(_, weight)| *weight), FADE);
	});
	assert!(strayed < SMOOTH, "the hand strays by {strayed} m");
	assert_eq!(rig.character().layer(CARRY), 0.4);

	let cut = |character: &mut Character, _| character.set_layer(CARRY, 1.0, 0.0);
	assert!(strays(&mut walking(&[]), 1, cut) > 10.0 * SMOOTH);
}

#[test]
fn it_takes_as_long_as_it_is_told_and_leaves_nothing_behind() {
	let (mut rig, mut plain) = (walking(&[]), walking(&[]));
	let mut last = 0.0;
	rig.character_mut().set_layer(CARRY, 1.0, FADE);

	for step in 1..=18_u8 {
		rig.steps(1);
		let weight = rig.character().layer(CARRY);
		let is_there = f32::from(step) * rig::STEP >= FADE - 1.0e-4;
		assert!(weight > last, "step {step}: {weight} after {last}");
		assert_eq!(weight == 1.0, is_there, "step {step}: {weight}");
		last = weight;
	}

	rig.character_mut().set_layer(CARRY, 0.0, FADE);
	rig.steps(17);
	assert!(rig.character().layer(CARRY) > 0.0);
	rig.steps(1);
	assert_eq!(rig.character().layer(CARRY), 0.0);
	plain.steps(36);

	for _ in 0..30 {
		assert_eq!(rig.joints(), plain.joints());
		rig.steps(1);
		plain.steps(1);
	}
}

#[test]
fn a_weight_between_is_part_of_the_way() {
	let (mut rig, mut plain) = (walking(&[]), walking(&[]));
	rig.character_mut().set_layer(CARRY, 0.5, 0.0);
	rig.steps(10);
	plain.steps(10);
	let bone = "lowerarm_r";
	let (own, over) = (turn(&plain, bone), turn_in(CARRY, &rig, bone));
	assert!(apart(turn(&rig, bone), own.slerp(over, 0.5)) < SAME);

	// There is no more than all of it, and no less than nothing.
	for (asked, weight) in [(3.0, 1.0), (-3.0, 0.0)] {
		rig.character_mut().set_layer(CARRY, asked, 0.0);
		rig.steps(1);
		assert_eq!(rig.character().layer(CARRY), weight);
	}
}

#[test]
fn it_is_never_more_than_all_of_it() {
	let mut rig = walking(&[]);
	let mut most = 0.0_f32;
	rig.character_mut().set_layer(CARRY, 1.0, FADE);
	rig.steps(10);
	// It comes fast, and would go on past the end before it turns back.
	rig.character_mut().set_layer(CARRY, 0.9, 1.0);

	for _ in 0..70 {
		rig.steps(1);
		most = most.max(rig.character().layer(CARRY));
	}

	assert_eq!(most, 1.0);
	assert_eq!(rig.character().layer(CARRY), 0.9);
}

#[test]
fn a_hand_is_turned_over_the_way_its_joint_goes() {
	let mut rig = walking(&[PALM_UP, PALM_DOWN]);
	let hand = |rig: &Rig| turn(rig, "hand_r");
	rig.steps(5);
	let down = hand(&rig);
	rig.character_mut().set_layer(PALM_DOWN, 0.0, 0.0);
	rig.steps(5);
	let up = hand(&rig);
	rig.character_mut().set_layer(PALM_DOWN, 0.5, 0.0);
	rig.steps(5);
	// The short way round is over the back of the hand, where no wrist goes.
	assert!(down.angle_between(up) < 2.6);
	let half_way = down.angle_between(hand(&rig));
	assert!((half_way - 1.9).abs() < SAME, "{half_way}");
}

#[test]
fn a_whole_body_over_another_leaves_the_hips_alone() {
	let (mut rig, mut plain) = (walking(&["dance"]), walking(&[]));
	let mut most = 0.0_f32;

	for step in 0..60 {
		rig.steps(1);
		plain.steps(1);
		let hips = [&rig, &plain].map(|rig| rig.character().bone("pelvis").unwrap());
		let moved = hips[0].translation.distance(hips[1].translation);
		assert!(moved < 1.0e-4, "step {step}: {moved} m");
		assert!(apart(hips[0].rotation, hips[1].rotation) < SAME);
		most = most.max(apart(turn(&rig, "head"), turn(&plain, "head")));
	}

	assert!(most > 0.1, "it does not dance: {most}");
}

#[test]
fn the_later_of_two_lies_on_top() {
	for (layers, fingers) in [([CARRY, GRIP], GRIP), ([GRIP, CARRY], CARRY)] {
		let mut rig = walking(&layers);
		rig.steps(20);

		for bone in bones(&rig) {
			let right = bone.ends_with("_r");
			let clip = match (is_in_finger(&bone), right) {
				(true, true) => fingers,
				(true, false) => GRIP,
				_ if turns(CARRY, &bone) => CARRY,
				_ => continue,
			};
			let off = apart(turn(&rig, &bone), turn_in(clip, &rig, &bone));
			assert!(off < SAME, "{layers:?}: {bone} is {off} off");
		}
	}
}

#[test]
fn a_hand_that_reaches_goes_before_it() {
	let (mut rig, mut plain) = (walking(&[CARRY]), walking(&[]));
	let shelf = |rig: &Rig| {
		let ahead = Vec3::new(-0.3, 1.25, 0.35);
		Touch::at(rig.entity).offset(ahead).facing(Vec3::Y)
	};

	for rig in [&mut rig, &mut plain] {
		let touch = shelf(rig);
		rig.character_mut().reach_for(Hand::Right, touch);
		rig.seconds(1.0);
		assert_eq!(rig.character().hand(Hand::Right), Reach::There);
	}

	assert!(rig.bone("hand_r").distance(plain.bone("hand_r")) < 1.0e-3);
	assert_eq!(rig.character().layer(CARRY), 1.0);
	rig.character_mut().let_go(Hand::Right);
	plain.character_mut().let_go(Hand::Right);
	rig.seconds(2.0);
	plain.seconds(2.0);
	assert_lies_over(&rig, CARRY, &plain, "after it let go");
}

#[test]
fn fingers_stay_around_what_an_arm_carries() {
	let mut held = [true, false].map(|carries| {
		let mut rig = walking(if carries { &[CARRY] } else { &[] });
		let fruit = rig.app.world_mut().spawn((Transform3d::IDENTITY,));
		let touch = Touch::at(fruit).facing(Vec3::Y).grip(0.025);
		rig.character_mut().hold(Hand::Right, touch);
		rig.seconds(1.0);

		(rig, fruit)
	});
	let [(rig, fruit), (plain, _)] = &mut held;
	let fingers = bones(rig).into_iter();

	for bone in fingers.filter(|bone| is_in_finger(bone)) {
		let off = apart(turn(rig, &bone), turn(plain, &bone));
		assert!(off < SAME, "{bone} is {off} off");
	}

	let arm = "lowerarm_r";
	assert!(apart(turn(rig, arm), turn_in(CARRY, rig, arm)) < SAME);
	let fruit = *rig
		.app
		.world()
		.get_component::<Transform3d>(*fruit)
		.unwrap();
	assert!(fruit.translation.distance(rig.bone("middle_01_r")) < 0.08);
}

#[test]
fn a_name_there_is_no_motion_of_changes_nothing() {
	let (mut rig, mut plain) = (walking(&[]), walking(&[]));
	rig.character_mut().set_layer("juggle", 1.0, 0.0);
	rig.steps(10);
	plain.steps(10);
	assert_eq!(rig.character().layer("juggle"), 0.0);
	assert_eq!(rig.joints(), plain.joints());
}
