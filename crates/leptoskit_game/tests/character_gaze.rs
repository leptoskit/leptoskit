//! Someone who looks at something: the eyes get there first, then the head,
//! and then the chest. The figure is made in code; see `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;
#[path = "support/rig.rs"]
mod rig;

use std::sync::Arc;

use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_game::Body;
use leptoskit_game::BodyNames;
use leptoskit_game::Character;
use leptoskit_game::Cue;
use leptoskit_game::Gaze;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Transform3d;
use rig::Rig;
use rig::STEP;
use rig::follow_motion;
use rig::still;

const EYES: [&str; 2] = ["eye_l", "eye_r"];
/// The last bone of the figure's back.
const CHEST: &str = "spine_02";
/// How far away most targets are, in metres.
const AWAY: f32 = 3.0;
/// Eyes that look no further than this past something look at it, in metres.
const ON_IT: f32 = 0.08;
/// How far up something low is, and something high, in degrees.
const LOW: f32 = -40.0;
const HIGH: f32 = 40.0;
/// Seconds after which everything has turned.
const SETTLES: f32 = 3.0;
/// How far down, and how far up, an eye is turned in the head when its lids
/// went all of the way with it, in radians.
const LIDS_FOLLOW: [f32; 2] = [0.7, 0.42];
/// How far away, to the left, and up something is, in metres and degrees.
const PLACES: [(f32, f32, f32); 5] = [
	(0.4, 0.0, -40.0),
	(2.0, 30.0, 0.0),
	(2.0, -75.0, 20.0),
	(5.0, 104.0, -10.0),
	(40.0, -100.0, 30.0),
];

fn person(model: &Arc<Asset>, names: &BodyNames) -> Character {
	let body = Arc::new(Body::with_names(model, names).unwrap());
	let motions = [
		Motion::new("stand"),
		Motion::new("walk").between(1.0, 2.0),
		Motion::new("dance"),
	];
	let motions = motions.iter().fold(Motions::new(), |motions, motion| {
		motions.with(&body, motion).unwrap()
	});

	Character::new(&body, &Arc::new(motions)).seed(4)
}

/// Someone who stands, and moves only to look.
fn standing() -> Rig {
	let mut character = person(&figure::figure(1.0), &BodyNames::default()).playing("stand");
	character.set_idle_motion(0.0);
	Rig::new(character, still)
}

/// A place `away` metres from between the eyes of `rig`, so many degrees to the
/// left and up from straight ahead.
fn beside(rig: &Rig, away: f32, aside: f32, up: f32) -> Vec3 {
	let [left, right] = EYES.map(|eye| rig.bone(eye));
	let turn = Quat::from_rotation_y(aside.to_radians()) * Quat::from_rotation_x(-up.to_radians());

	left.midpoint(right) + rig.place().rotation * turn * Vec3::Z * away
}

/// How far to the left a bone faces, in degrees.
fn faces(rig: &Rig, bone: &str) -> f32 {
	let way = rig.turn(bone) * Vec3::Z;
	way.x.atan2(way.z).to_degrees()
}

/// The angle between two ways, in degrees. Next to 0, `Vec3::angle_between` knows
/// nothing between 0 and 0.02.
fn between(one: Vec3, other: Vec3) -> f32 {
	one.cross(other).length().atan2(one.dot(other)).to_degrees()
}

/// How far each eye looks past `target`, in metres at its distance.
fn past(rig: &Rig, target: Vec3) -> [f32; 2] {
	EYES.map(|eye| {
		let way = target - rig.bone(eye);
		way.cross(rig.turn(eye) * Vec3::Z).length()
	})
}

fn furthest_past(rig: &Rig, target: Vec3) -> f32 {
	past(rig, target).into_iter().fold(0.0, f32::max)
}

/// The weights of the shapes that take the lids of either eye down, and up.
fn lids(rig: &Rig) -> [[f32; 2]; 2] {
	["Left", "Right"].map(|side| {
		["Down", "Up"].map(|way| {
			let shape = format!("eyeLook{way}{side}");
			rig.character().face(&shape).unwrap()
		})
	})
}

