//! Layered physical reactions: stumbles, shoves, and hit stings over whatever
//! motion plays. The figure is made in code; see `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;
#[path = "support/rig.rs"]
mod rig;

use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use glam::Quat;
use glam::Vec3;
use leptoskit_game::Body;
use leptoskit_game::BodyNames;
use leptoskit_game::Character;
use leptoskit_game::Collider;
use leptoskit_game::Hand;
use leptoskit_game::LegNames;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Reach;
use leptoskit_game::Touch;
use leptoskit_game::Transform3d;
use leptoskit_game::character::Reaction;
use leptoskit_game::character::ReactionKind;
use leptoskit_game::character::ReactionState;
use rig::Rig;
use rig::STEP;
use rig::follow_motion;
use rig::still;

const FLOOR_HALF_Y: f32 = 0.5;
const STAND_FLOOR_EXTENT: f32 = 10.0;
const WALK_FLOOR_EXTENT: f32 = 20.0;
const WARMUP_STEPS: usize = 10;
const SHORT_WARMUP: usize = 5;
const WALK_WARMUP: usize = 20;
const STUMBLE_STEPS: usize = 120;
const SHOVE_STEPS: usize = 90;
const SIDE_SHOVE_STEPS: usize = 60;
const WALK_STEPS: usize = 140;
const REPLAY_STEPS: usize = 100;
const MAX_DURATION_STEPS: usize = 300;
const MAX_SLIDE: f32 = 0.004;
const RETURN_TOLERANCE: f32 = 0.003;
const POSE_TOLERANCE: f32 = 1.0e-3;
const PHASE_TOLERANCE: f32 = 1.0e-4;
const STRONG_INTENSITY: f32 = 0.9;
const MEDIUM_INTENSITY: f32 = 0.8;

fn body() -> Arc<Body> {
	Arc::new(Body::new(&figure::labelled(1.0)).unwrap())
}

fn motions(body: &Body) -> Arc<Motions> {
	let motions = [
		Motion::new("stand"),
		Motion::new("walk").between(1.0, 2.0),
		Motion::new("wave"),
	];

	Arc::new(motions.into_iter().fold(Motions::new(), |acc, motion| {
		acc.with(body, &motion).unwrap()
	}))
}

fn spawn_floor(rig: &mut Rig, extent: f32) {
	rig.app.world_mut().spawn((
		Transform3d::from_xyz(0.0, -FLOOR_HALF_Y, 0.0),
		Collider::cuboid(Vec3::new(extent, FLOOR_HALF_Y, extent)),
	));
}

fn standing_rig() -> Rig {
	let body = body();
	let motions = motions(&body);
	let mut character = Character::new(&body, &motions).playing("stand");
	character.set_idle_motion(0.0);

	let mut rig = Rig::new(character, still);
	spawn_floor(&mut rig, STAND_FLOOR_EXTENT);
	rig
}

fn walking_rig() -> Rig {
	let body = body();
	let motions = motions(&body);
	let mut character = Character::new(&body, &motions).playing("walk");
	character.set_idle_motion(0.0);

	let mut rig = Rig::new(character, follow_motion);
	spawn_floor(&mut rig, WALK_FLOOR_EXTENT);
	rig
}

fn max_joint_apart(left_rig: &Rig, right_rig: &Rig) -> f32 {
	left_rig
		.joints()
		.into_iter()
		.zip(right_rig.joints())
		.map(|(left, right)| left.distance(right))
		.fold(0.0_f32, f32::max)
}

fn assert_all_bones_finite(rig: &Rig) {
	for name in rig.character().body().bone_names() {
		let bone = rig.character().bone(name).unwrap();
		assert!(bone.translation.is_finite(), "{name}");
		assert!(bone.rotation.is_finite(), "{name}");
		assert!(bone.scale.is_finite(), "{name}");
	}
}

