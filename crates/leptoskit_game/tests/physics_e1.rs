//! Integration tests and release performance benchmarks for Physics E1
//! ("Bodies that land and stay"): triangle-mesh collision, multi-point contact
//! manifolds, stacking stability, sleeping/waking, anti-tunneling CCD,
//! physical tipping fidelity across 8 shapes, determinism, and 20k-triangle
//! performance budgets.

use std::sync::Arc;
use std::time::Instant;

use glam::Quat;
use glam::Vec2;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_game::Collider;
use leptoskit_game::CollisionEvent;
use leptoskit_game::CompoundCollider;
use leptoskit_game::CompoundPart;
use leptoskit_game::Entity;
use leptoskit_game::GameApp;
use leptoskit_game::MeshCollider;
use leptoskit_game::PhysicsPlugin;
use leptoskit_game::RigidBody;
use leptoskit_game::Transform3d;
use leptoskit_game::TriangleMesh;
use leptoskit_game::World;
use leptoskit_game::apply_impulse_at_point;
use leptoskit_game::body_center_of_mass;
use leptoskit_game::is_body_sleeping;
use leptoskit_game::step_physics;

const FIXED_DT: f32 = 1.0 / 60.0;
const GRAVITY: f32 = 9.81;
const ONE_SECOND_STEPS: usize = 60;
const THREE_SECOND_STEPS: usize = 180;
const FOUR_SECOND_STEPS: usize = 240;
const SIX_SECOND_STEPS: usize = 360;
const TWELVE_SECOND_STEPS: usize = 720;
const SHORT_SETTLE_STEPS: usize = 10;
const WAKE_CHECK_STEPS: usize = 20;
const CCD_FLIGHT_STEPS: usize = 30;
const SLEEP_BENCH_STEPS: usize = 500;
const BENCH_BODY_COUNT: usize = 32;
const BENCH_TRIANGLES: usize = 20_000;
const BENCH_GRID_SQUARES: u32 = 100;
const BENCH_GRID_HALF: f32 = 20.0;
#[cfg(not(debug_assertions))]
const BENCH_ACTIVE_BUDGET_MS: f64 = 0.5;
#[cfg(not(debug_assertions))]
const BENCH_SLEEP_BUDGET_US: f64 = 1.0;
const TIPPING_TOLERANCE: f32 = 0.25;
const TIPPING_BISECT_ITERS: usize = 10;
const TIPPING_FRICTION: f32 = 3.0;
const TIPPING_DAMPING: f32 = 0.02;
const TIPPED_UP_DOT: f32 = 0.35;
const FALLBACK_TIPPED_DOT: f32 = 0.5;
const WIDE_FLOOR_HALF_XZ: f32 = 25.0;
const WIDE_FLOOR_HALF_Y: f32 = 0.5;
const STACK_BOX_HALF: f32 = 0.25;
const STACK_FRICTION: f32 = 0.6;
const STACK_MAX_DRIFT: f32 = 0.05;
const STACK_MAX_Y_ERR: f32 = 0.04;
const STACK_MIN_TILT_DOT: f32 = 0.99;
const SMALL_BOX_HALF: f32 = 0.05;
const THIN_WALL_HALF_X: f32 = 0.03;
const THIN_WALL_HALF_YZ: f32 = 2.0;
const FAST_LAUNCH_SPEED: f32 = 30.0;
const MAX_SAFE_WALL_X: f32 = 0.95;

/// Terrain height function shared by hilly mesh tests and benchmarks.
fn terrain_height(coord_x: f32, coord_z: f32) -> f32 {
	const AMP_PRIMARY: f32 = 0.35;
	const AMP_SECONDARY: f32 = 0.2;
	const FREQ_X: f32 = 0.25;
	const FREQ_Z: f32 = 0.3;
	const FREQ_CROSS: f32 = 0.15;

	(coord_x * FREQ_X).sin() * AMP_PRIMARY
		+ (coord_z * FREQ_Z + coord_x * FREQ_CROSS).cos() * AMP_SECONDARY
}

/// Builds a `squares × squares` grid terrain (`2 * squares²` triangles).
fn terrain_mesh(squares: u32, half_extent: f32, bumpy: bool) -> Arc<TriangleMesh> {
	let row = squares + 1;
	let coord = |idx: u32| idx as f32 / squares as f32 * half_extent * 2.0 - half_extent;
	let points: Vec<Vec3> = (0..row * row)
		.map(|idx| {
			let pos_x = coord(idx % row);
			let pos_z = coord(idx / row);
			let pos_y = if bumpy {
				terrain_height(pos_x, pos_z)
			} else {
				0.0
			};
			Vec3::new(pos_x, pos_y, pos_z)
		})
		.collect();
	let indices: Vec<u32> = (0..row * row)
		.filter(|idx| idx % row < squares && idx / row < squares)
		.flat_map(|idx| [0, row, row + 1, 0, row + 1, 1].map(|delta| idx + delta))
		.collect();
	let normals = vec![Vec3::Y; points.len()];
	let uvs = vec![Vec2::ZERO; points.len()];
	let asset = Asset::from_mesh_data(
		"terrain",
		&points,
		&normals,
		&uvs,
		&indices,
		ProceduralMaterial::new().named("ground"),
	);

	Arc::new(TriangleMesh::new(asset.pieces()).expect("terrain mesh must build"))
}

/// Builds a 4-shape three-legged stool (`y = 0..0.50`, origin at bottom center).
fn three_legged_stool() -> CompoundCollider {
	const LEG_RADIUS: f32 = 0.16;
	const LEG_HALF: Vec3 = Vec3::new(0.02, 0.225, 0.02);
	const SEAT_HALF: Vec3 = Vec3::new(0.18, 0.025, 0.18);
	const SEAT_CENTER_Y: f32 = 0.475;
	const SEAT_WEIGHT: f32 = 2.5;
	const LEG_WEIGHT: f32 = 0.5;
	const LEG_COUNT: usize = 3;

	let mut parts = Vec::with_capacity(LEG_COUNT + 1);
	parts.push(
		CompoundPart::cuboid(SEAT_HALF, Vec3::new(0.0, SEAT_CENTER_Y, 0.0))
			.with_mass_weight(SEAT_WEIGHT),
	);

	for idx in 0..LEG_COUNT {
		let angle = idx as f32 * std::f32::consts::TAU / LEG_COUNT as f32;
		let offset = Vec3::new(
			angle.cos() * LEG_RADIUS,
			LEG_HALF.y,
			angle.sin() * LEG_RADIUS,
		);
		parts.push(CompoundPart::cuboid(LEG_HALF, offset).with_mass_weight(LEG_WEIGHT));
	}

	CompoundCollider::new(parts)
}

