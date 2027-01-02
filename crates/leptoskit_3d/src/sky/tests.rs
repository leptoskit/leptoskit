//! Checks the sky against Blender's, the GPU's sky against this one, and the
//! picture against the light the sky says it gives.

use std::f32::consts::PI;
use std::sync::Arc;
use std::sync::OnceLock;

use glam::Quat;

use super::*;
use crate::environment::tests::evaluate;
use crate::water::Optics;
use crate::water::Quality;
use crate::water::Water;
use crate::*;

/// The Landing's sun, 5 degrees up.
const TOWARD_SUN: [f32; 3] = [0.147_246_95, 0.087_155_74, -0.985_252_4];
/// How bright the Landing's Blender scene makes its sky.
const LANDING_STRENGTH: f32 = 1.94;

/// The linear colour of an sRGB hex code, as the Blender scenes write theirs.
fn linear(hex: u32) -> [f32; 3] {
	[16, 8, 0].map(|shift| {
		let value = ((hex >> shift) & 0xFF) as f32 / 255.0;

		if value <= 0.040_45 {
			value / 12.92
		} else {
			((value + 0.055) / 1.055).powf(2.4)
		}
	})
}

fn blenders(zenith: u32, horizon: u32, cloud: u32, sky_illuminance: f32) -> Sky {
	Sky {
		toward_sun: TOWARD_SUN,
		sky_illuminance,
		zenith: linear(zenith),
		horizon: linear(horizon),
		cloud: linear(cloud),
		..Sky::default()
	}
}

fn noon() -> Sky {
	blenders(0x5E_93C4, 0xDC_E3DE, 0xF2_F3EE, 20_000.0)
}

fn afternoon() -> Sky {
	blenders(0x61_90BC, 0xEF_E2C2, 0xF6_EBD6, 20_000.0)
}

fn gold() -> Sky {
	blenders(0x6C_86AE, 0xFF_CF8A, 0xF4_C79C, 6_000.0)
}

fn landing() -> Sky {
	Sky {
		sun_illuminance: [25_064.0, 16_342.0, 6_567.0],
		sky_illuminance: 4_122.0,
		zenith_height: 0.192,
		glow: [1.0, 0.49, 0.063],
		sun_radius: 0.004_19,
		..gold()
	}
}

/// The most that any channel of `ours` is away from `theirs`, as a share of it.
fn apart(ours: Vec3, theirs: Vec3) -> f32 {
	((ours - theirs) / theirs).abs().max_element()
}

#[test]
fn the_colours_are_the_ones_blender_draws() {
	for (name, sky, strength, blender) in [
		("noon", noon(), 1.0, NOON),
		("afternoon", afternoon(), 1.0, AFTERNOON),
		("gold", gold(), 1.0, GOLD),
		("landing", landing(), LANDING_STRENGTH, LANDING),
	] {
		let sky = SkyUniform::new(&sky);
		let near_sun = LANDING_NEAR_SUN.iter().filter(|_| name == "landing");

		for (direction, theirs) in DIRECTIONS
			.iter()
			.zip(&blender)
			.chain(near_sun.map(|(d, c)| (d, c)))
		{
			let direction = Vec3::from(*direction);
			let ours = sky.color(direction, clouds::cover(direction)) * strength;
			let apart = apart(ours, Vec3::from(*theirs));
			assert!(
				apart < 0.02,
				"{name}, {direction}: {ours} is not {theirs:?}"
			);
		}
	}
}

#[test]
fn a_sky_gives_level_ground_the_light_asked_for() {
	for sky in [noon(), gold(), landing()] {
		let light = SkyLight::new(&sky.sanitized());
		let up = evaluate(&light.irradiance, Vec3::Y) * light.strength / light.pre_exposure;
		let lux = PI * up.dot(LUMINANCE);
		assert!(
			(lux / sky.sky_illuminance - 1.0).abs() < 0.05,
			"{lux} lux is not {}",
			sky.sky_illuminance
		);
	}
}

/// `look.json` has the light that Blender's whole sky gives level ground.
#[test]
fn the_landings_shade_has_blenders_colour() {
	let sky = SkyUniform::new(&landing());
	let level: Vec3 = Clouds::get()
		.patches
		.iter()
		.map(|patch| {
			sky.color(patch.direction, patch.cover) * patch.direction.y * patch.solid_angle
		})
		.sum();
	let theirs = Vec3::new(1.834_6, 1.860_6, 2.469_9);
	let ours = level * LANDING_STRENGTH;
	assert!(apart(ours, theirs) < 0.01, "{ours} is not {theirs}");
}

/// Nothing the bounds allow divides by nothing, or leaves what a float holds.
#[test]
fn the_most_extreme_skies_are_finite() {
	for (light, colors, ev100) in [
		(MAX_ILLUMINANCE, 0.0, EV100_RANGE.0),
		(MAX_ILLUMINANCE, MAX_SKY_COLOR, EV100_RANGE.0),
		(0.0, 0.0, EV100_RANGE.1),
		(0.0, MAX_SKY_COLOR, EV100_RANGE.1),
	] {
		let sky = Sky {
			sun_illuminance: [light; 3],
			sky_illuminance: light,
			zenith: [colors; 3],
			horizon: [colors; 3],
			cloud: [colors; 3],
			glow: [colors; 3],
			blend: 1.0,
			ev100,
			..Sky::default()
		};
		let light = SkyLight::new(&sky.sanitized());
		let map = bytemuck::cast_ref::<SkyUniform, [f32; 24]>(&light.map);
		let shade = light.irradiance.as_flattened().iter();
		assert!(
			map.iter().chain(shade).all(|value| value.is_finite()),
			"{light:?}"
		);
		assert!((light.strength * light.per_nit()).is_finite(), "{light:?}");
	}
}

