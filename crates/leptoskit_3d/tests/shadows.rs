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
/// Half the sun's width, as a tangent: how far a shadow's edge softens to each
/// side for each metre from what casts it.
const SUN_RADIUS: f32 = 0.004_625;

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

	/// The place on level ground that the middle of a pixel shows.
	fn ground(&self, [x, y]: [u32; 2]) -> Vec3 {
		let x = (x as f32 + 0.5) / WIDTH as f32 * 2.0 - 1.0;
		let y = 1.0 - (y as f32 + 0.5) / HEIGHT as f32 * 2.0;
		let to_world = (Self::projection() * self.view()).inverse();
		let toward = to_world.project_point3(Vec3::new(x, y, 0.5)) - self.eye;
		self.eye - toward * (self.eye.y / toward.y)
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

/// A sun just bright enough for a white surface that faces `normal` to come out a
/// middle grey.
fn sunlight(toward_sun: Vec3, normal: Vec3) -> Op {
	Op::SetLight(Light {
		direction: (-toward_sun).to_array(),
		color: [1.0; 3],
		intensity: 0.45 * std::f32::consts::PI / toward_sun.dot(normal),
		ambient: 0.0,
		shadow: 0.0,
		camera_space: false,
	})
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
			sunlight(toward_sun, Vec3::Y),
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
		self.place(node, block);
		node
	}

	/// Adds blocks that are all of one size, as copies of one model.
	fn add_leaves(&mut self, leaves: &[Block]) {
		let first = self.add_block(leaves[0]);

		for leaf in &leaves[1..] {
			let node = NodeId(self.next);
			self.next += 1;
			self.apply([Op::Spawn {
				node,
				asset: Some(AssetId(first.0)),
				parent: None,
			}]);
			self.place(node, *leaf);
		}
	}

	fn place(&mut self, node: NodeId, block: Block) {
		let middle = (block.min + block.max) * 0.5;
		self.apply([Op::SetTransform {
			node,
			transform: Transform::from_translation(middle.x, middle.y, middle.z),
		}]);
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

	/// How much of the sun reaches each of `points` on a surface, from 0 to 1:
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

	/// How far off a shadow's edge from it is all light or all shade at `point`:
	/// what the sun's own width softens, and `slack` metres.
	fn blur(self, point: Vec3, slack: f32) -> f32 {
		slack
			+ (self.min + self.max)
				.mul_add(Vec3::splat(0.5), -point)
				.length() * SUN_RADIUS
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

/// How much of the sun's disc `point` sees past `blocks`, from 0 to 1, by casting
/// a ray at each of many places on it.
fn seen_sun(blocks: &[Block], point: Vec3, toward_sun: Vec3) -> f32 {
	const RAYS: u32 = 64;
	let (across, up) = toward_sun.any_orthonormal_pair();
	let seen = (0..RAYS)
		.filter(|ray| {
			// A spiral that covers the disc evenly.
			let off = ((*ray as f32 + 0.5) / RAYS as f32).sqrt() * SUN_RADIUS;
			let (sin, cos) = (*ray as f32 * 2.399_963).sin_cos();
			let toward = toward_sun + (across * cos + up * sin) * off;
			!blocks.iter().any(|block| block.shades(point, toward))
		})
		.count();
	seen as f32 / RAYS as f32
}

/// Checks `points` against `blocks`: dark where a block stands between one and
/// the sun, bright where none does. Those within `slack` metres of a shadow's
/// soft edge are not looked at, nor those a block hides from the camera. Returns
/// how many were dark and how many bright.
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
		let shaded = |side: f32| {
			blocks.iter().any(|block| {
				let by = side * block.blur(*point, slack);
				block.grown(by).shades(*point, toward_sun)
			})
		};
		let Some(sunlight) = sunlight else { continue };
		let toward_eye = scene.camera.eye - *point;

		if blocks
			.iter()
			.any(|block| block.grown(slack).shades(*point, toward_eye))
		{
			continue;
		}

		if shaded(-1.0) {
			assert!(sunlight < 0.1, "{point} is in shade, but gets {sunlight}");
			dark += 1;
		} else if !shaded(1.0) {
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
	// Its shadow is 194 m long.
	let toward = sun(5.0, 0.0);
	let palm = Block::new([0.0, 170.0], 6.0, [0.0, 17.0]);
	let mut scene = Scene::new(gpu, toward, game_shadows());
	scene.add_block(palm);
	scene.camera = Camera::new([0.0, 2.5, 4.0], [0.0, 0.0, -4.0]);

	let points = grid([-6.0, -6.0], [6.0, 0.0], [120, 30]);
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
	let [left, middle, right] = [-1.0, 0.0, 1.0].map(|x| {
		let (from, to) = ([x - 0.005, -20.5], [x + 0.005, -19.5]);
		let along = grid(from, to, [1, 40]);
		mean(&scene.sunlight_at(&along))
	});
	// The sun is nearly as wide there as the post, so only the very middle of the
	// shadow is all dark, and the map's texels let some light in.
	assert!(middle < 0.15, "at 20 m the shadow lets {middle} by");
	assert!(left > 0.95 && right > 0.95, "beside it: {left} and {right}");
}

fn mean(values: &[f32]) -> f32 {
	values.iter().sum::<f32>() / values.len() as f32
}

/// How far `values` are from `truth`, squared and averaged, as a length.
fn error(values: &[f32], truth: &[f32]) -> f32 {
	let squares: Vec<f32> = values
		.iter()
		.zip(truth)
		.map(|(value, truth)| (value - truth).powi(2))
		.collect();
	mean(&squares).sqrt()
}

/// A number from 0 to 1 that looks random and is the same every time.
fn random(seed: u32) -> f32 {
	let word = seed.wrapping_add(1).wrapping_mul(0x9E37_79B1);
	let word = (word ^ (word >> 15)).wrapping_mul(0x85EB_CA77);
	(word ^ (word >> 13)) as f32 / u32::MAX as f32
}

/// A camera `height` metres over a point of the ground.
fn close_over(point: Vec3, height: f32) -> Camera {
	Camera {
		eye: point + Vec3::new(0.1, 1.0, 0.2) * height,
		at: point,
	}
}

/// The edge of a high wall's shadow at each of `distances` behind the wall, in
/// metres: how wide it is from where a tenth of the sun is seen to where nine
/// tenths are, and how far aside its middle lies. The sun is `sky`'s, if any.
fn edges(gpu: &Gpu, shadows: ShadowConfig, sky: Option<Sky>, distances: &[f32]) -> Vec<[f32; 2]> {
	let wall = Block {
		min: Vec3::new(-8.0, 0.0, 0.0),
		max: Vec3::new(0.0, 30.0, 0.2),
	};
	let mut scene = Scene::new(gpu, sun(5.0, 0.0), shadows);
	scene.add_block(wall);
	scene.apply([Op::SetSky(sky)]);
	distances
		.iter()
		.map(|distance| {
			let radius = distance * SUN_RADIUS;
			let reach = 0.08 + 2.0 * radius;
			scene.camera = close_over(Vec3::new(0.0, 0.0, -distance), 1.2 + 4.0 * radius);
			let (steps, rows) = (240, 12);
			let points = grid(
				[-reach, -distance - 0.1],
				[reach, -distance + 0.1],
				[steps, rows],
			);
			let light = scene.sunlight_at(&points);
			let across: Vec<f32> = (0..steps as usize)
				.map(|x| {
					let column: Vec<f32> = light
						.iter()
						.skip(x)
						.step_by(steps as usize)
						.copied()
						.collect();
					mean(&column)
				})
				.collect();
			let place = |share: f32| {
				let step = across.iter().position(|light| *light > share).unwrap();
				points[step].x
			};
			[place(0.9) - place(0.1), place(0.5)]
		})
		.collect()
}

/// From close behind the wall to as far as a tall tree throws its shadow.
#[test]
fn an_edge_is_as_soft_as_the_sun_is_wide_at_that_distance() {
	let Some(gpu) = gpu() else { return };
	let distances = [
		2.0, 5.0, 10.0, 15.0, 20.0, 30.0, 40.0, 60.0, 80.0, 120.0, 160.0, 200.0,
	];

	let found = edges(gpu, game_shadows(), None, &distances);

	for (distance, [width, middle]) in distances.iter().zip(found) {
		let radius = distance * SUN_RADIUS;
		// Of a disc cut by a straight edge, a tenth shows at 0.687 of its radius.
		let width = width / (2.0 * 0.687 * radius);

		let right = match distance {
			// The blur is less than a texel, and the edge is as soft as three.
			..5.0 => 0.9..1.25,
			5.0..=120.0 => 0.8..1.1,
			// Not all of it is looked for: up to a quarter of the width is missing.
			_ => 0.7..1.1,
		};

		assert!(
			right.contains(&width),
			"{distance} m off, the edge has {width} of its width"
		);
		assert!(
			middle.abs() < (0.06 * radius).max(0.002),
			"{distance} m off, it lies {middle} m aside"
		);
	}
}

/// How far the shadow of a low wall's edge lies from a straight line, in metres,
/// under a sun `azimuth` degrees aside. A texel of the map is twenty pixels long
/// there.
fn steps_up_close(gpu: &Gpu, azimuth: f32) -> f32 {
	const REACH: f32 = 0.03;
	const COLUMNS: usize = 200;
	const ROWS: usize = 60;

	let toward = sun(30.0, azimuth);
	let wall = Block {
		min: Vec3::new(-2.0, 0.0, 0.0),
		max: Vec3::new(2.0, 0.1, 0.1),
	};
	let mut scene = Scene::new(gpu, toward, game_shadows());
	scene.add_block(wall);

	// The wall's upper edge on the far side from the sun throws this one.
	let edge = -wall.max.y * toward.z / toward.y;
	scene.camera = close_over(Vec3::new(0.0, 0.0, edge), 0.5);
	let light = scene.sunlight_at(&grid(
		[-0.2, edge - REACH],
		[0.2, edge + REACH],
		[COLUMNS as u32, ROWS as u32],
	));

	// How far the light reaches in each column says where the edge is there.
	let place = |column: usize| {
		let lit: f32 = light.iter().skip(column).step_by(COLUMNS).sum();
		(lit / ROWS as f32 * 2.0 - 1.0) * REACH
	};
	let places: Vec<f32> = (0..COLUMNS).map(place).collect();
	let middle = mean(&places);

	assert!(middle.abs() < 0.003, "the edge lies {middle} m aside");
	error(&places, &[middle; COLUMNS])
}

/// The shadow of a straight edge stays nearly straight up close, however the edge
/// lies to the sun.
#[test]
fn an_edge_up_close_shows_few_of_the_maps_steps() {
	let Some(gpu) = gpu() else { return };
	let steps = mean(&[3.0, 8.0, 20.0].map(|azimuth| steps_up_close(gpu, azimuth)));

	// Drawn as the map has it, an edge is 6.4 mm off a straight line. With the soft
	// edge alone it is 5.7 mm off, and with the turned grid alone 4.4 mm.
	assert!(steps < 0.0039, "it is {steps} m off a straight line");
}

/// How far the first of the game's maps reaches when it is asked to reach
/// `distance`, and how wide its texels are, in metres.
fn first_map(distance: f32) -> (f32, f32) {
	let config = game_shadows().with_first_map_to(distance, Camera::NEAR);
	let maps = compute_csm_cascades(
		Mat4::IDENTITY,
		Camera::projection(),
		Camera::NEAR,
		Camera::FAR,
		Vec3::Y,
		&config,
	);
	(maps.splits[0], maps.texels[0])
}

#[test]
fn the_first_map_reaches_as_far_as_it_is_asked_to() {
	for distance in [1.6, 5.0, 20.0] {
		let (reach, _) = first_map(distance);
		assert!(
			(reach - distance).abs() < 0.001,
			"it reaches {reach} m and not {distance}"
		);
	}

	let (close_up, usual) = (first_map(1.6), first_map(10.0));
	assert!(close_up.1 * 6.0 < usual.1, "a near one is finer");
	// Between equal ratios and equal steps.
	let (nearest, furthest) = (first_map(0.0), first_map(f32::MAX));
	assert!((0.6..0.7).contains(&nearest.0) && (40.0..40.1).contains(&furthest.0));
}

#[test]
fn a_single_map_has_the_whole_distance_whatever_it_is_asked() {
	let single = ShadowConfig {
		cascades: 1,
		..game_shadows()
	};
	assert_eq!(single.with_first_map_to(5.0, Camera::NEAR), single);
}

/// A sun without a width softens every edge alike, by as many texels as asked.
#[test]
fn without_a_width_edges_are_as_soft_as_the_filter_is_wide() {
	let Some(gpu) = gpu() else { return };
	let width = |pcf_radius: f32| {
		let shadows = ShadowConfig {
			sun_width: 0.0,
			pcf_radius,
			..game_shadows()
		};
		let [near, far] = edges(gpu, shadows, None, &[5.0, 40.0])[..] else {
			unreachable!()
		};
		// The same but for half a texel, by where the edge falls among them.
		assert!(
			(near[0] - far[0]).abs() < 0.006,
			"{} m wide close by and {} m far off",
			near[0],
			far[0]
		);
		let aside = near[1].abs().max(far[1].abs());
		assert!(aside < 0.006, "an edge lies {aside} m aside");
		near[0]
	};

	let (sharp, soft) = (width(1.0), width(4.0));
	let times = soft / sharp;
	assert!(
		(3.0..4.5).contains(&times),
		"four texels are {times} as wide"
	);
}

/// A sky has a sun of its own, and its shadows are as soft as that one is wide.
#[test]
fn under_a_sky_edges_are_as_soft_as_its_sun_is_wide() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(5.0, 0.0);
	let width = |sun_radius: f32| {
		let dark = Sky {
			toward_sun: toward.to_array(),
			sun_radius,
			sky_illuminance: 0.0,
			visibility: f32::INFINITY,
			..Sky::default()
		};
		// As bright on level ground as the sun of the other tests.
		let light = 0.45 * std::f32::consts::PI / toward.y / dark.pre_exposure();
		let sky = Sky {
			sun_illuminance: [light; 3],
			..dark
		};
		edges(gpu, game_shadows(), Some(sky), &[20.0])[0][0]
	};

	let (narrow, wide) = (width(SUN_RADIUS), width(SUN_RADIUS * 2.0));
	let times = wide / narrow;
	// Each width may be a tenth off, as in the test of the edges.
	assert!(
		(1.7..2.3).contains(&times),
		"twice the sun is {times} as soft"
	);
}

/// Gaps in a roof of leaves, more than twice as long as they are wide, throw round
/// spots as wide as the sun is at that height: 9 cm for each 10 m.
#[test]
fn small_gaps_between_leaves_throw_round_spots_that_grow_with_their_height() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(80.0, 30.0);

	for height in [5.0, 10.0, 20.0_f32] {
		let distance = height / toward.y;
		let radius = distance * SUN_RADIUS;
		let (short, long) = (0.5 * radius, 1.2 * radius);
		let gaps: Vec<f32> = (0..7)
			.map(|gap| (gap as f32 - 3.0) * 0.4 + 0.05 * random(gap))
			.collect();

		let block = |x: [f32; 2], z: [f32; 2]| Block {
			min: Vec3::new(x[0], height, z[0]),
			max: Vec3::new(x[1], height + 0.005, z[1]),
		};

		// Two wide strips, and what is left of the row between them.
		let mut leaves = vec![
			block([-3.0, 3.0], [-3.0, -long * 0.5]),
			block([-3.0, 3.0], [long * 0.5, 3.0]),
		];

		let starts = std::iter::once(-3.0).chain(gaps.iter().map(|gap| gap + short * 0.5));
		let ends = gaps
			.iter()
			.map(|gap| gap - short * 0.5)
			.chain(std::iter::once(3.0));
		leaves.extend(
			starts
				.zip(ends)
				.map(|(start, end)| block([start, end], [-long * 0.5, long * 0.5])),
		);
		let mut scene = Scene::new(gpu, toward, game_shadows());

		for leaf in &leaves {
			scene.add_block(*leaf);
		}

		let shifted = -toward * distance + Vec3::Y * height;
		let reach = radius * 1.5 + 0.05;

		// The light that a spot lets in, and its width along x and z: four times
		// the deviation, which for an even disc is the disc's width.
		let spot =
			|points: &[Vec3], light: &[f32]| {
				let sum: f32 = light.iter().sum();
				let centre = points
					.iter()
					.zip(light)
					.map(|(point, light)| *point * *light)
					.sum::<Vec3>() / sum;
				let spread = points
					.iter()
					.zip(light)
					.map(|(point, light)| (*point - centre).powf(2.0) * *light)
					.sum::<Vec3>() / sum;
				[sum, 4.0 * spread.x.sqrt(), 4.0 * spread.z.sqrt()]
			};
		let mut found = [[0.0; 3]; 2];

		for gap in &gaps {
			let middle = shifted + Vec3::X * *gap;
			scene.camera = close_over(middle, 0.4 + 4.0 * radius);
			let points: Vec<Vec3> = grid([-reach; 2], [reach; 2], [48, 48])
				.into_iter()
				.map(|point| point + middle)
				.collect();
			let truth: Vec<f32> = points
				.iter()
				.map(|point| seen_sun(&leaves, *point, toward))
				.collect();
			let light = scene.sunlight_at(&points);

			for (found, light) in found.iter_mut().zip([&light, &truth]) {
				let spot = spot(&points, light);
				*found =
					std::array::from_fn(|index| found[index] + spot[index] / gaps.len() as f32);
			}
		}

		let [found, truth] = found;

		for (found, truth) in found.iter().zip(truth) {
			assert!(
				(found / truth - 1.0).abs() < 0.1,
				"{height} m up: {found} for {truth}"
			);
		}

		assert!(
			found[1] < 2.2 * radius && found[2] < 1.25 * found[1],
			"{height} m up, a spot is {} m by {} m",
			found[1],
			found[2]
		);
	}
}

/// A tree's crown far toward a low sun: no leaf or branch of it draws a line on
/// the ground, since its shadow is blurred over more than a metre.
#[test]
fn a_crown_far_off_draws_no_hard_edge() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(5.0, 0.0);
	let middle = toward * 113.0;
	let leaves: Vec<Block> = (0..1200)
		.map(|leaf| {
			let place = Vec3::from_array([0, 1, 2].map(|axis| random(leaf * 3 + axis) - 0.5));
			let at = middle + place * Vec3::new(8.0, 5.0, 8.0);
			Block::new([at.x, at.z], 0.25, [at.y, at.y + 0.2])
		})
		.collect();
	let mut scene = Scene::new(gpu, toward, game_shadows());
	scene.add_leaves(&leaves);
	scene.camera = close_over(Vec3::ZERO, 7.0);

	let apart = 0.3;
	let points = grid([-1.8; 2], [1.8; 2], [12; 2]);
	// Each place is a patch as wide as a hand, for the grain of single pixels.
	let patches: Vec<Vec3> = points
		.iter()
		.flat_map(|point| {
			grid([-0.05; 2], [0.05; 2], [6; 2])
				.into_iter()
				.map(move |beside| *point + beside)
		})
		.collect();
	let single = scene.sunlight_at(&patches);
	let light: Vec<f32> = single.chunks(36).map(mean).collect();
	let truth: Vec<f32> = points
		.iter()
		.map(|point| seen_sun(&leaves, *point, toward))
		.collect();

	let steepest = |light: &[f32]| {
		points
			.iter()
			.enumerate()
			.flat_map(|(at, point)| {
				points[..at]
					.iter()
					.enumerate()
					.filter(move |(_, other)| other.distance(*point) < apart * 1.01)
					.map(move |(other, _)| (light[at] - light[other]).abs())
			})
			.fold(0.0, f32::max)
	};

	let (found, right) = (steepest(&light), steepest(&truth));
	assert!(
		found < 0.15 && right < 0.15,
		"the light changes by {found} in {apart} m, and should by {right}"
	);
	let off = error(&light, &truth);
	assert!(off < 0.06, "it is {off} off");

	// How far single pixels are from the patch they are in.
	let grain: Vec<f32> = single
		.chunks(36)
		.map(|patch| error(patch, &[mean(patch); 36]))
		.collect();
	let grain = mean(&grain);
	assert!(grain < 0.035, "it has a grain of {grain}");
}