fn peak_head_recoil(intensity: f32) -> f32 {
	const CHECK_STEPS: usize = 30;

	let mut rig = standing_rig();
	let mut plain = standing_rig();
	rig.steps(SHORT_WARMUP);
	plain.steps(SHORT_WARMUP);
	rig.character_mut().shove(Vec3::NEG_Z, intensity);

	let mut peak = 0.0_f32;

	for _ in 0..CHECK_STEPS {
		rig.steps(1);
		plain.steps(1);
		peak = peak.max(plain.bone("head").z - rig.bone("head").z);
	}

	peak
}

fn record_reaction_replay() -> Vec<[u32; 3]> {
	const STUMBLE_STEP: usize = 10;
	const STING_STEP: usize = 22;
	const SHOVE_STEP: usize = 35;
	const STUMBLE_DIR: Vec3 = Vec3::new(0.3, 0.0, 1.0);
	const STUMBLE_POWER: f32 = 0.75;
	const STING_TWIST: f32 = -0.5;
	const STING_DURATION: f32 = 0.25;
	const SHOVE_POWER: f32 = 0.6;

	let mut rig = walking_rig();
	let mut frames = Vec::new();

	for step in 0..REPLAY_STEPS {
		if step == STUMBLE_STEP {
			rig.character_mut().stumble(STUMBLE_DIR, STUMBLE_POWER);
		}

		if step == STING_STEP {
			let sting = Reaction::sting(Vec3::NEG_Z, STRONG_INTENSITY)
				.twist(STING_TWIST)
				.over(STING_DURATION);
			rig.character_mut().react(sting);
		}

		if step == SHOVE_STEP {
			rig.character_mut().shove(Vec3::X, SHOVE_POWER);
		}

		rig.steps(1);
		frames.extend(
			rig.joints()
				.into_iter()
				.map(|point| point.to_array().map(f32::to_bits)),
		);
	}

	frames
}

#[test]
fn forward_stumble_pitches_body_forward_drops_hips_flares_arms_and_recovers() {
	const MIN_HEAD_FORWARD: f32 = 0.12;
	const MIN_SPINE_FORWARD: f32 = 0.20;
	const MIN_HIP_DROP: f32 = 0.02;
	const MIN_ARM_FLARE: f32 = 0.08;
	const MIN_PEAK_WEIGHT: f32 = 0.85;

	let mut rig = standing_rig();
	let mut plain = standing_rig();
	rig.steps(WARMUP_STEPS);
	plain.steps(WARMUP_STEPS);

	assert_eq!(rig.character().reaction_weight(), 0.0);
	assert_eq!(rig.character().reaction(), ReactionState::default());

	rig.character_mut().stumble(Vec3::Z, 1.0);
	assert_eq!(rig.character().motion(), Some("stand"));

	let mut peak_head = 0.0_f32;
	let mut peak_spine = 0.0_f32;
	let mut peak_drop = 0.0_f32;
	let mut peak_flare = 0.0_f32;
	let mut peak_weight = 0.0_f32;

	for _ in 0..STUMBLE_STEPS {
		rig.steps(1);
		plain.steps(1);
		assert_all_bones_finite(&rig);

		peak_head = peak_head.max(rig.bone("head").z - plain.bone("head").z);
		peak_spine = peak_spine.max((rig.turn("spine_02") * Vec3::Y).z);
		peak_drop = peak_drop.max(plain.bone("pelvis").y - rig.bone("pelvis").y);

		let left_flare = rig.bone("hand_l").x - plain.bone("hand_l").x;
		let right_flare = plain.bone("hand_r").x - rig.bone("hand_r").x;
		peak_flare = peak_flare.max(left_flare.min(right_flare));
		peak_weight = peak_weight.max(rig.character().reaction_weight());

		for foot in rig.character().feet().unwrap() {
			assert!(foot.planted && foot.slide < MAX_SLIDE, "{foot:?}");
		}
	}

	assert!(peak_head > MIN_HEAD_FORWARD, "{peak_head}");
	assert!(peak_spine > MIN_SPINE_FORWARD, "{peak_spine}");
	assert!(peak_drop > MIN_HIP_DROP, "{peak_drop}");
	assert!(peak_flare > MIN_ARM_FLARE, "{peak_flare}");
	assert!(peak_weight > MIN_PEAK_WEIGHT && peak_weight <= 1.0);
	assert_eq!(rig.character().reaction_weight(), 0.0);
	assert_eq!(rig.character().reaction(), ReactionState::default());
	assert!(max_joint_apart(&rig, &plain) < POSE_TOLERANCE);
}

