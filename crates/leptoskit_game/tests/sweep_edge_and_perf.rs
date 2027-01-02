//! Filtering, material propagation, degenerate/NaN safety, determinism, and
//! 50-sweep / 20,000-triangle performance benchmark tests for swept tools.

use std::f32::consts::FRAC_PI_2;
use std::f32::consts::PI;
use std::sync::Arc;
use std::time::Instant;

use glam::Quat;
use glam::Vec2;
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
use leptoskit_game::sweep_all_with_material;
use leptoskit_game::sweep_first;
use leptoskit_game::sweep_first_with_material;

/// Standard 60 Hz simulation step duration in seconds.
const TICK_DT: f32 = 1.0 / 60.0;

/// Tight positional and timing tolerance.
const EXACT_EPS: f32 = 1.0e-3;

/// Half-width of a thin 2 cm target.
const THIN_HALF: f32 = 0.01;

/// Number of simultaneous fast sweeps exercised in the performance budget test.
const PERF_SWEEP_COUNT: u32 = 50;

/// Grid subdivisions per side yielding 20,000 triangles (`2 * 100 * 100`).
const PERF_GRID_SQUARES: u32 = 100;

/// Expected triangle count of the benchmark terrain mesh.
const PERF_TRI_COUNT: usize = 20_000;

/// Number of benchmark batches averaged for median timing.
const PERF_BATCHES: usize = 40;

/// Release performance budget in microseconds (`0.5 ms`).
#[cfg(not(debug_assertions))]
const PERF_BUDGET_US: f64 = 500.0;

fn named_mat(name: &str) -> ProceduralMaterial {
	ProceduralMaterial::new().named(name)
}

fn mesh_collider(models: &[Asset]) -> MeshCollider {
	let mesh = TriangleMesh::new(models.iter().flat_map(Asset::pieces)).unwrap();
	MeshCollider::new(Arc::new(mesh))
}

/// Builds a `squares × squares` triangulated terrain grid (`2 * squares^2`
/// triangles) centered on the origin spanning `[-half, +half]` on X and Z.
fn grid_mesh(squares: u32, half: f32, material: &str) -> Asset {
	const AMP_X: f32 = 0.35;
	const AMP_Z: f32 = 0.25;
	const FREQ_X: f32 = 0.25;
	const FREQ_Z: f32 = 0.30;

	let row = squares + 1;
	let span = half * 2.0;
	let coord = |idx: u32| idx as f32 / squares as f32 * span - half;
	let points: Vec<Vec3> = (0..row * row)
		.map(|idx| {
			let pos_x = coord(idx % row);
			let pos_z = coord(idx / row);
			let pos_y = (pos_x * FREQ_X).sin() * AMP_X + (pos_z * FREQ_Z).cos() * AMP_Z;
			Vec3::new(pos_x, pos_y, pos_z)
		})
		.collect();
	let indices: Vec<u32> = (0..row * row)
		.filter(|idx| idx % row < squares && idx / row < squares)
		.flat_map(|idx| [0, row, row + 1, 0, row + 1, 1].map(|off| idx + off))
		.collect();
	let normals = vec![Vec3::Y; points.len()];
	let uvs = vec![Vec2::ZERO; points.len()];

	Asset::from_mesh_data(
		"terrain",
		&points,
		&normals,
		&uvs,
		&indices,
		named_mat(material),
	)
}

