//! What colour the surfaces of a model are, on the CPU, from any texture the
//! renderer can show.

use std::collections::HashMap;
use std::sync::Arc;

use glam::Mat4;
use glam::Vec2;
use glam::Vec3;

use crate::asset::Asset;
use crate::asset::Ground;
use crate::asset::Image;
use crate::asset::Material;
use crate::asset::NamedImage;
use crate::asset::TextureRef;
use crate::asset::Vertex;
use crate::image::ImageKey;
use crate::ktx2::Ktx2Format;
use crate::ktx2::Ktx2Image;
use crate::mips;

/// A texture the CPU can read.
pub(super) struct Picture {
	size: [u32; 2],
	/// Red, green, blue, and alpha.
	texels: Vec<[u8; 4]>,
}

/// Textures by what they show, each read once.
#[derive(Default)]
pub(super) struct Pictures(HashMap<(ImageKey, u32), Arc<Picture>>);

/// The most texels across that a bounce of light needs of a colour.
const COLOR: u32 = 128;
/// The most texels across that a leaf cut out of a texture needs.
pub(super) const OUTLINE: u32 = 1024;

impl Picture {
	/// `image`, read again if the GPU has the only copy of it. It holds no more
	/// memory afterwards than it did before.
	fn of(image: &NamedImage, most: u32) -> Self {
		let was_released = image.resident().is_none();
		let picture = match image.load() {
			Ok(image) => Self::new(&image, most),
			Err(error) => Self::unread(&error),
		};

		if was_released {
			image.release();
		}

		picture
	}

	/// `image`, at most `most` texels wide if it has mips that small.
	fn new(image: &Image, most: u32) -> Self {
		let Some(ktx2) = &image.ktx2 else {
			return Self {
				size: [image.width, image.height],
				texels: image.pixels.as_chunks::<4>().0.to_vec(),
			};
		};
		let level = ktx2.levels.iter().find(|level| level.width <= most);
		let level = level.or(ktx2.levels.last()).filter(|level| {
			let blocks = level.width.div_ceil(4) as usize * level.height.div_ceil(4) as usize;
			// Of the smallest blocks there are.
			level.data.len() >= blocks * 4
		});
		let Some(level) = level else {
			return Self::white();
		};
		let size = [level.width, level.height];

		match texels(ktx2, size, &level.data) {
			Ok(texels) => Self { size, texels },
			Err(error) => Self::unread(error),
		}
	}

	/// What stands in for a texture that `error` keeps the CPU from reading.
	fn unread(error: &str) -> Self {
		log::warn!(
			target: leptoskit_log::target::GPU,
			"a texture that light bounces off counts as white: {error}"
		);
		Self::white()
	}

	fn white() -> Self {
		Self {
			size: [1; 2],
			texels: vec![[u8::MAX; 4]],
		}
	}

	/// The texel at `at`, which repeats.
	pub fn read(&self, at: Vec2) -> [u8; 4] {
		let texel = |value: f32, size: u32| {
			let inside = (value - value.floor()) * size as f32;
			(inside as u32).min(size - 1)
		};
		let [width, height] = self.size;
		self.texels[(texel(at.y, height) * width + texel(at.x, width)) as usize]
	}

	fn mean_color(&self) -> Vec3 {
		self.texels.iter().copied().map(linear).sum::<Vec3>() / self.texels.len() as f32
	}
}

/// The colour that a texel of a colour texture stands for.
fn linear(texel: [u8; 4]) -> Vec3 {
	mips::linear(texel).truncate()
}