/// Ground in the half shade of a wall 14 m off, beside a post. The wall's shadow is
/// filtered over 13 cm, and the post must not count in all of that.
#[test]
fn a_post_does_not_darken_the_ground_beside_it_in_a_far_shadow() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(5.0, 0.0);
	// One map holds both, as the last one does in the distance.
	let shadows = ShadowConfig {
		cascades: 1,
		max_distance: 12.0,
		..game_shadows()
	};
	// Between its shadow and the post's lie 3 cm.
	let far = Block {
		min: Vec3::new(0.13, 0.0, 14.0),
		max: Vec3::new(6.0, 6.0, 14.2),
	};

	let post = Block::new([0.0, 0.5], 0.2, [0.0, 0.5]);
	let blocks = [far, post];
	let mut scene = Scene::new(gpu, toward, shadows);

	for block in blocks {
		scene.add_block(block);
	}

	scene.camera = close_over(Vec3::new(0.0, 0.0, -0.3), 2.0);
	let points = grid([0.11, -0.8], [0.16, 0.2], [10, 60]);
	let light = scene.sunlight_at(&points);
	let truth: Vec<f32> = points
		.iter()
		.map(|point| seen_sun(&blocks, *point, toward))
		.collect();
	let (found, right) = (mean(&light), mean(&truth));
	// If all that the filter meets counted, it would get half as much.
	assert!(
		found > right - 0.12 && found < right + 0.05,
		"beside the post it gets {found} and should {right}"
	);
}