#[test]
fn wielder_ignore_layers_sensors_and_material_precedence() {
	const EXTRA_IGNORED: usize = 5;
	const LAYER_TWO: u32 = 0b10;
	const LAYER_THREE: u32 = 0b100;
	const WIELDER_R: f32 = 0.35;
	const WIELDER_HALF_H: f32 = 0.6;
	const IGNORED_BASE_X: f32 = 0.5;
	const IGNORED_STEP_X: f32 = 0.1;
	const IGNORED_R: f32 = 0.15;
	const SENSOR_X: f32 = 1.5;
	const SENSOR_HALF: f32 = 0.2;
	const TAGGED_X: f32 = 2.5;
	const UNTAGGED_X: f32 = 3.5;
	const SWEEP_END_X: f32 = 4.0;
	const TIP_R: f32 = 0.05;
	const WALL_SIZE: [f32; 3] = [0.2, 1.0, 1.0];

	let mut world = World::new();
	let wielder = world.spawn((
		Transform3d::IDENTITY,
		Collider::capsule(WIELDER_R, WIELDER_HALF_H),
	));
	let extra_ignored: Vec<Entity> = (0..EXTRA_IGNORED)
		.map(|idx| {
			let pos_x = IGNORED_BASE_X + idx as f32 * IGNORED_STEP_X;
			world.spawn((
				Transform3d::from_xyz(pos_x, 0.0, 0.0),
				Collider::sphere(IGNORED_R),
			))
		})
		.collect();

	let sensor = world.spawn((
		Transform3d::from_xyz(SENSOR_X, 0.0, 0.0),
		Collider::cuboid(Vec3::splat(SENSOR_HALF)).sensor(),
		SurfaceMaterial::new("trigger"),
	));
	let tagged = Asset::box_mesh(WALL_SIZE, named_mat("iron"));
	let target_mesh = world.spawn((
		Transform3d::from_xyz(TAGGED_X, 0.0, 0.0),
		mesh_collider(&[tagged]).on_layers(LAYER_TWO),
		SurfaceMaterial::new("fallback"),
	));
	let untagged = Asset::box_mesh(WALL_SIZE, ProceduralMaterial::new());
	let target_untagged = world.spawn((
		Transform3d::from_xyz(UNTAGGED_X, 0.0, 0.0),
		mesh_collider(&[untagged]).on_layers(LAYER_THREE),
		SurfaceMaterial::new("clay"),
	));

	let base = SweepQuery::from_point(Vec3::ZERO, Vec3::new(SWEEP_END_X, 0.0, 0.0), TIP_R, TICK_DT)
		.ignore(wielder)
		.ignore_entities(extra_ignored);

	let hit = sweep_first(&world, &base).expect("hits target_mesh");
	assert_eq!(hit.entity, target_mesh);
	assert_eq!(hit.material.as_deref(), Some("iron"));

	let sensor_hit = sweep_first(&world, &base.clone().include_sensors(true)).expect("hits sensor");
	assert_eq!(sensor_hit.entity, sensor);
	assert_eq!(sensor_hit.material.as_deref(), Some("trigger"));

	let layer_hit =
		sweep_first(&world, &base.clone().on_layers(LAYER_THREE)).expect("hits layer 0b100");
	assert_eq!(layer_hit.entity, target_untagged);
	assert_eq!(layer_hit.material.as_deref(), Some("clay"));

	let custom = sweep_first_with_material(&world, &base, |entity, tri| {
		(entity == target_mesh && tri.is_some()).then(|| "custom_alloy".to_owned())
	})
	.expect("custom lookup hit");
	assert_eq!(custom.material.as_deref(), Some("custom_alloy"));

	let custom_all = sweep_all_with_material(&world, &base, |_, _| Some("override".to_owned()));
	assert_eq!(custom_all.len(), 2);
	assert!(
		custom_all
			.iter()
			.all(|entry| entry.material.as_deref() == Some("override"))
	);
}

