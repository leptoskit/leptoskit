//! HDR/EXR environment map decoding, GPU-computed GGX prefiltered cubemap
//! baking, and live AR environment probe spherical harmonics.

use std::sync::Arc;

use glam::Vec3;
use half::f16;
use wgpu::util::DeviceExt as _;

use crate::gpu::Gpu;
use crate::protocol::EnvironmentProbe;

/// Maximum input bytes accepted for an `.hdr` or `.exr` environment image.
pub const MAX_HDR_BYTES: usize = 64 << 20;
/// Maximum equirectangular width or height accepted by the decoder.
pub const MAX_HDR_DIMENSION: u32 = 4096;
/// Maximum finite HDR radiance value retained during decoding (avoids `f16` infinities).
const MAX_RADIANCE: f32 = 65_000.0;

const SH_BASIS: [f32; 9] = [
	0.282_095, 0.488_603, 0.488_603, 0.488_603, 1.092_548, 1.092_548, 0.315_392, 1.092_548,
	0.546_274,
];

/// Errors encountered while decoding or baking an HDR environment map.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IblError {
	/// Input file exceeded [`MAX_HDR_BYTES`] or [`MAX_HDR_DIMENSION`].
	#[error("environment image exceeds security limits: {0}")]
	Limit(&'static str),
	/// File header or payload was malformed.
	#[error("malformed environment image: {0}")]
	Malformed(&'static str),
	/// Compression or feature in the file is unsupported.
	#[error("unsupported environment image feature: {0}")]
	Unsupported(&'static str),
}

/// Decoded linear floating-point equirectangular environment image.
#[derive(Clone, Debug)]
pub struct HdrImage {
	/// Image width in pixels.
	pub width: u32,
	/// Image height in pixels.
	pub height: u32,
	/// Linear RGBA floats (`width * height`), clamped to finite `[0, 65000]`.
	pub pixels: Vec<[f32; 4]>,
}

impl HdrImage {
	/// Synthesizes a smooth procedural HDR equirectangular sky (for studio / outdoor setups and tests).
	#[must_use]
	#[allow(clippy::too_many_arguments)]
	pub fn procedural_sky(
		zenith: [f32; 3],
		horizon: [f32; 3],
		ground: [f32; 3],
		sun_dir: [f32; 3],
		sun_color: [f32; 3],
		sun_intensity: f32,
		width: u32,
		height: u32,
	) -> Self {
		let width = width.clamp(8, MAX_HDR_DIMENSION);
		let height = height.clamp(4, MAX_HDR_DIMENSION);
		let zenith = Vec3::from(zenith);
		let horizon = Vec3::from(horizon);
		let ground = Vec3::from(ground);
		let sun = Vec3::from(sun_dir).normalize_or(Vec3::Y);
		let sun_rgb = Vec3::from(sun_color) * sun_intensity.max(0.0);

		let mut pixels = Vec::with_capacity((width as usize) * (height as usize));

		for y in 0..height {
			let v = (y as f32 + 0.5) / height as f32;
			let theta = v * std::f32::consts::PI;
			let sin_t = theta.sin();
			let cos_t = theta.cos();

			for x in 0..width {
				let u = (x as f32 + 0.5) / width as f32;
				let phi = (u - 0.5) * std::f32::consts::TAU;
				let dir = Vec3::new(sin_t * phi.cos(), cos_t, sin_t * phi.sin());

				let base = if dir.y >= 0.0 {
					horizon.lerp(zenith, dir.y.powf(0.6))
				} else {
					horizon.lerp(ground, (-dir.y).powf(0.4))
				};

				let lobe = dir.dot(sun).max(0.0).powf(64.0);
				let rgb = (base + sun_rgb * lobe).clamp(Vec3::ZERO, Vec3::splat(MAX_RADIANCE));
				pixels.push([rgb.x, rgb.y, rgb.z, 1.0]);
			}
		}

		Self {
			width,
			height,
			pixels,
		}
	}

	/// Decodes a Radiance `.hdr` (RGBE) equirectangular image (supports both
	/// adaptive scanline RLE and uncompressed RGBE scanlines).
	pub fn from_radiance_hdr(bytes: &[u8]) -> Result<Self, IblError> {
		if bytes.len() > MAX_HDR_BYTES {
			return Err(IblError::Limit("file exceeds 64 MiB"));
		}

		if !(bytes.starts_with(b"#?RADIANCE") || bytes.starts_with(b"#?RGBE")) {
			return Err(IblError::Malformed(
				"missing Radiance #?RADIANCE/#?RGBE magic",
			));
		}

		// Find blank line terminating header (`\n\n` or `\r\n\r\n`).
		let mut pos = 0;
		let mut found_header_end = false;

		while pos < bytes.len() {
			let line_end = bytes[pos..]
				.iter()
				.position(|&b| b == b'\n')
				.map_or(bytes.len(), |off| pos + off);
			let line = &bytes[pos..line_end];
			let trimmed = line.strip_suffix(b"\r").unwrap_or(line);
			pos = (line_end + 1).min(bytes.len());

			if trimmed.is_empty() {
				found_header_end = true;
				break;
			}
		}

		if !found_header_end {
			return Err(IblError::Malformed("unterminated Radiance header"));
		}

		// Resolution line: `-Y <height> +X <width>`.
		let res_end = bytes[pos..]
			.iter()
			.position(|&b| b == b'\n')
			.ok_or(IblError::Malformed("missing resolution line"))?
			+ pos;
		let res_str = std::str::from_utf8(
			bytes[pos..res_end]
				.strip_suffix(b"\r")
				.unwrap_or(&bytes[pos..res_end]),
		)
		.map_err(|_| IblError::Malformed("non-UTF-8 resolution line"))?;
		pos = res_end + 1;

		let tokens: Vec<&str> = res_str.split_whitespace().collect();

		if tokens.len() != 4 || tokens[0] != "-Y" || tokens[2] != "+X" {
			return Err(IblError::Unsupported(
				"only -Y <H> +X <W> scanline order is supported",
			));
		}

		let height: u32 = tokens[1]
			.parse()
			.map_err(|_| IblError::Malformed("invalid height"))?;
		let width: u32 = tokens[3]
			.parse()
			.map_err(|_| IblError::Malformed("invalid width"))?;

		if width == 0 || height == 0 || width > MAX_HDR_DIMENSION || height > MAX_HDR_DIMENSION {
			return Err(IblError::Limit("HDR dimensions out of bounds"));
		}

		let total = (width as usize)
			.checked_mul(height as usize)
			.ok_or(IblError::Limit("pixel count overflow"))?;
		let mut pixels = vec![[0.0_f32; 4]; total];
		let mut scanline = vec![0_u8; (width as usize) * 4];

		for y in 0..height as usize {
			if pos + 4 > bytes.len() {
				return Err(IblError::Malformed("truncated HDR scanline"));
			}

			let is_new_rle = (8..=0x7fff).contains(&width)
				&& bytes[pos] == 2
				&& bytes[pos + 1] == 2
				&& ((u32::from(bytes[pos + 2]) << 8) | u32::from(bytes[pos + 3])) == width;

			if is_new_rle {
				pos += 4;
				decode_rle_scanline(bytes, &mut pos, width as usize, &mut scanline)?;
			} else {
				let raw_len = (width as usize) * 4;

				if pos + raw_len > bytes.len() {
					return Err(IblError::Malformed("truncated raw RGBE scanline"));
				}

				scanline.copy_from_slice(&bytes[pos..pos + raw_len]);

				pos += raw_len;
			}

			let row_base = y * width as usize;

			for x in 0..width as usize {
				let r = scanline[x * 4];
				let g = scanline[x * 4 + 1];
				let b = scanline[x * 4 + 2];
				let e = scanline[x * 4 + 3];
				pixels[row_base + x] = decode_rgbe(r, g, b, e);
			}
		}

		Ok(Self {
			width,
			height,
			pixels,
		})
	}

	/// Encodes this [`HdrImage`] into uncompressed Radiance `.hdr` (RGBE) bytes.
	#[must_use]
	pub fn to_radiance_hdr(&self) -> Vec<u8> {
		let header = format!(
			"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {} +X {}\n",
			self.height, self.width
		);
		let mut out = Vec::with_capacity(header.len() + self.pixels.len() * 4);
		out.extend_from_slice(header.as_bytes());

		for &[r, g, b, _] in &self.pixels {
			out.extend_from_slice(&encode_rgbe(r, g, b));
		}

		out
	}

	/// Decodes an uncompressed `OpenEXR` v2 single-part scanline image (`HALF` 16-bit
	/// or `FLOAT` 32-bit `R`, `G`, `B` channels).
	pub fn from_exr_uncompressed(bytes: &[u8]) -> Result<Self, IblError> {
		if bytes.len() > MAX_HDR_BYTES {
			return Err(IblError::Limit("file exceeds 64 MiB"));
		}

		if bytes.len() < 8 || &bytes[0..4] != b"\x76\x2f\x31\x01" {
			return Err(IblError::Malformed("missing OpenEXR magic"));
		}

		let version_flags = u32::from_le_bytes(bytes[4..8].try_into().unwrap_or([0; 4]));

		if (version_flags & 0xff) != 2 {
			return Err(IblError::Unsupported("only OpenEXR version 2 is supported"));
		}

		// Reject tiled/multipart/deep flags for uncompressed scanline path.
		if (version_flags & 0x1e00) != 0 {
			return Err(IblError::Unsupported(
				"only single-part scanline OpenEXR is supported",
			));
		}

		let mut pos = 8_usize;
		let mut channels: Vec<(String, i32)> = Vec::new();
		let mut data_window: Option<(i32, i32, i32, i32)> = None;
		let mut compression: u8 = 0;

		while pos < bytes.len() {
			if bytes[pos] == 0 {
				pos += 1;
				break;
			}

			let name = read_cstr(bytes, &mut pos)?;
			let attr_type = read_cstr(bytes, &mut pos)?;

			if pos + 4 > bytes.len() {
				return Err(IblError::Malformed("truncated EXR attribute size"));
			}

			let size =
				u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap_or([0; 4])) as usize;
			pos += 4;

			if pos + size > bytes.len() {
				return Err(IblError::Malformed("truncated EXR attribute payload"));
			}

			let payload = &bytes[pos..pos + size];
			pos += size;

			match (name, attr_type) {
				("channels", "chlist") => {
					let mut cpos = 0;
					while cpos < payload.len() && payload[cpos] != 0 {
						let cname = read_cstr(payload, &mut cpos)?.to_owned();

						if cpos + 16 > payload.len() {
							return Err(IblError::Malformed("truncated EXR channel entry"));
						}

						let pixel_type = i32::from_le_bytes(
							payload[cpos..cpos + 4].try_into().unwrap_or([0; 4]),
						);
						cpos += 16;
						channels.push((cname, pixel_type));
					}
				}

				("compression", "compression") if !payload.is_empty() => {
					compression = payload[0];
				}

				("dataWindow", "box2i") if payload.len() == 16 => {
					let x_min = i32::from_le_bytes(payload[0..4].try_into().unwrap_or([0; 4]));
					let y_min = i32::from_le_bytes(payload[4..8].try_into().unwrap_or([0; 4]));
					let x_max = i32::from_le_bytes(payload[8..12].try_into().unwrap_or([0; 4]));
					let y_max = i32::from_le_bytes(payload[12..16].try_into().unwrap_or([0; 4]));
					data_window = Some((x_min, y_min, x_max, y_max));
				}

				_ => {}
			}
		}

		if compression != 0 {
			return Err(IblError::Unsupported(
				"only NO_COMPRESSION scanline EXR is supported",
			));
		}

		let (x_min, y_min, x_max, y_max) =
			data_window.ok_or(IblError::Malformed("missing EXR dataWindow"))?;

		if x_max < x_min || y_max < y_min {
			return Err(IblError::Malformed("invalid EXR dataWindow"));
		}

		let width = (x_max - x_min + 1) as u32;
		let height = (y_max - y_min + 1) as u32;

		if width == 0 || height == 0 || width > MAX_HDR_DIMENSION || height > MAX_HDR_DIMENSION {
			return Err(IblError::Limit("EXR dimensions out of bounds"));
		}

		if channels.is_empty() {
			return Err(IblError::Malformed("EXR has no channels"));
		}

		// Offset table: one u64 per scanline.
		let table_bytes = (height as usize)
			.checked_mul(8)
			.ok_or(IblError::Limit("offset table overflow"))?;

		if pos + table_bytes > bytes.len() {
			return Err(IblError::Malformed("truncated EXR offset table"));
		}

		let offsets_start = pos;
		let total = (width as usize)
			.checked_mul(height as usize)
			.ok_or(IblError::Limit("pixel count overflow"))?;
		let mut pixels = vec![[0.0, 0.0, 0.0, 1.0]; total];

		for row in 0..height as usize {
			let off_idx = offsets_start + row * 8;
			let offset =
				u64::from_le_bytes(bytes[off_idx..off_idx + 8].try_into().unwrap_or([0; 8]))
					as usize;
			decode_exr_scanline(
				bytes,
				offset,
				y_min,
				width as usize,
				height as usize,
				&channels,
				&mut pixels,
			)?;
		}

		Ok(Self {
			width,
			height,
			pixels,
		})
	}

	/// Computes nine L2 spherical-harmonic irradiance coefficients over π,
	/// pre-scaled for direct evaluation in `shader/environment.wgsl`.
	#[must_use]
	pub fn irradiance_sh(&self) -> [[f32; 4]; 9] {
		let mut coefficients = [Vec3::ZERO; 9];
		let mut total = 0.0_f32;
		let rows = self.height.min(128);
		let cols = self.width.min(256);

		for row in 0..rows {
			let v = (row as f32 + 0.5) / rows as f32;
			let theta = v * std::f32::consts::PI;
			let solid = theta.sin();
			let py = ((v * self.height as f32) as u32).min(self.height - 1) as usize;

			for col in 0..cols {
				let u = (col as f32 + 0.5) / cols as f32;
				let phi = (u - 0.5) * std::f32::consts::TAU;
				let dir = Vec3::new(
					theta.sin() * phi.cos(),
					theta.cos(),
					theta.sin() * phi.sin(),
				);
				let px = ((u * self.width as f32) as u32).min(self.width - 1) as usize;
				let p = self.pixels[py * self.width as usize + px];
				let color = Vec3::new(p[0], p[1], p[2]);
				let terms = sh_terms(dir);

				for i in 0..9 {
					coefficients[i] += color * (SH_BASIS[i] * terms[i] * solid);
				}

				total += solid;
			}
		}

		let scale = if total > 0.0 {
			4.0 * std::f32::consts::PI / total
		} else {
			0.0
		};

		let band = [
			1.0,
			2.0 / 3.0,
			2.0 / 3.0,
			2.0 / 3.0,
			0.25,
			0.25,
			0.25,
			0.25,
			0.25,
		];
		let mut out = [[0.0_f32; 4]; 9];

		for i in 0..9 {
			let v = coefficients[i] * scale * band[i] * SH_BASIS[i];

			out[i] = [v.x, v.y, v.z, 0.0];
		}

		out
	}

	pub(crate) fn to_rgba16f_bytes(&self) -> Vec<u8> {
		let mut bytes = Vec::with_capacity(self.pixels.len() * 8);

		for &[r, g, b, a] in &self.pixels {
			bytes.extend_from_slice(&f16::from_f32(r).to_le_bytes());
			bytes.extend_from_slice(&f16::from_f32(g).to_le_bytes());
			bytes.extend_from_slice(&f16::from_f32(b).to_le_bytes());
			bytes.extend_from_slice(&f16::from_f32(a).to_le_bytes());
		}

		bytes
	}
}

fn decode_rle_scanline(
	bytes: &[u8],
	pos: &mut usize,
	width: usize,
	scanline: &mut [u8],
) -> Result<(), IblError> {
	for channel in 0..4 {
		let mut x = 0_usize;

		while x < width {
			if *pos >= bytes.len() {
				return Err(IblError::Malformed("truncated RLE channel"));
			}

			let code = bytes[*pos];
			*pos += 1;

			if code > 128 {
				let run = usize::from(code - 128);

				if *pos >= bytes.len() || x + run > width {
					return Err(IblError::Malformed("RLE run overflows scanline"));
				}

				let val = bytes[*pos];
				*pos += 1;

				for i in 0..run {
					scanline[(x + i) * 4 + channel] = val;
				}

				x += run;
			} else {
				let count = usize::from(code);

				if count == 0 || *pos + count > bytes.len() || x + count > width {
					return Err(IblError::Malformed("RLE literal overflows scanline"));
				}

				for i in 0..count {
					scanline[(x + i) * 4 + channel] = bytes[*pos + i];
				}
				*pos += count;
				x += count;
			}
		}
	}

	Ok(())
}

fn decode_exr_scanline(
	bytes: &[u8],
	offset: usize,
	y_min: i32,
	width: usize,
	height: usize,
	channels: &[(String, i32)],
	pixels: &mut [[f32; 4]],
) -> Result<(), IblError> {
	if offset + 8 > bytes.len() {
		return Err(IblError::Malformed("EXR scanline offset out of bounds"));
	}

	let y_coord = i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_or([0; 4]));
	let data_size =
		u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap_or([0; 4])) as usize;
	let y_index = (y_coord - y_min) as usize;

	if y_coord < y_min || y_index >= height {
		return Err(IblError::Malformed("EXR scanline y out of window"));
	}

	let mut cursor = offset + 8;

	if cursor + data_size > bytes.len() {
		return Err(IblError::Malformed("EXR scanline data truncated"));
	}

	let row_base = y_index * width;

	for (cname, pixel_type) in channels {
		let ch_idx = match cname.as_str() {
			"R" => Some(0),
			"G" => Some(1),
			"B" => Some(2),
			"A" => Some(3),
			_ => None,
		};

		let elem_bytes = match *pixel_type {
			1 => 2_usize,
			0 | 2 => 4_usize,
			_ => return Err(IblError::Unsupported("unknown EXR pixel type")),
		};

		let plane_len = width * elem_bytes;

		if cursor + plane_len > offset + 8 + data_size {
			return Err(IblError::Malformed("EXR channel plane truncated"));
		}

		if let Some(ch) = ch_idx {
			for x in 0..width {
				let p = cursor + x * elem_bytes;

				let val = match *pixel_type {
					1 => f16::from_le_bytes([bytes[p], bytes[p + 1]]).to_f32(),
					2 => f32::from_le_bytes(bytes[p..p + 4].try_into().unwrap_or([0; 4])),
					_ => 0.0,
				};

				pixels[row_base + x][ch] = clamp_radiance(val);
			}
		}

		cursor += plane_len;
	}

	Ok(())
}

