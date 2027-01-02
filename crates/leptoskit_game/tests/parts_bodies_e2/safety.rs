//! Determinism and safety edge-case tests for E2 parts-as-bodies.

use std::sync::Arc;

use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_game::FractureError;
use leptoskit_game::FractureGroup;
use leptoskit_game::FractureOptions;
use leptoskit_game::GameApp;
use leptoskit_game::Mesh3d;
use leptoskit_game::PartSpec;
use leptoskit_game::PreviousTransform;
use leptoskit_game::RigidBody;
use leptoskit_game::SceneSync;
use leptoskit_game::Transform3d;
use leptoskit_game::break_into_parts;
use leptoskit_game::despawn_fracture_group;
use leptoskit_game::set_parent;
use leptoskit_game::settle_part_body;
use leptoskit_game::wake_part_body;

use crate::helpers::TEN_PARTS;
use crate::helpers::build_empty_node_asset;
use crate::helpers::build_ten_part_asset;
use crate::helpers::new_e2_app;
use crate::helpers::sync_and_advance;

const DET_STEPS: usize = 180;
const DET_POS: Vec3 = Vec3::new(1.0, 1.2, -0.5);
const DET_ROLL: f32 = 0.3;
const DET_LIN_VEL: Vec3 = Vec3::new(1.5, 0.4, -0.8);
const DET_ANG_VEL: Vec3 = Vec3::new(0.2, 0.9, -0.3);
const DET_MASS: f32 = 8.0;
const DET_OUTWARD: f32 = 1.2;
const DET_IMPULSE: Vec3 = Vec3::new(3.0, 1.0, -2.0);
const DET_ANG_KICK: Vec3 = Vec3::new(0.5, -0.2, 0.4);
const PARENT_POS: Vec3 = Vec3::new(4.0, 2.0, -3.0);
const PARENT_YAW: f32 = 0.7;
const CHILD_OFFSET: Vec3 = Vec3::new(1.0, 0.5, 0.0);
const ORPHAN_POS: Vec3 = Vec3::new(-3.0, 1.0, 0.0);
const ROOT_MATCH_TOL: f32 = 1.0e-4;

#[test]
fn fracture_simulation_is_bit_for_bit_deterministic() {
	let asset = build_ten_part_asset();
	let first = run_deterministic_sim(&asset);
	let second = run_deterministic_sim(&asset);

	assert_eq!(first, second, "fracture simulation must be deterministic");
}

fn run_deterministic_sim(asset: &Arc<Asset>) -> Vec<([u32; 3], [u32; 4])> {
	let mut app = new_e2_app();
	let whole = app.world_mut().spawn((
		Transform3d::from_translation(DET_POS).with_rotation(Quat::from_rotation_z(DET_ROLL)),
		Mesh3d::new(Arc::clone(asset)),
		RigidBody {
			linear_velocity: DET_LIN_VEL,
			angular_velocity: DET_ANG_VEL,
			..RigidBody::dynamic(DET_MASS)
		},
	));
	let report = break_into_parts(
		app.world_mut(),
		whole,
		FractureOptions {
			outward_speed: DET_OUTWARD,
			impact_impulse: DET_IMPULSE,
			angular_kick: DET_ANG_KICK,
			..FractureOptions::default()
		},
	)
	.unwrap();

	for _ in 0..DET_STEPS {
		app.step_fixed();
	}

	report
		.pieces
		.iter()
		.map(|&piece| {
			let transform = app.world().get_component::<Transform3d>(piece).unwrap();
			(
				transform.translation.to_array().map(f32::to_bits),
				transform.rotation.to_array().map(f32::to_bits),
			)
		})
		.collect()
}

#[test]
fn invalid_inputs_reject_cleanly_without_mutating_whole() {
	let asset = build_ten_part_asset();
	let mut app = new_e2_app();

	let dead = app.world_mut().spawn((Transform3d::IDENTITY,));
	app.world_mut().despawn(dead);
	assert_eq!(
		break_into_parts(app.world_mut(), dead, FractureOptions::default()),
		Err(FractureError::EntityNotAlive(dead))
	);

	let no_transform = app.world_mut().spawn((Mesh3d::new(Arc::clone(&asset)),));
	assert_eq!(
		break_into_parts(app.world_mut(), no_transform, FractureOptions::default()),
		Err(FractureError::MissingTransform(no_transform))
	);

	let empty_whole = app.world_mut().spawn((
		Transform3d::from_xyz(0.0, 1.0, 0.0),
		Mesh3d::new(build_empty_node_asset()),
	));
	assert_eq!(
		break_into_parts(app.world_mut(), empty_whole, FractureOptions::default()),
		Err(FractureError::NoParts(empty_whole))
	);
	assert!(
		app.world()
			.get_component::<Mesh3d>(empty_whole)
			.unwrap()
			.visible
	);
	assert!(!app.world().has_component::<FractureGroup>(empty_whole));

	verify_spec_validation_errors(&mut app, &asset);
}

