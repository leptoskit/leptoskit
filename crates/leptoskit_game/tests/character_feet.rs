//! Feet: they stay where they come down, on the ground there is, and the body
//! goes along. The figure is made in code; see `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;
#[path = "support/rig.rs"]
mod rig;

use std::sync::Arc;

use figure::DRIFT;
use figure::HEEL_STANCE;
use figure::HEEL_UP;
use figure::ROLLED;
use figure::STANCE;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ClipLabel;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_game::Body;
use leptoskit_game::BodyNames;
use leptoskit_game::Character;
use leptoskit_game::CharacterController;
use leptoskit_game::Collider;
use leptoskit_game::ColliderShape;
use leptoskit_game::Cue;
use leptoskit_game::Entity;
use leptoskit_game::MeshCollider;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Stage;
use leptoskit_game::Transform3d;
use leptoskit_game::TriangleMesh;
use leptoskit_game::TwistNames;
use leptoskit_game::World;
use leptoskit_game::move_character;
use leptoskit_game::set_parent;
use rig::JOINTS;
use rig::Rig;
use rig::STEP;
use rig::follow_motion;
use rig::still;

/// The back of the heel and the ball of the foot on the figure's sole, from
/// the bones that carry them.
const HEEL: Vec3 = Vec3::new(0.0, -0.06, -0.06);
const BALL: Vec3 = Vec3::new(0.0, -0.01, 0.0);
/// The front of the toes, from the same bone as the ball.
const TIP: Vec3 = Vec3::new(0.0, -0.01, 0.06);
/// The names of a foot and its toes, and when in a cycle it comes down.
const FEET: [(&str, &str, f32); 2] = [("foot_l", "ball_l", 0.0), ("foot_r", "ball_r", 0.5)];

/// The hip, the knee, and the ankle of each leg.
const LEGS: [[&str; 3]; 2] = [
	["thigh_l", "calf_l", "foot_l"],
	["thigh_r", "calf_r", "foot_r"],
];

fn body(size: f32) -> Arc<Body> {
	Arc::new(Body::new(&figure::labelled(size)).unwrap())
}

fn motions() -> Arc<Motions> {
	let adult = body(1.0);
	let motions = [
		Motion::new("stand"),
		Motion::new("walk").between(1.0, 2.0),
		Motion::new("amble").between(1.0, 2.0),
		Motion::new("roll"),
	];

	Arc::new(motions.into_iter().fold(Motions::new(), |motions, motion| {
		motions.with(&adult, &motion).unwrap()
	}))
}

fn adult(motion: &'static str) -> Character {
	Character::new(&body(1.0), &motions()).playing(motion)
}

/// Ground that rises by `grade` for each metre along `Z`, and by `rise` at
/// `EDGE`.
#[derive(Clone, Copy, Debug, Default)]
struct Ground {
	grade: f32,
	rise: f32,
}

/// Where a step in the ground is.
const EDGE: f32 = 1.6;

impl Ground {
	fn height(self, at: Vec3) -> f32 {
		at.z * self.grade + if at.z >= EDGE { self.rise } else { 0.0 }
	}

	fn normal(self) -> Vec3 {
		Vec3::new(0.0, 1.0, -self.grade).normalize()
	}

	fn build(self, world: &mut World) {
		let turn = Quat::from_rotation_x(-self.grade.atan());
		let mut block = |from: f32, to: f32, rise: f32| {
			let half = Vec3::new(20.0, 0.5, (to - from) / 2.0 * self.grade.hypot(1.0));
			let middle = f32::midpoint(from, to);
			let top = Vec3::new(0.0, middle * self.grade + rise, middle);
			let mut place = Transform3d::from_translation(top - turn * (Vec3::Y * 0.5));
			place.rotation = turn;
			world.spawn((place, Collider::cuboid(half)));
		};

		if self.rise == 0.0 {
			block(-20.0, 20.0, 0.0);
		} else {
			block(-20.0, if self.rise > 0.0 { 20.0 } else { EDGE }, 0.0);
			block(EDGE, 20.0, self.rise);
		}
	}
}

/// A character that walks at its motion's own pace over `ground`, its height
/// set at once as a controller sets it.
fn walker(character: Character, ground: Ground) -> Rig {
	let mut rig = Rig::new(character, move |character, place| {
		follow_motion(character, place);
		place.translation.y = ground.height(place.translation);
	});
	ground.build(rig.app.world_mut());
	rig
}

/// What a walk came to, in metres.
#[derive(Debug, Default)]
struct Walk {
	/// How far a part of the sole moved over the ground while it stood.
	slid: f32,
	/// How far a sole that stood was over the ground.
	over: f32,
	/// How far a sole was under it at any time.
	under: f32,
	/// How far a joint was from where its last movement was taking it.
	swerved: f32,
	/// The least and the most a knee was bent, in radians.
	knees: (f32, f32),
}

impl Walk {
	/// Notes where a part of a sole is, which came down at `landed`.
	fn look_at(&mut self, at: Vec3, ground: Ground, stands: bool, landed: &mut Option<Vec3>) {
		let over = at.y - ground.height(at);
		self.under = self.under.max(-over);

		if !stands {
			*landed = None;
			return;
		}

		let landed = *landed.get_or_insert(at);
		self.over = self.over.max(over);
		self.slid = self.slid.max((at - landed).with_y(0.0).length());
	}
}

