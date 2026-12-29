//! An asset's GPU copy: its vertex, skin, and index buffers, its morph
//! targets packed into a texture, its textures, and its materials. One copy
//! per device serves every instance in every scene.

use std::sync::Arc;

use wgpu::util::DeviceExt as _;

use crate::asset::AlphaMode;
use crate::asset::Asset;
use crate::asset::TextureRef;
use crate::gpu::Shared;
use crate::mips::Cover;
use crate::mips::TextureUse;
use crate::morph_sums::MorphSource;
use crate::morph_sums::Moved;
use crate::textures::Spread;
use crate::textures::Texture;
use crate::textures::TextureStore;
use crate::textures::Textures;

pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Depth-stencil format used only when relief-print paper knockout is active.
/// Core WebGPU, GLES 3.0, and WebGL2 guarantee 4× MSAA render-attachment
/// support for `Depth24PlusStencil8` with `Features::empty()`.
pub(crate) const DEPTH_STENCIL_FORMAT: wgpu::TextureFormat =
	wgpu::TextureFormat::Depth24PlusStencil8;
/// Texels per row of the morph texture; the shader's `MORPH_WIDTH`.
pub(crate) const MORPH_WIDTH: u32 = 2048;
/// Texels per row of the per-frame data texture; the shader's `DATA_WIDTH`.
pub(crate) const DATA_WIDTH: u32 = 1024;

/// One draw's per-instance attributes: 144 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct InstanceRecord {
	pub model: [[f32; 4]; 4],
	pub tint: [f32; 4],
	pub emissive: [f32; 4],
	pub rim: [f32; 4],
	pub params: [u32; 4],
	/// The part's line: linear RGB, and its weight (0 for none).
	pub ink: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct MaterialUniform {
	base_color: [f32; 4],
	emissive: [f32; 4],
	surface: [f32; 4],
	flags: [u32; 4],
	/// `[clearcoat, clearcoat_roughness, ior, specular_factor]`.
	clearcoat_ior_spec: [f32; 4],
	/// `[specular_color.rgb, anisotropy_strength]`.
	specular_color_aniso: [f32; 4],
	/// `[sheen_color.rgb, sheen_roughness]`.
	sheen: [f32; 4],
	/// `[iridescence, iridescence_ior, iridescence_thickness_nm, anisotropy_rotation]`.
	iridescence_aniso: [f32; 4],
	/// `[transmission, thickness, inv_attenuation_distance, subsurface]`.
	transmission_vol: [f32; 4],
	/// `[attenuation_color.rgb, 0.0]`.
	attenuation_color: [f32; 4],
	/// `[subsurface_color.rgb, 0.0]`.
	subsurface_color: [f32; 4],
}

/// A material's bind group.
pub(crate) struct GpuMaterial {
	pub bind_group: wgpu::BindGroup,
}

pub(crate) struct GpuAsset {
	pub vertices: wgpu::Buffer,
	/// Each vertex's [`InkVertex`](crate::asset::InkVertex), read only by
	/// the outline pipelines.
	pub ink: wgpu::Buffer,
	/// Optional knockout vertex stream with outward boundary-edge normals for
	/// assets that have open sheets; `None` when every mesh is closed.
	pub knockout: Option<wgpu::Buffer>,
	pub skin: Option<wgpu::Buffer>,
	/// Optional 8-bone skinning storage buffer for Modern GPU compute skinning.
	pub skin8: Option<wgpu::Buffer>,
	pub indices: wgpu::Buffer,
	pub morphs: Option<wgpu::BindGroup>,
	/// Raw morph texture view for Modern GPU compute skinning pre-pass.
	pub morphs_view: Option<wgpu::TextureView>,
	/// What its morph targets move, for [`MorphSums`](crate::morph_sums::MorphSums).
	pub moved: Moved,
	pub materials: Vec<GpuMaterial>,
	/// What its materials read. Nothing else keeps the textures in the
	/// device's store.
	#[allow(dead_code)]
	pub textures: Vec<Arc<Texture>>,
	/// How many of its images this GPU cannot read.
	pub unreadable_textures: u32,
}