/// Builds a 6-shape high-backed chair (`y = 0..0.95`, backrest at `-Z`).
fn high_backed_chair() -> CompoundCollider {
	const LEG_OFFSET_XZ: f32 = 0.19;
	const LEG_HALF: Vec3 = Vec3::new(0.025, 0.225, 0.025);
	const LEG_WEIGHT: f32 = 0.4;
	const SEAT_HALF: Vec3 = Vec3::new(0.22, 0.025, 0.22);
	const SEAT_Y: f32 = 0.475;
	const SEAT_WEIGHT: f32 = 2.4;
	const BACK_HALF: Vec3 = Vec3::new(0.22, 0.225, 0.025);
	const BACK_POS: Vec3 = Vec3::new(0.0, 0.725, -0.195);
	const BACK_WEIGHT: f32 = 1.8;

	let mut parts = Vec::with_capacity(6);

	for sign_x in [-LEG_OFFSET_XZ, LEG_OFFSET_XZ] {
		for sign_z in [-LEG_OFFSET_XZ, LEG_OFFSET_XZ] {
			parts.push(
				CompoundPart::cuboid(LEG_HALF, Vec3::new(sign_x, LEG_HALF.y, sign_z))
					.with_mass_weight(LEG_WEIGHT),
			);
		}
	}

	parts.push(
		CompoundPart::cuboid(SEAT_HALF, Vec3::new(0.0, SEAT_Y, 0.0)).with_mass_weight(SEAT_WEIGHT),
	);
	parts.push(CompoundPart::cuboid(BACK_HALF, BACK_POS).with_mass_weight(BACK_WEIGHT));

	CompoundCollider::new(parts)
}

fn step_world(world: &mut World, steps: usize) {
	for _ in 0..steps {
		step_physics(world, FIXED_DT);
	}
}

fn spawn_static_box(world: &mut World, pos: Vec3, half: Vec3) -> Entity {
	world.spawn((
		Transform3d::from_translation(pos),
		RigidBody::static_body(),
		Collider::cuboid(half),
	))
}

#[test]
fn dynamic_bodies_land_and_rest_on_triangle_mesh_collider() {
	const HILLS_SQUARES: u32 = 40;
	const HILLS_HALF: f32 = 12.0;
	const DROP_HEIGHT: f32 = 2.5;
	const MAX_CLEARANCE: f32 = 1.2;

	let mut world = World::new();
	world.spawn((
		Transform3d::IDENTITY,
		MeshCollider::new(terrain_mesh(HILLS_SQUARES, HILLS_HALF, true)),
	));

	let box_entity = world.spawn((
		Transform3d::from_xyz(-3.0, DROP_HEIGHT, 0.0),
		RigidBody::dynamic(2.0),
		Collider::cuboid(Vec3::splat(0.35)),
	));
	let sphere_entity = world.spawn((
		Transform3d::from_xyz(0.0, DROP_HEIGHT, 0.0),
		RigidBody::dynamic(1.5),
		Collider::sphere(0.3),
	));
	let capsule_entity = world.spawn((
		Transform3d::from_xyz(3.0, DROP_HEIGHT, 0.0).with_rotation(Quat::from_rotation_z(0.5)),
		RigidBody::dynamic(1.5),
		Collider::capsule(0.2, 0.35),
	));
	let stool_entity = world.spawn((
		Transform3d::from_xyz(0.0, 2.2, 3.0),
		RigidBody::dynamic(4.0),
		three_legged_stool(),
	));

	step_world(&mut world, SIX_SECOND_STEPS);

	let checks = [
		("box", box_entity, 0.15_f32),
		("sphere", sphere_entity, 0.2),
		("capsule", capsule_entity, 0.15),
		("stool", stool_entity, -0.05),
	];

	for (name, entity, min_clearance) in checks {
		let transform = world.get_component::<Transform3d>(entity).unwrap();
		let ground = terrain_height(transform.translation.x, transform.translation.z);
		let clearance = transform.translation.y - ground;
		assert!(
			clearance >= min_clearance && clearance < MAX_CLEARANCE,
			"{name} fell through or launched on mesh terrain: pos={:?}, ground={ground}",
			transform.translation
		);
	}

	verify_flat_mesh_rest_and_sleep();
}

fn verify_flat_mesh_rest_and_sleep() {
	const FLAT_SQUARES: u32 = 20;
	const FLAT_HALF: f32 = 10.0;
	const BOX_HALF: f32 = 0.3;
	const BOX_TOL: f32 = 0.02;
	const STOOL_TOL: f32 = 0.03;

	let mut world = World::new();
	world.spawn((
		Transform3d::IDENTITY,
		MeshCollider::new(terrain_mesh(FLAT_SQUARES, FLAT_HALF, false)),
	));
	let flat_box = world.spawn((
		Transform3d::from_xyz(-2.0, 1.5, 0.0),
		RigidBody::dynamic(2.0),
		Collider::cuboid(Vec3::splat(BOX_HALF)),
	));
	let flat_stool = world.spawn((
		Transform3d::from_xyz(2.0, 1.0, 0.0),
		RigidBody::dynamic(4.0),
		three_legged_stool(),
	));

	step_world(&mut world, FOUR_SECOND_STEPS);

	let box_y = world
		.get_component::<Transform3d>(flat_box)
		.unwrap()
		.translation
		.y;
	let stool_y = world
		.get_component::<Transform3d>(flat_stool)
		.unwrap()
		.translation
		.y;
	assert!(
		(box_y - BOX_HALF).abs() < BOX_TOL,
		"box on flat mesh should rest at y={BOX_HALF}, got {box_y}"
	);
	assert!(
		stool_y.abs() < STOOL_TOL,
		"3-legged stool on flat mesh should rest with base at y=0, got {stool_y}"
	);
	assert!(is_body_sleeping(&world, flat_box));
	assert!(is_body_sleeping(&world, flat_stool));
}

