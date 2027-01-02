//! Waking still pieces (impact & explicit), hierarchical scaled/mirrored cart
//! alignment, collider variants, and sleep policies.

use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_game::Collider;
use leptoskit_game::ColliderShape;
use leptoskit_game::CompoundCollider;
use leptoskit_game::CompoundPart;
use leptoskit_game::Entity;
use leptoskit_game::FractureGroup;
use leptoskit_game::FractureOptions;
use leptoskit_game::FractureState;
use leptoskit_game::GameApp;
use leptoskit_game::Mesh3d;
use leptoskit_game::MeshCollider;
use leptoskit_game::PartBody;
use leptoskit_game::PartBodyState;
use leptoskit_game::PartColliderSpec;
use leptoskit_game::PartSpec;
use leptoskit_game::PartWokenEvent;
use leptoskit_game::RigidBody;
use leptoskit_game::SceneSync;
use leptoskit_game::SleepPolicy;
use leptoskit_game::Transform3d;
use leptoskit_game::TriangleMesh;
use leptoskit_game::break_into_parts;
use leptoskit_game::is_body_sleeping;
use leptoskit_game::reabsorb_sleeping_parts;
use leptoskit_game::settle_part_body;
use leptoskit_game::wake_fracture_group;
use leptoskit_game::wake_part_body;

use crate::cart;
use crate::helpers::MAX_SETTLE_STEPS;
use crate::helpers::TEN_PARTS;
use crate::helpers::build_ten_part_asset;
use crate::helpers::new_e2_app;
use crate::helpers::sync_and_advance;

const LOW_DROP_Y: f32 = 0.35;
const WHOLE_MASS: f32 = 5.0;
const WHOLE_HALF: Vec3 = Vec3::new(0.7, 0.3, 0.15);
const STRIKER_MASS: f32 = 2.0;
const STRIKER_SPEED_Z: f32 = -8.0;
const STRIKER_OFFSET_Z: f32 = 0.45;
const STRIKER_RADIUS: f32 = 0.12;
const IMPACT_WAIT_STEPS: usize = 25;
const DISPLACE_STEPS: usize = 10;
const MIN_IMPACT_DISPLACE: f32 = 0.03;
const RAPID_CYCLES: usize = 5;
const CYCLE_IMPULSE: Vec3 = Vec3::new(0.2, 0.5, 0.0);
const CYCLE_ANG_KICK: Vec3 = Vec3::new(0.1, 0.0, 0.0);
const NO_STATIC_X: f32 = 8.0;
const NO_STATIC_Y: f32 = 0.5;
const CART_POS: Vec3 = Vec3::new(2.0, 1.0, -1.5);
const CART_YAW: f32 = 1.2;
const CART_RAY_OFFSET: f32 = 0.01;
const CART_RAY_LEN: f32 = 0.02;
const CART_RAY_TOL: f32 = 1.0e-3;
const CART_PART_COUNT: usize = 3;
const SHARD_EDGE: f32 = 0.2;
const SUB_HALF: f32 = 0.08;
const CAPSULE_RADIUS: f32 = 0.08;
const CAPSULE_HALF_H: f32 = 0.1;
const VARIANT_MASS_TOTAL: f32 = 10.0;
const EXPLICIT_BOX_MASS: f32 = 2.0;
const VARIANT_BASE_Y: f32 = 0.6;
const HIGH_MESH_Y: f32 = 1.8;
const MANUAL_WAIT_STEPS: usize = 180;
const MANUAL_X: f32 = -4.0;
const MANUAL_Y: f32 = 0.3;
const MASS_TOL: f32 = 1.0e-3;
const EXACT_MASS_TOL: f32 = 1.0e-5;
const VARIANT_COUNT: usize = 5;
const WAKE_UP_IMPULSE: Vec3 = Vec3::new(0.0, 0.5, 0.0);

fn wait_until_group_settles(app: &mut GameApp, group: Entity) -> bool {
	for _ in 0..MAX_SETTLE_STEPS {
		app.step_fixed();

		if app
			.world()
			.get_component::<FractureGroup>(group)
			.is_some_and(|g| g.state == FractureState::Settled)
		{
			return true;
		}
	}

	false
}