#[test]
fn a_blend_of_zero_is_even() {
	assert_eq!(held_back(0.3, 1.0), 0.3);
	// Ten times as bright, and held back in full: half of each is half the light.
	assert!((held_back(0.5, 10.0) * 10.0 - (1.0 - held_back(0.5, 10.0))).abs() < 1.0e-6);
}

/// One device for these tests, or `None` where there is no GPU.
fn gpu() -> Option<&'static Gpu> {
	static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
	GPU.get_or_init(|| match Gpu::headless() {
		Ok(gpu) => Some(gpu),
		Err(error) if error.is_unavailable() => {
			eprintln!("skipping: {error}");
			None
		}

		Err(error) => panic!("{error}"),
	})
	.as_ref()
}

/// The camera's picture is this many pixels each way.
const PIXELS: u32 = 64;
/// The pixel in the middle of it.
const MIDDLE: usize = (PIXELS * PIXELS / 2 + PIXELS / 2) as usize;
/// How wide the camera sees.
const FOV: f32 = 0.6;

/// A camera at the origin of a scene under `sky`, that looks along `ahead`.
struct Scene {
	renderer: Renderer,
	turn: Quat,
	fov: f32,
	models: u32,
}

impl Scene {
	fn new(gpu: &Gpu, sky: Option<Sky>, ahead: Vec3, fov: f32) -> Self {
		let turn = Quat::from_rotation_arc(Vec3::NEG_Z, ahead.normalize());
		let mut renderer = Renderer::new(gpu);
		renderer.world_mut().apply([
			Op::SetCamera {
				transform: Transform {
					rotation: turn.to_array(),
					..Transform::IDENTITY
				},
				fov_y: fov,
				near: 0.1,
				far: 2_000.0,
			},
			Op::SetLight(Light {
				shadow: 0.0,
				..Light::default()
			}),
			Op::SetSky(sky),
			// This curve can be undone exactly: `x / (1 + x)`.
			Op::SetPostProcess(PostProcessConfig {
				hdr: true,
				tonemap: ToneMapper::Reinhard,
				..PostProcessConfig::default()
			}),
		]);

		Self {
			renderer,
			turn,
			fov,
			models: 0,
		}
	}

	/// Adds a card of `material` at `at` that faces `normal`.
	fn card(&mut self, at: Vec3, normal: Vec3, size: f32, material: ProceduralMaterial) {
		self.models += 1;
		let (asset, node) = (AssetId(self.models), NodeId(self.models));
		let world = self.renderer.world_mut();
		world.apply([Op::LoadAsset {
			asset,
			path: format!("{}.glb", self.models),
		}]);
		let _ = world.take_loads();
		world.asset_loaded(asset, Ok(Arc::new(Asset::plane(size, size, 1, material))));
		world.apply([
			Op::Spawn {
				node,
				asset: Some(asset),
				parent: None,
			},
			Op::SetTransform {
				node,
				transform: Transform {
					translation: at.to_array(),
					rotation: Quat::from_rotation_arc(Vec3::Y, normal.normalize()).to_array(),
					..Transform::IDENTITY
				},
			},
		]);
	}

	fn draw(&mut self) -> Vec<u8> {
		self.renderer.advance(0.0);
		self.renderer.render_to_rgba(PIXELS, PIXELS).unwrap()
	}

	/// As [`Self::draw`], with `water` over the scene.
	fn draw_with(&mut self, water: &mut Water) -> Vec<u8> {
		let texture = self.renderer.offscreen(PIXELS, PIXELS).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, texture.format(), PIXELS, PIXELS);
		self.renderer.render_with_water(&target, water).unwrap();
		self.renderer.read_back(&texture).unwrap()
	}

	/// The light in the picture, before its curve, with where each pixel looks.
	fn light(&mut self) -> Vec<(Vec3, Vec3)> {
		let picture = self.draw();
		self.light_in(&picture)
	}

	fn light_in(&self, picture: &[u8]) -> Vec<(Vec3, Vec3)> {
		let half = (self.fov * 0.5).tan();
		let along = |pixel: usize| ((pixel as f32 + 0.5) / PIXELS as f32 * 2.0 - 1.0) * half;
		picture
			.as_chunks::<4>()
			.0
			.iter()
			.enumerate()
			.map(|(index, [red, green, blue, _])| {
				let (x, y) = (index % PIXELS as usize, index / PIXELS as usize);
				let ray = self.turn * Vec3::new(along(x), -along(y), -1.0).normalize();
				let light = [red, green, blue].map(|value| {
					let value = f32::from(*value) / 255.0;
					let curved = if value <= 0.040_45 {
						value / 12.92
					} else {
						((value + 0.055) / 1.055).powf(2.4)
					};
					curved / (1.0 - curved).max(1.0e-3)
				});
				(ray, light.into())
			})
			.collect()
	}

	/// The light in the middle of the picture.
	fn middle(&mut self) -> Vec3 {
		self.light()[MIDDLE].1
	}
}

fn matte() -> ProceduralMaterial {
	ProceduralMaterial::new()
		.base_color([1.0; 4])
		.roughness(1.0)
		.specular(0.0, [1.0; 3])
}

