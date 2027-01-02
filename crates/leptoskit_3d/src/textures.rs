//! Puts an asset's images on the GPU, each as what its materials read it as.
// A WebGPU texture belongs to one thread in a browser, where there is only one.
#![cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Weak;

use crate::asset::Asset;
use crate::asset::Ground;
use crate::asset::Image;
use crate::asset::NamedImage;
use crate::asset::SamplerDesc;
use crate::asset::TextureRef;
use crate::image::ImageKey;
use crate::ktx2::Ktx2Image;
use crate::mips;
use crate::mips::Cover;
use crate::mips::Level;
use crate::mips::TextureUse;

/// How many samples a texture seen at a slant may take along its long side.
const ANISOTROPY: u16 = 8;

/// A texture on the GPU, and where the normal map it may be keeps its
/// [spread](crate::mips::spread_levels).
pub(crate) struct Texture {
	pub view: wgpu::TextureView,
	pub spread: Spread,
	bytes: u64,
}

/// Where a normal map says how much the normals in each of its mips disagree.
pub(crate) enum Spread {
	/// Nowhere: it is not a normal map, or its format cannot be read here.
	Unknown,
	/// In its own blue channel.
	Blue,
	/// In a texture of its own, half the size, because its format has two
	/// channels.
	Beside(wgpu::TextureView),
	/// Only as an average, for each layer and each of its levels.
	Average(Vec<Vec<f32>>),
}

/// One device's textures and samplers, each made once however many assets
/// read it. A texture lasts as long as some asset holds it.
#[derive(Default)]
pub(crate) struct TextureStore {
	textures: HashMap<TextureKey, StoredTexture>,
	samplers: HashMap<SamplerDesc, wgpu::Sampler>,
}

/// What sets a texture apart.
#[derive(Clone, PartialEq, Eq, Hash)]
struct TextureKey {
	/// The pictures in layer order.
	images: Vec<ImageKey>,
	usage: TextureUse,
	/// Whether shaders read it as layers, however few they are.
	layered: bool,
}

struct StoredTexture {
	texture: Weak<Texture>,
	bytes: u64,
}

impl TextureStore {
	/// How many textures some asset holds.
	pub fn len(&self) -> usize {
		self.textures
			.values()
			.filter(|stored| stored.texture.strong_count() > 0)
			.count()
	}

	/// Forgets the textures that no asset holds any more.
	pub fn sweep(&mut self) -> u64 {
		let mut bytes = 0;
		self.textures.retain(|_, stored| {
			let live = stored.texture.strong_count() > 0;

			if live {
				bytes += stored.bytes;
			}

			live
		});
		bytes
	}

	/// The texture some asset already made of these images, or the one that
	/// `upload` makes.
	fn get_or_upload(
		&mut self,
		images: &[NamedImage],
		usage: TextureUse,
		layered: bool,
		upload: impl FnOnce() -> Option<Texture>,
	) -> Option<Arc<Texture>> {
		let key = TextureKey {
			images: images.iter().map(|image| image.key).collect(),
			usage,
			layered,
		};

		if let Some(texture) = self
			.textures
			.get(&key)
			.and_then(|stored| stored.texture.upgrade())
		{
			return Some(texture);
		}

		let texture = Arc::new(upload()?);
		let stored = StoredTexture {
			texture: Arc::downgrade(&texture),
			bytes: texture.bytes,
		};
		self.textures.insert(key, stored);
		Some(texture)
	}
}

/// What ground reads beside its material.
pub(crate) struct GroundTextures {
	pub mask: Arc<Texture>,
	pub colors: Arc<Texture>,
	pub normals: Arc<Texture>,
	pub surfaces: Arc<Texture>,
}

/// What one asset's materials read, from the device's store or put there.
pub(crate) struct Textures<'a> {
	device: &'a wgpu::Device,
	queue: &'a wgpu::Queue,
	caps: &'a leptoskit_gpu::Capabilities,
	asset: &'a Asset,
	store: &'a mut TextureStore,
	held: Vec<Arc<Texture>>,
	/// The keys of images this GPU cannot read.
	unreadable: HashSet<ImageKey>,
}

