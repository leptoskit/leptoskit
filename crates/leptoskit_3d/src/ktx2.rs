//! Pure-Rust KTX2 v2.0 GPU texture container parser (`KHR_texture_basisu` and
//! pre-compressed `BCn` / ETC2 / ASTC / uncompressed mipmap chains).
//!
//! Validates every header field, dimension bound, and mip level offset against
//! strict security limits before allocating or uploading to `wgpu`.

use leptoskit_gpu::Capabilities;

/// Maximum accepted `.ktx2` payload size (64 MiB).
pub const MAX_KTX2_BYTES: usize = 64 * 1024 * 1024;
/// Maximum accepted width or height for a KTX2 texture.
pub const MAX_KTX2_DIMENSION: u32 = 8192;
/// Maximum accepted mipmap levels in a KTX2 container (`8192 -> 1` = 14 levels).
pub const MAX_KTX2_MIPS: u32 = 15;

/// KTX2 12-byte file identifier magic.
pub const KTX2_MAGIC: [u8; 12] = [
	0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
];

/// Errors produced when decoding or validating a `.ktx2` container.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Ktx2Error {
	/// Missing magic header, truncated level index, or out-of-bounds offset.
	#[error("malformed KTX2 container: {0}")]
	Malformed(&'static str),
	/// File size, dimensions, or mip count exceeded security bounds.
	#[error("KTX2 limit exceeded: {0}")]
	Limit(&'static str),
	/// Unsupported `vkFormat`, supercompression scheme, or 3D/array texture.
	#[error("unsupported KTX2 feature: {0}")]
	Unsupported(&'static str),
}

/// GPU texture formats parsed directly from KTX2 `vkFormat` codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ktx2Format {
	/// Uncompressed `RGBA8_UNORM` (`vkFormat = 37`).
	Rgba8Unorm,
	/// Uncompressed `RGBA8_SRGB` (`vkFormat = 43`).
	Rgba8UnormSrgb,
	/// Uncompressed HDR `RGBA16_SFLOAT` (`vkFormat = 97`).
	Rgba16Float,
	/// Desktop BC1 RGBA (`vkFormat = 133`).
	Bc1RgbaUnorm,
	/// Desktop BC1 RGBA sRGB (`vkFormat = 134`).
	Bc1RgbaUnormSrgb,
	/// Desktop BC3 RGBA (`vkFormat = 137`).
	Bc3RgbaUnorm,
	/// Desktop BC3 RGBA sRGB (`vkFormat = 138`).
	Bc3RgbaUnormSrgb,
	/// Desktop BC4 single-channel (`vkFormat = 139`).
	Bc4RUnorm,
	/// Desktop BC5 two-channel normal map (`vkFormat = 141`).
	Bc5RgUnorm,
	/// Desktop BC7 high-quality RGBA (`vkFormat = 145`).
	Bc7RgbaUnorm,
	/// Desktop BC7 high-quality RGBA sRGB (`vkFormat = 146`).
	Bc7RgbaUnormSrgb,
	/// Mobile ETC2 RGBA8 (`vkFormat = 151`).
	Etc2Rgba8Unorm,
	/// Mobile ETC2 RGBA8 sRGB (`vkFormat = 152`).
	Etc2Rgba8UnormSrgb,
	/// Mobile/Apple ASTC 4×4 (`vkFormat = 157`).
	Astc4x4Unorm,
	/// Mobile/Apple ASTC 4×4 sRGB (`vkFormat = 158`).
	Astc4x4UnormSrgb,
	/// Mobile/Apple ASTC 6×6 (`vkFormat = 165`).
	Astc6x6Unorm,
	/// Mobile/Apple ASTC 6×6 sRGB (`vkFormat = 166`).
	Astc6x6UnormSrgb,
	/// Mobile/Apple ASTC 8×8 (`vkFormat = 171`).
	Astc8x8Unorm,
	/// Mobile/Apple ASTC 8×8 sRGB (`vkFormat = 172`).
	Astc8x8UnormSrgb,
}

impl Ktx2Format {
	/// Maps a Vulkan `VkFormat` integer to a supported [`Ktx2Format`].
	#[must_use]
	pub const fn from_vk_format(vk_format: u32) -> Option<Self> {
		Some(match vk_format {
			37 => Self::Rgba8Unorm,
			43 => Self::Rgba8UnormSrgb,
			97 => Self::Rgba16Float,
			133 => Self::Bc1RgbaUnorm,
			134 => Self::Bc1RgbaUnormSrgb,
			137 => Self::Bc3RgbaUnorm,
			138 => Self::Bc3RgbaUnormSrgb,
			139 => Self::Bc4RUnorm,
			141 => Self::Bc5RgUnorm,
			145 => Self::Bc7RgbaUnorm,
			146 => Self::Bc7RgbaUnormSrgb,
			151 => Self::Etc2Rgba8Unorm,
			152 => Self::Etc2Rgba8UnormSrgb,
			157 => Self::Astc4x4Unorm,
			158 => Self::Astc4x4UnormSrgb,
			165 => Self::Astc6x6Unorm,
			166 => Self::Astc6x6UnormSrgb,
			171 => Self::Astc8x8Unorm,
			172 => Self::Astc8x8UnormSrgb,
			_ => return None,
		})
	}

	/// Returns the Vulkan `VkFormat` integer for this format.
	#[must_use]
	pub const fn vk_format(self) -> u32 {
		match self {
			Self::Rgba8Unorm => 37,
			Self::Rgba8UnormSrgb => 43,
			Self::Rgba16Float => 97,
			Self::Bc1RgbaUnorm => 133,
			Self::Bc1RgbaUnormSrgb => 134,
			Self::Bc3RgbaUnorm => 137,
			Self::Bc3RgbaUnormSrgb => 138,
			Self::Bc4RUnorm => 139,
			Self::Bc5RgUnorm => 141,
			Self::Bc7RgbaUnorm => 145,
			Self::Bc7RgbaUnormSrgb => 146,
			Self::Etc2Rgba8Unorm => 151,
			Self::Etc2Rgba8UnormSrgb => 152,
			Self::Astc4x4Unorm => 157,
			Self::Astc4x4UnormSrgb => 158,
			Self::Astc6x6Unorm => 165,
			Self::Astc6x6UnormSrgb => 166,
			Self::Astc8x8Unorm => 171,
			Self::Astc8x8UnormSrgb => 172,
		}
	}

	/// Returns `(block_width, block_height, bytes_per_block)`.
	#[must_use]
	pub const fn block_info(self) -> (u32, u32, u32) {
		match self {
			Self::Rgba8Unorm | Self::Rgba8UnormSrgb => (1, 1, 4),
			Self::Rgba16Float => (1, 1, 8),
			Self::Bc1RgbaUnorm | Self::Bc1RgbaUnormSrgb | Self::Bc4RUnorm => (4, 4, 8),
			Self::Bc3RgbaUnorm
			| Self::Bc3RgbaUnormSrgb
			| Self::Bc5RgUnorm
			| Self::Bc7RgbaUnorm
			| Self::Bc7RgbaUnormSrgb
			| Self::Etc2Rgba8Unorm
			| Self::Etc2Rgba8UnormSrgb
			| Self::Astc4x4Unorm
			| Self::Astc4x4UnormSrgb => (4, 4, 16),
			Self::Astc6x6Unorm | Self::Astc6x6UnormSrgb => (6, 6, 16),
			Self::Astc8x8Unorm | Self::Astc8x8UnormSrgb => (8, 8, 16),
		}
	}

	/// Returns whether this format is hardware-supported on `caps`.
	#[must_use]
	pub const fn is_supported_by(self, caps: &Capabilities) -> bool {
		match self {
			Self::Rgba8Unorm | Self::Rgba8UnormSrgb | Self::Rgba16Float => true,
			Self::Bc1RgbaUnorm
			| Self::Bc1RgbaUnormSrgb
			| Self::Bc3RgbaUnorm
			| Self::Bc3RgbaUnormSrgb
			| Self::Bc4RUnorm
			| Self::Bc5RgUnorm
			| Self::Bc7RgbaUnorm
			| Self::Bc7RgbaUnormSrgb => caps.supports_bc_compression,
			Self::Etc2Rgba8Unorm | Self::Etc2Rgba8UnormSrgb => caps.supports_etc2_compression,
			Self::Astc4x4Unorm
			| Self::Astc4x4UnormSrgb
			| Self::Astc6x6Unorm
			| Self::Astc6x6UnormSrgb
			| Self::Astc8x8Unorm
			| Self::Astc8x8UnormSrgb => caps.supports_astc_compression,
		}
	}

	/// Converts to the matching `wgpu::TextureFormat`.
	#[cfg(feature = "renderer")]
	#[must_use]
	pub const fn wgpu_format(self) -> wgpu::TextureFormat {
		match self {
			Self::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
			Self::Rgba8UnormSrgb => wgpu::TextureFormat::Rgba8UnormSrgb,
			Self::Rgba16Float => wgpu::TextureFormat::Rgba16Float,
			Self::Bc1RgbaUnorm => wgpu::TextureFormat::Bc1RgbaUnorm,
			Self::Bc1RgbaUnormSrgb => wgpu::TextureFormat::Bc1RgbaUnormSrgb,
			Self::Bc3RgbaUnorm => wgpu::TextureFormat::Bc3RgbaUnorm,
			Self::Bc3RgbaUnormSrgb => wgpu::TextureFormat::Bc3RgbaUnormSrgb,
			Self::Bc4RUnorm => wgpu::TextureFormat::Bc4RUnorm,
			Self::Bc5RgUnorm => wgpu::TextureFormat::Bc5RgUnorm,
			Self::Bc7RgbaUnorm => wgpu::TextureFormat::Bc7RgbaUnorm,
			Self::Bc7RgbaUnormSrgb => wgpu::TextureFormat::Bc7RgbaUnormSrgb,
			Self::Etc2Rgba8Unorm => wgpu::TextureFormat::Etc2Rgba8Unorm,
			Self::Etc2Rgba8UnormSrgb => wgpu::TextureFormat::Etc2Rgba8UnormSrgb,
			Self::Astc4x4Unorm => wgpu::TextureFormat::Astc {
				block: wgpu::AstcBlock::B4x4,
				channel: wgpu::AstcChannel::Unorm,
			},
			Self::Astc4x4UnormSrgb => wgpu::TextureFormat::Astc {
				block: wgpu::AstcBlock::B4x4,
				channel: wgpu::AstcChannel::UnormSrgb,
			},
			Self::Astc6x6Unorm => wgpu::TextureFormat::Astc {
				block: wgpu::AstcBlock::B6x6,
				channel: wgpu::AstcChannel::Unorm,
			},
			Self::Astc6x6UnormSrgb => wgpu::TextureFormat::Astc {
				block: wgpu::AstcBlock::B6x6,
				channel: wgpu::AstcChannel::UnormSrgb,
			},
			Self::Astc8x8Unorm => wgpu::TextureFormat::Astc {
				block: wgpu::AstcBlock::B8x8,
				channel: wgpu::AstcChannel::Unorm,
			},
			Self::Astc8x8UnormSrgb => wgpu::TextureFormat::Astc {
				block: wgpu::AstcBlock::B8x8,
				channel: wgpu::AstcChannel::UnormSrgb,
			},
		}
	}
}

/// One validated mip level inside a [`Ktx2Image`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ktx2Level {
	/// Width of this mip level in texels.
	pub width: u32,
	/// Height of this mip level in texels.
	pub height: u32,
	/// Raw GPU-ready texel/block bytes for this mip level.
	pub data: Vec<u8>,
}