#[test]
fn pushed_box_on_wide_flat_box_stays_grounded_without_energy_gain() {
	const BOX_HALF: f32 = 0.4;
	const PUSH_VEL: Vec3 = Vec3::new(3.0, 0.0, 0.5);
	const FRICTION: f32 = 0.45;
	const RESTITUTION: f32 = 0.1;
	const ALLOWED_DRIFT: f32 = 0.03;
	const SPEED_MARGIN: f32 = 0.05;
	const STEPS: usize = 300;

	let mut world = World::new();
	spawn_static_box(
		&mut world,
		Vec3::new(0.0, -WIDE_FLOOR_HALF_Y, 0.0),
		Vec3::new(WIDE_FLOOR_HALF_XZ, WIDE_FLOOR_HALF_Y, WIDE_FLOOR_HALF_XZ),
	);

	let mut body = RigidBody::dynamic(2.0);
	body.friction = FRICTION;
	body.restitution = RESTITUTION;
	body.linear_velocity = PUSH_VEL;
	let initial_speed = body.linear_velocity.length();
	let box_entity = world.spawn((
		Transform3d::from_xyz(4.0, BOX_HALF, -3.0),
		body,
		Collider::cuboid(Vec3::splat(BOX_HALF)),
	));

	let mut max_y = f32::NEG_INFINITY;
	let mut min_y = f32::INFINITY;
	let mut max_speed = 0.0_f32;

	for _ in 0..STEPS {
		step_physics(&mut world, FIXED_DT);
		let transform = world.get_component::<Transform3d>(box_entity).unwrap();
		let rigid_body = world.get_component::<RigidBody>(box_entity).unwrap();
		max_y = max_y.max(transform.translation.y);
		min_y = min_y.min(transform.translation.y);
		max_speed = max_speed.max(rigid_body.linear_velocity.length());
	}

	assert!(
		max_y < BOX_HALF + ALLOWED_DRIFT && min_y > BOX_HALF - ALLOWED_DRIFT,
		"pushed box must stay grounded on wide box (min_y={min_y}, max_y={max_y})"
	);
	assert!(
		max_speed <= initial_speed + SPEED_MARGIN,
		"pushed box must not gain energy (initial={initial_speed}, max={max_speed})"
	);
	assert!(is_body_sleeping(&world, box_entity));
}

#[test]
fn chair_pushed_on_plane_rocks_settles_and_sleeps_without_trembling() {
	const CHAIR_MASS: f32 = 5.0;
	const CHAIR_FRICTION: f32 = 0.8;
	const CHAIR_BOX_HALF: Vec3 = Vec3::new(0.22, 0.45, 0.22);
	const PUSH_HEIGHT: f32 = 0.75;
	const SETTLE_TICKS: usize = 15;
	const MAX_SLEEP_SPEED: f32 = 1.0e-3;

	let mut world = World::new();
	world.spawn((Transform3d::IDENTITY, Collider::plane(Vec3::Y, 0.0)));

	let mut box_body = RigidBody::dynamic(CHAIR_MASS);
	box_body.friction = CHAIR_FRICTION;
	let chair_box = world.spawn((
		Transform3d::from_xyz(-2.0, CHAIR_BOX_HALF.y, 0.0),
		box_body,
		Collider::cuboid(CHAIR_BOX_HALF),
	));

	let mut chair_body = RigidBody::dynamic(CHAIR_MASS);
	chair_body.friction = CHAIR_FRICTION;
	let compound_chair = world.spawn((
		Transform3d::from_xyz(2.0, 0.0, 0.0),
		chair_body,
		high_backed_chair(),
	));

	step_world(&mut world, SETTLE_TICKS);
	apply_impulse_at_point(
		&mut world,
		chair_box,
		Vec3::new(1.5, 0.0, 0.0),
		Vec3::new(-2.0, PUSH_HEIGHT, 0.0),
	);
	apply_impulse_at_point(
		&mut world,
		compound_chair,
		Vec3::new(1.2, 0.0, 0.0),
		Vec3::new(2.0, PUSH_HEIGHT, 0.0),
	);

	step_world(&mut world, FOUR_SECOND_STEPS);

	for entity in [chair_box, compound_chair] {
		assert!(
			is_body_sleeping(&world, entity),
			"chair must sleep after settling"
		);
		let rigid_body = world.get_component::<RigidBody>(entity).unwrap();
		assert!(
			rigid_body.linear_velocity.length() < MAX_SLEEP_SPEED
				&& rigid_body.angular_velocity.length() < MAX_SLEEP_SPEED,
			"sleeping chair must have zero residual velocity: lin={:?} ang={:?}",
			rigid_body.linear_velocity,
			rigid_body.angular_velocity
		);
	}
}

fn spawn_stack_support(world: &mut World, support: &str) {
	const MESH_SQUARES: u32 = 16;
	const MESH_HALF: f32 = 10.0;

	match support {
		"plane" => {
			world.spawn((Transform3d::IDENTITY, Collider::plane(Vec3::Y, 0.0)));
		}
		"wide_box" => {
			spawn_static_box(
				world,
				Vec3::new(0.0, -WIDE_FLOOR_HALF_Y, 0.0),
				Vec3::new(BENCH_GRID_HALF, WIDE_FLOOR_HALF_Y, BENCH_GRID_HALF),
			);
		}
		"mesh" => {
			let floor = terrain_mesh(MESH_SQUARES, MESH_HALF, false);
			world.spawn((Transform3d::IDENTITY, MeshCollider::new(floor)));
		}
		_ => unreachable!(),
	}
}

fn verify_box_stack(count: usize, support: &str) {
	let mut world = World::new();
	spawn_stack_support(&mut world, support);

	let mut stack = Vec::with_capacity(count);

	for level in 0..count {
		let mut body = RigidBody::dynamic(1.0);
		body.friction = STACK_FRICTION;
		body.restitution = 0.0;
		let expected_y = STACK_BOX_HALF + level as f32 * (STACK_BOX_HALF * 2.0);
		let entity = world.spawn((
			Transform3d::from_xyz(0.0, expected_y, 0.0),
			body,
			Collider::cuboid(Vec3::splat(STACK_BOX_HALF)),
		));
		stack.push((entity, expected_y));
	}

	step_world(&mut world, TWELVE_SECOND_STEPS);

	for (level, (entity, expected_y)) in stack.iter().enumerate() {
		let transform = world.get_component::<Transform3d>(*entity).unwrap();
		let horiz_drift = Vec2::new(transform.translation.x, transform.translation.z).length();
		let height_err = (transform.translation.y - *expected_y).abs();
		let tilt = (transform.rotation * Vec3::Y).dot(Vec3::Y);
		assert!(
			horiz_drift < STACK_MAX_DRIFT
				&& height_err < STACK_MAX_Y_ERR
				&& tilt > STACK_MIN_TILT_DOT,
			"stack of {count} on {support} collapsed at level {level}: pos={:?}, expected_y={expected_y}",
			transform.translation
		);
		assert!(
			is_body_sleeping(&world, *entity),
			"stack of {count} on {support} should be asleep after 12s (level {level})"
		);
	}
}