fn mean(light: impl IntoIterator<Item = Vec3>) -> Vec3 {
	let (sum, count) = light
		.into_iter()
		.fold((Vec3::ZERO, 0.0), |(sum, count), light| {
			(sum + light, count + 1.0)
		});
	sum / count
}

#[test]
fn the_gpu_draws_the_same_sky() {
	let Some(gpu) = gpu() else { return };

	for (name, sky) in [
		(
			"noon",
			Sky {
				ev100: 13.0,
				..noon()
			},
		),
		(
			"blended",
			Sky {
				ev100: 13.0,
				blend: 0.55,
				horizon: [1.2, 1.6, 1.3],
				cloud: [2.4, 2.6, 2.1],
				..noon()
			},
		),
		(
			"landing",
			Sky {
				ev100: 11.5,
				sun_radius: 0.0,
				..landing()
			},
		),
	] {
		let light = SkyLight::new(&sky.sanitized());
		let (mut off, mut worst) = (Vec::new(), (0.0, Vec3::ZERO));

		for ahead in [
			Vec3::new(0.3, 0.45, -1.0),
			Vec3::new(-1.0, 0.7, 0.2),
			Vec3::new(0.5, 1.2, 1.0),
		] {
			let mut scene = Scene::new(gpu, Some(sky), ahead, FOV);
			scene
				.renderer
				.world_mut()
				.apply([Op::SetBackdrop(Backdrop::Sky)]);

			for (direction, drawn) in scene.light() {
				let expected = light.drawn().color(direction, clouds::cover(direction));
				let apart = apart(drawn, expected);
				off.push(apart);

				if apart > worst.0 {
					worst = (apart, direction);
				}
			}
		}

		off.sort_by(f32::total_cmp);
		let (middle, most) = (off[off.len() / 2], off[off.len() * 99 / 100]);
		println!("{name}: middle {middle:.4}, 99% {most:.4}, worst {worst:?}");
		// The picture has eight bits, which are up to 1.3% apart here.
		assert!(middle < 0.013 && most < 0.04, "{name}: {middle}, {most}");
	}
}

/// `lux` on a matte white card, exposed.
fn on_a_card(lux: Vec3, sky: &Sky) -> Vec3 {
	lux * sky.pre_exposure() / PI
}

#[test]
fn a_card_gets_the_light_of_the_sun_and_of_the_sky() {
	let Some(gpu) = gpu() else { return };
	let toward = Vec3::from(landing().toward_sun);

	// Only the sun, on a card that faces it.
	let sky = Sky {
		sky_illuminance: 0.0,
		visibility: f32::INFINITY,
		ev100: 12.5,
		..landing()
	};
	let mut scene = Scene::new(gpu, Some(sky), -toward, FOV);
	scene.card(-toward * 3.0, toward, 9.0, matte());
	let expected = on_a_card(sky.sun_illuminance.into(), &sky);
	let seen = scene.middle();
	assert!(
		apart(seen, expected) < 0.03,
		"the sun: {seen} is not {expected}"
	);

	// Only the sky, on level ground.
	let sky = Sky {
		sun_illuminance: [0.0; 3],
		visibility: f32::INFINITY,
		ev100: 11.0,
		..landing()
	};
	let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Y, FOV);
	scene.card(Vec3::NEG_Y * 3.0, Vec3::Y, 9.0, matte());
	let expected = on_a_card(Vec3::splat(sky.sky_illuminance), &sky).dot(LUMINANCE);
	let seen = scene.middle().dot(LUMINANCE);
	assert!(
		(seen / expected - 1.0).abs() < 0.05,
		"the sky: {seen} is not {expected}"
	);
}

fn water_under_black(gpu: &Gpu) -> Water {
	let nothing = gpu.device().create_texture(&wgpu::TextureDescriptor {
		label: Some("a black sky for the water to reflect"),
		size: wgpu::Extent3d::default(),
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: wgpu::TextureFormat::Rgba16Float,
		usage: wgpu::TextureUsages::TEXTURE_BINDING,
		view_formats: &[],
	});
	Water::new(&nothing.create_view(&wgpu::TextureViewDescriptor::default()))
}

#[test]
fn water_is_lit_by_the_skys_sun() {
	let Some(gpu) = gpu() else { return };
	let sky = Sky {
		sky_illuminance: 0.0,
		visibility: f32::INFINITY,
		..noon()
	};
	let scatter = 0.5;
	let mut water = water_under_black(gpu)
		.quality(Quality::Plain)
		.optics(Optics {
			scatter: Vec3::splat(scatter),
			..Optics::TIDAL_CREEK
		});
	water.set_level(-1.0);

	let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Y, FOV);
	let picture = scene.draw_with(&mut water);
	let seen = scene.light_in(&picture)[MIDDLE].1;
	let sine = Vec3::from(sky.toward_sun).normalize().y;
	let expected = on_a_card(sky.sun_illuminance.into(), &sky) * sine * scatter;
	// Looking straight down, 2% of the light is a reflection.
	assert!(
		apart(seen, expected * 0.98) < 0.03,
		"{seen} is not {expected}"
	);
}