/// The texels of a level of `image`.
fn texels(image: &Ktx2Image, size: [u32; 2], data: &[u8]) -> Result<Vec<[u8; 4]>, &'static str> {
	use Ktx2Format as F;

	let decode = match image.format {
		F::Rgba8Unorm | F::Rgba8UnormSrgb => return Ok(data.as_chunks::<4>().0.to_vec()),
		F::Rgba16Float => return Err("it has half floats"),
		F::Bc1RgbaUnorm | F::Bc1RgbaUnormSrgb => texture2ddecoder::decode_bc1a,
		F::Bc3RgbaUnorm | F::Bc3RgbaUnormSrgb => texture2ddecoder::decode_bc3,
		F::Bc4RUnorm => texture2ddecoder::decode_bc4,
		F::Bc5RgUnorm => texture2ddecoder::decode_bc5,
		F::Bc7RgbaUnorm | F::Bc7RgbaUnormSrgb => texture2ddecoder::decode_bc7,
		F::Etc2Rgba8Unorm | F::Etc2Rgba8UnormSrgb => texture2ddecoder::decode_etc2_rgba8,
		F::Astc4x4Unorm | F::Astc4x4UnormSrgb => texture2ddecoder::decode_astc_4_4,
		F::Astc6x6Unorm | F::Astc6x6UnormSrgb => texture2ddecoder::decode_astc_6_6,
		F::Astc8x8Unorm | F::Astc8x8UnormSrgb => texture2ddecoder::decode_astc_8_8,
	};

	let [width, height] = size.map(|side| side as usize);
	let mut pixels = vec![0_u32; width * height];
	decode(data, width, height, &mut pixels)?;
	let texels = pixels.into_iter().map(|pixel| {
		let [blue, green, red, alpha] = pixel.to_le_bytes();
		[red, green, blue, alpha]
	});
	Ok(texels.collect())
}

impl Pictures {
	pub fn get(&mut self, image: &NamedImage, most: u32) -> Arc<Picture> {
		let picture = self.0.entry((image.key, most));
		Arc::clone(picture.or_insert_with(|| Arc::new(Picture::of(image, most))))
	}
}

/// How much of each colour of light a surface sends on.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Color {
	/// To the side that the light falls on.
	pub back: Vec3,
	/// To the other side, as a leaf does.
	pub through: Vec3,
}

/// A texture, and which texture coordinates it has.
type Layer = (Arc<Picture>, u8);

/// What a material sends on.
pub(super) enum Paint {
	Ordinary(Box<Coat>),
	Ground(Box<Earth>),
}

/// What an ordinary material sends on.
pub(super) struct Coat {
	material: Material,
	color: Option<Layer>,
	metal: Option<Layer>,
	/// Of what comes through: its colour, and how much it is.
	through_color: Option<Layer>,
	through_share: Option<Layer>,
}

/// What [`Ground`] sends back.
pub(super) struct Earth {
	mask: Arc<Picture>,
	/// Dry earth, damp earth, and silt.
	layers: [Vec3; 3],
	tint: Vec3,
	/// From the world to where the mask lies.
	to_mask: Mat4,
	corner: Vec2,
	side: f32,
	wet: Vec3,
}

/// A point on a triangle.
pub(super) struct Point<'a> {
	pub place: Vec3,
	pub corners: [&'a Vertex; 3],
	/// How much each corner counts there.
	pub parts: [f32; 3],
}

/// The texture coordinates of `vertex` in one of its two sets.
pub(super) fn uv(vertex: &Vertex, set: u8) -> Vec2 {
	let [u0, v0, u1, v1] = vertex.uv;

	if set == 0 {
		Vec2::new(u0, v0)
	} else {
		Vec2::new(u1, v1)
	}
}

impl Point<'_> {
	/// What `layer` has here, each channel from 0 to 1, or ones without it.
	fn read(&self, layer: Option<&Layer>) -> [f32; 4] {
		layer.map_or([1.0; 4], |(picture, set)| {
			let place = self.blend(|corner| uv(corner, *set).extend(0.0));
			picture
				.read(place.truncate())
				.map(|value| f32::from(value) / 255.0)
		})
	}

	/// The colour that `layer` has here, or white without it.
	fn tint(&self, layer: Option<&Layer>) -> Vec3 {
		layer.map_or(Vec3::ONE, |(picture, set)| {
			let place = self.blend(|corner| uv(corner, *set).extend(0.0));
			linear(picture.read(place.truncate()))
		})
	}

	fn color(&self) -> Vec3 {
		self.blend(|corner| {
			let [red, green, blue, _] = corner.color.map(|value| f32::from(value) / 255.0);
			Vec3::new(red, green, blue)
		})
	}

	fn blend(&self, of: impl Fn(&Vertex) -> Vec3) -> Vec3 {
		let corners = self.corners.iter().zip(self.parts);
		corners.map(|(corner, part)| of(corner) * part).sum()
	}
}

