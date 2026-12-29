//! Draws textured surfaces, near, far, and at a slant, and checks what they
//! look like. Machines with no GPU adapter skip these tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::sync::Arc;
use std::sync::OnceLock;

use leptoskit_3d::glam::Vec2;
use leptoskit_3d::glam::Vec3;
use leptoskit_3d::*;
use support::blocks::Picture;
use support::blocks::ktx2;
use support::blocks::through_bc5;
use support::fixture::Builder;
use support::fixture::base64;

/// One device for every test, as an app has one per process.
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

/// Texels along a side of most of the textures here.
const SIDE: u32 = 64;

/// A picture small enough that a pixel covers many texels.
const FEW_PIXELS: u32 = 16;

/// Every other texel white, the rest black.
fn checker() -> Picture {
	Picture::new(SIDE, SIDE, |x, y| {
		let shade = if (x + y) % 2 == 0 { 255 } else { 0 };
		[shade, shade, shade, 255]
	})
}

/// A normal map of one wide bump, whose x and y slopes reach `height`.
fn bumps(height: f32) -> Picture {
	let turn = std::f32::consts::TAU / SIDE as f32;
	Picture::new(SIDE, SIDE, |x, y| {
		normal_texel(Vec3::new(
			height * (x as f32 * turn).sin(),
			height * (y as f32 * turn).cos(),
			1.0,
		))
	})
}

/// How a normal map stores the direction `normal`, of any length.
fn normal_texel(normal: Vec3) -> [u8; 4] {
	let texel = (normal.normalize_or(Vec3::Z) * 0.5 + 0.5) * 255.0;
	[texel.x, texel.y, texel.z, 255.0].map(|channel| channel.round() as u8)
}

/// An upright square, `side` metres wide, that faces +z at the origin.
struct Card {
	side: f32,
	/// Where its first and second texture coordinates are at its corners:
	/// lower left, lower right, upper right, and upper left.
	uvs: [[[f32; 2]; 4]; 2],
	/// A glTF material, without its braces.
	material: String,
	/// The image files its textures `0`, `1`, and so on show.
	images: Vec<Vec<u8>>,
}

impl Card {
	fn new(side: f32, repeats: f32, material: &str, images: &[Vec<u8>]) -> Self {
		let uvs = [
			[0.0, repeats],
			[repeats, repeats],
			[repeats, 0.0],
			[0.0, 0.0],
		];
		Self {
			side,
			uvs: [uvs; 2],
			material: material.to_owned(),
			images: images.to_vec(),
		}
	}

	/// A card that shows `image` as it is, whatever the light.
	fn unlit(side: f32, repeats: f32, image: Vec<u8>) -> Self {
		Self::new(
			side,
			repeats,
			r#""pbrMetallicRoughness":{"baseColorTexture":{"index":0}},"extensions":{"KHR_materials_unlit":{}}"#,
			&[image],
		)
	}

