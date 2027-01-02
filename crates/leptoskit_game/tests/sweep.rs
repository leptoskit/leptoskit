//! Core geometry, anti-tunneling, velocity, and hit-ordering tests for
//! continuous swept tool hit detection.

use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_game::Collider;
use leptoskit_game::Entity;
use leptoskit_game::MeshCollider;
use leptoskit_game::SurfaceMaterial;
use leptoskit_game::SweepQuery;
use leptoskit_game::ToolShape;
use leptoskit_game::Transform3d;
use leptoskit_game::TriangleMesh;
use leptoskit_game::World;
use leptoskit_game::sweep_all;
use leptoskit_game::sweep_first;

/// Standard 60 Hz simulation step duration in seconds.
const TICK_DT: f32 = 1.0 / 60.0;

/// Tight positional and timing tolerance for exact analytic checks.
const EXACT_EPS: f32 = 1.0e-3;

/// Unit-normal and high-precision timing tolerance.
const UNIT_EPS: f32 = 1.0e-4;

/// Half-width of a thin 2 cm target strip or box.
const THIN_HALF: f32 = 0.01;

/// Full width of a thin 2 cm mesh target.
const THIN_WIDTH: f32 = 0.02;

fn named_mat(name: &str) -> ProceduralMaterial {
	ProceduralMaterial::new().named(name)
}

fn mesh_collider(models: &[Asset]) -> MeshCollider {
	let mesh = TriangleMesh::new(models.iter().flat_map(Asset::pieces)).unwrap();
	MeshCollider::new(Arc::new(mesh))
}

#[test]
fn point_sweep_hits_sphere_and_plane_accurately() {
	const SPHERE_X: f32 = 2.0;
	const SPHERE_R: f32 = 0.5;
	const TIP_R: f32 = 0.1;
	const TRAVEL_X: f32 = 4.0;
	const EXPECTED_T: f32 = 1.4 / 4.0;
	const SPEED_EPS: f32 = 1.0e-2;
	const DROP_Y: f32 = 2.0;
	const BALL_R: f32 = 0.2;
	const PLANE_T: f32 = 1.8 / 4.0;

	let mut world = World::new();
	let sphere = world.spawn((
		Transform3d::from_xyz(SPHERE_X, 0.0, 0.0),
		Collider::sphere(SPHERE_R),
		SurfaceMaterial::new("stone"),
	));
	let query = SweepQuery::from_point(Vec3::ZERO, Vec3::new(TRAVEL_X, 0.0, 0.0), TIP_R, TICK_DT);
	let hit = sweep_first(&world, &query).expect("sphere hit");

	assert_eq!(hit.entity, sphere);
	assert!((hit.t - EXPECTED_T).abs() < EXACT_EPS, "t={}", hit.t);
	assert!((hit.point - Vec3::new(SPHERE_X - SPHERE_R, 0.0, 0.0)).length() < EXACT_EPS);
	assert!((hit.normal - Vec3::NEG_X).length() < EXACT_EPS);
	assert_eq!(hit.material.as_deref(), Some("stone"));
	assert!((hit.speed - TRAVEL_X / TICK_DT).abs() < SPEED_EPS);
	assert_eq!(hit.triangle, None);

	let mut plane_world = World::new();
	let floor = plane_world.spawn((
		Transform3d::IDENTITY,
		Collider::plane(Vec3::Y, 0.0),
		SurfaceMaterial::new("earth"),
	));
	let plane_query = SweepQuery::from_point(
		Vec3::new(1.0, DROP_Y, 1.0),
		Vec3::new(1.0, -DROP_Y, 1.0),
		BALL_R,
		TICK_DT,
	);
	let plane_hit = sweep_first(&plane_world, &plane_query).expect("plane hit");

	assert_eq!(plane_hit.entity, floor);
	assert!((plane_hit.t - PLANE_T).abs() < UNIT_EPS);
	assert!((plane_hit.point - Vec3::new(1.0, 0.0, 1.0)).length() < UNIT_EPS);
	assert!((plane_hit.normal - Vec3::Y).length() < UNIT_EPS);
	assert_eq!(plane_hit.material.as_deref(), Some("earth"));
}