/// Walks for `seconds` and looks at every step, from the skeleton alone.
/// `heels` is the share of a cycle a heel stands for.
fn watch(rig: &mut Rig, ground: Ground, seconds: f32, heels: f32) -> Walk {
	let mut walk = Walk {
		knees: (f32::INFINITY, 0.0),
		..Walk::default()
	};
	let mut landed = [[None; 2]; 2];
	// It starts in the middle of a step.
	rig.steps(20);
	let mut joints = [rig.joints(), rig.joints()];

	for step in 0..(seconds / STEP) as usize {
		rig.steps(1);
		let phase = rig.character().phase();

		for ((foot, toes, start), landed) in FEET.into_iter().zip(&mut landed) {
			let phase = (phase - start).rem_euclid(1.0);
			let parts = [(foot, HEEL, heels), (toes, BALL, STANCE)];

			for ((bone, point, stance), landed) in parts.into_iter().zip(landed) {
				// The clip has thirty poses a second, so the first and the last
				// moment of a stance are not exact.
				let stands = (0.08..stance - 0.04).contains(&phase);
				walk.look_at(rig.on_bone(bone, point), ground, stands, landed);
			}

			if (0.08..STANCE - 0.04).contains(&phase) {
				let tip = rig.on_bone(toes, TIP);
				walk.under = walk.under.max(ground.height(tip) - tip.y);
			}
		}

		for leg in LEGS {
			let bend = knee(rig, leg);
			walk.knees = (walk.knees.0.min(bend), walk.knees.1.max(bend));
		}

		let now = rig.joints();

		if step > 1 {
			walk.swerved = walk.swerved.max(swerve(&joints, &now));
		}

		joints = [std::mem::take(&mut joints[1]), now];
	}

	walk
}

/// How far a knee is bent, in radians, less than nothing when it is bent the
/// wrong way.
fn knee(rig: &Rig, [thigh, calf, foot]: [&str; 3]) -> f32 {
	let [hip, knee, ankle] = [thigh, calf, foot].map(|bone| rig.bone(bone));
	let (down, on) = (knee - hip, ankle - knee);
	let ahead = rig.place().rotation * Vec3::X;
	down.angle_between(on) * down.cross(on).dot(ahead).signum()
}

#[test]
fn finds_when_the_feet_of_a_clip_stand() {
	let body = Body::new(&figure::figure(1.0)).unwrap();

	for (clip, heels) in [("walk", STANCE), ("amble", HEEL_STANCE)] {
		let found = body.find_contacts(clip).unwrap();
		let known = figure::contacts(heels);
		assert_eq!(found.len(), known.len(), "{clip}: {found:?}");

		for label in &known {
			let near = |found: &&ClipLabel| {
				found.name == label.name
					&& (found.start - label.start).abs() < 0.05
					&& (found.end - label.end).abs() < 0.07
			};
			assert!(
				found.iter().any(|found| near(&found)),
				"{clip}: {label:?} in {found:?}"
			);
		}
	}

	assert!(body.find_contacts("run").is_err());
}

#[test]
fn a_foot_that_stands_does_not_slide() {
	let ground = Ground::default();
	let mut loose = walker(adult("amble").hold_feet(false), ground);
	let loose = watch(&mut loose, ground, 3.0, HEEL_STANCE);
	assert!(loose.slid > DRIFT * 0.6, "the clip slides: {loose:?}");
	assert!(loose.under > 0.02, "and its toes go under: {loose:?}");

	let mut held = walker(adult("amble"), ground);
	let held = watch(&mut held, ground, 3.0, HEEL_STANCE);
	assert!(held.slid < 0.002, "{held:?}");
	assert!(held.under < 0.003 && held.over < 0.004, "{held:?}");
	assert!(
		held.swerved < loose.swerved * 1.5,
		"{held:?} against {loose:?}"
	);
}

#[test]
fn a_walk_that_needs_no_help_is_left_as_it_is() {
	let ground = Ground::default();
	let run = |hold| {
		let mut rig = walker(adult("walk").hold_feet(hold), ground);
		let mut joints = Vec::new();

		for _ in 0..120 {
			rig.steps(1);
			joints.extend(rig.joints());
		}

		joints
	};
	let far = run(true)
		.iter()
		.zip(run(false))
		.map(|(held, loose)| held.distance(loose))
		.fold(0.0, f32::max);
	assert!(far < 0.03, "{far}");
}

#[test]
fn feet_follow_a_slope_and_lie_flat_on_it() {
	for grade in [0.27, 0.07, -0.27] {
		let ground = Ground {
			grade,
			..Ground::default()
		};
		let mut rig = walker(adult("walk"), ground);
		let walk = watch(&mut rig, ground, 3.0, STANCE);
		assert!(walk.slid < 0.003, "{grade}: {walk:?}");
		assert!(walk.under < 0.004 && walk.over < 0.004, "{grade}: {walk:?}");
		assert!(walk.knees.0 > 0.0, "{grade}: {walk:?}");
		assert!(walk.swerved < own_swerve() * 1.6, "{grade}: {walk:?}");

		while rig.character().phase() < 0.25 || rig.character().phase() > 0.35 {
			rig.steps(1);
		}

		let up = rig.turn("foot_l") * Vec3::Y;
		assert!(up.angle_between(ground.normal()) < 0.02, "{grade}: {up}");
		assert!(up.z * grade < 0.0, "it tilts the right way: {up}");
	}
}