impl Paint {
	/// The paint of `material` on a model of `asset` at `root`.
	pub fn new(asset: &Asset, material: &Material, root: Mat4, pictures: &mut Pictures) -> Self {
		if let Some(ground) = material.ground.and_then(|index| asset.grounds.get(index)) {
			return Self::Ground(Box::new(Earth::new(ground, material, root, pictures)));
		}

		let mut read = |texture: Option<TextureRef>| {
			let texture = texture?;
			let image = asset.images.get(texture.image)?;
			Some((pictures.get(image, COLOR), texture.tex_coord))
		};
		let thin = material.thin.as_ref();

		Self::Ordinary(Box::new(Coat {
			color: read(material.base_color_texture),
			metal: read(material.metallic_roughness_texture),
			through_color: read(thin.and_then(|thin| thin.color_texture)),
			through_share: read(thin.and_then(|thin| thin.share_texture)),
			material: material.clone(),
		}))
	}

	/// How much of each colour of light the surface sends on at `point`.
	pub fn at(&self, point: &Point<'_>) -> Color {
		/// Nothing sends back all of it.
		const MOST: Vec3 = Vec3::splat(0.95);

		let Color { back, through } = match self {
			Self::Ground(earth) => earth.at(point),
			Self::Ordinary(coat) => coat.at(point),
		};

		Color {
			back: back.clamp(Vec3::ZERO, MOST),
			through: through.clamp(Vec3::ZERO, MOST),
		}
	}
}

impl Coat {
	fn at(&self, point: &Point<'_>) -> Color {
		/// What a surface that isn't metal sends back like a mirror.
		const SHEEN: f32 = 0.04;

		let color = point.color();
		let base = Vec3::from_slice(&self.material.base_color) * color;
		let base = base * point.tint(self.color.as_ref());
		let [_, _, metal, _] = point.read(self.metal.as_ref());
		let sheen = SHEEN * (1.0 - self.material.metallic * metal);
		let back = base * (1.0 - sheen);

		let Some(thin) = &self.material.thin else {
			return Color {
				back: back + sheen,
				through: Vec3::ZERO,
			};
		};
		let [.., share] = point.read(self.through_share.as_ref());
		let share = thin.share * (1.0 - self.material.metallic * metal) * share;
		let through = Vec3::from(thin.color) * color * point.tint(self.through_color.as_ref());
		Color {
			back: back * (1.0 - share) + sheen,
			through: through * share,
		}
	}
}

impl Earth {
	fn new(ground: &Ground, material: &Material, root: Mat4, pictures: &mut Pictures) -> Self {
		let mask = pictures.get(&ground.mask, OUTLINE);
		let mut mean = |index: usize| {
			let layer = ground.colors.get(index).or(ground.colors.last());
			layer.map_or(Vec3::ONE, |layer| pictures.get(layer, COLOR).mean_color())
		};
		Self {
			mask,
			layers: [mean(0), mean(1), mean(2)],
			tint: Vec3::from_slice(&material.base_color),
			to_mask: Ground::to_mask(root),
			corner: ground.corner.into(),
			side: ground.side,
			wet: ground.wet_color.into(),
		}
	}

	/// As `read_surface` in `shader/ground.wgsl` blends the layers, with the
	/// same height everywhere.
	fn at(&self, point: &Point<'_>) -> Color {
		let Vec3 {
			x: east, z: south, ..
		} = self.to_mask.transform_point3(point.place);
		let on = Vec2::new(east - self.corner.x, self.corner.y - south) / self.side;
		let inside = on.clamp(Vec2::ZERO, Vec2::splat(0.9999));
		let [wetness, silt, _, water] =
			self.mask.read(inside).map(|value| f32::from(value) / 255.0);
		let damp = ((wetness - 40.0 / 255.0) / (88.0 / 255.0)).clamp(0.0, 1.0);
		let bare = 1.0 - silt;

		// How much of each layer is there, and then of what is seen of it.
		let share = (Vec3::new(bare * (1.0 - damp), bare * damp, silt) - 0.1).max(Vec3::ZERO);
		let shown = (share - 0.2 * share.max_element()).max(Vec3::ZERO);
		let shown = shown / shown.element_sum().max(1.0e-6);

		let layers = self.layers.iter().zip(shown.to_array());
		let color: Vec3 = layers.map(|(layer, part)| *layer * part).sum();
		let soaked = wetness.max((water * 10.0).clamp(0.0, 1.0));
		let color = color * self.tint * Vec3::ONE.lerp(self.wet, soaked);
		Color {
			back: color * point.color(),
			through: Vec3::ZERO,
		}
	}
}
