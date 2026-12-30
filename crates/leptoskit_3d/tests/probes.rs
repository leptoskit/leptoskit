//! Draws a place whose light was baked, and checks what its roof keeps off.
//! Machines with no GPU adapter skip these tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::num::NonZero;
use std::sync::Arc;
use std::sync::LazyLock;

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

fn grey() -> ProceduralMaterial {
	ProceduralMaterial::new()
		.base_color([0.8, 0.8, 0.8, 1.0])
		.roughness(1.0)
}

fn ground() -> Asset {
	Asset::plane(12.0, 12.0, 1, grey())
}

/// A roof of four metres by four, two metres above the ground.
fn roof() -> Asset {
	Asset::box_mesh([4.0, 0.2, 4.0], grey())
}

const ROOF: Vec3 = Vec3::new(0.0, 2.1, 0.0);

/// What the ground and the roof do to the light.
fn probes() -> Arc<LightProbes> {
	static PROBES: LazyLock<Arc<LightProbes>> = LazyLock::new(|| {
		let (ground, roof) = (ground(), roof());
		let standing = |asset, place| Standing {
			asset,
			place: Mat4::from_translation(place),
			moving: &[],
		};
		let settings = ProbeSettings {
			near: [Vec3::new(-1.6, 0.0, -1.6), Vec3::new(1.6, 2.4, 1.6)],
			bricks: 120,
			threads: NonZero::new(4),
		};
		let things = [standing(&ground, Vec3::ZERO), standing(&roof, ROOF)];
		let file = LightProbes::bake(&things, &settings);
		Arc::new(LightProbes::from_bytes(&file).unwrap())
	});
	Arc::clone(&PROBES)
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
		place.add(NodeId(1), ground(), Vec3::ZERO);
		place.add(NodeId(2), roof(), ROOF);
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
		let picture = self.picture(eye, at);
		let middle = (SIZE / 2 * SIZE + SIZE / 2) as usize * 4;
		linear(picture[middle])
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
		(Vec3::new(0.0, 4.0, 0.3), Vec3::new(0.0, 2.2, 0.0)),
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
