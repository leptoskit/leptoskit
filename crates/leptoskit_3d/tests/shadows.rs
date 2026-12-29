//! Renders sunlit ground and checks where the shadows fall. What each point
//! should show is worked out apart from the renderer, by casting a ray toward
//! the sun at a few boxes. Machines with no GPU adapter, or one without shadow
//! maps, skip these tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;
use std::time::Instant;

use leptoskit_3d::glam::Mat3;
use leptoskit_3d::glam::Mat4;
use leptoskit_3d::glam::Quat;
use leptoskit_3d::glam::Vec3;
use leptoskit_3d::water::Water;
use leptoskit_3d::*;
use support::fixture;

const WIDTH: u32 = 640;
const HEIGHT: u32 = 400;
const GROUND: NodeId = NodeId(1);

/// A device that draws shadow maps, shared by every test.
fn gpu() -> Option<&'static Gpu> {
	static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
	GPU.get_or_init(|| match Gpu::headless() {
		Ok(gpu) if gpu.capabilities().is_modern() => Some(gpu),
		Ok(_) => {
			eprintln!("skipping: this adapter draws no shadow maps");
			None
		}
		Err(error) if error.is_unavailable() => {
			eprintln!("skipping: {error}");
			None
		}

		Err(error) => panic!("{error}"),
	})
	.as_ref()
}

/// Toward a sun `elevation` degrees up, `azimuth` degrees round from +z.
fn sun(elevation: f32, azimuth: f32) -> Vec3 {
	let (elevation, azimuth) = (elevation.to_radians(), azimuth.to_radians());
	Vec3::new(
		elevation.cos() * azimuth.sin(),
		elevation.sin(),
		elevation.cos() * azimuth.cos(),
	)
}

/// The maps the game asks for.
fn game_shadows() -> ShadowConfig {
	ShadowConfig {
		enabled: true,
		cascades: 3,
		resolution: 1536,
		max_distance: 120.0,
		..ShadowConfig::default()
	}
}

/// A camera, and where it puts a point of the scene.
#[derive(Clone, Copy)]
struct Camera {
	eye: Vec3,
	at: Vec3,
}

impl Camera {
	const FOV: f32 = 0.8;
	const NEAR: f32 = 0.05;
	const FAR: f32 = 400.0;

	fn new(eye: [f32; 3], at: [f32; 3]) -> Self {
		Self {
			eye: eye.into(),
			at: at.into(),
		}
	}

	fn view(&self) -> Mat4 {
		glam::camera::rh::view::look_at_mat4(self.eye, self.at, Vec3::Y)
	}

	fn projection() -> Mat4 {
		let aspect = WIDTH as f32 / HEIGHT as f32;
		glam::camera::rh::proj::directx::perspective(Self::FOV, aspect, Self::NEAR, Self::FAR)
	}

	fn op(&self) -> Op {
		let turned = Mat3::from_mat4(self.view()).transpose();
		Op::SetCamera {
			transform: Transform::from_translation(self.eye.x, self.eye.y, self.eye.z)
				.with_rotation(Quat::from_mat3(&turned).to_array()),
			fov_y: Self::FOV,
			near: Self::NEAR,
			far: Self::FAR,
		}
	}

	/// The pixel that shows `point`, or `None` where it is out of the picture.
	fn pixel(&self, point: Vec3) -> Option<(u32, u32)> {
		let clip = Self::projection() * self.view() * point.extend(1.0);
		let (x, y) = (clip.x / clip.w, clip.y / clip.w);

		let pixel = (
			((x * 0.5 + 0.5) * WIDTH as f32) as u32,
			((0.5 - y * 0.5) * HEIGHT as f32) as u32,
		);
		(clip.w > 0.0 && x.abs() < 1.0 && y.abs() < 1.0).then_some(pixel)
	}
}

/// The light in a grey pixel: what `displayed` in `render.rs` does, undone.
fn linear(byte: u8) -> f32 {
	let srgb = f32::from(byte) / 255.0;
	let mapped = if srgb <= 0.040_45 {
		srgb / 12.92
	} else {
		((srgb + 0.055) / 1.055).powf(2.4)
	};

	if mapped >= 0.04 {
		mapped + 0.04
	} else {
		(mapped / 6.25).sqrt()
	}
}

/// White ground under a sun, and nothing else that gives light.
struct Scene {
	renderer: Renderer,
	shadows: ShadowConfig,
	camera: Camera,
	next: u32,
}