#[test]
fn interior_razor_edge_hits_rotated_mesh_and_box() {
	const BLADE_HALF: f32 = 2.0;
	const BOX_DIM: f32 = 0.2;
	const BOX_HALF: f32 = 0.1;
	const ROT_Y: f32 = 0.6;
	const ROT_X: f32 = 0.4;
	const UP_MIN: f32 = 0.2;

	let rot = Quat::from_rotation_y(ROT_Y) * Quat::from_rotation_x(ROT_X);
	let chop = SweepQuery::from_segment(
		Vec3::new(-BLADE_HALF, 1.0, 0.0),
		Vec3::new(BLADE_HALF, 1.0, 0.0),
		Vec3::new(-BLADE_HALF, -1.0, 0.0),
		Vec3::new(BLADE_HALF, -1.0, 0.0),
		0.0,
		TICK_DT,
	);

	let mut mesh_world = World::new();
	let small_box = Asset::box_mesh([BOX_DIM, BOX_DIM, BOX_DIM], named_mat("copper"));
	let mesh_ent = mesh_world.spawn((
		Transform3d::IDENTITY.with_rotation(rot),
		mesh_collider(&[small_box]),
	));
	let chop_hit = sweep_first(&mesh_world, &chop).expect("interior blade hits rotated mesh");

	assert_eq!(chop_hit.entity, mesh_ent);
	assert_eq!(chop_hit.material.as_deref(), Some("copper"));
	assert!(chop_hit.normal.y > UP_MIN);

	let mut box_world = World::new();
	let box_ent = box_world.spawn((
		Transform3d::IDENTITY.with_rotation(rot),
		Collider::cuboid(Vec3::splat(BOX_HALF)),
	));
	let box_hit = sweep_first(&box_world, &chop).expect("interior blade hits rotated box");

	assert_eq!(box_hit.entity, box_ent);
	assert!(box_hit.normal.y > UP_MIN);
}

#[test]
fn coplanar_razor_blade_and_in_place_spin_hit_meshes() {
	const BLADE_HALF: f32 = 2.0;
	const EDGE_Z: f32 = 0.2;
	const EXPECTED_T: f32 = 1.5 / 4.0;
	const POST_SIZE: [f32; 3] = [0.08, 0.8, 0.08];
	const POST_Z: f32 = -0.6;
	const BATON_HALF: f32 = 0.8;
	const BATON_R: f32 = 0.02;

	let mut plane_world = World::new();
	let plane = Asset::plane(1.0, 1.0, 1, named_mat("slate"));
	let plane_ent = plane_world.spawn((Transform3d::IDENTITY, mesh_collider(&[plane])));
	let coplanar = SweepQuery::from_segment(
		Vec3::new(-BLADE_HALF, 0.0, -EDGE_Z),
		Vec3::new(-BLADE_HALF, 0.0, EDGE_Z),
		Vec3::new(BLADE_HALF, 0.0, -EDGE_Z),
		Vec3::new(BLADE_HALF, 0.0, EDGE_Z),
		0.0,
		TICK_DT,
	);
	let coplanar_hit = sweep_first(&plane_world, &coplanar).expect("coplanar blade hits mesh");

	assert_eq!(coplanar_hit.entity, plane_ent);
	assert!((coplanar_hit.t - EXPECTED_T).abs() < EXACT_EPS);
	assert_eq!(coplanar_hit.material.as_deref(), Some("slate"));

	let mut spin_world = World::new();
	let post = Asset::box_mesh(POST_SIZE, named_mat("ash"));
	let post_ent = spin_world.spawn((
		Transform3d::from_xyz(0.0, 0.0, POST_Z),
		mesh_collider(&[post]),
	));
	let baton = ToolShape::segment(
		Vec3::new(-BATON_HALF, 0.0, 0.0),
		Vec3::new(BATON_HALF, 0.0, 0.0),
		BATON_R,
	);
	let spin = SweepQuery::from_poses(
		baton,
		Transform3d::IDENTITY,
		Transform3d::from_rotation(Quat::from_rotation_y(FRAC_PI_2)),
		TICK_DT,
	);
	let spin_hit = sweep_first(&spin_world, &spin).expect("in-place spinning baton hits mesh");

	assert_eq!(spin_hit.entity, post_ent);
	assert_eq!(spin_hit.material.as_deref(), Some("ash"));
}

