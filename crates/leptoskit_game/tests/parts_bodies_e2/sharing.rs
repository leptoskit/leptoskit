//! 10-copy instanced draw sharing, GPU `FrameStats`, and TAA (`OverTime`) tests.

use std::sync::Arc;
use std::time::Instant;

use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::FrameStats;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_game::Camera3d;
use leptoskit_game::Collider;
use leptoskit_game::DirectionalLight3d;
use leptoskit_game::Entity;
use leptoskit_game::FractureGroup;
use leptoskit_game::FractureOptions;
use leptoskit_game::FractureState;
use leptoskit_game::Mesh3d;
use leptoskit_game::PartSpec;
use leptoskit_game::PreviousTransform;
use leptoskit_game::Render3dSettings;
use leptoskit_game::RigidBody;
use leptoskit_game::SceneSync;
use leptoskit_game::Transform3d;
use leptoskit_game::World;
use leptoskit_game::break_into_parts;
use leptoskit_game::propagate_transforms;
use leptoskit_game::settle_part_body;

use crate::helpers::FIXED_DT;
use crate::helpers::MAX_BREAK_JUMP_M;
use crate::helpers::MAX_SETTLE_STEPS;
use crate::helpers::TEN_COPIES;
use crate::helpers::TEN_PARTS;
use crate::helpers::TenPartSpec;
use crate::helpers::build_ten_part_asset;
use crate::helpers::build_ten_standalone_piece_assets;
use crate::helpers::new_e2_app;
use crate::helpers::raycast_hits_center;
use crate::helpers::sync_and_advance;
use crate::helpers::ten_part_specs;

const GRID_COLS: usize = 5;
const GRID_COL_CENTER: f32 = 2.0;
const GRID_ROW_CENTER: f32 = 0.5;
const GRID_SPACING_WIDE: f32 = 3.0;
const GRID_SPACING_GPU: f32 = 2.2;
const GRID_SPACING_SIM: f32 = 2.5;
const INTACT_SIZE: [f32; 3] = [1.4, 0.6, 0.3];
const INTACT_HALF: Vec3 = Vec3::new(0.7, 0.3, 0.15);
const STANDALONE_START_Y: f32 = 0.8;
const MULTIPART_START_Y: f32 = 0.9;
const GPU_START_Y: f32 = 0.5;
const PRE_BREAK_VX: f32 = 0.5;
const STANDALONE_OUTWARD: f32 = 0.4;
const MULTIPART_OUTWARD: f32 = 0.6;
const STANDALONE_MASS: f32 = 5.0;
const MULTIPART_MASS: f32 = 4.0;
const BACK_PROJ_TOL: f32 = 1.0e-4;
const RAY_Y_TOL: f32 = 0.25;
const CAMERA_POS_STANDALONE: Vec3 = Vec3::new(0.0, 12.0, 18.0);
const CAMERA_POS_MULTIPART: Vec3 = Vec3::new(0.0, 10.0, 18.0);
const CAMERA_POS_SWAP: Vec3 = Vec3::new(0.0, 2.0, 5.0);
const CAMERA_FAR: f32 = 120.0;
const OFFSCREEN_SIZE: u32 = 128;
const SWAP_OFFSCREEN_SIZE: u32 = 64;

fn grid_position(copy: usize, spacing: f32, y_pos: f32) -> Vec3 {
	let col = (copy % GRID_COLS) as f32;
	let row = (copy / GRID_COLS) as f32;

	Vec3::new(
		(col - GRID_COL_CENTER) * spacing,
		y_pos,
		(row - GRID_ROW_CENTER) * spacing,
	)
}

fn standalone_part_specs(
	piece_assets: &[Arc<Asset>],
	specs: &[TenPartSpec; TEN_PARTS],
) -> Vec<PartSpec> {
	specs
		.iter()
		.enumerate()
		.map(|(idx, spec)| {
			PartSpec::named(spec.name)
				.with_asset(Arc::clone(&piece_assets[idx]))
				.with_local_transform(Transform3d::from_translation(spec.offset))
		})
		.collect()
}