impl Scene {
	fn new(gpu: &Gpu, toward_sun: Vec3, shadows: ShadowConfig) -> Self {
		let mut scene = Self {
			renderer: Renderer::new(gpu),
			shadows,
			camera: Camera::new([0.0, 1.6, 0.0], [0.0, 1.0, -5.0]),
			next: GROUND.0,
		};
		let white = ProceduralMaterial::new().roughness(1.0);
		scene.add(&Arc::new(Asset::plane(800.0, 800.0, 64, white)));
		scene.apply([
			Op::SetLight(Light {
				direction: (-toward_sun).to_array(),
				color: [1.0; 3],
				// Bright enough for level ground to come out a middle grey.
				intensity: 0.45 * std::f32::consts::PI / toward_sun.y,
				ambient: 0.0,
				shadow: 0.0,
				camera_space: false,
			}),
			Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 0.0, 1.0])),
		]);
		scene
	}

	fn apply(&mut self, ops: impl IntoIterator<Item = Op>) {
		self.renderer.world_mut().apply(ops);
	}

	fn add(&mut self, asset: &Arc<Asset>) -> NodeId {
		let (id, node) = (AssetId(self.next), NodeId(self.next));
		self.next += 1;
		let world = self.renderer.world_mut();
		world.apply([
			Op::LoadAsset {
				asset: id,
				path: format!("models/{}.glb", id.0),
			},
			Op::Spawn {
				node,
				asset: Some(id),
				parent: None,
			},
		]);
		world.take_loads();
		world.asset_loaded(id, Ok(asset.clone()));
		world.take_events();
		node
	}

	fn add_glb(&mut self, bytes: &[u8]) -> NodeId {
		self.add(&Arc::new(Asset::from_slice(bytes).unwrap()))
	}

	fn add_block(&mut self, block: Block) -> NodeId {
		let size = (block.max - block.min).to_array();
		let node = self.add(&Arc::new(Asset::box_mesh(size, ProceduralMaterial::new())));
		let middle = (block.min + block.max) * 0.5;
		self.apply([Op::SetTransform {
			node,
			transform: Transform::from_translation(middle.x, middle.y, middle.z),
		}]);
		node
	}

	fn draw(&mut self, enabled: bool) -> Vec<u8> {
		let config = ShadowConfig {
			enabled,
			..self.shadows
		};
		let camera = self.camera.op();
		self.apply([Op::SetShadows(config), camera]);
		self.renderer.advance(0.0);
		self.renderer.render_to_rgba(WIDTH, HEIGHT).unwrap()
	}

	/// [`Self::sunlight`] at points that must all be in the picture.
	fn sunlight_at(&mut self, points: &[Vec3]) -> Vec<f32> {
		self.sunlight(points)
			.into_iter()
			.map(|light| light.expect("the point is in the picture"))
			.collect()
	}

	/// How much of the sun reaches each of `points` on the ground, from 0 to 1:
	/// the picture with shadows against the same one without. `None` where a
	/// point is out of the picture.
	fn sunlight(&mut self, points: &[Vec3]) -> Vec<Option<f32>> {
		let without = self.draw(false);
		let with = self.draw(true);
		points
			.iter()
			.map(|point| {
				let (x, y) = self.camera.pixel(*point)?;
				let at = ((y * WIDTH + x) * 4) as usize;
				Some(linear(with[at]) / linear(without[at]))
			})
			.collect()
	}
}

/// A box that stands on or over the ground.
#[derive(Clone, Copy)]
struct Block {
	min: Vec3,
	max: Vec3,
}

impl Block {
	/// `width` metres square around (x, z), from `bottom` to `top`.
	fn new([x, z]: [f32; 2], width: f32, [bottom, top]: [f32; 2]) -> Self {
		let half = width * 0.5;
		Self {
			min: Vec3::new(x - half, bottom, z - half),
			max: Vec3::new(x + half, top, z + half),
		}
	}

	fn grown(self, by: f32) -> Self {
		Self {
			min: self.min - by,
			max: self.max + by,
		}
	}

	/// Whether it stands in the way of `point`, seen from where `toward` leads,
	/// such as the sun or an eye.
	fn shades(&self, point: Vec3, toward: Vec3) -> bool {
		let (a, b) = ((self.min - point) / toward, (self.max - point) / toward);
		let enter = a.min(b).max_element();
		let leave = a.max(b).min_element();
		leave >= enter.max(0.0)
	}
}