#[test]
fn feet_and_body_go_over_a_step() {
	for rise in [0.18, -0.18] {
		let ground = Ground { grade: 0.0, rise };
		let mut rig = walker(adult("walk"), ground);
		let before = rig.bone("pelvis").y;
		let walk = watch(&mut rig, ground, 4.0, STANCE);
		assert!(
			rig.place().translation.z > EDGE + 1.0,
			"it gets past the step"
		);
		assert!(walk.slid < 0.002, "{rise}: {walk:?}");
		assert!(walk.swerved < own_swerve() * 1.5, "{rise}: {walk:?}");
		assert!(walk.under < 0.005, "no foot is in the step: {walk:?}");

		assert!(walk.knees.0 > 0.0, "{rise}: {walk:?}");
		let climbed = rig.bone("pelvis").y - before;
		assert!((climbed - rise).abs() < 0.03, "{rise}: {climbed}");
	}
}

#[test]
fn hips_come_down_when_a_leg_does_not_reach() {
	let mut rig = Rig::new(adult("stand"), still);
	let place = |x: f32, top: f32| Transform3d::from_xyz(x, top - 0.5, 0.0);
	let half = Vec3::new(0.5, 0.5, 2.0);
	let world = rig.app.world_mut();
	world.spawn((place(-0.5, 0.0), Collider::cuboid(half)));
	world.spawn((place(0.5, -0.2), Collider::cuboid(half)));
	rig.seconds(1.5);

	let [left, right] = [("foot_l"), ("foot_r")].map(|foot| rig.on_bone(foot, HEEL).y);
	assert!(
		(left + 0.2).abs() < 0.004 && right.abs() < 0.004,
		"{left} {right}"
	);
	let hips = rig.bone("pelvis").y;
	assert!((0.65..0.82).contains(&hips), "{hips}");
	let bends = LEGS.map(|leg| knee(&rig, leg));
	assert!(bends[0] > 0.1 && bends[1] > bends[0] + 0.5, "{bends:?}");
}

#[test]
fn toes_stay_down_while_the_heel_comes_up() {
	let ground = Ground::default();
	let mut rig = walker(adult("amble"), ground);
	rig.seconds(1.0);

	while (rig.character().phase() - (STANCE - 0.03)).abs() > 0.01 {
		rig.steps(1);
	}

	let heel = rig.turn("foot_l") * Vec3::Y;
	let toes = rig.turn("ball_l") * Vec3::Y;
	assert!(heel.angle_between(Vec3::Y) > HEEL_UP * 0.6, "{heel}");
	assert!(toes.angle_between(Vec3::Y) < 0.02, "{toes}");
}

#[test]
fn says_how_each_foot_stands() {
	let mut rig = walker(adult("amble"), Ground::default());
	rig.seconds(2.3);
	let [left, right] = rig.character().feet().unwrap();
	assert!(left.planted && !right.planted, "{left:?} {right:?}");
	assert!(
		left.slide < 0.001 && right.slide < 0.001,
		"{left:?} {right:?}"
	);

	let mut rig = walker(adult("amble").hold_feet(false), Ground::default());
	rig.seconds(2.55);
	let [left, _] = rig.character().feet().unwrap();
	assert!(!left.planted);
	let expected = DRIFT * 0.55 / STANCE;
	assert!(
		(left.slide - expected).abs() < 0.012,
		"{left:?} for {expected}"
	);

	let mut names = BodyNames::default();
	names.legs[0].toes = "toe_l".into();
	let legless = Arc::new(Body::with_names(&figure::labelled(1.0), &names).unwrap());
	assert_eq!(Character::new(&legless, &motions()).feet(), None);
	assert!(legless.find_contacts("walk").is_err());
}

#[test]
fn clips_without_labels_leave_the_feet_alone() {
	let body = Arc::new(Body::new(&figure::figure(1.0)).unwrap());
	let motions = Motions::new()
		.with(&body, &Motion::new("amble").between(1.0, 2.0))
		.unwrap();
	let ground = Ground::default();
	let character = Character::new(&body, &Arc::new(motions)).playing("amble");
	let mut rig = walker(character, ground);
	let walk = watch(&mut rig, ground, 2.0, HEEL_STANCE);
	assert!(walk.slid > DRIFT * 0.6, "{walk:?}");
	assert!(
		rig.character()
			.feet()
			.unwrap()
			.iter()
			.all(|foot| !foot.planted)
	);
}

/// A leg is measured on the model and scaled with its entity. Both have to
/// count, or one of these two stands beside the ground.
#[test]
fn a_child_and_a_scaled_character_stand_as_firmly() {
	let ground = Ground {
		grade: 0.15,
		..Ground::default()
	};

	for (size, scale) in [(0.6, 1.0), (1.0, 0.6)] {
		let character = Character::new(&body(size), &motions()).playing("walk");
		let mut rig = walker(character, ground);
		let world = rig.app.world_mut();
		let place = world.get_component_mut::<Transform3d>(rig.entity).unwrap();
		place.scale = Vec3::splat(scale);
		let mut slid: f32 = 0.0;
		rig.seconds(0.5);

		for _ in 0..150 {
			rig.steps(1);

			for (foot, footing) in FEET.iter().zip(rig.character().feet().unwrap()) {
				slid = slid.max(footing.slide);
				let heel = rig.on_bone(foot.0, HEEL * size);
				let over = (heel.y - ground.height(heel)).abs();
				assert!(!footing.planted || over < 0.02, "{size} {scale}: {over}");
			}
		}

		assert!(slid < 0.003, "{size} {scale}: {slid}");
	}
}