#[test]
fn still_pieces_wake_on_impact_and_explicit_wake_then_resleep() {
	let mut app = new_e2_app();
	let asset = build_ten_part_asset();
	let whole = app.world_mut().spawn((
		Transform3d::from_xyz(0.0, LOW_DROP_Y, 0.0),
		Mesh3d::new(Arc::clone(&asset)),
		RigidBody::dynamic(WHOLE_MASS),
		Collider::cuboid(WHOLE_HALF),
	));
	let report = break_into_parts(app.world_mut(), whole, FractureOptions::default()).unwrap();
	assert!(wait_until_group_settles(&mut app, whole));

	let target_piece = report.pieces[0];
	verify_projectile_impact_wakes_piece(&mut app, whole, target_piece);
	verify_rapid_settle_wake_cycles(&mut app, target_piece);
	verify_no_static_collider_restores_on_wake(&mut app, &asset);
}

fn verify_projectile_impact_wakes_piece(app: &mut GameApp, whole: Entity, target_piece: Entity) {
	let target_pos = app
		.world()
		.get_component::<Transform3d>(target_piece)
		.unwrap()
		.translation;

	let mut projectile = RigidBody::dynamic(STRIKER_MASS);
	projectile.gravity_scale = 0.0;
	projectile.linear_velocity = Vec3::new(0.0, 0.0, STRIKER_SPEED_Z);
	app.world_mut().spawn((
		Transform3d::from_translation(target_pos + Vec3::new(0.0, 0.0, STRIKER_OFFSET_Z)),
		projectile,
		Collider::sphere(STRIKER_RADIUS),
	));

	let mut woke = false;

	for _ in 0..IMPACT_WAIT_STEPS {
		app.step_fixed();

		if app
			.world()
			.events::<PartWokenEvent>()
			.is_some_and(|events| events.iter_current().any(|ev| ev.piece == target_piece))
		{
			woke = true;
			break;
		}
	}

	assert!(woke, "moving projectile must wake struck still piece");
	assert_eq!(
		app.world()
			.get_component::<PartBody>(target_piece)
			.unwrap()
			.state,
		PartBodyState::Dynamic
	);
	assert!(app.world().has_component::<RigidBody>(target_piece));
	assert_eq!(
		app.world()
			.get_component::<FractureGroup>(whole)
			.unwrap()
			.state,
		FractureState::Active
	);

	for _ in 0..DISPLACE_STEPS {
		app.step_fixed();
	}

	let now = app
		.world()
		.get_component::<Transform3d>(target_piece)
		.unwrap()
		.translation;
	assert!(now.distance(target_pos) > MIN_IMPACT_DISPLACE);
}

fn verify_rapid_settle_wake_cycles(app: &mut GameApp, piece: Entity) {
	for _ in 0..RAPID_CYCLES {
		let before = app
			.world()
			.get_component::<Transform3d>(piece)
			.unwrap()
			.translation;
		assert!(settle_part_body(app.world_mut(), piece));
		let settled = app
			.world()
			.get_component::<Transform3d>(piece)
			.unwrap()
			.translation;
		assert_eq!(before, settled);
		assert!(!app.world().has_component::<RigidBody>(piece));

		assert!(wake_part_body(
			app.world_mut(),
			piece,
			CYCLE_IMPULSE,
			CYCLE_ANG_KICK
		));
		let woken = app
			.world()
			.get_component::<Transform3d>(piece)
			.unwrap()
			.translation;
		assert_eq!(settled, woken);
		assert!(app.world().has_component::<RigidBody>(piece));
		app.step_fixed();
	}
}

fn verify_no_static_collider_restores_on_wake(app: &mut GameApp, asset: &Arc<Asset>) {
	let whole = app.world_mut().spawn((
		Transform3d::from_xyz(NO_STATIC_X, NO_STATIC_Y, 0.0),
		Mesh3d::new(Arc::clone(asset)),
	));
	let report = break_into_parts(
		app.world_mut(),
		whole,
		FractureOptions {
			keep_static_collider: false,
			..FractureOptions::default()
		},
	)
	.unwrap();
	let sample = report.pieces[0];

	assert!(settle_part_body(app.world_mut(), sample));
	assert!(!app.world().has_component::<Collider>(sample));
	assert_eq!(
		wake_fracture_group(app.world_mut(), whole, WAKE_UP_IMPULSE, Vec3::ZERO),
		TEN_PARTS
	);
	assert!(app.world().has_component::<Collider>(sample));
	assert!(app.world().has_component::<RigidBody>(sample));
}