#[test]
fn stacks_of_two_three_and_five_boxes_stand_stably_for_over_ten_seconds() {
	for count in [2, 3, 5] {
		for support in ["plane", "wide_box", "mesh"] {
			verify_box_stack(count, support);
		}
	}
}

fn spawn_two_box_stack(world: &mut World) -> (Entity, Entity, Entity) {
	const FLOOR_HALF_XZ: f32 = 10.0;

	let floor = spawn_static_box(
		world,
		Vec3::new(0.0, -WIDE_FLOOR_HALF_Y, 0.0),
		Vec3::new(FLOOR_HALF_XZ, WIDE_FLOOR_HALF_Y, FLOOR_HALF_XZ),
	);
	let bottom = world.spawn((
		Transform3d::from_xyz(0.0, STACK_BOX_HALF, 0.0),
		RigidBody::dynamic(1.0),
		Collider::cuboid(Vec3::splat(STACK_BOX_HALF)),
	));
	let top = world.spawn((
		Transform3d::from_xyz(0.0, STACK_BOX_HALF * 3.0, 0.0),
		RigidBody::dynamic(1.0),
		Collider::cuboid(Vec3::splat(STACK_BOX_HALF)),
	));

	(floor, bottom, top)
}

#[test]
fn sleeping_bodies_wake_on_impulse_contact_and_support_removal() {
	verify_wake_on_impulse();
	verify_wake_on_moving_contact();
	verify_wake_on_support_despawn();
	verify_wake_on_support_motion();
}

fn verify_wake_on_impulse() {
	const IMPULSE_X: f32 = 2.0;
	const MIN_SHIFT_X: f32 = 0.01;

	let mut world = World::new();
	let (_floor, bottom, top) = spawn_two_box_stack(&mut world);
	step_world(&mut world, ONE_SECOND_STEPS);
	assert!(is_body_sleeping(&world, bottom) && is_body_sleeping(&world, top));

	world
		.get_component_mut::<RigidBody>(top)
		.unwrap()
		.apply_impulse(Vec3::new(IMPULSE_X, 0.0, 0.0));
	step_physics(&mut world, FIXED_DT);
	assert!(!is_body_sleeping(&world, top));
	assert!(
		world
			.get_component::<Transform3d>(top)
			.unwrap()
			.translation
			.x > MIN_SHIFT_X
	);
}

fn verify_wake_on_moving_contact() {
	const STRIKER_SPEED: f32 = 4.0;
	const STRIKER_START_X: f32 = -0.8;

	let mut world = World::new();
	world.spawn((Transform3d::IDENTITY, Collider::plane(Vec3::Y, 0.0)));
	let target = world.spawn((
		Transform3d::from_xyz(0.0, STACK_BOX_HALF, 0.0),
		RigidBody::dynamic(1.0),
		Collider::cuboid(Vec3::splat(STACK_BOX_HALF)),
	));
	step_world(&mut world, ONE_SECOND_STEPS);
	assert!(is_body_sleeping(&world, target));

	let mut striker = RigidBody::dynamic(1.0);
	striker.linear_velocity = Vec3::new(STRIKER_SPEED, 0.0, 0.0);
	world.spawn((
		Transform3d::from_xyz(STRIKER_START_X, STACK_BOX_HALF, 0.0),
		striker,
		Collider::cuboid(Vec3::splat(STACK_BOX_HALF)),
	));
	step_world(&mut world, WAKE_CHECK_STEPS);
	assert!(!is_body_sleeping(&world, target));
	assert!(
		world
			.get_component::<Transform3d>(target)
			.unwrap()
			.translation
			.x > STACK_MAX_DRIFT
	);
}

fn verify_wake_on_support_despawn() {
	let mut world = World::new();
	let (floor, low_box, high_box) = spawn_two_box_stack(&mut world);
	step_world(&mut world, ONE_SECOND_STEPS);
	assert!(is_body_sleeping(&world, low_box) && is_body_sleeping(&world, high_box));

	world.despawn(floor);
	step_world(&mut world, WAKE_CHECK_STEPS);
	assert!(!is_body_sleeping(&world, low_box) && !is_body_sleeping(&world, high_box));
	assert!(
		world
			.get_component::<Transform3d>(low_box)
			.unwrap()
			.translation
			.y < 0.0
	);
	assert!(
		world
			.get_component::<Transform3d>(high_box)
			.unwrap()
			.translation
			.y < STACK_BOX_HALF * 2.0
	);
}

fn verify_wake_on_support_motion() {
	const DROPPED_FLOOR_Y: f32 = -3.0;

	let mut world = World::new();
	let (floor, sleeper, _top) = spawn_two_box_stack(&mut world);
	step_world(&mut world, ONE_SECOND_STEPS);
	assert!(is_body_sleeping(&world, sleeper));

	world
		.get_component_mut::<Transform3d>(floor)
		.unwrap()
		.translation
		.y = DROPPED_FLOOR_Y;
	step_world(&mut world, WAKE_CHECK_STEPS);
	assert!(!is_body_sleeping(&world, sleeper));
	assert!(
		world
			.get_component::<Transform3d>(sleeper)
			.unwrap()
			.translation
			.y < 0.0
	);
}

#[test]
fn fast_small_box_stops_against_thin_wall_without_tunneling() {
	verify_ccd_against_box_wall_in_air();
	verify_ccd_sliding_on_floor_into_box_wall();
	verify_ccd_against_thin_mesh_wall();
}

