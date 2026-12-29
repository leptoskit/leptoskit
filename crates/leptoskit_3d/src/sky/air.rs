//! The colours the air takes from the sky, in a small table for the haze.
//!
//! Every surface looks these up for every pixel, where working them out from
//! the sky took more than twice as long.

use half::f16;

use super::GLOW;
use super::SkyUniform;
use super::glow_at;

/// Texels across: how far from the sun, as one minus the cosine, out to where
/// the glow ends. The glow is steep next to the sun, so there are many.
/// `AIR_COLORS` in `shader/environment.wgsl` has the same two numbers.
const FROM_SUN: usize = 512;
/// Texels down: how high in the sky, from the horizon to where the zenith's
/// colour takes over.
const HEIGHTS: usize = 32;

/// The table, on the GPU and here.
pub(super) struct AirColors {
	texture: wgpu::Texture,
	pub view: wgpu::TextureView,
	/// Half floats, row by row. rgb: the sky, without the glow; a: how bright
	/// the glow is.
	texels: Vec<[u16; 4]>,
	/// The colour of each row, once the texture has them.
	colors: Option<[[u16; 3]; HEIGHTS]>,
}

impl AirColors {
	pub fn new(device: &wgpu::Device) -> Self {
		let texture = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d air"),
			size: wgpu::Extent3d {
				width: FROM_SUN as u32,
				height: HEIGHTS as u32,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::Rgba16Float,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		});
		// The glow is the same for every sky, but for its colour.
		let (farthest, _) = GLOW[0];
		let row: Vec<[u16; 4]> = (0..FROM_SUN)
			.map(|texel| {
				let share = texel as f32 / (FROM_SUN - 1) as f32;
				let glow = glow_at(farthest * share.sqrt());
				[0, 0, 0, f16::from_f32(glow).to_bits()]
			})
			.collect();

		Self {
			view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
			texture,
			texels: row.repeat(HEIGHTS),
			colors: None,
		}
	}

	/// Follows `sky`, where its colours have changed. The sun may move without
	/// it: the table has the distance from the sun, and not where that is.
	pub fn update(&mut self, queue: &wgpu::Queue, sky: &SkyUniform) {
		let colors = std::array::from_fn(|row| {
			let height = row as f32 / (HEIGHTS - 1) as f32;
			let color = sky.without_glow(height, sky.cloud[3]);
			color.to_array().map(|value| f16::from_f32(value).to_bits())
		});

		if self.colors == Some(colors) {
			return;
		}

		self.colors = Some(colors);
		let (rows, _) = self.texels.as_chunks_mut::<FROM_SUN>();

		for (row, [red, green, blue]) in rows.iter_mut().zip(colors) {
			for texel in row {
				*texel = [red, green, blue, texel[3]];
			}
		}

		queue.write_texture(
			self.texture.as_image_copy(),
			bytemuck::cast_slice(&self.texels),
			wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some((FROM_SUN * size_of::<[u16; 4]>()) as u32),
				rows_per_image: None,
			},
			self.texture.size(),
		);
	}
}
