//! What a frame costs the CPU, stage by stage, as a scene fills with things
//! that never move.
//!
//! ```sh
//! cargo test --release -p leptoskit_game --lib frame_bench -- --ignored --nocapture
//! ```

use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::FrameStats;
use leptoskit_3d::Gpu;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_3d::RenderTarget;
use leptoskit_3d::Renderer;
use leptoskit_3d::ShadowConfig;
use leptoskit_3d::wgpu;

use crate::ecs::GameApp;
use crate::ecs::Stage;
use crate::hierarchy::Transform3d;
use crate::hierarchy::propagate_transforms;
use crate::interpolate::Interpolation;
use crate::render3d::Camera3d;
use crate::render3d::DirectionalLight3d;
use crate::render3d::Mesh3d;
use crate::render3d::Render3dSettings;
use crate::scene_sync::SceneSync;

/// Drawn by the display twice as often as the simulation steps, so half the
/// frames only interpolate.
const FRAME: f32 = 1.0 / 120.0;
/// How many frames build the scene, and are not measured.
const WARM_UP: usize = 30;
/// How large the picture is.
const PICTURE: [u32; 2] = [1280, 720];
const SPACING: f32 = 3.0;
/// How many models there are for what stands still, and for what walks.
const MODELS: [usize; 2] = [28, 4];
const EYE_HEIGHT: f32 = 1.7;
const STAGES: [&str; 6] = ["update", "propagate", "sync", "advance", "render", "total"];

#[derive(Clone, Copy)]
struct Walks(f32);

/// Turns about where it stands, a little in every frame.
#[derive(Clone, Copy)]
struct Turns;

#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
	/// From eye height in the middle: the objects ahead, some of the rest.
	Street,
	/// The same, looking around.
	Around,
	/// The street under a low sun, which every object shades something from.
	Sunrise,
	/// From far above: every object.
	Above,
}

/// `still` objects on a grid and `moving` ones walking among them.
fn village(still: usize, moving: usize, view: View) -> GameApp {
	let count: usize = MODELS.iter().sum();
	let model = |index: usize| {
		let tone = index as f32 / count as f32;
		let material = ProceduralMaterial::new().base_color([tone, 0.5, 1.0 - tone, 1.0]);
		Arc::new(match index % 2 {
			0 => Asset::box_mesh([1.0, 1.0 + tone, 1.0], material),
			_ => Asset::sphere(0.5 + tone * 0.5, 8, 6, material),
		})
	};
	let models: Vec<_> = (0..count).map(model).collect();
	let (standing, walking) = models.split_at(MODELS[0]);
	let side = (still as f32).sqrt().ceil() as usize;
	let half = side as f32 * SPACING * 0.5;
	let mut app = GameApp::new().with_fixed_hz(60);
	app.insert_resource(Interpolation::default());
	let world = app.world_mut();

	for index in 0..still {
		let (row, column) = (index / side, index % side);
		world.spawn((
			Transform3d::from_xyz(
				column as f32 * SPACING - half,
				0.0,
				row as f32 * SPACING - half,
			)
			.with_rotation(Quat::from_rotation_y(index as f32)),
			// Not one model after another, as no level is laid out like that.
			Mesh3d::new(Arc::clone(&standing[index * 5 % standing.len()])),
		));
	}

	for index in 0..moving {
		let angle = index as f32 * 2.4;
		let reach = half * 0.8 * (index as f32 / moving as f32).sqrt();
		world.spawn((
			Transform3d::from_xyz(angle.cos() * reach, 0.2, angle.sin() * reach),
			Mesh3d::new(Arc::clone(&walking[index % walking.len()])),
			Walks(angle),
		));
	}

	let eye = match view {
		View::Street | View::Around | View::Sunrise => {
			Transform3d::from_xyz(0.0, EYE_HEIGHT, 0.0).looking_at(Vec3::NEG_Z, Vec3::Y)
		}
		View::Above => {
			Transform3d::from_xyz(0.0, half * 3.0 + 10.0, 0.0).looking_at(Vec3::ZERO, Vec3::Z)
		}
	};

	let camera = world.spawn((
		eye,
		Camera3d {
			far: 4_000.0,
			..Camera3d::default()
		},
	));

	if view == View::Around {
		world.insert_component(camera, Turns);
	}

	if view == View::Sunrise {
		world.spawn((DirectionalLight3d {
			direction: [-0.9, -0.2, -0.3],
			..DirectionalLight3d::default()
		},));
		world.insert(Render3dSettings {
			shadows: ShadowConfig {
				enabled: true,
				..ShadowConfig::default()
			},
			..Render3dSettings::default()
		});
	}

	app.add_fn(Stage::Update, "turn", |world| {
		world.for_each::<(&mut Transform3d, &Turns)>(|(place, _)| {
			place.rotation = Quat::from_rotation_y(0.01) * place.rotation;
		});
	});
	app.add_fn(Stage::FixedUpdate, "walk", |world| {
		world.for_each::<(&mut Transform3d, &Walks)>(|(place, walks)| {
			place.translation += Vec3::new(walks.0.cos(), 0.0, walks.0.sin()) * 0.01;
		});
	});
	app
}

