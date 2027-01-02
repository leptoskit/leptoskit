//! Draws a place whose light was baked, and checks what its roof keeps off and
//! what its ground sends up.
//! Machines with no GPU adapter skip these tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::num::NonZero;
use std::sync::Arc;
use std::sync::LazyLock;

use leptoskit_3d::glam;
use leptoskit_3d::glam::Mat4;
use leptoskit_3d::glam::Quat;
use leptoskit_3d::glam::Vec3;
use leptoskit_3d::*;
use support::card::gpu;
use support::card::linear;
use support::fixture;

const SIZE: u32 = 96;
const FIGURE: NodeId = NodeId(3);
/// The light that the camera makes a white surface of in the open.
const BRIGHT: f32 = 0.6;

type Color = [f32; 3];

const GREY: Color = [0.8; 3];
/// Dark enough to send nothing on.
const BLACK: Color = [0.0; 3];
const CLAY: Color = [0.6, 0.3, 0.15];

fn matte([red, green, blue]: Color) -> ProceduralMaterial {
	ProceduralMaterial::new()
		.base_color([red, green, blue, 1.0])
		.roughness(1.0)
}

fn ground(color: Color) -> Asset {
	Asset::plane(12.0, 12.0, 1, matte(color))
}

/// A roof of four metres by four, two metres above the ground.
fn roof(color: Color) -> Asset {
	Asset::box_mesh([4.0, 0.2, 4.0], matte(color))
}

const ROOF: Vec3 = Vec3::new(0.0, 2.1, 0.0);

/// What the ground and the roof do to the light of the sky, without what they send
/// on.
fn probes() -> Arc<LightProbes> {
	static PROBES: LazyLock<Arc<LightProbes>> = LazyLock::new(|| bake(BLACK, BLACK));
	Arc::clone(&PROBES)
}

/// The same with ground of clay, which sends light on.
fn probes_over_clay() -> Arc<LightProbes> {
	static PROBES: LazyLock<Arc<LightProbes>> = LazyLock::new(|| bake(CLAY, GREY));
	Arc::clone(&PROBES)
}

fn bake(ground_color: Color, roof_color: Color) -> Arc<LightProbes> {
	let (ground, roof) = (ground(ground_color), roof(roof_color));
	let standing = |asset, place| Standing {
		asset,
		place: Mat4::from_translation(place),
		moving: &[],
	};
	let settings = ProbeSettings {
		near: [Vec3::new(-6.0, 0.0, -6.0), Vec3::new(6.0, 2.4, 6.0)],
		bricks: 120,
		threads: NonZero::new(4),
		..ProbeSettings::default()
	};
	let things = [standing(&ground, Vec3::ZERO), standing(&roof, ROOF)];
	let file = LightProbes::bake(&things, &settings);
	Arc::new(LightProbes::from_bytes(&file).unwrap())
}

/// A little light from everywhere, and much from a sun that is `height` degrees up
/// on the side of +X.
fn sunny(height: f32) -> Sky {
	let (sin, cos) = height.to_radians().sin_cos();
	let sky = even_sky();
	Sky {
		toward_sun: [cos, sin, 0.0],
		sun_illuminance: [sky.sky_illuminance; 3],
		sky_illuminance: sky.sky_illuminance * 0.1,
		..sky
	}
}

/// The same light from everywhere, and none from the sun.
fn even_sky() -> Sky {
	let sky = Sky {
		sun_illuminance: [0.0; 3],
		zenith: [1.0; 3],
		horizon: [1.0; 3],
		cloud: [0.0; 3],
		glow: [0.0; 3],
		ground: [0.0; 3],
		visibility: f32::INFINITY,
		..Sky::default()
	};
	Sky {
		sky_illuminance: BRIGHT * std::f32::consts::PI / sky.pre_exposure(),
		..sky
	}
}

struct Place(Renderer);

impl Place {
	/// The ground and the roof under an even sky.
	fn new(gpu: &Gpu) -> Self {
		Self::with_ground(gpu, GREY)
	}

	fn with_ground(gpu: &Gpu, color: Color) -> Self {
		let mut place = Self(Renderer::new(gpu));
		place.apply([
			Op::SetSky(Some(even_sky())),
			Op::SetLight(Light {
				direction: [0.0, -1.0, 0.0],
				color: [1.0; 3],
				intensity: 0.0,
				ambient: 1.0,
				shadow: 0.0,
				camera_space: false,
			}),
		]);
		place.add(NodeId(1), ground(color), Vec3::ZERO);
		place.add(NodeId(2), roof(GREY), ROOF);
		place
	}