impl<'a> Textures<'a> {
	pub fn new(
		device: &'a wgpu::Device,
		queue: &'a wgpu::Queue,
		caps: &'a leptoskit_gpu::Capabilities,
		asset: &'a Asset,
		store: &'a mut TextureStore,
	) -> Self {
		Self {
			device,
			queue,
			caps,
			asset,
			store,
			held: Vec::new(),
			unreadable: HashSet::new(),
		}
	}

	/// How many images this GPU cannot read.
	pub fn unreadable(&self) -> u32 {
		self.unreadable.len() as u32
	}

	/// The textures the materials read, for the asset to hold.
	pub fn into_held(self) -> Vec<Arc<Texture>> {
		// All slots and ground layers have had a turn, including cache hits.
		for image in self.asset.all_images() {
			image.release();
		}

		self.held
	}

	/// The texture in a material's slot, or `None` when the slot is empty or
	/// this GPU cannot read what is in it.
	pub fn texture(
		&mut self,
		slot: Option<TextureRef>,
		mut usage: TextureUse,
	) -> Option<Arc<Texture>> {
		let image = &self.asset.images[slot?.image];

		// The mips of a KTX2 file are its own, whatever its alpha does.
		if image.is_ktx2() && matches!(usage, TextureUse::Color(_)) {
			usage = TextureUse::Color(Cover::Ignored);
		}

		self.hold(std::slice::from_ref(image), usage, false)
	}

	/// The textures of ground, or `None` when this GPU cannot read them all.
	pub fn ground(&mut self, ground: &Ground) -> Option<GroundTextures> {
		let color = TextureUse::Color(Cover::Ignored);
		let mask = std::slice::from_ref(&ground.mask);

		Some(GroundTextures {
			mask: self.hold(mask, TextureUse::Data, false)?,
			colors: self.hold(&ground.colors, color, true)?,
			normals: self.hold(&ground.normals, TextureUse::Normal, true)?,
			surfaces: self.hold(&ground.surfaces, TextureUse::Data, true)?,
		})
	}

	/// The texture made of `images`, kept for as long as the asset is.
	fn hold(
		&mut self,
		images: &[NamedImage],
		usage: TextureUse,
		layered: bool,
	) -> Option<Arc<Texture>> {
		// Taken out so that the store can call back to upload.
		let mut store = std::mem::take(self.store);
		let texture = store.get_or_upload(images, usage, layered, || {
			let read =
				|image: &NamedImage| image.load().map_err(|error| log::error!("{error}")).ok();

			if layered {
				let layers = images.iter().map(read).collect::<Option<Vec<_>>>()?;
				self.upload_layers(&layers, usage)
			} else {
				self.upload(read(&images[0])?.as_ref(), usage)
			}
		});
		*self.store = store;

		if let Some(texture) = &texture {
			self.held.push(texture.clone());
			return Some(texture.clone());
		}

		for image in images {
			if self.unreadable.insert(image.key) {
				let name = &image.name;
				let format = image
					.resident()
					.and_then(|i| i.ktx2.as_ref().map(|k| k.format));
				log::warn!(
					"the GPU cannot read the texture {name:?} ({format:?}), so its materials draw without it",
				);
			}
		}

		None
	}

	pub fn sampler(&mut self, desc: SamplerDesc) -> wgpu::Sampler {
		let device = self.device;
		self.store
			.samplers
			.entry(desc)
			.or_insert_with(|| material_sampler(device, desc))
			.clone()
	}