/// Runs a scene for `frames` frames and prints the middle time of each stage.
fn measure(gpu: &Gpu, still: usize, moving: usize, view: View, frames: usize) {
	let mut app = village(still, moving, view);
	let mut sync = SceneSync::default();
	let mut renderer = Renderer::with_world(gpu, SceneSync::scene());
	let [width, height] = PICTURE;
	let texture = renderer.offscreen(width, height).unwrap();
	let picture = texture.create_view(&wgpu::TextureViewDescriptor::default());
	let target = RenderTarget::new(&picture, texture.format(), width, height);
	let mut times: [Vec<Duration>; STAGES.len()] = Default::default();
	let mut drawn = FrameStats::default();

	for frame in 0..frames + WARM_UP {
		let mut marks = [Instant::now(); STAGES.len()];
		app.update(FRAME);
		marks[1] = Instant::now();
		propagate_transforms(app.world_mut());
		marks[2] = Instant::now();
		sync.sync(app.world_mut(), renderer.world_mut(), &mut |_, _, _| {
			Vec::new()
		})
		.unwrap();
		marks[3] = Instant::now();

		renderer.advance(FRAME);
		marks[4] = Instant::now();
		drawn = renderer.render(&target).unwrap();
		marks[5] = Instant::now();
		gpu.device()
			.poll(wgpu::PollType::wait_indefinitely())
			.unwrap();

		if frame >= WARM_UP {
			for stage in 0..STAGES.len() - 1 {
				times[stage].push(marks[stage + 1] - marks[stage]);
			}

			times[STAGES.len() - 1].push(marks[5] - marks[0]);
		}
	}

	print!("{still:>6} + {moving:<4} {view:<7?}");

	for list in &mut times {
		list.sort_unstable();
		print!("{:>10.1}", list[list.len() / 2].as_secs_f64() * 1e6);
	}

	let total = &times[STAGES.len() - 1];
	println!(
		"{:>10.1}{:>9}{:>7}{:>9}",
		total[total.len() / 10].as_secs_f64() * 1e6,
		drawn.instances,
		drawn.draws,
		drawn.shadow_draws,
	);
}

#[test]
#[ignore = "a benchmark: run it on purpose, in release"]
fn frame_bench() {
	let gpu = match Gpu::headless() {
		Ok(gpu) => gpu,
		Err(leptoskit_3d::Error::NoAdapter(_)) => return,
		Err(error) => panic!("{error}"),
	};

	print!("{:<21}", "still + moving, µs");

	for stage in STAGES {
		print!("{stage:>10}");
	}

	println!(
		"{:>10}{:>9}{:>7}{:>9}",
		"p10", "in view", "draws", "shadows"
	);

	for (still, moving, frames) in [
		(45, 5, 600),
		(300, 200, 400),
		(4_800, 200, 200),
		(20_000, 200, 120),
	] {
		for view in [View::Street, View::Around, View::Sunrise, View::Above] {
			measure(&gpu, still, moving, view, frames);
		}
	}
}
