//! Integration tests and acceptance verification for Engine Milestone E2
//! ("A model's parts as bodies"): atomic break, rigid-body velocity sharing,
//! temporal AA history hygiene, sleep-to-still promotion, re-waking, 10-copy
//! instanced draw sharing, hierarchy alignment, determinism, and safety.

#[path = "support/cart.rs"]
mod cart;
#[allow(clippy::duplicate_mod)]
#[path = "../../leptoskit_3d/tests/support/fixture.rs"]
mod fixture;
#[path = "parts_bodies_e2/helpers.rs"]
mod helpers;
#[path = "parts_bodies_e2/lifecycle.rs"]
mod lifecycle;
#[path = "parts_bodies_e2/safety.rs"]
mod safety;
#[path = "parts_bodies_e2/sharing.rs"]
mod sharing;

use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use helpers::MAX_BREAK_JUMP_M;
use helpers::MAX_SETTLE_STEPS;
use helpers::MAX_VEL_ERR;
use helpers::TEN_PARTS;
use helpers::TenPartSpec;
use helpers::build_ten_part_asset;
use helpers::new_e2_app;
use helpers::raycast_sees_point;
use helpers::sync_and_advance;
use helpers::ten_part_specs;
use leptoskit_game::Collider;
use leptoskit_game::Entity;
use leptoskit_game::FractureGroup;
use leptoskit_game::FractureOptions;
use leptoskit_game::FractureState;
use leptoskit_game::GameApp;
use leptoskit_game::GlobalTransform;
use leptoskit_game::Mesh3d;
use leptoskit_game::PartBody;
use leptoskit_game::PartBodyState;
use leptoskit_game::PartSettledEvent;
use leptoskit_game::PreviousTransform;
use leptoskit_game::RigidBody;
use leptoskit_game::SceneSync;
use leptoskit_game::Transform3d;
use leptoskit_game::World;
use leptoskit_game::break_into_parts;

const WHOLE_START_POS: Vec3 = Vec3::new(3.0, 1.4, -2.0);
const WHOLE_START_YAW: f32 = 0.5;
const WHOLE_PREV_POS: Vec3 = Vec3::new(2.96, 1.41, -2.0);
const WHOLE_PREV_YAW: f32 = 0.48;
const WHOLE_LIN_VEL: Vec3 = Vec3::new(2.4, 0.2, -0.6);
const WHOLE_ANG_VEL: Vec3 = Vec3::new(0.3, 1.5, -0.4);
const WHOLE_MASS: f32 = 10.0;
const WHOLE_FRICTION: f32 = 0.65;
const WHOLE_RESTITUTION: f32 = 0.1;
const WHOLE_HALF: Vec3 = Vec3::new(0.7, 0.35, 0.15);
const RAY_RADIUS_REST: f32 = 0.25;
const RAY_RADIUS_DYNAMIC: f32 = 0.3;
const MASS_RATIO_MIN: f32 = 1.1;
const MASS_SUM_TOL: f32 = 1.0e-4;
const MOMENTUM_TOL: f32 = 1.0e-3;
const MAX_SLEEP_JUMP_M: f32 = 5.0e-3;
const POST_SETTLE_FRAMES: usize = 5;

struct BreakMetrics {
	position_jump: f32,
	velocity_delta: f32,
	taa_offset: f32,
}

struct SettleMetrics {
	settled_step: usize,
	max_sleep_jump: f32,
	max_sleep_taa_err: f32,
}

#[test]
fn ten_part_model_breaks_settles_and_returns_to_still_without_flash_jump_or_taa_trail() {
	let mut app = new_e2_app();
	let mut sync = SceneSync::default();
	let mut scene = SceneSync::empty_scene();
	let asset = build_ten_part_asset();
	let specs = ten_part_specs();

	let whole_start = Transform3d::from_translation(WHOLE_START_POS)
		.with_rotation(Quat::from_rotation_y(WHOLE_START_YAW));
	let whole_prev = Transform3d::from_translation(WHOLE_PREV_POS)
		.with_rotation(Quat::from_rotation_y(WHOLE_PREV_YAW));
	let whole = spawn_moving_ten_part_whole(app.world_mut(), &asset, whole_start, whole_prev);

	sync_and_advance(app.world_mut(), &mut sync, &mut scene);
	let whole_node = sync.node_of(whole).expect("whole must have scene node");
	assert_all_parts_visible_at_rest(&scene, whole_start.to_matrix(), &specs);

	let report = break_into_parts(
		app.world_mut(),
		whole,
		FractureOptions {
			total_mass: Some(WHOLE_MASS),
			..FractureOptions::default()
		},
	)
	.expect("10-part model must fracture cleanly");

	assert_eq!(report.pieces.len(), TEN_PARTS);
	assert!((report.total_mass - WHOLE_MASS).abs() < MASS_SUM_TOL);
	assert!(!app.world().has_component::<RigidBody>(whole));
	assert!(!app.world().has_component::<Collider>(whole));

	let break_metrics =
		verify_break_frame_kinematics(app.world(), &report.pieces, &specs, whole_start, whole_prev);

	sync_and_advance(app.world_mut(), &mut sync, &mut scene);
	assert_eq!(sync.node_of(whole), Some(whole_node));
	assert_all_parts_visible_at_rest(&scene, whole_start.to_matrix(), &specs);

	let settle = simulate_and_verify_settle(
		&mut app,
		whole,
		&report.pieces,
		&specs,
		&mut sync,
		&mut scene,
	);
	verify_post_settle_stability(&mut app, &report.pieces, &specs, &mut sync, &mut scene);

	eprintln!(
		"E2_10PART_METRICS: break_pos_err={:.2e}m break_vel_err={:.2e}m/s \
		 break_taa_err={:.2e}m settled_step={} sleep_jump={:.2e}m sleep_taa_err={:.2e}m",
		break_metrics.position_jump,
		break_metrics.velocity_delta,
		break_metrics.taa_offset,
		settle.settled_step,
		settle.max_sleep_jump,
		settle.max_sleep_taa_err
	);
}