#[test]
fn backward_shove_recoils_back_and_recovers_cleanly() {
	const MIN_HEAD_BACK: f32 = -0.10;
	const MIN_SPINE_BACK: f32 = -0.18;

	let mut back = standing_rig();
	let mut plain = standing_rig();
	back.steps(WARMUP_STEPS);
	plain.steps(WARMUP_STEPS);
	back.character_mut().shove(Vec3::NEG_Z, STRONG_INTENSITY);

	let mut min_head_z = 0.0_f32;
	let mut min_spine_z = 0.0_f32;
	let mut saw_shove = false;

	for _ in 0..SHOVE_STEPS {
		back.steps(1);
		plain.steps(1);
		min_head_z = min_head_z.min(back.bone("head").z - plain.bone("head").z);
		min_spine_z = min_spine_z.min((back.turn("spine_02") * Vec3::Y).z);

		if back.character().reaction().kind == Some(ReactionKind::Shove) {
			saw_shove = true;
		}
	}

	assert!(saw_shove);
	assert!(min_head_z < MIN_HEAD_BACK, "{min_head_z}");
	assert!(min_spine_z < MIN_SPINE_BACK, "{min_spine_z}");
	assert_eq!(back.character().reaction_weight(), 0.0);
}

#[test]
fn sideways_shoves_lean_and_twist_symmetrically() {
	const MIN_LEAN: f32 = 0.15;
	const MIN_YAW: f32 = 0.08;
	const SYMMETRY_TOLERANCE: f32 = 0.01;

	let mut left = standing_rig();
	let mut right = standing_rig();
	left.steps(WARMUP_STEPS);
	right.steps(WARMUP_STEPS);
	left.character_mut().shove(Vec3::X, STRONG_INTENSITY);
	right.character_mut().shove(Vec3::NEG_X, STRONG_INTENSITY);

	let mut left_lean = 0.0_f32;
	let mut right_lean = 0.0_f32;
	let mut left_yaw = 0.0_f32;
	let mut right_yaw = 0.0_f32;

	for _ in 0..SIDE_SHOVE_STEPS {
		left.steps(1);
		right.steps(1);
		left_lean = left_lean.max((left.turn("spine_02") * Vec3::Y).x);
		right_lean = right_lean.max(-(right.turn("spine_02") * Vec3::Y).x);
		left_yaw = left_yaw.max((left.turn("spine_02") * Vec3::Z).x);
		right_yaw = right_yaw.max(-(right.turn("spine_02") * Vec3::Z).x);
	}

	assert!(left_lean > MIN_LEAN && right_lean > MIN_LEAN);
	assert!((left_lean - right_lean).abs() < SYMMETRY_TOLERANCE);
	assert!(left_yaw > MIN_YAW && right_yaw > MIN_YAW);
	assert!((left_yaw - right_yaw).abs() < SYMMETRY_TOLERANCE);
}