fn clamp_radiance(val: f32) -> f32 {
	if val.is_finite() {
		val.clamp(0.0, MAX_RADIANCE)
	} else {
		0.0
	}
}

fn read_cstr<'a>(bytes: &'a [u8], pos: &mut usize) -> Result<&'a str, IblError> {
	let start = *pos;
	let nul = bytes[start..]
		.iter()
		.position(|&b| b == 0)
		.ok_or(IblError::Malformed("unterminated string in EXR header"))?;
	*pos = start + nul + 1;
	std::str::from_utf8(&bytes[start..start + nul])
		.map_err(|_| IblError::Malformed("non-UTF-8 string in EXR header"))
}

fn decode_rgbe(r: u8, g: u8, b: u8, e: u8) -> [f32; 4] {
	if e == 0 {
		return [0.0, 0.0, 0.0, 1.0];
	}

	let scale = f32::exp2((i32::from(e) - 136) as f32);
	[
		((f32::from(r) + 0.5) * scale).min(MAX_RADIANCE),
		((f32::from(g) + 0.5) * scale).min(MAX_RADIANCE),
		((f32::from(b) + 0.5) * scale).min(MAX_RADIANCE),
		1.0,
	]
}

fn encode_rgbe(r: f32, g: f32, b: f32) -> [u8; 4] {
	let peak = r.max(g).max(b);

	if !peak.is_finite() || peak < 1.0e-32 {
		return [0, 0, 0, 0];
	}

	let exp = peak.log2().floor() as i32 + 1;
	let scale = f32::exp2((-exp) as f32) * 256.0;
	let e = (exp + 128).clamp(1, 255) as u8;
	[
		(r * scale).clamp(0.0, 255.0) as u8,
		(g * scale).clamp(0.0, 255.0) as u8,
		(b * scale).clamp(0.0, 255.0) as u8,
		e,
	]
}