/// Marks the entity that carries a character.
struct Carrier;

/// A character that hangs from a controller, which gameplay moves through the
/// simulation's own ground.
fn controlled(ground: Ground) -> (Rig, Entity) {
	let mut rig = Rig::new(adult("walk"), still);
	let world = rig.app.world_mut();
	ground.build(world);
	let controller = CharacterController::default();
	let middle = controller.radius + controller.half_height;
	let carrier = world.spawn((
		Transform3d::from_xyz(0.0, middle, 0.0),
		controller,
		Collider::capsule(controller.radius, controller.half_height),
		Carrier,
	));
	assert!(set_parent(world, rig.entity, carrier));
	let place = world.get_component_mut::<Transform3d>(rig.entity).unwrap();

	place.translation.y = -middle;
	rig.app
		.add_fn(Stage::FixedUpdate, "control", move |world: &mut World| {
			let stride = figure::WALK_SPEED * STEP;
			move_character(world, carrier, Vec3::new(0.0, -0.01, stride));
		});

	(rig, carrier)
}

/// How suddenly the walk moves a joint by itself.
fn own_swerve() -> f32 {
	let ground = Ground::default();
	let mut rig = walker(adult("walk").hold_feet(false), ground);
	watch(&mut rig, ground, 2.0, STANCE).swerved
}

#[test]
fn feet_hold_under_a_controller_that_climbs() {
	for ground in [
		Ground {
			grade: 0.2,
			rise: 0.0,
		},
		Ground {
			grade: -0.2,
			rise: 0.0,
		},
		Ground {
			grade: 0.0,
			rise: 0.08,
		},
		Ground {
			grade: 0.0,
			rise: -0.08,
		},
	] {
		let (mut rig, carrier) = controlled(ground);
		rig.steps(10);
		let mut slid: f32 = 0.0;
		let mut held = 0;

		for _ in 0..200 {
			rig.steps(1);
			let feet = rig.character().feet().unwrap();
			slid = slid.max(feet[0].slide).max(feet[1].slide);
			held += feet.iter().filter(|foot| foot.planted).count();
		}

		let far = rig
			.app
			.world()
			.get_component::<Transform3d>(carrier)
			.unwrap();
		let far = far.translation;
		assert!(far.z > EDGE + 1.0, "{far}");
		assert!(slid < 0.004, "{}: {slid}", ground.grade);
		let share = held as f32 / 400.0;
		assert!((share - STANCE).abs() < 0.06, "{}: {share}", ground.grade);
	}
}

#[test]
fn a_character_in_the_air_keeps_its_motions_feet() {
	let mut rig = Rig::new(adult("stand"), still);
	Ground::default().build(rig.app.world_mut());
	rig.steps(30);
	assert!(rig.character().feet().unwrap()[0].planted);
	let own = rig.character().bone("foot_l").unwrap().translation;

	// As a jump would: up half a metre a step or so, and there it stays.
	for _ in 0..4 {
		let world = rig.app.world_mut();
		let place = world.get_component_mut::<Transform3d>(rig.entity).unwrap();
		place.translation.y += 0.4;
		rig.steps(1);
	}

	rig.seconds(1.0);
	assert!(
		rig.character()
			.feet()
			.unwrap()
			.iter()
			.all(|foot| !foot.planted)
	);
	let foot = rig.character().bone("foot_l").unwrap().translation;
	assert!(foot.distance(own) < 0.005, "{foot} from {own}");
}

#[test]
fn a_teleport_puts_both_feet_down_at_the_other_end() {
	let mut rig = Rig::new(adult("stand"), still);
	Ground::default().build(rig.app.world_mut());
	rig.steps(30);
	let before = rig.joints();
	let away = Vec3::new(5.0, 0.0, 3.0);
	let world = rig.app.world_mut();
	let place = world.get_component_mut::<Transform3d>(rig.entity).unwrap();
	place.translation = away;

	rig.steps(2);

	for ((joint, before), name) in rig.joints().iter().zip(before).zip(JOINTS) {
		assert!(joint.distance(before + away) < 0.01, "{name}: {joint}");
	}

	assert!(
		rig.character()
			.feet()
			.unwrap()
			.iter()
			.all(|foot| foot.planted)
	);
}

/// The body goes sideways without a motion that would, so the feet have to
/// catch up by themselves, and one of them carries the body meanwhile.
#[test]
fn someone_who_is_pushed_steps_back_under_themselves() {
	let mut rig = Rig::new(adult("stand"), |_, place| place.translation.x += 0.005);
	Ground::default().build(rig.app.world_mut());
	rig.steps(20);
	let mut planted = [Vec3::ZERO; 2];
	let mut steps = 0;
	let mut last = [true; 2];

	for _ in 0..240 {
		rig.steps(1);
		let feet = rig.character().feet().unwrap().map(|foot| foot.planted);
		assert!(feet[0] || feet[1], "one foot stands while the other steps");

		for (side, (foot, ..)) in FEET.into_iter().enumerate() {
			let at = rig.bone(foot);

			if feet[side] && last[side] && planted[side] != Vec3::ZERO {
				assert!(at.distance(planted[side]) < 0.002, "{foot} at {at}");
			}

			steps += usize::from(last[side] && !feet[side]);
			planted[side] = at;
			let under = rig.place().translation.x + if side == 0 { 0.1 } else { -0.1 };
			assert!((at.x - under).abs() < 0.25, "{foot} at {at}");
		}

		last = feet;
	}

	assert!((6..=16).contains(&steps), "{steps}");
}