/// A parsed and validated 2D KTX2 texture with full mipmap chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ktx2Image {
	/// Base mip width in texels.
	pub width: u32,
	/// Base mip height in texels.
	pub height: u32,
	/// GPU format of the stored mip data.
	pub format: Ktx2Format,
	/// Mip levels from `0` (largest) to `levels.len() - 1` (smallest).
	pub levels: Vec<Ktx2Level>,
}

impl Ktx2Image {
	/// Returns `true` if `bytes` begins with the 12-byte KTX2 file signature.
	#[must_use]
	pub fn is_ktx2(bytes: &[u8]) -> bool {
		bytes.len() >= KTX2_MAGIC.len() && bytes[..12] == KTX2_MAGIC
	}

	/// Parses and strictly validates a `.ktx2` v2.0 2D image container.
	pub fn parse(bytes: &[u8]) -> Result<Self, Ktx2Error> {
		if bytes.len() > MAX_KTX2_BYTES {
			return Err(Ktx2Error::Limit("KTX2 payload exceeds 64 MiB"));
		}

		if bytes.len() < 80 {
			return Err(Ktx2Error::Malformed(
				"file shorter than 80-byte KTX2 header",
			));
		}

		if bytes[..12] != KTX2_MAGIC {
			return Err(Ktx2Error::Malformed("invalid KTX2 magic header"));
		}

		let u32_at = |off: usize| -> u32 {
			u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap_or([0; 4]))
		};
		let u64_at = |off: usize| -> u64 {
			u64::from_le_bytes(bytes[off..off + 8].try_into().unwrap_or([0; 8]))
		};