/// Packs what a morph target does to one vertex into a texel: position xyz
/// and normal xyz as six halves.
pub(crate) fn pack_morph([position, normal]: &[[f32; 4]; 2]) -> [u32; 4] {
	let pack = |a: f32, b: f32| {
		u32::from(half::f16::from_f32(a).to_bits())
			| (u32::from(half::f16::from_f32(b).to_bits()) << 16)
	};
	[
		pack(position[0], position[1]),
		pack(position[2], normal[0]),
		pack(normal[1], normal[2]),
		0,
	]
}

fn upload_morphs(
	device: &wgpu::Device,
	queue: &wgpu::Queue,
	shared: &Shared,
	asset: &Asset,
) -> (Option<wgpu::BindGroup>, Option<wgpu::TextureView>) {
	if asset.morph_deltas.is_empty() {
		return (None, None);
	}

	let (vertices, _) = asset.morph_deltas.as_chunks::<2>();
	let mut texels: Vec<_> = vertices.iter().map(pack_morph).collect();
	let rows = (texels.len() as u32).div_ceil(MORPH_WIDTH);

	if rows > device.limits().max_texture_dimension_2d {
		// The device cannot hold this many targets; the meshes draw unmorphed.
		return (None, None);
	}

	texels.resize((rows * MORPH_WIDTH) as usize, [0; 4]);
	let texture = device.create_texture_with_data(
		queue,
		&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d morph targets"),
			size: wgpu::Extent3d {
				width: MORPH_WIDTH,
				height: rows,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::Rgba32Uint,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		},
		wgpu::util::TextureDataOrder::LayerMajor,
		bytemuck::cast_slice(&texels),
	);
	let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
	(Some(shared.morph_group(device, &view)), Some(view))
}