/// Fails unless the lids of both eyes went as far as the eyes are turned in the
/// head. Returns how far those of the left one went down, and up.
fn check_lids(rig: &Rig) -> [f32; 2] {
	let up = rig.turn("head") * Vec3::Y;
	let lids = lids(rig);

	for (eye, lids) in EYES.iter().zip(lids) {
		let down = -(rig.turn(eye) * Vec3::Z).dot(up).asin();
		let goals = [down / LIDS_FOLLOW[0], -down / LIDS_FOLLOW[1]];

		for (weight, goal) in lids.into_iter().zip(goals) {
			let goal = goal.clamp(0.0, 1.0);
			assert!((weight - goal).abs() < 1.0e-3, "{lids:?} at {down} down");
		}
	}

	lids[0]
}

#[test]
fn both_eyes_meet_on_the_target_wherever_it_is() {
	for size in [1.0, 0.6] {
		for (away, aside, up) in PLACES {
			let mut character = person(&figure::figure(size), &BodyNames::default());
			character.set_idle_motion(0.0);
			let mut rig = Rig::new(character.playing("stand"), still);
			rig.app
				.world_mut()
				.get_component_mut::<Transform3d>(rig.entity)
				.unwrap()
				.rotation = Quat::from_rotation_y(2.0);
			rig.steps(1);

			let target = beside(&rig, away, aside, up);
			rig.character_mut().look_at(target);
			rig.seconds(SETTLES);

			for _ in 0..180 {
				rig.steps(1);
				let past = furthest_past(&rig, target);
				let most = 0.065_f32.max(away * 0.009).min(away * 0.045);
				assert!(
					past < most,
					"{past} m past what is {away} m away, {aside} to the side and {up} up"
				);
			}
		}
	}
}

#[test]
fn the_eyes_lead_then_the_head_then_the_chest() {
	let mut rig = standing();
	rig.steps(1);
	let target = beside(&rig, AWAY, 80.0, 0.0);
	rig.character_mut().look_at(target);
	let mut way = Vec::new();

	for _ in 0..180 {
		rig.steps(1);
		way.push(["eye_l", "head", CHEST].map(|bone| faces(&rig, bone)));
	}

	let last = way[way.len() - 1];
	assert!((last[0] - 80.0).abs() < 2.0, "{last:?}");
	assert!((60.0..72.0).contains(&last[1]), "{last:?}");
	assert!((10.0..25.0).contains(&last[2]), "{last:?}");

	// How many steps each takes for half and for nearly all of its way. The
	// eyes are held up by how far they turn in the head.
	let takes = |part: usize, share: f32| {
		way.iter()
			.position(|at| at[part] > last[part] * share)
			.unwrap()
	};
	let [eyes, head, chest] = [0, 1, 2].map(|part| takes(part, 0.4));
	assert!(eyes <= 7, "the eyes take {eyes} steps");
	assert!((8..=20).contains(&head), "the head takes {head} steps");
	assert!(
		chest > head + 5 && chest < 60,
		"the chest takes {chest} steps, and the head {head}"
	);
	let fastest = way.windows(2).map(|pair| pair[1][0] - pair[0][0]);
	let fastest = fastest.fold(0.0, f32::max);
	assert!(
		(8.0..15.0).contains(&fastest),
		"{fastest} degrees in a step"
	);
	let done = takes(1, 0.95);
	assert!((20..=50).contains(&done), "the head takes {done} steps");
}

#[test]
fn a_glance_is_for_the_eyes_and_a_look_to_the_side_for_the_head() {
	let turned = |aside: f32| {
		let mut rig = standing();
		rig.steps(1);
		let target = beside(&rig, 4.0, aside, 0.0);
		rig.character_mut().look_at(target);
		rig.seconds(SETTLES);
		["head", CHEST].map(|bone| faces(&rig, bone))
	};
	let [head, chest] = turned(5.0);
	assert!(head < 1.5 && chest < 0.1, "{head} {chest}");
	let [head, chest] = turned(40.0);
	assert!(
		(25.0..32.0).contains(&head) && chest < 6.0,
		"{head} {chest}"
	);

	let [one, other] = [turned(70.0), turned(-70.0)];
	assert!((one[0] + other[0]).abs() < 0.1, "{one:?} {other:?}");
	assert!((one[1] + other[1]).abs() < 0.1, "{one:?} {other:?}");
}