		let vk_format = u32_at(12);
		let _type_size = u32_at(16);
		let pixel_width = u32_at(20);
		let pixel_height = u32_at(24);
		let pixel_depth = u32_at(28);
		let layer_count = u32_at(32);
		let face_count = u32_at(36);
		let level_count = u32_at(40).max(1);

		let supercompression = u32_at(44);

		let format = Ktx2Format::from_vk_format(vk_format).ok_or(Ktx2Error::Unsupported(
			"unsupported vkFormat (BasisU universal requires pre-transcoded BCn/ETC2/ASTC/RGBA)",
		))?;

		if supercompression != 0 {
			return Err(Ktx2Error::Unsupported(
				"supercompressed KTX2 (Zstd/BasisLZ) is not supported without pre-transcoding",
			));
		}

		if pixel_depth > 1 || layer_count > 1 || face_count > 1 {
			return Err(Ktx2Error::Unsupported(
				"only 2D single-layer single-face KTX2 textures are supported",
			));
		}

		if pixel_width == 0
			|| pixel_height == 0
			|| pixel_width > MAX_KTX2_DIMENSION
			|| pixel_height > MAX_KTX2_DIMENSION
		{
			return Err(Ktx2Error::Limit("KTX2 texture dimensions out of bounds"));
		}

