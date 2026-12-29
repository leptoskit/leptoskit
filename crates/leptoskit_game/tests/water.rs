//! Water in a game's world is drawn with its 3D scene and moves on the game's
//! clock. `leptoskit_3d`'s `src/renderer/water/tests.rs` checks the water itself.
#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;

use glam::Vec2;
use glam::Vec3;
use leptoskit_canvas::leptoskit_gpu::GpuHub;
use leptoskit_game::Camera3d;
use leptoskit_game::GameApp;
use leptoskit_game::GameRenderer3d;
use leptoskit_game::Mesh3d;
use leptoskit_game::Render3dSettings;
use leptoskit_game::Stage;
use leptoskit_game::Time;
use leptoskit_game::Transform3d;
use leptoskit_game::leptoskit_3d::Asset;
use leptoskit_game::leptoskit_3d::HdrImage;
use leptoskit_game::leptoskit_3d::ProceduralMaterial;
use leptoskit_game::leptoskit_3d::Sky;
use leptoskit_game::leptoskit_3d::water::Disturbance;
use leptoskit_game::leptoskit_3d::water::Water;
use leptoskit_game::propagate_transforms;

const FRAME: f32 = 1.0 / 60.0;

/// A creek a metre deep, seen from the bank.
struct Creek {
	app: GameApp,
	renderer: GameRenderer3d,
}

fn sky() -> HdrImage {
	HdrImage::procedural_sky(
		[0.1, 0.3, 0.9],
		[0.9, 0.6, 0.3],
		[0.1; 3],
		[0.3, 0.4, -1.0],
		[1.0, 0.8, 0.5],
		4.0,
		64,
		32,
	)
}

fn water() -> Water {
	Water::under(&sky()).interactions(Vec2::ZERO, 8.0, |_| -1.0)
}

impl Creek {
	/// `None` where there is no GPU.
	fn new() -> Option<Self> {
		if GpuHub::global().device(None).is_err() {
			eprintln!("skipping: no GPU");

			return None;
		}

		let mut app = GameApp::new();
		let world = app.world_mut();
		let mut settings = Render3dSettings::default();
		settings.post_process.hdr = true;
		world.insert(settings);
		let bed = Asset::plane(20.0, 20.0, 1, ProceduralMaterial::new());
		world.spawn((
			Transform3d::from_xyz(0.0, -1.0, 0.0),
			Mesh3d::new(Arc::new(bed)),
		));
		world.spawn((
			Transform3d::from_xyz(0.0, 1.5, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
			Camera3d::default(),
		));
		Some(Self {
			app,
			renderer: GameRenderer3d::new().unwrap(),
		})
	}

	fn frame(&mut self, seconds: f32) -> Vec<u8> {
		self.app.update(seconds);
		let world = self.app.world_mut();
		propagate_transforms(world);
		self.renderer.render_frame(world, None, 96, 64).unwrap()
	}
}

#[test]
fn water_in_the_world_is_drawn_until_it_is_taken_out() {
	let Some(mut creek) = Creek::new() else {
		return;
	};
	let dry = creek.frame(FRAME);
	creek.app.world_mut().insert(water());
	assert_ne!(creek.frame(FRAME), dry);
	creek.app.world_mut().remove_resource::<Water>();
	assert_eq!(creek.frame(FRAME), dry);
}

#[test]
fn water_mirrors_the_sky_of_the_scene_before_its_own() {
	let Some(mut creek) = Creek::new() else {
		return;
	};
	let mut draw = |water: Water, sky: Option<Sky>| {
		let world = creek.app.world_mut();
		world.get_mut::<Render3dSettings>().unwrap().sky = sky;
		world.insert(water);
		creek.frame(0.0)
	};
	let noon = Some(Sky::default());
	assert_ne!(
		draw(Water::under(&sky()), None),
		draw(Water::default(), None)
	);
	assert_eq!(
		draw(Water::under(&sky()), noon),
		draw(Water::default(), noon)
	);
}

#[test]
fn water_moves_on_the_games_clock_and_a_system_can_touch_it() {
	let Some(mut creek) = Creek::new() else {
		return;
	};
	creek.app.world_mut().insert(water());
	creek.frame(FRAME);
	let before = creek.frame(0.0);
	assert_eq!(creek.frame(0.0), before, "no time passed");
	creek.app.world_mut().get_mut::<Time>().unwrap().time_scale = 0.0;
	assert_eq!(creek.frame(FRAME), before, "the game is paused");
	creek.app.world_mut().get_mut::<Time>().unwrap().time_scale = 1.0;
	assert_ne!(creek.frame(FRAME), before);

	// The same creek and the same frames, and a stone dropped into one of them.
	let run = |stone: bool| {
		let mut creek = Creek::new().unwrap();
		creek.app.world_mut().insert(water());
		let mut dropped = !stone;
		creek
			.app
			.add_fn(Stage::FixedUpdate, "drop a stone", move |world| {
				if !std::mem::replace(&mut dropped, true) {
					let water = world.get_mut::<Water>().unwrap();
					let taken = water.disturb(&[Disturbance {
						position: Vec2::ZERO,
						radius: 0.2,
						speed: -2.0,
						velocity: Vec2::ZERO,
					}]);
					assert_eq!(taken, 1);
				}
			});
		(0..10).fold(Vec::new(), |_, _| creek.frame(FRAME))
	};
	let still = run(false);
	assert_eq!(run(false), still);
	assert_ne!(run(true), still);
}

#[test]
fn a_camera_that_dives_draws_the_scene_without_its_water() {
	let Some(mut creek) = Creek::new() else {
		return;
	};
	let mut deep = water();
	deep.set_level(2.0);
	let dry = creek.frame(FRAME);
	creek.app.world_mut().insert(deep);
	assert_eq!(creek.frame(FRAME), dry);
	creek
		.app
		.world_mut()
		.get_mut::<Water>()
		.unwrap()
		.set_level(0.0);
	assert_ne!(creek.frame(FRAME), dry);
}