#[test]
fn nothing_turns_too_far_and_nobody_looks_behind_them() {
	let mut rig = standing();
	rig.steps(1);
	let mut last = faces(&rig, "head");
	let (mut fastest, mut furthest) = (0.0_f32, 0.0_f32);
	let mut seen = 0;

	// Something goes round them twice, in twenty seconds.
	for step in 0..1200 {
		let around = 720.0 * step as f32 / 1200.0;
		let target = beside(&rig, AWAY, around, 0.0);
		rig.character_mut().look_at(target);
		rig.steps(1);
		let [head, chest] = ["head", CHEST].map(|bone| faces(&rig, bone));

		let eyes = EYES.map(|eye| (rig.turn("head").conjugate() * rig.turn(eye)) * Vec3::Z);
		assert!(chest.abs() < 28.1, "the chest turns by {chest}");
		assert!((head - chest).abs() < 68.1, "the head turns by {head}");

		for way in eyes {
			let aside = way.x.atan2(way.z).to_degrees();
			assert!(aside.abs() < 35.1, "an eye turns by {aside}");
		}

		fastest = fastest.max((head - last).abs());
		furthest = furthest.max(head.abs());
		last = head;
		seen += usize::from(furthest_past(&rig, target) < 0.2);
	}

	assert!(furthest > 85.0, "{furthest}");
	assert!(fastest < 6.0, "the head turns by {fastest} in a step");
	assert!((600..900).contains(&seen), "seen for {seen} steps");

	let behind = beside(&rig, AWAY, 180.0, 0.0);
	rig.character_mut().look_at(behind);
	rig.seconds(SETTLES);
	assert!(faces(&rig, "head").abs() < 0.1, "they look ahead instead");
}

/// Just seen, at the edge, past it, back at the edge, and well within it.
const EDGE: [f32; 5] = [100.0, 118.0, 122.0, 118.0, 100.0];

#[test]
fn nobody_dithers_at_the_edge_of_what_they_can_see() {
	let mut rig = standing();
	rig.steps(1);
	let looked = EDGE.map(|aside| {
		let target = beside(&rig, AWAY, aside, 0.0);
		rig.character_mut().look_at(target);
		rig.seconds(SETTLES);
		faces(&rig, "head") > 45.0
	});
	let [seen, still_seen, gone, not_yet, seen_again] = looked;
	assert!(
		seen && still_seen && !gone && !not_yet && seen_again,
		"{looked:?}"
	);
}

#[test]
fn eyes_that_hold_something_jump_about_on_it_and_the_head_does_not() {
	let mut rig = standing();
	rig.steps(1);
	let away = 1.5;
	let target = beside(&rig, away, 20.0, 0.0);
	rig.character_mut().look_at(target);
	rig.seconds(2.0);
	let (mut jumps, mut slow) = (Vec::new(), 0);
	let ways = |rig: &Rig| ["eye_l", "head"].map(|bone| rig.turn(bone) * Vec3::Z);
	let mut last = ways(&rig);
	let mut from = rig.bone("eye_l");

	for step in 0..1800 {
		let spot = from + last[0] * away;
		rig.steps(1);
		let now = ways(&rig);
		from = rig.bone("eye_l");
		// The breath takes the eye along, so it turns all the time to stay on
		// the spot it holds. This is how far it goes from there.
		let eye = between(spot - from, now[0]);
		let head = between(last[1], now[1]);

		if eye > 0.15 {
			jumps.push(step);
		}

		slow += usize::from((0.002..0.15).contains(&eye));
		assert!(eye < 4.0, "small jumps, not {eye}");
		// The clip breathes.
		assert!(head < 0.07, "the head moves by {head}");
		last = now;
	}

	// In half a minute.
	assert!((30..=70).contains(&jumps.len()), "{jumps:?}");
	let gaps = jumps.windows(2).map(|pair| pair[1] - pair[0]);
	let short = gaps.clone().filter(|gap| *gap < 15).count();
	let long = gaps.filter(|gap| *gap > 45).count();
	assert!(
		short > 3 && long > 3,
		"as irregular as real ones: {jumps:?}"
	);
	// A small jump starts or ends in one.
	assert!(slow < 10, "the eyes creep for {slow} steps");
}