#[test]
fn hit_sting_is_snappy_upper_body_flinch_with_explicit_twist() {
	const TWIST_AMOUNT: f32 = 0.8;
	const MIN_HEAD_RECOIL: f32 = 0.08;
	const MIN_YAW_TWIST: f32 = 0.15;
	const MAX_HIP_RATIO: f32 = 0.6;

	let mut sting = standing_rig();
	let mut shove = standing_rig();
	let mut plain = standing_rig();

	for rig in [&mut sting, &mut shove, &mut plain] {
		rig.steps(WARMUP_STEPS);
	}

	sting
		.character_mut()
		.react(Reaction::sting(Vec3::NEG_Z, 1.0).twist(TWIST_AMOUNT));
	shove.character_mut().shove(Vec3::NEG_Z, 1.0);

	let mut sting_head = 0.0_f32;
	let mut sting_hip = 0.0_f32;
	let mut shove_hip = 0.0_f32;
	let mut sting_yaw = 0.0_f32;
	let mut sting_settle = None;
	let mut shove_settle = None;

	for step in 1..=STUMBLE_STEPS {
		sting.steps(1);
		shove.steps(1);
		plain.steps(1);

		sting_head = sting_head.max((plain.bone("head").z - sting.bone("head").z).max(0.0));
		sting_hip = sting_hip.max((plain.bone("pelvis") - sting.bone("pelvis")).length());
		shove_hip = shove_hip.max((plain.bone("pelvis") - shove.bone("pelvis")).length());
		sting_yaw = sting_yaw.max((sting.turn("head") * Vec3::Z).x);

		if sting_settle.is_none() && !sting.character().reaction().active {
			sting_settle = Some(step);
		}

		if shove_settle.is_none() && !shove.character().reaction().active {
			shove_settle = Some(step);
		}
	}

	assert!(sting_head > MIN_HEAD_RECOIL, "{sting_head}");
	assert!(sting_yaw > MIN_YAW_TWIST, "{sting_yaw}");
	assert!(sting_hip < shove_hip * MAX_HIP_RATIO);
	assert!(sting_settle.unwrap() < shove_settle.unwrap());
}

#[test]
fn reactions_layer_over_walking_without_interrupting_base_clip() {
	const STUMBLE_DIR: Vec3 = Vec3::new(0.4, 0.0, 1.0);
	const STUMBLE_POWER: f32 = 0.85;
	const FLINCH_POWER: f32 = 0.6;
	const MIN_DIVERGE: f32 = 0.10;

	let mut rig = walking_rig();
	let mut plain = walking_rig();
	rig.steps(WALK_WARMUP);
	plain.steps(WALK_WARMUP);

	rig.character_mut().stumble(STUMBLE_DIR, STUMBLE_POWER);
	rig.character_mut().flinch(Vec3::NEG_X, FLINCH_POWER);

	let mut max_diverge = 0.0_f32;
	let mut max_slide = 0.0_f32;

	for _ in 0..WALK_STEPS {
		rig.steps(1);
		plain.steps(1);
		assert_all_bones_finite(&rig);

		assert_eq!(rig.character().motion(), Some("walk"));
		assert!((rig.character().phase() - plain.character().phase()).abs() < PHASE_TOLERANCE);
		max_diverge = max_diverge.max(max_joint_apart(&rig, &plain));

		for foot in rig.character().feet().unwrap() {
			max_slide = max_slide.max(foot.slide);
		}
	}

	assert!(max_diverge > MIN_DIVERGE, "{max_diverge}");
	assert!(max_slide < MAX_SLIDE, "{max_slide}");
	assert_eq!(rig.character().reaction_weight(), 0.0);
	assert!(max_joint_apart(&rig, &plain) < RETURN_TOLERANCE);
}

#[test]
fn intensity_scales_and_clamps_to_bounds() {
	const LIGHT_INTENSITY: f32 = 0.3;
	const OVER_INTENSITY: f32 = 50.0;
	const MIN_LIGHT_RECOIL: f32 = 0.02;
	const MAX_LIGHT_SHARE: f32 = 0.5;
	const CLAMP_TOLERANCE: f32 = 1.0e-5;

	let light = peak_head_recoil(LIGHT_INTENSITY);
	let full = peak_head_recoil(1.0);
	let over = peak_head_recoil(OVER_INTENSITY);

	assert!(light > MIN_LIGHT_RECOIL && light < full * MAX_LIGHT_SHARE);
	assert!((full - over).abs() < CLAMP_TOLERANCE, "{full} vs {over}");
}

