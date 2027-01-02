//! Draws scenes whose frames are mixed over time, and compares them with
//! pictures that have 64 samples in each pixel. Machines with no GPU adapter,
//! or one without HDR post-processing, skip these tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use leptoskit_3d::glam::Mat4;
use leptoskit_3d::glam::Quat;
use leptoskit_3d::glam::Vec2;
use leptoskit_3d::glam::Vec3;
use leptoskit_3d::*;
use support::card::encoded;
use support::card::linear;
use support::fixture;

const WIDTH: u32 = 192;
const HEIGHT: u32 = 128;
const SECONDS: f32 = 1.0 / 60.0;
/// Enough frames for a still picture to be finished, and one to begin with.
const FINISHED: u32 = 65;
/// How far the first frame after a cut is shifted: 1/2 and 1/3 of a pixel,
/// from its middle.
const FIRST_SHIFT: Vec2 = Vec2::new(0.0, -1.0 / 6.0);
/// The third frame's: 3/4 and 1/9.
const THIRD_SHIFT: Vec2 = Vec2::new(0.25, 1.0 / 9.0 - 0.5);

/// Enough for the past to count for as much as it ever does while anything moves.
const SETTLED: u32 = 20;
/// How many of the 64 samples of a whole picture are in a row of a pixel.
const SAMPLES_ACROSS: u32 = 8;

const MOVER: NodeId = NodeId(50);
const OTHER: NodeId = NodeId(51);

/// Where the camera is.
const EYE: Vec3 = Vec3::new(0.0, 0.9, 3.2);
const FIELD_OF_VIEW: f32 = 0.6;
const NEAR: f32 = 0.05;
const FAR: f32 = 60.0;

const LIGHT: f32 = 0.9;
const DARK: f32 = 0.02;
/// How far things go in each frame, about a pixel, and in a hurry.
const PACE: f32 = 0.02;
const RUN: f32 = 0.05;
/// Hardly any, so that it isn't still.
const CREEP: f32 = 0.001;

fn gpu() -> Option<&'static Gpu> {
	support::card::gpu().filter(|gpu| {
		let caps = gpu.capabilities();
		caps.is_modern() && caps.supports_compute && caps.supports_hdr_rgba16f_render
	})
}

/// Post-processing whose curve is the one that light is held back by when frames
/// are mixed. So a grey pixel's mean is the mean of what is shown.
fn post(anti_aliasing: AntiAliasing) -> Op {
	Op::SetPostProcess(PostProcessConfig {
		hdr: true,
		tonemap: ToneMapper::Reinhard,
		anti_aliasing,
		..PostProcessConfig::default()
	})
}

/// Bytes of RGBA, row by row.
type Picture = Vec<u8>;

/// How far two pictures are apart on average, by their squares, out of 255.
fn apart(one: &[u8], other: &[u8]) -> f32 {
	let squares = one
		.iter()
		.zip(other)
		.map(|(a, b)| (f32::from(*a) - f32::from(*b)).powi(2));
	(squares.sum::<f32>() / one.len() as f32).sqrt()
}

/// The part of a picture from the column `from` on.
fn right_of(picture: &[u8], from: u32) -> Picture {
	let row = (WIDTH * 4) as usize;
	let rows = picture.chunks(row);
	rows.flat_map(|row| &row[(from * 4) as usize..])
		.copied()
		.collect()
}

/// How far the pixels in the middle of each row are from the mean of the two
/// beside them.
fn roughness(picture: &[u8]) -> f32 {
	let columns = WIDTH / 3..WIDTH * 2 / 3;
	let rows = picture.chunks((WIDTH * 4) as usize);
	let squares = rows.flat_map(|row| {
		let red = |column: u32| f32::from(row[(column * 4) as usize]);
		let off = move |column| red(column) - f32::midpoint(red(column - 1), red(column + 1));
		columns.clone().map(move |column| off(column).powi(2))
	});
	(squares.sum::<f32>() / (columns.len() as u32 * HEIGHT) as f32).sqrt()
}