#[test]
fn eyes_stay_on_what_moves_while_the_head_comes_along() {
	let mut rig = standing();
	rig.steps(1);
	let at = |rig: &Rig, step: i32| {
		let time = step as f32 * STEP;
		beside(rig, 2.0, 50.0 * (time * 1.5).sin(), 0.0)
	};
	let start = beside(&rig, 2.0, 0.0, 0.0);
	rig.character_mut().look_at(start);
	rig.seconds(1.0);
	let mut most = 0.0_f32;

	for step in 0..600 {
		let target = at(&rig, step);
		rig.character_mut().look_at(target);
		rig.steps(1);
		most = most.max(furthest_past(&rig, target));
	}

	assert!(most < ON_IT, "{most} m past it");
}

#[test]
fn eyes_go_far_with_a_blink_unless_they_are_not_to() {
	let blinks = |aside: f32, blinks: bool| {
		let mut shut = Vec::new();

		// A seed has its own blinks, so look at the same moments without a look.
		for looks in [false, true] {
			let mut rig = standing();
			rig.character_mut().set_blinking(blinks);
			rig.steps(1);
			let target = beside(&rig, AWAY, aside, 0.0);

			if looks {
				rig.character_mut().look_at(target);
			}

			let most = (0..20).fold(0.0_f32, |most, _| {
				rig.steps(1);
				most.max(rig.character().face("eyeBlinkLeft").unwrap())
			});
			shut.push(most);
		}

		shut
	};
	assert_eq!(blinks(60.0, true), [0.0, 1.0]);
	assert_eq!(blinks(-60.0, true), [0.0, 1.0]);
	assert_eq!(blinks(15.0, true), [0.0, 0.0]);
	assert_eq!(blinks(60.0, false), [0.0, 0.0]);
}

/// The most sudden change of speed of a bone's turn, in degrees a step.
#[derive(Default)]
struct Jolt {
	last: Vec<f32>,
	most: f32,
}

impl Jolt {
	fn look(&mut self, faces: f32) {
		self.last.push(faces);

		if let [.., older, old, now] = self.last[..] {
			self.most = self.most.max((now - 2.0 * old + older).abs());
		}
	}
}

/// Two of the same person, who move by themselves. The second has looked at one
/// thing after another, and often changed their mind half way. Also how suddenly
/// their head and their chest turned meanwhile.
fn after_many_looks() -> ([Rig; 2], [f32; 2]) {
	let model = figure::figure(1.0);
	let mut rigs = [0, 1].map(|_| {
		let character = person(&model, &BodyNames::default()).playing("stand");
		let mut rig = Rig::new(character, follow_motion);
		rig.steps(1);
		rig
	});
	let mut jolts = [Jolt::default(), Jolt::default()];

	// Each look lasts a step longer than the one before, up to a good half
	// second, because a change can come at any moment of the last.
	for (steps, aside) in LOOKS.into_iter().cycle().take(LOOKS.len() * 5).enumerate() {
		let target = beside(&rigs[1], 2.0, aside.unwrap_or_default(), 10.0);

		match aside {
			Some(_) => rigs[1].character_mut().look_at(target),
			None => rigs[1].character_mut().look_freely(),
		}

		for _ in 0..steps {
			rigs[0].steps(1);
			rigs[1].steps(1);
			jolts[0].look(faces(&rigs[1], "head"));
			jolts[1].look(faces(&rigs[1], CHEST));
		}
	}

	(rigs, jolts.map(|jolt| jolt.most))
}