	fn load(&self) -> Arc<Asset> {
		let half = self.side / 2.0;
		let positions = [
			-half, -half, 0.0, half, -half, 0.0, half, half, 0.0, -half, half, 0.0,
		];

		let mut builder = Builder::default();
		let position = builder.floats(&positions, 3, true);
		let normal = builder.floats(&[0.0, 0.0, 1.0].repeat(4), 3, false);
		let [first, second] = self
			.uvs
			.map(|uvs| builder.floats(uvs.as_flattened(), 2, false));
		let index = builder.u16s(&[0, 1, 2, 0, 2, 3], 1);

		let images: Vec<String> = self
			.images
			.iter()
			.map(|image| format!(r#"{{"uri":"data:;base64,{}"}}"#, base64(image)))
			.collect();
		let textures: Vec<String> = (0..images.len())
			.map(|image| format!(r#"{{"source":{image}}}"#))
			.collect();
		let glb = builder.glb(&format!(
			r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"card","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal},"TEXCOORD_0":{first},"TEXCOORD_1":{second}}},"indices":{index},"material":0}}]}}],
"images":[{}],
"textures":[{}],
"materials":[{{{}}}]"#,
			images.join(","),
			textures.join(","),
			self.material,
		));
		Arc::new(Asset::from_slice(&glb).unwrap())
	}
}

/// A camera at `eye`, looking at the origin, whose view at `distance` metres
/// is `height` metres tall.
struct View {
	eye: Vec3,
	height: f32,
	distance: f32,
}

impl View {
	/// Near enough that a card a metre wide fills the picture.
	const NEAR: Self = Self {
		eye: Vec3::new(0.0, 0.0, 3.0),
		height: 1.0,
		distance: 3.0,
	};

	/// Straight on, so that a card `height` metres tall fills the picture.
	fn facing(distance: f32, height: f32) -> Self {
		Self {
			eye: Vec3::new(0.0, 0.0, distance),
			height,
			distance,
		}
	}
}

/// A square picture of a card, as rows of RGBA.
struct Drawn {
	size: u32,
	texels: Vec<[u8; 4]>,
	stats: FrameStats,
}

impl Drawn {
	fn row(&self, y: u32) -> &[[u8; 4]] {
		let start = (y * self.size) as usize;
		&self.texels[start..start + self.size as usize]
	}

	fn middle(&self) -> [u8; 4] {
		self.row(self.size / 2)[self.size as usize / 2]
	}

	/// The furthest any channel is from the same one in `other`.
	fn furthest(&self, other: &Self) -> u8 {
		let pairs = self
			.texels
			.iter()
			.flatten()
			.zip(other.texels.iter().flatten());
		pairs.map(|(a, b)| a.abs_diff(*b)).max().unwrap()
	}

	/// The average light of the picture's green channel.
	fn light(&self) -> f32 {
		let light = self.texels.iter().map(|texel| linear(texel[1]));
		light.sum::<f32>() / self.texels.len() as f32
	}
}

/// The light an sRGB value stands for.
fn linear(value: u8) -> f32 {
	const LINE_END: f32 = 0.040_45;
	const LINE_SLOPE: f32 = 12.92;
	const OFFSET: f32 = 0.055;
	const POWER: f32 = 2.4;

	let value = f32::from(value) / 255.0;

	if value <= LINE_END {
		value / LINE_SLOPE
	} else {
		((value + OFFSET) / (1.0 + OFFSET)).powf(POWER)
	}
}

fn draw(gpu: &Gpu, card: &Arc<Asset>, view: &View, light: Light, size: u32) -> Drawn {
	let mut renderer = Renderer::new(gpu);
	let forward = -view.eye.normalize();
	let world = renderer.world_mut();

	world.apply([
		Op::SetCamera {
			transform: Transform {
				translation: view.eye.to_array(),
				rotation: glam::Quat::from_rotation_arc(Vec3::NEG_Z, forward).to_array(),
				..Transform::default()
			},
			fov_y: 2.0 * (view.height / 2.0 / view.distance).atan(),
			near: 0.1,
			far: 200.0,
		},
		Op::SetLight(light),
		Op::LoadAsset {
			asset: AssetId(1),
			path: "card.glb".to_owned(),
		},
		Op::Spawn {
			node: NodeId(1),
			asset: Some(AssetId(1)),
			parent: None,
		},
	]);
	world.take_loads();
	world.asset_loaded(AssetId(1), Ok(card.clone()));
	world.take_events();
	renderer.advance(0.0);

	let pixels = renderer.render_to_rgba(size, size).unwrap();

	Drawn {
		size,
		texels: pixels.as_chunks::<4>().0.to_vec(),
		stats: renderer.stats(),
	}
}

/// A lamp from the upper right and nothing else, so that slopes show.
fn lamp() -> Light {
	Light {
		direction: [-0.5, -0.4, -0.8],
		color: [1.0; 3],
		intensity: 2.0,
		ambient: 0.0,
		shadow: 0.0,
		..Light::default()
	}
}

/// Files say little about whether their colours are sRGB: many tools label
/// every BC7 file as linear.
#[test]
fn a_compressed_colour_looks_like_its_png() {
	let Some(gpu) = gpu() else { return };

	// Two colours keep every level's blocks exact.
	let colors = [[201, 85, 41, 255], [35, 71, 121, 255]];
	let halves = |size: u32| {
		Picture::new(size, size, |x, _| {
			colors[usize::from(x >= size.div_ceil(2))]
		})
	};
	let levels: Vec<Picture> = [64, 32, 16, 8, 4, 2].map(halves).to_vec();
	let png = Card::unlit(1.0, 1.0, levels[0].png()).load();

	for (name, format) in [
		("BC7", Ktx2Format::Bc7RgbaUnorm),
		("BC7 sRGB", Ktx2Format::Bc7RgbaUnormSrgb),
		("RGBA", Ktx2Format::Rgba8Unorm),
		("RGBA sRGB", Ktx2Format::Rgba8UnormSrgb),
	] {
		if name.starts_with("BC7") && !gpu.capabilities().supports_bc_compression {
			continue;
		}

		let compressed = Card::unlit(1.0, 1.0, ktx2(&levels, format)).load();

		// As large as the texture, and at an eighth of that.
		for size in [64, 8] {
			let expected = draw(gpu, &png, &View::NEAR, lamp(), size);
			let actual = draw(gpu, &compressed, &View::NEAR, lamp(), size);
			let off = expected.furthest(&actual);
			assert!(off <= 1, "{name} is {off} from its PNG at {size} pixels");
		}
	}
}

/// Half the light of white is 188 of 255 in sRGB, and not 128.
#[test]
fn a_distant_checker_is_as_bright_as_half_the_light() {
	let Some(gpu) = gpu() else { return };
	let half = Picture::new(4, 4, |_, _| [188, 188, 188, 255]);
	let [checker, half] = [checker(), half].map(|picture| {
		// Each pixel covers a thousand texels.
		let card = Card::unlit(1.0, FEW_PIXELS as f32 / 2.0, picture.png());
		draw(gpu, &card.load(), &View::NEAR, lamp(), FEW_PIXELS)
	});
	let off = checker.furthest(&half);
	assert!(
		off <= 1,
		"{off} from half the light: {:?}",
		checker.middle()
	);
}

/// Leaves of several sizes on hidden black, turned so that they line up with
/// neither the texels nor the pixels.
fn leaves() -> Picture {
	const TEXELS: u32 = 256;
	const LEAVES: u32 = 24;
	/// The turn from one leaf to the next, which is the one plants use.
	const TURN: f32 = 2.4;
	const OUTERMOST: f32 = 0.44;
	const SHORTEST: f32 = 0.03;
	const NARROW: f32 = 0.35;

	Picture::new(TEXELS, TEXELS, |x, y| {
		let place = Vec2::new(x as f32, y as f32) / TEXELS as f32 - 0.5;
		let shows = (0..LEAVES).any(|leaf| {
			let axis = Vec2::from_angle(leaf as f32 * TURN);
			let middle = axis * (leaf as f32 / LEAVES as f32).sqrt() * OUTERMOST;
			let long = SHORTEST * (1 + leaf % 3) as f32;
			let from_middle = place - middle;
			let along = axis.dot(from_middle) / long;
			let across = axis.perp_dot(from_middle) / (long * NARROW);
			along * along + across * across < 1.0
		});

		if shows { [96, 140, 52, 255] } else { [0; 4] }
	})
}

/// Leaves on a card cover as much of what is behind them from afar as from
/// near, and stay the colour of leaves.
#[test]
fn leaves_keep_their_cover_and_colour_from_afar() {
	/// Cards along a side of the wall, each a metre wide.
	const CARDS: f32 = 8.0;
	const MOST_LOST: f32 = 0.05;

	let Some(gpu) = gpu() else { return };
	let from_afar = View::facing(40.0, CARDS);
	let leaves = leaves();
	let wall = |cutoff: f32| {
		let material = format!(
			r#""pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}},"extensions":{{"KHR_materials_unlit":{{}}}},"alphaMode":"MASK","alphaCutoff":{cutoff}"#
		);
		Card::new(CARDS, CARDS, &material, &[leaves.png()]).load()
	};
	let share = |drawn: &Drawn| {
		let lit = drawn.texels.iter().filter(|texel| texel[3] > 0).count();
		lit as f32 / drawn.texels.len() as f32
	};

	for cutoff in [0.21, 0.5, 0.7] {
		let wall = wall(cutoff);
		// One card fills the picture from near, and sixty-four do at 40 m.
		let near = draw(gpu, &wall, &View::NEAR, lamp(), 700);

		// At 40 m a card a metre wide is 49 pixels across on a 1440-line
		// screen with a 40 degree lens, 37 on a 1080-line one, and 16 if it
		// is a third of a metre. None is a whole number, so that pixels fall
		// on and between the texels alike.
		for size in [394, 295, 130] {
			let far = draw(gpu, &wall, &from_afar, lamp(), size);
			let kept = share(&far) / share(&near);
			assert!(
				(kept - 1.0).abs() < MOST_LOST,
				"{kept} of the cover is left at {} pixels a card and cutoff {cutoff}",
				size as f32 / CARDS,
			);
		}
	}

	let wall = wall(0.5);
	let near = draw(gpu, &wall, &View::NEAR, lamp(), 256);
	let far = draw(gpu, &wall, &from_afar, lamp(), 192);
	let leaf = near.texels.iter().max_by_key(|texel| texel[1]).unwrap();

	for texel in near
		.texels
		.iter()
		.chain(&far.texels)
		.filter(|texel| texel[3] == 255)
	{
		let off = texel
			.iter()
			.zip(leaf)
			.map(|(a, b)| a.abs_diff(*b))
			.max()
			.unwrap();
		assert!(off <= 2, "{texel:?} is not the colour of a leaf, {leaf:?}");
	}
}

/// How steep bumps may be for BC5 to hold them to within 2 of 255.
const GENTLE: f32 = 0.25;

const BUMPY: &str = r#""pbrMetallicRoughness":{"metallicFactor":0,"roughnessFactor":0.5},"normalTexture":{"index":0}"#;

#[test]
fn a_two_channel_normal_map_looks_like_a_three_channel_one() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().supports_bc_compression {
		return;
	}

	// Steep bumps lose more to BC5's eight steps a block than the limit here
	// allows, so what is compared is the same map with that loss.
	let steep = bumps(0.6);
	let two = ktx2(std::slice::from_ref(&steep), Ktx2Format::Bc5RgUnorm);
	let two = Card::new(1.0, 1.0, BUMPY, &[two]).load();
	let three = Card::new(1.0, 1.0, BUMPY, &[through_bc5(&steep).png()]).load();

	for size in [128, 64] {
		let expected = draw(gpu, &three, &View::NEAR, lamp(), size);
		let off = expected.furthest(&draw(gpu, &two, &View::NEAR, lamp(), size));
		assert!(off <= 2, "steep bumps are {off} away at {size} pixels");
	}

	// Gentle ones lose no more than the limit, so every mip can be compared.
	let map = bumps(GENTLE);
	// What a texture tool puts in the smaller levels: directions, averaged.
	let mut levels = vec![map.clone()];

	for size in [32, 16, 8, 4, 2, 1] {
		let finer = levels.last().unwrap();
		let half = Picture::new(size, size, |x, y| {
			let near = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
				let place = (y * 2 + dy) * finer.width + x * 2 + dx;
				let [x, y, z, _] = finer.texels[place as usize].map(f32::from);
				(Vec3::new(x, y, z) / 255.0 * 2.0 - 1.0).normalize()
			});

			normal_texel(near.into_iter().sum())
		});
		levels.push(half);
	}

	for level in &levels {
		let lost = level.furthest(&through_bc5(level));
		assert!(
			lost <= 2,
			"BC5 itself loses {lost} at {} texels",
			level.width
		);
	}

	let three = Card::new(1.0, 1.0, BUMPY, &[map.png()]).load();
	let two = Card::new(1.0, 1.0, BUMPY, &[ktx2(&levels, Ktx2Format::Bc5RgUnorm)]).load();

	for size in [128, 64, 24, 8] {
		let expected = draw(gpu, &three, &View::NEAR, lamp(), size);
		let actual = draw(gpu, &two, &View::NEAR, lamp(), size);
		let off = expected.furthest(&actual);
		assert!(off <= 2, "{off} from three channels at {size} pixels");
	}
}

/// Small facets, whose slopes are spread as those of rough things are.
fn facets() -> Picture {
	/// Texels along a facet, and facets along the texture.
	const FACET: u32 = 4;
	const FACETS: u32 = SIDE / FACET;
	const HEIGHT: f32 = 0.2;
	/// Each step of the R2 sequence, which fills a square evenly.
	const STEP: Vec2 = Vec2::new(0.754_877_7, 0.569_840_3);

	Picture::new(SIDE, SIDE, |x, y| {
		let facet = (y / FACET * FACETS + x / FACET) as f32 + 0.5;
		let even = (STEP * facet).fract();
		let steep = HEIGHT * (-2.0 * even.x.max(1.0e-3).ln()).sqrt();
		let slope = Vec2::from_angle(even.y * std::f32::consts::TAU) * steep;
		normal_texel(slope.extend(1.0))
	})
}

/// Bumps too small to see spread a highlight as wide as the bumps do.
#[test]
fn a_bumpy_gloss_is_as_bright_from_afar_as_from_near() {
	const WIDE: f32 = 4.0;
	const REPEATS: f32 = 16.0;
	const MOST_OFF: f32 = 0.27;

	let Some(gpu) = gpu() else { return };
	let facets = facets();
	let flat = Picture::new(4, 4, |_, _| [128, 128, 255, 255]);
	let glossy = r#""pbrMetallicRoughness":{"baseColorFactor":[0,0,0,1],"metallicFactor":0,"roughnessFactor":0.4},"normalTexture":{"index":0}"#;
	let bumpy = Card::new(WIDE, REPEATS, glossy, &[facets.png()]).load();
	let flat = Card::new(WIDE, REPEATS, glossy, &[flat.png()]).load();
	let view = View::facing(10.0 * WIDE, WIDE);
	let (mut with_spread, mut without_spread) = (0.0, 0.0);

	for degrees in [0.0_f32, 20.0, 40.0, 60.0] {
		// The tone curve leaves a colour alone while it lacks a channel, so
		// averages of the picture are averages of light.
		let light = Light {
			direction: [degrees.to_radians().sin(), 0.0, -degrees.to_radians().cos()],
			color: [0.0, 1.0, 0.0],
			intensity: 2.0,
			..lamp()
		};
		// A facet covers 4 pixels across in the large picture, and a
		// sixteenth of one in the small.
		let near = draw(gpu, &bumpy, &view, light, 1024).light();
		let far = draw(gpu, &bumpy, &view, light, FEW_PIXELS).light();
		let without = draw(gpu, &flat, &view, light, FEW_PIXELS).light();

		let off = |light: f32| (light / near - 1.0).abs();
		assert!(
			off(far) < MOST_OFF,
			"{far} from afar and {near} from near, lit from {degrees} degrees"
		);
		with_spread += off(far);
		without_spread += off(without);
	}

	assert!(
		without_spread > 5.0 * with_spread,
		"a flat card is off by {without_spread} in all, and this by {with_spread}"
	);
}

/// Lines that run away from the viewer stay apart, although each pixel
/// covers a long stretch of them.
#[test]
fn a_texture_stays_sharp_at_a_slant() {
	/// Texels across a line, and metres to the card.
	const LINE: u32 = 8;
	const DISTANCE: f32 = 6.0;

	let Some(gpu) = gpu() else { return };
	let lines = Picture::new(SIDE, SIDE, |x, _| {
		let shade = if x % (2 * LINE) < LINE { 255 } else { 0 };
		[shade, shade, shade, 255]
	});
	let card = Card::unlit(8.0, 4.0, lines.png()).load();

	// From 10 degrees above the card's plane.
	let slant = 10.0_f32.to_radians();
	let view = View {
		eye: Vec3::new(0.0, -slant.cos(), slant.sin()) * DISTANCE,
		height: 2.0,
		distance: DISTANCE,
	};
	let drawn = draw(gpu, &card, &view, lamp(), 2 * SIDE);
	let middle = drawn.row(SIDE);
	let brightest = middle.iter().map(|texel| texel[1]).max().unwrap();
	let darkest = middle.iter().map(|texel| texel[1]).min().unwrap();
	assert!(brightest - darkest > 200, "{darkest} to {brightest}");
}

/// Red rises from left to right, green from top to bottom, and blue is even.
fn slopes() -> Picture {
	Picture::new(SIDE, SIDE, |x, y| {
		let rising = |place: u32| (u32::from(u8::MAX) * (place + 1) / SIDE) as u8;
		[rising(x), rising(y), 60, 255]
	})
}

/// The same file may be a colour in one place and numbers in another.
#[test]
fn one_image_can_be_a_colour_and_numbers() {
	let Some(gpu) = gpu() else { return };
	let picture = slopes().png();
	let material = |second: u32| {
		format!(
			r#""pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}},"metallicRoughnessTexture":{{"index":{second}}}}}"#
		)
	};
	let shared = Card::new(1.0, 1.0, &material(0), std::slice::from_ref(&picture)).load();
	let apart = Card::new(1.0, 1.0, &material(1), &[picture.clone(), picture]).load();

	let shared = draw(gpu, &shared, &View::NEAR, lamp(), SIDE);
	let apart = draw(gpu, &apart, &View::NEAR, lamp(), SIDE);
	assert_eq!(shared.furthest(&apart), 0);
}

/// Files often keep occlusion, roughness, and metal in one texture, which is
/// then read once. It looks the same as when each has its own.
#[test]
fn packed_occlusion_looks_like_occlusion_on_its_own() {
	let Some(gpu) = gpu() else { return };
	let packed = slopes().png();
	let material = |occlusion: u32| {
		format!(
			r#""pbrMetallicRoughness":{{"metallicRoughnessTexture":{{"index":0}}}},"occlusionTexture":{{"index":{occlusion}}}"#
		)
	};
	let shared = Card::new(1.0, 1.0, &material(0), std::slice::from_ref(&packed)).load();
	let apart = Card::new(1.0, 1.0, &material(1), &[packed.clone(), packed]).load();

	let light = Light {
		ambient: 1.0,
		..lamp()
	};
	let shared = draw(gpu, &shared, &View::NEAR, light, SIDE);
	let apart = draw(gpu, &apart, &View::NEAR, light, SIDE);
	assert_eq!(shared.furthest(&apart), 0);

	let row = shared.row(SIDE / 2);
	assert_ne!(row.first(), row.last(), "occlusion shows");
}

/// A normal map leans along the coordinates it is laid by, whichever set
/// those are.
#[test]
fn tangents_follow_the_coordinates_of_the_normal_map() {
	let Some(gpu) = gpu() else { return };
	let map = bumps(0.8).png();
	// Turned a quarter from the first set.
	let turned = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
	let mut first = Card::new(1.0, 1.0, BUMPY, std::slice::from_ref(&map));
	first.uvs = [turned; 2];

	let on_second = BUMPY.replace(r#"{"index":0}"#, r#"{"index":0,"texCoord":1}"#);
	let mut second = Card::new(1.0, 1.0, &on_second, &[map]);
	second.uvs[1] = turned;

	let first = draw(gpu, &first.load(), &View::NEAR, lamp(), SIDE);
	let second = draw(gpu, &second.load(), &View::NEAR, lamp(), SIDE);
	assert_eq!(first.furthest(&second), 0);
}

/// A device without the block formats draws the material plain, and says how
/// many textures it left out. It decodes two-channel normals itself.
#[test]
fn a_texture_the_gpu_cannot_read_is_counted() {
	let Some(with_blocks) = gpu() else { return };
	let adapter = with_blocks.adapter().clone();
	let device = adapter.request_device(&wgpu::DeviceDescriptor {
		required_limits: wgpu::Limits::downlevel_defaults(),
		..wgpu::DeviceDescriptor::default()
	});
	let (device, queue) = pollster::block_on(device).unwrap();
	let instance = with_blocks.wgpu_instance().clone();
	let gpu = Gpu::from_parts(instance, adapter, device, queue);

	let red = Picture::new(4, 4, |_, _| [201, 35, 35, 255]);
	let red = ktx2(&[red], Ktx2Format::Bc7RgbaUnorm);
	let mut card = Card::unlit(1.0, 1.0, red);
	card.material = card.material.replace(
		r#""baseColorTexture""#,
		r#""baseColorFactor":[0,1,0,1],"baseColorTexture""#,
	);
	let drawn = draw(&gpu, &card.load(), &View::NEAR, lamp(), FEW_PIXELS);
	assert_eq!(drawn.stats.unreadable_textures, 1);
	let [red, green, ..] = drawn.middle();
	assert!(green > 200 && red < 120, "red {red}, green {green}");

	let map = bumps(GENTLE);
	let two = ktx2(std::slice::from_ref(&map), Ktx2Format::Bc5RgUnorm);
	let [two, three] = [two, map.png()].map(|map| {
		let card = Card::new(1.0, 1.0, BUMPY, &[map]);
		draw(&gpu, &card.load(), &View::NEAR, lamp(), SIDE)
	});
	assert_eq!(two.stats.unreadable_textures, 0);
	assert!(two.furthest(&three) <= 2, "{}", two.furthest(&three));
}
