//! Characters: motions by name, changes that do not jump, and steps that
//! follow the simulation. The figure is made in code; see `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;

use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use figure::STANCE;
use figure::WALK_CYCLE;
use figure::WALK_SPEED;
use glam::Quat;
use glam::Vec3;
use leptoskit_game::Body;
use leptoskit_game::BodyNames;
use leptoskit_game::Character;
use leptoskit_game::CharacterPlugin;
use leptoskit_game::Cue;
use leptoskit_game::Entity;
use leptoskit_game::GameApp;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Stage;
use leptoskit_game::Transform3d;
use leptoskit_game::World;
use leptoskit_game::set_parent;

const STEP: f32 = 1.0 / 60.0;

/// Marks the entity that carries a character.
struct Carrier;

const JOINTS: [&str; 18] = [
	"pelvis",
	"spine_01",
	"spine_02",
	"head",
	"upperarm_l",
	"lowerarm_l",
	"hand_l",
	"upperarm_r",
	"lowerarm_r",
	"hand_r",
	"thigh_l",
	"calf_l",
	"foot_l",
	"ball_l",
	"thigh_r",
	"calf_r",
	"foot_r",
	"ball_r",
];

fn body(size: f32) -> Arc<Body> {
	Arc::new(Body::new(&figure::figure(size)).unwrap())
}

/// Every motion the figure has, all from an adult.
fn motions() -> Arc<Motions> {
	let adult = body(1.0);
	let add = |motions: Motions, motion: Motion| motions.with(&adult, &motion).unwrap();
	let motions = [
		Motion::new("stand"),
		Motion::new("walk").between(1.0, 2.0),
		Motion::new("wave").once(),
		Motion::new("turn").once(),
	];
	Arc::new(motions.into_iter().fold(Motions::new(), add))
}

/// How a test moves its character in one step.
type Drive = fn(&mut Character, &mut Transform3d);

/// An app with one character, moved by `drive` in every fixed step.
struct Rig {
	app: GameApp,
	entity: Entity,
}

impl Rig {
	fn new(character: Character, drive: Drive) -> Self {
		let mut app = GameApp::new();
		// The plugin comes first, so that the character would lag by a step if
		// it ran along with the movement.
		app.add_plugin(CharacterPlugin).add_fn(
			Stage::FixedUpdate,
			"drive",
			move |world: &mut World| {
				world.for_each::<(&mut Character, &mut Transform3d)>(|(character, place)| {
					drive(character, place);
				});
			},
		);
		let entity = app.world_mut().spawn((Transform3d::IDENTITY, character));

		Self { app, entity }
	}

	fn adult(cue: impl Into<Cue>, drive: Drive) -> Self {
		let body = body(1.0);
		let character = Character::new(&body, &motions()).playing(cue);
		Self::new(character, drive)
	}

	fn steps(&mut self, count: usize) {
		for _ in 0..count {
			self.app.step_fixed();
		}
	}

	fn seconds(&mut self, seconds: f32) {
		self.steps((seconds / STEP).round() as usize);
	}

	fn character(&self) -> &Character {
		self.app
			.world()
			.get_component::<Character>(self.entity)
			.unwrap()
	}

	fn character_mut(&mut self) -> &mut Character {
		self.app
			.world_mut()
			.get_component_mut::<Character>(self.entity)
			.unwrap()
	}

	fn place(&self) -> Transform3d {
		*self
			.app
			.world()
			.get_component::<Transform3d>(self.entity)
			.unwrap()
	}

	/// A bone's place in the world.
	fn bone(&self, name: &str) -> Vec3 {
		let bone = self.character().bone(name).unwrap();
		let place = self.place();
		place.translation + place.rotation * (bone.translation * place.scale)
	}

	fn joints(&self) -> Vec<Vec3> {
		JOINTS.iter().map(|name| self.bone(name)).collect()
	}
}

fn still(_: &mut Character, _: &mut Transform3d) {}

fn follow_motion(character: &mut Character, place: &mut Transform3d) {
	*place = character.stride(STEP).from_place(place);
}