#[test]
fn a_foot_that_lies_flat_does_not_turn_with_the_body() {
	let heels_down = 0.3;
	let body = Arc::new(Body::new(&figure::on_its_toes(heels_down)).unwrap());
	let motions = Motions::new().with(&body, &Motion::new("stand")).unwrap();
	let mut character = Character::new(&body, &Arc::new(motions)).playing("stand");
	// Only the turn may lift a heel here, not a shift of weight.
	character.set_idle_motion(0.0);
	let mut rig = Rig::new(character, |character, place| {
		if character.phase() > 0.25 {
			place.rotation *= Quat::from_rotation_y(0.01);
		}
	});
	Ground::default().build(rig.app.world_mut());
	rig.seconds(0.5);
	let before = FEET.map(|(foot, ..)| rig.on_bone(foot, HEEL));

	rig.steps(45);

	let turned = rig.place().rotation.to_axis_angle().1;
	assert!((0.4..0.5).contains(&turned), "{turned}");

	for ((foot, ..), before) in FEET.into_iter().zip(before) {
		let heel = rig.on_bone(foot, HEEL);
		assert!(heel.distance(before) < 0.001, "{foot}: {before} to {heel}");
	}
}

#[test]
fn only_ground_is_stood_on() {
	let block = Collider::cuboid(Vec3::new(3.0, 0.05, 3.0));
	let height = |character: Character, dress: &dyn Fn(&mut World)| {
		let mut rig = Rig::new(character, still);
		let world = rig.app.world_mut();
		Ground::default().build(world);
		dress(world);
		rig.seconds(1.0);
		rig.on_bone("foot_l", HEEL).y
	};
	let on = |collider: Collider| {
		move |world: &mut World| {
			world.spawn((Transform3d::from_xyz(0.0, 0.05, 0.0), collider));
		}
	};
	let near = |height: f32, expected: f32| (height - expected).abs() < 0.004;

	let solid = height(adult("stand"), &on(block));
	assert!(near(solid, 0.1), "{solid}");
	let sensor = height(adult("stand"), &on(block.sensor()));
	assert!(near(sensor, 0.0), "{sensor}");
	let other_layer = height(
		adult("stand").stand_on(1),
		&on(Collider { layer: 2, ..block }),
	);
	assert!(near(other_layer, 0.0), "{other_layer}");
	let this_layer = height(
		adult("stand").stand_on(3),
		&on(Collider { layer: 2, ..block }),
	);
	assert!(near(this_layer, 0.1), "{this_layer}");

	// Another person is no ground, whatever their collider is on.
	let person = height(adult("stand"), &|world| {
		let place = Transform3d::from_xyz(0.0, 0.05, 0.0);
		world.spawn((place, block, CharacterController::default()));
		world.spawn((place, block, adult("stand")));
	});
	assert!(near(person, 0.0), "{person}");
}

#[test]
fn each_world_has_a_ground_of_its_own() {
	let on_floor = |height: f32| {
		let mut rig = Rig::new(adult("stand"), still);
		let floor = Transform3d::from_xyz(0.0, height - 0.5, 0.0);
		rig.app
			.world_mut()
			.spawn((floor, Collider::cuboid(Vec3::new(2.0, 0.5, 2.0))));
		rig
	};
	let mut rig = on_floor(0.0);
	rig.seconds(1.0);

	// The same app goes on with another world, which has the same entities and
	// has seen no step yet.
	std::mem::swap(rig.app.world_mut(), on_floor(0.1).app.world_mut());
	rig.seconds(1.0);
	let heel = rig.on_bone("foot_l", HEEL).y;
	assert!((heel - 0.1).abs() < 0.004, "{heel}");
}

#[test]
fn ground_of_any_shape_holds_a_foot() {
	let plane = Collider::plane(Vec3::Y, 0.02);
	let mut rig = Rig::new(adult("stand"), |_, place| place.translation.y = 0.05);
	rig.app.world_mut().spawn((Transform3d::IDENTITY, plane));
	rig.seconds(1.0);
	let heel = rig.on_bone("foot_l", HEEL).y;
	assert!((heel - 0.02).abs() < 0.004, "{heel}");

	// A field of boxes side by side, with a seam under each foot.
	let mut rig = Rig::new(adult("stand"), still);

	for side in [-1.0, 1.0] {
		for x in [-0.6, -0.1, 0.1, 0.6_f32] {
			let half = Vec3::new(if x.abs() < 0.5 { 0.1 } else { 0.4 }, 0.5, 1.0);
			let middle = Transform3d::from_xyz(x, -0.5, side);
			rig.app.world_mut().spawn((middle, Collider::cuboid(half)));
		}
	}

	rig.seconds(0.5);
	assert!(
		rig.character()
			.feet()
			.unwrap()
			.iter()
			.all(|foot| foot.planted)
	);
}