fn spawn_moving_ten_part_whole(
	world: &mut World,
	asset: &Arc<leptoskit_3d::Asset>,
	start: Transform3d,
	prev: Transform3d,
) -> Entity {
	let mut body = RigidBody::dynamic(WHOLE_MASS);
	body.linear_velocity = WHOLE_LIN_VEL;
	body.angular_velocity = WHOLE_ANG_VEL;
	body.friction = WHOLE_FRICTION;
	body.restitution = WHOLE_RESTITUTION;

	world.spawn((
		start,
		PreviousTransform::from_transform(&prev),
		Mesh3d::new(Arc::clone(asset)),
		body,
		Collider::cuboid(WHOLE_HALF),
	))
}

fn assert_all_parts_visible_at_rest(
	scene: &leptoskit_3d::World,
	whole_matrix: Mat4,
	specs: &[TenPartSpec; TEN_PARTS],
) {
	for spec in specs {
		let center = whole_matrix.transform_point3(spec.offset);
		assert!(
			raycast_sees_point(scene, center, Some(spec.name), RAY_RADIUS_REST),
			"part {} missing at {center:?}",
			spec.name
		);
	}
}

/// Checks spawn-frame world placement (`<= 1e-5 m`), rigid-body velocity share,
/// linear momentum conservation, volume-proportional masses, and TAA history.
fn verify_break_frame_kinematics(
	world: &World,
	pieces: &[Entity],
	specs: &[TenPartSpec; TEN_PARTS],
	whole_start: Transform3d,
	whole_prev: Transform3d,
) -> BreakMetrics {
	let whole_matrix = whole_start.to_matrix();
	let prev_matrix = whole_prev.to_matrix();
	let whole_com = whole_start.translation;
	let mut metrics = BreakMetrics {
		position_jump: 0.0,
		velocity_delta: 0.0,
		taa_offset: 0.0,
	};
	let mut momentum_actual = Vec3::ZERO;
	let mut momentum_expected = Vec3::ZERO;
	let mut mass_bounds = (f32::INFINITY, 0.0_f32, 0.0_f32);

	for (idx, &piece) in pieces.iter().enumerate() {
		let expected_world = whole_matrix.transform_point3(specs[idx].offset);
		let expected_prev = prev_matrix.transform_point3(specs[idx].offset);
		let actual_t = world.get_component::<Transform3d>(piece).unwrap();
		let actual_g = world.get_component::<GlobalTransform>(piece).unwrap();
		let actual_prev = world.get_component::<PreviousTransform>(piece).unwrap();
		let body = world.get_component::<RigidBody>(piece).unwrap();
		let part = world.get_component::<PartBody>(piece).unwrap();

		assert_eq!(
			(part.name.as_str(), part.piece_index),
			(specs[idx].name, idx)
		);
		assert_eq!(part.state, PartBodyState::Dynamic);

		metrics.position_jump = metrics
			.position_jump
			.max(actual_t.translation.distance(expected_world))
			.max(actual_g.translation().distance(expected_world));

		let expected_vel = WHOLE_LIN_VEL + WHOLE_ANG_VEL.cross(expected_world - whole_com);
		metrics.velocity_delta = metrics
			.velocity_delta
			.max(body.linear_velocity.distance(expected_vel));
		assert!(body.angular_velocity.distance(WHOLE_ANG_VEL) < MAX_VEL_ERR);

		metrics.taa_offset = metrics
			.taa_offset
			.max(actual_prev.translation().distance(expected_prev));
		assert!(actual_prev.translation().length() > 1.0);

		momentum_actual += body.linear_velocity * body.mass;
		momentum_expected += expected_vel * body.mass;
		mass_bounds = (
			mass_bounds.0.min(body.mass),
			mass_bounds.1.max(body.mass),
			mass_bounds.2 + body.mass,
		);
	}

	assert!(metrics.position_jump <= MAX_BREAK_JUMP_M);
	assert!(metrics.velocity_delta <= MAX_VEL_ERR);
	assert!(metrics.taa_offset <= MAX_BREAK_JUMP_M);
	assert!(mass_bounds.1 > mass_bounds.0 * MASS_RATIO_MIN);
	assert!((mass_bounds.2 - WHOLE_MASS).abs() < MASS_SUM_TOL);
	assert!(momentum_actual.distance(momentum_expected) < MOMENTUM_TOL);

	metrics
}

