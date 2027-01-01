//! What someone who stands does by themselves: they shift their weight,
//! breathe, and look about. The figure is made in code; see
//! `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;
#[path = "support/rig.rs"]
mod rig;

use std::sync::Arc;

use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_game::Body;
use leptoskit_game::BodyNames;
use leptoskit_game::Character;
use leptoskit_game::CharacterPlugin;
use leptoskit_game::Cue;
use leptoskit_game::GameApp;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Transform3d;
use rig::Rig;
use rig::STEP;
use rig::follow_motion;
use rig::still;

/// Parts of a sole, by the bone they are on: the heel, both sides of the ball,
/// and the toes.
const SOLE: [(&str, Vec3); 4] = [
	("foot", Vec3::new(0.0, -0.06, -0.06)),
	("foot", Vec3::new(-0.04, -0.06, 0.13)),
	("foot", Vec3::new(0.04, -0.06, 0.13)),
	("ball", Vec3::new(0.0, -0.01, 0.06)),
];

fn person(model: &Arc<Asset>, names: &BodyNames) -> Character {
	let body = Arc::new(Body::with_names(model, names).unwrap());
	let motions = [
		Motion::new("stand"),
		Motion::new("walk").between(1.0, 2.0),
		Motion::new("sit"),
		Motion::new("dance"),
	];
	let motions = motions.iter().fold(Motions::new(), |motions, motion| {
		motions.with(&body, motion).unwrap()
	});

	Character::new(&body, &Arc::new(motions))
}

/// The figure playing `motion`, moving by itself with `strength`.
fn playing(motion: &'static str, strength: f32) -> Rig {
	let character = person(&figure::figure(1.0), &BodyNames::default());
	let mut character = character.playing(motion).seed(4);
	character.set_idle_motion(strength);
	Rig::new(character, follow_motion)
}

/// Steps two rigs together for `seconds` and hands both over after each step.
fn beside(rigs: &mut [Rig; 2], seconds: f32, mut look: impl FnMut(&Rig, &Rig)) {
	for _ in 0..(seconds / STEP).round() as usize {
		let [one, other] = rigs;
		one.steps(1);
		other.steps(1);
		look(one, other);
	}
}

/// The least and the most of some values.
#[derive(Clone, Copy, Debug)]
struct Range(f32, f32);

impl Range {
	const NONE: Self = Self(f32::INFINITY, f32::NEG_INFINITY);

	const fn add(&mut self, value: f32) {
		self.0 = self.0.min(value);
		self.1 = self.1.max(value);
	}

	fn width(self) -> f32 {
		self.1 - self.0
	}
}

fn sole(rig: &Rig) -> impl Iterator<Item = Vec3> {
	["l", "r"]
		.into_iter()
		.flat_map(move |side| SOLE.map(|(bone, part)| rig.on_bone(&format!("{bone}_{side}"), part)))
}

#[test]
fn hips_go_from_one_foot_to_the_other_and_the_soles_stay() {
	let mut rigs = [playing("stand", 0.0), playing("stand", 1.0)];
	let mut aside = Range::NONE;
	let mut tips = [Range::NONE; 2];
	let mut knees = [Range::NONE; 2];
	let mut slid = 0.0_f32;

	beside(&mut rigs, 60.0, |alone, idle| {
		aside.add(idle.bone("pelvis").x - alone.bone("pelvis").x);
		// The hip that carries is higher, and further back.
		let across = idle.turn("pelvis") * Vec3::X;
		tips[0].add(across.y);
		tips[1].add(across.z);

		for (knee, side) in knees.iter_mut().zip(["l", "r"]) {
			let [hip, bend, ankle] =
				["thigh", "calf", "foot"].map(|bone| idle.bone(&format!("{bone}_{side}")));
			knee.add((bend - hip).angle_between(ankle - bend));
		}

		for (was, is) in sole(alone).zip(sole(idle)) {
			slid = slid.max(was.distance(is));
		}
	});

	assert!(aside.0 < -0.025 && aside.1 > 0.025, "{aside:?}");
	assert!(tips[0].0 < -0.06 && tips[0].1 > 0.06, "{tips:?}");
	assert!(tips[1].0 < -0.03 && tips[1].1 > 0.03, "{tips:?}");
	assert!(knees.iter().all(|knee| knee.width() > 0.1), "{knees:?}");
	assert!(slid < 2.0e-5, "a sole moved by {slid} m");
}

