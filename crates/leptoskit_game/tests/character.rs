//! Characters: motions by name, changes that do not jump, and steps that
//! follow the simulation. The figure is made in code; see `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;
#[path = "support/rig.rs"]
mod rig;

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
use leptoskit_game::Cue;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Stage;
use leptoskit_game::Transform3d;
use leptoskit_game::World;
use leptoskit_game::set_parent;
use rig::JOINTS;
use rig::Rig;
use rig::STEP;
use rig::follow_motion;
use rig::still;

/// Marks the entity that carries a character.
struct Carrier;

fn body(size: f32) -> Arc<Body> {
	Arc::new(Body::new(&figure::figure(size)).unwrap())
}

fn adult(
	cue: impl Into<Cue>,
	drive: impl Fn(&mut Character, &mut Transform3d) + Send + Sync + 'static,
) -> Rig {
	let mut character = Character::new(&body(1.0), &motions()).playing(cue);
	// What it does by itself is not what these tests are about.
	character.set_idle_motion(0.0);
	Rig::new(character, drive)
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

fn furthest(from: &[Vec3], to: &[Vec3]) -> f32 {
	from.iter()
		.zip(to)
		.map(|(from, to)| from.distance(*to))
		.fold(0.0, f32::max)
}

#[test]
fn plays_a_motion_by_its_name_and_loops_it() {
	let mut rig = adult("stand", still);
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
	let mut from_the_start = adult("stand", still);
	from_the_start.seconds(0.6);
	let half_way = adult(Cue::new("stand").from(0.3), still);
	assert!((half_way.character().phase() - 0.3).abs() < 1.0e-6);
	assert!(furthest(&from_the_start.joints(), &half_way.joints()) < 1.0e-3);

	let mut twice = adult(Cue::new("stand").speed(2.0), still);
	twice.seconds(0.3);
	assert!(furthest(&from_the_start.joints(), &twice.joints()) < 1.0e-3);
}

#[test]
fn a_motion_that_plays_once_holds_its_end() {
	let mut rig = adult("wave", still);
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
	let phase_after = |drive: fn(&mut Character, &mut Transform3d)| {
		let mut rig = adult("walk", drive);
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
	let mut straight = adult("walk", follow_motion);
	let own_pace = slide(&mut straight, 3.0);
	assert!((straight.place().translation.z - 3.0 * WALK_SPEED).abs() < 0.05);
	assert!(own_pace < 0.004, "{own_pace}");

	let mut slow = adult("walk", |_, place| {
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
	let mut rig = adult("walk", follow_motion);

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
	let mut rig = adult("walk", still);
	rig.character_mut().play(Cue::new("wave").over(2.0));
	rig.seconds(0.2);
	rig.character_mut().play(Cue::new("stand").over(0.0));
	rig.steps(1);

	let mut fresh = adult("stand", still);
	fresh.steps(1);
	assert!(furthest(&rig.joints(), &fresh.joints()) < 1.0e-5);
}

#[test]
fn a_turn_on_the_spot_turns_the_character_when_it_is_followed() {
	let mut rig = adult("turn", follow_motion);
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
	let mut rig = adult("walk", follow_motion);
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
	let mut free = adult("walk", |_, place| place.translation.z += WALK_SPEED * STEP);
	free.steps(20);

	// As a controller does: its middle is above the ground, and it is turned.
	let mut passenger = adult("walk", still);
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

/// A file may rest in any pose, and this one was saved while the figure sat bent
/// over its lap.
#[test]
fn a_model_saved_sitting_moves_like_one_saved_upright() {
	let models = [figure::labelled(1.0), figure::sitting()];
	let bodies = models.map(|model| Arc::new(Body::new(&model).unwrap()));
	assert_eq!(bodies[0].leg_length(), bodies[1].leg_length());
	let names: Vec<String> = bodies[0].bone_names().map(str::to_owned).collect();
	let add = |body: &Arc<Body>| {
		let motions = ["amble", "roll", "dance"].map(Motion::new);
		let motions = motions.iter().fold(Motions::new(), |motions, motion| {
			motions.with(body, motion).unwrap()
		});
		Arc::new(motions)
	};

	// Its own motions, and those of the other.
	for source in [1, 0] {
		let mut rigs = [0, 1].map(|index| {
			let motions = add(&bodies[index * source]);
			let character = Character::new(&bodies[index], &motions).seed(3);
			Rig::new(character.playing("amble"), follow_motion)
		});

		for motion in ["amble", "roll", "dance"] {
			for rig in &mut rigs {
				rig.character_mut().play(motion);
			}

			for step in 0..120 {
				let [upright, sitting] = &mut rigs;
				upright.steps(1);
				sitting.steps(1);

				// How far a foot slides is measured under its sole.
				let slides = [&*upright, &*sitting].map(|rig| {
					let feet = rig.character().feet().unwrap();
					feet.map(|foot| foot.slide)
				});
				let apart = [0, 1].map(|foot| (slides[0][foot] - slides[1][foot]).abs());
				assert!(apart[0].max(apart[1]) < 1.0e-4, "{slides:?} in step {step}");

				for bone in &names {
					let away = upright.bone(bone).distance(sitting.bone(bone));
					let turned = upright.turn(bone).angle_between(sitting.turn(bone));
					assert!(
						away < 1.0e-3 && turned < 5.0e-3,
						"{bone} is {away} m and {turned} off in step {step} of {motion}"
					);
				}
			}
		}
	}
}

/// Things in the same file, such as what someone holds, stay where they are.
#[test]
fn a_clip_that_leaves_the_hips_alone_stays_where_the_file_has_it() {
	let model = figure::sitting();
	let body = Arc::new(Body::new(&model).unwrap());
	let motions = ["carve", "swivel"].map(Motion::new);
	let motions = motions.iter().fold(Motions::new(), |motions, motion| {
		motions.with(&body, motion).unwrap()
	});
	let mut character = Character::new(&body, &Arc::new(motions));
	character.set_idle_motion(0.0);
	let mut rig = Rig::new(character, still);
	let saved = rig.joints();
	assert!((saved[0] - Vec3::new(0.05, 0.52, -0.1)).length() < 0.01);
	rig.character_mut().play("carve");
	rig.seconds(1.5);
	let away = furthest(&saved, &rig.joints());
	assert!(away < 1.0e-3, "{away} m");

	// One that turns them does not, and faces ahead like any other.
	rig.character_mut().play("swivel");
	rig.seconds(1.0);
	assert!((rig.turn("pelvis") * Vec3::Z).x.abs() < 1.0e-3);
}

#[test]
fn an_anchored_motion_keeps_its_place_in_the_file() {
	let hips = |motion: Motion| {
		let body = body(1.0);
		let motions = Motions::new().with(&body, &motion).unwrap();
		let mut character = Character::new(&body, &Arc::new(motions)).playing("dance");
		character.set_idle_motion(0.0);
		let mut rig = Rig::new(character, still);
		rig.seconds(0.15);
		let ahead = rig.turn("pelvis") * Vec3::Z;
		(rig.bone("pelvis").x, ahead.x.atan2(ahead.z))
	};
	// The figure is to its left there, and turned that way.
	let part = Motion::new("dance").between(0.1, 0.4);
	let (aside, turned) = hips(part.clone().anchored());
	assert!((aside - 0.1).abs() < 0.01 && (turned - 0.2).abs() < 0.02);
	let (aside, turned) = hips(part);
	assert!(aside.abs() < 0.03 && turned.abs() < 0.06);
}

#[test]
fn a_teleport_takes_no_steps() {
	let mut rig = adult("walk", follow_motion);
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
	let mut rig = adult(if mashing { "stand" } else { "walk" }, follow_motion);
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
		let mut rig = adult("stand", follow_motion);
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
	let mut rig = adult("stand", still);
	rig.character_mut().play("moonwalk");
	assert_eq!(rig.character().motion(), Some("stand"));
	assert_eq!(rig.character().bone("tail"), None);
}

#[test]
fn asking_for_what_plays_takes_back_a_change() {
	let mut rig = adult("walk", follow_motion);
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
		[
			"stand", "walk", "amble", "wave", "turn", "roll", "talk", "sit", "dance"
		]
	);
	assert!((motions.duration("walk").unwrap() - 3.0).abs() < 1.0e-4);

	let mut rig = Rig::new(
		Character::new(&body, &motions).playing("walk"),
		follow_motion,
	);
	rig.seconds(1.0);
	assert!((rig.place().translation.z - WALK_SPEED).abs() < 0.05);
}