#[test]
fn standalone_piece_assets_hide_whole_atomically_and_share_draws_across_ten_copies() {
	let mut app = new_e2_app();
	let mut sync = SceneSync::default();
	let mut scene = SceneSync::empty_scene();
	let intact_asset = Arc::new(Asset::box_mesh(
		INTACT_SIZE,
		ProceduralMaterial::new().named("intact"),
	));
	let piece_assets = build_ten_standalone_piece_assets();
	let specs = ten_part_specs();

	let wholes = spawn_ten_intact_copies(app.world_mut(), &intact_asset);
	sync_and_advance(app.world_mut(), &mut sync, &mut scene);
	assert_eq!(sync.loaded_asset_count(), 1);

	let (total_pieces, max_spawn_jump) =
		break_ten_standalone_copies(app.world_mut(), &wholes, &piece_assets, &specs);
	assert_eq!(total_pieces, TEN_COPIES * TEN_PARTS);
	assert!(max_spawn_jump <= MAX_BREAK_JUMP_M);

	sync_and_advance(app.world_mut(), &mut sync, &mut scene);
	assert_eq!(sync.loaded_asset_count(), TEN_PARTS + 1);
	assert!(raycast_hits_center(
		&scene,
		wholes[0].1 + specs[0].offset,
		None,
		RAY_Y_TOL
	));

	eprintln!(
		"E2_STANDALONE_SCENE_SHARING: copies={TEN_COPIES} total_pieces={total_pieces} \
		 loaded_assets={} drawn_nodes={} max_spawn_jump={max_spawn_jump:.2e}m",
		sync.loaded_asset_count(),
		sync.drawn_node_count()
	);

	verify_standalone_gpu_draw_sharing(&piece_assets, &specs);
}

fn spawn_ten_intact_copies(world: &mut World, intact_asset: &Arc<Asset>) -> Vec<(Entity, Vec3)> {
	let mut wholes = Vec::with_capacity(TEN_COPIES);

	for copy in 0..TEN_COPIES {
		let pos = grid_position(copy, GRID_SPACING_WIDE, STANDALONE_START_Y);
		let mut body = RigidBody::dynamic(STANDALONE_MASS);
		body.linear_velocity = Vec3::new(PRE_BREAK_VX, 0.0, 0.0);
		let entity = world.spawn((
			Transform3d::from_translation(pos),
			Mesh3d::new(Arc::clone(intact_asset)),
			body,
			Collider::cuboid(INTACT_HALF),
		));
		wholes.push((entity, pos));
	}

	wholes
}

fn break_ten_standalone_copies(
	world: &mut World,
	wholes: &[(Entity, Vec3)],
	piece_assets: &[Arc<Asset>],
	specs: &[TenPartSpec; TEN_PARTS],
) -> (usize, f32) {
	let mut total_pieces = 0_usize;
	let mut max_jump = 0.0_f32;

	for &(whole, base_pos) in wholes {
		let report = break_into_parts(
			world,
			whole,
			FractureOptions {
				parts: standalone_part_specs(piece_assets, specs),
				outward_speed: STANDALONE_OUTWARD,
				back_project_dt: FIXED_DT,
				..FractureOptions::default()
			},
		)
		.expect("standalone piece fracture must succeed");

		assert!(!world.get_component::<Mesh3d>(whole).unwrap().visible);
		assert_eq!(report.pieces.len(), TEN_PARTS);
		max_jump = max_jump.max(check_standalone_pieces(
			world,
			&report.pieces,
			base_pos,
			piece_assets,
			specs,
		));
		total_pieces += report.pieces.len();
	}

	(total_pieces, max_jump)
}

fn check_standalone_pieces(
	world: &World,
	pieces: &[Entity],
	base_pos: Vec3,
	piece_assets: &[Arc<Asset>],
	specs: &[TenPartSpec; TEN_PARTS],
) -> f32 {
	let mut max_jump = 0.0_f32;

	for (idx, &piece) in pieces.iter().enumerate() {
		let mesh = world.get_component::<Mesh3d>(piece).unwrap();
		assert!(mesh.visible);
		assert!(Arc::ptr_eq(&mesh.asset, &piece_assets[idx]));

		let actual = world
			.get_component::<Transform3d>(piece)
			.unwrap()
			.translation;
		let expected = base_pos + specs[idx].offset;
		max_jump = max_jump.max(actual.distance(expected));

		let prev_pos = world
			.get_component::<PreviousTransform>(piece)
			.unwrap()
			.translation();
		let expected_prev = expected - Vec3::new(PRE_BREAK_VX * FIXED_DT, 0.0, 0.0);
		assert!(
			prev_pos.distance(expected_prev) < BACK_PROJ_TOL,
			"back-projected TAA prev mismatch: actual={prev_pos:?} expected={expected_prev:?}"
		);
	}

	max_jump
}

