//! Integration tests for `leptoskit_game` PR C.4:
//! - True multi-core conflict-free parallel ECS wave execution (`rayon::scope`)
//! - 3D Transform hierarchy + rigid-body physics + spatial audio + animation/IK
//! - Unified `leptoskit_3d` PBR + `leptoskit_canvas` HUD + diegetic `WorldUiQuad`
//!   live GPU rendering via `GameSession`

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use glam::Vec3;
use leptoskit_game::AudioClip;
use leptoskit_game::AudioListener;
use leptoskit_game::AudioMixer;
use leptoskit_game::AudioPlugin;
use leptoskit_game::Camera3d;
use leptoskit_game::Collider;
use leptoskit_game::DirectionalLight3d;
use leptoskit_game::GameApp;
use leptoskit_game::GameSession;
use leptoskit_game::GlobalTransform;
use leptoskit_game::Mesh3d;
use leptoskit_game::PhysicsPlugin;
use leptoskit_game::PointLight3d;
use leptoskit_game::RigidBody;
use leptoskit_game::Schedule;
use leptoskit_game::SpatialAudioSource;
use leptoskit_game::SystemAccess;
use leptoskit_game::SystemConfig;
use leptoskit_game::Transform3d;
use leptoskit_game::TransformHierarchyPlugin;
use leptoskit_game::World;
use leptoskit_game::WorldUiQuad;
use leptoskit_game::WorldUiStore;
use leptoskit_game::leptoskit_3d::Asset;
use leptoskit_game::leptoskit_3d::ProceduralMaterial;
use leptoskit_game::set_parent;
use leptoskit_native::components::Button;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;

#[derive(Clone, Copy)]
struct PosX(f32);
#[derive(Clone, Copy)]
struct VelX(f32);
#[derive(Clone, Copy)]
struct Health(f32);
#[derive(Clone, Copy)]
struct Regen(f32);

#[derive(Clone, Copy)]
struct Shield(f32);

#[test]
fn parallel_ecs_waves_execute_disjoint_systems_concurrently_without_races() {
	let mut world = World::new();
	world.spawn_batch_discard((0..16_384).map(|i| {
		(
			PosX(i as f32),
			VelX(2.0),
			Health(50.0),
			Regen(1.5),
			Shield(10.0),
		)
	}));

	let read_count = Arc::new(AtomicUsize::new(0));
	let read_counter = Arc::clone(&read_count);

	let mut schedule = Schedule::default();
	// Three disjoint writers + one read-only observer sharing VelX/Regen => 1 single conflict-free wave!
	schedule.add_system(SystemConfig::parallel_write_2::<PosX, VelX>(
		"integrate_pos",
		|pos, vel, _| {
			for (p, v) in pos.iter_mut().zip(vel.iter()) {
				p.0 += v.0;
			}
		},
	));
	schedule.add_system(SystemConfig::parallel_write_2::<Health, Regen>(
		"apply_regen",
		|hp, reg, _| {
			for (h, r) in hp.iter_mut().zip(reg.iter()) {
				h.0 += r.0;
			}
		},
	));
	schedule.add_system(SystemConfig::parallel_write_1::<Shield>(
		"charge_shield",
		|shields, _| {
			for s in shields.iter_mut() {
				s.0 += 5.0;
			}
		},
	));
	schedule.add_system(SystemConfig::parallel_read(
		"count_velocities",
		SystemAccess::default().read::<VelX>().read::<Regen>(),
		move |view| {
			let mut local = 0_usize;
			view.for_each_read::<(&VelX, &Regen)>(|_| local += 1);
			read_counter.store(local, Ordering::SeqCst);
		},
	));

	assert_eq!(
		schedule.wave_count(),
		1,
		"all 4 disjoint systems must pack into 1 parallel wave"
	);
	schedule.run(&mut world);
	schedule.run(&mut world);

	assert_eq!(read_count.load(Ordering::SeqCst), 16_384);
	let mut checked = 0_usize;
	world.for_each_read::<(&PosX, &Health, &Shield)>(|(p, h, s)| {
		assert!((h.0 - 53.0).abs() < 1.0e-4);
		assert!((s.0 - 20.0).abs() < 1.0e-4);
		assert!(p.0 >= 4.0);
		checked += 1;
	});
	assert_eq!(checked, 16_384);
}