/// How far to the left someone looks, if at anything.
const LOOKS: [Option<f32>; 8] = [
	Some(80.0),
	Some(-80.0),
	None,
	Some(-20.0),
	Some(20.0),
	Some(80.0),
	None,
	Some(-20.0),
];

#[test]
fn it_begins_changes_and_ends_softly() {
	let (_, [head, chest]) = after_many_looks();
	assert!(head < 2.5 && chest < 0.5, "{head} {chest}");
}

#[test]
fn it_leaves_nothing_behind() {
	let (mut rigs, _) = after_many_looks();
	rigs[1].character_mut().look_freely();

	for rig in &mut rigs {
		rig.seconds(SETTLES * 2.0);
	}

	for bone in ["eye_l", "head", CHEST, "pelvis", "hand_r"] {
		let [alone, looked] = [0, 1].map(|rig: usize| rigs[rig].character().bone(bone));
		assert_eq!(alone, looked, "{bone}");
	}
}

#[test]
fn a_head_that_turned_alone_comes_back_softly_too() {
	let mut rig = standing();
	rig.steps(1);
	let target = beside(&rig, 2.0, 60.0, 0.0);
	rig.character_mut().look_at(Gaze::at(target).chest(0.0));
	rig.seconds(2.0);
	rig.character_mut().look_freely();
	let mut jolt = Jolt::default();

	for _ in 0..120 {
		jolt.look(faces(&rig, "head"));
		rig.steps(1);
	}

	assert!(jolt.most < 2.0, "{}", jolt.most);
	assert!(faces(&rig, "head").abs() < 0.01);
}

#[test]
fn someone_who_looks_at_something_does_not_look_about() {
	let mut character = person(&figure::figure(1.0), &BodyNames::default()).playing("stand");
	character.set_idle_motion(1.0);
	let mut rig = Rig::new(character, still);
	rig.steps(1);
	let target = beside(&rig, 2.0, 10.0, 0.0);
	rig.character_mut().look_at(target);
	rig.seconds(2.0);
	let (mut least, mut most) = (f32::INFINITY, f32::NEG_INFINITY);

	for _ in 0..1800 {
		rig.steps(1);
		let head = faces(&rig, "head");
		least = least.min(head);
		most = most.max(head);
		// Their weight still goes from one foot to the other under it.
		let past = furthest_past(&rig, target);
		assert!(past < 0.065, "{past}");
	}

	assert!(most - least < 2.0, "the head turns from {least} to {most}");
}

#[test]
fn eyes_drop_more_than_the_head_and_the_chest_of_a_walker_stays_ahead() {
	let mut rig = standing();
	rig.steps(1);
	let bows = |rig: &Rig| -(rig.turn("head") * Vec3::Z).y.asin().to_degrees();
	let turned = [-35.0, 35.0].map(|up| {
		let target = beside(&rig, 0.6, 0.0, up);
		rig.character_mut().look_at(target);
		rig.seconds(SETTLES);
		assert!(furthest_past(&rig, target) < 0.03);
		let turned = bows(&rig);
		rig.character_mut().look_freely();
		rig.seconds(SETTLES);
		turned
	});
	assert!((14.0..19.0).contains(&turned[0]), "{turned:?}");
	assert!((-28.0..-20.0).contains(&turned[1]), "{turned:?}");

	let model = figure::figure(1.0);
	let twists = ["stand", "walk"].map(|motion| {
		let mut character = person(&model, &BodyNames::default()).playing(motion);
		character.set_idle_motion(0.0);
		let mut rig = Rig::new(character, still);
		rig.steps(1);
		let target = beside(&rig, AWAY, 85.0, 0.0);
		rig.character_mut().look_at(target);
		rig.seconds(SETTLES);
		assert!(furthest_past(&rig, target) < ON_IT);
		faces(&rig, CHEST) - faces(&rig, "spine_01")
	});
	assert!(twists[0] > twists[1] * 2.0, "{twists:?}");
}