#[test]
fn safety_against_zero_dt_nan_inf_and_zero_quaternion() {
	const TARGET_R: f32 = 0.5;
	const TOOL_R: f32 = 0.1;
	const SWEEP_END_X: f32 = 2.0;
	const BLADE_R: f32 = 0.01;

	let mut world = World::new();
	let target = world.spawn((
		Transform3d::from_xyz(1.0, 0.0, 0.0),
		Collider::sphere(TARGET_R),
		SurfaceMaterial::new("stone"),
	));

	for bad_dt in [0.0, -TICK_DT] {
		let query =
			SweepQuery::from_point(Vec3::ZERO, Vec3::new(SWEEP_END_X, 0.0, 0.0), TOOL_R, bad_dt);
		let hit = sweep_first(&world, &query).expect("zero dt still reports contact");

		assert_eq!(hit.entity, target);
		assert_eq!(hit.speed, 0.0);
		assert_eq!(hit.velocity, Vec3::ZERO);
	}

	let bad_queries = [
		SweepQuery::from_point(
			Vec3::ZERO,
			Vec3::new(SWEEP_END_X, 0.0, 0.0),
			TOOL_R,
			f32::NAN,
		),
		SweepQuery::from_point(
			Vec3::ZERO,
			Vec3::new(SWEEP_END_X, 0.0, 0.0),
			TOOL_R,
			f32::INFINITY,
		),
		SweepQuery::from_point(Vec3::splat(f32::NAN), Vec3::X, TOOL_R, TICK_DT),
		SweepQuery::from_point(Vec3::ZERO, Vec3::splat(f32::INFINITY), TOOL_R, TICK_DT),
		SweepQuery::from_point(Vec3::ZERO, Vec3::X, f32::NAN, TICK_DT),
		SweepQuery::from_poses(
			ToolShape::segment(Vec3::ZERO, Vec3::splat(f32::NAN), BLADE_R),
			Transform3d::IDENTITY,
			Transform3d::from_xyz(SWEEP_END_X, 0.0, 0.0),
			TICK_DT,
		),
		SweepQuery::from_poses(
			ToolShape::head(Vec3::X, TOOL_R),
			Transform3d {
				rotation: Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0),
				..Transform3d::IDENTITY
			},
			Transform3d::IDENTITY,
			TICK_DT,
		),
	];

	for query in &bad_queries {
		assert!(sweep_first(&world, query).is_none());
		assert!(sweep_all(&world, query).is_empty());
	}

	let zero_quat_tf = Transform3d {
		rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0),
		..Transform3d::IDENTITY
	};
	let safe_query = SweepQuery::from_poses(
		ToolShape::sphere(TOOL_R),
		zero_quat_tf,
		Transform3d::from_xyz(SWEEP_END_X, 0.0, 0.0),
		TICK_DT,
	);
	let hit = sweep_first(&world, &safe_query).expect("zero quaternion defaults to identity");

	assert!(hit.speed.is_finite());
	assert!(hit.normal.is_finite());
}

#[test]
fn degenerate_and_stationary_sweeps_behave_cleanly() {
	const TARGET_R: f32 = 0.5;
	const TOOL_R: f32 = 0.1;
	const SWEEP_END_X: f32 = 2.0;
	const EXPECTED_T: f32 = 0.2;
	const OVERLAP_X: f32 = 0.8;

	let mut world = World::new();
	let target = world.spawn((
		Transform3d::from_xyz(1.0, 0.0, 0.0),
		Collider::sphere(TARGET_R),
	));

	let degen = sweep_first(
		&world,
		&SweepQuery::from_poses(
			ToolShape::segment(Vec3::ZERO, Vec3::ZERO, TOOL_R),
			Transform3d::IDENTITY,
			Transform3d::from_xyz(SWEEP_END_X, 0.0, 0.0),
			TICK_DT,
		),
	)
	.expect("degenerate segment hits");

	assert_eq!(degen.entity, target);
	assert!((degen.t - EXPECTED_T).abs() < EXACT_EPS);

	let static_overlap = SweepQuery::from_point(
		Vec3::new(OVERLAP_X, 0.0, 0.0),
		Vec3::new(OVERLAP_X, 0.0, 0.0),
		TOOL_R,
		TICK_DT,
	);
	let static_hit = sweep_first(&world, &static_overlap).expect("stationary overlap");

	assert_eq!(static_hit.t, 0.0);
	assert_eq!(static_hit.speed, 0.0);

	let static_miss = SweepQuery::from_point(Vec3::ZERO, Vec3::ZERO, TOOL_R, TICK_DT);
	assert!(sweep_first(&world, &static_miss).is_none());
}