#[test]
fn feet_that_are_held_stay_held() {
	let character = person(&figure::labelled(1.0), &BodyNames::default());
	let mut rig = Rig::new(character.playing("stand"), still);

	for _ in 0..1800 {
		rig.steps(1);
		let feet = rig.character().feet().unwrap();
		assert!(
			feet.iter().all(|foot| foot.planted && foot.slide < 1.0e-4),
			"{feet:?}"
		);
	}
}

#[test]
fn the_chest_and_shoulders_breathe() {
	let mut rigs = [playing("stand", 0.0), playing("stand", 1.0)];
	let mut shoulders = Range::NONE;
	let mut breaths = 0;
	let mut last = [0.0; 2];

	beside(&mut rigs, 60.0, |alone, idle| {
		// How high the shoulders are over the chest, which leans as well.
		let over = |rig: &Rig| {
			let [left, right] = ["upperarm_l", "upperarm_r"].map(|arm| rig.bone(arm));
			let across = (left - right).normalize();
			let up = rig.turn("spine_02") * Vec3::Y;
			let middle = left.midpoint(right) - rig.bone("spine_02");
			middle.dot(up.reject_from(across).normalize())
		};
		let air = over(idle) - over(alone);
		shoulders.add(air);
		breaths += usize::from(last[1] > last[0] && last[1] >= air && air > 0.002);
		last = [last[1], air];
	});

	assert!((0.003..0.01).contains(&shoulders.width()), "{shoulders:?}");
	assert!(
		(12..=17).contains(&breaths),
		"{breaths} breaths in a minute"
	);
}

#[test]
fn the_head_turns_a_little_and_the_eyes_get_there_first() {
	let mut rigs = [playing("stand", 0.0), playing("stand", 1.0)];
	let mut turned = Range::NONE;
	let mut tilted = 0.0_f32;
	let mut looked = [0.0; 2];
	let mut fastest = [0.0_f32; 2];

	beside(&mut rigs, 60.0, |_, idle| {
		let [head, eyes] = ["head", "eye_l"].map(|bone| idle.turn(bone) * Vec3::Z);
		let now = [head, eyes].map(|way| way.x.atan2(way.z));
		assert_eq!(idle.turn("eye_l"), idle.turn("eye_r"));
		turned.add(now[0]);
		// However the hips and the chest tip, the head does not.
		tilted = tilted.max((idle.turn("head") * Vec3::X).y.abs());

		for ((fastest, now), before) in fastest.iter_mut().zip(now).zip(looked) {
			*fastest = fastest.max((now - before).abs());
		}

		looked = now;
	});

	assert!(turned.0 < -0.05 && turned.1 > 0.05, "{turned:?}");
	assert!(turned.width() < 0.25, "a glance, not a search: {turned:?}");
	assert!(tilted < 0.01, "{tilted}");
	assert!(fastest[1] > fastest[0] * 5.0, "{fastest:?}");
}

#[test]
fn a_face_without_eye_bones_looks_about_by_its_shapes() {
	let names = BodyNames {
		eyes: ["none", "none"].map(Into::into),
		..BodyNames::default()
	};
	let mut character = person(&figure::figure(1.0), &names).playing("stand");
	character.set_blinking(false);
	let mut rig = Rig::new(character, still);
	let mut up = Range::NONE;
	let mut together = 0.0;

	for _ in 0..1800 {
		rig.steps(1);
		let eyes = rig.character().face("eyeLookUpLeft").unwrap();
		up.add(eyes);
		together += eyes * (rig.turn("head") * Vec3::Z).y;
	}

	assert!(
		together > 0.0,
		"the head goes where the eyes do: {together}"
	);

	assert!(up.0 == 0.0 && (0.02..0.3).contains(&up.1), "{up:?}");
}

/// The furthest any joint is from where it is on another.
fn apart(one: &Rig, other: &Rig) -> f32 {
	let joints = one.joints().into_iter().zip(other.joints());
	joints
		.map(|(one, other)| one.distance(other))
		.fold(0.0, f32::max)
}

/// The most sudden change of speed of the hips, in metres a step.
#[derive(Default)]
struct Jolt {
	last: Vec<Vec3>,
	most: f32,
}

impl Jolt {
	fn look(&mut self, rig: &Rig) {
		self.last.push(rig.bone("pelvis"));

		if let [.., older, old, now] = self.last[..] {
			self.most = self.most.max((now - 2.0 * old + older).length());
		}
	}
}