#[test]
fn a_target_that_is_nowhere_is_not_looked_at() {
	let mut rig = standing();
	rig.steps(1);
	let nose = beside(&rig, 0.05, 0.0, 0.0);
	let high = beside(&rig, AWAY, 0.0, 88.0);

	for target in [Vec3::NAN, Vec3::INFINITY, nose, high] {
		rig.character_mut().look_at(target);
		rig.seconds(1.0);
		assert!(faces(&rig, "head").abs() < 0.01, "{target}");
		let way = rig.turn("eye_l") * Vec3::Z;
		assert!(way.distance(Vec3::Z) < 0.03, "{way} for {target}");
	}
}

#[test]
fn part_of_a_look_turns_part_of_the_way() {
	let looks = |gaze: Option<f32>| {
		let mut rig = standing();
		rig.steps(1);
		let target = beside(&rig, AWAY, 60.0, 0.0);

		if let Some(weight) = gaze {
			rig.character_mut().look_at(Gaze::at(target).weight(weight));
		}

		rig.seconds(SETTLES);
		faces(&rig, "eye_l")
	};
	assert_eq!(looks(Some(0.0)), looks(None));
	assert!((looks(Some(0.5)) - 30.0).abs() < 1.5);
	assert!((looks(Some(1.0)) - 60.0).abs() < 1.5);
	assert!((looks(Some(7.0)) - 60.0).abs() < 1.5);
}

#[test]
fn hands_stay_where_they_are_without_the_chest() {
	let hand = |gaze: fn(Gaze) -> Gaze| {
		let mut rig = standing();
		rig.steps(1);
		let target = beside(&rig, AWAY, 70.0, 0.0);
		rig.character_mut().look_at(gaze(Gaze::at(target)));
		rig.seconds(SETTLES);
		(rig.bone("hand_l"), furthest_past(&rig, target))
	};
	let still = {
		let mut rig = standing();
		rig.seconds(SETTLES);
		rig.steps(1);
		rig.bone("hand_l")
	};
	let (moved, past) = hand(|gaze| gaze);
	assert!(moved.distance(still) > 0.03 && past < 0.1);
	let (moved, past) = hand(|gaze| gaze.chest(0.0));
	assert!(moved.distance(still) < 1.0e-5 && past < 0.1);
}

#[test]
fn people_look_into_eyes_and_at_hands() {
	let model = figure::figure(1.0);
	let mut rig = standing();
	let child = person(&figure::figure(0.6), &BodyNames::default()).playing("dance");
	let place = Transform3d::from_xyz(1.0, 0.3, 1.5);
	let child = rig.app.world_mut().spawn((place, child));
	let stone = rig
		.app
		.world_mut()
		.spawn((Transform3d::from_xyz(-1.0, 0.0, 2.0),));
	let of_child = |rig: &Rig, bone: &str| {
		let character = rig.app.world().get_component::<Character>(child).unwrap();
		place.translation + character.bone(bone).unwrap().translation
	};
	drop(model);

	rig.character_mut().look_at(child);
	rig.seconds(2.0);

	for _ in 0..60 {
		rig.steps(1);
		let eyes = EYES.map(|eye| of_child(&rig, eye));
		let past = furthest_past(&rig, eyes[0].midpoint(eyes[1]));
		assert!(past < ON_IT, "{past} m past the eyes");
	}

	rig.character_mut().look_at(Gaze::at_bone(child, "hand_r"));
	rig.seconds(2.0);

	for _ in 0..60 {
		rig.steps(1);
		let past = furthest_past(&rig, of_child(&rig, "hand_r"));
		assert!(past < ON_IT, "{past} m past the hand");
	}

	rig.character_mut().look_at(stone);
	rig.seconds(2.0);
	let past = furthest_past(&rig, Vec3::new(-1.0, 0.0, 2.0));
	assert!(past < ON_IT, "{past} m past the stone");

	rig.app.world_mut().despawn(stone);
	rig.seconds(SETTLES);
	assert!(faces(&rig, "head").abs() < 0.1, "it is gone");
}