fn fast_projectile_body() -> RigidBody {
	const PROJECTILE_MASS: f32 = 0.5;
	const PROJECTILE_RESTITUTION: f32 = 0.1;

	let mut body = RigidBody::dynamic(PROJECTILE_MASS);
	body.gravity_scale = 0.0;
	body.restitution = PROJECTILE_RESTITUTION;
	body.linear_velocity = Vec3::new(FAST_LAUNCH_SPEED, 0.0, 0.0);
	body
}

fn verify_ccd_against_box_wall_in_air() {
	let mut app = GameApp::new();
	app.add_plugin(PhysicsPlugin);
	spawn_static_box(
		app.world_mut(),
		Vec3::new(1.0, 1.0, 0.0),
		Vec3::new(THIN_WALL_HALF_X, THIN_WALL_HALF_YZ, THIN_WALL_HALF_YZ),
	);
	let projectile = app.world_mut().spawn((
		Transform3d::from_xyz(0.0, 1.0, 0.0),
		fast_projectile_body(),
		Collider::cuboid(Vec3::splat(SMALL_BOX_HALF)),
	));

	let mut saw_event = false;
	let mut max_x = f32::NEG_INFINITY;

	for _ in 0..CCD_FLIGHT_STEPS {
		app.step_fixed();
		let pos_x = app
			.world()
			.get_component::<Transform3d>(projectile)
			.unwrap()
			.translation
			.x;
		max_x = max_x.max(pos_x);

		if app
			.world()
			.events::<CollisionEvent>()
			.is_some_and(|events| !events.is_empty())
		{
			saw_event = true;
		}
	}

	assert!(saw_event, "fast box impact must emit CollisionEvent");
	assert!(
		max_x < MAX_SAFE_WALL_X,
		"10 cm box at 30 m/s tunneled through 6 cm wall (max_x={max_x})"
	);
}

fn verify_ccd_sliding_on_floor_into_box_wall() {
	const SLIDE_FRICTION: f32 = 0.05;
	const SLIDER_MASS: f32 = 0.5;

	let mut world = World::new();
	world.spawn((Transform3d::IDENTITY, Collider::plane(Vec3::Y, 0.0)));
	spawn_static_box(
		&mut world,
		Vec3::new(1.0, 1.0, 0.0),
		Vec3::new(THIN_WALL_HALF_X, THIN_WALL_HALF_YZ, THIN_WALL_HALF_YZ),
	);

	let mut body = RigidBody::dynamic(SLIDER_MASS);
	body.friction = SLIDE_FRICTION;
	body.restitution = 0.0;
	body.linear_velocity = Vec3::new(FAST_LAUNCH_SPEED, 0.0, 0.0);
	let slider = world.spawn((
		Transform3d::from_xyz(0.0, SMALL_BOX_HALF, 0.0),
		body,
		Collider::cuboid(Vec3::splat(SMALL_BOX_HALF)),
	));

	let mut max_x = f32::NEG_INFINITY;

	for _ in 0..CCD_FLIGHT_STEPS {
		step_physics(&mut world, FIXED_DT);
		let pos_x = world
			.get_component::<Transform3d>(slider)
			.unwrap()
			.translation
			.x;
		max_x = max_x.max(pos_x);
	}

	assert!(
		max_x < MAX_SAFE_WALL_X,
		"sliding 10 cm box at 30 m/s tunneled through 6 cm wall (max_x={max_x})"
	);
}

fn verify_ccd_against_thin_mesh_wall() {
	let mut world = World::new();
	let wall_asset = Asset::box_mesh(
		[
			THIN_WALL_HALF_X * 2.0,
			THIN_WALL_HALF_YZ * 2.0,
			THIN_WALL_HALF_YZ * 2.0,
		],
		ProceduralMaterial::new().named("wall"),
	);
	let wall_mesh = Arc::new(TriangleMesh::new(wall_asset.pieces()).unwrap());
	world.spawn((
		Transform3d::from_xyz(1.0, 1.0, 0.0),
		MeshCollider::new(wall_mesh),
	));
	let projectile = world.spawn((
		Transform3d::from_xyz(0.0, 1.0, 0.0),
		fast_projectile_body(),
		Collider::cuboid(Vec3::splat(SMALL_BOX_HALF)),
	));

	let mut max_x = f32::NEG_INFINITY;

	for _ in 0..CCD_FLIGHT_STEPS {
		step_physics(&mut world, FIXED_DT);
		let pos_x = world
			.get_component::<Transform3d>(projectile)
			.unwrap()
			.translation
			.x;
		max_x = max_x.max(pos_x);
	}

	assert!(
		max_x < MAX_SAFE_WALL_X,
		"10 cm box at 30 m/s tunneled through 6 cm MeshCollider wall (max_x={max_x})"
	);
}

/// Specification for one tipping-fidelity test shape.
struct TippingCase {
	name: &'static str,
	mass: f32,
	spawn: fn(&mut World, f32) -> Entity,
	push_dir: Vec3,
	push_height: f32,
	inertia_com: f32,
	base_support: f32,
}

fn analytical_tipping_impulse(case: &TippingCase, com_height: f32) -> f32 {
	let radius = (com_height * com_height + case.base_support * case.base_support).sqrt();
	let inertia_pivot = case.inertia_com + case.mass * radius * radius;
	let delta_height = radius - com_height;
	(2.0 * case.mass * GRAVITY * inertia_pivot * delta_height).sqrt() / case.push_height
}

fn simulate_tips(case: &TippingCase, impulse_mag: f32) -> (bool, f32) {
	let mut world = World::new();
	let mut floor_body = RigidBody::static_body();
	floor_body.friction = TIPPING_FRICTION;
	floor_body.restitution = 0.0;
	world.spawn((
		Transform3d::IDENTITY,
		floor_body,
		Collider::plane(Vec3::Y, 0.0),
	));

	let entity = (case.spawn)(&mut world, case.mass);
	step_world(&mut world, SHORT_SETTLE_STEPS);

	let com = body_center_of_mass(&world, entity).unwrap();
	let push_point = Vec3::new(com.x, case.push_height, com.z);
	apply_impulse_at_point(&mut world, entity, case.push_dir * impulse_mag, push_point);

	let mut min_up_dot = 1.0_f32;

	for _ in 0..THREE_SECOND_STEPS {
		step_physics(&mut world, FIXED_DT);
		let transform = world.get_component::<Transform3d>(entity).unwrap();
		let up_dot = (transform.rotation * Vec3::Y).dot(Vec3::Y);
		min_up_dot = min_up_dot.min(up_dot);

		if up_dot < TIPPED_UP_DOT {
			return (true, min_up_dot);
		}
	}

	(min_up_dot < FALLBACK_TIPPED_DOT, min_up_dot)
}