#[test]
fn point_sweep_hits_rotated_box_and_respects_rounded_corners() {
	const BOX_Z: f32 = -3.0;
	const BOX_YAW: f32 = 0.5;
	const BOX_HALF: f32 = 0.5;
	const TIP_OFFSET_Z: f32 = -0.2;
	const TIP_R: f32 = 0.05;
	const SWEEP_END_Z: f32 = -5.0;
	const CORNER_OFFSET: f32 = 0.66;
	const CORNER_R: f32 = 0.20;
	const SWEEP_SPAN: f32 = 2.0;
	const MIN_FACE_Z: f32 = 0.4;

	let mut world = World::new();
	let box_entity = world.spawn((
		Transform3d::from_xyz(0.0, 0.0, BOX_Z).with_rotation(Quat::from_rotation_y(BOX_YAW)),
		Collider::cuboid(Vec3::splat(BOX_HALF)),
		SurfaceMaterial::new("timber"),
	));
	let tip = ToolShape::point(Vec3::new(0.0, 0.0, TIP_OFFSET_Z), TIP_R);
	let query = SweepQuery::from_poses(
		tip,
		Transform3d::IDENTITY,
		Transform3d::from_xyz(0.0, 0.0, SWEEP_END_Z),
		TICK_DT,
	);
	let hit = sweep_first(&world, &query).expect("rotated box hit");

	assert_eq!(hit.entity, box_entity);
	assert!((hit.normal.length() - 1.0).abs() < UNIT_EPS);
	assert!(hit.normal.z > MIN_FACE_Z);
	assert_eq!(hit.material.as_deref(), Some("timber"));

	let mut corner_world = World::new();
	corner_world.spawn((
		Transform3d::IDENTITY,
		Collider::cuboid(Vec3::splat(BOX_HALF)),
	));
	let miss_query = SweepQuery::from_point(
		Vec3::new(CORNER_OFFSET, CORNER_OFFSET, -SWEEP_SPAN),
		Vec3::new(CORNER_OFFSET, CORNER_OFFSET, SWEEP_SPAN),
		CORNER_R,
		TICK_DT,
	);

	assert!(sweep_first(&corner_world, &miss_query).is_none());
}

#[test]
fn point_sweep_hits_capsule_wall_and_endcap() {
	const CAP_R: f32 = 0.25;
	const CAP_HALF_H: f32 = 0.5;
	const TOP_CAP_Y: f32 = 1.75;
	const TOP_START_Y: f32 = 3.0;
	const TIP_R: f32 = 0.05;
	const SPAN_X: f32 = 2.0;

	let mut world = World::new();
	let cap = world.spawn((
		Transform3d::from_xyz(0.0, 1.0, 0.0),
		Collider::capsule(CAP_R, CAP_HALF_H),
		SurfaceMaterial::new("leather"),
	));
	let wall_query = SweepQuery::from_point(
		Vec3::new(-SPAN_X, 1.0, 0.0),
		Vec3::new(SPAN_X, 1.0, 0.0),
		0.0,
		TICK_DT,
	);
	let wall_hit = sweep_first(&world, &wall_query).expect("capsule wall hit");

	assert_eq!(wall_hit.entity, cap);
	assert!((wall_hit.point - Vec3::new(-CAP_R, 1.0, 0.0)).length() < EXACT_EPS);
	assert!((wall_hit.normal - Vec3::NEG_X).length() < EXACT_EPS);

	let top_query =
		SweepQuery::from_point(Vec3::new(0.0, TOP_START_Y, 0.0), Vec3::ZERO, TIP_R, TICK_DT);
	let top_hit = sweep_first(&world, &top_query).expect("capsule top cap hit");

	assert_eq!(top_hit.entity, cap);
	assert!((top_hit.point - Vec3::new(0.0, TOP_CAP_Y, 0.0)).length() < EXACT_EPS);
	assert!((top_hit.normal - Vec3::Y).length() < EXACT_EPS);
}

/// Computes the exact leading-edge normalized contact time for a radial blade
/// swinging into a rotated 2 cm target centered at `(angle_frac, lever_r)`.
fn thin_target_expected_t(angle_frac: f32, lever_r: f32, tool_r: f32, swing_angle: f32) -> f32 {
	let target_theta = swing_angle * angle_frac;
	let inner_r = lever_r - THIN_HALF;
	let corner_r = inner_r.hypot(THIN_HALF);
	let lead = THIN_HALF.atan2(inner_r) + (tool_r / corner_r).asin();
	(target_theta - lead) / swing_angle
}

