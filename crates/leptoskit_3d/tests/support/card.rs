//! Draws a square card that wears a material, so that a test can look at what
//! light does with it. Machines with no GPU adapter have no device to draw on.

#![allow(dead_code)]

use std::sync::Arc;
use std::sync::OnceLock;

use leptoskit_3d::glam::Vec3;
use leptoskit_3d::*;

use super::fixture::Builder;
use super::fixture::base64;

/// One device for every test, as an app has one per process.
pub fn gpu() -> Option<&'static Gpu> {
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

/// How a normal map stores the direction `normal`, of any length.
pub fn normal_texel(normal: Vec3) -> [u8; 4] {
	let texel = (normal.normalize_or(Vec3::Z) * 0.5 + 0.5) * 255.0;
	[texel.x, texel.y, texel.z, 255.0].map(|channel| channel.round() as u8)
}

/// An upright square, `side` metres wide, that faces +z at the origin.
pub struct Card {
	pub side: f32,
	/// Where its first and second texture coordinates are at its corners:
	/// lower left, lower right, upper right, and upper left.
	pub uvs: [[[f32; 2]; 4]; 2],
	/// The tangent at every corner, if the file has any.
	pub tangent: Option<[f32; 4]>,
	/// The linear colour at every corner, if the file has any.
	pub color: Option<[f32; 4]>,
	/// A glTF material, without its braces.
	pub material: String,
	/// The image files its textures `0`, `1`, and so on show.
	pub images: Vec<Vec<u8>>,
	/// The files beside it, by name.
	pub files: Vec<(String, Vec<u8>)>,
	/// Whether it lies on its back, facing +y with its upper edge at -z.
	pub lying: bool,
}

impl Card {
	pub fn new(side: f32, repeats: f32, material: &str, images: &[Vec<u8>]) -> Self {
		let uvs = [
			[0.0, repeats],
			[repeats, repeats],
			[repeats, 0.0],
			[0.0, 0.0],
		];
		Self {
			side,
			uvs: [uvs; 2],
			tangent: None,
			color: None,
			material: material.to_owned(),
			images: images.to_vec(),
			files: Vec::new(),
			lying: false,
		}
	}

	/// A card that shows `image` as it is, whatever the light.
	pub fn unlit(side: f32, repeats: f32, image: Vec<u8>) -> Self {
		Self::new(
			side,
			repeats,
			r#""pbrMetallicRoughness":{"baseColorTexture":{"index":0}},"extensions":{"KHR_materials_unlit":{}}"#,
			&[image],
		)
	}

	pub fn load(&self) -> Arc<Asset> {
		Arc::new(self.try_load().unwrap())
	}

	pub fn try_load(&self) -> Result<Asset, LoadError> {
		Asset::from_slice_with(&self.glb(), |name| self.file(name))
	}

	/// The file called `name` beside it.
	pub fn file(&self, name: &str) -> Result<Vec<u8>, String> {
		let file = self.files.iter().find(|(file, _)| file == name);
		file.map(|(_, bytes)| bytes.clone())
			.ok_or_else(|| format!("{name} is not there"))
	}

	pub fn glb(&self) -> Vec<u8> {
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
		let mut everywhere = |name, value: Option<[f32; 4]>| {
			value.map_or_else(String::new, |value| {
				format!(
					r#","{name}":{}"#,
					builder.floats(&value.repeat(4), 4, false)
				)
			})
		};
		let more = everywhere("TANGENT", self.tangent) + &everywhere("COLOR_0", self.color);
		let index = builder.u16s(&[0, 1, 2, 0, 2, 3], 1);

		let images: Vec<String> = self
			.images
			.iter()
			.map(|image| format!(r#"{{"uri":"data:;base64,{}"}}"#, base64(image)))
			.collect();
		let textures: Vec<String> = (0..images.len())
			.map(|image| format!(r#"{{"source":{image}}}"#))
			.collect();
		let rotation = if self.lying {
			"[-0.70710678,0,0,0.70710678]"
		} else {
			"[0,0,0,1]"
		};
		builder.glb(&format!(
			r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"card","mesh":0,"rotation":{rotation}}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal},"TEXCOORD_0":{first},"TEXCOORD_1":{second}{more}}},"indices":{index},"material":0}}]}}],
"images":[{}],
"textures":[{}],
"materials":[{{{}}}]"#,
			images.join(","),
			textures.join(","),
			self.material,
		))
	}
}

/// A camera at `eye`, looking at the origin, whose view at `distance` metres
/// is `height` metres tall.
pub struct View {
	pub eye: Vec3,
	pub height: f32,
	pub distance: f32,
}

impl View {
	/// Near enough that a card a metre wide fills the picture.
	pub const NEAR: Self = Self {
		eye: Vec3::new(0.0, 0.0, 3.0),
		height: 1.0,
		distance: 3.0,
	};

	/// Straight on, so that a card `height` metres tall fills the picture.
	pub fn facing(distance: f32, height: f32) -> Self {
		Self {
			eye: Vec3::new(0.0, 0.0, distance),
			height,
			distance,
		}
	}
}