fn furthest(from: &[Vec3], to: &[Vec3]) -> f32 {
	from.iter()
		.zip(to)
		.map(|(from, to)| from.distance(*to))
		.fold(0.0, f32::max)
}

#[test]
fn plays_a_motion_by_its_name_and_loops_it() {
	let mut rig = Rig::adult("stand", still);
	assert_eq!(rig.character().motion(), Some("stand"));
	rig.seconds(0.5);
	let breathing_in = rig.joints();
	rig.seconds(1.0);
	assert!(furthest(&breathing_in, &rig.joints()) > 0.01);
	rig.seconds(1.0);
	assert!(furthest(&breathing_in, &rig.joints()) < 1.0e-3);
	assert!(!rig.character().is_finished());
}

#[test]
fn starts_part_way_in_and_plays_at_the_speed_it_is_told() {
	let mut from_the_start = Rig::adult("stand", still);
	from_the_start.seconds(0.6);
	let half_way = Rig::adult(Cue::new("stand").from(0.3), still);
	assert!((half_way.character().phase() - 0.3).abs() < 1.0e-6);
	assert!(furthest(&from_the_start.joints(), &half_way.joints()) < 1.0e-3);

	let mut twice = Rig::adult(Cue::new("stand").speed(2.0), still);
	twice.seconds(0.3);
	assert!(furthest(&from_the_start.joints(), &twice.joints()) < 1.0e-3);
}

#[test]
fn a_motion_that_plays_once_holds_its_end() {
	let mut rig = Rig::adult("wave", still);
	rig.seconds(0.9);
	assert!(!rig.character().is_finished());
	rig.seconds(0.2);
	assert!(rig.character().is_finished());
	let end = rig.joints();
	rig.character_mut().play("wave");
	rig.seconds(0.5);
	assert_eq!(end, rig.joints(), "asking again changes nothing");

	rig.character_mut().play(Cue::new("wave").again().over(0.1));
	rig.seconds(0.2);
	assert!(!rig.character().is_finished());
	assert!(furthest(&end, &rig.joints()) > 0.05);
}

#[test]
fn half_the_speed_takes_half_the_steps() {
	let phase_after = |drive: Drive| {
		let mut rig = Rig::adult("walk", drive);
		// One step tells it where it is, and the next how it moves.
		rig.steps(1);
		let start = rig.character().phase();
		rig.seconds(0.5);
		(rig.character().phase() - start).rem_euclid(1.0)
	};
	let full = phase_after(|_, place| place.translation.z += WALK_SPEED * STEP);
	let half = phase_after(|_, place| place.translation.z += WALK_SPEED * STEP / 2.0);
	let none = phase_after(still);
	let back = phase_after(|_, place| place.translation.z -= WALK_SPEED * STEP / 2.0);
	assert!((full - 0.5).abs() < 0.01, "{full}");
	assert!((half - 0.25).abs() < 0.01, "{half}");
	assert_eq!(none, 0.0);
	assert!((back - 0.75).abs() < 0.01, "{back}");
}

/// The furthest either ankle strays, in metres, from where it is half way
/// through its stance, over the walking cycles of `seconds`.
fn slide(rig: &mut Rig, seconds: f32) -> f32 {
	let mut slide: f32 = 0.0;
	let mut landed = [None, None];

	for _ in 0..(seconds / STEP) as usize {
		rig.steps(1);
		let phase = rig.character().phase();

		for (foot, (name, start)) in [("foot_l", 0.0), ("foot_r", 0.5)].into_iter().enumerate() {
			let phase = (phase - start).rem_euclid(1.0);
			// The clip has thirty poses a second, and mixing two of them moves
			// a foot that lands or leaves between them.
			let planted = (0.05..STANCE - 0.05).contains(&phase);
			let at = rig.bone(name);

			match (planted, landed[foot]) {
				(true, None) => landed[foot] = Some(at),
				(true, Some(landed)) => slide = slide.max(at.distance(landed)),
				(false, _) => landed[foot] = None,
			}
		}
	}

	slide
}

