//! Puts an asset's images on the GPU, each as what its materials read it as.

use std::collections::HashMap;
use std::collections::HashSet;

use crate::asset::Asset;
use crate::asset::Image;
use crate::asset::SamplerDesc;
use crate::asset::TextureRef;
use crate::ktx2::Ktx2Image;
use crate::mips;
use crate::mips::Level;
use crate::mips::TextureUse;

/// How many samples a texture seen at a slant may take along its long side.
const ANISOTROPY: u16 = 8;

/// A texture on the GPU, and where the normal map it may be keeps its
/// [spread](crate::mips::spread_levels).
#[derive(Clone)]
pub(crate) struct Texture {
	pub view: wgpu::TextureView,
	pub spread: Spread,
}

/// Where a normal map says how much the normals in each of its mips disagree.
#[derive(Clone)]
pub(crate) enum Spread {
	/// Nowhere: it is not a normal map, or its format cannot be read here.
	Unknown,
	/// In its own blue channel.
	Blue,
	/// In a texture of its own, half the size, because its format has two
	/// channels.
	Beside(wgpu::TextureView),
}

/// The textures and samplers of one asset's materials, each made once
/// however many materials share it.
pub(crate) struct Textures<'a> {
	device: &'a wgpu::Device,
	queue: &'a wgpu::Queue,
	caps: &'a leptoskit_gpu::Capabilities,
	asset: &'a Asset,
	uploaded: HashMap<(usize, TextureUse), Option<Texture>>,
	samplers: HashMap<SamplerDesc, wgpu::Sampler>,
	unreadable: HashSet<usize>,
}

impl<'a> Textures<'a> {
	pub fn new(
		device: &'a wgpu::Device,
		queue: &'a wgpu::Queue,
		caps: &'a leptoskit_gpu::Capabilities,
		asset: &'a Asset,
	) -> Self {
		Self {
			device,
			queue,
			caps,
			asset,
			uploaded: HashMap::new(),
			samplers: HashMap::new(),
			unreadable: HashSet::new(),
		}
	}

	/// How many images this GPU cannot read.
	pub fn unreadable(&self) -> u32 {
		self.unreadable.len() as u32
	}

	/// The texture in a material's slot, or `None` when the slot is empty or
	/// this GPU cannot read what is in it.
	pub fn texture(&mut self, slot: Option<TextureRef>, usage: TextureUse) -> Option<Texture> {
		let index = slot?.image;

		if let Some(texture) = self.uploaded.get(&(index, usage)) {
			return texture.clone();
		}

		let image = &self.asset.images[index];
		let texture = self.upload(image, usage);

		if texture.is_none() && self.unreadable.insert(index) {
			let format = image.ktx2.as_ref().map(|ktx2| ktx2.format);
			log::warn!(
				"the GPU cannot read the texture {:?} ({format:?}), so its materials draw without it",
				image.name,
			);
		}

		self.uploaded.insert((index, usage), texture.clone());
		texture
	}

	pub fn sampler(&mut self, desc: SamplerDesc) -> wgpu::Sampler {
		let device = self.device;
		self.samplers
			.entry(desc)
			.or_insert_with(|| material_sampler(device, desc))
			.clone()
	}

	fn upload(&self, image: &Image, usage: TextureUse) -> Option<Texture> {
		match &image.ktx2 {
			Some(ktx2) => self.upload_ktx2(ktx2, usage),
			None => Some(self.upload_pixels(image, usage)),
		}
	}

	fn upload_ktx2(&self, ktx2: &Ktx2Image, usage: TextureUse) -> Option<Texture> {
		if usage == TextureUse::Normal {
			return self.upload_ktx2_normals(ktx2);
		}

		let srgb = matches!(usage, TextureUse::Color(_));
		let view = ktx2.upload_as(
			ktx2.format.with_srgb(srgb),
			self.device,
			self.queue,
			self.caps,
		)?;
		Some(Texture {
			view,
			spread: Spread::Unknown,
		})
	}

	/// A normal map's own levels, when the GPU reads its format, with the
	/// spread worked out from its full size.
	fn upload_ktx2_normals(&self, ktx2: &Ktx2Image) -> Option<Texture> {
		if let Some(image) = ktx2.to_rgba8() {
			return Some(self.upload_pixels(&image, TextureUse::Normal));
		}

		let format = ktx2.format.with_srgb(false);
		let view = ktx2.upload_as(format, self.device, self.queue, self.caps);

		let Some(texels) = ktx2.decode_bc5() else {
			// The other block formats would each need a decoder of their own.
			return Some(Texture {
				view: view?,
				spread: Spread::Unknown,
			});
		};

		let Some(view) = view else {
			let pixels = texels.iter().flat_map(|[x, y]| [*x, *y, 0, u8::MAX]);
			let image = Image::from_pixels(ktx2.width, ktx2.height, pixels.collect());

			return Some(self.upload_pixels(&image, TextureUse::Normal));
		};

		let levels = mips::spread_levels(ktx2.width, ktx2.height, &texels);

		let spread = if levels.is_empty() {
			Spread::Unknown
		} else {
			Spread::Beside(self.upload_levels(&levels, wgpu::TextureFormat::R8Unorm))
		};

		Some(Texture { view, spread })
	}

	fn upload_pixels(&self, image: &Image, usage: TextureUse) -> Texture {
		let (format, spread) = match usage {
			TextureUse::Color(_) => (wgpu::TextureFormat::Rgba8UnormSrgb, Spread::Unknown),
			TextureUse::Normal => (wgpu::TextureFormat::Rgba8Unorm, Spread::Blue),
			TextureUse::Data => (wgpu::TextureFormat::Rgba8Unorm, Spread::Unknown),
		};
		let view = self.upload_levels(&mips::chain(image, usage), format);

		Texture { view, spread }
	}

	fn upload_levels(
		&self,
		levels: &[Level<'_>],
		format: wgpu::TextureFormat,
	) -> wgpu::TextureView {
		let size = |level: &Level<'_>| wgpu::Extent3d {
			width: level.width,
			height: level.height,
			depth_or_array_layers: 1,
		};
		let texture = self.device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d texture"),
			size: size(&levels[0]),
			mip_level_count: levels.len() as u32,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		});

		for (mip, level) in levels.iter().enumerate() {
			self.queue.write_texture(
				wgpu::TexelCopyTextureInfo {
					texture: &texture,
					mip_level: mip as u32,
					origin: wgpu::Origin3d::ZERO,
					aspect: wgpu::TextureAspect::All,
				},
				&level.pixels,
				wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(level.pixels.len() as u32 / level.height),
					rows_per_image: None,
				},
				size(level),
			);
		}

		texture.create_view(&wgpu::TextureViewDescriptor::default())
	}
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