/// In a coarse map, too, a low sun's shadow starts where its caster stands. Within
/// a texel some light always gets by, and how much depends on where the wall falls
/// among them, so it is set up in eight places.
#[test]
fn a_shadow_starts_at_the_foot_in_a_coarse_map_too() {
	let Some(gpu) = gpu() else { return };
	// A texel is 7 cm wide.
	let shadows = ShadowConfig {
		resolution: 256,
		..game_shadows()
	};

	for azimuth in [0.0, 20.0, 45.0] {
		let mut scene = Scene::new(gpu, sun(5.0, azimuth), shadows);
		scene.camera = Camera::new([0.5, 1.0, -1.2], [0.0, 0.0, 0.0]);
		let wall = |front: f32| Block {
			min: Vec3::new(-2.0, 0.0, front),
			max: Vec3::new(2.0, 2.0, front + 0.3),
		};
		let node = scene.add_block(wall(0.0));
		let mut light = Vec::new();

		for step in 0..8 {
			let front = step as f32 * 0.013;
			scene.place(node, wall(front));
			let foot: Vec<Vec3> = (0..40)
				.map(|step| Vec3::new(step as f32 * 0.01 - 0.2, 0.0, front - 0.01))
				.collect();
			light.extend(scene.sunlight_at(&foot));
		}

		let passes = mean(&light);
		assert!(passes < 0.36, "from {azimuth}°, {passes} gets by 1 cm off");
	}
}