	fn apply(&mut self, ops: impl IntoIterator<Item = Op>) {
		self.0.world_mut().apply(ops);
	}

	fn add(&mut self, node: NodeId, asset: Asset, at: Vec3) {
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
		]);
		self.put(node, at);
		let world = self.0.world_mut();
		world.take_loads();
		world.asset_loaded(id, Ok(Arc::new(asset)));
	}

	fn put(&mut self, node: NodeId, at: Vec3) {
		self.apply([Op::SetTransform {
			node,
			transform: Transform::from_translation(at.x, at.y, at.z),
		}]);
	}

	fn use_probes(&mut self, probes: Option<Arc<LightProbes>>) {
		self.0.world_mut().set_light_probes(probes);
	}

	/// The picture of a camera at `eye` that looks at `at`.
	fn picture(&mut self, eye: Vec3, at: Vec3) -> Vec<u8> {
		let ahead = (at - eye).normalize();
		self.apply([Op::SetCamera {
			transform: Transform {
				translation: eye.to_array(),
				rotation: Quat::from_rotation_arc(Vec3::NEG_Z, ahead).to_array(),
				..Transform::default()
			},
			fov_y: 0.05,
			near: 0.05,
			far: 60.0,
		}]);
		self.0.advance(0.0);
		self.0.render_to_rgba(SIZE, SIZE).unwrap()
	}

	/// The light in the middle of that picture.
	fn light(&mut self, eye: Vec3, at: Vec3) -> f32 {
		self.color(eye, at)[0]
	}

	/// Its red, green, and blue, with what `PbrNeutral` took off all three.
	fn color(&mut self, eye: Vec3, at: Vec3) -> [f32; 3] {
		let picture = self.picture(eye, at);
		let middle = (SIZE / 2 * SIZE + SIZE / 2) as usize * 4;
		let color: [f32; 3] = std::array::from_fn(|channel| linear(picture[middle + channel]));
		let least = color.into_iter().fold(1.0, f32::min);
		let before = if least < 0.04 {
			(least / 6.25).sqrt()
		} else {
			least + 0.04
		};
		color.map(|channel| channel + before - least)
	}
}

#[test]
fn a_roof_keeps_the_sky_from_what_is_under_it() {
	let Some(gpu) = gpu() else { return };
	let mut place = Place::new(gpu);
	// The ground under the middle of the roof, close to its edge, and far off,
	// then the roof's top.
	let views = [
		(Vec3::new(0.0, 1.5, 0.3), Vec3::ZERO),
		(Vec3::new(1.5, 1.5, 0.3), Vec3::new(1.5, 0.0, 0.0)),
		(Vec3::new(5.0, 1.5, 0.3), Vec3::new(5.0, 0.0, 0.0)),
		ON_TOP,
	];
	let without = views.map(|(eye, at)| place.light(eye, at));
	place.use_probes(Some(probes()));
	let with = views.map(|(eye, at)| place.light(eye, at));
	let [middle, near_edge, open, on_top] = std::array::from_fn(|view| with[view] / without[view]);

	// Of a square of four metres at a height of two, the middle sees less of the
	// sky than the edge.
	assert!((0.4..0.55).contains(&middle), "{middle}");
	assert!((middle + 0.05..0.75).contains(&near_edge), "{near_edge}");
	assert!(open > 0.93 && on_top > 0.93, "{open} and {on_top}");
}

#[test]
fn a_scene_draws_as_before_where_probes_say_nothing() {
	let Some(gpu) = gpu() else { return };
	let mut place = Place::new(gpu);
	let views = [
		(Vec3::new(0.3, 1.5, 0.3), Vec3::ZERO),
		(Vec3::new(5.0, 3.0, 5.0), ROOF),
	];
	let both = |place: &mut Place| views.map(|(eye, at)| place.picture(eye, at));
	let before = both(&mut place);
	place.use_probes(Some(probes()));
	assert_ne!(both(&mut place), before);
	place.use_probes(None);
	assert_eq!(both(&mut place), before);

	// They only say what is left of a sky.
	place.apply([Op::SetSky(None)]);
	let before = both(&mut place);
	place.use_probes(Some(probes()));
	assert_eq!(both(&mut place), before);
}