#[test]
fn grazing_contacts_and_wide_180_degree_swings_are_exact() {
	const TARGET_R: f32 = 0.5;
	const GRAZE_MISS_Y: f32 = 0.601;
	const GRAZE_HIT_Y: f32 = 0.599;
	const GRAZE_R: f32 = 0.1;
	const GRAZE_SPAN_Z: f32 = 0.3;
	const GRAZE_END_X: f32 = 3.0;
	const FAR_ARC_FRAC: f32 = 0.95;
	const FAR_TARGET_X: f32 = -0.7;
	const FAR_TARGET_Z: f32 = -0.5;
	const FAR_HALF_Y: f32 = 0.3;
	const FAR_MIN_T: f32 = 0.6;
	const FAR_MAX_T: f32 = 0.9;

	let mut world = World::new();
	let target = world.spawn((
		Transform3d::from_xyz(1.0, 0.0, 0.0),
		Collider::sphere(TARGET_R),
	));

	let graze_miss = SweepQuery::from_segment(
		Vec3::new(-1.0, GRAZE_MISS_Y, -GRAZE_SPAN_Z),
		Vec3::new(-1.0, GRAZE_MISS_Y, GRAZE_SPAN_Z),
		Vec3::new(GRAZE_END_X, GRAZE_MISS_Y, -GRAZE_SPAN_Z),
		Vec3::new(GRAZE_END_X, GRAZE_MISS_Y, GRAZE_SPAN_Z),
		GRAZE_R,
		TICK_DT,
	);
	let graze_hit = SweepQuery::from_segment(
		Vec3::new(-1.0, GRAZE_HIT_Y, -GRAZE_SPAN_Z),
		Vec3::new(-1.0, GRAZE_HIT_Y, GRAZE_SPAN_Z),
		Vec3::new(GRAZE_END_X, GRAZE_HIT_Y, -GRAZE_SPAN_Z),
		Vec3::new(GRAZE_END_X, GRAZE_HIT_Y, GRAZE_SPAN_Z),
		GRAZE_R,
		TICK_DT,
	);

	assert!(sweep_first(&world, &graze_miss).is_none());
	assert_eq!(
		sweep_first(&world, &graze_hit).expect("graze hit").entity,
		target
	);

	let mut wide_world = World::new();
	let far_target = wide_world.spawn((
		Transform3d::from_xyz(FAR_TARGET_X, 0.0, FAR_TARGET_Z),
		Collider::cuboid(Vec3::new(THIN_HALF, FAR_HALF_Y, THIN_HALF)),
	));
	let blade = ToolShape::segment(Vec3::ZERO, Vec3::X, THIN_HALF);
	let wide_query = SweepQuery::from_poses(
		blade,
		Transform3d::IDENTITY,
		Transform3d::from_rotation(Quat::from_rotation_y(PI * FAR_ARC_FRAC)),
		TICK_DT,
	);
	let far_hit = sweep_first(&wide_world, &wide_query).expect("wide swing hits far side");

	assert_eq!(far_hit.entity, far_target);
	assert!(far_hit.t > FAR_MIN_T && far_hit.t < FAR_MAX_T);
}