#[test]
fn invalid_inputs_leave_pose_untouched_and_finite() {
	const CHECK_STEPS: usize = 20;
	const NEGATIVE_POWER: f32 = -2.0;
	const SMALL_NEGATIVE: f32 = -0.1;
	const NEGATIVE_DURATION: f32 = -5.0;

	let mut rig = standing_rig();
	let mut plain = standing_rig();
	rig.steps(SHORT_WARMUP);
	plain.steps(SHORT_WARMUP);

	let character = rig.character_mut();
	character.shove(Vec3::ZERO, 1.0);
	character.stumble(Vec3::NAN, 1.0);
	character.flinch(Vec3::splat(f32::INFINITY), 1.0);
	character.shove(Vec3::NEG_Z, 0.0);
	character.shove(Vec3::NEG_Z, NEGATIVE_POWER);
	character.shove(Vec3::NEG_Z, f32::NAN);
	character.shove(Vec3::NEG_Z, f32::INFINITY);
	character.react(
		Reaction::shove(Vec3::NEG_Z, SMALL_NEGATIVE)
			.twist(f32::NAN)
			.over(NEGATIVE_DURATION),
	);

	for _ in 0..CHECK_STEPS {
		rig.steps(1);
		plain.steps(1);
		assert_all_bones_finite(&rig);
		assert_eq!(rig.character().reaction_weight(), 0.0);
		assert_eq!(rig.joints(), plain.joints());
	}
}

#[test]
fn reactions_replay_deterministically() {
	assert_eq!(record_reaction_replay(), record_reaction_replay());
}

fn peak_turned_head_delta(reaction: Reaction) -> Vec3 {
	const CHECK_STEPS: usize = 25;

	let mut rig = standing_rig();
	rig.app
		.world_mut()
		.get_component_mut::<Transform3d>(rig.entity)
		.unwrap()
		.rotation = Quat::from_rotation_y(FRAC_PI_2);
	rig.steps(SHORT_WARMUP);

	let before = rig.bone("head");
	rig.character_mut().react(reaction);

	let mut peak = Vec3::ZERO;

	for _ in 0..CHECK_STEPS {
		rig.steps(1);
		let delta = rig.bone("head") - before;

		if delta.length_squared() > peak.length_squared() {
			peak = delta;
		}
	}

	peak
}

#[test]
fn world_space_and_local_space_directions_respect_character_rotation() {
	const MIN_ALONG: f32 = 0.12;
	const MAX_CROSS: f32 = 0.04;

	let world_push = peak_turned_head_delta(Reaction::shove(Vec3::X, 1.0));
	assert!(world_push.x > MIN_ALONG && world_push.z.abs() < MAX_CROSS);

	let local_push = peak_turned_head_delta(Reaction::shove(Vec3::NEG_Z, 1.0).in_local_space());
	assert!(local_push.x < -MIN_ALONG && local_push.z.abs() < MAX_CROSS);
}

#[test]
fn works_gracefully_on_partial_rigs_without_legs_arms_or_head() {
	const MIN_SPINE_ANGLE: f32 = 0.15;
	const MIN_HIP_YIELD: f32 = 0.02;

	let model = figure::figure(1.0);
	let partial_names = BodyNames {
		legs: [
			LegNames {
				thigh: "missing_thigh_l".into(),
				calf: "missing_calf_l".into(),
				foot: "missing_foot_l".into(),
				toes: "missing_toes_l".into(),
			},
			LegNames {
				thigh: "missing_thigh_r".into(),
				calf: "missing_calf_r".into(),
				foot: "missing_foot_r".into(),
				toes: "missing_toes_r".into(),
			},
		],
		shoulders: ["missing_l".into(), "missing_r".into()],
		head: "missing_head".into(),
		neck: Vec::new(),
		spine: vec!["spine_01".into()],
		..BodyNames::default()
	};

	let body = Arc::new(Body::with_names(&model, &partial_names).unwrap());
	let motions = Arc::new(Motions::new().with(&body, &Motion::new("stand")).unwrap());
	let mut character = Character::new(&body, &motions).playing("stand");
	character.set_idle_motion(0.0);

	let mut rig = Rig::new(character, still);
	rig.steps(SHORT_WARMUP);
	let before_hips = rig.bone("pelvis");
	let before_spine = rig.turn("spine_01");

	rig.character_mut().shove(Vec3::NEG_Z, 1.0);
	let mut moved_spine = 0.0_f32;
	let mut moved_hips = 0.0_f32;

	for _ in 0..SHOVE_STEPS {
		rig.steps(1);
		assert_all_bones_finite(&rig);
		moved_spine = moved_spine.max(before_spine.angle_between(rig.turn("spine_01")));
		moved_hips = moved_hips.max((before_hips - rig.bone("pelvis")).z);
	}

	assert!(moved_spine > MIN_SPINE_ANGLE, "{moved_spine}");
	assert!(moved_hips > MIN_HIP_YIELD, "{moved_hips}");
	assert_eq!(rig.character().reaction_weight(), 0.0);
}