	/// What of an image goes on the GPU, or `None` when this GPU cannot read
	/// it.
	fn prepare<'i>(&self, image: &'i Image, usage: TextureUse) -> Option<Prepared<'i>> {
		let Some(ktx2) = &image.ktx2 else {
			let (format, spread) = match usage {
				TextureUse::Color(_) => {
					(wgpu::TextureFormat::Rgba8UnormSrgb, SpreadLevels::Unknown)
				}
				TextureUse::Normal => (wgpu::TextureFormat::Rgba8Unorm, SpreadLevels::Blue),
				TextureUse::Data => (wgpu::TextureFormat::Rgba8Unorm, SpreadLevels::Unknown),
			};
			return Some(Prepared {
				format,
				levels: mips::chain(image, usage),
				spread,
			});
		};

		if usage == TextureUse::Normal {
			return self.prepare_ktx2_normals(ktx2);
		}

		let srgb = matches!(usage, TextureUse::Color(_));
		Some(Prepared {
			format: ktx2.readable_as(ktx2.format.with_srgb(srgb), self.caps)?,
			levels: ktx2.stored_levels(),
			spread: SpreadLevels::Unknown,
		})
	}

	/// A normal map's own levels, when the GPU reads its format, with the
	/// spread worked out from its full size.
	fn prepare_ktx2_normals<'i>(&self, ktx2: &'i Ktx2Image) -> Option<Prepared<'i>> {
		let unpacked = |texels: &[[u8; 4]]| Prepared {
			format: wgpu::TextureFormat::Rgba8Unorm,
			levels: mips::normals(ktx2.width, ktx2.height, texels),
			spread: SpreadLevels::Blue,
		};

		if let Some(texels) = ktx2.rgba8() {
			return Some(unpacked(texels));
		}

		let format = ktx2.readable_as(ktx2.format.with_srgb(false), self.caps);

		let Some(texels) = ktx2.decode_bc5() else {
			// The other block formats would each need a decoder of their own.
			return Some(Prepared {
				format: format?,
				levels: ktx2.stored_levels(),
				spread: SpreadLevels::Unknown,
			});
		};

		let Some(format) = format else {
			let texels: Vec<[u8; 4]> = texels.iter().map(|[x, y]| [*x, *y, 0, u8::MAX]).collect();
			return Some(unpacked(&texels));
		};

		Some(Prepared {
			format,
			levels: ktx2.stored_levels(),
			spread: SpreadLevels::Beside(mips::spread_levels(ktx2.width, ktx2.height, &texels)),
		})
	}

	/// An image as a texture of its own.
	fn upload(&self, image: &Image, usage: TextureUse) -> Option<Texture> {
		let prepared = self.prepare(image, usage)?;
		let create = |format, levels: &[Level<'_>]| {
			create(self.device, self.queue, format, &[levels])
				.create_view(&wgpu::TextureViewDescriptor::default())
		};
		let spread = match &prepared.spread {
			SpreadLevels::Blue => Spread::Blue,
			SpreadLevels::Beside(levels) if !levels.is_empty() => {
				Spread::Beside(create(wgpu::TextureFormat::R8Unorm, levels))
			}
			SpreadLevels::Beside(_) | SpreadLevels::Unknown => Spread::Unknown,
		};

		Some(Texture {
			bytes: prepared.bytes(true),
			view: create(prepared.format, &prepared.levels),
			spread,
		})
	}

	/// Images as the layers of one texture. The loader has checked that they
	/// are alike.
	fn upload_layers(&self, images: &[Arc<Image>], usage: TextureUse) -> Option<Texture> {
		let prepared = images
			.iter()
			.map(|image| self.prepare(image, usage))
			.collect::<Option<Vec<_>>>()?;
		let layers: Vec<&[Level<'_>]> = prepared
			.iter()
			.map(|image| image.levels.as_slice())
			.collect();
		let format = prepared.first()?.format;
		let view = create(self.device, self.queue, format, &layers).create_view(
			&wgpu::TextureViewDescriptor {
				dimension: Some(wgpu::TextureViewDimension::D2Array),
				..wgpu::TextureViewDescriptor::default()
			},
		);

		Some(Texture {
			view,
			bytes: prepared.iter().map(|layer| layer.bytes(false)).sum(),
			spread: Spread::Average(prepared.iter().map(Prepared::average_spread).collect()),
		})
	}
}

/// An image as its levels go to the GPU.
struct Prepared<'a> {
	format: wgpu::TextureFormat,
	levels: Vec<Level<'a>>,
	spread: SpreadLevels,
}