/// Checks `points` against `blocks`: dark where a block stands between one and
/// the sun, bright where none does. Those within `slack` metres of a shadow's
/// edge are not looked at, nor those a block hides from the camera. Returns how
/// many were dark and how many bright.
fn check(
	scene: &mut Scene,
	blocks: &[Block],
	toward_sun: Vec3,
	points: &[Vec3],
	slack: f32,
) -> (usize, usize) {
	let sunlight = scene.sunlight(points);
	let (mut dark, mut bright) = (0, 0);

	for (point, sunlight) in points.iter().zip(sunlight) {
		let shaded = |by: f32| {
			blocks
				.iter()
				.any(|block| block.grown(by).shades(*point, toward_sun))
		};
		let Some(sunlight) = sunlight else { continue };
		let toward_eye = scene.camera.eye - *point;

		if blocks
			.iter()
			.any(|block| block.grown(slack).shades(*point, toward_eye))
		{
			continue;
		}

		if shaded(-slack) {
			assert!(sunlight < 0.1, "{point} is in shade, but gets {sunlight}");
			dark += 1;
		} else if !shaded(slack) {
			assert!(sunlight > 0.9, "{point} is in the sun, but gets {sunlight}");
			bright += 1;
		}
	}

	(dark, bright)
}

/// Points on the ground from `from` to `to` (x, z), in `steps`.
fn grid(from: [f32; 2], to: [f32; 2], steps: [u32; 2]) -> Vec<Vec3> {
	let along = |axis: usize, step: u32| {
		from[axis] + (to[axis] - from[axis]) * (step as f32 + 0.5) / steps[axis] as f32
	};
	(0..steps[1])
		.flat_map(|z| (0..steps[0]).map(move |x| (x, z)))
		.map(|(x, z)| Vec3::new(along(0, x), 0.0, along(1, z)))
		.collect()
}

/// A tree of two boxes at (x, z): a trunk, and a crown on it.
fn tree(at: [f32; 2]) -> [Block; 2] {
	[
		Block::new(at, 1.0, [0.0, 1.4]),
		Block::new(at, 2.4, [1.3, 2.6]),
	]
}

#[test]
fn a_tree_behind_the_camera_casts_the_shadow_it_casts_in_view() {
	let Some(gpu) = gpu() else { return };

	for toward in [sun(5.0, 0.0), sun(12.0, 20.0), sun(5.0, -35.0)] {
		let mut scene = Scene::new(gpu, toward, game_shadows());
		let blocks = tree([0.0, 0.0]);

		for block in blocks {
			scene.add_block(block);
		}

		// The ground its shadow crosses, away from the sun.
		let away = -toward.with_y(0.0).normalize();
		let across = away.cross(Vec3::Y);
		let points: Vec<Vec3> = grid([-3.0, 5.0], [3.0, 14.0], [60, 60])
			.into_iter()
			.map(|point| across * point.x + away * point.z)
			.collect();
		let looking = |from: Vec3| Camera {
			eye: from + Vec3::Y * 2.5,
			at: away * 10.0,
		};

		// From beside the tree, so that it hides none of its shadow.
		scene.camera = looking(across * 5.0 - away * 3.0);
		let in_view = check(&mut scene, &blocks, toward, &points, 0.15);
		assert_eq!(scene.renderer.stats().culled, 0, "the tree is in view");
		let seen = scene.sunlight(&points);

		scene.camera = looking(away * 3.0);
		let behind = check(&mut scene, &blocks, toward, &points, 0.15);
		assert_eq!(scene.renderer.stats().culled, 2, "the tree is out of view");
		let unseen = scene.sunlight(&points);

		assert!(in_view.0 > 300 && in_view.1 > 300, "{in_view:?}");
		assert!(behind.0 > 300 && behind.1 > 300, "{behind:?}");
		// Only the edges may differ: each camera has its own texels there.
		let both = seen
			.iter()
			.zip(&unseen)
			.filter_map(|(seen, unseen)| Some((*seen)? - (*unseen)?));
		let differ = both.clone().filter(|by| by.abs() > 0.5).count();
		assert!(
			differ * 50 < both.count(),
			"{differ} points changed with the camera"
		);
	}
}

#[test]
fn a_tall_tree_far_toward_the_sun_still_shades_the_ground() {
	let Some(gpu) = gpu() else { return };
	// Its shadow is 183 m long, far more than any map is deep.
	let toward = sun(5.0, 0.0);
	let palm = Block::new([0.0, 170.0], 3.0, [0.0, 16.0]);
	let mut scene = Scene::new(gpu, toward, game_shadows());
	scene.add_block(palm);
	scene.camera = Camera::new([0.0, 2.5, 4.0], [0.0, 0.0, -4.0]);

	let points = grid([-3.0, -6.0], [3.0, 0.0], [60, 30]);
	let (dark, bright) = check(&mut scene, &[palm], toward, &points, 0.2);
	assert!(dark > 300 && bright > 300, "{dark} dark, {bright} bright");
}