#[test]
fn feet_stay_put_at_any_pace_and_on_a_curve() {
	let mut straight = Rig::adult("walk", follow_motion);
	let own_pace = slide(&mut straight, 3.0);
	assert!((straight.place().translation.z - 3.0 * WALK_SPEED).abs() < 0.05);
	assert!(own_pace < 0.004, "{own_pace}");

	let mut slow = Rig::adult("walk", |_, place| {
		place.translation.z += WALK_SPEED * STEP * 0.6;
	});
	let slow = slide(&mut slow, 3.0);
	assert!(slow < 0.004, "{slow}");
}

#[test]
fn a_child_walks_with_an_adults_motion_at_its_own_size() {
	let child = body(0.6);
	let character = Character::new(&child, &motions()).playing("walk");
	assert!((child.leg_length() - 0.6 * 0.84).abs() < 1.0e-4);
	let mut rig = Rig::new(character, follow_motion);
	let slide = slide(&mut rig, 3.0);
	assert!(slide < 0.004, "{slide}");
	let walked = rig.place().translation.z;
	assert!((walked - 3.0 * 0.6 * WALK_SPEED).abs() < 0.05, "{walked}");
}

#[test]
fn the_hips_stay_over_the_character_through_a_walk() {
	let mut rig = Rig::adult("walk", follow_motion);

	for _ in 0..60 {
		rig.steps(1);
		let hips = rig.character().bone("pelvis").unwrap().translation;
		assert!(hips.x.abs() < 0.01 && hips.z.abs() < 0.02, "{hips}");
		assert!((0.78..0.82).contains(&hips.y), "{hips}");
	}
}

#[test]
fn a_clip_that_walks_on_the_spot_is_told_what_it_covers() {
	let adult = body(1.0);
	let motions = Motions::new()
		.with(&adult, &Motion::new("stand").covers(3.0))
		.unwrap();
	let character = Character::new(&adult, &Arc::new(motions)).playing("stand");
	let travel = character.stride(0.5).travel;
	assert!((travel - Vec3::Z * 0.75).length() < 1.0e-3, "{travel}");

	let mut rig = Rig::new(character, |_, place| place.translation.z += 0.75 * STEP);
	rig.steps(1);
	let start = rig.character().phase();
	rig.seconds(1.0);
	let went = rig.character().phase() - start;
	assert!(
		(went - 0.25).abs() < 0.01,
		"half the pace takes twice as long: {went}"
	);
}

#[test]
fn a_cut_ends_a_change_that_is_under_way() {
	let mut rig = Rig::adult("walk", still);
	rig.character_mut().play(Cue::new("wave").over(2.0));
	rig.seconds(0.2);
	rig.character_mut().play(Cue::new("stand").over(0.0));
	rig.steps(1);

	let mut fresh = Rig::adult("stand", still);
	fresh.steps(1);
	assert!(furthest(&rig.joints(), &fresh.joints()) < 1.0e-5);
}

#[test]
fn a_turn_on_the_spot_turns_the_character_when_it_is_followed() {
	let mut rig = Rig::adult("turn", follow_motion);
	rig.seconds(1.2);
	let ahead = rig.place().rotation * Vec3::Z;
	assert!(ahead.distance(Vec3::X) < 0.02, "{ahead}");
	// The pose has given the turn away: the hips face as the character does.
	let hips = rig.character().bone("pelvis").unwrap().rotation * Vec3::Z;
	assert!(hips.distance(Vec3::Z) < 0.02, "{hips}");
}

#[test]
fn a_character_can_start_turned_and_scaled() {
	let place = Transform3d {
		translation: Vec3::new(3.0, 0.0, -2.0),
		rotation: Quat::from_rotation_y(FRAC_PI_2),
		scale: Vec3::splat(2.0),
	};
	let mut rig = Rig::adult("walk", follow_motion);
	*rig.app
		.world_mut()
		.get_component_mut::<Transform3d>(rig.entity)
		.unwrap() = place;
	let slide = slide(&mut rig, 2.0);
	let walked = rig.place().translation - place.translation;
	assert!(
		walked.distance(Vec3::X * 4.0 * WALK_SPEED) < 0.1,
		"{walked}"
	);
	assert!(slide < 0.008, "{slide}");
}