impl GpuAsset {
	/// What a draw binds to read its morph targets from `source`, where `sums`
	/// are the frame's.
	pub fn morphs<'a>(
		&'a self,
		source: MorphSource,
		sums: &'a wgpu::BindGroup,
	) -> &'a wgpu::BindGroup {
		self.morphs
			.as_ref()
			.filter(|_| source != MorphSource::Sums)
			.unwrap_or(sums)
	}

	/// Uploads an asset: one buffer each for its vertices, skins, and
	/// indices, a texture of its morph deltas, and a bind group per
	/// material. Textures come from `store`, which uploads an image once for
	/// each way that materials read it, however many do.
	#[allow(clippy::too_many_lines)]
	pub fn new(
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		caps: &leptoskit_gpu::Capabilities,
		shared: &Shared,
		store: &mut TextureStore,
		asset: &Asset,
	) -> Self {
		let buffer = |label, contents: &[u8], usage| {
			device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
				label: Some(label),
				// wgpu refuses empty buffers.
				contents: if contents.is_empty() {
					&[0; 32]
				} else {
					contents
				},

				usage,
			})
		};
		let vertex_usage = if caps.supports_compute {
			wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE
		} else {
			wgpu::BufferUsages::VERTEX
		};

		let vertices = buffer(
			"leptoskit_3d vertices",
			bytemuck::cast_slice(&asset.vertices),
			vertex_usage,
		);
		let ink = buffer(
			"leptoskit_3d ink",
			bytemuck::cast_slice(&asset.ink_vertices),
			wgpu::BufferUsages::VERTEX,
		);
		let knockout = (!asset.knockout_vertices.is_empty()).then(|| {
			buffer(
				"leptoskit_3d knockout",
				bytemuck::cast_slice(&asset.knockout_vertices),
				wgpu::BufferUsages::VERTEX,
			)
		});
		let skin = (!asset.skin_vertices.is_empty()).then(|| {
			buffer(
				"leptoskit_3d skin",
				bytemuck::cast_slice(&asset.skin_vertices),
				wgpu::BufferUsages::VERTEX,
			)
		});
		let skin8 = (caps.supports_compute && !asset.skin_vertices_8.is_empty()).then(|| {
			buffer(
				"leptoskit_3d skin8",
				bytemuck::cast_slice(&asset.skin_vertices_8),
				wgpu::BufferUsages::STORAGE,
			)
		});
		let indices = buffer(
			"leptoskit_3d indices",
			bytemuck::cast_slice(&asset.indices),
			wgpu::BufferUsages::INDEX,
		);
		let (morphs, morphs_view) = upload_morphs(device, queue, shared, asset);

		let mut textures = Textures::new(device, queue, caps, asset, store);
		let mut materials = Vec::with_capacity(asset.materials.len());

		for material in &asset.materials {
			let slots = [
				material.base_color_texture,
				material.metallic_roughness_texture,
				material.normal_texture,
				material.occlusion_texture,
				material.emissive_texture,
			];

			let color = TextureUse::Color(material.alpha.into());
			let glow = TextureUse::Color(Cover::Ignored);
			let bound = [
				textures.texture(slots[0], color),
				textures.texture(slots[1], TextureUse::Data),
				textures.texture(slots[2], TextureUse::Normal),
				textures.texture(slots[3], TextureUse::Data),
				textures.texture(slots[4], glow),
			];

			let mut mask = bound
				.iter()
				.enumerate()
				.filter(|(_, texture)| texture.is_some())
				.fold(0_u32, |acc, (index, _)| acc | (1 << index));
			let mut spread = &shared.white;

			match bound[2].as_ref().map(|normals| &normals.spread) {
				Some(Spread::Blue) => mask |= 1 << 5,
				Some(Spread::Beside(view)) => {
					mask |= 1 << 6;
					spread = view;
				}
				Some(Spread::Unknown) | None => {}
			}

			let read = |slot: Option<TextureRef>| slot.map(|slot| (slot.image, slot.tex_coord));

			if read(slots[1]) == read(slots[3]) {
				mask |= 1 << 7;
			}

			for (index, slot) in slots.iter().enumerate() {
				if slot.is_some_and(|s| s.tex_coord == 1) {
					mask |= 1 << (8 + index);
				}
			}

			if material.has_extended_pbr() {
				mask |= 1 << 16;
			}

			if material.tidal {
				mask |= 1 << 17;
			}

			let (mode, cutoff) = match material.alpha {
				AlphaMode::Opaque => (0, 0.0),
				AlphaMode::Mask(cutoff) => (1, cutoff),
				AlphaMode::Blend => (2, 0.0),
			};

			let inv_atten = if material.attenuation_distance.is_finite()
				&& material.attenuation_distance > 1.0e-5
			{
				1.0 / material.attenuation_distance
			} else {
				0.0
			};

			let uniform = MaterialUniform {
				base_color: material.base_color,
				emissive: [
					material.emissive[0],
					material.emissive[1],
					material.emissive[2],
					material.emissive_strength,
				],
				surface: [
					material.metallic,
					material.roughness,
					material.normal_scale,
					material.occlusion_strength,
				],
				flags: [mode, u32::from(material.unlit), mask, f32::to_bits(cutoff)],
				clearcoat_ior_spec: [
					material.clearcoat,
					material.clearcoat_roughness,
					material.ior,
					material.specular_factor,
				],
				specular_color_aniso: [
					material.specular_color[0],
					material.specular_color[1],
					material.specular_color[2],
					material.anisotropy,
				],
				sheen: [
					material.sheen_color[0],
					material.sheen_color[1],
					material.sheen_color[2],
					material.sheen_roughness,
				],
				iridescence_aniso: [
					material.iridescence,
					material.iridescence_ior,
					material.iridescence_thickness,
					material.anisotropy_rotation,
				],
				transmission_vol: [
					material.transmission,
					material.thickness,
					inv_atten,
					material.subsurface,
				],
				attenuation_color: [
					material.attenuation_color[0],
					material.attenuation_color[1],
					material.attenuation_color[2],
					0.0,
				],
				subsurface_color: [
					material.subsurface_color[0],
					material.subsurface_color[1],
					material.subsurface_color[2],
					0.0,
				],
			};
			let uniform = buffer(
				"leptoskit_3d material",
				bytemuck::bytes_of(&uniform),
				wgpu::BufferUsages::UNIFORM,
			);
			let sampler_desc = slots
				.iter()
				.flatten()
				.next()
				.map(|slot| slot.sampler)
				.unwrap_or_default();
			let sampler = textures.sampler(sampler_desc);
			// An empty slot is never sampled, but every material binds the
			// same layout.
			let views = bound.iter().map(|texture| {
				texture
					.as_ref()
					.map_or(&shared.white, |texture| &texture.view)
			});
			let mut entries = vec![wgpu::BindGroupEntry {
				binding: 0,
				resource: uniform.as_entire_binding(),
			}];

			for (index, view) in views.enumerate() {
				entries.push(wgpu::BindGroupEntry {
					binding: index as u32 + 1,
					resource: wgpu::BindingResource::TextureView(view),
				});
			}

			entries.push(wgpu::BindGroupEntry {
				binding: 6,
				resource: wgpu::BindingResource::Sampler(&sampler),
			});
			entries.push(wgpu::BindGroupEntry {
				binding: 7,
				resource: wgpu::BindingResource::TextureView(spread),
			});
			materials.push(GpuMaterial {
				bind_group: device.create_bind_group(&wgpu::BindGroupDescriptor {
					label: Some("leptoskit_3d material"),
					layout: &shared.material_layout,
					entries: &entries,
				}),
			});
		}

		Self {
			vertices,
			ink,
			knockout,
			skin,
			skin8,
			indices,
			morphs,
			morphs_view,
			moved: Moved::new(asset),
			materials,
			unreadable_textures: textures.unreadable(),
			textures: textures.into_held(),
		}
	}
}