/// How far the empty background is off at most, out of 255, where nothing in the
/// `truth` is within `NEAR_BY` pixels of it to the left or right.
fn furthest_off_background(picture: &[u8], truth: &[u8]) -> u8 {
	const NEAR_BY: usize = 3;
	let row = WIDTH as usize;
	let reds = |of: &[u8]| -> Vec<u8> { of.iter().step_by(4).copied().collect() };
	let [picture, truth] = [picture, truth].map(reds);
	let background = truth[0];
	let rows = picture.chunks(row).zip(truth.chunks(row));
	let empty = rows.flat_map(|(shown, whole)| {
		let around = whole.windows(2 * NEAR_BY + 1);
		let middles = around.zip(&shown[NEAR_BY..]);
		middles.filter(|(around, _)| around.iter().all(|level| *level == background))
	});

	empty
		.map(|(_, shown)| shown.abs_diff(background))
		.max()
		.unwrap()
}

/// Whether nothing shows through any of its pixels.
fn hides_all(picture: &[u8]) -> bool {
	picture
		.as_chunks::<4>()
		.0
		.iter()
		.all(|pixel| pixel[3] == 255)
}

/// A scene in greys, a camera, and what they are drawn into.
struct Stage {
	renderer: Renderer,
	texture: wgpu::Texture,
	eye: Vec3,
	at: Vec3,
}

fn grey(level: f32) -> ProceduralMaterial {
	ProceduralMaterial::new().base_color([level, level, level, 1.0])
}

fn beside(x: f32) -> Transform {
	Transform::from_translation(x, 0.5, 0.5)
}

impl Stage {
	/// Ground with thin posts, some light and some dark.
	fn new(gpu: &Gpu, anti_aliasing: AntiAliasing) -> Self {
		let renderer = Renderer::new(gpu);
		let mut stage = Self {
			texture: renderer.offscreen(WIDTH, HEIGHT).unwrap(),
			renderer,
			eye: EYE,
			at: Vec3::new(0.0, 0.5, 0.0),
		};
		stage.apply([
			post(anti_aliasing),
			Op::SetBackdrop(Backdrop::Color([0.5, 0.5, 0.5, 1.0])),
			Op::SetLight(Light {
				direction: [-0.4, -1.0, -0.6],
				intensity: 3.0,
				ambient: 0.3,
				shadow: 0.0,
				..Light::default()
			}),
		]);
		const SIDE: f32 = 12.0;
		const APART: f32 = 0.28;

		let ground = Asset::plane(SIDE, SIDE, 1, grey(0.2));
		stage.spawn(NodeId(1), &ground, Transform::IDENTITY);

		for post in 0..12 {
			let level = if post % 3 == 0 { DARK } else { LIGHT };
			let lean = Quat::from_rotation_z(0.1 * (post % 4) as f32);
			let place = Transform::from_translation((post as f32 - 6.0) * APART, 0.5, -0.5)
				.with_rotation(lean.to_array());
			let post = NodeId(post + 2);
			stage.spawn(
				post,
				&Asset::box_mesh([0.02, 1.1, 0.02], grey(level)),
				place,
			);
		}

		stage
	}

	/// The same with a card of hair.
	fn with_hair(gpu: &Gpu, anti_aliasing: AntiAliasing) -> Self {
		let mut stage = Self::new(gpu, anti_aliasing);
		stage.spawn(OTHER, &hair(), upright(0.6));
		stage
	}

	/// The same with a dark block.
	fn with_block(gpu: &Gpu, anti_aliasing: AntiAliasing) -> Self {
		let mut stage = Self::new(gpu, anti_aliasing);
		stage.spawn(MOVER, &block(), beside(-0.5));
		stage
	}

	/// Bare ground in the light of a sun that is `radius` wide, in radians, and
	/// throws shadows.
	fn sunny(gpu: &Gpu, radius: f32) -> Self {
		let mut stage = Self::new(gpu, AntiAliasing::OverTime);
		stage.apply((2..MOVER.0).map(|node| Op::Remove { node: NodeId(node) }));
		let sky = Sky {
			toward_sun: Vec3::new(0.2, 1.0, 0.1).normalize().to_array(),
			sun_radius: radius,
			sky_illuminance: 0.0,
			visibility: f32::INFINITY,
			..Sky::default()
		};
		let light = std::f32::consts::PI / sky.pre_exposure();
		stage.apply([
			Op::SetSky(Some(Sky {
				sun_illuminance: [light; 3],
				..sky
			})),
			Op::SetShadows(ShadowConfig {
				enabled: true,
				resolution: 1024,
				..ShadowConfig::default()
			}),
		]);
		stage
	}

	/// What draws shadow maps may still be compiled on another thread. A picture
	/// that is asked for waits for it.
	fn wait_for_shadows(&mut self) {
		self.wait(1);
		self.renderer.render_to_rgba(WIDTH, HEIGHT).unwrap();
	}