#[test]
fn a_character_walks_when_what_carries_it_moves() {
	let mut free = Rig::adult("walk", |_, place| place.translation.z += WALK_SPEED * STEP);
	free.steps(20);

	// As a controller does: its middle is above the ground, and it is turned.
	let mut passenger = Rig::adult("walk", still);
	let turn = Quat::from_rotation_y(2.0);
	let world = passenger.app.world_mut();
	let carrier = world.spawn((
		Transform3d {
			translation: Vec3::Y * 0.9,
			rotation: turn,
			scale: Vec3::ONE,
		},
		Carrier,
	));
	assert!(set_parent(world, passenger.entity, carrier));
	world
		.get_component_mut::<Transform3d>(passenger.entity)
		.unwrap()
		.translation
		.y = -0.9;
	passenger
		.app
		.add_fn(Stage::FixedUpdate, "carry", move |world: &mut World| {
			world.for_each::<(&mut Transform3d, &Carrier)>(|(place, _)| {
				place.translation += turn * Vec3::Z * (WALK_SPEED * STEP);
			});
		});
	passenger.steps(20);
	let (free, passenger) = (free.character().phase(), passenger.character().phase());
	assert!(
		free > 0.3 && (free - passenger).abs() < 1.0e-3,
		"{free} {passenger}"
	);
}

#[test]
fn a_teleport_takes_no_steps() {
	let mut rig = Rig::adult("walk", follow_motion);
	rig.seconds(0.5);
	let before = rig.character().phase();
	rig.app
		.world_mut()
		.get_component_mut::<Transform3d>(rig.entity)
		.unwrap()
		.translation
		.z += 50.0;
	rig.steps(1);
	let moved = (rig.character().phase() - before).rem_euclid(1.0);
	assert!((moved - STEP / WALK_CYCLE).abs() < 0.002, "{moved}");
}

/// A small generator with a fixed seed, so that a failure repeats.
struct Dice(u64);

impl Dice {
	fn roll(&mut self) -> f32 {
		self.0 = self
			.0
			.wrapping_mul(6_364_136_223_846_793_005)
			.wrapping_add(1);
		(self.0 >> 40) as f32 / (1_u64 << 24) as f32
	}
}

/// How suddenly joints move, in metres a step, in the character's own space.
#[derive(Debug, Default)]
struct Suddenness {
	/// The furthest a joint moved in one step.
	moved: f32,
	/// The furthest a joint was from where its last movement was taking it.
	swerved: f32,
	/// The same, only in the first step of each change.
	at_changes: f32,
}

/// Starts and stops the walk at fifty random moments, some in the middle of
/// the change before. With no fade it cuts; without `mashing` it only walks.
fn mash(fade: f32, mashing: bool) -> Suddenness {
	let mut rig = Rig::adult(if mashing { "stand" } else { "walk" }, follow_motion);
	let mut dice = Dice(7);
	let own = |rig: &Rig| -> Vec<Vec3> {
		JOINTS
			.iter()
			.map(|name| rig.character().bone(name).unwrap().translation)
			.collect()
	};
	rig.steps(2);
	let mut last = own(&rig);
	rig.steps(1);
	let mut now = own(&rig);
	let mut most = Suddenness::default();

	for press in 0..50 {
		if mashing {
			let motion = if press % 2 == 0 { "walk" } else { "stand" };
			rig.character_mut().play(Cue::new(motion).over(fade));
		}

		for step in 0..=(dice.roll() * 40.0) as usize {
			rig.steps(1);
			let next = own(&rig);
			let expected: Vec<Vec3> = last.iter().zip(&now).map(|(a, b)| *b * 2.0 - *a).collect();
			let swerved = furthest(&next, &expected);
			most.moved = most.moved.max(furthest(&next, &now));
			most.swerved = most.swerved.max(swerved);

			if step == 0 {
				most.at_changes = most.at_changes.max(swerved);
			}

			last = std::mem::replace(&mut now, next);
		}
	}

	most
}