fn tipping_body(mass: f32) -> RigidBody {
	let mut body = RigidBody::dynamic(mass);
	body.friction = TIPPING_FRICTION;
	body.restitution = 0.0;
	body.linear_damping = TIPPING_DAMPING;
	body.angular_damping = TIPPING_DAMPING;
	body
}

fn box_inertia_z(mass: f32, half: Vec3) -> f32 {
	mass * (half.x * half.x + half.y * half.y) / 3.0
}

fn narrow_pot_compound() -> CompoundCollider {
	const BASE_HALF: Vec3 = Vec3::new(0.11, 0.05, 0.11);
	const BODY_HALF: Vec3 = Vec3::new(0.13, 0.225, 0.13);
	const BODY_Y: f32 = 0.325;

	CompoundCollider::new([
		CompoundPart::cuboid(BASE_HALF, Vec3::new(0.0, BASE_HALF.y, 0.0)).with_mass_weight(1.0),
		CompoundPart::cuboid(BODY_HALF, Vec3::new(0.0, BODY_Y, 0.0)).with_mass_weight(2.0),
	])
}

fn wide_pot_compound() -> CompoundCollider {
	const BASE_HALF: Vec3 = Vec3::new(0.28, 0.06, 0.28);
	const RIM_HALF: Vec3 = Vec3::new(0.31, 0.11, 0.31);
	const RIM_Y: f32 = 0.23;

	CompoundCollider::new([
		CompoundPart::cuboid(BASE_HALF, Vec3::new(0.0, BASE_HALF.y, 0.0)).with_mass_weight(3.0),
		CompoundPart::cuboid(RIM_HALF, Vec3::new(0.0, RIM_Y, 0.0)).with_mass_weight(2.0),
	])
}

fn top_heavy_pedestal_compound() -> CompoundCollider {
	const COLUMN_HALF: Vec3 = Vec3::new(0.14, 0.3, 0.14);
	const TOP_HALF: Vec3 = Vec3::new(0.26, 0.06, 0.26);
	const TOP_Y: f32 = 0.66;
	const COLUMN_WEIGHT: f32 = 1.5;
	const TOP_WEIGHT: f32 = 4.5;

	CompoundCollider::new([
		CompoundPart::cuboid(COLUMN_HALF, Vec3::new(0.0, COLUMN_HALF.y, 0.0))
			.with_mass_weight(COLUMN_WEIGHT),
		CompoundPart::cuboid(TOP_HALF, Vec3::new(0.0, TOP_Y, 0.0)).with_mass_weight(TOP_WEIGHT),
	])
}

fn spawn_cube_crate(world: &mut World, mass: f32) -> Entity {
	const HALF: f32 = 0.3;
	world.spawn((
		Transform3d::from_xyz(0.0, HALF, 0.0),
		tipping_body(mass),
		Collider::cuboid(Vec3::splat(HALF)),
	))
}

fn spawn_tall_crate(world: &mut World, mass: f32) -> Entity {
	const HALF: Vec3 = Vec3::new(0.2, 0.6, 0.2);
	world.spawn((
		Transform3d::from_xyz(0.0, HALF.y, 0.0),
		tipping_body(mass),
		Collider::cuboid(HALF),
	))
}

fn spawn_flat_crate(world: &mut World, mass: f32) -> Entity {
	const HALF: Vec3 = Vec3::new(0.45, 0.18, 0.35);
	world.spawn((
		Transform3d::from_xyz(0.0, HALF.y, 0.0),
		tipping_body(mass),
		Collider::cuboid(HALF),
	))
}

fn build_tipping_cases() -> [TippingCase; 8] {
	const STOOL_MASS: f32 = 4.0;
	const CHAIR_MASS: f32 = 5.0;
	const NARROW_POT_MASS: f32 = 3.0;
	const WIDE_POT_MASS: f32 = 5.0;
	const CUBE_MASS: f32 = 8.0;
	const TALL_MASS: f32 = 10.0;
	const FLAT_MASS: f32 = 6.0;
	const PEDESTAL_MASS: f32 = 6.0;
	const CHAIR_BACK_EDGE: f32 = 0.215;

	let stool_i = three_legged_stool().inertia_tensor(STOOL_MASS);
	let chair = high_backed_chair();
	let chair_com = chair.center_of_mass();
	let chair_i = chair.inertia_tensor(CHAIR_MASS);
	let narrow_i = narrow_pot_compound().inertia_tensor(NARROW_POT_MASS);
	let wide_i = wide_pot_compound().inertia_tensor(WIDE_POT_MASS);
	let pedestal_i = top_heavy_pedestal_compound().inertia_tensor(PEDESTAL_MASS);

	[
		TippingCase {
			name: "three_legged_stool_between_legs",
			mass: STOOL_MASS,
			spawn: |world, mass| {
				world.spawn((
					Transform3d::IDENTITY,
					tipping_body(mass),
					three_legged_stool(),
				))
			},
			push_dir: Vec3::NEG_X,
			push_height: 0.47,
			inertia_com: stool_i.z_axis.z,
			base_support: 0.1,
		},
		TippingCase {
			name: "high_backed_chair",
			mass: CHAIR_MASS,
			spawn: |world, mass| {
				world.spawn((
					Transform3d::IDENTITY,
					tipping_body(mass),
					high_backed_chair(),
				))
			},
			push_dir: Vec3::NEG_Z,
			push_height: 0.85,
			inertia_com: chair_i.x_axis.x,
			base_support: (CHAIR_BACK_EDGE + chair_com.z).abs(),
		},
		TippingCase {
			name: "narrow_tall_pot",
			mass: NARROW_POT_MASS,
			spawn: |world, mass| {
				world.spawn((
					Transform3d::IDENTITY,
					tipping_body(mass),
					narrow_pot_compound(),
				))
			},
			push_dir: Vec3::X,
			push_height: 0.48,
			inertia_com: narrow_i.z_axis.z,
			base_support: 0.11,
		},
		TippingCase {
			name: "wide_squat_pot",
			mass: WIDE_POT_MASS,
			spawn: |world, mass| {
				world.spawn((
					Transform3d::IDENTITY,
					tipping_body(mass),
					wide_pot_compound(),
				))
			},
			push_dir: Vec3::X,
			push_height: 0.3,
			inertia_com: wide_i.z_axis.z,
			base_support: 0.28,
		},
		TippingCase {
			name: "standard_cube_crate",
			mass: CUBE_MASS,
			spawn: spawn_cube_crate,
			push_dir: Vec3::X,
			push_height: 0.55,
			inertia_com: box_inertia_z(CUBE_MASS, Vec3::splat(0.3)),
			base_support: 0.3,
		},
		TippingCase {
			name: "tall_narrow_crate",
			mass: TALL_MASS,
			spawn: spawn_tall_crate,
			push_dir: Vec3::X,
			push_height: 1.05,
			inertia_com: box_inertia_z(TALL_MASS, Vec3::new(0.2, 0.6, 0.2)),
			base_support: 0.2,
		},
		TippingCase {
			name: "flat_wide_crate",
			mass: FLAT_MASS,
			spawn: spawn_flat_crate,
			push_dir: Vec3::X,
			push_height: 0.34,
			inertia_com: box_inertia_z(FLAT_MASS, Vec3::new(0.45, 0.18, 0.35)),
			base_support: 0.45,
		},
		TippingCase {
			name: "top_heavy_pedestal",
			mass: PEDESTAL_MASS,
			spawn: |world, mass| {
				world.spawn((
					Transform3d::IDENTITY,
					tipping_body(mass),
					top_heavy_pedestal_compound(),
				))
			},
			push_dir: Vec3::X,
			push_height: 0.68,
			inertia_com: pedestal_i.z_axis.z,
			base_support: 0.14,
		},
	]
}