/// Light spreads under skin to where the surface already faces away from the sun.
/// A body's own shade must not hide it there, and that of a wall must.
#[test]
fn the_soft_edge_of_shade_on_skin_is_lit_until_something_stands_before_it() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(20.0, 90.0);
	let mut scene = Scene::new(gpu, toward, game_shadows());
	let skin = ProceduralMaterial::new().subsurface(1.0, [1.0; 3], 0.1);
	let ball = scene.add(&Arc::new(Asset::sphere(1.0, 96, 64, skin)));
	let middle = Vec3::new(0.0, 1.5, 0.0);
	scene.place(ball, Block::new([0.0, 0.0], 1.0, [1.5, 1.5]));
	scene.camera = Camera::new([0.0, 1.5, 4.0], middle.to_array());

	let past_the_edge = middle + (Vec3::Z - toward * 0.06).normalize();
	let (x, y) = scene.camera.pixel(past_the_edge).unwrap();
	let without = scene.draw(false)[((y * WIDTH + x) * 4) as usize];
	assert!(without > 30, "{without} where nothing casts");
	let light = scene.sunlight_at(&[past_the_edge])[0];
	assert!(light > 0.9, "{light} in its own shade");

	scene.add_block(Block::new([12.0, 0.0], 8.0, [0.0, 16.0]));
	let light = scene.sunlight_at(&[past_the_edge])[0];
	assert!(light < 0.01, "{light} behind a wall");
}