#[test]
fn fast_rotational_swings_never_tunnel_through_thin_2cm_boxes() {
	const SWING_DEG: f32 = 140.0;
	const BLADE_R: f32 = 0.008;
	const BOX_HALF_H: f32 = 0.4;
	const TIME_TOL: f32 = 0.015;
	const CASES: [(f32, f32); 5] = [
		(0.15, 0.12),
		(0.35, 0.50),
		(0.50, 0.85),
		(0.72, 0.95),
		(0.90, 0.40),
	];

	let swing_angle = SWING_DEG.to_radians();
	let from = Transform3d::IDENTITY;
	let to = Transform3d::from_rotation(Quat::from_rotation_y(swing_angle));

	for (angle_frac, lever_r) in CASES {
		let target_rot = Quat::from_rotation_y(swing_angle * angle_frac);
		let target_tf = Transform3d::from_translation(target_rot * Vec3::new(lever_r, 0.0, 0.0))
			.with_rotation(target_rot);
		let mut world = World::new();
		let thin_box = world.spawn((
			target_tf,
			Collider::cuboid(Vec3::new(THIN_HALF, BOX_HALF_H, THIN_HALF)),
			SurfaceMaterial::new("reed"),
		));

		for (shape, tool_r) in [
			(ToolShape::edge(Vec3::ZERO, Vec3::X), 0.0),
			(ToolShape::segment(Vec3::ZERO, Vec3::X, BLADE_R), BLADE_R),
		] {
			let expected_t = thin_target_expected_t(angle_frac, lever_r, tool_r, swing_angle);
			let hit = sweep_first(&world, &SweepQuery::from_poses(shape, from, to, TICK_DT))
				.expect("thin box must not tunnel");

			assert_eq!(hit.entity, thin_box);
			assert!((hit.t - expected_t).abs() < TIME_TOL);
			assert_eq!(hit.material.as_deref(), Some("reed"));
		}
	}
}

#[test]
fn fast_rotational_swings_never_tunnel_through_thin_2cm_meshes() {
	const SWING_DEG: f32 = 140.0;
	const BLADE_R: f32 = 0.008;
	const STRIP_H: f32 = 0.8;
	const TIME_TOL: f32 = 0.015;
	const CASES: [(f32, f32); 5] = [
		(0.15, 0.12),
		(0.35, 0.50),
		(0.50, 0.85),
		(0.72, 0.95),
		(0.90, 0.40),
	];

	let swing_angle = SWING_DEG.to_radians();
	let from = Transform3d::IDENTITY;
	let to = Transform3d::from_rotation(Quat::from_rotation_y(swing_angle));

	for (angle_frac, lever_r) in CASES {
		let target_rot = Quat::from_rotation_y(swing_angle * angle_frac);
		let target_tf = Transform3d::from_translation(target_rot * Vec3::new(lever_r, 0.0, 0.0))
			.with_rotation(target_rot);
		let mut world = World::new();
		let strip = Asset::box_mesh([THIN_WIDTH, STRIP_H, THIN_WIDTH], named_mat("bamboo"));
		let thin_mesh = world.spawn((target_tf, mesh_collider(&[strip])));

		for (shape, tool_r) in [
			(ToolShape::edge(Vec3::ZERO, Vec3::X), 0.0),
			(ToolShape::segment(Vec3::ZERO, Vec3::X, BLADE_R), BLADE_R),
			(
				ToolShape::point(Vec3::new(lever_r, 0.0, 0.0), BLADE_R),
				BLADE_R,
			),
		] {
			let expected_t = thin_target_expected_t(angle_frac, lever_r, tool_r, swing_angle);
			let hit = sweep_first(&world, &SweepQuery::from_poses(shape, from, to, TICK_DT))
				.expect("thin mesh must not tunnel");

			assert_eq!(hit.entity, thin_mesh);
			assert!((hit.t - expected_t).abs() < TIME_TOL);
			assert_eq!(hit.material.as_deref(), Some("bamboo"));
			assert!(hit.triangle.is_some());
		}
	}
}