/// Marks ground that moves.
struct Lift;

/// Makes every block in the world a model of the same size.
fn blocks_to_models(world: &mut World) {
	let mut blocks = Vec::new();
	world.for_each_read::<(Entity, &Collider)>(|(entity, collider)| {
		if let ColliderShape::Box { half_extents } = collider.shape {
			blocks.push((entity, half_extents * 2.0));
		}
	});
	assert!(!blocks.is_empty());

	for (entity, size) in blocks {
		let model = Asset::box_mesh(size.to_array(), ProceduralMaterial::new());
		let mesh = TriangleMesh::new(model.pieces()).unwrap();
		world.remove_component::<Collider>(entity);
		world.insert_component(entity, MeshCollider::new(Arc::new(mesh)));
	}
}

#[test]
fn a_model_holds_feet_as_blocks_do() {
	let slope = |grade, rise| Ground { grade, rise };

	for ground in [
		slope(0.0, 0.0),
		slope(0.25, 0.0),
		slope(-0.2, 0.0),
		slope(0.1, 0.12),
	] {
		let on_blocks = walker(adult("walk"), ground);
		let on_models = walker(adult("walk"), ground);
		let climbs = [controlled(ground).0, controlled(ground).0];

		for [mut on_blocks, mut on_models] in [[on_blocks, on_models], climbs] {
			blocks_to_models(on_models.app.world_mut());

			for step in 0..240 {
				on_blocks.steps(1);
				on_models.steps(1);
				let joints = on_blocks.joints().into_iter().zip(on_models.joints());
				let apart = joints.map(|(one, other)| one.distance(other));
				let apart = apart.fold(0.0, f32::max);
				assert!(apart < 1.0e-3, "{apart} apart at step {step} of {ground:?}");
			}
		}
	}
}

#[test]
fn feet_ride_on_ground_that_rises() {
	let rise = 0.004;
	let mut rig = Rig::new(adult("stand"), move |_, place| place.translation.y += rise);
	let floor = Transform3d::from_xyz(0.0, -0.5, 0.0);
	rig.app
		.world_mut()
		.spawn((floor, Collider::cuboid(Vec3::new(2.0, 0.5, 2.0)), Lift));
	rig.app
		.add_fn(Stage::FixedUpdate, "lift", move |world: &mut World| {
			world.for_each::<(&mut Transform3d, &Lift)>(|(place, _)| place.translation.y += rise);
		});
	rig.steps(30);
	let hips = rig.character().bone("pelvis").unwrap().translation.y;

	for _ in 0..120 {
		rig.steps(1);
		let own = rig.character().bone("pelvis").unwrap().translation.y;
		assert!((own - hips).abs() < 0.01, "{own} from {hips}");
		let heel = rig.on_bone("foot_l", HEEL).y - rig.place().translation.y;
		assert!(heel.abs() < 0.008, "{heel}");
		assert!(
			rig.character()
				.feet()
				.unwrap()
				.iter()
				.all(|foot| foot.planted)
		);
	}
}

/// Several rows of random moments, because what makes a foot jump is a change
/// at just the wrong one.
#[test]
fn starting_and_stopping_at_random_neither_slides_nor_jumps() {
	let ground = Ground {
		grade: 0.1,
		..Ground::default()
	};

	for first in 7..15 {
		let mut rig = walker(adult("stand"), ground);
		let mut seed = first;
		let mut slid: f32 = 0.0;
		let mut swerved: f32 = 0.0;
		rig.steps(2);
		let mut joints = [rig.joints(), rig.joints()];

		for press in 0..50 {
			let motion = if press % 2 == 0 { "amble" } else { "stand" };
			rig.character_mut().play(Cue::new(motion).over(0.25));

			for _ in 0..(roll(&mut seed) * 40.0) as usize {
				rig.steps(1);
				let feet = rig.character().feet().unwrap();
				slid = slid.max(feet[0].slide).max(feet[1].slide);
				let now = rig.joints();
				swerved = swerved.max(swerve(&joints, &now));
				joints = [std::mem::take(&mut joints[1]), now];

				for leg in LEGS {
					let bend = knee(&rig, leg);
					assert!(bend > 0.0, "a knee bends forwards: {bend}");
				}
			}
		}

		assert!(slid < 0.004, "{first}: {slid}");
		assert!(swerved < 0.07, "{first}: {swerved}");
	}
}

/// A number from 0 to 1 that looks random and is the same every time.
fn roll(seed: &mut u64) -> f32 {
	*seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
	(*seed >> 40) as f32 / (1_u64 << 24) as f32
}

/// The furthest any joint is `now` from where it would be had it gone on as it
/// did between the last two steps.
fn swerve([before, last]: &[Vec<Vec3>; 2], now: &[Vec3]) -> f32 {
	let steps = now.iter().zip(last).zip(before);
	let swerved = steps.map(|((now, last), before)| now.distance(*last * 2.0 - *before));
	swerved.fold(0.0, f32::max)
}

#[test]
fn the_same_ground_gives_the_same_steps() {
	let run = || {
		let ground = Ground {
			grade: 0.1,
			rise: 0.12,
		};
		let mut rig = walker(adult("amble"), ground);
		let mut poses = Vec::new();

		for _ in 0..200 {
			rig.steps(1);
			let joints = rig.joints();
			poses.extend(joints.iter().map(|at| at.to_array().map(f32::to_bits)));
		}

		poses
	};
	assert_eq!(run(), run());
}

