//! The sky that the water mirrors.

use crate::gpu::Gpu;
use crate::ibl::HdrImage;

/// The mips that `sky_radiance` in `lighting.wgsl` reads, up to its roughest.
const LEVELS: u32 = 6;

pub(super) enum Sky {
	/// Whoever made it keeps it up to date.
	Texture(wgpu::TextureView),
	Picture {
		/// The width and height of the first level.
		size: [u32; 2],
		/// Each level's texels, as half floats.
		levels: Vec<Vec<u8>>,
		/// The [`Gpu::generation`] it was sent to, and what to read there.
		sent: Option<(u64, wgpu::TextureView)>,
	},
}

impl Sky {
	pub(super) fn from_picture(picture: &HdrImage) -> Self {
		let size = [picture.width, picture.height];
		let mut levels = vec![picture.to_rgba16f_bytes()];
		let mut last = None;

		while (levels.len() as u32) < LEVELS.min(size[0].max(size[1]).ilog2() + 1) {
			let half = halved(last.as_ref().unwrap_or(picture));
			levels.push(half.to_rgba16f_bytes());
			last = Some(half);
		}

		Self::Picture {
			size,
			levels,
			sent: None,
		}
	}

	/// The sky as a texture on `gpu`.
	pub(super) fn on(&mut self, gpu: &Gpu) -> &wgpu::TextureView {
		match self {
			Self::Texture(view) => view,
			Self::Picture { size, levels, sent } => {
				let generation = gpu.generation();
				let there = sent.take().filter(|(sent_to, _)| *sent_to == generation);
				let (_, view) =
					sent.insert(there.unwrap_or_else(|| (generation, send(gpu, *size, levels))));
				view
			}
		}
	}
}

fn send(gpu: &Gpu, size: [u32; 2], levels: &[Vec<u8>]) -> wgpu::TextureView {
	let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
		label: Some("water sky"),
		size: wgpu::Extent3d {
			width: size[0],
			height: size[1],
			depth_or_array_layers: 1,
		},
		mip_level_count: levels.len() as u32,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: wgpu::TextureFormat::Rgba16Float,
		usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
		view_formats: &[],
	});

	for (level, texels) in (0..).zip(levels) {
		let size = texture.size().mip_level_size(level, texture.dimension());
		gpu.queue().write_texture(
			wgpu::TexelCopyTextureInfo {
				mip_level: level,
				..texture.as_image_copy()
			},
			texels,
			wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(size.width * 8),
				rows_per_image: None,
			},
			size,
		);
	}

	texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// `picture` at half the size, each pixel the mean of four.
fn halved(picture: &HdrImage) -> HdrImage {
	let (width, height) = (picture.width, picture.height);
	let size = [(width / 2).max(1), (height / 2).max(1)];
	let at = |x: u32, y: u32| {
		let index = y.min(height - 1) * width + x.min(width - 1);
		glam::Vec4::from(picture.pixels[index as usize])
	};
	let pixels = (0..size[0] * size[1]).map(|index| {
		let (x, y) = (index % size[0] * 2, index / size[0] * 2);
		let four = at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1);
		(four / 4.0).to_array()
	});
	HdrImage {
		width: size[0],
		height: size[1],
		pixels: pixels.collect(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_rougher_sky_is_as_bright() {
		let pixels = (0..8 * 4).map(|value| [value as f32; 4]).collect();
		let picture = HdrImage {
			width: 8,
			height: 4,
			pixels,
		};
		let last = halved(&halved(&halved(&picture)));
		assert_eq!((last.width, last.height), (1, 1));
		assert_eq!(last.pixels, [[15.5; 4]]);
		let Sky::Picture { levels, .. } = Sky::from_picture(&picture) else {
			unreachable!("it was made from one");
		};
		let texels: Vec<usize> = levels.iter().map(|level| level.len() / 8).collect();
		assert_eq!(texels, [32, 8, 2, 1]);
	}
}