/// How bright a pixel has to be before a test reads anything from it.
const READABLE: u8 = 60;
/// The sun's own width in degrees, and the width of one behind thin cloud.
const SUN_WIDTHS: [f32; 2] = [0.53, 26.9];

/// One map for the whole distance, so its texels are wide even close by.
fn one_map(max_distance: f32) -> ShadowConfig {
	ShadowConfig {
		enabled: true,
		cascades: 1,
		resolution: 1024,
		max_distance,
		..ShadowConfig::default()
	}
}

/// How many pixels are lit of a nose, a cheek, and the crease between them, with a head
/// behind them that hides the sun. They are a few times as large as life, as the maps'
/// texels are here.
fn lit_through_a_head(gpu: &Gpu, skin: &ProceduralMaterial, shadows: ShadowConfig) -> usize {
	const LIT: u8 = 20;
	const BULGE: f32 = 0.35;
	const CREASE: Vec3 = Vec3::new(0.0, 1.5, -0.32);
	const PAST_THEM: Vec3 = Vec3::new(2.0 * BULGE, -1.3 * BULGE, 0.0);
	const BEHIND: [f32; 2] = [17.0, 205.0];
	const FINE: [u32; 2] = [96, 64];

	let toward = sun(BEHIND[0], BEHIND[1]);
	let mut scene = Scene::new(gpu, toward, shadows);
	scene.add_block(Block::new([0.0, -1.7], 2.8, [0.0, 3.6]));
	let bulge = Arc::new(Asset::sphere(BULGE, FINE[0], FINE[1], skin.clone()));

	for side in [-0.25, 0.25] {
		let node = scene.add(&bulge);
		scene.place(node, Block::new([side, CREASE.z], 0.0, [CREASE.y; 2]));
	}

	// Bright enough to see it where it all but grazes them.
	let across = toward.cross(Vec3::Y).normalize();
	scene.apply([sunlight(toward, (across + toward * 0.1).normalize())]);
	scene.camera = Camera::new([0.0, CREASE.y, 2.4], CREASE.to_array());

	let picture = scene.draw(true);
	let (left, top) = scene.camera.pixel(CREASE - PAST_THEM).unwrap();
	let (right, bottom) = scene.camera.pixel(CREASE + PAST_THEM).unwrap();
	let rows = (top..bottom).map(|y| y * WIDTH);
	rows.flat_map(|row| row + left..row + right)
		.filter(|pixel| picture[*pixel as usize * 4] > LIT)
		.count()
}

