//! The face of a character: what its clips do with it, what the game puts on
//! top, and blinking. The figure is made in code; see `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;
#[path = "support/rig.rs"]
mod rig;

use std::sync::Arc;

use figure::TALK;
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
use rig::still;

/// A person made from `model` who stands, talks, and waves.
fn person(model: &Arc<Asset>) -> Character {
	with_names(model, &BodyNames::default())
}

fn with_names(model: &Arc<Asset>, names: &BodyNames) -> Character {
	let body = Arc::new(Body::with_names(model, names).unwrap());
	let motions = Motions::new()
		.with(&body, &Motion::new("stand"))
		.and_then(|motions| motions.with(&body, &Motion::new("talk")))
		.and_then(|motions| motions.with(&body, &Motion::new("wave").once()))
		.unwrap();

	Character::new(&body, &Arc::new(motions))
}

fn standing(model: &Arc<Asset>) -> Rig {
	Rig::new(person(model).playing("stand"), still)
}

/// The weight of `shape` after each step of `seconds`.
fn watch(rig: &mut Rig, shape: &str, seconds: f32) -> Vec<f32> {
	(0..(seconds / STEP).round() as usize)
		.map(|_| {
			rig.steps(1);
			rig.character().face(shape).unwrap()
		})
		.collect()
}

/// The most that `way` changes in a step.
fn fastest(way: &[f32]) -> f32 {
	let steps = way.windows(2).map(|pair| (pair[1] - pair[0]).abs());
	steps.fold(0.0, f32::max)
}

/// The most sudden change of speed in `way`, per step.
fn jerk(way: &[f32]) -> f32 {
	let speeds: Vec<f32> = way.windows(2).map(|pair| pair[1] - pair[0]).collect();
	let changes = speeds.windows(2).map(|pair| (pair[1] - pair[0]).abs());
	changes.fold(0.0, f32::max)
}

#[test]
fn a_smile_takes_the_time_it_is_given_and_stays() {
	let mut rig = standing(&figure::figure(1.0));
	rig.character_mut().set_face("mouthSmileLeft", 0.25, 0.5);
	assert_eq!(rig.character().face("mouthSmileLeft"), Some(0.0));

	let way = watch(&mut rig, "mouthSmileLeft", 1.0);
	assert!(way.is_sorted() && way[0] < 0.01, "{way:?}");
	assert!((0.1..0.2).contains(&way[9]), "{}", way[9]);
	assert!((way[29] - 0.25).abs() < 0.005, "{}", way[29]);
	assert_eq!(way[59], 0.25);
	assert_eq!(rig.character().face("jawOpen"), Some(0.0));

	// It outlasts the motion it came with.
	rig.character_mut().play(Cue::new("wave").over(0.3));
	assert_eq!(watch(&mut rig, "mouthSmileLeft", 1.0), [0.25; 60]);
}

#[test]
fn a_clips_own_face_plays_and_the_game_goes_on_top() {
	let model = figure::figure(1.0);
	let talking = |smile: f32| {
		let mut rig = Rig::new(person(&model).playing("talk"), still);
		rig.character_mut().set_face("jawOpen", smile, 0.0);
		watch(&mut rig, "jawOpen", 1.0)
	};
	let alone = talking(0.0);
	let most = alone.iter().copied().fold(0.0, f32::max);
	assert!((most - TALK).abs() < 0.01, "{most}");
	assert!(alone[59] < 0.02, "the clip shuts the mouth again");

	let together = talking(0.2);

	for (alone, together) in alone.iter().zip(&together).skip(1) {
		assert!((together - alone - 0.2).abs() < 0.002, "{alone} {together}");
	}

	assert!(talking(0.9).iter().all(|weight| *weight <= 1.0));
}

#[test]
fn a_clips_face_fades_when_the_motion_changes() {
	let mut rig = Rig::new(person(&figure::figure(1.0)).playing("talk"), still);
	let mut way = watch(&mut rig, "jawOpen", 0.5);
	assert!(way[29] > 0.45, "the mouth is open: {}", way[29]);
	rig.character_mut().play(Cue::new("stand").over(0.3));
	way.extend(watch(&mut rig, "jawOpen", 0.5));
	assert!(jerk(&way) < 0.02, "{}", jerk(&way));
	assert_eq!(way[59], 0.0);
}