#[test]
fn water_sees_the_clouds_even_when_the_backdrop_is_hidden() {
	let Some(gpu) = gpu() else { return };
	let sky = without_sun_and_haze(gold()).sanitized();
	let mut water = water_under_black(gpu)
		.quality(Quality::Plain)
		.optics(Optics {
			scatter: Vec3::ZERO,
			grazing_tint: Vec3::ONE,
			sky_tint: Vec3::ONE,
			..Optics::TIDAL_CREEK
		});
	water.set_level(-1.0);
	let ahead = Vec3::new(0.37, -0.12, -0.92).normalize();
	let mut scene = Scene::new(gpu, Some(sky), ahead, 0.05);
	let picture = scene.draw_with(&mut water);
	let (ray, seen) = scene.light_in(&picture)[MIDDLE];
	let reflected = ray.reflect(Vec3::Y);
	let fresnel = 0.02037 + 0.97963 * (1.0 + ray.y).powi(5);
	let expected = SkyLight::new(&sky).drawn().all_around(reflected) * fresnel;
	assert!(apart(seen, expected) < 0.05, "{seen} is not {expected}");

	scene.renderer.world_mut().apply([Op::SetSky(None)]);
	let dark = scene.draw_with(&mut water);
	assert_eq!(scene.light_in(&dark)[MIDDLE].1, Vec3::ZERO);
	scene.renderer.world_mut().apply([Op::SetSky(Some(sky))]);
	assert_eq!(scene.draw_with(&mut water), picture);
}

#[test]
fn water_sees_the_skys_irradiance_and_the_air_above_it() {
	let Some(gpu) = gpu() else { return };
	let mut sky = without_sun_and_haze(noon()).sanitized();
	let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Y, FOV);
	scene
		.renderer
		.world_mut()
		.apply([Op::SetBackdrop(Backdrop::Sky)]);
	let light = SkyLight::new(&sky);
	let incident = evaluate(&light.irradiance, Vec3::Y) * light.strength;
	for quality in [Quality::Plain, Quality::Full] {
		if quality == Quality::Full && !gpu.capabilities().supports_compute {
			continue;
		}
		let mut water = water_under_black(gpu).quality(quality).optics(Optics {
			scatter: Vec3::splat(0.5),
			sky_tint: Vec3::ZERO,
			..Optics::TIDAL_CREEK
		});
		water.set_level(-100.0);
		let enter = if quality == Quality::Plain {
			1.0
		} else {
			0.934
		};
		let expected = incident * (0.5 * enter * 0.97963);
		for (visibility, air) in [(f32::INFINITY, 0.0), (100.0, 0.98)] {
			sky.visibility = visibility;
			sky.haze_light = 1.0;
			scene.renderer.world_mut().apply([Op::SetSky(Some(sky))]);
			let picture = scene.draw_with(&mut water);
			let (ray, seen) = scene.light_in(&picture)[MIDDLE];
			let horizon = light.drawn().color(ray, Clouds::get().near_horizon);
			let hazed = expected.lerp(horizon, air);
			assert!(
				apart(seen, hazed) < 0.05,
				"{quality:?} at {visibility}: {seen} is not {hazed}"
			);
		}
	}
}

#[test]
fn shadows_fall_away_from_the_skys_sun() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().is_modern() {
		return;
	}

	let toward = Vec3::new(1.0, 1.0, 0.0).normalize();
	let sky = Sky {
		toward_sun: toward.to_array(),
		sky_illuminance: 0.0,
		visibility: f32::INFINITY,
		..noon()
	};
	// In the first frame, on ground straight below the camera, which does not see
	// what is in the way.
	let ground = |shaded: bool| {
		let below = Vec3::NEG_Y * 3.0;
		let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Y, FOV);
		scene
			.renderer
			.world_mut()
			.apply([Op::SetShadows(ShadowConfig {
				enabled: true,
				..ShadowConfig::default()
			})]);
		scene.card(below, Vec3::Y, 9.0, matte());

		if shaded {
			scene.card(below + toward * 3.0, toward, 1.0, matte());
		}

		scene.middle().dot(LUMINANCE)
	};
	let (lit, shaded) = (ground(false), ground(true));
	assert!(lit > 0.1, "{lit} is dark");
	assert!(shaded < lit * 0.02, "{shaded} is not in the shade of {lit}");
}

#[test]
fn lamps_and_glowing_things_are_exposed_with_the_sky() {
	let Some(gpu) = gpu() else { return };
	// Night: no sun and no sky.
	let sky = Sky {
		sun_illuminance: [0.0; 3],
		sky_illuminance: 0.0,
		visibility: f32::INFINITY,
		ev100: 5.0,
		..gold()
	};
	let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Y, FOV);
	scene.card(Vec3::NEG_Y * 2.0, Vec3::Y, 9.0, matte());
	// 800 candelas, 2 m above the card: 200 lux.
	scene
		.renderer
		.world_mut()
		.apply([Op::SetPunctualLights(vec![PunctualLight::point(
			[0.0, 0.0, 0.0],
			[1.0; 3],
			800.0,
			1_000.0,
		)])]);
	let (seen, expected) = (scene.middle(), on_a_card(Vec3::splat(200.0), &sky));
	assert!(
		apart(seen, expected) < 0.05,
		"the lamp: {seen} is not {expected}"
	);

	let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Y, FOV);
	let glowing = matte()
		.base_color([0.0, 0.0, 0.0, 1.0])
		.emissive([1.0, 0.5, 0.25], 40.0);
	scene.card(Vec3::NEG_Y * 2.0, Vec3::Y, 9.0, glowing);
	let (seen, expected) = (
		scene.middle(),
		Vec3::new(40.0, 20.0, 10.0) * sky.pre_exposure(),
	);
	assert!(
		apart(seen, expected) < 0.04,
		"the glow: {seen} is not {expected}"
	);
}