#[test]
fn a_low_sun_draws_a_posts_shadow_from_its_foot_to_twenty_metres() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(5.0, 0.0);
	let post = Block::new([0.0, 0.0], 0.2, [0.0, 2.0]);
	let mut scene = Scene::new(gpu, toward, game_shadows());
	scene.add_block(post);

	// Close by, on the shaded side: the shadow starts at the post.
	scene.camera = Camera::new([0.5, 0.7, -1.2], [0.0, 0.0, -0.3]);
	let foot: Vec<Vec3> = (1..40)
		.map(|step| Vec3::new(0.0, 0.0, -0.1 - 0.01 * step as f32))
		.collect();
	let sunlight = scene.sunlight(&foot);
	let starts = foot
		.iter()
		.zip(&sunlight)
		.find(|(_, light)| light.is_some_and(|light| light < 0.1))
		.map(|(point, _)| -0.1 - point.z)
		.expect("the post has a shadow");
	assert!(
		starts <= 0.02 + 1.0e-4,
		"it starts {starts} m from the post"
	);
	assert!(
		sunlight[2..].iter().all(|light| light.unwrap() < 0.1),
		"and has no gap: {sunlight:?}"
	);

	// From beside the post, looking along the shadow: it is still there at 20 m.
	scene.camera = Camera::new([1.5, 1.7, 1.0], [0.0, 0.0, -14.0]);
	let far = [
		Vec3::new(0.0, 0.0, -20.0),
		Vec3::new(1.0, 0.0, -20.0),
		Vec3::new(-1.0, 0.0, -20.0),
	];
	let sunlight = scene.sunlight_at(&far);
	assert!(
		sunlight[0] < 0.1,
		"at 20 m the shadow lets {} by",
		sunlight[0]
	);
	assert!(sunlight[1] > 0.95 && sunlight[2] > 0.95, "{sunlight:?}");
}

/// How many bytes of a picture of bare ground change when it is given shadows.
/// The ground falls away from the sun by `tilt` degrees.
fn specks(gpu: &Gpu, toward: Vec3, tilt: f32, shadows: ShadowConfig) -> usize {
	let mut scene = Scene::new(gpu, toward, shadows);
	scene.camera = Camera::new([0.0, 1.6, 0.0], [0.3, 1.0, -5.0]);
	let axis = toward.with_y(0.0).normalize().cross(Vec3::Y);
	let turned = Quat::from_axis_angle(axis, tilt.to_radians());
	scene.apply([Op::SetTransform {
		node: GROUND,
		transform: Transform::IDENTITY.with_rotation(turned.to_array()),
	}]);
	let without = scene.draw(false);
	let with = scene.draw(true);
	with.iter()
		.zip(&without)
		.filter(|(with, without)| with.abs_diff(**without) > 1)
		.count()
}

/// Ground that nothing stands on gets all of the sun, whatever its angle: it
/// must not shade itself in specks or stripes.
#[test]
fn bare_ground_has_no_speckle_at_any_sun() {
	let Some(gpu) = gpu() else { return };
	let plain = ShadowConfig {
		enabled: true,
		..ShadowConfig::default()
	};

	for elevation in [4.0, 5.0, 8.0, 58.0] {
		for azimuth in [0.0, 37.0, 90.0, 205.0] {
			let toward = sun(elevation, azimuth);
			// Level, then turned until the sun only just grazes the ground, as
			// it does the far side of a low rise.
			let grazed = elevation.min(10.0) - 1.0;
			let found = [
				specks(gpu, toward, 0.0, game_shadows()),
				specks(gpu, toward, grazed, game_shadows()),
				specks(gpu, toward, 0.0, plain),
				specks(gpu, toward, grazed, plain),
			];
			assert_eq!(found, [0; 4], "a sun {elevation}° up, from {azimuth}°");
		}
	}
}