#[test]
fn someone_who_walks_past_keeps_looking_and_keeps_walking() {
	let model = figure::labelled(1.0);
	let mut rigs = [0, 1].map(|_| {
		let character = person(&model, &BodyNames::default()).playing("walk");
		Rig::new(character, follow_motion)
	});
	let target = Vec3::new(2.0, 1.4, 4.0);
	rigs[1].character_mut().look_at(target);
	let mut seen = 0;

	for _ in 0..300 {
		for rig in &mut rigs {
			rig.steps(1);
		}

		for bone in ["pelvis", "foot_l", "ball_r"] {
			assert_eq!(rigs[0].bone(bone), rigs[1].bone(bone), "{bone}");
		}

		seen += usize::from(furthest_past(&rigs[1], target) < 0.07);
	}

	// They pass it after three seconds, and look back for a while.
	assert!((190..290).contains(&seen), "{seen}");
	assert!(faces(&rigs[1], "head").abs() < 12.0);

	rigs[1].character_mut().play(Cue::new("stand"));
	rigs[1].seconds(1.0);
}

#[test]
fn lids_go_along_with_eyes_that_look_down_and_up() {
	for (up, lid) in [(LOW, 0), (HIGH, 1)] {
		let mut rig = standing();
		rig.character_mut().set_blinking(false);
		rig.steps(1);
		assert_eq!(check_lids(&rig), [0.0; 2], "ahead");
		let target = beside(&rig, AWAY, 0.0, up);
		rig.character_mut().look_at(target);
		let mut most = 0.0_f32;

		for _ in 0..180 {
			rig.steps(1);
			let lids = check_lids(&rig);
			assert_eq!(lids[1 - lid], 0.0, "{lids:?}");
			most = most.max(lids[lid]);
		}

		// The head helps in the end, and leaves the eyes less to do.
		assert!(most > 0.6 && check_lids(&rig)[lid] < most - 0.1, "{most}");
	}

	// What moves the eyes makes no difference: here they only look about.
	let character = person(&figure::figure(1.0), &BodyNames::default()).playing("stand");
	let mut rig = Rig::new(character, still);
	rig.character_mut().set_blinking(false);
	let moved = (0..1200).filter(|_| {
		rig.steps(1);
		check_lids(&rig) != [0.0; 2]
	});
	assert!(moved.count() > 300);
}

/// Someone who talks with their lids down, over eyes that look ahead.
fn talking(names: &BodyNames) -> Rig {
	let body = Arc::new(Body::with_names(&figure::figure(1.0), names).unwrap());
	let talk = Motions::new().with(&body, &Motion::new("talk")).unwrap();
	let mut character = Character::new(&body, &Arc::new(talk)).playing("talk");
	character.set_idle_motion(0.0);
	character.set_blinking(false);
	let mut rig = Rig::new(character, still);
	rig.steps(1);

	rig
}

#[test]
fn lids_leave_a_motions_own_look_for_that_of_the_eyes() {
	let mut rig = talking(&BodyNames::default());
	assert_eq!(lids(&rig), [[0.0; 2]; 2]);

	// The game's own still goes on top.
	rig.character_mut().set_face("eyeLookDownLeft", 0.5, 0.0);
	rig.seconds(0.1);
	assert_eq!(lids(&rig), [[0.5, 0.0], [0.0; 2]]);

	// Without bones for the eyes, these are the eyes.
	let rig = talking(&BodyNames {
		eyes: ["none", "none"].map(Into::into),
		..BodyNames::default()
	});
	assert!(lids(&rig).iter().all(|[down, _]| *down > 0.5));
}

#[test]
fn a_blink_shuts_eyes_that_look_down_and_no_further() {
	let mut rig = standing();
	rig.steps(1);
	let target = beside(&rig, 1.0, 0.0, LOW);
	rig.character_mut().look_at(target);
	rig.seconds(SETTLES);
	let (mut shut, mut open) = (0, 0);

	for _ in 0..600 {
		rig.steps(1);
		let blink = rig.character().face("eyeBlinkLeft").unwrap();
		let [down, _] = lids(&rig)[0];
		assert!(blink + down < 1.0 + 1.0e-6, "{blink} and {down}");

		if blink == 0.0 {
			assert!(down > 0.3, "{down}");
			open += 1;
		} else if blink == 1.0 {
			assert_eq!(down, 0.0);
			shut += 1;
		}
	}

	assert!(shut > 1 && open > 300, "{shut} shut, {open} open");
}