		if level_count > MAX_KTX2_MIPS {
			return Err(Ktx2Error::Limit("KTX2 mip count exceeds 15"));
		}

		let index_end = 80_usize
			.checked_add((level_count as usize) * 24)
			.ok_or(Ktx2Error::Malformed("level index overflow"))?;

		if index_end > bytes.len() {
			return Err(Ktx2Error::Malformed("truncated KTX2 level index"));
		}

		let (bw, bh, bpb) = format.block_info();
		let mut levels = Vec::with_capacity(level_count as usize);

		for mip in 0..level_count {
			let entry = 80 + (mip as usize) * 24;
			let byte_offset = u64_at(entry) as usize;
			let byte_length = u64_at(entry + 8) as usize;
			let end = byte_offset
				.checked_add(byte_length)
				.ok_or(Ktx2Error::Malformed("KTX2 level offset overflow"))?;

			if end > bytes.len() {
				return Err(Ktx2Error::Malformed("KTX2 mip data runs past end of file"));
			}

			let mip_w = (pixel_width >> mip).max(1);

			let mip_h = (pixel_height >> mip).max(1);
			let blocks_x = mip_w.div_ceil(bw);
			let blocks_y = mip_h.div_ceil(bh);
			let expected_bytes = (blocks_x as usize)
				.checked_mul(blocks_y as usize)
				.and_then(|n| n.checked_mul(bpb as usize))
				.ok_or(Ktx2Error::Limit("mip byte count overflow"))?;

			if byte_length < expected_bytes {
				return Err(Ktx2Error::Malformed(
					"KTX2 mip payload shorter than expected block size",
				));
			}

			levels.push(Ktx2Level {
				width: mip_w,
				height: mip_h,
				data: bytes[byte_offset..byte_offset + expected_bytes].to_vec(),
			});
		}