/// People take their light from the probes around them.
#[test]
fn somebody_who_walks_under_a_roof_gets_darker_without_steps() {
	let Some(gpu) = gpu() else { return };
	let mut place = Place::new(gpu);
	place.add(
		FIGURE,
		Asset::from_slice(&fixture::rig()).unwrap(),
		Vec3::ZERO,
	);
	place.use_probes(Some(probes()));

	// Their chest, from the side.
	let mut lights = (0..=100).map(|step| {
		let x = 5.0 - step as f32 * 0.05;
		place.put(FIGURE, Vec3::new(x, 0.0, 0.0));
		place.light(Vec3::new(x, 1.0, 1.4), Vec3::new(x, 1.0, 0.0))
	});
	let first = lights.next().unwrap();
	let mut last = first;

	for light in lights {
		assert!(
			(light - last).abs() < 0.04 * first,
			"from {last} to {light}"
		);
		last = light;
	}

	assert!(last < first * 0.75, "from {first} to {last}");
}

/// Where the camera looks up at the middle of the roof from below, down at ground
/// in the open, and down at the roof.
const UP: (Vec3, Vec3) = (Vec3::new(0.0, 0.5, 0.2), Vec3::new(0.0, 2.0, 0.0));
const DOWN: (Vec3, Vec3) = (Vec3::new(5.0, 1.5, 0.3), Vec3::new(5.0, 0.0, 0.0));
const ON_TOP: (Vec3, Vec3) = (Vec3::new(0.0, 4.0, 0.3), Vec3::new(0.0, 2.2, 0.0));

/// The sun's height, and how bright the middle of the roof is from below, next to
/// the ground in the open: red, green, and blue. Followed with 400 000 rays each,
/// through up to 12 surfaces.
const UNDER_ROOF: [(f32, [f32; 3]); 3] = [
	(70.0, [0.393, 0.360, 0.344]),
	(50.0, [0.495, 0.458, 0.440]),
	(35.0, [0.656, 0.611, 0.591]),
];

#[test]
fn sunlit_ground_lights_a_roof_from_below_in_its_own_colour() {
	let Some(gpu) = gpu() else { return };
	let mut place = Place::with_ground(gpu, CLAY);
	place.use_probes(Some(probes_over_clay()));

	for (height, right) in UNDER_ROOF {
		place.apply([Op::SetSky(Some(sunny(height)))]);
		let under = place.color(UP.0, UP.1);
		let ground = place.color(DOWN.0, DOWN.1);
		let [top, ..] = place.color(ON_TOP.0, ON_TOP.1);

		for (channel, right) in right.into_iter().enumerate() {
			// The roof's top is white, in the sun, and only 20 cm away. A little of its
			// light gets through.
			let more = under[channel] - right * ground[channel];
			assert!(
				(-0.02..0.08).contains(&(more / top)),
				"{under:?} above {ground:?} and below {top} at {height} degrees"
			);
		}
	}
}

/// While the sun moves on, the probes follow bit by bit, and get there.
#[test]
fn light_from_below_follows_the_sun() {
	let Some(gpu) = gpu() else { return };
	let mut place = Place::with_ground(gpu, CLAY);
	place.use_probes(Some(probes_over_clay()));
	place.apply([Op::SetSky(Some(sunny(40.0)))]);
	let first = place.light(UP.0, UP.1);
	let mut last = first;

	for step in 1..=60 {
		place.apply([Op::SetSky(Some(sunny(40.0 - step as f32 * 0.5)))]);
		let light = place.light(UP.0, UP.1);
		assert!((light - last).abs() < first * 0.08, "{last} to {light}");
		last = light;
	}

	assert!(last < first * 0.6, "{first} to {last}");

	for _ in 0..4 {
		place.picture(UP.0, UP.1);
	}

	let followed = place.picture(UP.0, UP.1);
	// A sudden change is there at once.
	place.apply([Op::SetSky(Some(sunny(80.0)))]);
	assert_ne!(place.picture(UP.0, UP.1), followed);
	place.apply([Op::SetSky(Some(sunny(10.0)))]);
	assert_eq!(place.picture(UP.0, UP.1), followed);
}