#[test]
fn it_is_gone_once_someone_walks_and_comes_back_without_a_jolt() {
	let mut rigs = [playing("stand", 0.0), playing("stand", 1.0)];
	let mut jolts = [Jolt::default(), Jolt::default()];

	for motion in ["stand", "walk", "stand", "walk"] {
		for rig in &mut rigs {
			rig.character_mut().play(Cue::new(motion).over(0.3));
		}

		beside(&mut rigs, 2.0, |alone, idle| {
			jolts[0].look(alone);
			jolts[1].look(idle);
		});

		let apart = apart(&rigs[0], &rigs[1]);

		if motion == "walk" {
			assert!(apart < 1.0e-4, "{apart} m are left in a walk");
		} else {
			assert!(apart > 0.01, "{apart} m while standing");
		}
	}

	let [alone, idle] = jolts.map(|jolt| jolt.most);
	assert!(idle < alone + 0.001, "{idle} m a step, and {alone} without");
}

#[test]
fn a_motion_that_moves_all_of_the_body_is_left_alone() {
	let mut rigs = [playing("dance", 0.0), playing("dance", 1.0)];
	beside(&mut rigs, 10.0, |alone, idle| {
		assert!(apart(alone, idle) < 1.0e-5);
		let [was, is] = [alone, idle].map(|rig| rig.on_bone("eye_l", Vec3::Z));
		assert!(was.distance(is) < 1.0e-4, "{was} to {is}");
	});
}

#[test]
fn someone_who_sits_breathes_but_has_no_weight_to_shift() {
	let mut rigs = [playing("sit", 0.0), playing("sit", 1.0)];
	let mut most = 0.0_f32;
	beside(&mut rigs, 20.0, |alone, idle| {
		assert_eq!(alone.bone("pelvis"), idle.bone("pelvis"));
		// The leg is worked out again for the same ankle, which leaves the knee
		// where it was up to the last digits of a number.
		let [was, is] = [alone, idle].map(|rig| rig.bone("calf_l"));
		assert!(was.distance(is) < 1.0e-6, "{was} to {is}");
		most = most.max(apart(alone, idle));
	});
	assert!(most > 0.005, "{most}");
}

#[test]
fn no_two_people_move_together_unless_they_are_told_to() {
	let model = figure::figure(1.0);
	let mut app = GameApp::new();
	app.add_plugin(CharacterPlugin);
	let people = [None, None, Some(9), Some(9)].map(|seed| {
		let character = person(&model, &BodyNames::default()).playing("stand");
		let character = match seed {
			Some(seed) => character.seed(seed),
			None => character,
		};
		app.world_mut().spawn((Transform3d::IDENTITY, character))
	});
	let mut furthest = 0.0_f32;

	for _ in 0..1200 {
		app.step_fixed();
		let [one, other, same, too] = people.map(|entity| {
			let character = app.world().get_component::<Character>(entity).unwrap();
			["pelvis", "head", "calf_l"].map(|bone| character.bone(bone).unwrap().translation)
		});
		assert_eq!(same, too);
		furthest = furthest.max(one[0].distance(other[0]));
	}

	assert!(furthest > 0.03, "{furthest}");
}

#[test]
fn it_is_as_strong_as_the_game_says_and_changes_softly() {
	let widest = |strength: f32| {
		let mut rigs = [playing("stand", 0.0), playing("stand", strength)];
		let mut aside = Range::NONE;
		beside(&mut rigs, 30.0, |alone, idle| {
			aside.add(idle.bone("pelvis").x - alone.bone("pelvis").x);
		});
		aside.width()
	};
	let [none, half, whole] = [0.0, 0.5, 1.0].map(widest);
	assert_eq!(none, 0.0);
	assert!((half / whole - 0.5).abs() < 0.05, "{half} of {whole}");

	let mut rigs = [playing("stand", 0.0), playing("stand", 1.0)];
	let mut jolt = Jolt::default();
	beside(&mut rigs, 5.0, |_, idle| jolt.look(idle));
	rigs[1].character_mut().set_idle_motion(0.0);
	beside(&mut rigs, 2.0, |_, idle| jolt.look(idle));
	assert!(jolt.most < 0.001, "{}", jolt.most);
	assert!(apart(&rigs[0], &rigs[1]) < 1.0e-4);
}