/// A face with every one of `shapes` at its weight.
fn look(character: Character, shapes: [(&str, f32); 4]) -> Rig {
	let mut rig = Rig::new(character.playing("stand"), still);
	rig.character_mut().set_blinking(false);

	for (shape, weight) in shapes {
		rig.character_mut().set_face(shape, weight, 0.0);
	}

	rig.seconds(0.1);
	rig
}

#[test]
fn wide_eyes_show_no_white_below_and_no_round_open_mouth() {
	let model = figure::figure(1.0);
	let eyes = |up: f32, jaw: f32, lips: f32| {
		let shapes = [
			("eyeWideLeft", 1.0),
			("eyeLookUpLeft", up),
			("jawOpen", jaw),
			("mouthFunnel", lips),
		];
		let rig = look(person(&model), shapes);

		for (shape, weight) in &shapes[1..] {
			let now = rig.character().face(shape);
			assert_eq!(now, Some(*weight), "only the eyes give way");
		}

		rig.character().face("eyeWideLeft").unwrap()
	};
	assert_eq!(eyes(0.0, 0.0, 0.0), 0.5);
	assert_eq!(eyes(0.0, 1.0, 0.0), 0.5, "an open mouth that is not round");
	assert_eq!(eyes(0.0, 0.0, 1.0), 0.5, "a round mouth that is not open");
	assert_eq!(eyes(0.0, 0.4, 0.4), 0.0);
	assert_eq!(eyes(0.5, 0.0, 0.0), 0.0);
	assert!((eyes(0.25, 0.0, 0.0) - 0.25).abs() < 1.0e-6);

	let cartoon = BodyNames {
		caps: Vec::new(),
		..BodyNames::default()
	};
	let shapes = [
		("eyeWideLeft", 1.0),
		("eyeLookUpLeft", 1.0),
		("jawOpen", 1.0),
		("mouthFunnel", 1.0),
	];
	let rig = look(with_names(&model, &cartoon), shapes);
	assert_eq!(rig.character().face("eyeWideLeft"), Some(1.0));
}

#[test]
fn eyes_give_way_as_softly_as_the_mouth_opens() {
	let shapes = [
		("eyeWideLeft", 1.0),
		("eyeLookUpLeft", 0.0),
		("jawOpen", 0.0),
		("mouthFunnel", 0.0),
	];
	let mut rig = look(person(&figure::figure(1.0)), shapes);
	let mut way = watch(&mut rig, "eyeWideLeft", 0.1);

	for shape in ["jawOpen", "mouthFunnel"] {
		rig.character_mut().set_face(shape, 0.6, 0.4);
	}

	way.extend(watch(&mut rig, "eyeWideLeft", 0.6));
	assert_eq!((way[0], way[41]), (0.5, 0.0));

	// Lids can do that: they shut twice as fast in a blink.
	let mut blinking = standing(&figure::figure(1.0));
	let blink = watch(&mut blinking, "eyeBlinkLeft", 4.0);
	assert!(fastest(&way) < fastest(&blink) / 2.0, "{way:?}");
	// And they do not stop dead.
	let end = way.iter().position(|weight| *weight == 0.0).unwrap();
	assert!(way[end - 1] < 0.02, "{way:?}");
}

#[test]
fn a_blink_shuts_eyes_that_are_wide() {
	let mut rig = standing(&figure::figure(1.0));
	rig.character_mut().set_face("eyeWideLeft", 0.4, 0.0);
	rig.seconds(0.2);
	let mut shut = 0;

	for _ in 0..240 {
		rig.steps(1);
		let [lid, wide] = ["eyeBlinkLeft", "eyeWideLeft"].map(|shape| rig.character().face(shape));

		if lid == Some(1.0) {
			shut += 1;
			assert_eq!(wide, Some(0.0));
		} else if lid == Some(0.0) {
			assert_eq!(wide, Some(0.4));
		}
	}

	assert!(shut > 1, "{shut}");
}