const OBSTACLE_WALK_SECONDS: f32 = 2.5;
const OBSTACLE_HALF_WIDTH: f32 = 0.6;
const OBSTACLE_MAX_CLIP: f32 = 0.008;
const OBSTACLE_STRICT_CLIP: f32 = 0.005;
const OBSTACLE_MAX_SLIDE: f32 = 0.005;
const OBSTACLE_MIN_CLEAR: f32 = 0.01;
const OBSTACLE_Z_CENTER: f32 = 1.15;

#[derive(Default)]
struct ObstaclePass {
	worst_clip: f32,
	peak_sole: f32,
	max_slide: f32,
	min_knee: f32,
	crossed: bool,
}

impl ObstaclePass {
	fn sample_sole(&mut self, rig: &Rig, obstacle_z: (f32, f32), obstacle_y: &impl Fn(f32) -> f32) {
		for (foot, toes, _) in FEET {
			let points = [
				rig.on_bone(foot, HEEL),
				rig.on_bone(toes, BALL),
				rig.on_bone(toes, TIP),
			];

			for point in points {
				if (obstacle_z.0..=obstacle_z.1).contains(&point.z) {
					self.crossed = true;
					self.peak_sole = self.peak_sole.max(point.y);
					self.worst_clip = self.worst_clip.max(obstacle_y(point.z) - point.y);
				}
			}
		}
	}
}

/// Checks every sole point (heel, ball, toe tip) of both feet over a walk
/// across an obstacle whose surface height inside its footprint is `obstacle_y`.
fn walk_over_obstacle(
	mut rig: Rig,
	obstacle_z: (f32, f32),
	obstacle_y: impl Fn(f32) -> f32,
) -> ObstaclePass {
	let mut pass = ObstaclePass {
		min_knee: f32::INFINITY,
		..ObstaclePass::default()
	};

	for _ in 0..(OBSTACLE_WALK_SECONDS / STEP) as usize {
		rig.steps(1);
		pass.sample_sole(&rig, obstacle_z, &obstacle_y);

		for leg in LEGS {
			pass.min_knee = pass.min_knee.min(knee(&rig, leg));
		}

		for footing in rig.character().feet().unwrap() {
			pass.max_slide = pass.max_slide.max(footing.slide);
		}
	}

	assert!(pass.crossed, "character must walk across the obstacle");
	pass
}

#[test]
fn swinging_foot_clears_low_box_obstacle_without_clipping() {
	const HALF_Z: f32 = 0.08;
	const HEIGHT: f32 = 0.18;
	const POSITIONS: [f32; 5] = [0.80, 1.05, OBSTACLE_Z_CENTER, 1.45, 2.05];

	let ground = Ground::default();

	for z_center in POSITIONS {
		let mut rig = walker(adult("walk"), ground);
		rig.app.world_mut().spawn((
			Transform3d::from_xyz(0.0, HEIGHT * 0.5, z_center),
			Collider::cuboid(Vec3::new(OBSTACLE_HALF_WIDTH, HEIGHT * 0.5, HALF_Z)),
		));

		let pass = walk_over_obstacle(rig, (z_center - HALF_Z, z_center + HALF_Z), |_| HEIGHT);

		assert!(
			pass.worst_clip <= OBSTACLE_MAX_CLIP,
			"at z={z_center}, clip={}",
			pass.worst_clip
		);
		assert!(
			pass.peak_sole >= HEIGHT + OBSTACLE_MIN_CLEAR,
			"at z={z_center}, peak={}",
			pass.peak_sole
		);
		assert!(pass.max_slide < OBSTACLE_MAX_SLIDE, "z={z_center}");
		assert!(pass.min_knee > 0.0, "z={z_center}");
	}
}

#[test]
fn swinging_foot_clears_fallen_cylinder_log_without_clipping() {
	use std::f32::consts::FRAC_PI_2;

	const RADIUS: f32 = 0.085;
	const HALF_LENGTH: f32 = 0.5;

	let ground = Ground::default();
	let mut rig = walker(adult("walk"), ground);
	let mut place = Transform3d::from_xyz(0.0, RADIUS, OBSTACLE_Z_CENTER);
	place.rotation = Quat::from_rotation_z(FRAC_PI_2);
	rig.app
		.world_mut()
		.spawn((place, Collider::capsule(RADIUS, HALF_LENGTH)));

	let profile = |z_pos: f32| {
		let delta = (z_pos - OBSTACLE_Z_CENTER).abs().min(RADIUS);
		RADIUS + (RADIUS * RADIUS - delta * delta).sqrt()
	};

	let pass = walk_over_obstacle(
		rig,
		(OBSTACLE_Z_CENTER - RADIUS, OBSTACLE_Z_CENTER + RADIUS),
		profile,
	);

	assert!(
		pass.worst_clip <= OBSTACLE_STRICT_CLIP,
		"{}",
		pass.worst_clip
	);
	assert!(pass.peak_sole >= RADIUS * 2.0 + OBSTACLE_MIN_CLEAR);
	assert!(pass.max_slide < OBSTACLE_MAX_SLIDE);
	assert!(pass.min_knee > 0.0);
}