#[test]
fn changing_motion_fifty_times_at_random_never_jumps() {
	let walk = mash(0.0, false);
	let cut = mash(0.0, true);
	let faded = mash(0.25, true);
	println!("walk {walk:?}\ncut {cut:?}\nfaded {faded:?}");
	assert!(
		cut.at_changes > 0.3,
		"the test finds the jump it looks for: {cut:?}"
	);
	assert!(
		faded.at_changes < walk.swerved * 1.5,
		"a change starts no more suddenly than a walk moves: {faded:?} against {walk:?}"
	);
	assert!(
		faded.swerved < cut.swerved / 6.0,
		"{faded:?} against {cut:?}"
	);
}

#[test]
fn the_same_start_gives_the_same_poses() {
	let run = || {
		let mut rig = Rig::adult("stand", follow_motion);
		let mut poses = Vec::new();

		for motion in ["walk", "wave", "walk", "stand"] {
			rig.character_mut().play(motion);
			rig.steps(11);
			poses.extend(
				rig.joints()
					.iter()
					.map(|at| at.to_array().map(f32::to_bits)),
			);
		}

		poses
	};
	assert_eq!(run(), run());
}

#[test]
fn a_name_there_is_no_motion_of_changes_nothing() {
	let mut rig = Rig::adult("stand", still);
	rig.character_mut().play("moonwalk");
	assert_eq!(rig.character().motion(), Some("stand"));
	assert_eq!(rig.character().bone("tail"), None);
}

#[test]
fn asking_for_what_plays_takes_back_a_change() {
	let mut rig = Rig::adult("walk", follow_motion);
	rig.seconds(0.3);
	let phase = rig.character().phase();
	rig.character_mut().play("stand");
	assert_eq!(rig.character().motion(), Some("stand"));
	rig.character_mut().play(Cue::new("walk").speed(1.5));
	assert_eq!(rig.character().motion(), Some("walk"));
	assert_eq!(rig.character().phase(), phase);
}

#[test]
fn says_what_a_model_lacks() {
	let model = figure::figure(1.0);
	let names = BodyNames {
		hips: "Hips".into(),
		..BodyNames::default()
	};
	let error = Body::with_names(&model, &names).unwrap_err().to_string();
	assert!(
		error.contains("\"Hips\"") && error.contains("pelvis"),
		"{error}"
	);

	let body = Body::new(&model).unwrap();
	let refused = |motion: Motion| Motions::new().with(&body, &motion).unwrap_err().to_string();
	assert!(refused(Motion::new("run")).contains("no clip named \"run\""));

	for (start, end) in [(-1.0, 1.0), (1.0, 1.0), (4.0, 5.0), (f32::NAN, 1.0)] {
		let error = refused(Motion::new("walk").between(start, end));
		assert!(error.contains("which is 3 s long"), "{error}");
	}
}

#[test]
fn a_model_without_legs_by_those_names_still_moves() {
	let model = figure::figure(1.0);
	let mut names = BodyNames::default();
	names.legs[1].toes = "toe_r".into();
	let body = Arc::new(Body::with_names(&model, &names).unwrap());
	assert!((body.leg_length() - 0.92).abs() < 1.0e-4);
	let motions = Arc::new(Motions::from_model(&body).unwrap());
	assert_eq!(
		motions.names().collect::<Vec<_>>(),
		["stand", "walk", "wave", "turn"]
	);
	assert!((motions.duration("walk").unwrap() - 3.0).abs() < 1.0e-4);
	let mut rig = Rig::new(
		Character::new(&body, &motions).playing("walk"),
		follow_motion,
	);
	rig.seconds(1.0);
	assert!((rig.place().translation.z - WALK_SPEED).abs() < 0.05);
}