/// A square picture of a card, as rows of RGBA.
pub struct Drawn {
	pub size: u32,
	pub texels: Vec<[u8; 4]>,
	pub stats: FrameStats,
}

impl Drawn {
	/// The `pixels` that `renderer` just drew.
	pub fn new(renderer: &Renderer, pixels: &[u8], size: u32) -> Self {
		Self {
			size,
			texels: pixels.as_chunks::<4>().0.to_vec(),
			stats: renderer.stats(),
		}
	}

	pub fn row(&self, y: u32) -> &[[u8; 4]] {
		let start = (y * self.size) as usize;
		&self.texels[start..start + self.size as usize]
	}

	pub fn middle(&self) -> [u8; 4] {
		self.row(self.size / 2)[self.size as usize / 2]
	}

	/// The furthest any channel is from the same one in `other`.
	pub fn furthest(&self, other: &Self) -> u8 {
		let pairs = self
			.texels
			.iter()
			.flatten()
			.zip(other.texels.iter().flatten());
		pairs.map(|(a, b)| a.abs_diff(*b)).max().unwrap()
	}

	/// The average light in green that came from the card, before the tone
	/// curve.
	pub fn reflected(&self) -> f32 {
		let light = self.texels.iter().map(|&[red, green, blue, _]| {
			let [_, green, _] = untoned([red, green, blue].map(linear));
			green
		});
		light.sum::<f32>() / self.texels.len() as f32
	}

	/// The average light of the picture's green channel.
	pub fn light(&self) -> f32 {
		let light = self.texels.iter().map(|texel| linear(texel[1]));
		light.sum::<f32>() / self.texels.len() as f32
	}
}

/// Takes back the default tone curve, Khronos PBR Neutral, from linear light.
/// The part of the curve that rounds off highlights is refused.
fn untoned(mapped: [f32; 3]) -> [f32; 3] {
	const HIGHLIGHTS: f32 = 0.76;
	const OFFSET: f32 = 0.04;
	const TOE: f32 = 6.25;

	let least = mapped.into_iter().fold(f32::INFINITY, f32::min);
	let most = mapped.into_iter().fold(0.0, f32::max);
	assert!(most < HIGHLIGHTS, "too bright to measure: {mapped:?}");

	let offset = if least < OFFSET {
		(least / TOE).sqrt() - least
	} else {
		OFFSET
	};
	mapped.map(|channel| channel + offset)
}

// The curve of sRGB: a line for the darkest values, and a power for the rest.
const LINE_END: f32 = 0.040_45;
const LINE_SLOPE: f32 = 12.92;
const LINE_OFFSET: f32 = 0.055;
const POWER: f32 = 2.4;

/// The light an sRGB value stands for.
pub fn linear(value: u8) -> f32 {
	let value = f32::from(value) / 255.0;

	if value <= LINE_END {
		value / LINE_SLOPE
	} else {
		((value + LINE_OFFSET) / (1.0 + LINE_OFFSET)).powf(POWER)
	}
}

/// The sRGB value that stands for a light.
pub fn encoded(light: f32) -> u8 {
	let value = if light <= LINE_END / LINE_SLOPE {
		light * LINE_SLOPE
	} else {
		light.powf(1.0 / POWER) * (1.0 + LINE_OFFSET) - LINE_OFFSET
	};

	(value * 255.0).round() as u8
}

pub fn draw(gpu: &Gpu, card: &Arc<Asset>, view: &View, light: Light, size: u32) -> Drawn {
	draw_after(gpu, card, view, light, &[], size)
}

/// [`draw`], with `lamps` beside the sun.
pub fn draw_by_lamps(
	gpu: &Gpu,
	card: &Arc<Asset>,
	view: &View,
	light: Light,
	lamps: &[PunctualLight],
	size: u32,
) -> Drawn {
	let lamps = Op::SetPunctualLights(lamps.to_vec());
	draw_after(gpu, card, view, light, &[lamps], size)
}

/// [`draw`], once `ops` have changed the scene. The card is node 1.
pub fn draw_after(
	gpu: &Gpu,
	card: &Arc<Asset>,
	view: &View,
	light: Light,
	ops: &[Op],
	size: u32,
) -> Drawn {
	let mut renderer = stage(gpu, card, view, light, ops);
	let pixels = renderer.render_to_rgba(size, size).unwrap();

	Drawn::new(&renderer, &pixels, size)
}

/// The scene that [`draw_after`] draws.
pub fn stage(gpu: &Gpu, card: &Arc<Asset>, view: &View, light: Light, ops: &[Op]) -> Renderer {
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
	world.apply(ops.to_vec());
	renderer.advance(0.0);
	renderer
}

/// A lamp from the upper right and nothing else, so that slopes show.
pub fn lamp() -> Light {
	Light {
		direction: [-0.5, -0.4, -0.8],
		color: [1.0; 3],
		intensity: 2.0,
		ambient: 0.0,
		shadow: 0.0,
		..Light::default()
	}
}