#[test]
fn offset_head_capsule_head_and_offset_blade_respect_active_region() {
	const HEAD_OFFSET: f32 = 0.90;
	const HEAD_R: f32 = 0.08;
	const HEAD_CAPSULE_HALF: f32 = 0.15;
	const HEAD_CAPSULE_R: f32 = 0.06;
	const SHAFT_POS: f32 = 0.25;
	const SHAFT_TARGET_R: f32 = 0.05;
	const ARC_POS: f32 = 0.64;
	const HEAD_TARGET_R: f32 = 0.06;
	const HIGH_TARGET_R: f32 = 0.03;
	const HIGH_Y: f32 = 0.16;
	const POLE_START: f32 = 0.6;
	const POLE_END: f32 = 1.1;
	const POLE_R: f32 = 0.02;

	let from = Transform3d::IDENTITY;
	let to = Transform3d::from_rotation(Quat::from_rotation_y(FRAC_PI_2));

	let mut world = World::new();
	let shaft_target = world.spawn((
		Transform3d::from_xyz(SHAFT_POS, 0.0, -SHAFT_POS),
		Collider::sphere(SHAFT_TARGET_R),
	));
	let head_target = world.spawn((
		Transform3d::from_xyz(ARC_POS, 0.0, -ARC_POS),
		Collider::sphere(HEAD_TARGET_R),
		SurfaceMaterial::new("clay"),
	));

	let head = ToolShape::head(Vec3::new(HEAD_OFFSET, 0.0, 0.0), HEAD_R);
	let hit = sweep_first(&world, &SweepQuery::from_poses(head, from, to, TICK_DT))
		.expect("head hits outer target");

	assert_eq!(hit.entity, head_target);
	assert_ne!(hit.entity, shaft_target);
	assert_eq!(hit.material.as_deref(), Some("clay"));

	let pole_blade = ToolShape::segment(
		Vec3::new(POLE_START, 0.0, 0.0),
		Vec3::new(POLE_END, 0.0, 0.0),
		POLE_R,
	);
	let pole_hit = sweep_first(
		&world,
		&SweepQuery::from_poses(pole_blade, from, to, TICK_DT),
	)
	.expect("offset blade hits outer target");

	assert_eq!(pole_hit.entity, head_target);

	let mut high_world = World::new();
	let high_target = high_world.spawn((
		Transform3d::from_xyz(ARC_POS, HIGH_Y, -ARC_POS),
		Collider::sphere(HIGH_TARGET_R),
	));

	assert!(
		sweep_first(
			&high_world,
			&SweepQuery::from_poses(head, from, to, TICK_DT)
		)
		.is_none()
	);

	let tall_head = ToolShape::head_capsule(
		Vec3::new(HEAD_OFFSET, 0.0, 0.0),
		Vec3::Y,
		HEAD_CAPSULE_HALF,
		HEAD_CAPSULE_R,
	);
	let cap_hit = sweep_first(
		&high_world,
		&SweepQuery::from_poses(tall_head, from, to, TICK_DT),
	)
	.expect("capsule head hits elevated target");

	assert_eq!(cap_hit.entity, high_target);
}

#[test]
fn lever_arm_impact_speed_matches_angular_velocity() {
	const SWING_DT: f32 = 0.05;
	const SWING_DEG: f32 = 120.0;
	const HIT_DEG: f32 = 60.0;
	const BLADE_LEN: f32 = 1.2;
	const NEAR_LEVER: f32 = 0.35;
	const FAR_LEVER: f32 = 0.95;
	const SPEED_RATIO_MIN: f32 = 2.5;
	const SPEED_TOL: f32 = 0.1;
	const DIR_DOT_MIN: f32 = 0.99;
	const TARGET_HALF: Vec3 = Vec3::new(0.005, 0.3, 0.002);

	let swing_angle = SWING_DEG.to_radians();
	let omega_y = swing_angle / SWING_DT;
	let blade = ToolShape::edge(Vec3::ZERO, Vec3::new(BLADE_LEN, 0.0, 0.0));
	let from = Transform3d::IDENTITY;
	let to = Transform3d::from_rotation(Quat::from_rotation_y(swing_angle));
	let hit_theta = HIT_DEG.to_radians();
	let radial = Quat::from_rotation_y(hit_theta) * Vec3::X;
	let expected_tangent = Vec3::Y.cross(radial).normalize();

	let measure = |lever: f32| {
		let mut world = World::new();
		world.spawn((
			Transform3d::from_translation(radial * lever)
				.with_rotation(Quat::from_rotation_y(hit_theta)),
			Collider::cuboid(TARGET_HALF),
		));
		sweep_first(&world, &SweepQuery::from_poses(blade, from, to, SWING_DT)).unwrap()
	};

	let near_hit = measure(NEAR_LEVER);
	let far_hit = measure(FAR_LEVER);
	let expected_near = near_hit.point.length() * omega_y;
	let expected_far = far_hit.point.length() * omega_y;

	assert!((near_hit.speed - expected_near).abs() < SPEED_TOL);
	assert!((far_hit.speed - expected_far).abs() < SPEED_TOL);
	assert!(far_hit.speed > near_hit.speed * SPEED_RATIO_MIN);
	assert!(far_hit.velocity.normalize().dot(expected_tangent) > DIR_DOT_MIN);
}