#[test]
fn a_card_with_half_its_area_cut_out_passes_half_the_light() {
	let Some(gpu) = gpu() else { return };

	// Straight above the ground, and as steep as the sun in a town square.
	for toward in [sun(89.0, 0.0), sun(58.0, 30.0)] {
		let light_through = |solid: &dyn Fn(u32, u32) -> bool| {
			let mut scene = Scene::new(gpu, toward, game_shadows());
			let card = scene.add_glb(&fixture::cutout_card(2.0, 16, solid));
			scene.apply([Op::SetTransform {
				node: card,
				transform: Transform::from_translation(0.0, 1.5, 0.0),
			}]);
			// The card's shadow, and a camera beside it that sees under the card.
			let shifted = -toward * (1.5 / toward.y);
			let middle = Vec3::new(shifted.x, 0.0, shifted.z);
			scene.camera = Camera {
				eye: middle + Vec3::new(0.0, 1.2, -2.4),
				at: middle,
			};
			// Eight squares by eight in the middle of the shadow.
			let points: Vec<Vec3> = grid([-0.5, -0.5], [0.5, 0.5], [160, 160])
				.into_iter()
				.map(|point| point + middle)
				.collect();
			let light = scene.sunlight_at(&points);
			light.iter().sum::<f32>() / light.len() as f32
		};

		let half = light_through(&|x, y| (x + y) % 2 == 0);
		assert!((half - 0.5).abs() < 0.015, "half a card passes {half}");
		let whole = light_through(&|_, _| true);
		assert!(whole < 0.01, "a whole card passes {whole}");
		let none = light_through(&|_, _| false);
		assert!(none > 0.99, "a card that is all cut out passes {none}");
	}
}

/// The alpha of a vertex colour cuts a caster out too.
#[test]
fn a_net_far_off_passes_as_much_light_as_its_holes() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(58.0, 30.0);
	let mut scene = Scene::new(gpu, toward, game_shadows());
	// Cords 3 cm thick and 13 cm apart, where a texel of the map is 11 cm wide.
	let net = scene.add_glb(&fixture::cutout_card(4.0, 120, |x, y| {
		x % 4 == 0 || y % 4 == 0
	}));
	scene.apply([Op::SetTransform {
		node: net,
		transform: Transform::from_translation(0.0, 3.0, -70.0),
	}]);
	let shifted = -toward * (3.0 / toward.y);
	let middle = Vec3::new(shifted.x, 0.0, shifted.z - 70.0);
	scene.camera = Camera {
		eye: middle + Vec3::new(0.0, 12.0, 70.0),
		at: middle,
	};
	let points: Vec<Vec3> = grid([-1.2, -1.2], [1.2, 1.2], [60, 60])
		.into_iter()
		.map(|point| point + middle)
		.collect();
	let light = scene.sunlight_at(&points);
	let passed = light.iter().sum::<f32>() / light.len() as f32;
	let holes = 0.75 * 0.75;
	assert!((passed - holes).abs() < 0.04, "the net passes {passed}");
}

#[test]
fn vertex_alpha_cuts_a_caster_out() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, sun(45.0, 0.0), game_shadows());
	let quads = scene.add_glb(&fixture::masked_quads());
	scene.apply([Op::SetTransform {
		node: quads,
		transform: Transform::from_translation(0.0, 1.0, 0.0),
	}]);
	scene.camera = Camera::new([0.0, 1.5, -3.5], [0.0, 0.0, -1.0]);

	let light = scene.sunlight_at(&[Vec3::new(-0.3, 0.0, -1.0), Vec3::new(0.3, 0.0, -1.0)]);
	assert!(light[0] < 0.05, "the solid quad passes {}", light[0]);
	assert!(light[1] > 0.95, "the cut-out quad passes {}", light[1]);
}