#[test]
fn sweeps_are_strictly_deterministic_across_repeated_runs() {
	const GRID_SQUARES: u32 = 20;
	const GRID_HALF: f32 = 10.0;
	const POST_COUNT: usize = 24;
	const POST_STEP_ANGLE: f32 = 0.27;
	const POST_RADIUS: f32 = 3.0;
	const POST_Y: f32 = 0.4;
	const POST_HALF: Vec3 = Vec3::new(0.25, 0.5, 0.25);
	const QUERY_COUNT: usize = 16;
	const QUERY_STEP_ANGLE: f32 = 0.4;
	const QUERY_RADIUS: f32 = 2.5;
	const QUERY_Y: f32 = 0.5;
	const QUERY_DELTA: Vec3 = Vec3::new(0.2, -0.3, 0.1);
	const QUERY_SWING: f32 = 1.1;
	const BLADE_R: f32 = 0.02;
	const REPEATS: usize = 5;

	let mut world = World::new();
	let terrain = grid_mesh(GRID_SQUARES, GRID_HALF, "dirt");
	world.spawn((Transform3d::IDENTITY, mesh_collider(&[terrain])));

	for idx in 0..POST_COUNT {
		let angle = idx as f32 * POST_STEP_ANGLE;
		let pos = Vec3::new(angle.cos() * POST_RADIUS, POST_Y, angle.sin() * POST_RADIUS);
		world.spawn((
			Transform3d::from_translation(pos).with_rotation(Quat::from_rotation_y(angle)),
			Collider::cuboid(POST_HALF),
			SurfaceMaterial::new("post"),
		));
	}

	let queries: Vec<SweepQuery> = (0..QUERY_COUNT)
		.map(|idx| {
			let angle = idx as f32 * QUERY_STEP_ANGLE;
			let origin = Vec3::new(
				angle.cos() * QUERY_RADIUS,
				QUERY_Y,
				angle.sin() * QUERY_RADIUS,
			);
			let from =
				Transform3d::from_translation(origin).with_rotation(Quat::from_rotation_y(angle));
			let to = Transform3d::from_translation(origin + QUERY_DELTA)
				.with_rotation(Quat::from_rotation_y(angle + QUERY_SWING));
			SweepQuery::from_poses(
				ToolShape::segment(Vec3::ZERO, Vec3::X, BLADE_R),
				from,
				to,
				TICK_DT,
			)
		})
		.collect();

	let baseline_first: Vec<_> = queries
		.iter()
		.map(|query| sweep_first(&world, query))
		.collect();
	let baseline_all: Vec<_> = queries
		.iter()
		.map(|query| sweep_all(&world, query))
		.collect();

	for _ in 0..REPEATS {
		let run_first: Vec<_> = queries
			.iter()
			.map(|query| sweep_first(&world, query))
			.collect();
		let run_all: Vec<_> = queries
			.iter()
			.map(|query| sweep_all(&world, query))
			.collect();
		assert_eq!(run_first, baseline_first);
		assert_eq!(run_all, baseline_all);
	}
}

/// Builds the 20,000-triangle terrain plus 100 primitive colliders benchmark scene.
fn build_perf_world() -> World {
	const TERRAIN_HALF: f32 = 30.0;
	const PRIMITIVE_PROPS: u32 = 99;
	const PLANE_OFFSET: f32 = -5.0;
	const STRIDE_X: u32 = 37;
	const STRIDE_Z: u32 = 53;
	const FIELD_SPAN: u32 = 50;
	const FIELD_HALF: f32 = 25.0;
	const BASE_Y: f32 = 0.5;
	const STEP_Y: f32 = 0.25;
	const YAW_STEP: f32 = 0.31;
	const SHAPE_KINDS: u32 = 3;
	const BOX_HALF: Vec3 = Vec3::new(0.25, 0.5, 0.25);
	const SPHERE_R: f32 = 0.35;
	const CAP_R: f32 = 0.22;
	const CAP_HALF_H: f32 = 0.45;

	let mut world = World::new();
	let terrain_col = mesh_collider(&[grid_mesh(PERF_GRID_SQUARES, TERRAIN_HALF, "ground")]);
	assert_eq!(terrain_col.mesh.triangle_count(), PERF_TRI_COUNT);
	world.spawn((Transform3d::IDENTITY, terrain_col));

	world.spawn((
		Transform3d::IDENTITY,
		Collider::plane(Vec3::Y, PLANE_OFFSET),
		SurfaceMaterial::new("bedrock"),
	));

	for idx in 0..PRIMITIVE_PROPS {
		let pos_x = ((idx * STRIDE_X) % FIELD_SPAN) as f32 - FIELD_HALF;
		let pos_z = ((idx * STRIDE_Z) % FIELD_SPAN) as f32 - FIELD_HALF;
		let pos_y = BASE_Y + (idx % SHAPE_KINDS) as f32 * STEP_Y;
		let transform = Transform3d::from_xyz(pos_x, pos_y, pos_z)
			.with_rotation(Quat::from_rotation_y(idx as f32 * YAW_STEP));

		let collider = match idx % SHAPE_KINDS {
			0 => Collider::cuboid(BOX_HALF),
			1 => Collider::sphere(SPHERE_R),
			_ => Collider::capsule(CAP_R, CAP_HALF_H),
		};

		world.spawn((transform, collider, SurfaceMaterial::new("prop")));
	}

	world
}