#[test]
fn combined_linear_angular_and_antipodal_quaternion_velocities_are_exact() {
	const SWING_DT: f32 = 0.05;
	const SWING_DEG: f32 = 120.0;
	const HIT_DEG: f32 = 60.0;
	const BLADE_LEN: f32 = 1.2;
	const DASH_Z: f32 = -0.5;
	const HALF_STEP: f32 = 0.5;
	const MID_LEVER: f32 = 0.8;
	const VEL_TOL: f32 = 0.15;
	const ANTI_TIME_EPS: f32 = 1.0e-5;
	const DASH_TARGET_HALF: Vec3 = Vec3::new(0.01, 0.4, 0.005);
	const ANTI_TARGET_HALF: Vec3 = Vec3::new(0.005, 0.3, 0.002);

	let swing_angle = SWING_DEG.to_radians();
	let omega_y = swing_angle / SWING_DT;
	let blade = ToolShape::edge(Vec3::ZERO, Vec3::new(BLADE_LEN, 0.0, 0.0));
	let from = Transform3d::IDENTITY;
	let to = Transform3d::from_rotation(Quat::from_rotation_y(swing_angle));
	let hit_theta = HIT_DEG.to_radians();
	let radial = Quat::from_rotation_y(hit_theta) * Vec3::X;

	let dash = Vec3::new(0.0, 0.0, DASH_Z);
	let to_dash =
		Transform3d::from_translation(dash).with_rotation(Quat::from_rotation_y(swing_angle));
	let mut dash_world = World::new();
	let target_pos = dash * HALF_STEP + radial * MID_LEVER;
	dash_world.spawn((
		Transform3d::from_translation(target_pos).with_rotation(Quat::from_rotation_y(hit_theta)),
		Collider::cuboid(DASH_TARGET_HALF),
	));
	let dash_hit = sweep_first(
		&dash_world,
		&SweepQuery::from_poses(blade, from, to_dash, SWING_DT),
	)
	.expect("combined motion hit");
	let pivot_at_t = dash * dash_hit.t;
	let expected_vel =
		dash / SWING_DT + Vec3::new(0.0, omega_y, 0.0).cross(dash_hit.point - pivot_at_t);

	assert!((dash_hit.velocity - expected_vel).length() < VEL_TOL);

	let to_neg = Transform3d {
		rotation: -to.rotation,
		..to
	};
	let mut anti_world = World::new();
	anti_world.spawn((
		Transform3d::from_translation(radial * MID_LEVER)
			.with_rotation(Quat::from_rotation_y(hit_theta)),
		Collider::cuboid(ANTI_TARGET_HALF),
	));
	let pos_hit = sweep_first(
		&anti_world,
		&SweepQuery::from_poses(blade, from, to, SWING_DT),
	)
	.expect("positive quat hit");
	let neg_hit = sweep_first(
		&anti_world,
		&SweepQuery::from_poses(blade, from, to_neg, SWING_DT),
	)
	.expect("antipodal quat hit");

	assert!((pos_hit.t - neg_hit.t).abs() < ANTI_TIME_EPS);
	assert!((pos_hit.speed - neg_hit.speed).abs() < UNIT_EPS);
}

#[test]
fn direct_world_segment_endpoints_interpolate_velocity_along_segment() {
	const SEG_DT: f32 = 0.02;
	const TARGET_X: f32 = 0.6;
	const TARGET_Z: f32 = -0.5;
	const TARGET_R: f32 = 0.05;
	const BLADE_R: f32 = 0.01;
	const EXPECTED_VZ: f32 = -30.0;
	const VEL_TOL: f32 = 4.0;
	const MIN_SPEED: f32 = 25.0;
	const MAX_SPEED: f32 = 35.0;

	let mut world = World::new();
	let target = world.spawn((
		Transform3d::from_xyz(TARGET_X, 0.0, TARGET_Z),
		Collider::sphere(TARGET_R),
	));
	let query = SweepQuery::from_segment(
		Vec3::ZERO,
		Vec3::X,
		Vec3::ZERO,
		Vec3::new(1.0, 0.0, -1.0),
		BLADE_R,
		SEG_DT,
	);
	let hit = sweep_first(&world, &query).expect("segment sweep hit");

	assert_eq!(hit.entity, target);
	assert!((hit.velocity.z - EXPECTED_VZ).abs() < VEL_TOL);
	assert!(hit.speed > MIN_SPEED && hit.speed < MAX_SPEED);
}