#[test]
fn hierarchical_scaled_and_mirrored_cart_breaks_with_exact_world_alignment() {
	let mut app = new_e2_app();
	let mut sync = SceneSync::default();
	let mut scene = SceneSync::empty_scene();
	let cart_asset = cart::cart();
	let cart_place =
		Transform3d::from_translation(CART_POS).with_rotation(Quat::from_rotation_y(CART_YAW));
	let whole = app
		.world_mut()
		.spawn((cart_place, Mesh3d::new(Arc::clone(&cart_asset))));

	sync_and_advance(app.world_mut(), &mut sync, &mut scene);

	let world_mat = cart_place.to_matrix();
	let rest_boxes = cart::boxes(|_, _| Mat4::IDENTITY);
	assert_eq!(rest_boxes.len(), CART_PART_COUNT);

	let report = break_into_parts(app.world_mut(), whole, FractureOptions::default())
		.expect("hierarchical scaled/mirrored cart must fracture cleanly");
	assert_eq!(report.pieces.len(), CART_PART_COUNT);

	sync_and_advance(app.world_mut(), &mut sync, &mut scene);
	verify_cart_faces_aligned(&scene, world_mat, &rest_boxes);
	assert!(wait_until_group_settles(&mut app, whole));
}

fn verify_cart_faces_aligned(
	scene: &leptoskit_3d::World,
	world_mat: Mat4,
	rest_boxes: &[cart::Boxed],
) {
	let faces = [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z];

	for boxed in rest_boxes {
		let to_world = world_mat * boxed.to_model;

		for side in faces {
			let at = to_world.transform_point3(side * boxed.half);
			let out = to_world.transform_vector3(side).normalize();
			let hits = scene.raycast(
				(at + out * CART_RAY_OFFSET).to_array(),
				(-out).to_array(),
				CART_RAY_LEN,
			);
			let matched = hits.iter().any(|hit| {
				hit.part == boxed.name && (hit.distance - CART_RAY_OFFSET).abs() < CART_RAY_TOL
			});
			assert!(
				matched,
				"cart part `{}` shifted on break frame ({side:?})",
				boxed.name
			);
		}
	}
}

#[test]
fn collider_variants_sleep_policies_and_mass_distribution() {
	let mut app = new_e2_app();
	let shard = Arc::new(Asset::box_mesh([SHARD_EDGE; 3], ProceduralMaterial::new()));
	let specs = build_variant_specs(&shard);
	let whole = app.world_mut().spawn((
		Transform3d::from_xyz(0.0, VARIANT_BASE_Y, 0.0),
		Mesh3d::new(Arc::clone(&shard)),
	));

	let report = break_into_parts(
		app.world_mut(),
		whole,
		FractureOptions {
			parts: specs,
			total_mass: Some(VARIANT_MASS_TOTAL),
			sleep_policy: SleepPolicy::WholeGroup,
			..FractureOptions::default()
		},
	)
	.unwrap();

	assert_eq!(report.pieces.len(), VARIANT_COUNT);
	assert!((report.total_mass - VARIANT_MASS_TOTAL).abs() < MASS_TOL);
	let explicit_mass = app
		.world()
		.get_component::<RigidBody>(report.pieces[0])
		.unwrap()
		.mass;
	assert!((explicit_mass - EXPLICIT_BOX_MASS).abs() < EXACT_MASS_TOL);
	assert!(
		app.world()
			.has_component::<CompoundCollider>(report.pieces[3])
	);
	assert!(app.world().has_component::<Collider>(report.pieces[4]));

	verify_whole_group_sleep_and_mesh_promotion(
		&mut app,
		whole,
		report.pieces[0],
		report.pieces[4],
	);
	verify_manual_sleep_policy(&mut app, &shard);
}