/// Renders 1 broken copy vs 10 broken copies (100 pieces) on a headless GPU
/// and asserts that `FrameStats.draws` stays completely flat across copies.
fn verify_standalone_gpu_draw_sharing(
	piece_assets: &[Arc<Asset>],
	specs: &[TenPartSpec; TEN_PARTS],
) {
	let Ok(gpu) = leptoskit_3d::Gpu::headless() else {
		return;
	};

	let (one_stats, one_assets) = render_standalone_copies(&gpu, 1, piece_assets, specs);
	let (ten_stats, ten_assets) = render_standalone_copies(&gpu, TEN_COPIES, piece_assets, specs);

	assert_eq!(one_assets, TEN_PARTS);
	assert_eq!(ten_assets, TEN_PARTS);
	assert_eq!(one_stats.instances, TEN_PARTS as u32);
	assert_eq!(ten_stats.instances, (TEN_COPIES * TEN_PARTS) as u32);
	assert_eq!(ten_stats.draws, one_stats.draws);
	assert!(ten_stats.draws <= TEN_PARTS as u32);

	eprintln!(
		"E2_STANDALONE_DRAW_SHARING: 1_copy(draws={}, instances={}, assets={one_assets}) \
		 10_copies(draws={}, instances={}, assets={ten_assets})",
		one_stats.draws, one_stats.instances, ten_stats.draws, ten_stats.instances,
	);
}

fn render_standalone_copies(
	gpu: &leptoskit_3d::Gpu,
	copies: usize,
	piece_assets: &[Arc<Asset>],
	specs: &[TenPartSpec; TEN_PARTS],
) -> (FrameStats, usize) {
	let mut world = World::new();
	spawn_camera_and_light(&mut world, CAMERA_POS_STANDALONE);
	let intact = Arc::new(Asset::box_mesh([1.0; 3], ProceduralMaterial::new()));

	for copy in 0..copies {
		let pos = grid_position(copy, GRID_SPACING_GPU, GPU_START_Y);
		let whole = world.spawn((
			Transform3d::from_translation(pos),
			Mesh3d::new(Arc::clone(&intact)),
		));
		break_into_parts(
			&mut world,
			whole,
			FractureOptions {
				parts: standalone_part_specs(piece_assets, specs),
				..FractureOptions::default()
			},
		)
		.unwrap();
	}

	let mut sync = SceneSync::default();
	let mut renderer = leptoskit_3d::Renderer::with_world(gpu, SceneSync::empty_scene());
	let stats = render_one_frame(&mut world, &mut sync, &mut renderer, OFFSCREEN_SIZE);

	(stats, sync.loaded_asset_count())
}

#[test]
fn ten_copies_of_multipart_model_share_draws_and_render_with_taa() {
	let asset = build_ten_part_asset();
	let mut app = new_e2_app();
	let mut sync = SceneSync::default();
	let mut scene = SceneSync::empty_scene();

	let t_break_start = Instant::now();
	let groups = spawn_and_break_ten_multipart(app.world_mut(), &asset);
	let break_elapsed = t_break_start.elapsed();

	sync_and_advance(app.world_mut(), &mut sync, &mut scene);
	assert_eq!(sync.loaded_asset_count(), 1);
	assert_eq!(sync.drawn_node_count(), TEN_COPIES);

	let t_sim_start = Instant::now();
	let settle_steps = step_until_all_groups_settle(&mut app, &groups, &mut sync, &mut scene);
	let sim_elapsed = t_sim_start.elapsed();

	assert!(settle_steps > 0, "all 100 pieces must settle within 8s");
	assert_eq!(sync.loaded_asset_count(), 1);

	let ms_total = sim_elapsed.as_secs_f64() * 1.0e3;
	eprintln!(
		"E2_10X10_MULTIPART_PERF: break_100_pieces={:.3}ms settle_100_pieces={ms_total:.2}ms \
		 ({settle_steps} steps, {:.3}ms/step) assets={}",
		break_elapsed.as_secs_f64() * 1.0e3,
		ms_total / settle_steps as f64,
		sync.loaded_asset_count()
	);

	verify_multipart_gpu_draw_sharing_and_taa(&asset);
}