#[test]
fn earliest_hit_ordering_and_sweep_all_across_primitives_and_meshes() {
	const SWEEP_END_X: f32 = 6.0;
	const REV_START_X: f32 = 4.9;
	const HALF_SPAN_Y: f32 = 0.1;
	const TOOL_R: f32 = 0.05;
	const PRIM_R: f32 = 0.2;
	const CAP_HALF_H: f32 = 0.5;
	const DUAL_SPHERE_R: f32 = 0.3;
	const WALL_SIZE: [f32; 3] = [0.2, 2.0, 2.0];
	const X_MESH: f32 = 2.0;
	const X_BOX: f32 = 3.0;
	const X_CAP: f32 = 4.0;
	const PLANE_OFFSET: f32 = -5.0;

	let mut world = World::new();
	let sphere_ent = world.spawn((
		Transform3d::from_xyz(1.0, 0.0, 0.0),
		Collider::sphere(PRIM_R),
		SurfaceMaterial::new("glass"),
	));
	let wall_asset = Asset::box_mesh(WALL_SIZE, named_mat("brick"));
	let mesh_ent = world.spawn((
		Transform3d::from_xyz(X_MESH, 0.0, 0.0),
		mesh_collider(&[wall_asset]),
	));
	let box_ent = world.spawn((
		Transform3d::from_xyz(X_BOX, 0.0, 0.0),
		Collider::cuboid(Vec3::splat(PRIM_R)),
		SurfaceMaterial::new("iron"),
	));
	let cap_ent = world.spawn((
		Transform3d::from_xyz(X_CAP, 0.0, 0.0),
		Collider::capsule(PRIM_R, CAP_HALF_H),
		SurfaceMaterial::new("wood"),
	));
	let plane_ent = world.spawn((
		Transform3d::IDENTITY,
		Collider::plane(Vec3::NEG_X, PLANE_OFFSET),
		SurfaceMaterial::new("bedrock"),
	));

	let forward = SweepQuery::from_segment(
		Vec3::new(0.0, -HALF_SPAN_Y, 0.0),
		Vec3::new(0.0, HALF_SPAN_Y, 0.0),
		Vec3::new(SWEEP_END_X, -HALF_SPAN_Y, 0.0),
		Vec3::new(SWEEP_END_X, HALF_SPAN_Y, 0.0),
		TOOL_R,
		TICK_DT,
	);
	let first = sweep_first(&world, &forward).expect("earliest hit");
	let all = sweep_all(&world, &forward);
	let entities: Vec<Entity> = all.iter().map(|hit| hit.entity).collect();

	assert_eq!(first.entity, sphere_ent);
	assert_eq!(first.material.as_deref(), Some("glass"));
	assert_eq!(
		entities,
		vec![sphere_ent, mesh_ent, box_ent, cap_ent, plane_ent]
	);
	assert_eq!(all[0], first);
	assert_eq!(all[1].material.as_deref(), Some("brick"));
	assert!(all[1].triangle.is_some());

	for pair in all.windows(2) {
		assert!(pair[0].t < pair[1].t);
	}

	let reverse = SweepQuery::from_point(
		Vec3::new(REV_START_X, 0.0, 0.0),
		Vec3::ZERO,
		TOOL_R,
		TICK_DT,
	);
	let rev_all = sweep_all(&world, &reverse);
	let rev_entities: Vec<Entity> = rev_all.iter().map(|hit| hit.entity).collect();

	assert_eq!(rev_entities, vec![cap_ent, box_ent, mesh_ent, sphere_ent]);
	assert_eq!(sweep_first(&world, &reverse), rev_all.first().cloned());

	world.insert_component(mesh_ent, Collider::sphere(DUAL_SPHERE_R));
	let deduped = sweep_all(&world, &forward);
	let mesh_hits: Vec<_> = deduped
		.iter()
		.filter(|hit| hit.entity == mesh_ent)
		.collect();

	assert_eq!(mesh_hits.len(), 1);
	assert_eq!(mesh_hits[0].triangle, None);
}