fn sh_terms(Vec3 { x, y, z }: Vec3) -> [f32; 9] {
	[
		1.0,
		y,
		z,
		x,
		x * y,
		y * z,
		3.0 * z * z - 1.0,
		x * z,
		x * x - y * y,
	]
}

/// Converts a sanitized [`EnvironmentProbe`] into shader-ready `vec4<f32>[9]` SH uniforms.
#[must_use]
pub fn probe_to_sh_uniforms(probe: &EnvironmentProbe) -> [[f32; 4]; 9] {
	let mut out = [[0.0_f32; 4]; 9];

	for (dst, src) in out.iter_mut().zip(&probe.sh) {
		*dst = [
			src[0] * probe.intensity,
			src[1] * probe.intensity,
			src[2] * probe.intensity,
			0.0,
		];
	}

	out
}

/// A GPU-baked specular prefiltered cubemap + L2 spherical-harmonic irradiance set,
/// ready to bind to [`Renderer::set_environment`](crate::Renderer::set_environment).
pub struct BakedEnvironment {
	_texture: wgpu::Texture,
	/// Cube texture view (`Rgba16Float`, 6 faces, `mips` mip levels).
	pub cubemap_view: wgpu::TextureView,
	/// Number of mip levels in `cubemap_view`.
	pub mips: u32,
	/// Pre-scaled nine-band spherical-harmonic irradiance coefficients.
	pub irradiance: [[f32; 4]; 9],
}

