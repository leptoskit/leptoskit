//! Draws textured surfaces, near, far, and at a slant, and checks what they
//! look like. Machines with no GPU adapter skip these tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::sync::Arc;
use std::sync::OnceLock;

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

/// Every other texel white, the rest black.
fn checker(size: u32) -> Picture {
	Picture::new(size, size, |x, y| {
		let shade = if (x + y) % 2 == 0 { 255 } else { 0 };
		[shade, shade, shade, 255]
	})
}

/// A normal map of even bumps, whose x and y slopes reach `height`.
fn bumps(size: u32, waves: f32, height: f32) -> Picture {
	let turn = std::f32::consts::TAU * waves / size as f32;
	Picture::new(size, size, |x, y| {
		let slope = Vec3::new(
			height * (x as f32 * turn).sin(),
			height * (y as f32 * turn).cos(),
			1.0,
		);
		let normal = (slope.normalize() * 0.5 + 0.5) * 255.0;
		[normal.x, normal.y, normal.z, 255.0].map(|channel| channel.round() as u8)
	})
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
		let mut builder = Builder::default();
		let half = self.side / 2.0;
		let positions = [
			-half, -half, 0.0, half, -half, 0.0, half, half, 0.0, -half, half, 0.0,
		];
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

fn linear(value: u8) -> f32 {
	let value = f32::from(value) / 255.0;

	if value <= 0.040_45 {
		value / 12.92
	} else {
		((value + 0.055) / 1.055).powf(2.4)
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
	let halves = |size: u32| {
		Picture::new(size, size, |x, _| {
			if x < size.div_ceil(2) {
				[201, 85, 41, 255]
			} else {
				[35, 71, 121, 255]
			}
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
			let view = View::facing(3.0, 1.0);
			let expected = draw(gpu, &png, &view, lamp(), size);
			let actual = draw(gpu, &compressed, &view, lamp(), size);
			let off = expected.furthest(&actual);
			assert!(off <= 1, "{name} is {off} from its PNG at {size} pixels");
		}
	}
}

/// Half the light of white is 188 of 255 in sRGB, and not 128.
#[test]
fn a_distant_checker_is_as_bright_as_half_the_light() {
	let Some(gpu) = gpu() else { return };
	let view = View::facing(20.0, 1.0);
	let checker = draw(
		gpu,
		&Card::unlit(1.0, 8.0, checker(64).png()).load(),
		&view,
		lamp(),
		16,
	);
	let half = Picture::new(4, 4, |_, _| [188, 188, 188, 255]);
	let half = draw(
		gpu,
		&Card::unlit(1.0, 1.0, half.png()).load(),
		&view,
		lamp(),
		16,
	);
	let off = checker.furthest(&half);
	assert!(
		off <= 1,
		"{off} from half the light: {:?}",
		checker.row(8)[8]
	);
}

/// Leaves on a card cover as much of what is behind them from afar as from
/// near, and stay the colour of leaves.
#[test]
fn leaves_keep_their_cover_and_colour_from_afar() {
	let Some(gpu) = gpu() else { return };

	// Leaves of several sizes on hidden black, turned so that they line up
	// with neither the texels nor the pixels.
	let leaves = Picture::new(256, 256, |x, y| {
		let (x, y) = (x as f32 / 256.0, y as f32 / 256.0);
		let shows = (0..24).any(|leaf| {
			let turn = leaf as f32 * 2.4;
			let far = (leaf as f32 / 24.0).sqrt() * 0.44;
			let (dx, dy) = (x - 0.5 - far * turn.cos(), y - 0.5 - far * turn.sin());
			let along = dx * turn.cos() + dy * turn.sin();
			let across = dy * turn.cos() - dx * turn.sin();
			let long = 0.03 + 0.03 * (leaf % 3) as f32;
			(along / long).powi(2) + (across / (long * 0.35)).powi(2) < 1.0
		});
		if shows { [96, 140, 52, 255] } else { [0; 4] }
	});
	let wall = |cutoff: f32| {
		let material = format!(
			r#""pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}},"extensions":{{"KHR_materials_unlit":{{}}}},"alphaMode":"MASK","alphaCutoff":{cutoff}"#
		);
		Card::new(8.0, 8.0, &material, &[leaves.png()]).load()
	};
	let share = |drawn: &Drawn| {
		let lit = drawn.texels.iter().filter(|texel| texel[3] > 0).count();
		lit as f32 / drawn.texels.len() as f32
	};

	for cutoff in [0.21, 0.5, 0.7] {
		let wall = wall(cutoff);
		// One card fills the picture at 5 m, and sixty-four do at 40 m.
		let near = draw(gpu, &wall, &View::facing(5.0, 1.0), lamp(), 700);

		// At 40 m a card a metre wide is 49 pixels across on a 1440-line
		// screen with a 40 degree lens, 37 on a 1080-line one, and 16 if it
		// is a third of a metre. None is a whole number, so that pixels fall
		// on and between the texels alike.
		for size in [394, 295, 130] {
			let far = draw(gpu, &wall, &View::facing(40.0, 8.0), lamp(), size);
			let kept = share(&far) / share(&near);
			assert!(
				(kept - 1.0).abs() < 0.05,
				"{kept} of the cover is left at {} pixels a card and cutoff {cutoff}",
				size as f32 / 8.0,
			);
		}
	}

	let wall = wall(0.5);
	let near = draw(gpu, &wall, &View::facing(5.0, 1.0), lamp(), 256);
	let far = draw(gpu, &wall, &View::facing(40.0, 8.0), lamp(), 192);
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

const BUMPY: &str = r#""pbrMetallicRoughness":{"metallicFactor":0,"roughnessFactor":0.5},"normalTexture":{"index":0}"#;

#[test]
fn a_two_channel_normal_map_looks_like_a_three_channel_one() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().supports_bc_compression {
		return;
	}

	let view = View::facing(3.0, 1.0);
	// Steep bumps lose more to BC5's eight steps a block than the limit here
	// allows, so what is compared is the same map with that loss.
	let steep = bumps(64, 1.0, 0.6);
	let two = ktx2(std::slice::from_ref(&steep), Ktx2Format::Bc5RgUnorm);
	let two = Card::new(1.0, 1.0, BUMPY, &[two]).load();
	let three = Card::new(1.0, 1.0, BUMPY, &[through_bc5(&steep).png()]).load();

	for size in [128, 64] {
		let expected = draw(gpu, &three, &view, lamp(), size);
		let off = expected.furthest(&draw(gpu, &two, &view, lamp(), size));
		assert!(off <= 2, "steep bumps are {off} away at {size} pixels");
	}

	// Gentle ones lose no more than the limit, so every mip can be compared.
	let map = bumps(64, 1.0, 0.25);
	// What a texture tool puts in the smaller levels: directions, averaged.
	let mut levels = vec![map.clone()];

	for size in [32, 16, 8, 4, 2, 1] {
		let finer = levels.last().unwrap();
		let half = Picture::new(size, size, |x, y| {
			let near = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
				let place = (y * 2 + dy) * finer.width + x * 2 + dx;
				let [x, y, z, _] = finer.texels[place as usize].map(f32::from);
				(Vec3::new(x, y, z) / 127.5 - 1.0).normalize()
			});
			let sum: Vec3 = near.into_iter().sum();
			let normal = (sum.normalize_or(Vec3::Z) * 0.5 + 0.5) * 255.0;
			[normal.x, normal.y, normal.z, 255.0].map(|channel| channel.round() as u8)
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
		let expected = draw(gpu, &three, &view, lamp(), size);
		let actual = draw(gpu, &two, &view, lamp(), size);
		let off = expected.furthest(&actual);
		assert!(off <= 2, "{off} from three channels at {size} pixels");
	}
}

/// Bumps too small to see spread a highlight as wide as the bumps do.
#[test]
fn a_bumpy_gloss_is_as_bright_from_afar_as_from_near() {
	let Some(gpu) = gpu() else { return };
	// Small facets, whose slopes are spread as those of rough things are.
	let facets = Picture::new(64, 64, |x, y| {
		let facet = (y / 4 * 16 + x / 4) as f32 + 0.5;
		let (even, turn) = ((facet * 0.754_877_7).fract(), (facet * 0.569_840_3).fract());
		let steep = 0.2 * (-2.0 * even.max(1.0e-3).ln()).sqrt();
		let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
		let normal = Vec3::new(steep * cos, steep * sin, 1.0).normalize();
		let normal = (normal * 0.5 + 0.5) * 255.0;
		[normal.x, normal.y, normal.z, 255.0].map(|channel| channel.round() as u8)
	});
	let flat = Picture::new(4, 4, |_, _| [128, 128, 255, 255]);
	let glossy = r#""pbrMetallicRoughness":{"baseColorFactor":[0,0,0,1],"metallicFactor":0,"roughnessFactor":0.4},"normalTexture":{"index":0}"#;
	let bumpy = Card::new(4.0, 16.0, glossy, &[facets.png()]).load();
	let flat = Card::new(4.0, 16.0, glossy, &[flat.png()]).load();
	let view = View::facing(40.0, 4.0);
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
		let far = draw(gpu, &bumpy, &view, light, 16).light();
		let without = draw(gpu, &flat, &view, light, 16).light();
		let off = |light: f32| (light / near - 1.0).abs();
		assert!(
			off(far) < 0.27,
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
	let Some(gpu) = gpu() else { return };
	let lines = Picture::new(64, 64, |x, _| {
		let shade = if x % 16 < 8 { 255 } else { 0 };
		[shade, shade, shade, 255]
	});
	let card = Card::unlit(8.0, 4.0, lines.png()).load();
	// From 10 degrees above the card's plane, and 6 m away.
	let slant = 10.0_f32.to_radians();
	let view = View {
		eye: Vec3::new(0.0, -slant.cos(), slant.sin()) * 6.0,
		height: 2.0,
		distance: 6.0,
	};
	let drawn = draw(gpu, &card, &view, lamp(), 128);
	let middle = drawn.row(64);
	let brightest = middle.iter().map(|texel| texel[1]).max().unwrap();
	let darkest = middle.iter().map(|texel| texel[1]).min().unwrap();
	assert!(brightest - darkest > 200, "{darkest} to {brightest}");
}

/// The same file may be a colour in one place and numbers in another.
#[test]
fn one_image_can_be_a_colour_and_numbers() {
	let Some(gpu) = gpu() else { return };
	let picture = Picture::new(16, 16, |x, y| [200, 40 + 12 * x as u8, 13 * y as u8, 255]).png();
	let material = |second: u32| {
		format!(
			r#""pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}},"metallicRoughnessTexture":{{"index":{second}}}}}"#
		)
	};
	let shared = Card::new(1.0, 1.0, &material(0), std::slice::from_ref(&picture)).load();
	let apart = Card::new(1.0, 1.0, &material(1), &[picture.clone(), picture]).load();
	let view = View::facing(3.0, 1.0);
	let shared = draw(gpu, &shared, &view, lamp(), 32);
	let apart = draw(gpu, &apart, &view, lamp(), 32);
	assert_eq!(shared.furthest(&apart), 0);
}

/// Files often keep occlusion, roughness, and metal in one texture, which is
/// then read once. It looks the same as when each has its own.
#[test]
fn packed_occlusion_looks_like_occlusion_on_its_own() {
	let Some(gpu) = gpu() else { return };
	let packed = Picture::new(16, 16, |x, y| {
		[40 + 12 * x as u8, 80 + 9 * y as u8, 60, 255]
	})
	.png();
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
	let view = View::facing(3.0, 1.0);
	let shared = draw(gpu, &shared, &view, light, 32);
	let apart = draw(gpu, &apart, &view, light, 32);
	assert_eq!(shared.furthest(&apart), 0);
	assert_ne!(shared.row(16)[2], shared.row(16)[29], "occlusion shows");
}

/// A normal map leans along the coordinates it is laid by, whichever set
/// those are.
#[test]
fn tangents_follow_the_coordinates_of_the_normal_map() {
	let Some(gpu) = gpu() else { return };
	let map = bumps(64, 1.0, 0.8).png();
	// Turned a quarter from the first set.
	let turned = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
	let mut first = Card::new(1.0, 1.0, BUMPY, std::slice::from_ref(&map));
	first.uvs = [turned; 2];
	let on_second = BUMPY.replace(r#"{"index":0}"#, r#"{"index":0,"texCoord":1}"#);
	let mut second = Card::new(1.0, 1.0, &on_second, &[map]);
	second.uvs[1] = turned;
	let view = View::facing(3.0, 1.0);
	let first = draw(gpu, &first.load(), &view, lamp(), 64);
	let second = draw(gpu, &second.load(), &view, lamp(), 64);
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
	let view = View::facing(3.0, 1.0);

	let red = Picture::new(4, 4, |_, _| [201, 35, 35, 255]);
	let red = ktx2(&[red], Ktx2Format::Bc7RgbaUnorm);
	let mut card = Card::unlit(1.0, 1.0, red);
	card.material = card.material.replace(
		r#""baseColorTexture""#,
		r#""baseColorFactor":[0,1,0,1],"baseColorTexture""#,
	);
	let drawn = draw(&gpu, &card.load(), &view, lamp(), 16);
	assert_eq!(drawn.stats.unreadable_textures, 1);
	let [red, green, ..] = drawn.row(8)[8];
	assert!(green > 200 && red < 120, "red {red}, green {green}");

	let map = bumps(64, 1.0, 0.25);
	let two = ktx2(std::slice::from_ref(&map), Ktx2Format::Bc5RgUnorm);
	let two = draw(
		&gpu,
		&Card::new(1.0, 1.0, BUMPY, &[two]).load(),
		&view,
		lamp(),
		64,
	);
	let three = draw(
		&gpu,
		&Card::new(1.0, 1.0, BUMPY, &[map.png()]).load(),
		&view,
		lamp(),
		64,
	);
	assert_eq!(two.stats.unreadable_textures, 0);
	assert!(two.furthest(&three) <= 2, "{}", two.furthest(&three));
}