/// What is out of view is still posed: a shadow shows how its caster stands
/// now, not how its file rests.
#[test]
fn casters_out_of_view_cast_their_pose() {
	let Some(gpu) = gpu() else { return };
	let points = grid([-1.6, -4.2], [1.6, -1.1], [64, 62]);
	let in_view = Camera::new([0.0, 4.0, -7.0], [0.0, 0.0, -2.0]);
	let out_of_view = Camera::new([0.0, 3.0, -0.9], [0.0, 0.0, -2.5]);
	let model = |bytes: &[u8], pose: Op, culled: u32| {
		let mut scene = Scene::new(gpu, sun(25.0, 0.0), game_shadows());
		let node = scene.add_glb(bytes);
		assert_eq!(node, NodeId(2));
		let mut shapes = Vec::new();

		for posed in [false, true] {
			if posed {
				scene.apply([pose.clone()]);

				for _ in 0..70 {
					scene.renderer.advance(1.0 / 60.0);
				}
			}

			scene.camera = in_view;
			let seen = scene.sunlight(&points);
			scene.camera = out_of_view;
			let unseen = scene.sunlight(&points);
			assert_eq!(scene.renderer.stats().culled, culled, "it is out of view");
			let both: Vec<(f32, f32)> = seen
				.into_iter()
				.zip(unseen)
				.filter_map(|(seen, unseen)| Some((seen?, unseen?)))
				.collect();
			let dark = both.iter().filter(|(seen, _)| *seen < 0.1).count();
			let differ = both
				.iter()
				.filter(|(seen, unseen)| (seen - unseen).abs() > 0.5)
				.count();
			assert!(dark > 100, "only {dark} points are in its shadow");
			assert!(
				differ * 50 < both.len(),
				"posed {posed}: {differ} of {} points differ out of view",
				both.len()
			);
			shapes.push(both.iter().map(|(_, unseen)| *unseen).collect::<Vec<_>>());
		}

		let moved = shapes[0]
			.iter()
			.zip(&shapes[1])
			.filter(|(rest, posed)| (*rest - *posed).abs() > 0.5)
			.count();
		assert!(moved > 100, "the pose moved only {moved} points");
	};

	// A skinned body bends its top half over; its head is glass and casts
	// nothing.
	model(
		&fixture::rig(),
		Op::Play {
			node: NodeId(2),
			play: Play::new("raise").once(),
		},
		2,
	);
	// A morph target makes a skinned tube wider.
	model(
		&fixture::character(8),
		Op::SetMorphWeight {
			node: NodeId(2),
			part: None,
			target: "wide".into(),
			weight: 1.0,
		},
		1,
	);
}

/// A second view reads the maps that were made for the first. It must see the
/// same shadows, and light where those maps end.
#[test]
fn a_second_view_sees_the_same_shadows_and_light_past_the_maps() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(20.0, 0.0);
	let near = Block::new([0.0, -4.0], 1.0, [0.0, 2.0]);
	let distant = Block::new([0.0, 60.0], 1.0, [0.0, 2.0]);
	let mut scene = Scene::new(
		gpu,
		toward,
		ShadowConfig {
			max_distance: 12.0,
			..game_shadows()
		},
	);
	scene.add_block(near);
	scene.add_block(distant);
	// The first looks down -z. The second looks back at the same post from
	// beyond it, and past it to the far one.
	let first = Camera::new([2.0, 3.0, -1.0], [0.0, 0.0, -7.0]);
	let second = Camera::new([0.0, 6.0, -16.0], [0.0, 0.0, 0.0]);

	let mut draw = |enabled: bool| {
		scene.apply([Op::SetShadows(ShadowConfig {
			enabled,
			..scene.shadows
		})]);
		scene.renderer.advance(0.0);
		let texture = scene.renderer.offscreen(WIDTH, HEIGHT * 2).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let views = [first, second].map(|camera| {
			let top = if camera.eye == first.eye { 0 } else { HEIGHT };
			ViewParams {
				view: camera.view(),
				projection: Camera::projection(),
				viewport: [0.0, top as f32, WIDTH as f32, HEIGHT as f32],
			}
		});
		scene
			.renderer
			.render(&RenderTarget {
				views: &views,
				..RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, WIDTH, HEIGHT * 2)
			})
			.unwrap();
		scene.renderer.read_back(&texture).unwrap()
	};
	// A scene's first frame waits for its shadows, so that one comes first.
	let (with, without) = (draw(true), draw(false));
	let light = |camera: Camera, top: u32, point: Vec3| {
		let (x, y) = camera.pixel(point).expect("in the picture");
		let at = (((y + top) * WIDTH + x) * 4) as usize;
		linear(with[at]) / linear(without[at])
	};

	// 2 m past the near post, in its shadow, then beside it.
	let shaded = Vec3::new(0.0, 0.0, -6.5);
	let beside = Vec3::new(2.0, 0.0, -6.5);
	assert!(light(first, 0, shaded) < 0.1);
	assert!(light(second, HEIGHT, shaded) < 0.1);
	assert!(light(first, 0, beside) > 0.95);
	assert!(light(second, HEIGHT, beside) > 0.95);
	// In the far post's shadow, where no map reaches.
	let past = Vec3::new(0.0, 0.0, 57.0);
	assert!(distant.shades(past, toward));
	assert!(light(second, HEIGHT, past) > 0.95);
}