#[test]
fn every_mesh_of_a_face_shares_its_shapes() {
	let model = figure::figure(1.0);
	let named = |name: &str| {
		let targets = model.morph_targets();
		targets.iter().filter(|target| target.name == name).count()
	};
	assert_eq!(named("jawOpen"), 2);
	assert!(named("eyeBlinkLeft") == 2 && model.morph_target_names().len() == 11);
}

#[test]
fn people_blink_on_their_own_and_not_together() {
	let model = figure::figure(1.0);
	let mut app = GameApp::new();
	app.add_plugin(CharacterPlugin);
	let people = [None, None, Some(5), Some(5)].map(|seed| {
		let character = person(&model).playing("stand");
		let character = match seed {
			Some(seed) => character.seed(seed),
			None => character,
		};
		app.world_mut().spawn((Transform3d::IDENTITY, character))
	});
	let mut shut = [const { Vec::new() }; 4];

	for _ in 0..1800 {
		app.step_fixed();

		for (person, shut) in people.iter().zip(&mut shut) {
			let character = app.world().get_component::<Character>(*person).unwrap();
			let [left, right] = ["eyeBlinkLeft", "eyeBlinkRight"].map(|lid| character.face(lid));
			assert_eq!(left, right);
			shut.push(left.unwrap());
		}
	}

	let blinks = |shut: &[f32]| {
		let starts = shut
			.windows(2)
			.filter(|pair| pair[0] == 0.0 && pair[1] > 0.0);
		starts.count()
	};
	assert!(shut.iter().all(|shut| (7..=8).contains(&blinks(shut))));
	assert!(shut.iter().all(|shut| shut.contains(&1.0)));
	assert_ne!(shut[0], shut[1]);
	assert_eq!(shut[2], shut[3]);
}

#[test]
fn someone_who_plays_no_motion_blinks_too() {
	let mut rig = Rig::new(person(&figure::figure(1.0)), still);
	assert!(watch(&mut rig, "eyeBlinkLeft", 4.5).contains(&1.0));
}

#[test]
fn blinking_can_be_turned_off_and_needs_the_shapes() {
	let mut rig = standing(&figure::figure(1.0));
	rig.character_mut().set_blinking(false);
	assert_eq!(watch(&mut rig, "eyeBlinkLeft", 10.0), [0.0; 600]);

	let mut rig = standing(&figure::without_eyelids());
	assert_eq!(rig.character().face("eyeBlinkLeft"), None);
	rig.seconds(10.0);
	let others = ["eyeOtherLeft", "eyeOtherRight", "mouthSmileLeft", "jawOpen"];
	assert_eq!(
		others.map(|shape| rig.character().face(shape)),
		[Some(0.0); 4]
	);
}

#[test]
fn a_model_may_write_its_sides_in_short() {
	let mut rig = standing(&figure::with_short_sides());
	assert!(watch(&mut rig, "eyeBlink_L", 5.0).contains(&1.0));
	rig.character_mut().set_blinking(false);
	rig.character_mut().set_idle_motion(0.0);
	rig.character_mut().set_face("eyeWideLeft", 1.0, 0.0);
	rig.seconds(3.0);
	let names = ["eyeWideLeft", "eyeWide_L", "eyeWide", "eyeWideRight"];
	assert_eq!(
		names.map(|shape| rig.character().face(shape)),
		[Some(0.5), Some(0.5), None, None],
		"no wider than any other face"
	);
}

#[test]
fn a_shape_the_model_lacks_changes_nothing() {
	let mut rig = standing(&figure::figure(1.0));
	rig.character_mut().set_face("tongueOut", 1.0, 0.0);
	rig.character_mut().set_face("mouthSmileLeft", 0.5, 0.0);
	rig.seconds(0.1);
	assert_eq!(rig.character().face("tongueOut"), None);
	assert_eq!(rig.character().face("mouthSmileLeft"), Some(0.5));
}