fn spawn_and_break_ten_multipart(world: &mut World, asset: &Arc<Asset>) -> Vec<Entity> {
	let mut groups = Vec::with_capacity(TEN_COPIES);

	for copy in 0..TEN_COPIES {
		let pos = grid_position(copy, GRID_SPACING_SIM, MULTIPART_START_Y);
		let whole = world.spawn((
			Transform3d::from_translation(pos),
			Mesh3d::new(Arc::clone(asset)),
			RigidBody::dynamic(MULTIPART_MASS),
			Collider::cuboid(INTACT_HALF),
		));
		let report = break_into_parts(
			world,
			whole,
			FractureOptions {
				outward_speed: MULTIPART_OUTWARD,
				..FractureOptions::default()
			},
		)
		.expect("multi-part fracture must succeed");
		assert_eq!(report.pieces.len(), TEN_PARTS);
		groups.push(whole);
	}

	groups
}

fn step_until_all_groups_settle(
	app: &mut leptoskit_game::GameApp,
	groups: &[Entity],
	sync: &mut SceneSync,
	scene: &mut leptoskit_3d::World,
) -> usize {
	for step in 0..MAX_SETTLE_STEPS {
		app.step_fixed();
		sync_and_advance(app.world_mut(), sync, scene);

		let all_settled = groups.iter().all(|&group| {
			app.world()
				.get_component::<FractureGroup>(group)
				.is_some_and(|g| g.state == FractureState::Settled)
		});

		if all_settled {
			return step + 1;
		}
	}

	0
}

/// Renders 1 vs 10 multi-part models with `AntiAliasing::OverTime` across
/// intact -> broken -> settled phases and verifies flat draw batching and
/// intact-to-pieces `World::swap_model` continuity.
fn verify_multipart_gpu_draw_sharing_and_taa(asset: &Arc<Asset>) {
	let Ok(gpu) = leptoskit_3d::Gpu::headless() else {
		return;
	};

	let (one_intact, one_broken, one_still, one_assets) =
		render_multipart_lifecycle(&gpu, 1, asset);
	let (ten_intact, ten_broken, ten_still, ten_assets) =
		render_multipart_lifecycle(&gpu, TEN_COPIES, asset);

	assert_eq!(one_assets, 1);
	assert_eq!(ten_assets, 1);
	assert_eq!(one_broken.instances, TEN_PARTS as u32);
	assert_eq!(ten_broken.instances, (TEN_COPIES * TEN_PARTS) as u32);
	assert_eq!(ten_still.instances, (TEN_COPIES * TEN_PARTS) as u32);
	assert_eq!(ten_broken.draws, one_broken.draws);
	assert_eq!(ten_broken.draws, ten_intact.draws);
	assert_eq!(ten_still.draws, ten_broken.draws);
	assert_eq!(one_still.draws, one_intact.draws);

	verify_swap_model_intact_to_pieces(&gpu, asset);

	eprintln!(
		"E2_MULTIPART_DRAW_SHARING: 1_copy(draws={}, instances={}, assets={one_assets}) \
		 10_copies(intact_draws={}, broken_draws={}, still_draws={}, instances={}, assets={ten_assets})",
		one_broken.draws,
		one_broken.instances,
		ten_intact.draws,
		ten_broken.draws,
		ten_still.draws,
		ten_broken.instances,
	);
}