/// Water draws the scene a second time, from under its surface. The maps must
/// stay on the main camera, where the shadows of these posts are.
#[test]
fn a_reflection_leaves_the_maps_on_the_main_camera() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(20.0, 0.0);
	let mut scene = Scene::new(gpu, toward, game_shadows());
	// One post in view, and one behind the camera whose shadow is in view.
	let posts = [[-1.5, -4.0], [1.0, 2.0]].map(|at| Block::new(at, 0.6, [0.0, 3.0]));

	for post in posts {
		scene.add_block(post);
	}

	let hdr = PostProcessConfig {
		hdr: true,
		..PostProcessConfig::default()
	};
	let camera = scene.camera;
	scene.apply([Op::SetPostProcess(hdr), camera.op()]);

	let sky = gpu.device().create_texture(&wgpu::TextureDescriptor {
		label: Some("a black sky"),
		size: wgpu::Extent3d::default(),
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: wgpu::TextureFormat::Rgba16Float,
		usage: wgpu::TextureUsages::TEXTURE_BINDING,
		view_formats: &[],
	});
	let mut water = Water::new(&sky.create_view(&wgpu::TextureViewDescriptor::default()));
	// Out of sight under the ground.
	water.set_level(-50.0);

	let mut picture = |enabled: bool| {
		scene.apply([Op::SetShadows(ShadowConfig {
			enabled,
			..scene.shadows
		})]);
		let renderer = &mut scene.renderer;
		renderer.advance(0.0);
		let texture = renderer.offscreen(WIDTH, HEIGHT).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, WIDTH, HEIGHT);
		renderer.render_with_water(&target, &mut water).unwrap();
		renderer.read_back(&texture).unwrap()
	};
	let (with, without) = (picture(true), picture(false));
	let [mut shaded, mut lit] = [0; 2];

	for point in grid([-3.0, -9.0], [3.0, -2.5], [40, 60]) {
		let hidden = posts[0].grown(0.05).shades(point, camera.eye - point);
		let Some((x, y)) = camera.pixel(point).filter(|_| !hidden) else {
			continue;
		};
		let at = ((y * WIDTH + x) * 4) as usize;
		let (with, without) = (with[at], without[at]);

		if posts
			.iter()
			.any(|post| post.grown(-0.15).shades(point, toward))
		{
			assert!(with < without / 2, "shade at {point}: {with} of {without}");
			shaded += 1;
		} else if !posts
			.iter()
			.any(|post| post.grown(0.15).shades(point, toward))
		{
			assert!(
				with.abs_diff(without) <= 2,
				"sun at {point}: {with} of {without}"
			);
			lit += 1;
		}
	}

	assert!(shaded > 50 && lit > 500, "{shaded} in shade and {lit} lit");
}

/// A lamp over (x, z) that lights the ground right under it.
fn lamp([x, z]: [f32; 2]) -> PunctualLight {
	let (color, power, range) = ([1.0; 3], 20.0, 8.0);
	PunctualLight::spot([x, 3.0, z], [0.0, -1.0, 0.0], color, power, range, 0.3, 0.4)
}

#[test]
fn a_lamp_is_only_drawn_with_what_its_cone_holds() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, sun(50.0, 0.0), game_shadows());
	scene.add_block(Block::new([0.0, -4.0], 0.4, [0.6, 1.0]));
	// In view and in the sun, but out of the lamp's cone.
	scene.add_block(Block::new([2.5, -5.0], 0.4, [0.0, 1.0]));
	scene.camera = Camera::new([0.0, 1.6, 0.0], [0.0, 0.5, -4.0]);
	let mut lamp = lamp([0.0, -4.0]);
	let mut draws = |casts_shadow: bool| {
		lamp.casts_shadow = casts_shadow;
		scene.apply([Op::SetPunctualLights(vec![lamp])]);
		let picture = scene.draw(true);
		let (x, y) = scene.camera.pixel(Vec3::new(0.0, 0.0, -4.0)).unwrap();
		(
			scene.renderer.stats().shadow_draws,
			picture[((y * WIDTH + x) * 4) as usize],
		)
	};
	let (without, bright) = draws(false);
	let (with, dim) = draws(true);
	assert_eq!(with - without, 2, "the ground and the box under the lamp");
	assert!(
		linear(dim) < linear(bright) * 0.8,
		"the box shades the ground under the lamp: {dim} against {bright}"
	);
}