#[test]
fn no_sun_comes_through_a_head_to_the_nose_before_it() {
	let Some(gpu) = gpu() else { return };
	let dry = ProceduralMaterial::new().roughness(1.0);
	let skin = dry.clone().subsurface(1.0, [1.0; 3], 0.01);

	for maps in [game_shadows(), one_map(60.0), one_map(20.0)] {
		let lit = SUN_WIDTHS.map(|sun_width| {
			let shadows = ShadowConfig { sun_width, ..maps };
			[&dry, &skin].map(|material| lit_through_a_head(gpu, material, shadows))
		});
		let reach = maps.max_distance;
		assert_eq!(lit, [[0; 2]; 2], "lit pixels, with maps over {reach} m");
	}
}

/// The least of the sun that a limb keeps where it shines on it, with nothing to shade
/// it but itself.
fn least_light(gpu: &Gpu, limb: &Arc<Asset>, lean: f32, toward: Vec3, sun_width: f32) -> f32 {
	let shadows = ShadowConfig {
		sun_width,
		..one_map(60.0)
	};
	let mut scene = Scene::new(gpu, toward, shadows);
	let node = scene.add(limb);
	let middle = Vec3::new(0.0, 1.5, 0.0);
	scene.apply([
		Op::SetTransform {
			node,
			transform: Transform::from_translation(middle.x, middle.y, middle.z)
				.with_rotation(Quat::from_rotation_z(lean).to_array()),
		},
		Op::SetVisible {
			node: GROUND,
			visible: false,
		},
	]);
	scene.camera = Camera::new([0.0, middle.y, 2.4], middle.to_array());

	let without = scene.draw(false);
	let with = scene.draw(true);
	let pixels = without.iter().zip(&with).step_by(4);
	pixels
		.filter(|(without, _)| **without > READABLE)
		.map(|(without, with)| linear(*with) / linear(*without))
		.fold(1.0, f32::min)
}

#[test]
fn a_limb_does_not_shade_itself_in_a_coarse_map() {
	const SUNS: [[f32; 2]; 4] = [[4.0, 90.0], [17.0, 80.0], [35.0, 100.0], [60.0, 60.0]];
	const LEANS: [f32; 2] = [0.0, 0.9];
	const RADIUS: f32 = 0.12;
	const NEARLY_ALL: f32 = 0.95;

	let Some(gpu) = gpu() else { return };
	let dry = ProceduralMaterial::new().roughness(1.0);
	let limb = Arc::new(Asset::capsule(RADIUS, 0.5, 32, 12, dry));

	for [elevation, azimuth] in SUNS {
		let toward = sun(elevation, azimuth);
		let light = [0.0, SUN_WIDTHS[0]]
			.map(|sun_width| LEANS.map(|lean| least_light(gpu, &limb, lean, toward, sun_width)));
		let least = light.as_flattened().iter().copied().fold(1.0, f32::min);
		assert!(least > NEARLY_ALL, "a sun {elevation}° up: {light:?}");
	}
}

/// The narrow face of a trunk that the sun only grazes: bare, it is lit evenly
/// from its foot to its top, and under leaves it shows their shade and no more.
#[test]
fn a_face_that_the_sun_grazes_shows_only_the_shade_that_falls_on_it() {
	let Some(gpu) = gpu() else { return };

	for graze in [2.0, 4.0, 8.0] {
		let toward = sun(40.0, graze);
		let trunk = Block::new([0.0, -4.0], 0.5, [0.0, 4.0]);
		let leaves: Vec<Block> = (0..300)
			.map(|leaf| {
				let place = |axis: u32, reach: f32| (random(leaf * 3 + axis) - 0.5) * reach;
				let (x, z) = (place(0, 4.0), place(1, 6.0));
				let bottom = 5.0 + place(2, 1.6);
				Block::new([x, z - 1.0], 0.16, [bottom, bottom + 0.01])
			})
			.collect();

		let mut scene = Scene::new(gpu, toward, game_shadows());
		scene.add_block(trunk);
		scene.apply([sunlight(toward, Vec3::X)]);
		scene.camera = Camera::new([6.0, 1.6, -3.6], [0.25, 2.0, -4.0]);
		let points: Vec<Vec3> = grid([-4.23, 0.05], [-3.77, 3.9], [12, 100])
			.into_iter()
			.map(|point| Vec3::new(0.25, point.z, point.x))
			.collect();

		let bare = scene.sunlight_at(&points);
		scene.add_leaves(&leaves);
		let light = scene.sunlight_at(&points);
		let truth: Vec<f32> = points
			.iter()
			.map(|point| seen_sun(&leaves, *point + Vec3::X * 1.0e-4, toward))
			.collect();

		let darkest = bare.iter().copied().fold(1.0, f32::min);
		assert!(darkest > 0.99, "bare, {graze}° off, it gets {darkest}");
		let (found, right) = (mean(&light), mean(&truth));
		assert!(
			(found - right).abs() < 0.02,
			"under leaves, {graze}° off, it gets {found} and should {right}"
		);
		let off = error(&light, &truth);
		assert!(off < 0.12, "under leaves, {graze}° off, it is {off} off");
	}
}