#[test]
fn layers_concurrently_with_look_at_reach_for_face_and_idle_motion() {
	const SEED: u64 = 7;
	const SMILE_WEIGHT: f32 = 0.6;
	const SMILE_SECONDS: f32 = 0.1;
	const SMILE_TOLERANCE: f32 = 0.02;
	const GAZE_POINT: Vec3 = Vec3::new(0.8, 1.5, 2.5);
	const REACH_TARGET: Vec3 = Vec3::new(-0.22, 1.15, 0.35);
	const REACH_SETTLE_SECONDS: f32 = 0.8;
	const FLINCH_POWER: f32 = 0.7;
	const MIN_PEAK_WEIGHT: f32 = 0.5;
	const MAX_HAND_ERROR: f32 = 0.12;

	let body = body();
	let motions = motions(&body);
	let mut character = Character::new(&body, &motions).playing("stand").seed(SEED);
	character.set_idle_motion(1.0);
	character.set_face("mouthSmileLeft", SMILE_WEIGHT, SMILE_SECONDS);
	character.look_at(GAZE_POINT);

	let mut rig = Rig::new(character, still);
	spawn_floor(&mut rig, STAND_FLOOR_EXTENT);

	rig.character_mut()
		.reach_for(Hand::Right, Touch::at(REACH_TARGET).facing(Vec3::Y));
	rig.seconds(REACH_SETTLE_SECONDS);
	assert_eq!(rig.character().hand(Hand::Right), Reach::There);

	rig.character_mut().shove(Vec3::NEG_Z, MEDIUM_INTENSITY);
	rig.character_mut().flinch(Vec3::X, FLINCH_POWER);

	let mut peak_weight = 0.0_f32;
	let mut max_slide = 0.0_f32;
	let mut max_hand_err = 0.0_f32;

	for _ in 0..REPLAY_STEPS {
		rig.steps(1);
		assert_all_bones_finite(&rig);
		peak_weight = peak_weight.max(rig.character().reaction_weight());

		let smile = rig.character().face("mouthSmileLeft").unwrap();
		assert!((smile - SMILE_WEIGHT).abs() < SMILE_TOLERANCE, "{smile}");

		for foot in rig.character().feet().unwrap() {
			assert!(foot.planted);
			max_slide = max_slide.max(foot.slide);
		}

		max_hand_err = max_hand_err.max(rig.bone("hand_r").distance(REACH_TARGET));
	}

	assert!(peak_weight > MIN_PEAK_WEIGHT);
	assert!(max_slide < MAX_SLIDE);
	assert!(max_hand_err < MAX_HAND_ERROR);
	assert_eq!(rig.character().hand(Hand::Right), Reach::There);
	assert_eq!(rig.character().reaction_weight(), 0.0);
}

fn settle_steps_for_duration(duration: f32) -> usize {
	let mut rig = standing_rig();
	rig.steps(SHORT_WARMUP);
	rig.character_mut()
		.react(Reaction::shove(Vec3::NEG_Z, 1.0).over(duration));

	for step in 1..=MAX_DURATION_STEPS {
		rig.steps(1);

		if !rig.character().reaction().active {
			return step;
		}
	}

	panic!("did not settle for duration {duration}");
}

#[test]
fn custom_duration_controls_recovery_time() {
	const FAST_DURATION: f32 = 0.2;
	const SLOW_DURATION: f32 = 1.2;
	const FAST_CEILING: f32 = 0.5;
	const MIN_RATIO: usize = 3;

	let fast = settle_steps_for_duration(FAST_DURATION);
	let slow = settle_steps_for_duration(SLOW_DURATION);

	assert!(
		(fast as f32 * STEP) < FAST_CEILING
			&& (slow as f32 * STEP) > 1.0
			&& fast * MIN_RATIO < slow,
		"fast={fast}, slow={slow}"
	);
}