/// The lamps share one map, four tiles to a row.
#[test]
fn a_lamp_in_the_second_row_of_the_map_reads_its_own_shadow() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, sun(50.0, 0.0), game_shadows());
	scene.add_block(Block::new([0.0, -4.0], 0.4, [0.6, 1.0]));
	scene.camera = Camera::new([0.0, 1.6, 0.0], [0.0, 0.5, -4.0]);
	let ground = [[0.0, -4.0], [0.6, -4.0]].map(|[x, z]| Vec3::new(x, 0.0, z));
	let mut light = |casts_shadow: bool| {
		let mut lamps: Vec<_> = [20.0, 30.0, 40.0, 50.0, 0.0]
			.map(|x| lamp([x, -4.0]))
			.into();

		for lamp in &mut lamps {
			lamp.casts_shadow = casts_shadow;
		}

		scene.apply([Op::SetPunctualLights(lamps)]);
		let picture = scene.draw(true);
		ground.map(|point| {
			let (x, y) = scene.camera.pixel(point).unwrap();
			linear(picture[((y * WIDTH + x) * 4) as usize])
		})
	};
	let ([under, beside], [bare_under, bare_beside]) = (light(true), light(false));
	assert!(
		under < bare_under * 0.8,
		"{under} of {bare_under} under the box"
	);
	assert!(
		beside > bare_beside * 0.97,
		"{beside} of {bare_beside} beside it"
	);
}

#[test]
fn models_can_leave_their_shadow_out() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(30.0, 0.0);
	let post = Block::new([0.0, 0.0], 0.5, [0.0, 2.0]);
	let mut scene = Scene::new(gpu, toward, game_shadows());
	let node = scene.add_block(post);
	scene.camera = Camera::new([3.0, 3.0, 2.0], [0.0, 0.0, -1.5]);
	let shaded = [Vec3::new(0.0, 0.0, -2.0)];
	assert!(scene.sunlight_at(&shaded)[0] < 0.1);
	let casting = scene.renderer.stats().shadow_triangles;

	scene.apply([Op::SetShadow { node, cast: false }]);
	assert!(scene.sunlight_at(&shaded)[0] > 0.95);
	assert!(scene.renderer.stats().shadow_triangles < casting);
	assert_eq!(scene.renderer.stats().culled, 0, "it is still drawn");
}

#[test]
fn a_scene_without_shadows_gathers_none() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, sun(30.0, 0.0), game_shadows());
	scene.add_block(Block::new([0.0, 6.0], 0.5, [0.0, 2.0]));
	scene.draw(true);
	assert!(scene.renderer.stats().shadow_draws > 0);
	scene.draw(false);
	assert_eq!(scene.renderer.stats().shadow_draws, 0);
	assert_eq!(scene.renderer.stats().shadow_triangles, 0);
}

#[test]
fn shadows_turned_on_in_a_running_scene_hold_no_frame_up() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, sun(30.0, 0.0), game_shadows());
	scene.add_block(Block::new([0.0, 6.0], 0.5, [0.0, 2.0]));
	let screen = scene.renderer.offscreen(WIDTH, HEIGHT).unwrap();
	let view = screen.create_view(&wgpu::TextureViewDescriptor::default());
	let target = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, WIDTH, HEIGHT);
	let mut frame = |enabled| {
		let renderer = &mut scene.renderer;
		renderer.world_mut().apply([Op::SetShadows(ShadowConfig {
			enabled,
			..game_shadows()
		})]);
		renderer.advance(0.0);
		let drawn = renderer.render(&target).unwrap().shadow_draws;
		(drawn, renderer.world().needs_frame())
	};
	assert_eq!(frame(false), (0, false));
	assert_eq!(frame(true), (0, true), "the scene goes on, and asks again");

	let started = Instant::now();
	let (drawn, asks) = loop {
		let (drawn, asks) = frame(true);

		if drawn > 0 || started.elapsed() > Duration::from_secs(60) {
			break (drawn, asks);
		}

		assert!(asks, "a scene that waits must be drawn again");
		std::thread::sleep(Duration::from_millis(1));
	};
	assert!(drawn > 0, "the shadows came");
	assert!(!asks, "and the scene rests");
	assert_eq!(frame(false), (0, false));
	assert!(frame(true).0 > 0, "the second time they are there at once");
}

#[test]
fn a_still_waits_for_its_shadows() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, sun(30.0, 0.0), game_shadows());
	scene.add_block(Block::new([0.0, 6.0], 0.5, [0.0, 2.0]));
	scene.draw(false);
	scene.draw(true);
	assert!(scene.renderer.stats().shadow_draws > 0);
}

#[test]
fn shadow_maps_keep_the_size_they_are_given() {
	let resolution = |resolution| {
		ShadowConfig {
			resolution,
			..ShadowConfig::default()
		}
		.sanitized()
		.resolution
	};
	assert_eq!(
		[1536, 1024, 1500, 1, 9000].map(resolution),
		[1536, 1024, 1536, 256, 4096]
	);
}