fn build_variant_specs(shard: &Arc<Asset>) -> Vec<PartSpec> {
	let tri_mesh = Arc::new(TriangleMesh::new(shard.pieces()).unwrap());
	let compound = CompoundCollider::new([
		CompoundPart::cuboid(Vec3::splat(SUB_HALF), Vec3::new(-SUB_HALF, 0.0, 0.0)),
		CompoundPart::cuboid(Vec3::splat(SUB_HALF), Vec3::new(SUB_HALF, 0.0, 0.0)),
	]);

	vec![
		PartSpec::named("auto_box")
			.with_asset(Arc::clone(shard))
			.with_local_transform(Transform3d::from_xyz(-1.2, 0.0, 0.0))
			.with_collider(PartColliderSpec::AutoBox)
			.with_mass(EXPLICIT_BOX_MASS),
		PartSpec::named("auto_sphere")
			.with_asset(Arc::clone(shard))
			.with_local_transform(Transform3d::from_xyz(-0.6, 0.0, 0.0))
			.with_collider(PartColliderSpec::AutoSphere),
		PartSpec::named("capsule")
			.with_asset(Arc::clone(shard))
			.with_local_transform(Transform3d::IDENTITY)
			.with_collider(PartColliderSpec::Primitive {
				shape: ColliderShape::Capsule {
					radius: CAPSULE_RADIUS,
					half_height: CAPSULE_HALF_H,
				},
				offset: Vec3::ZERO,
			}),
		PartSpec::named("compound")
			.with_asset(Arc::clone(shard))
			.with_local_transform(Transform3d::from_xyz(0.6, 0.0, 0.0))
			.with_collider(PartColliderSpec::Compound(compound)),
		PartSpec::named("mesh_piece")
			.with_asset(Arc::clone(shard))
			.with_local_transform(Transform3d::from_xyz(1.2, HIGH_MESH_Y, 0.0))
			.with_collider(PartColliderSpec::Mesh(tri_mesh)),
	]
}

fn verify_whole_group_sleep_and_mesh_promotion(
	app: &mut GameApp,
	whole: Entity,
	low_piece: Entity,
	mesh_piece: Entity,
) {
	let mut saw_held_dynamic = false;

	for _ in 0..MAX_SETTLE_STEPS {
		app.step_fixed();

		if is_body_sleeping(app.world(), low_piece) && !is_body_sleeping(app.world(), mesh_piece) {
			assert_eq!(
				app.world()
					.get_component::<PartBody>(low_piece)
					.unwrap()
					.state,
				PartBodyState::Dynamic
			);
			saw_held_dynamic = true;
		}

		if app
			.world()
			.get_component::<FractureGroup>(whole)
			.unwrap()
			.state == FractureState::Settled
		{
			break;
		}
	}

	assert!(saw_held_dynamic);
	assert_eq!(
		app.world()
			.get_component::<FractureGroup>(whole)
			.unwrap()
			.state,
		FractureState::Settled
	);
	assert!(app.world().has_component::<MeshCollider>(mesh_piece));
	assert!(!app.world().has_component::<Collider>(mesh_piece));
}

fn verify_manual_sleep_policy(app: &mut GameApp, shard: &Arc<Asset>) {
	let whole = app.world_mut().spawn((
		Transform3d::from_xyz(MANUAL_X, MANUAL_Y, 0.0),
		Mesh3d::new(Arc::clone(shard)),
	));
	let report = break_into_parts(
		app.world_mut(),
		whole,
		FractureOptions {
			sleep_policy: SleepPolicy::Manual,
			..FractureOptions::default()
		},
	)
	.unwrap();

	for _ in 0..MANUAL_WAIT_STEPS {
		app.step_fixed();
	}

	let piece = report.pieces[0];
	assert!(is_body_sleeping(app.world(), piece));
	assert_eq!(reabsorb_sleeping_parts(app.world_mut()), 0);
	assert_eq!(
		app.world().get_component::<PartBody>(piece).unwrap().state,
		PartBodyState::Dynamic
	);
	assert!(settle_part_body(app.world_mut(), piece));
	assert_eq!(
		app.world().get_component::<PartBody>(piece).unwrap().state,
		PartBodyState::Still
	);
}