#[test]
fn haze_takes_98_percent_at_the_visibility() {
	let Some(gpu) = gpu() else { return };
	let sky = Sky {
		visibility: 100.0,
		ev100: 13.0,
		..noon()
	};
	let light = SkyLight::new(&sky.sanitized());
	let behind = light.drawn().color(Vec3::NEG_Z, Clouds::get().near_horizon);
	let black = matte().base_color([0.0, 0.0, 0.0, 1.0]).unlit(true);

	for (distance, hidden) in [(100.0, 0.98), (50.0, 0.858_6), (10.0, 0.323_8)] {
		let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Z, 0.1);
		scene.card(Vec3::NEG_Z * distance, Vec3::Z, distance, black.clone());
		let (seen, expected) = (scene.middle(), behind * hidden);
		assert!(
			apart(seen, expected) < 0.03,
			"{distance} m: {seen} is not {expected}"
		);
	}
}

/// The air is clear up to the start. From there on the haze takes what it would
/// from the viewer on.
#[test]
fn haze_starts_where_it_is_told_to() {
	let Some(gpu) = gpu() else { return };
	let sky = Sky {
		visibility: 100.0,
		haze_start: 40.0,
		ev100: 13.0,
		..noon()
	};
	let light = SkyLight::new(&sky.sanitized());
	let behind = light.drawn().color(Vec3::NEG_Z, Clouds::get().near_horizon);
	let black = matte().base_color([0.0, 0.0, 0.0, 1.0]).unlit(true);
	let seen_at = |distance: f32| {
		let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Z, 0.1);
		scene.card(Vec3::NEG_Z * distance, Vec3::Z, distance, black.clone());
		scene.middle()
	};

	for distance in [1.0, 20.0, 39.9] {
		assert_eq!(seen_at(distance), Vec3::ZERO, "{distance} m");
	}

	for (distance, hidden) in [(140.0, 0.98), (90.0, 0.858_6), (50.0, 0.323_8)] {
		let (seen, expected) = (seen_at(distance), behind * hidden);
		assert!(
			apart(seen, expected) < 0.03,
			"{distance} m: {seen} is not {expected}"
		);
	}
}

/// What is far away fades into the glow beside the sun. The air close by has
/// next to none of it, and as much of the sky's light as it is given.
#[test]
fn nearby_haze_is_in_the_shade() {
	let Some(gpu) = gpu() else { return };
	let sky = Sky {
		visibility: 100.0,
		haze_light: 0.5,
		ev100: 13.0,
		..landing()
	}
	.sanitized();
	let toward = Vec3::from(sky.toward_sun);
	let ahead = (toward + Vec3::X * 0.05).normalize();
	let cover = Clouds::get().near_horizon;
	let color = |sky: Sky| SkyLight::new(&sky).drawn().color(ahead, cover);
	let glow = color(sky)
		- color(Sky {
			glow: [0.0; 3],
			..sky
		});
	let black = matte().base_color([0.0, 0.0, 0.0, 1.0]).unlit(true);

	for (distance, air) in [(200.0, 0.999_6), (10.0, 0.323_8)] {
		let mut scene = Scene::new(gpu, Some(sky), ahead, 0.05);
		scene.card(ahead * distance, -ahead, distance, black.clone());
		let light = sky.haze_light + (1.0 - sky.haze_light) * air;
		let expected = (color(sky) - glow * (1.0 - air)) * light * air;
		let seen = scene.middle();
		assert!(
			apart(seen, expected) < 0.05,
			"{distance} m: {seen} is not {expected}"
		);
	}
}

/// A scene of one mirror that lies on the ground, seen along `ahead`.
fn mirror(gpu: &Gpu, sky: Sky, ahead: Vec3) -> Scene {
	let material = ProceduralMaterial::new()
		.base_color([1.0; 4])
		.metallic(1.0)
		.roughness(0.0);
	let mut scene = Scene::new(gpu, Some(sky), ahead, 0.2);
	scene.card(ahead.normalize() * 3.0, Vec3::Y, 9.0, material);
	scene
}

/// The mean light in `scene`'s mirror, and what `sky` has above it.
fn mirrored(scene: &mut Scene, sky: &Sky) -> (Vec3, Vec3) {
	let light = SkyLight::new(&sky.sanitized());
	let seen = scene.light();
	let above = seen.iter().map(|(direction, _)| {
		let up = *direction * Vec3::new(1.0, -1.0, 1.0);
		light.drawn().color(up, clouds::cover(up))
	});
	(mean(seen.iter().map(|(_, light)| *light)), mean(above))
}

/// A sky with nothing in it that a mirror shows and the test's sum leaves out.
fn without_sun_and_haze(sky: Sky) -> Sky {
	Sky {
		sun_illuminance: [0.0; 3],
		visibility: f32::INFINITY,
		ev100: 13.0,
		..sky
	}
}