		Ok(Self {
			width: pixel_width,
			height: pixel_height,
			format,
			levels,
		})
	}

	/// Encodes a single- or multi-mip 2D KTX2 v2.0 binary container with zero
	/// supercompression (ideal for baking pre-compressed assets and tests).
	#[must_use]
	pub fn encode(width: u32, height: u32, format: Ktx2Format, mip_payloads: &[&[u8]]) -> Vec<u8> {
		let level_count = mip_payloads.len().max(1) as u32;
		let header_and_index = 80 + (level_count as usize) * 24;
		let mut data_offset = header_and_index.next_multiple_of(16);
		let mut offsets = Vec::with_capacity(mip_payloads.len());

		for payload in mip_payloads {
			offsets.push((data_offset as u64, payload.len() as u64));
			data_offset = (data_offset + payload.len()).next_multiple_of(16);
		}

		let mut out = Vec::with_capacity(data_offset);
		out.extend_from_slice(&KTX2_MAGIC);
		out.extend_from_slice(&format.vk_format().to_le_bytes());
		out.extend_from_slice(&1_u32.to_le_bytes()); // typeSize
		out.extend_from_slice(&width.to_le_bytes());
		out.extend_from_slice(&height.to_le_bytes());
		out.extend_from_slice(&0_u32.to_le_bytes()); // pixelDepth
		out.extend_from_slice(&0_u32.to_le_bytes()); // layerCount

		out.extend_from_slice(&1_u32.to_le_bytes()); // faceCount
		out.extend_from_slice(&level_count.to_le_bytes());
		out.extend_from_slice(&0_u32.to_le_bytes()); // supercompressionScheme = None
		// DFD / KVD / SGD offsets & lengths (32 bytes of zeros)
		out.extend_from_slice(&[0_u8; 32]);

		for &(off, len) in &offsets {
			out.extend_from_slice(&off.to_le_bytes());
			out.extend_from_slice(&len.to_le_bytes());
			out.extend_from_slice(&len.to_le_bytes()); // uncompressedByteLength
		}

		for (i, payload) in mip_payloads.iter().enumerate() {
			let target_off = offsets[i].0 as usize;
			out.resize(target_off, 0);
			out.extend_from_slice(payload);
		}

		out
	}

	/// Uploads all mip levels directly to `device` when `caps` supports `self.format`,
	/// returning `None` if the GPU lacks the required block compression feature.
	#[cfg(feature = "renderer")]
	#[must_use]
	pub fn upload(
		&self,
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		caps: &Capabilities,
	) -> Option<wgpu::TextureView> {
		if !self.format.is_supported_by(caps) {
			return None;
		}

		let (bw, bh, bpb) = self.format.block_info();
		// For block-compressed textures, wgpu requires physical size rounded up to block multiples.
		let tex_w = self.width.next_multiple_of(bw);
		let tex_h = self.height.next_multiple_of(bh);
		let mips = self.levels.len() as u32;
		let texture = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d ktx2 texture"),
			size: wgpu::Extent3d {
				width: tex_w,
				height: tex_h,
				depth_or_array_layers: 1,
			},
			mip_level_count: mips,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: self.format.wgpu_format(),
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		});

		for (mip, level) in self.levels.iter().enumerate() {
			let blocks_x = level.width.div_ceil(bw);
			let blocks_y = level.height.div_ceil(bh);
			let copy_w = blocks_x * bw;
			let copy_h = blocks_y * bh;
			queue.write_texture(
				wgpu::TexelCopyTextureInfo {
					texture: &texture,
					mip_level: mip as u32,
					origin: wgpu::Origin3d::ZERO,
					aspect: wgpu::TextureAspect::All,
				},
				&level.data,
				wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(blocks_x * bpb),
					rows_per_image: Some(blocks_y),
				},
				wgpu::Extent3d {
					width: copy_w,
					height: copy_h,
					depth_or_array_layers: 1,
				},
			);
		}

		Some(texture.create_view(&wgpu::TextureViewDescriptor::default()))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn round_trips_rgba8_and_bc7_ktx2_containers() {
		let mip0 = vec![200_u8; 4 * 4 * 4];
		let mip1 = vec![128_u8; 2 * 2 * 4];
		let encoded = Ktx2Image::encode(4, 4, Ktx2Format::Rgba8Unorm, &[&mip0, &mip1]);
		assert!(Ktx2Image::is_ktx2(&encoded));

		let parsed = Ktx2Image::parse(&encoded).expect("valid rgba8 ktx2");
		assert_eq!(parsed.width, 4);
		assert_eq!(parsed.height, 4);
		assert_eq!(parsed.format, Ktx2Format::Rgba8Unorm);
		assert_eq!(parsed.levels.len(), 2);
		assert_eq!(parsed.levels[0].data, mip0);
		assert_eq!(parsed.levels[1].data, mip1);

		// 8×8 BC7 = 4 blocks (64 bytes) at mip 0, 1 block (16 bytes) at mip 1.
		let bc7_mip0 = vec![0xAA_u8; 64];
		let bc7_mip1 = vec![0x55_u8; 16];
		let bc7_bytes = Ktx2Image::encode(8, 8, Ktx2Format::Bc7RgbaUnorm, &[&bc7_mip0, &bc7_mip1]);
		let bc7 = Ktx2Image::parse(&bc7_bytes).expect("valid bc7 ktx2");
		assert_eq!(bc7.format, Ktx2Format::Bc7RgbaUnorm);
		assert_eq!(bc7.levels[0].data.len(), 64);
		assert_eq!(bc7.levels[1].data.len(), 16);
	}

	#[test]
	fn rejects_malformed_truncated_and_oversized_ktx2() {
		assert!(matches!(
			Ktx2Image::parse(b"not ktx2"),
			Err(Ktx2Error::Malformed(_))
		));
		let mut bad = Ktx2Image::encode(4, 4, Ktx2Format::Rgba8Unorm, &[&[0_u8; 64]]);
		// Corrupt width to 99999 (> MAX_KTX2_DIMENSION).
		bad[20..24].copy_from_slice(&99_999_u32.to_le_bytes());
		assert!(matches!(Ktx2Image::parse(&bad), Err(Ktx2Error::Limit(_))));

		// Truncate payload bytes.
		let mut trunc = Ktx2Image::encode(4, 4, Ktx2Format::Rgba8Unorm, &[&[0_u8; 64]]);
		trunc.truncate(trunc.len() - 10);
		assert!(matches!(
			Ktx2Image::parse(&trunc),
			Err(Ktx2Error::Malformed(_))
		));
	}
}