/// Where a [`Prepared`] normal map keeps its [spread](mips::spread_levels).
enum SpreadLevels {
	Unknown,
	Blue,
	Beside(Vec<Level<'static>>),
}

impl Prepared<'_> {
	/// Includes whole edge blocks and every mip. Layer spread goes into a
	/// uniform instead of a texture.
	fn bytes(&self, separate_spread: bool) -> u64 {
		let extra = match &self.spread {
			SpreadLevels::Beside(levels) if separate_spread => levels.as_slice(),
			_ => &[],
		};

		self.levels
			.iter()
			.chain(extra)
			.map(|level| level.pixels.len() as u64)
			.sum()
	}

	/// How much the normals disagree in each level, over all of it.
	fn average_spread(&self) -> Vec<f32> {
		match &self.spread {
			SpreadLevels::Unknown => Vec::new(),
			SpreadLevels::Blue => {
				let blue = |level: &Level<'_>| {
					mips::average_spread(level.pixels.iter().skip(2).step_by(4))
				};
				self.levels.iter().map(blue).collect()
			}
			// The full size averages nothing, and is not among them.
			SpreadLevels::Beside(levels) => std::iter::once(0.0)
				.chain(
					levels
						.iter()
						.map(|level| mips::average_spread(level.pixels.iter())),
				)
				.collect(),
		}
	}
}

/// A texture of `format` with these layers, each a list of levels from the
/// full size down. All layers have the same sizes.
pub(crate) fn create(
	device: &wgpu::Device,
	queue: &wgpu::Queue,
	format: wgpu::TextureFormat,
	layers: &[&[Level<'_>]],
) -> wgpu::Texture {
	let (block_width, block_height) = format.block_dimensions();
	// The GPU stores whole blocks, even at the edges of odd sizes.
	let size = |level: &Level<'_>, layers| wgpu::Extent3d {
		width: level.width.next_multiple_of(block_width),
		height: level.height.next_multiple_of(block_height),
		depth_or_array_layers: layers,
	};
	let texture = device.create_texture(&wgpu::TextureDescriptor {
		label: Some("leptoskit_3d texture"),
		size: size(&layers[0][0], layers.len() as u32),
		mip_level_count: layers[0].len() as u32,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format,
		usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
		view_formats: &[],
	});

	for (layer, levels) in layers.iter().enumerate() {
		for (mip, level) in levels.iter().enumerate() {
			let rows = level.height.div_ceil(block_height);
			queue.write_texture(
				wgpu::TexelCopyTextureInfo {
					texture: &texture,
					mip_level: mip as u32,
					origin: wgpu::Origin3d {
						z: layer as u32,
						..wgpu::Origin3d::ZERO
					},
					aspect: wgpu::TextureAspect::All,
				},
				&level.pixels,
				wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(level.pixels.len() as u32 / rows),
					rows_per_image: Some(rows),
				},
				size(level, 1),
			);
		}
	}

	texture
}

fn material_sampler(device: &wgpu::Device, desc: SamplerDesc) -> wgpu::Sampler {
	// wgpu takes anisotropy only where every filter is linear.
	let (filter, anisotropy_clamp) = if desc.nearest {
		(wgpu::FilterMode::Nearest, 1)
	} else {
		(wgpu::FilterMode::Linear, ANISOTROPY)
	};

	device.create_sampler(&wgpu::SamplerDescriptor {
		label: Some("leptoskit_3d material"),
		address_mode_u: address(desc.repeat_u),
		address_mode_v: address(desc.repeat_v),
		mag_filter: filter,
		min_filter: filter,
		mipmap_filter: wgpu::MipmapFilterMode::Linear,
		anisotropy_clamp,
		..wgpu::SamplerDescriptor::default()
	})
}

fn address(mode: u8) -> wgpu::AddressMode {
	match mode {
		0 => wgpu::AddressMode::ClampToEdge,
		2 => wgpu::AddressMode::MirrorRepeat,
		_ => wgpu::AddressMode::Repeat,
	}
}