#[test]
fn a_mirror_shows_the_sky_above_it() {
	let Some(gpu) = gpu() else { return };
	// As WebGL2 has it, where no compute shader can fill the map.
	let by_cpu = Gpu::headless().unwrap();
	let shared = SkyShared::new(by_cpu.device(), by_cpu.queue(), false);
	assert!(by_cpu.shared().sky.set(shared).is_ok());

	for gpu in [gpu, &by_cpu] {
		for ahead in [Vec3::new(0.0, -0.8, -1.0), Vec3::new(1.0, -0.4, 0.5)] {
			let sky = without_sun_and_haze(noon());
			let (seen, expected) = mirrored(&mut mirror(gpu, sky, ahead), &sky);
			assert!(
				apart(seen, expected) < 0.05,
				"{ahead}: {seen} is not {expected}"
			);
		}
	}

	// The CPU takes milliseconds for a map, so it follows a new sky every 30
	// frames.
	let (before, after) = (without_sun_and_haze(noon()), without_sun_and_haze(gold()));
	let mut scene = mirror(&by_cpu, before, Vec3::new(0.0, -0.8, -1.0));
	scene.draw();
	scene.renderer.world_mut().apply([Op::SetSky(Some(after))]);
	let (early, expected) = mirrored(&mut scene, &after);
	assert!(apart(early, expected) > 0.1, "{early} is {expected}");

	for _ in 0..30 {
		scene.draw();
	}

	let (late, expected) = mirrored(&mut scene, &after);
	assert!(apart(late, expected) < 0.05, "{late} is not {expected}");
}

/// A shader that is no part of the mesh shader, with a binding of its own in
/// group 0. Its three pixels are the sky's light from `towards`, what a surface
/// facing there gathers, and grey seen through `towards.w` metres of air there.
const ANOTHER_SHADER: &str = concat!(
	include_str!("../shader/sky.wgsl"),
	include_str!("../shader/globals.wgsl"),
	include_str!("../shader/environment.wgsl"),
	include_str!("../shader/air.wgsl"),
	"
@group(0) @binding(0) var<uniform> towards: vec4<f32>;
@group(1) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(1) var environment: texture_cube<f32>;
@group(1) @binding(2) var environment_sampler: sampler;
@group(1) @binding(5) var air_colors: texture_3d<f32>;

struct Corner {
	@builtin(position) clip: vec4<f32>,
	@location(0) @interpolate(flat) gathered: vec3<f32>,
}

@vertex
fn vs(@builtin(vertex_index) index: u32) -> Corner {
	let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
	return Corner(vec4<f32>(corner, 0.0, 1.0), irradiance(towards.xyz) * globals.light_color.w);
}

@fragment
fn fs(in: Corner) -> @location(0) vec4<f32> {
	var seen = array<vec3<f32>, 3>(
		sky_radiance(towards.xyz, 0.0) * globals.light_color.w,
		in.gathered,
		haze(vec3<f32>(0.5), globals.camera.xyz + towards.xyz * towards.w, in.clip.xy),
	);
	return vec4<f32>(seen[u32(in.clip.x)], 1.0);
}
",
);

/// Draws [`ANOTHER_SHADER`] with the globals of `renderer`'s last frame.
fn read_by_another_shader(
	gpu: &Gpu,
	renderer: &Renderer,
	towards: Vec3,
	distance: f32,
) -> [Vec3; 3] {
	use wgpu::util::DeviceExt as _;

	const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
	const ROW: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;

	let device = gpu.device();
	let own_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: None,
		entries: &[crate::gpu::uniform_entry(
			0,
			wgpu::ShaderStages::VERTEX_FRAGMENT,
			false,
		)],
	});
	let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
		label: None,
		contents: bytemuck::bytes_of(&towards.extend(distance).to_array()),
		usage: wgpu::BufferUsages::UNIFORM,
	});
	let own = device.create_bind_group(&wgpu::BindGroupDescriptor {
		label: None,
		layout: &own_layout,
		entries: &[wgpu::BindGroupEntry {
			binding: 0,
			resource: uniform.as_entire_binding(),
		}],
	});
	let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
		label: None,
		bind_group_layouts: &[Some(&own_layout), Some(&gpu.shared().globals_layout)],
		immediate_size: 0,
	});
	let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
		label: None,
		source: wgpu::ShaderSource::Wgsl(ANOTHER_SHADER.into()),
	});
	let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: None,
		layout: Some(&layout),
		vertex: wgpu::VertexState {
			module: &module,
			entry_point: None,
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			buffers: &[],
		},
		primitive: wgpu::PrimitiveState::default(),
		depth_stencil: None,
		multisample: wgpu::MultisampleState::default(),
		fragment: Some(wgpu::FragmentState {
			module: &module,
			entry_point: None,
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			targets: &[Some(FORMAT.into())],
		}),
		multiview_mask: None,
		cache: None,
	});
	let target = device.create_texture(&wgpu::TextureDescriptor {
		label: None,
		size: wgpu::Extent3d {
			width: 3,
			height: 1,
			depth_or_array_layers: 1,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: FORMAT,
		usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
		view_formats: &[],
	});
	let buffer = device.create_buffer(&wgpu::BufferDescriptor {
		label: None,
		size: ROW.into(),
		usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
		mapped_at_creation: false,
	});

	let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
	let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
		color_attachments: &[Some(wgpu::RenderPassColorAttachment {
			view: &target.create_view(&wgpu::TextureViewDescriptor::default()),
			depth_slice: None,
			resolve_target: None,
			ops: wgpu::Operations::default(),
		})],
		..Default::default()
	});
	let (_, globals) = renderer.cached_globals_bg.as_ref().unwrap();
	pass.set_pipeline(&pipeline);
	pass.set_bind_group(0, &own, &[]);
	pass.set_bind_group(1, globals, &[0]);
	pass.draw(0..3, 0..1);
	drop(pass);
	encoder.copy_texture_to_buffer(
		target.as_image_copy(),
		wgpu::TexelCopyBufferInfo {
			buffer: &buffer,
			layout: wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(ROW),
				rows_per_image: None,
			},
		},
		target.size(),
	);
	gpu.queue().submit([encoder.finish()]);
	buffer.map_async(wgpu::MapMode::Read, .., |mapped| mapped.unwrap());
	device.poll(wgpu::PollType::wait_indefinitely()).unwrap();

	let bytes = buffer.get_mapped_range(..).unwrap();
	let pixels: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
	std::array::from_fn(|index| rgb(pixels[index]))
}