#[test]
fn swinging_foot_clears_fallen_stool_mesh_collider_without_clipping() {
	const HALF_Z: f32 = 0.09;
	const HEIGHT: f32 = 0.21;
	const STOOL_WIDTH: f32 = 0.7;

	let ground = Ground::default();
	let mut rig = walker(adult("walk"), ground);
	let model = Asset::box_mesh(
		[STOOL_WIDTH, HEIGHT, HALF_Z * 2.0],
		ProceduralMaterial::new(),
	);
	let mesh = Arc::new(TriangleMesh::new(model.pieces()).unwrap());
	rig.app.world_mut().spawn((
		Transform3d::from_xyz(0.0, HEIGHT * 0.5, OBSTACLE_Z_CENTER),
		MeshCollider::new(mesh),
	));

	let pass = walk_over_obstacle(
		rig,
		(OBSTACLE_Z_CENTER - HALF_Z, OBSTACLE_Z_CENTER + HALF_Z),
		|_| HEIGHT,
	);

	assert!(
		pass.worst_clip <= OBSTACLE_STRICT_CLIP,
		"{}",
		pass.worst_clip
	);
	assert!(pass.peak_sole >= HEIGHT + OBSTACLE_MIN_CLEAR);
	assert!(pass.max_slide < OBSTACLE_MAX_SLIDE);
	assert!(pass.min_knee > 0.0);
}

#[test]
fn swinging_foot_clears_low_obstacle_on_a_slope_while_clear_slopes_stay_unchanged() {
	const SLOPE_GRADE: f32 = 0.15;
	const OFF_PATH_POS: Vec3 = Vec3::new(1.5, 0.25, OBSTACLE_Z_CENTER);
	const OFF_PATH_HALF: Vec3 = Vec3::new(0.2, 0.1, 0.1);
	const COMPARE_STEPS: usize = 120;
	const HALF_Z: f32 = 0.07;
	const EXTRA_HEIGHT: f32 = 0.16;

	let slope = Ground {
		grade: SLOPE_GRADE,
		rise: 0.0,
	};

	let mut clean = walker(adult("walk"), slope);
	let mut off_path = walker(adult("walk"), slope);
	off_path.app.world_mut().spawn((
		Transform3d::from_translation(OFF_PATH_POS),
		Collider::cuboid(OFF_PATH_HALF),
	));

	for step in 0..COMPARE_STEPS {
		clean.steps(1);
		off_path.steps(1);
		assert_eq!(clean.joints(), off_path.joints(), "step {step}");
	}

	let mut on_slope = walker(adult("walk"), slope);
	let base_y = OBSTACLE_Z_CENTER * slope.grade;
	let top_y = base_y + EXTRA_HEIGHT;
	on_slope.app.world_mut().spawn((
		Transform3d::from_xyz(0.0, base_y + EXTRA_HEIGHT * 0.5, OBSTACLE_Z_CENTER),
		Collider::cuboid(Vec3::new(OBSTACLE_HALF_WIDTH, EXTRA_HEIGHT * 0.5, HALF_Z)),
	));

	let pass = walk_over_obstacle(
		on_slope,
		(OBSTACLE_Z_CENTER - HALF_Z, OBSTACLE_Z_CENTER + HALF_Z),
		|_| top_y,
	);

	assert!(
		pass.worst_clip <= OBSTACLE_STRICT_CLIP,
		"{}",
		pass.worst_clip
	);
	assert!(pass.peak_sole >= top_y + OBSTACLE_STRICT_CLIP);
	assert!(pass.max_slide < OBSTACLE_MAX_SLIDE);
	assert!(pass.min_knee > 0.0);
}

#[test]
fn helper_bones_share_the_roll_of_a_limb() {
	let mut rig = Rig::new(adult("roll"), still);
	rig.steps(2);
	let roll = |rig: &Rig, bone: &str| {
		let ahead = rig.turn(bone) * Vec3::Z;
		ahead.x.atan2(ahead.z)
	};
	let near = |one: f32, other: f32| (one - other).abs() < 0.01;

	// The skin at the shoulder turns with a quarter of the arm's roll, and at
	// the wrist with most of the hand's.
	let shoulder = roll(&rig, "upperarm_twist_01_l");
	assert!(near(shoulder, ROLLED * 0.25), "{shoulder}");
	let wrist = roll(&rig, "lowerarm_twist_01_l");
	assert!(near(wrist, ROLLED * 1.65), "{wrist}");
	assert!(near(roll(&rig, "thigh_twist_01_l"), 0.0));

	let names = BodyNames {
		twists: vec![
			TwistNames::new("lowerarm_twist_01_l", "hand_l", 0.5),
			TwistNames::new("no_such_bone", "hand_l", 0.5),
		],
		..BodyNames::default()
	};
	let body = Arc::new(Body::with_names(&figure::labelled(1.0), &names).unwrap());
	let mut rig = Rig::new(Character::new(&body, &motions()).playing("roll"), still);
	rig.steps(2);
	let wrist = roll(&rig, "lowerarm_twist_01_l");
	assert!(near(wrist, ROLLED * 1.5), "{wrist}");
	let shoulder = roll(&rig, "upperarm_twist_01_l");
	assert!(near(shoulder, ROLLED), "it goes with the arm: {shoulder}");
}