	fn apply(&mut self, ops: impl IntoIterator<Item = Op>) {
		self.renderer.world_mut().apply(ops);
	}

	fn spawn(&mut self, node: NodeId, asset: &Asset, transform: Transform) {
		let id = AssetId(node.0);
		self.apply([
			Op::LoadAsset {
				asset: id,
				path: format!("models/{}.glb", id.0),
			},
			Op::Spawn {
				node,
				asset: Some(id),
				parent: None,
			},
			Op::SetTransform { node, transform },
		]);
		let world = self.renderer.world_mut();
		world.take_loads();
		world.asset_loaded(id, Ok(Arc::new(asset.clone())));
	}

	fn put(&mut self, node: NodeId, transform: Transform) {
		self.apply([Op::SetTransform { node, transform }]);
	}

	/// Moves the camera right by `x`.
	fn step(&mut self, x: f32) {
		self.eye.x += x;
		self.at.x += x;
	}

	/// What the camera sees, its picture shifted right and down by part of a
	/// pixel.
	fn view(&self, shift: Vec2) -> ViewParams {
		let (width, height) = (WIDTH as f32, HEIGHT as f32);
		let shift = Vec3::new(2.0 * shift.x / width, -2.0 * shift.y / height, 0.0);
		let projection =
			glam::camera::rh::proj::directx::perspective(FIELD_OF_VIEW, width / height, NEAR, FAR);

		ViewParams {
			view: glam::camera::rh::view::look_at_mat4(self.eye, self.at, Vec3::Y),
			projection: Mat4::from_translation(shift) * projection,
			viewport: [0.0, 0.0, width, height],
		}
	}

	/// Draws one frame from `view`.
	fn draw(&mut self, view: ViewParams) {
		self.draw_on(&[view], Background::Scene);
	}

	fn draw_on(&mut self, views: &[ViewParams], background: Background<'_>) {
		let color = self
			.texture
			.create_view(&wgpu::TextureViewDescriptor::default());
		let [width, height] = [self.texture.width(), self.texture.height()];
		let target = RenderTarget {
			views,
			background,
			..RenderTarget::new(&color, wgpu::TextureFormat::Rgba8Unorm, width, height)
		};
		self.renderer.render(&target).unwrap();
	}

	/// Goes on for `frames`, and does `change` before each of them.
	fn go(&mut self, frames: u32, mut change: impl FnMut(&mut Self, f32)) -> Picture {
		for frame in 1..=frames {
			change(self, frame as f32);
			self.renderer.advance(SECONDS);
			self.draw(self.view(Vec2::ZERO));
		}

		self.picture()
	}

	/// Goes on for `frames` in which nothing happens.
	fn wait(&mut self, frames: u32) -> Picture {
		self.go(frames, |_, _| {})
	}

	/// The scene once nothing stands in for a pipeline. The tests share a GPU, so
	/// a thread of another one may be on those that this scene needs.
	fn wait_for_pipelines(&mut self) -> Picture {
		let start = Instant::now();

		loop {
			let picture = self.wait(1);

			if self.renderer.stats().waiting == 0 {
				return picture;
			}

			assert!(start.elapsed() < Duration::from_mins(2));
			std::thread::sleep(Duration::from_millis(5));
		}
	}

	fn picture(&self) -> Picture {
		self.renderer.read_back(&self.texture).unwrap()
	}

	fn passes(&self) -> Vec<String> {
		self.renderer.last_frame_profile().pass_names.clone()
	}

	/// The scene as it is now with one sample in each pixel, at `shift` from its
	/// middle.
	fn one_sample(&mut self, shift: Vec2) -> Picture {
		self.renderer.cut();
		self.draw(self.view(shift - FIRST_SHIFT));
		self.picture()
	}

	/// How far from the truth the scene is as it is now with one sample in each
	/// pixel, and how far `smooth` is, from the column `from` on.
	fn errors(&mut self, smooth: &[u8], from: u32) -> [f32; 2] {
		let one = self.one_sample(Vec2::ZERO);
		let truth = right_of(&self.supersampled(), from);
		[&one, smooth].map(|picture| apart(&right_of(picture, from), &truth))
	}