/// Water, and anything else that brings its own shader, stands in the same light
/// and the same air as the meshes.
#[test]
fn another_shader_has_the_same_sky() {
	let Some(gpu) = gpu() else { return };
	let sky = Sky {
		visibility: 100.0,
		haze_light: 0.5,
		..noon()
	}
	.sanitized();
	let light = SkyLight::new(&sky);
	let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Z, FOV);
	scene.draw();

	// Away from the clouds' edges, which the environment map softens.
	for towards in [Vec3::new(-0.12, 0.37, -0.92), Vec3::new(0.25, 0.57, 0.78)] {
		let towards = towards.normalize();
		let [seen, gathered, through] =
			read_by_another_shader(gpu, &scene.renderer, towards, 100.0);
		let expected = light.drawn().all_around(towards);
		assert!(apart(seen, expected) < 0.05, "{seen} is not {expected}");

		let expected = evaluate(&light.irradiance, towards) * light.strength;
		assert!(
			apart(gathered, expected) < 1.0e-3,
			"{gathered} is not {expected}"
		);

		// 98% of what is that far away is air, in 99% of the sky's light.
		let behind = light.drawn().color(towards, Clouds::get().near_horizon);
		let expected = behind * 0.99 * 0.98 + 0.5 * 0.02;
		assert!(
			apart(through, expected) < 0.01,
			"{through} is not {expected}"
		);
	}
}

/// The haze reads the sky from a table. Its steps must not show, least of all
/// next to a low sun, where the sky is brightest and changes fastest.
#[test]
fn far_haze_is_the_sky_behind_it() {
	let Some(gpu) = gpu() else { return };

	for sky in [noon(), afternoon(), gold(), landing()] {
		let sky = Sky {
			visibility: 100.0,
			..sky
		}
		.sanitized();
		let light = SkyLight::new(&sky);
		let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Z, FOV);
		scene.draw();
		let sun = Quat::from_rotation_arc(Vec3::NEG_Z, sky.toward_sun.into());

		// Outwards from the sun in a spiral, out of the glow at 0.45.
		for step in 0..24 {
			let (apart, turn) = (step as f32 * 0.021, step as f32 * 2.4);
			let ray = Vec3::new(apart * turn.cos(), apart * turn.sin(), -1.0);
			let towards = sun * ray.normalize();
			let [.., seen] = read_by_another_shader(gpu, &scene.renderer, towards, 1_000.0);
			let expected = light.drawn().color(towards, Clouds::get().near_horizon);
			assert!(
				self::apart(seen, expected) < 0.004,
				"{apart} from the sun: {seen} is not {expected}"
			);
		}
	}
}

#[test]
fn the_sun_is_drawn_at_its_own_size() {
	let Some(gpu) = gpu() else { return };
	let sky = Sky {
		sun_radius: 0.004_65,
		ev100: 13.0,
		..noon()
	};
	let fov = 0.012;
	let mut scene = Scene::new(gpu, Some(sky), Vec3::from(sky.toward_sun), fov);
	scene
		.renderer
		.world_mut()
		.apply([Op::SetBackdrop(Backdrop::Sky)]);
	let bright = scene
		.light()
		.iter()
		.filter(|(_, light)| light.min_element() > 20.0)
		.count();
	let pixel = 2.0 * (fov * 0.5).tan() / PIXELS as f32;
	let radius = (bright as f32 / PI).sqrt() * pixel;
	assert!(
		(radius / sky.sun_radius - 1.0).abs() < 0.05,
		"{radius} is not {}",
		sky.sun_radius
	);
}

#[test]
fn the_picture_without_a_sky_is_the_one_from_before_it() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, None, Vec3::new(0.0, -0.5, -1.0), FOV);
	scene.card(
		Vec3::new(0.0, -1.0, -3.0),
		Vec3::Y,
		2.0,
		matte().metallic(0.5).roughness(0.3),
	);
	let before = scene.draw();
	scene
		.renderer
		.world_mut()
		.apply([Op::SetSky(Some(landing()))]);
	assert_ne!(scene.draw(), before);
	scene.renderer.world_mut().apply([Op::SetSky(None)]);
	assert_eq!(scene.draw(), before);
}

#[test]
fn a_probe_lights_the_shade_instead_of_the_sky() {
	let Some(gpu) = gpu() else { return };
	let sky = Sky {
		sun_illuminance: [0.0; 3],
		visibility: f32::INFINITY,
		ev100: 13.0,
		..noon()
	};
	let mut scene = Scene::new(gpu, Some(sky), Vec3::NEG_Y, FOV);
	scene.card(Vec3::NEG_Y * 3.0, Vec3::Y, 9.0, matte());
	let mut probe = EnvironmentProbe::default();
	probe.sh[0] = [2_000.0, 5_000.0, 9_000.0];
	scene
		.renderer
		.world_mut()
		.apply([Op::SetEnvironmentProbe(Some(probe))]);
	let (seen, expected) = (scene.middle(), Vec3::from(probe.sh[0]) * sky.pre_exposure());
	assert!(apart(seen, expected) < 0.03, "{seen} is not {expected}");
}