/// A GPU buffer that grows to fit what it is given.
pub(crate) struct Growable {
	label: &'static str,
	usage: wgpu::BufferUsages,
	pub buffer: Option<wgpu::Buffer>,
}

impl Growable {
	pub fn new(label: &'static str, usage: wgpu::BufferUsages) -> Self {
		Self {
			label,
			usage: usage | wgpu::BufferUsages::COPY_DST,
			buffer: None,
		}
	}

	/// Makes room for `size` bytes, returning whether the buffer had to be
	/// replaced, with nothing in the new one.
	pub fn reserve(&mut self, device: &wgpu::Device, size: u64) -> bool {
		let replaced = self
			.buffer
			.as_ref()
			.is_none_or(|buffer| buffer.size() < size);

		if replaced {
			self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
				label: Some(self.label),
				size: size.next_power_of_two().max(256),
				usage: self.usage,
				mapped_at_creation: false,
			}));
		}

		replaced
	}

	/// Uploads `data`, returning whether the buffer had to be replaced.
	pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8]) -> bool {
		if data.is_empty() {
			return false;
		}

		let replaced = self.reserve(device, data.len() as u64);

		if let Some(buffer) = &self.buffer {
			queue.write_buffer(buffer, 0, data);
		}

		replaced
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn morph_deltas_pack_into_halves() {
		let packed = pack_morph(&[[1.0, -2.0, 0.5, 0.0], [0.0, 1.0, -1.0, 0.0]]);
		let unpack = |word: u32| {
			[
				half::f16::from_bits(word as u16).to_f32(),
				half::f16::from_bits((word >> 16) as u16).to_f32(),
			]
		};
		assert_eq!(unpack(packed[0]), [1.0, -2.0]);
		assert_eq!(unpack(packed[1]), [0.5, 0.0]);
		assert_eq!(unpack(packed[2]), [1.0, -1.0]);
	}
}