fn render_multipart_lifecycle(
	gpu: &leptoskit_3d::Gpu,
	copies: usize,
	asset: &Arc<Asset>,
) -> (FrameStats, FrameStats, FrameStats, usize) {
	let mut world = World::new();
	enable_taa_settings(&mut world);
	spawn_camera_and_light(&mut world, CAMERA_POS_MULTIPART);

	let mut groups = Vec::with_capacity(copies);

	for copy in 0..copies {
		let pos = grid_position(copy, GRID_SPACING_GPU, GPU_START_Y);
		groups.push(world.spawn((
			Transform3d::from_translation(pos),
			Mesh3d::new(Arc::clone(asset)),
		)));
	}

	let mut sync = SceneSync::default();
	let mut renderer = leptoskit_3d::Renderer::with_world(gpu, SceneSync::empty_scene());
	let intact = render_one_frame(&mut world, &mut sync, &mut renderer, OFFSCREEN_SIZE);

	for &whole in &groups {
		break_into_parts(&mut world, whole, FractureOptions::default()).unwrap();
	}

	let broken = render_one_frame(&mut world, &mut sync, &mut renderer, OFFSCREEN_SIZE);
	settle_all_groups(&mut world, &groups);
	let still = render_one_frame(&mut world, &mut sync, &mut renderer, OFFSCREEN_SIZE);

	(intact, broken, still, sync.loaded_asset_count())
}

fn settle_all_groups(world: &mut World, groups: &[Entity]) {
	for &whole in groups {
		let pieces = world
			.get_component::<FractureGroup>(whole)
			.unwrap()
			.pieces
			.clone();

		for piece in pieces {
			settle_part_body(world, piece);
		}
	}
}

fn verify_swap_model_intact_to_pieces(gpu: &leptoskit_3d::Gpu, pieces_asset: &Arc<Asset>) {
	let mut world = World::new();
	enable_taa_settings(&mut world);
	spawn_camera_and_light(&mut world, CAMERA_POS_SWAP);

	let intact = Arc::new(Asset::box_mesh(
		INTACT_SIZE,
		ProceduralMaterial::new().named("whole_shell"),
	));
	let whole = world.spawn((
		Transform3d::from_xyz(0.0, GPU_START_Y, 0.0),
		Mesh3d::new(intact),
	));
	let mut sync = SceneSync::default();
	let mut renderer = leptoskit_3d::Renderer::with_world(gpu, SceneSync::empty_scene());

	let before = render_one_frame(&mut world, &mut sync, &mut renderer, SWAP_OFFSCREEN_SIZE);
	let original_node = sync.node_of(whole).unwrap();
	assert_eq!(before.instances, 1);

	let report = break_into_parts(
		&mut world,
		whole,
		FractureOptions {
			pieces_asset: Some(Arc::clone(pieces_asset)),
			..FractureOptions::default()
		},
	)
	.expect("pieces_asset swap fracture must succeed");
	assert_eq!(report.pieces.len(), TEN_PARTS);

	let after = render_one_frame(&mut world, &mut sync, &mut renderer, SWAP_OFFSCREEN_SIZE);
	assert_eq!(sync.node_of(whole), Some(original_node));
	assert_eq!(after.instances, TEN_PARTS as u32);
}

fn enable_taa_settings(world: &mut World) {
	let mut settings = Render3dSettings::default();
	settings.post_process.hdr = true;
	settings.post_process.anti_aliasing = leptoskit_3d::AntiAliasing::OverTime;
	world.insert(settings);
}

fn spawn_camera_and_light(world: &mut World, camera_pos: Vec3) {
	world.spawn((
		Transform3d::from_translation(camera_pos).looking_at(Vec3::ZERO, Vec3::Y),
		Camera3d {
			far: CAMERA_FAR,
			..Camera3d::default()
		},
	));
	world.spawn((DirectionalLight3d::default(),));
}

fn render_one_frame(
	world: &mut World,
	sync: &mut SceneSync,
	renderer: &mut leptoskit_3d::Renderer,
	size: u32,
) -> FrameStats {
	let texture = renderer.offscreen(size, size).unwrap();
	let view = texture.create_view(&leptoskit_3d::wgpu::TextureViewDescriptor::default());
	let target = leptoskit_3d::RenderTarget::new(&view, texture.format(), size, size);
	propagate_transforms(world);
	sync.sync_world(world, renderer.world_mut()).unwrap();
	renderer.advance(FIXED_DT);

	renderer.render(&target).unwrap()
}