fn verify_spec_validation_errors(app: &mut GameApp, asset: &Arc<Asset>) {
	let valid_whole = app.world_mut().spawn((
		Transform3d::from_xyz(0.0, 1.0, 0.0),
		Mesh3d::new(Arc::clone(asset)),
	));
	assert!(matches!(
		break_into_parts(
			app.world_mut(),
			valid_whole,
			FractureOptions {
				parts: vec![PartSpec::named("does_not_exist")],
				..FractureOptions::default()
			},
		),
		Err(FractureError::UnknownPart { .. })
	));
	assert!(matches!(
		break_into_parts(
			app.world_mut(),
			valid_whole,
			FractureOptions {
				parts: vec![
					PartSpec::named("a").with_asset(Arc::clone(asset)),
					PartSpec::named("b"),
				],
				..FractureOptions::default()
			},
		),
		Err(FractureError::MissingPieceAsset(_))
	));
}

#[test]
fn nan_impulses_nested_parents_and_despawns_stay_safe() {
	let asset = build_ten_part_asset();
	let mut app = new_e2_app();
	let mut sync = SceneSync::default();
	let mut scene = SceneSync::empty_scene();

	let (nested_whole, pieces) = break_nested_whole_with_nan_options(&mut app, &asset);
	assert_eq!(
		break_into_parts(app.world_mut(), nested_whole, FractureOptions::default()),
		Err(FractureError::AlreadyFractured(nested_whole))
	);

	verify_pieces_finite_and_wake_sanitized(&mut app, &pieces);
	verify_despawn_piece_and_orphan_parent(
		&mut app,
		&asset,
		nested_whole,
		pieces[0],
		&mut sync,
		&mut scene,
	);
}

fn break_nested_whole_with_nan_options(
	app: &mut GameApp,
	asset: &Arc<Asset>,
) -> (leptoskit_game::Entity, Vec<leptoskit_game::Entity>) {
	let parent = app
		.world_mut()
		.spawn((Transform3d::from_translation(PARENT_POS)
			.with_rotation(Quat::from_rotation_y(PARENT_YAW)),));
	let nested_whole = app.world_mut().spawn((
		Transform3d::from_translation(CHILD_OFFSET),
		Mesh3d::new(Arc::clone(asset)),
	));
	assert!(set_parent(app.world_mut(), nested_whole, parent));

	let expected_root = (app
		.world()
		.get_component::<Transform3d>(parent)
		.unwrap()
		.to_matrix()
		* app
			.world()
			.get_component::<Transform3d>(nested_whole)
			.unwrap()
			.to_matrix())
	.w_axis
	.truncate();

	let report = break_into_parts(
		app.world_mut(),
		nested_whole,
		FractureOptions {
			total_mass: Some(f32::NAN),
			outward_speed: f32::INFINITY,
			impact_point: Some(Vec3::splat(f32::NAN)),
			impact_impulse: Vec3::new(f32::NAN, f32::NEG_INFINITY, 1.0),
			angular_kick: Vec3::splat(f32::NAN),
			back_project_dt: f32::NAN,
			..FractureOptions::default()
		},
	)
	.expect("NaN inputs must be sanitized safely");

	let frozen_root = app
		.world()
		.get_component::<Transform3d>(nested_whole)
		.unwrap()
		.translation;
	assert!(frozen_root.distance(expected_root) < ROOT_MATCH_TOL);

	(nested_whole, report.pieces)
}

fn verify_pieces_finite_and_wake_sanitized(app: &mut GameApp, pieces: &[leptoskit_game::Entity]) {
	for &piece in pieces {
		let transform = app.world().get_component::<Transform3d>(piece).unwrap();
		let body = app.world().get_component::<RigidBody>(piece).unwrap();
		let prev = app
			.world()
			.get_component::<PreviousTransform>(piece)
			.unwrap();
		assert!(transform.translation.is_finite() && transform.rotation.is_finite());
		assert!(transform.scale.is_finite());
		assert!(body.linear_velocity.is_finite() && body.angular_velocity.is_finite());
		assert!(body.mass > 0.0 && prev.is_finite());
	}

	assert!(wake_part_body(
		app.world_mut(),
		pieces[0],
		Vec3::splat(f32::NAN),
		Vec3::splat(f32::INFINITY),
	));
	assert!(
		app.world()
			.get_component::<RigidBody>(pieces[0])
			.unwrap()
			.linear_velocity
			.is_finite()
	);
}

fn verify_despawn_piece_and_orphan_parent(
	app: &mut GameApp,
	asset: &Arc<Asset>,
	nested_whole: leptoskit_game::Entity,
	first_piece: leptoskit_game::Entity,
	sync: &mut SceneSync,
	scene: &mut leptoskit_3d::World,
) {
	sync_and_advance(app.world_mut(), sync, scene);
	app.world_mut().despawn(first_piece);
	app.step_fixed();
	sync_and_advance(app.world_mut(), sync, scene);
	assert_eq!(
		app.world()
			.get_component::<FractureGroup>(nested_whole)
			.unwrap()
			.dynamic_count,
		TEN_PARTS - 1
	);

	let orphan_whole = app.world_mut().spawn((
		Transform3d::from_translation(ORPHAN_POS),
		Mesh3d::new(Arc::clone(asset)),
	));
	let orphan_report =
		break_into_parts(app.world_mut(), orphan_whole, FractureOptions::default()).unwrap();
	app.world_mut().despawn(orphan_whole);
	app.step_fixed();
	sync_and_advance(app.world_mut(), sync, scene);
	assert!(settle_part_body(app.world_mut(), orphan_report.pieces[0]));

	let removed = despawn_fracture_group(app.world_mut(), nested_whole);
	assert_eq!(removed, TEN_PARTS - 1);
	assert!(!app.world().is_alive(nested_whole));
}