/// The shadow of a long wall runs away from the camera to where the maps end. It
/// fades out over the last tenth, and never gets darker again.
#[test]
fn shadows_fade_out_where_the_last_map_ends() {
	let Some(gpu) = gpu() else { return };
	let wall = Block {
		min: Vec3::new(1.0, 0.0, -70.0),
		max: Vec3::new(1.2, 4.0, 5.0),
	};
	let shadows = ShadowConfig {
		max_distance: 40.0,
		..game_shadows()
	};

	let mut scene = Scene::new(gpu, sun(30.0, 90.0), shadows);
	scene.add_block(wall);
	scene.camera = Camera::new([-2.0, 2.0, 0.0], [-2.0, 2.0, -10.0]);
	let points: Vec<Vec3> = (0..=120)
		.map(|step| Vec3::new(-2.0, 0.0, -30.0 - 0.1 * step as f32))
		.collect();

	let light = scene.sunlight_at(&points);
	assert!(light.is_sorted(), "{light:.2?}");
	let [start, half, end] = [59, 80, 101].map(|step| light[step]);
	assert!(start < 0.01 && end > 0.99, "from {start} to {end}");
	assert!((0.2..0.8).contains(&half), "{half} half way");
}

/// The camera walks along the soft edge of a long wall's shadow, which runs
/// through every map. In no stretch of it is the ground lighter or darker than it
/// should be, or the edge sharper: that would be a seam, and move with the camera.
///
/// Seen from the sun, the wall lies along the rows of the maps' turned grid. Any
/// other edge has steps in the coarsest map, which would hide a seam.
#[test]
fn no_seam_passes_over_the_ground_as_the_camera_walks() {
	let Some(gpu) = gpu() else { return };
	let toward = sun(45.0, 131.154);
	let wall = Block {
		min: Vec3::new(10.0, 0.0, -80.0),
		max: Vec3::new(10.2, 10.0 * toward.y / toward.x, 30.0),
	};
	let mut scene = Scene::new(gpu, toward, game_shadows());
	scene.add_block(wall);

	for step in 0..6 {
		let z = step as f32 * -2.3;
		scene.camera = Camera::new([0.0, 9.0, z], [0.0, 0.0, z - 22.0]);
		let points: Vec<Vec3> = (0..HEIGHT)
			.flat_map(|y| (0..WIDTH).step_by(2).map(move |x| [x, y]))
			.map(|pixel| scene.camera.ground(pixel))
			.filter(|point| point.x.abs() < 0.8 && point.z < z && point.z > z - 48.0)
			.collect();
		let light = scene.sunlight_at(&points);
		let mut stretches: Vec<[Vec<f32>; 2]> = vec![Default::default(); 16];

		for (point, light) in points.iter().zip(light) {
			let [found, truth] = &mut stretches[((z - point.z) / 3.0) as usize];
			found.push(light);
			truth.push(seen_sun(&[wall], *point, toward));
		}

		// The first six metres are below the picture.
		for (index, [found, truth]) in stretches.iter().enumerate().skip(2) {
			let (bias, off) = (mean(found) - mean(truth), error(found, truth));
			assert!(found.len() > 40);
			assert!(
				bias.abs() < 0.02 && off < 0.06,
				"{} m ahead the light is {bias} too bright, and {off} off",
				index * 3
			);
		}
	}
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
	let without_a_width = ShadowConfig {
		sun_width: 0.0,
		..plain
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
				specks(gpu, toward, 0.0, without_a_width),
				specks(gpu, toward, grazed, without_a_width),
			];
			assert_eq!(found, [0; 6], "a sun {elevation}° up, from {azimuth}°");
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
			mean(&scene.sunlight_at(&points))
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

	// Cords and texels beat against each other, so how much passes depends on
	// where the net hangs. Four places, a quarter of a hole apart, even that out.
	let passed = [0.0, 1.0, 2.0, 3.0].map(|quarter| {
		let by = quarter * 4.0 / 120.0;
		scene.apply([Op::SetTransform {
			node: net,
			transform: Transform::from_translation(by, 3.0, by - 70.0),
		}]);
		mean(&scene.sunlight_at(&points))
	});
	let passed = mean(&passed);
	let holes = 0.75 * 0.75;
	assert!((passed - holes).abs() < 0.04, "the net passes {passed}");
}

/// Ground under a sun, and a card two metres wide that hangs 1.5 m over it.
struct Veiled {
	scene: Scene,
	/// The middle of the card's shadow.
	middle: Vec3,
}

impl Veiled {
	fn new(gpu: &Gpu, veil: &Arc<Asset>) -> Self {
		let toward = sun(58.0, 30.0);
		let mut scene = Scene::new(gpu, toward, game_shadows());
		let veil = scene.add(veil);
		scene.apply([Op::SetTransform {
			node: veil,
			transform: Transform::from_translation(0.0, 1.5, 0.0),
		}]);
		let along = toward * (1.5 / toward.y);
		let middle = Vec3::new(-along.x, 0.0, -along.z);
		Self { scene, middle }
	}