fn measure_tipping_threshold(case: &TippingCase, analytical: f32) -> f32 {
	const LOW_BRACKET: f32 = 0.4;
	const HIGH_BRACKET: f32 = 1.6;

	let mut low = analytical * LOW_BRACKET;
	let mut high = analytical * HIGH_BRACKET;
	let (low_tips, low_dot) = simulate_tips(case, low);
	let (high_tips, high_dot) = simulate_tips(case, high);
	assert!(
		!low_tips,
		"{}: should stay upright at 0.4x analytical ({low:.3}), min_up_dot={low_dot:.3}",
		case.name
	);
	assert!(
		high_tips,
		"{}: should tip at 1.6x analytical ({high:.3}), min_up_dot={high_dot:.3}",
		case.name
	);

	for _ in 0..TIPPING_BISECT_ITERS {
		let mid = f32::midpoint(low, high);

		if simulate_tips(case, mid).0 {
			high = mid;
		} else {
			low = mid;
		}
	}

	f32::midpoint(low, high)
}

#[test]
fn physical_tipping_fidelity_across_eight_distinct_shapes() {
	for case in &build_tipping_cases() {
		let mut probe_world = World::new();
		let probe_entity = (case.spawn)(&mut probe_world, case.mass);
		let com_y = body_center_of_mass(&probe_world, probe_entity).unwrap().y;
		let analytical = analytical_tipping_impulse(case, com_y);
		let simulated = measure_tipping_threshold(case, analytical);
		let rel_err = (simulated - analytical).abs() / analytical;
		eprintln!(
			"tipping {:<32} analytical={analytical:.4} simulated={simulated:.4} err={:.1}%",
			case.name,
			rel_err * 100.0
		);
		assert!(
			rel_err <= TIPPING_TOLERANCE,
			"{}: simulated {simulated:.4} vs analytical {analytical:.4} ({:.1}% > 25%)",
			case.name,
			rel_err * 100.0
		);
	}
}

fn run_determinism_scene() -> Vec<(Vec3, Quat, Vec3, Vec3)> {
	const SCENE_SQUARES: u32 = 24;
	const SCENE_HALF: f32 = 10.0;
	const BODY_COUNT: usize = 6;
	const SPACING_X: f32 = 0.9;
	const START_X: f32 = -2.5;

	let mut world = World::new();
	world.spawn((
		Transform3d::IDENTITY,
		MeshCollider::new(terrain_mesh(SCENE_SQUARES, SCENE_HALF, true)),
	));

	let mut entities = Vec::with_capacity(BODY_COUNT);

	for idx in 0..BODY_COUNT {
		let pos_x = START_X + idx as f32 * SPACING_X;
		let mut body = RigidBody::dynamic(1.5 + idx as f32 * 0.3);
		body.linear_velocity = Vec3::new(0.4, 0.0, -0.3 * (idx as f32 - 2.5));
		let entity = spawn_mixed_body(&mut world, idx, pos_x, body);
		entities.push(entity);
	}

	step_world(&mut world, THREE_SECOND_STEPS);

	entities
		.into_iter()
		.map(|entity| {
			let transform = world.get_component::<Transform3d>(entity).unwrap();
			let body = world.get_component::<RigidBody>(entity).unwrap();
			(
				transform.translation,
				transform.rotation,
				body.linear_velocity,
				body.angular_velocity,
			)
		})
		.collect()
}

fn spawn_mixed_body(world: &mut World, idx: usize, pos_x: f32, body: RigidBody) -> Entity {
	match idx % 4 {
		0 => world.spawn((
			Transform3d::from_xyz(pos_x, 2.0 + idx as f32 * 0.2, 0.0)
				.with_rotation(Quat::from_rotation_z(0.2 * idx as f32)),
			body,
			Collider::cuboid(Vec3::new(0.25, 0.3, 0.25)),
		)),
		1 => world.spawn((
			Transform3d::from_xyz(pos_x, 2.0, 0.5),
			body,
			Collider::sphere(0.25),
		)),
		2 => world.spawn((
			Transform3d::from_xyz(pos_x, 2.0, -0.5).with_rotation(Quat::from_rotation_x(0.3)),
			body,
			Collider::capsule(0.18, 0.3),
		)),
		_ => world.spawn((
			Transform3d::from_xyz(pos_x, 1.8, 0.2),
			body,
			three_legged_stool(),
		)),
	}
}

#[test]
fn physics_simulation_is_deterministic_across_repeated_runs() {
	let first = run_determinism_scene();
	let second = run_determinism_scene();
	assert_eq!(first, second, "repeated runs must be bit-for-bit identical");
}