#[test]
fn unified_3d_game_session_renders_pbr_physics_world_ui_and_hud_on_gpu() {
	let mut app = GameApp::new();
	app.add_plugin(PhysicsPlugin)
		.add_plugin(TransformHierarchyPlugin)
		.add_plugin(AudioPlugin);

	// Register a procedural audio clip and attach listener to camera.
	let clip_id = app
		.world_mut()
		.get_mut::<AudioMixer>()
		.unwrap()
		.add_clip(AudioClip::sine(440.0, 0.5, 48_000));

	// Camera at (0, 1.5, 5.0) looking toward origin.
	app.world_mut().spawn((
		Transform3d::from_xyz(0.0, 1.5, 5.0).looking_at(Vec3::new(0.0, 1.0, 0.0), Vec3::Y),
		Camera3d::default(),
		AudioListener::default(),
	));

	// Key light + warm local point light.
	app.world_mut().spawn((DirectionalLight3d::default(),));
	app.world_mut().spawn((
		Transform3d::from_xyz(2.5, 3.0, 2.5),
		PointLight3d {
			color: [1.0, 0.85, 0.65],
			intensity: 18.0,
			range: 15.0,
		},
	));

	// Ground plane.
	let floor_asset = Arc::new(Asset::plane(
		12.0,
		12.0,
		2,
		ProceduralMaterial::new()
			.base_color([0.18, 0.22, 0.28, 1.0])
			.roughness(0.75),
	));
	app.world_mut().spawn((
		Transform3d::IDENTITY,
		Collider::plane(Vec3::Y, 0.0),
		Mesh3d::new(floor_asset),
	));

	// Bouncing clearcoat PBR red sphere + child metallic orb + 3D spatial sound emitter.
	let sphere_asset = Arc::new(Asset::sphere(
		0.7,
		24,
		16,
		ProceduralMaterial::new()
			.base_color([0.9, 0.12, 0.12, 1.0])
			.roughness(0.35)
			.clearcoat(1.0, 0.06),
	));
	let ball = app.world_mut().spawn((
		Transform3d::from_xyz(-0.9, 2.2, 0.0),
		RigidBody::dynamic(1.0),
		Collider::sphere(0.7),
		Mesh3d::new(sphere_asset),
		SpatialAudioSource::new(clip_id).looping(true),
	));
	let orb_asset = Arc::new(Asset::sphere(
		0.22,
		16,
		12,
		ProceduralMaterial::new()
			.base_color([0.95, 0.8, 0.25, 1.0])
			.metallic(0.95)
			.roughness(0.15),
	));
	let orb = app
		.world_mut()
		.spawn((Transform3d::from_xyz(0.0, 1.1, 0.0), Mesh3d::new(orb_asset)));
	assert!(set_parent(app.world_mut(), orb, ball));

	// Diegetic 3D WorldUiQuad floating to the right (+X = 1.4) with a real leptoskit Button!
	let boosted = Arc::new(AtomicBool::new(false));
	let boost_flag = Arc::clone(&boosted);
	let panel_id = app
		.world_mut()
		.get_or_insert_default::<WorldUiStore>()
		.create_panel(
			200,
			100,
			View().class("w-full h-full bg-emerald-600 p-2").child(
				Button("Boost")
					.class("w-full h-full bg-white text-black")
					.on_press(move || boost_flag.store(true, Ordering::SeqCst)),
			),
		);
	app.world_mut().spawn((
		Transform3d::from_xyz(1.4, 1.3, 0.0),
		WorldUiQuad::new(panel_id, 1.5, 0.8),
	));

	let mut session = GameSession::new(app, 192, 128);
	let hud_fn = |_world: &World| {
		View().class("w-full h-full").child(
			View()
				.class("absolute bottom-0 left-0 right-0 h-10 bg-black flex-row items-center px-2")
				.child(Text("3D PBR + HUD").class("text-white text-sm")),
		)
	};

	// Step several frames so physics drops the sphere, hierarchy moves its child orb,
	// and spatial audio syncs positions.
	let mut last_frame = None;

	for _ in 0..8 {
		match session.step_and_render(1.0 / 60.0, hud_fn) {
			Ok(rgba) => last_frame = Some(rgba),
			Err(leptoskit_game::Error::Gpu(_)) => return, // headless env without GPU adapter
			Err(other) => panic!("unexpected render error: {other}"),
		}
	}

	let rgba = last_frame.expect("frame must have rendered");
	assert_eq!(rgba.len(), 192 * 128 * 4);

	// Bottom HUD bar must be opaque black (composited cleanly over 3D render!).
	let hud_px_idx = ((124 * 192) + 180) * 4;
	assert_eq!(&rgba[hud_px_idx..hud_px_idx + 4], &[0, 0, 0, 255]);

	// 3D viewport pixels above HUD must contain brightly lit geometry (red sphere / white UI panel).
	let bright_3d_pixels = (0..100)
		.flat_map(|y| (0..192).map(move |x| (x, y)))
		.filter(|&(x, y)| {
			let idx = (y * 192 + x) * 4;
			u32::from(rgba[idx]) + u32::from(rgba[idx + 1]) + u32::from(rgba[idx + 2]) > 260
		})
		.count();
	assert!(
		bright_3d_pixels > 150,
		"expected lit 3D PBR sphere & diegetic WorldUiQuad, got {bright_3d_pixels} bright pixels"
	);

	// Verify hierarchy followed physics drop.
	let ball_y = session
		.app()
		.world()
		.get_component::<GlobalTransform>(ball)
		.unwrap()
		.translation()
		.y;
	let orb_y = session
		.app()
		.world()
		.get_component::<GlobalTransform>(orb)
		.unwrap()
		.translation()
		.y;
	assert!(ball_y < 2.2, "gravity must have pulled sphere downward");
	assert!(
		(orb_y - (ball_y + 1.1)).abs() < 0.05,
		"child orb must track parent sphere"
	);

	// Verify 3D raycast hits diegetic WorldUiQuad and clicks Button("Boost")!
	let hit = session
		.tap_world_ui_ray(Vec3::new(1.4, 1.3, 4.0), Vec3::NEG_Z)
		.expect("ray aimed at WorldUiQuad must hit");
	assert!(hit.1.hit_control);
	assert!(
		boosted.load(Ordering::SeqCst),
		"3D world-UI button press must fire callback"
	);

	// Verify spatial audio pans left toward the sphere at x = -0.9!
	let mixer = session.app().world().get::<AudioMixer>().unwrap().clone();
	let mut pcm = vec![0.0_f32; 256 * 2];
	mixer.mix_world(session.app_mut().world_mut(), &mut pcm);
	let left_energy: f32 = pcm.as_chunks::<2>().0.iter().map(|f| f[0] * f[0]).sum();
	let right_energy: f32 = pcm.as_chunks::<2>().0.iter().map(|f| f[1] * f[1]).sum();
	assert!(
		left_energy > right_energy,
		"audio from sphere at x=-0.9 must pan louder in left ear ({left_energy} vs {right_energy})"
	);
}