#[test]
fn eyes_that_look_up_are_not_wide() {
	let mut rig = standing();
	rig.character_mut().set_blinking(false);
	rig.character_mut().set_face("eyeWideLeft", 0.5, 0.0);
	rig.seconds(0.5);
	assert_eq!(rig.character().face("eyeWideLeft"), Some(0.5));
	let target = beside(&rig, AWAY, 0.0, HIGH);
	rig.character_mut().look_at(target);
	let mut gone = 0;

	for _ in 0..120 {
		rig.steps(1);
		let wide = rig.character().face("eyeWideLeft").unwrap();
		let [_, up] = lids(&rig)[0];
		assert!(wide <= 0.5 && (up < 0.5 || wide == 0.0), "{wide} at {up}");
		gone += usize::from(wide == 0.0);
	}

	assert!(gone > 10, "{gone}");
}

/// Someone whose file was saved while they sat bent over their lap, and whose
/// motion moves nothing but the face.
fn sitting() -> Rig {
	let body = Arc::new(Body::new(&figure::sitting()).unwrap());
	let carve = Motions::new().with(&body, &Motion::new("carve")).unwrap();
	let mut character = Character::new(&body, &Arc::new(carve)).playing("carve");
	character.set_idle_motion(0.0);
	character.set_blinking(false);
	let mut rig = Rig::new(character, still);
	rig.steps(1);

	rig
}

#[test]
fn someone_saved_sitting_looks_up() {
	let mut rig = sitting();
	let down = |rig: &Rig| -(rig.turn("head") * Vec3::Z).y.asin();
	assert!((down(&rig) - figure::BENT).abs() < 0.01, "{}", down(&rig));
	let lids = check_lids(&rig);
	assert!(lids[0].max(lids[1]) < 1.0e-3, "{lids:?} over level eyes");

	for up in [0.0, 25.0] {
		let target = beside(&rig, 2.0, 10.0, up);
		rig.character_mut().look_at(target);
		rig.seconds(SETTLES);
		let past = furthest_past(&rig, target);
		assert!(past < ON_IT, "{past} m past what is {up} degrees up");
		assert!(down(&rig) < 0.25, "the head is {} down", down(&rig));
		check_lids(&rig);
	}

	// And back to their lap.
	rig.character_mut().look_freely();
	rig.seconds(SETTLES);
	assert!((down(&rig) - figure::BENT).abs() < 0.01, "{}", down(&rig));
}

#[test]
fn a_face_without_eye_bones_looks_by_its_shapes() {
	let names = BodyNames {
		eyes: ["none", "none"].map(Into::into),
		..BodyNames::default()
	};
	let mut character = person(&figure::figure(1.0), &names).playing("stand");
	character.set_idle_motion(0.0);
	let mut rig = Rig::new(character, still);
	rig.steps(1);
	let up = beside(&rig, AWAY, 0.0, HIGH);
	rig.character_mut().look_at(up);
	let mut most = 0.0_f32;

	for _ in 0..180 {
		rig.steps(1);
		most = most.max(rig.character().face("eyeLookUpLeft").unwrap());
	}

	let last = rig.character().face("eyeLookUpLeft").unwrap();
	assert!((0.6..0.8).contains(&most), "at their limit first: {most}");
	assert!((0.15..0.5).contains(&last), "then the head helps: {last}");
}

#[test]
fn a_body_without_a_head_does_not_look() {
	let names = BodyNames {
		head: "none".into(),
		..BodyNames::default()
	};
	let mut character = person(&figure::figure(1.0), &names).playing("stand");
	character.set_idle_motion(0.0);
	let mut rig = Rig::new(character, still);
	rig.character_mut().look_at(Vec3::new(3.0, 1.0, 1.0));
	rig.seconds(1.0);
	assert!(faces(&rig, CHEST).abs() < 1.0e-3);
}