/// Directions spread evenly over the sky above the horizon.
const DIRECTIONS: [[f32; 3]; 16] = [
	[0.001_533, 0.035_274, -0.999_376],
	[0.671_812, 0.096_490, 0.734_410],
	[-0.983_771, 0.157_343, -0.086_238],
	[0.773_505, 0.220_598, -0.594_160],
	[-0.168_475, 0.279_993, 0.945_103],
	[-0.504_107, 0.341_219, -0.793_376],
	[0.883_537, 0.403_838, 0.237_227],
	[-0.785_388, 0.464_619, 0.409_017],
	[0.292_675, 0.525_895, -0.798_609],
	[0.308_657, 0.587_040, 0.748_408],
	[-0.690_510, 0.647_346, -0.322_707],
	[0.671_305, 0.710_353, -0.211_536],
	[-0.320_383, 0.770_083, 0.551_658],
	[-0.118_956, 0.832_321, -0.541_379],
	[0.369_113, 0.892_534, 0.259_113],
	[-0.295_089, 0.954_686, 0.038_696],
];

/// The noon sky in each of [`DIRECTIONS`], as Blender 5.1 renders it.
const NOON: [[f32; 3]; 16] = [
	[0.6770, 0.7376, 0.7190],
	[0.6098, 0.6846, 0.6992],
	[0.5430, 0.6319, 0.6794],
	[0.4735, 0.5771, 0.6589],
	[0.4083, 0.5256, 0.6396],
	[0.3411, 0.4726, 0.6198],
	[0.2724, 0.4184, 0.5994],
	[0.3843, 0.5047, 0.6518],
	[0.1758, 0.3417, 0.5745],
	[0.2916, 0.4317, 0.6221],
	[0.1119, 0.2918, 0.5520],
	[0.1119, 0.2918, 0.5520],
	[0.1448, 0.3174, 0.5649],
	[0.3750, 0.4967, 0.6547],
	[0.1119, 0.2918, 0.5520],
	[0.4301, 0.5396, 0.6762],
];

/// The afternoon sky in each of [`DIRECTIONS`], as Blender 5.1 renders it.
const AFTERNOON: [[f32; 3]; 16] = [
	[0.8155, 0.7296, 0.5371],
	[0.7327, 0.6760, 0.5331],
	[0.6504, 0.6227, 0.5290],
	[0.5649, 0.5673, 0.5248],
	[0.4846, 0.5153, 0.5209],
	[0.4018, 0.4617, 0.5168],
	[0.3172, 0.4069, 0.5126],
	[0.4148, 0.4786, 0.5515],
	[0.1905, 0.3265, 0.5129],
	[0.3052, 0.4066, 0.5421],
	[0.1195, 0.2789, 0.5029],
	[0.1195, 0.2789, 0.5029],
	[0.1535, 0.3023, 0.5101],
	[0.3914, 0.4660, 0.5604],
	[0.1195, 0.2789, 0.5029],
	[0.4484, 0.5052, 0.5724],
];

/// The golden hour's sky in each of [`DIRECTIONS`], as Blender 5.1 renders it.
const GOLD: [[f32; 3]; 16] = [
	[0.9455, 0.5992, 0.2650],
	[0.8509, 0.5563, 0.2838],
	[0.7568, 0.5137, 0.3025],
	[0.6591, 0.4693, 0.3220],
	[0.5673, 0.4277, 0.3402],
	[0.4726, 0.3848, 0.3591],
	[0.3759, 0.3409, 0.3783],
	[0.4450, 0.3697, 0.3801],
	[0.2230, 0.2710, 0.4117],
	[0.3247, 0.3154, 0.4022],
	[0.1500, 0.2384, 0.4233],
	[0.1500, 0.2384, 0.4233],
	[0.1819, 0.2525, 0.4194],
	[0.4058, 0.3512, 0.3925],
	[0.1500, 0.2384, 0.4233],
	[0.4594, 0.3748, 0.3860],
];

/// The Landing's sky in each of [`DIRECTIONS`], as Blender 5.1 renders it.
const LANDING: [[f32; 3]; 16] = [
	[2.4492, 1.4707, 0.6045],
	[1.1113, 0.8345, 0.6577],
	[0.5884, 0.5977, 0.7617],
	[0.2910, 0.4624, 0.8213],
	[0.2910, 0.4624, 0.8213],
	[0.2910, 0.4624, 0.8213],
	[0.2910, 0.4624, 0.8213],
	[0.6743, 0.6313, 0.7749],
	[0.3640, 0.4946, 0.8125],
	[0.6299, 0.6118, 0.7803],
	[0.2910, 0.4624, 0.8213],
	[0.2910, 0.4624, 0.8213],
	[0.3530, 0.4897, 0.8135],
	[0.7871, 0.6812, 0.7612],
	[0.2910, 0.4624, 0.8213],
	[0.8911, 0.7271, 0.7490],
];

/// The Landing's sky around its sun: a direction, and Blender's colour.
const LANDING_NEAR_SUN: [([f32; 3], [f32; 3]); 5] = [
	([0.177_515, 0.105_647, -0.978_431], [7.4961, 3.9668, 1.0811]),
	([0.086_513, 0.136_101, -0.986_910], [2.9453, 1.7461, 0.8628]),
	([0.260_807, 0.105_647, -0.959_593], [2.6582, 1.5830, 0.7563]),
	(
		[-0.052_711, 0.187_562, -0.980_837],
		[1.9229, 1.2012, 0.6943],
	),
	([0.138_232, 0.361_326, -0.922_136], [0.4985, 0.5640, 0.8340]),
];