fn spawn_benchmark_bodies(world: &mut World, bumpy: bool) -> Vec<Entity> {
	const COLS: usize = 8;
	const COL_CENTER: f32 = 3.5;
	const ROW_CENTER: f32 = 1.5;
	const GRID_STEP: f32 = 2.2;
	const DROP_BASE: f32 = 1.2;
	const DROP_STRIDE: f32 = 0.45;
	const FLAT_DROP_Y: f32 = 0.8;
	const YAW_STEP: f32 = 0.37;

	let mut bodies = Vec::with_capacity(BENCH_BODY_COUNT);

	for idx in 0..BENCH_BODY_COUNT {
		let pos_x = ((idx % COLS) as f32 - COL_CENTER) * GRID_STEP;
		let pos_z = ((idx / COLS) as f32 - ROW_CENTER) * GRID_STEP;
		let pos_y = if bumpy {
			terrain_height(pos_x, pos_z) + DROP_BASE + (idx % 4) as f32 * DROP_STRIDE
		} else {
			FLAT_DROP_Y
		};
		let transform = Transform3d::from_xyz(pos_x, pos_y, pos_z)
			.with_rotation(Quat::from_rotation_y(idx as f32 * YAW_STEP));
		let entity = spawn_bench_shape(world, idx, transform);
		bodies.push(entity);
	}

	bodies
}

fn spawn_bench_shape(world: &mut World, idx: usize, transform: Transform3d) -> Entity {
	const BOX_HALF: f32 = 0.28;
	const SPHERE_RADIUS: f32 = 0.26;
	const CAPSULE_RADIUS: f32 = 0.18;
	const CAPSULE_HALF_H: f32 = 0.28;
	const BODY_MASS: f32 = 2.0;
	const STOOL_MASS: f32 = 4.0;

	match idx % 4 {
		0 => world.spawn((
			transform,
			RigidBody::dynamic(BODY_MASS),
			Collider::cuboid(Vec3::splat(BOX_HALF)),
		)),
		1 => world.spawn((
			transform,
			RigidBody::dynamic(BODY_MASS),
			Collider::sphere(SPHERE_RADIUS),
		)),
		2 => world.spawn((
			transform,
			RigidBody::dynamic(BODY_MASS),
			Collider::capsule(CAPSULE_RADIUS, CAPSULE_HALF_H),
		)),
		_ => world.spawn((
			transform,
			RigidBody::dynamic(STOOL_MASS),
			three_legged_stool(),
		)),
	}
}

fn measure_active_20k_mesh() -> (f64, f64) {
	const MIN_GROUND_MARGIN: f32 = 0.15;
	const NS_PER_MS: f64 = 1_000_000.0;

	let mesh = terrain_mesh(BENCH_GRID_SQUARES, BENCH_GRID_HALF, true);
	assert_eq!(mesh.triangle_count(), BENCH_TRIANGLES);

	let mut world = World::new();
	world.spawn((Transform3d::IDENTITY, MeshCollider::new(mesh)));
	let bodies = spawn_benchmark_bodies(&mut world, true);

	let mut step_nanos = Vec::with_capacity(THREE_SECOND_STEPS);

	for _ in 0..THREE_SECOND_STEPS {
		let started = Instant::now();
		step_physics(&mut world, FIXED_DT);
		step_nanos.push(started.elapsed().as_nanos());
	}

	for &entity in &bodies {
		let transform = world.get_component::<Transform3d>(entity).unwrap();
		let ground = terrain_height(transform.translation.x, transform.translation.z);
		assert!(
			transform.translation.y >= ground - MIN_GROUND_MARGIN,
			"body fell through 20k-triangle mesh: pos={:?}, ground={ground}",
			transform.translation
		);
	}

	let mean_ms = (step_nanos.iter().sum::<u128>() as f64 / step_nanos.len() as f64) / NS_PER_MS;
	step_nanos.sort_unstable();
	let median_ms = step_nanos[step_nanos.len() / 2] as f64 / NS_PER_MS;
	(median_ms, mean_ms)
}

fn measure_sleeping_20k_mesh() -> f64 {
	const US_PER_SEC: f64 = 1_000_000.0;

	let mesh = terrain_mesh(BENCH_GRID_SQUARES, BENCH_GRID_HALF, false);
	assert_eq!(mesh.triangle_count(), BENCH_TRIANGLES);

	let mut world = World::new();
	world.spawn((Transform3d::IDENTITY, MeshCollider::new(mesh)));
	let bodies = spawn_benchmark_bodies(&mut world, false);

	step_world(&mut world, FOUR_SECOND_STEPS);

	let asleep_count = bodies
		.iter()
		.filter(|&&entity| is_body_sleeping(&world, entity))
		.count();
	assert_eq!(
		asleep_count, BENCH_BODY_COUNT,
		"all {BENCH_BODY_COUNT} bodies on flat 20k mesh must be asleep (asleep={asleep_count})"
	);

	let started = Instant::now();

	for _ in 0..SLEEP_BENCH_STEPS {
		step_physics(&mut world, FIXED_DT);
	}

	let elapsed_us = started.elapsed().as_secs_f64() * US_PER_SEC;
	elapsed_us / (SLEEP_BENCH_STEPS as f64 * BENCH_BODY_COUNT as f64)
}

#[test]
fn perf_32_bodies_on_20k_triangle_mesh_active_and_asleep() {
	let (active_median_ms, active_mean_ms) = measure_active_20k_mesh();
	let asleep_us_per_body = measure_sleeping_20k_mesh();

	eprintln!(
		"perf 32 bodies / 20k tris: active_median={active_median_ms:.4} ms/step, active_mean={active_mean_ms:.4} ms/step, asleep={asleep_us_per_body:.4} us/body/step"
	);

	#[cfg(not(debug_assertions))]
	{
		assert!(
			active_median_ms < BENCH_ACTIVE_BUDGET_MS,
			"active step median {active_median_ms:.4} ms exceeded {BENCH_ACTIVE_BUDGET_MS} ms budget"
		);
		assert!(
			asleep_us_per_body < BENCH_SLEEP_BUDGET_US,
			"sleeping body cost {asleep_us_per_body:.4} us/body exceeded {BENCH_SLEEP_BUDGET_US} us budget"
		);
	}
}