/// Builds 50 simultaneous fast weapon/tool sweeps mixing tips, blades, and heads.
fn build_perf_queries() -> Vec<SweepQuery> {
	const START_Y: f32 = 0.65;
	const END_Y: f32 = -0.35;
	const STEP_XZ: f32 = 0.15;
	const SWING_ARC: f32 = 0.95;
	const STRIDE_X: u32 = 19;
	const STRIDE_Z: u32 = 29;
	const FIELD_SPAN: u32 = 44;
	const FIELD_HALF: f32 = 22.0;
	const YAW_STEP: f32 = 0.43;
	const SHAPE_KINDS: u32 = 3;
	const TIP_REACH: f32 = 0.85;
	const TIP_R: f32 = 0.02;
	const BLADE_LEN: f32 = 0.95;
	const BLADE_R: f32 = 0.015;
	const HEAD_REACH: f32 = 0.75;
	const HEAD_R: f32 = 0.07;

	(0..PERF_SWEEP_COUNT)
		.map(|idx| {
			let pos_x = ((idx * STRIDE_X) % FIELD_SPAN) as f32 - FIELD_HALF;
			let pos_z = ((idx * STRIDE_Z) % FIELD_SPAN) as f32 - FIELD_HALF;
			let yaw = idx as f32 * YAW_STEP;
			let from = Transform3d::from_xyz(pos_x, START_Y, pos_z)
				.with_rotation(Quat::from_rotation_y(yaw));
			let to = Transform3d::from_xyz(pos_x + STEP_XZ, END_Y, pos_z - STEP_XZ)
				.with_rotation(Quat::from_rotation_y(yaw + SWING_ARC));

			let shape = match idx % SHAPE_KINDS {
				0 => ToolShape::point(Vec3::new(TIP_REACH, 0.0, 0.0), TIP_R),
				1 => ToolShape::segment(Vec3::ZERO, Vec3::new(BLADE_LEN, 0.0, 0.0), BLADE_R),
				_ => ToolShape::head(Vec3::new(HEAD_REACH, 0.0, 0.0), HEAD_R),
			};

			SweepQuery::from_poses(shape, from, to, TICK_DT)
		})
		.collect()
}

/// Benchmarks 50 simultaneous fast sweeps against 20,000 triangles + 100
/// primitive colliders and enforces the `< 0.5 ms` release budget.
#[test]
fn fifty_fast_sweeps_against_20k_mesh_and_100_colliders_meet_budget() {
	const MIN_ACTIVE_HITS: usize = 40;
	const US_PER_SEC: f64 = 1.0e6;

	let world = build_perf_world();
	let queries = build_perf_queries();

	let warmup_hits = queries
		.iter()
		.filter(|query| sweep_first(&world, query).is_some())
		.count();
	assert!(warmup_hits >= MIN_ACTIVE_HITS);

	let mut samples_us = Vec::with_capacity(PERF_BATCHES);
	let mut total_hits = 0_usize;

	for _ in 0..PERF_BATCHES {
		let start = Instant::now();
		let mut batch_hits = 0_usize;

		for query in &queries {
			if sweep_first(&world, query).is_some() {
				batch_hits += 1;
			}
		}

		samples_us.push(start.elapsed().as_secs_f64() * US_PER_SEC);
		total_hits += batch_hits;
	}

	samples_us.sort_by(f64::total_cmp);
	let median_us = samples_us[PERF_BATCHES / 2];
	let min_us = samples_us[0];
	eprintln!(
		"sweep_perf: 50 sweeps vs 20,000-tri MeshCollider + 100 primitives: median={median_us:.1} µs, min={min_us:.1} µs ({} hits/batch)",
		total_hits / PERF_BATCHES
	);

	#[cfg(not(debug_assertions))]
	assert!(
		median_us < PERF_BUDGET_US,
		"50 sweeps exceeded 0.5 ms budget: median={median_us:.1} µs (min={min_us:.1} µs)"
	);
}