	/// The scene as it is now with 64 samples in each pixel. They lie on a grid,
	/// where the renderer's own don't.
	fn supersampled(&mut self) -> Picture {
		let mut light = vec![0.0; (WIDTH * HEIGHT * 4) as usize];
		let samples = SAMPLES_ACROSS * SAMPLES_ACROSS;

		for sample in 0..samples {
			let [row, column] = [sample / SAMPLES_ACROSS, sample % SAMPLES_ACROSS];
			let place = Vec2::new(column as f32, row as f32) + 0.5;
			let picture = self.one_sample(place / SAMPLES_ACROSS as f32 - 0.5);

			for (sum, byte) in light.iter_mut().zip(picture) {
				*sum += linear(byte) / samples as f32;
			}
		}

		light.into_iter().map(encoded).collect()
	}
}

/// A lying card of strands that are thinner than a pixel, `apart` times as far from
/// each other as they are wide. They are in steps, like stairs.
fn strands(apart: u32) -> Asset {
	const SIDE: f32 = 1.2;
	const TEXELS: u32 = 128;
	const STEP: u32 = 9;

	let is_hair = |column: u32, row: u32| (column + row / STEP).is_multiple_of(apart);
	Asset::from_slice(&fixture::cutout_card(SIDE, TEXELS, is_hair)).unwrap()
}

fn hair() -> Asset {
	strands(4)
}

/// Stands a lying card up at `x`.
fn upright(x: f32) -> Transform {
	const PLACE: f32 = 0.6;

	let up = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
	Transform::from_translation(x, PLACE, PLACE).with_rotation(up.to_array())
}

/// Up in the sun's way to `x`, in the middle of the picture.
fn above(x: f32) -> Transform {
	const OFF: Vec3 = Vec3::new(0.8, 4.0, 0.4);
	Transform::from_translation(OFF.x + x, OFF.y, OFF.z)
}

fn block() -> Asset {
	const SIZE: [f32; 3] = [0.5, 0.7, 0.3];
	Asset::box_mesh(SIZE, grey(DARK))
}

fn ball() -> Asset {
	const SEGMENTS: u32 = 12;
	Asset::sphere(0.1, SEGMENTS, SEGMENTS, grey(0.5))
}

/// A body on eight joints.
fn body() -> Asset {
	Asset::from_slice(&fixture::character(8)).unwrap()
}

/// A head that seven shapes put bumps on.
fn head() -> Asset {
	Asset::from_slice(&fixture::bumpy_sphere(7, None)).unwrap()
}

#[test]
fn a_still_picture_is_that_of_64_samples() {
	const FALLEN: Transform = Transform::from_translation(-0.8, 0.0001, 0.9);

	let Some(gpu) = gpu() else { return };
	let mut stage = Stage::with_hair(gpu, AntiAliasing::OverTime);
	// Single hairs on the ground, which are no nearer than it is.
	stage.spawn(MOVER, &strands(12), FALLEN);
	let finished = stage.wait(FINISHED);
	let [before, now] = stage.errors(&finished, 0);
	assert!(before > 4.0 && now < 0.8, "{before} before, and {now} now");
	assert!(hides_all(&finished));
}

/// Something that happens in every frame of a scene, and how.
type Move = fn(&mut Stage, f32);