	/// How much of the sun reaches places in the shadow, seen from `aside` metres off.
	fn light(&mut self, aside: f32) -> Vec<f32> {
		let at = self.middle + Vec3::X * aside;
		let eye = at + Vec3::new(0.0, 1.2, -2.4);
		self.scene.camera = Camera { eye, at };

		let places = grid([-0.5, -0.5], [0.5, 0.5], [40, 40]);
		let places: Vec<Vec3> = places.iter().map(|place| place + self.middle).collect();
		self.scene.sunlight_at(&places)
	}
}

const BY_ALPHA: &str = r#","extras":{"shadow_by_alpha":true}"#;

/// Hair asks for this. Strands that are cut out at a low alpha cast shadows as dark as wire
/// without it.
#[test]
fn a_veil_that_asks_for_it_passes_what_its_alpha_leaves() {
	let Some(gpu) = gpu() else { return };
	let passed = |alpha: f32, more: &str| {
		let veil = Asset::from_slice(&fixture::veil(2.0, alpha, more)).unwrap();
		mean(&Veiled::new(gpu, &Arc::new(veil)).light(0.0))
	};

	for alpha in [0.05, 0.25, 0.5, 0.75, 1.0] {
		let light = passed(alpha, BY_ALPHA);
		let off = (light - (1.0 - alpha)).abs();
		assert!(off < 0.02, "at an alpha of {alpha} it passes {light}");
	}

	for more in ["", r#","extras":{"shadow_by_alpha":false}"#] {
		let light = passed(0.25, more);
		assert!(light < 0.01, "a veil with {more:?} passes {light}");
	}
}

/// The map follows the camera, and what thins a shadow out must not follow the map: the
/// ground would crawl under every step.
#[test]
fn the_shadow_of_a_veil_holds_still_as_the_camera_walks() {
	let Some(gpu) = gpu() else { return };
	let hair = ProceduralMaterial::new()
		.base_color([1.0, 1.0, 1.0, 0.5])
		.alpha_mask(0.1)
		.shadow_by_alpha();
	let mut veiled = Veiled::new(gpu, &Arc::new(Asset::plane(2.0, 2.0, 1, hair)));
	let before = veiled.light(0.0);
	let passed = mean(&before);
	assert!((passed - 0.5).abs() < 0.02, "half of the sun: {passed}");

	// A pattern that goes along with the map is off by 0.22 and more.
	for aside in [0.013, 0.031, 0.117, 0.4] {
		let off = error(&veiled.light(aside), &before);
		assert!(off < 0.12, "{aside} m on, the light is off by {off}");
	}
}

/// Every frame drops other texels, so that frames together show the shadow's own depth.
#[test]
fn frames_together_smooth_the_shadow_of_a_veil() {
	let Some(gpu) = gpu() else { return };
	let veil = Asset::from_slice(&fixture::veil(2.0, 0.5, BY_ALPHA)).unwrap();
	let mut veiled = Veiled::new(gpu, &Arc::new(veil));
	let mut grain = |anti_aliasing: AntiAliasing| {
		veiled.scene.apply([Op::SetPostProcess(PostProcessConfig {
			hdr: true,
			anti_aliasing,
			..PostProcessConfig::default()
		})]);
		let light = veiled.light(0.0);
		error(&light, &vec![mean(&light); light.len()])
	};

	let alone = grain(AntiAliasing::default());
	let together = grain(AntiAliasing::OverTime);
	assert!(together < alone * 0.2, "from {alone} to {together}");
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
	let second = Camera::new([0.0, 5.0, -14.0], [0.0, 0.0, 0.0]);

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

fn black_sky(gpu: &Gpu) -> wgpu::TextureView {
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
	sky.create_view(&wgpu::TextureViewDescriptor::default())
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

	let mut water = Water::new(&black_sky(gpu));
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
/// Counts what the maps draw, with the sun ahead: a post that shades the picture, and
/// a wood behind the camera that shades nothing in sight.
#[test]
fn a_reflection_draws_no_shadow_of_what_is_far_behind() {
	let Some(gpu) = gpu() else { return };
	let drawn = |wood: bool| {
		let mut scene = Scene::new(gpu, sun(30.0, 0.0), game_shadows());
		scene.camera = Camera::new([0.0, 1.7, 0.0], [0.0, 1.0, -10.0]);
		scene.add_block(Block::new([0.0, -8.0], 0.6, [0.0, 3.0]));

		for step in 0..if wood { 30 } else { 0 } {
			let at = [(step % 6 * 4 - 10) as f32, (step / 6 * 6 + 20) as f32];
			scene.add_block(Block::new(at, 0.6, [0.0, 4.0]));
		}

		let hdr = PostProcessConfig {
			hdr: true,
			..PostProcessConfig::default()
		};
		scene.apply([
			Op::SetPostProcess(hdr),
			Op::SetShadows(scene.shadows),
			scene.camera.op(),
		]);
		let sky = black_sky(gpu);
		let mut water = Water::new(&sky);
		water.set_level(-0.2);
		let texture = scene.renderer.offscreen(WIDTH, HEIGHT).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, WIDTH, HEIGHT);
		scene.renderer.advance(0.0);
		scene
			.renderer
			.render_with_water(&target, &mut water)
			.unwrap();
		scene.renderer.stats().shadow_triangles
	};
	let alone = drawn(false);
	assert!(alone > 0);
	assert_eq!(drawn(true), alone);
}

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