impl std::fmt::Debug for BakedEnvironment {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("BakedEnvironment")
			.field("mips", &self.mips)
			.finish_non_exhaustive()
	}
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BakeParams {
	params: [f32; 4],
}

/// WGSL source of the GPU compute IBL prefilter shader (exposed for multi-backend validation).
#[must_use]
pub const fn ibl_shader_source() -> &'static str {
	include_str!("ibl.wgsl")
}

/// GPU compute IBL baker: turns any [`HdrImage`] into a GGX prefiltered cubemap
/// and spherical-harmonic irradiance probe on the GPU.
pub struct IblBaker {
	pipeline: wgpu::ComputePipeline,
	bind_group_layout: wgpu::BindGroupLayout,
	sampler: wgpu::Sampler,
}

impl IblBaker {
	/// Builds the compute pipeline for GPU IBL baking on `gpu`.
	///
	/// Returns `None` on `RenderTier::Compat` devices lacking compute shaders.
	#[must_use]
	pub fn new(gpu: &Gpu) -> Option<Self> {
		if !gpu.capabilities().supports_compute {
			return None;
		}

		let device = gpu.device();
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d ibl compute"),
			source: wgpu::ShaderSource::Wgsl(ibl_shader_source().into()),
		});
		let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d ibl bgl"),
			entries: &[
				wgpu::BindGroupLayoutEntry {
					binding: 0,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Uniform,
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 1,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: true },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 2,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 3,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::StorageTexture {
						access: wgpu::StorageTextureAccess::WriteOnly,
						format: wgpu::TextureFormat::Rgba16Float,
						view_dimension: wgpu::TextureViewDimension::D2Array,
					},
					count: None,
				},
			],
		});
		let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d ibl layout"),
			bind_group_layouts: &[Some(&bind_group_layout)],
			immediate_size: 0,
		});
		let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_3d ibl prefilter"),
			layout: Some(&pipeline_layout),
			module: &shader,
			entry_point: Some("cs_prefilter_cubemap"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});
		let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			label: Some("leptoskit_3d ibl sampler"),
			address_mode_u: wgpu::AddressMode::Repeat,
			address_mode_v: wgpu::AddressMode::ClampToEdge,
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			..wgpu::SamplerDescriptor::default()
		});

		Some(Self {
			pipeline,
			bind_group_layout,
			sampler,
		})
	}

	/// Bakes `image` on the GPU into a prefiltered `Rgba16Float` cubemap of
	/// `face_size × face_size` texels (clamped to `16..=512`, power-of-two).
	#[must_use]
	pub fn bake(&self, gpu: &Gpu, image: &HdrImage, face_size: u32) -> Arc<BakedEnvironment> {
		let device = gpu.device();
		let queue = gpu.queue();
		let face_size = face_size.clamp(16, 512).next_power_of_two().min(512);
		let mips = (32 - face_size.leading_zeros()).clamp(2, 7);

		// Upload equirectangular source as Rgba16Float (filterable across all Modern backends).
		let src_tex = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d ibl source"),
			size: wgpu::Extent3d {
				width: image.width,
				height: image.height,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::Rgba16Float,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		});
		let src_bytes = image.to_rgba16f_bytes();
		queue.write_texture(
			wgpu::TexelCopyTextureInfo {
				texture: &src_tex,
				mip_level: 0,
				origin: wgpu::Origin3d::ZERO,
				aspect: wgpu::TextureAspect::All,
			},
			&src_bytes,
			wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(image.width * 8),
				rows_per_image: None,
			},
			src_tex.size(),
		);
		let src_view = src_tex.create_view(&wgpu::TextureViewDescriptor::default());

		let cube_tex = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d ibl cubemap"),
			size: wgpu::Extent3d {
				width: face_size,
				height: face_size,
				depth_or_array_layers: 6,
			},
			mip_level_count: mips,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::Rgba16Float,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
			view_formats: &[],
		});

		let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
			label: Some("leptoskit_3d ibl bake"),
		});

		for mip in 0..mips {
			let mip_size = (face_size >> mip).max(1);
			let roughness = mip as f32 / (mips - 1) as f32;
			let samples = if mip == 0 { 1.0 } else { 64.0 };
			let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
				label: Some("leptoskit_3d ibl params"),
				contents: bytemuck::bytes_of(&BakeParams {
					params: [mip_size as f32, samples, roughness, mip as f32],
				}),
				usage: wgpu::BufferUsages::UNIFORM,
			});
			let out_view = cube_tex.create_view(&wgpu::TextureViewDescriptor {
				dimension: Some(wgpu::TextureViewDimension::D2Array),
				base_mip_level: mip,
				mip_level_count: Some(1),
				base_array_layer: 0,
				array_layer_count: Some(6),
				..wgpu::TextureViewDescriptor::default()
			});
			let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
				label: Some("leptoskit_3d ibl mip bg"),
				layout: &self.bind_group_layout,
				entries: &[
					wgpu::BindGroupEntry {
						binding: 0,
						resource: uniform.as_entire_binding(),
					},
					wgpu::BindGroupEntry {
						binding: 1,
						resource: wgpu::BindingResource::TextureView(&src_view),
					},
					wgpu::BindGroupEntry {
						binding: 2,
						resource: wgpu::BindingResource::Sampler(&self.sampler),
					},
					wgpu::BindGroupEntry {
						binding: 3,
						resource: wgpu::BindingResource::TextureView(&out_view),
					},
				],
			});

			let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
				label: Some("leptoskit_3d ibl mip"),
				timestamp_writes: None,
			});
			pass.set_pipeline(&self.pipeline);
			pass.set_bind_group(0, &bg, &[]);
			pass.dispatch_workgroups(mip_size.div_ceil(8), mip_size.div_ceil(8), 6);
		}

		queue.submit([encoder.finish()]);

		let cubemap_view = cube_tex.create_view(&wgpu::TextureViewDescriptor {
			dimension: Some(wgpu::TextureViewDimension::Cube),
			..wgpu::TextureViewDescriptor::default()
		});
		let irradiance = image.irradiance_sh();

		#[allow(clippy::arc_with_non_send_sync)]
		Arc::new(BakedEnvironment {
			_texture: cube_tex,
			cubemap_view,
			mips,
			irradiance,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn radiance_hdr_round_trip_preserves_high_dynamic_range() {
		let sky = HdrImage::procedural_sky(
			[0.2, 0.5, 1.5],
			[1.2, 0.8, 0.5],
			[0.1, 0.1, 0.1],
			[0.0, 1.0, 0.0],
			[1.0, 0.9, 0.7],
			25.0,
			32,
			16,
		);
		let encoded = sky.to_radiance_hdr();
		let decoded = HdrImage::from_radiance_hdr(&encoded).expect("valid RGBE");
		assert_eq!(decoded.width, 32);
		assert_eq!(decoded.height, 16);
		let peak = decoded
			.pixels
			.iter()
			.map(|p| p[0].max(p[1]).max(p[2]))
			.fold(0.0_f32, f32::max);
		assert!(peak > 10.0, "expected HDR peak > 10.0, got {peak}");

		let sh = decoded.irradiance_sh();
		assert!(sh[0][0] > 0.1 && sh[0][2] > 0.1);
	}

	#[test]
	fn rejects_malformed_and_oversized_hdr_and_exr_headers() {
		assert!(matches!(
			HdrImage::from_radiance_hdr(b"not an hdr"),
			Err(IblError::Malformed(_))
		));
		assert!(matches!(
			HdrImage::from_exr_uncompressed(b"not an exr"),
			Err(IblError::Malformed(_))
		));
	}
}