/// A scene can have a sun and no sky at all, as on a moon. The light from below
/// is then millions of times brighter than the sky's, which half floats can't
/// hold.
#[test]
fn ground_lights_a_roof_without_any_sky() {
	let Some(gpu) = gpu() else { return };
	let mut place = Place::with_ground(gpu, CLAY);
	place.use_probes(Some(probes_over_clay()));
	let [with, without] = [1.0, 0.0].map(|times| {
		let sky = sunny(50.0);
		place.apply([Op::SetSky(Some(Sky {
			sky_illuminance: sky.sky_illuminance * times,
			..sky
		}))]);
		[place.light(UP.0, UP.1), place.light(DOWN.0, DOWN.1)]
	});
	assert!(
		without[0] > with[0] * 0.8 && without[1] > with[1] * 0.8,
		"{without:?} without a sky, and {with:?} with it"
	);
}

/// Haze that takes two thirds of what is four metres off.
fn hazy() -> Sky {
	Sky {
		visibility: 14.0,
		..even_sky()
	}
}

/// Where the camera looks along the ground through four metres of haze at a black
/// wall: under the middle of the roof, by its edge, and in the open.
const THROUGH_HAZE: [(Vec3, Vec3); 3] = [
	(Vec3::new(-2.0, 1.0, 0.0), Vec3::new(2.0, 1.0, 0.0)),
	(Vec3::new(-2.0, 1.0, 1.8), Vec3::new(2.0, 1.0, 1.8)),
	(Vec3::new(-2.0, 1.0, 5.5), Vec3::new(2.0, 1.0, 5.5)),
];

impl Place {
	/// The place in haze, with a black wall that ends the views of `THROUGH_HAZE`.
	fn in_haze(gpu: &Gpu) -> Self {
		let mut place = Self::new(gpu);
		let wall = Asset::box_mesh([0.1, 2.0, 12.0], matte(BLACK));
		place.add(NodeId(4), wall, Vec3::new(2.05, 1.0, 0.0));
		place.apply([Op::SetSky(Some(hazy()))]);
		place
	}

	/// The pictures of cameras that look along `looks`, in one.
	fn side_by_side(&mut self, looks: &[(Vec3, Vec3)]) -> Vec<u8> {
		let side = SIZE as f32;
		let views: Vec<_> = looks
			.iter()
			.enumerate()
			.map(|(index, &(eye, at))| ViewParams {
				view: glam::camera::rh::view::look_at_mat4(eye, at, Vec3::Y),
				projection: glam::camera::rh::proj::directx::perspective(0.05, 1.0, 0.05, 60.0),
				viewport: [index as f32 * side, 0.0, side, side],
			})
			.collect();
		let width = SIZE * looks.len() as u32;
		let texture = self.0.offscreen(width, SIZE).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget {
			views: &views,
			..RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, width, SIZE)
		};
		self.0.advance(0.0);
		self.0.render(&target).unwrap();
		self.0.read_back(&texture).unwrap()
	}
}

#[test]
fn haze_under_a_roof_gets_as_little_light_as_the_ground() {
	let Some(gpu) = gpu() else { return };
	let mut place = Place::in_haze(gpu);
	let without = THROUGH_HAZE.map(|(eye, at)| place.light(eye, at));
	place.use_probes(Some(probes()));
	let with = THROUGH_HAZE.map(|(eye, at)| place.light(eye, at));
	let [middle, near_edge, open] = std::array::from_fn(|view| with[view] / without[view]);

	assert!((0.3..0.6).contains(&middle), "{middle}");
	assert!((middle + 0.05..0.85).contains(&near_edge), "{near_edge}");
	assert!((0.93..1.01).contains(&open), "{open}");
}

/// Two eyes, or two players on one screen, look through air of their own.
#[test]
fn haze_has_its_own_light_in_each_view() {
	let Some(gpu) = gpu() else { return };
	let mut place = Place::in_haze(gpu);
	place.use_probes(Some(probes()));
	let [shaded, _, open] = THROUGH_HAZE;
	let alone = [shaded, open].map(|look| place.side_by_side(&[look]));
	let both = place.side_by_side(&[shaded, open]);
	assert_ne!(alone[0], alone[1]);

	for (pixel, color) in both.chunks(4).enumerate() {
		let (across, down) = (pixel % (SIZE as usize * 2), pixel / (SIZE as usize * 2));
		let (view, across) = (across / SIZE as usize, across % SIZE as usize);
		let start = (down * SIZE as usize + across) * 4;
		let wanted = &alone[view][start..start + 4];
		assert!(
			color
				.iter()
				.zip(wanted)
				.all(|(one, other)| one.abs_diff(*other) <= 1),
			"{color:?} is not {wanted:?} at {across}, {down} of view {view}"
		);
	}
}