/// What happens, the share of one sample's error that is left, and what it
/// happens to.
type Case = (&'static str, f32, fn() -> Asset, Move);

/// Where a thing starts from that goes to the right, and how much of a shape a
/// face takes on in each frame.
const START: f32 = -0.9;
const SWELL: f32 = 0.04;

/// What moves. Strands thinner than a pixel get lost between two frames, so hair
/// is the hardest.
const MOVES: [Case; 6] = [
	("the camera", 0.8, block, |stage, _| stage.step(0.01)),
	("a card of hair", 0.95, hair, |stage, frame| {
		stage.put(MOVER, upright(frame * PACE + START));
	}),
	("a block", 0.45, block, |stage, frame| {
		stage.put(MOVER, beside(frame * PACE + START));
	}),
	("a body on joints", 0.35, body, |stage, frame| {
		if frame == 1.0 {
			let play = Play::new("sway").speed(2.0);
			stage.apply([Op::Play { node: MOVER, play }]);
		}
	}),
	("a face of two shapes", 0.4, head, |stage, frame| {
		let bumps = [0, 1].map(|bump| (bump, frame * SWELL));
		stage.renderer.world_mut().shape_model(MOVER, bumps);
	}),
	("a face of seven shapes", 0.35, head, |stage, frame| {
		let bumps = (0..7).map(|bump| (bump, frame * SWELL));
		stage.renderer.world_mut().shape_model(MOVER, bumps);
	}),
];

#[test]
fn things_that_move_are_smooth_and_leave_nothing_behind() {
	let Some(gpu) = gpu() else { return };

	for (name, share, asset, change) in MOVES {
		let mut stage = Stage::new(gpu, AntiAliasing::OverTime);
		stage.spawn(MOVER, &asset(), beside(-0.5));
		let smooth = stage.go(24, change);
		let [before, now] = stage.errors(&smooth, 0);
		assert!(
			now < before * share,
			"{name}: {before} before, and {now} now"
		);
		assert!(hides_all(&smooth), "{name}");
	}
}

#[test]
fn what_stops_stays_smooth() {
	let Some(gpu) = gpu() else { return };
	let mut stage = Stage::new(gpu, AntiAliasing::OverTime);
	let creep = |stage: &mut Stage, frame: f32| stage.put(OTHER, beside(1.0 + frame * CREEP));
	stage.spawn(MOVER, &hair(), upright(-0.5));
	stage.spawn(OTHER, &ball(), beside(1.0));
	stage.go(SETTLED, |stage, frame| {
		stage.put(MOVER, upright(frame * 0.01 - 0.5));
		creep(stage, frame);
	});

	// Something else goes on, so the picture as a whole isn't still.
	for frame in SETTLED + 1..=SETTLED + 3 {
		let smooth = stage.go(1, |stage, _| creep(stage, frame as f32));
		let [before, now] = stage.errors(&smooth, 0);
		assert!(
			now < before * 0.78,
			"{frame}: {before} before, and {now} now"
		);
	}
}

#[test]
fn a_quick_camera_drags_nothing_along() {
	let Some(gpu) = gpu() else { return };
	let mut stage = Stage::with_block(gpu, AntiAliasing::OverTime);
	let smooth = stage.go(SETTLED, |stage, _| stage.step(RUN));
	let [before, now] = stage.errors(&smooth, 0);
	assert!(now < before * 0.9, "{before} before, and {now} now");
}

#[test]
fn a_thin_dark_line_stays_dark_before_a_bright_sky() {
	/// About as wide as a pixel.
	const LINE: [f32; 3] = [0.014, 2.4, 0.014];
	const LEAN: f32 = 0.15;
	/// So bright that light and what is shown of it are far apart.
	const SKY: Backdrop = Backdrop::Color([0.9, 0.9, 0.9, 1.0]);
	const EXPOSURE: f32 = 8.0;
	const FRAMES: u32 = 40;

	let Some(gpu) = gpu() else { return };
	// By how much the camera goes right and up in each frame, and the line right, and
	// the least of the line that is left.
	let moves = [
		("a slow camera", [0.0065, 0.0], 0.0, 0.74),
		("a camera that climbs", [0.0, 0.0065], 0.0, 0.88),
		("a camera that goes both ways", [0.0085, 0.0065], 0.0, 0.85),
		("a camera that runs", [RUN, 0.0], 0.0, 0.76),
		("a line that moves", [0.0, 0.0], 0.0085, 0.72),
	];

	for (name, [right, up], pace, least) in moves {
		let mut stage = Stage::new(gpu, AntiAliasing::OverTime);
		stage.apply((1..MOVER.0).map(|node| Op::Remove { node: NodeId(node) }));
		stage.apply([
			Op::SetBackdrop(SKY),
			Op::SetExposure(EXPOSURE),
			Op::SetLight(Light {
				intensity: 0.0,
				ambient: 0.0,
				shadow: 0.0,
				..Light::default()
			}),
		]);

		// In the middle of the view in the last frame.
		let end = right * FRAMES as f32;
		let line = |frame: f32| {
			let lean = Quat::from_rotation_z(LEAN);
			beside(end + (frame - FRAMES as f32) * pace).with_rotation(lean.to_array())
		};
		stage.spawn(MOVER, &Asset::box_mesh(LINE, grey(0.0)), line(0.0));

		let smooth = stage.go(FRAMES, |stage, frame| {
			stage.step(right);
			stage.eye.y += up;
			stage.at.y += up;
			stage.put(MOVER, line(frame));
		});
		let truth = stage.supersampled();
		let sky = linear(truth[0]);
		// How much darker than the sky the pixels are that the line covers by half.
		let darkness = |picture: &[u8]| -> f32 {
			let pixels = picture.iter().zip(&truth).step_by(4);
			let covered = pixels.filter(|(_, whole)| linear(**whole) < sky * 0.5);
			covered.map(|(shown, _)| sky - linear(*shown)).sum()
		};
		let kept = darkness(&smooth) / darkness(&truth);
		assert!(kept > least, "{name}: only {kept} of the line is left");

		let off = furthest_off_background(&smooth, &truth);
		assert!(off <= 1, "{name}: its trail is {off} darker than the sky");
	}
}

#[test]
fn what_a_turn_brings_in_has_no_past() {
	const TURN: f32 = 0.7;

	let Some(gpu) = gpu() else { return };
	let mut stage = Stage::with_block(gpu, AntiAliasing::OverTime);
	let turned = stage.go(3, |stage, frame| stage.at.x = (frame - 3.0) * TURN);
	let alone = stage.one_sample(THIRD_SHIFT);
	let [left, right] =
		[0, WIDTH * 3 / 4].map(|from| apart(&right_of(&turned, from), &right_of(&alone, from)));
	assert!(
		left > 1.0 && right < 0.1,
		"{right} apart, and {left} in all"
	);
}

/// In some frames no sample hits a hair, and in none of the pixels around it. It
/// is still there.
#[test]
fn hair_that_stands_still_stays_whole_while_something_else_moves() {
	let Some(gpu) = gpu() else { return };
	let mut stage = Stage::with_hair(gpu, AntiAliasing::OverTime);
	stage.spawn(MOVER, &ball(), beside(-1.0));
	let smooth = stage.go(2 * SETTLED, |stage, frame| {
		stage.put(MOVER, beside(frame * CREEP - 1.0));
	});
	let [before, now] = stage.errors(&smooth, WIDTH / 2);
	assert!(now < before * 0.2, "{before} before, and {now} now");
}

/// Level ground has no hair to remember, so a shadow that passes leaves nothing
/// behind. That the camera moved shortly before is no matter.
#[test]
fn a_shadow_that_passes_does_not_drag() {
	let Some(gpu) = gpu() else { return };
	let mut stage = Stage::sunny(gpu, 0.01);
	stage.spawn(MOVER, &Asset::box_mesh([0.5; 3], grey(0.5)), above(-1.0));
	stage.wait_for_shadows();
	stage.go(SETTLED, |stage, _| stage.step(0.01));
	let smooth = stage.go(SETTLED, |stage, frame| {
		stage.put(MOVER, above(4.0 * frame * PACE - 1.0));
	});
	let [_, now] = stage.errors(&smooth, 0);
	assert!(now < 7.0, "{now}");
}

#[test]
fn a_finished_picture_keeps_nothing_of_what_was_before() {
	let Some(gpu) = gpu() else { return };
	let changes: [(&str, Move); 2] = [
		("the camera moved", |stage, _| stage.step(0.01)),
		("the light changed", |stage, frame| {
			stage.apply([Op::SetLight(Light {
				intensity: 1.0 + frame * 0.1,
				..Light::default()
			})]);
		}),
	];

	for (name, change) in changes {
		let mut stage = Stage::with_hair(gpu, AntiAliasing::OverTime);
		stage.wait(FINISHED);
		stage.go(SETTLED, change);
		let after = stage.wait(FINISHED);
		stage.renderer.cut();
		let off = apart(&after, &stage.wait(FINISHED));
		assert!(off < 0.5, "{name}: {off}");
	}
}

/// A soft shadow is drawn with a pattern, so that a few samples do. It is another
/// one in each frame, and together they are smooth.
#[test]
fn a_soft_shadow_shows_no_pattern_once_it_is_finished() {
	const BROAD_SUN: f32 = 0.2;

	let Some(gpu) = gpu() else { return };
	let mut stage = Stage::sunny(gpu, BROAD_SUN);
	stage.spawn(
		OTHER,
		&Asset::box_mesh([2.0, 0.1, 2.0], grey(0.5)),
		above(0.0),
	);
	stage.wait_for_shadows();

	let one = stage.one_sample(Vec2::ZERO);
	stage.renderer.cut();
	let finished = stage.wait(FINISHED);
	let [before, now] = [roughness(&one), roughness(&finished)];
	assert!(now < before * 0.25, "{before} before, and {now} now");
}

/// What no motion tells of.
const CHANGES: [Case; 5] = [
	("it goes", 0.85, block, |stage, _| {
		stage.apply([Op::Remove { node: MOVER }]);
	}),
	("a body goes", 0.85, body, |stage, _| {
		stage.apply([Op::Remove { node: MOVER }]);
	}),
	("it is lit up", 0.97, block, |stage, _| {
		stage.apply([Op::SetMaterial {
			node: MOVER,
			part: None,
			material: MaterialOverride {
				emissive: Some([1.0; 3]),
				..MaterialOverride::default()
			},
		}]);
	}),
	("it is hidden", 0.85, block, |stage, _| {
		stage.apply([Op::SetVisible {
			node: MOVER,
			visible: false,
		}]);
	}),
	("it sets off", 0.52, block, |stage, frame| {
		stage.put(MOVER, beside(3.0 * frame * PACE - 0.5));
	}),
];

#[test]
fn what_goes_or_sets_off_leaves_no_trace() {
	let Some(gpu) = gpu() else { return };

	for (name, share, asset, change) in CHANGES {
		let mut stage = Stage::new(gpu, AntiAliasing::OverTime);
		stage.spawn(MOVER, &asset(), beside(-0.5));
		stage.wait(SETTLED);
		let smooth = stage.go(2, change);
		let [before, now] = stage.errors(&smooth, 0);
		assert!(
			now < before * share,
			"{name}: {before} before, and {now} now"
		);
	}
}

#[test]
fn a_picture_that_starts_over_is_as_the_first() {
	let Some(gpu) = gpu() else { return };
	let start = |stage: &mut Stage, x: f32| {
		stage.step(x);
		stage.wait(1)
	};
	let fresh = |x| start(&mut Stage::with_hair(gpu, AntiAliasing::OverTime), x);

	let mut stage = Stage::with_hair(gpu, AntiAliasing::OverTime);
	stage.wait(3);
	assert!(start(&mut stage, 0.1) != fresh(0.1), "a step is no cut");
	assert!(start(&mut stage, 2.5) == fresh(2.6), "a jump is");
	stage.wait(3);
	stage.renderer.cut();
	assert!(stage.wait(1) == fresh(2.6), "and what is called one");

	stage.texture = stage.renderer.offscreen(WIDTH * 2, HEIGHT).unwrap();
	stage.wait(3);
	stage.texture = stage.renderer.offscreen(WIDTH, HEIGHT).unwrap();
	assert!(stage.wait(1) == fresh(2.6), "and another size");
}

#[test]
fn a_still_scene_is_drawn_until_it_is_finished() {
	let Some(gpu) = gpu() else { return };

	// Of a scene with a soft shadow under its models nothing is kept.
	for shadow in [0.0, 0.5] {
		let mut stage = Stage::with_block(gpu, AntiAliasing::OverTime);
		stage.apply([Op::SetLight(Light {
			shadow,
			..Light::default()
		})]);

		for _ in 0..2 {
			let mut frames = 0;

			while frames == 0 || stage.renderer.world().needs_frame() {
				stage.wait(1);
				frames += 1;
				assert!(frames < 100, "it is never finished");
			}

			assert_eq!(frames, FINISHED);
			let finished = stage.picture();
			assert!(stage.wait(3) == finished, "it goes on changing");
			assert!(!stage.renderer.world().needs_frame());
			stage.put(MOVER, beside(0.0));
			assert!(stage.renderer.world().needs_frame());
		}
	}
}

#[test]
fn a_picture_that_is_asked_for_is_finished() {
	let Some(gpu) = gpu() else { return };
	let camera = Op::SetCamera {
		transform: Transform::from_translation(EYE.x, EYE.y, EYE.z),
		fov_y: FIELD_OF_VIEW,
		near: NEAR,
		far: FAR,
	};

	let mut stage = Stage::with_hair(gpu, AntiAliasing::OverTime);
	stage.at.y = stage.eye.y;
	stage.apply([camera.clone()]);
	let finished = stage.wait(FINISHED);

	stage.eye.x = 0.5;
	stage.wait(3);
	let asked = stage.renderer.render_to_rgba(WIDTH, HEIGHT).unwrap();
	assert!(asked == finished, "it is not the finished one");

	let mut samples = Stage::with_hair(gpu, AntiAliasing::Samples);
	samples.apply([camera]);
	samples.renderer.render_to_rgba(WIDTH, HEIGHT).unwrap();
	assert_eq!(samples.renderer.frames(), 1, "four samples need one frame");
}

/// Changes that a picture begins with.
type Setup = Box<dyn Fn() -> Vec<Op>>;

/// What a picture is drawn on, and how many views it has.
type Canvas = (Background<'static>, usize);

#[test]
fn a_picture_that_cannot_be_mixed_has_four_samples() {
	let Some(gpu) = gpu() else { return };
	let glass = Background::Color([0.1, 0.1, 0.1, 0.5]);
	let print = Style {
		shading: Shading::Print(Print::default()),
		ink: None,
	};
	let no_post = |anti_aliasing| {
		Op::SetPostProcess(PostProcessConfig {
			anti_aliasing,
			..PostProcessConfig::default()
		})
	};
	let scene = Background::Scene;
	let draw = |anti_aliasing, setup: &dyn Fn() -> Vec<Op>, (background, views): Canvas| {
		let mut stage = Stage::with_hair(gpu, anti_aliasing);
		stage.apply(setup());
		let width = WIDTH / views as u32;
		let views: Vec<ViewParams> = (0..views as u32)
			.map(|index| ViewParams {
				viewport: [(width * index) as f32, 0.0, width as f32, HEIGHT as f32],
				..stage.view(Vec2::ZERO)
			})
			.collect();

		for _ in 0..3 {
			stage.draw_on(&views, background);
		}

		(stage.picture(), stage.passes())
	};
	let mixed = |passes: &[String]| passes.iter().any(|pass| pass == "over_time");
	let (_, passes) = draw(AntiAliasing::OverTime, &Vec::new, (scene, 1));
	assert_eq!(
		passes,
		["scene_hdr", "motion", "over_time", "hdr_composite"]
	);

	let backdrop = |backdrop| move || vec![Op::SetBackdrop(backdrop)];
	let cases: [(&str, Setup, Canvas); 5] = [
		("a see-through colour", Box::new(Vec::new), (glass, 1)),
		(
			"a see-through scene",
			Box::new(backdrop(Backdrop::Transparent)),
			(scene, 1),
		),
		(
			"a camera's picture",
			Box::new(backdrop(Backdrop::Camera)),
			(scene, 1),
		),
		(
			"a print",
			Box::new(move || vec![Op::SetStyle(print)]),
			(scene, 1),
		),
		("two views", Box::new(Vec::new), (scene, 2)),
	];

	for (name, setup, canvas) in cases {
		let (wanted, _) = draw(AntiAliasing::Samples, &setup, canvas);
		let (picture, passes) = draw(AntiAliasing::OverTime, &setup, canvas);
		assert!(!mixed(&passes) && picture == wanted, "{name}");
	}

	let [picture, wanted] = [AntiAliasing::OverTime, AntiAliasing::Samples]
		.map(|anti_aliasing| draw(anti_aliasing, &|| vec![no_post(anti_aliasing)], (scene, 1)).0);
	assert!(picture == wanted, "no post-processing");
}

#[test]
fn four_samples_smooth_what_a_texture_cuts_out() {
	let Some(gpu) = gpu() else { return };
	let mut stage = Stage::with_hair(gpu, AntiAliasing::OverTime);
	stage.wait(1);
	let truth = stage.supersampled();
	let one = stage.one_sample(Vec2::ZERO);
	stage.apply([post(AntiAliasing::Samples)]);
	let four = stage.wait_for_pipelines();
	let (before, now) = (apart(&one, &truth), apart(&four, &truth));
	assert!(now < before * 0.5, "{before} before, and {now} now");
	assert!(hides_all(&four));

	stage.apply([Op::SetPostProcess(PostProcessConfig::default())]);
	assert!(hides_all(&stage.wait(1)), "without post-processing too");
	stage.apply([
		post(AntiAliasing::Samples),
		Op::SetSky(Some(Sky::default())),
		Op::SetBackdrop(Backdrop::Sky),
	]);
	assert!(hides_all(&stage.wait(1)), "in front of a sky too");

	// Where a picture's own alpha says what shows through it, a pixel is hair or
	// it is not.
	stage.apply((1..OTHER.0).map(|node| Op::Remove { node: NodeId(node) }));
	stage.apply([Op::SetBackdrop(Backdrop::Transparent)]);
	let cut = stage.wait(1);
	let mut pixels = [0; 256];

	for pixel in cut.as_chunks::<4>().0 {
		pixels[usize::from(pixel[3])] += 1;
	}

	// The card's own edges are smooth.
	let between: u32 = pixels[1..255].iter().sum();
	assert!(pixels[0] > 1000 && pixels[255] > 1000 && between < 60);
}