/// Steps simulation until all 10 pieces sleep and return to still parts,
/// verifying continuous visibility and zero sleep-transition jump or TAA trail.
fn simulate_and_verify_settle(
	app: &mut GameApp,
	whole: Entity,
	pieces: &[Entity],
	specs: &[TenPartSpec; TEN_PARTS],
	sync: &mut SceneSync,
	scene: &mut leptoskit_3d::World,
) -> SettleMetrics {
	let mut last_pos: Vec<Vec3> = pieces
		.iter()
		.map(|&p| {
			app.world()
				.get_component::<Transform3d>(p)
				.unwrap()
				.translation
		})
		.collect();
	let mut prev_states = vec![PartBodyState::Dynamic; TEN_PARTS];
	let mut settled_events = 0_usize;
	let mut max_sleep_jump = 0.0_f32;
	let mut max_sleep_taa_err = 0.0_f32;
	let mut settled_step = None;

	for step in 0..MAX_SETTLE_STEPS {
		app.step_fixed();
		sync_and_advance(app.world_mut(), sync, scene);

		if let Some(events) = app.world().events::<PartSettledEvent>() {
			settled_events += events.iter_current().count();
		}

		let (jump, taa) = inspect_step_pieces(
			app.world(),
			pieces,
			specs,
			scene,
			&mut last_pos,
			&mut prev_states,
		);
		max_sleep_jump = max_sleep_jump.max(jump);
		max_sleep_taa_err = max_sleep_taa_err.max(taa);

		if app
			.world()
			.get_component::<FractureGroup>(whole)
			.unwrap()
			.state == FractureState::Settled
		{
			settled_step = Some(step + 1);
			break;
		}
	}

	let settled_step = settled_step.expect("all 10 pieces must sleep and settle within 8s");
	assert_eq!(settled_events, TEN_PARTS);
	assert!(max_sleep_jump < MAX_SLEEP_JUMP_M);
	assert!(max_sleep_taa_err <= MAX_BREAK_JUMP_M);

	SettleMetrics {
		settled_step,
		max_sleep_jump,
		max_sleep_taa_err,
	}
}

fn inspect_step_pieces(
	world: &World,
	pieces: &[Entity],
	specs: &[TenPartSpec; TEN_PARTS],
	scene: &leptoskit_3d::World,
	last_pos: &mut [Vec3],
	prev_states: &mut [PartBodyState],
) -> (f32, f32) {
	let mut max_jump = 0.0_f32;
	let mut max_taa = 0.0_f32;

	for (idx, &piece) in pieces.iter().enumerate() {
		let transform = *world.get_component::<Transform3d>(piece).unwrap();
		let global = *world.get_component::<GlobalTransform>(piece).unwrap();
		let prev = *world.get_component::<PreviousTransform>(piece).unwrap();
		let state = world.get_component::<PartBody>(piece).unwrap().state;

		assert!(raycast_sees_point(
			scene,
			transform.translation,
			Some(specs[idx].name),
			RAY_RADIUS_DYNAMIC
		));
		assert!(prev.is_finite());

		if prev_states[idx] == PartBodyState::Dynamic && state == PartBodyState::Still {
			max_jump = max_jump.max(transform.translation.distance(last_pos[idx]));
			max_taa = max_taa.max(prev.translation().distance(global.translation()));
			assert!(!world.has_component::<RigidBody>(piece));
			assert!(world.has_component::<Collider>(piece));
		}

		last_pos[idx] = transform.translation;
		prev_states[idx] = state;
	}

	(max_jump, max_taa)
}

fn verify_post_settle_stability(
	app: &mut GameApp,
	pieces: &[Entity],
	specs: &[TenPartSpec; TEN_PARTS],
	sync: &mut SceneSync,
	scene: &mut leptoskit_3d::World,
) {
	let settled: Vec<Vec3> = pieces
		.iter()
		.map(|&p| {
			app.world()
				.get_component::<Transform3d>(p)
				.unwrap()
				.translation
		})
		.collect();

	for _ in 0..POST_SETTLE_FRAMES {
		app.step_fixed();
		sync_and_advance(app.world_mut(), sync, scene);

		for (idx, &piece) in pieces.iter().enumerate() {
			let now = app
				.world()
				.get_component::<Transform3d>(piece)
				.unwrap()
				.translation;
			let prev = app
				.world()
				.get_component::<PreviousTransform>(piece)
				.unwrap()
				.translation();
			assert_eq!(now, settled[idx]);
			assert_eq!(prev, now);
			assert!(raycast_sees_point(
				scene,
				now,
				Some(specs[idx].name),
				RAY_RADIUS_DYNAMIC
			));
		}
	}
}
