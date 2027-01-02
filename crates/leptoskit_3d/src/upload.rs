//! An asset's GPU copy: its vertex, skin, and index buffers, its morph
//! targets packed into a texture, its textures, and its materials. One copy
//! per device serves every instance in every scene.

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use half::f16;
use half::slice::HalfFloatSliceExt as _;
use wgpu::util::DeviceExt as _;

use crate::asset::AlphaMode;
use crate::asset::Asset;
use crate::asset::Ground;
use crate::asset::MaskShadow;
use crate::asset::Material;
use crate::asset::SamplerDesc;
use crate::asset::TextureRef;
use crate::gpu::Shared;
use crate::mips::Cover;
use crate::mips::TextureUse;
use crate::morph_sums::MorphSource;
use crate::textures::GroundTextures;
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

impl InstanceRecord {
	/// Whether this instance uses default white tint, no emissive/rim overrides,
	/// no additive/wetness flags, and no surface-following morph normals, so it
	/// can use the minimal 52-byte `CompactVaryings` vertex/fragment path.
	#[inline]
	pub fn is_plain(&self) -> bool {
		self.tint == [1.0, 1.0, 1.0, 1.0]
			&& self.emissive[3] < 0.0
			&& self.rim[3] <= 0.0
			&& self.params[3].trailing_zeros() >= 10
	}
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
	/// `[transmission, thickness, inv_attenuation_distance, 0.0]`.
	transmission_vol: [f32; 4],
	/// `[attenuation_color.rgb, 0.0]`.
	attenuation_color: [f32; 4],
	/// `[scatter.path, scatter.thickness]`.
	body: [f32; 4],
	/// `[thin.color.rgb, thin.share]`, or those of `scatter.sheet`.
	thin: [f32; 4],
}

/// Which textures say what comes through a thin material, or out of skin.
struct Sheet {
	/// The one that is bound where another material has its glow.
	bound: Option<TextureRef>,
	/// What that one holds.
	holds: TextureUse,
	/// Bits of the texture mask.
	mask: u32,
}

impl Sheet {
	/// The colour comes from the base texture, and the share from its alpha.
	const IN_BASE: [u32; 2] = [1 << 17, 1 << 18];
	/// They come from the texture that is bound for them.
	const BOUND: [u32; 2] = [1 << 19, 1 << 20];
	/// How thick skin is comes from the green of the texture that is bound.
	const THICKNESS: u32 = 1 << 21;

	/// What `material` reads for the light that comes through it or out of it, if
	/// any does.
	///
	/// A stage can read only so many textures, so there is room for one besides the
	/// base texture, and only if the material does not glow.
	fn new(material: &Material) -> Option<Self> {
		let (thin, thickness) = match (&material.scatter, &material.thin) {
			(Some(scatter), _) => (&scatter.sheet, scatter.thickness_texture),
			(None, thin) => (thin.as_ref()?, None),
		};
		let place = |texture: TextureRef| (texture.image, texture.tex_coord);
		let base = material.base_color_texture.map(place);
		let textures = [thin.color_texture, thin.share_texture];
		let bound = thickness
			.or_else(|| {
				let mut others = textures.into_iter().flatten();
				others.find(|&texture| Some(place(texture)) != base)
			})
			.filter(|_| material.emissive_texture.is_none());
		let measures = thickness.is_some() && bound.is_some();
		let mut mask = if measures { Self::THICKNESS } else { 0 };
		let mut is_whole = thickness.is_none() || measures;

		for (index, texture) in textures.into_iter().enumerate() {
			let texture = texture.map(place);

			if texture.is_none() {
				continue;
			}

			if texture == base {
				mask |= Self::IN_BASE[index];
			} else if texture == bound.map(place) && !measures {
				mask |= Self::BOUND[index];
			} else {
				is_whole = false;
			}
		}

		if !is_whole {
			log::warn!(
				"the material {:?} has more textures than a thin one or skin can read, so its light \
				 comes through as if it were even",
				material.name
			);
		}

		Some(Self {
			bound,
			holds: if measures {
				TextureUse::Data
			} else {
				TextureUse::Color(Cover::Ignored)
			},
			mask,
		})
	}
}

/// The bit of the texture mask for a shadow that is as thin as the alpha says:
/// `BY_ALPHA` in `shadow_csm.wgsl`.
const SHADOW_BY_ALPHA: u32 = 1 << 24;

/// The bit of the texture mask that says which texture's alpha scales how
/// strongly `material` reflects, or 0 if none does.
///
/// A stage can read only so many textures, so it has to be one that the
/// material reads anyway.
fn strength_bit(material: &Material) -> u32 {
	const IN_SURFACE: u32 = 1 << 22;
	const IN_OCCLUSION: u32 = 1 << 23;

	let place = |texture: TextureRef| (texture.image, texture.tex_coord);
	let Some(strength) = material.specular_texture.map(place) else {
		return 0;
	};

	if material.metallic_roughness_texture.map(place) == Some(strength) {
		IN_SURFACE
	} else if material.occlusion_texture.map(place) == Some(strength) {
		IN_OCCLUSION
	} else {
		log::warn!(
			"the material {:?} keeps its specularTexture apart from its occlusion and its \
			 roughness, so it reflects as strongly all over as its specularFactor says",
			material.name
		);
		0
	}
}

/// How many mips of a layer's normals [`GroundUniform`] describes, enough for
/// one 4096 texels wide.
const GROUND_MIPS: usize = 13;

/// `Ground` in `ground.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct GroundUniform {
	/// The x and z of the mask's first corner, one over its side, and the
	/// number of the last layer.
	place: [f32; 4],
	/// The colour that water multiplies the ground's by, and its roughness.
	wet: [f32; 4],
	/// How strongly it reflects when dry and when soaked, and the scale of the
	/// layers' bumps.
	strength: [f32; 4],
	/// How much the normals of each layer disagree in each mip.
	spread: [[f32; 4]; GROUND_MIPS],
}

impl GroundUniform {
	fn new(ground: &Ground, normals: &Texture) -> Self {
		let [x, z] = ground.corner;
		let [red, green, blue] = ground.wet_color;
		let [dry, soaked] = ground.strength;
		let last = ground.colors.len() - 1;
		let averages = match &normals.spread {
			Spread::Average(layers) => layers.as_slice(),
			_ => &[],
		};
		// Past the last layer, and past the smallest mip, comes more of the
		// same.
		let spread = |layer: usize, mip: usize| {
			averages
				.get(layer.min(last))
				.and_then(|mips| mips.get(mip).or(mips.last()))
				.copied()
				.unwrap_or(0.0)
		};

		Self {
			place: [x, z, ground.side.recip(), last as f32],
			wet: [red, green, blue, ground.wet_roughness],
			strength: [dry, soaked, ground.normal_scale, 0.0],
			spread: std::array::from_fn(|mip| {
				[spread(0, mip), spread(1, mip), spread(2, mip), 0.0]
			}),
		}
	}
}

/// A material's bind groups.
pub(crate) struct GpuMaterial {
	/// Its factors and its own textures.
	pub bind_group: wgpu::BindGroup,
	/// Whether its texture cuts parts of it out.
	pub masked: bool,
	/// Whether the material uses tangent-frame anisotropy (must keep tangents even
	/// in planar reflections).
	pub needs_aniso: bool,
	/// Narrowest varying layout supported by this material's texture slots when
	/// vertex colours and per-instance parameters are default.
	varyings_base: crate::gpu::Varyings,
	/// What it binds instead to draw as ground, if it is that.
	pub ground: Option<wgpu::BindGroup>,
}

impl GpuMaterial {
	/// Chooses the narrowest varying layout sufficient for this material given
	/// whether the primitive has uniform white vertex colours and default
	/// instance parameters.
	#[inline]
	pub fn varyings(&self, plain_colors: bool, plain_instance: bool) -> crate::gpu::Varyings {
		if plain_colors && plain_instance {
			self.varyings_base
		} else {
			crate::gpu::Varyings::Full
		}
	}
}

/// What the materials of one [`Ground`] bind alike.
struct GpuGround {
	textures: GroundTextures,
	uniform: wgpu::Buffer,
}

/// How ground reads its layers.
const REPEATING: SamplerDesc = SamplerDesc {
	nearest: false,
	repeat_u: 1,
	repeat_v: 1,
};
/// How it reads what lies on it once.
const ONCE: SamplerDesc = SamplerDesc {
	nearest: false,
	repeat_u: 0,
	repeat_v: 0,
};

impl GpuGround {
	/// `@group(1)` of `ground.wgsl`, with a material's own factors, and its
	/// normal map with the spread of that.
	fn bind_group(
		&self,
		device: &wgpu::Device,
		shared: &Shared,
		material: &wgpu::Buffer,
		[relief, spread]: [&wgpu::TextureView; 2],
		[repeating, once]: &[wgpu::Sampler; 2],
	) -> wgpu::BindGroup {
		use wgpu::BindingResource as R;

		let GroundTextures {
			mask,
			colors,
			normals,
			surfaces,
		} = &self.textures;
		let resources = [
			material.as_entire_binding(),
			R::TextureView(&mask.view),
			R::TextureView(&colors.view),
			R::TextureView(&normals.view),
			R::TextureView(&surfaces.view),
			R::TextureView(relief),
			R::TextureView(spread),
			R::Sampler(repeating),
			R::Sampler(once),
			self.uniform.as_entire_binding(),
		];
		let mut binding = 0..;
		let entries = resources.map(|resource| wgpu::BindGroupEntry {
			binding: binding.next().unwrap_or_default(),
			resource,
		});
		device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d ground"),
			layout: shared.ground_layout(device),
			entries: &entries,
		})
	}
}

/// The next [`GpuAsset::id`].
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

pub(crate) struct GpuAsset {
	/// Its own, among all there ever were. An address is soon taken again.
	pub id: u64,
	pub vertices: wgpu::Buffer,
	/// Packed 12-byte `[f32; 3]` position-only vertex stream (4x denser than
	/// `vertices`) for solid shadow-map and depth-first passes.
	pub positions: wgpu::Buffer,
	/// Whether every vertex in `vertices` has opaque white vertex colour `[255; 4]`.
	pub plain_colors: bool,
	/// Per-primitive `(base_vertex, vertex_count)` plain-colour lookup, populated
	/// only when `plain_colors` is false so mixed glTF bundles still keep compact
	/// varyings on their white-colour primitives.
	primitive_plain_colors: std::collections::HashMap<(u32, u32), bool>,
	/// Each vertex's [`InkVertex`](crate::asset::InkVertex), read only by
	/// the outline pipelines.
	pub ink: wgpu::Buffer,
	/// Optional knockout vertex stream with outward boundary-edge normals for
	/// assets that have open sheets; `None` when every mesh is closed.
	pub knockout: Option<wgpu::Buffer>,
	pub skin: Option<wgpu::Buffer>,
	/// Optional 8-bone skinning storage buffer for Modern GPU compute skinning.
	/// See [`Self::skin8`].
	skin8: OnceLock<wgpu::Buffer>,
	/// Whether this asset has genuine secondary bone influences (`JOINTS_1`/`WEIGHTS_1`).
	pub has_eight_bones: bool,
	pub indices: wgpu::Buffer,
	pub morphs: Option<wgpu::BindGroup>,
	/// Raw morph texture view for Modern GPU compute skinning pre-pass.
	pub morphs_view: Option<wgpu::TextureView>,
	/// What its morph targets move, for [`MorphSums`](crate::morph_sums::MorphSums).
	pub materials: Vec<GpuMaterial>,
	/// What its materials read. Nothing else keeps the textures in the
	/// device's store.
	#[allow(dead_code)]
	pub textures: Vec<Arc<Texture>>,
	/// How many of its images this GPU cannot read.
	pub unreadable_textures: u32,
}

impl GpuAsset {
	/// Whether every vertex in the primitive at `(base_vertex, vertex_count)` has
	/// opaque white vertex colour `[255; 4]`.
	#[inline]
	pub fn primitive_plain_colors(&self, base_vertex: u32, vertex_count: u32) -> bool {
		self.plain_colors
			|| self
				.primitive_plain_colors
				.get(&(base_vertex, vertex_count))
				.copied()
				.unwrap_or(false)
	}
}

/// Makes each of `texels` what a morph target does to the position and to the normal
/// of a vertex, as eight halves of which the fourth and the last are zero.
pub(crate) fn pack_morphs(deltas: &[[f32; 6]], texels: &mut [[u32; 4]]) {
	/// How many vertices are turned into halves at a time.
	const BLOCK: usize = 64;

	for (deltas, texels) in deltas.chunks(BLOCK).zip(texels.chunks_mut(BLOCK)) {
		let mut halves = [[f16::ZERO; 6]; BLOCK];
		let halves = &mut halves[..deltas.len()];
		halves
			.as_flattened_mut()
			.convert_from_f32_slice(deltas.as_flattened());

		for (texel, half) in texels.iter_mut().zip(halves) {
			let mut padded = [[f16::ZERO; 4]; 2];
			padded[0][..3].copy_from_slice(&half[..3]);
			padded[1][..3].copy_from_slice(&half[3..]);
			*texel = bytemuck::cast(padded.map(|half| half.map(f16::to_bits)));
		}
	}
}

/// The texels of every morph target of `asset`, and then those of its slopes.
fn morph_texels(asset: &Asset) -> Vec<[u32; 4]> {
	let mut slopes: Vec<_> = asset.slopes().collect();
	slopes.sort_unstable_by_key(|slopes| slopes.first);
	let mut texels = vec![[0; 4]; asset.morphs.vertices()];

	for primitive in asset.meshes.iter().flat_map(|mesh| &mesh.primitives) {
		let Some(range) = primitive.morph else {
			continue;
		};
		let count = primitive.vertex_count as usize;
		let targets = texels[range.texel as usize..].chunks_mut(count.max(1));

		for (target, texels) in (0..range.targets).zip(targets) {
			let target = (range.first + target) as usize;
			asset.morphs.visit(target, 0..count, |first, deltas| {
				pack_morphs(deltas, &mut texels[first..][..deltas.len()]);
			});
		}
	}

	for slopes in slopes {
		slopes.pack(&mut texels);
	}

	texels
}

fn upload_morphs(
	device: &wgpu::Device,
	queue: &wgpu::Queue,
	shared: &Shared,
	asset: &Asset,
) -> (Option<wgpu::BindGroup>, Option<wgpu::TextureView>) {
	let mut texels = morph_texels(asset);

	if texels.is_empty() {
		return (None, None);
	}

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

	/// All the bones that each skinned vertex of `asset`, which this is a copy of,
	/// follows. Only [`ComputeSkinner`](crate::ComputeSkinner) reads them, so they are
	/// sent when it first asks. `None` without a skin.
	pub fn skin8(&self, device: &wgpu::Device, asset: &Asset) -> Option<&wgpu::Buffer> {
		self.skin.as_ref()?;

		Some(self.skin8.get_or_init(|| {
			device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
				label: Some("leptoskit_3d skin8"),
				contents: bytemuck::cast_slice(&asset.whole().eight_bones()),
				usage: wgpu::BufferUsages::STORAGE,
			})
		}))
	}

	/// Returns the GPU storage buffer carrying skin weights for live compute
	/// skinning, alongside whether it stores 8-bone (`SkinVertex8`) or 4-bone
	/// (`SkinVertex`) records.
	pub fn skin_storage(&self) -> Option<(&wgpu::Buffer, bool)> {
		if self.has_eight_bones {
			self.skin8.get().map(|buf| (buf, true))
		} else {
			self.skin.as_ref().map(|buf| (buf, false))
		}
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

		let arrays = asset.whole();
		let (plain_colors, primitive_plain_colors) =
			collect_primitive_plain_colors(asset, &arrays.vertices);

		let vertices = buffer(
			"leptoskit_3d vertices",
			bytemuck::cast_slice(&arrays.vertices),
			vertex_usage,
		);
		let raw_positions: Vec<[f32; 3]> = arrays.vertices.iter().map(|v| v.position).collect();
		let positions = buffer(
			"leptoskit_3d positions",
			bytemuck::cast_slice(&raw_positions),
			wgpu::BufferUsages::VERTEX,
		);
		let ink = buffer(
			"leptoskit_3d ink",
			bytemuck::cast_slice(&arrays.ink()),
			wgpu::BufferUsages::VERTEX,
		);
		let knockout = (!arrays.knockout_vertices.is_empty()).then(|| {
			buffer(
				"leptoskit_3d knockout",
				bytemuck::cast_slice(&arrays.knockout_vertices),
				wgpu::BufferUsages::VERTEX,
			)
		});
		let skin_usage = if caps.supports_compute {
			wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE
		} else {
			wgpu::BufferUsages::VERTEX
		};
		let skin = (!arrays.skin_vertices.is_empty()).then(|| {
			buffer(
				"leptoskit_3d skin",
				bytemuck::cast_slice(&arrays.skin_vertices),
				skin_usage,
			)
		});
		let has_eight_bones = !arrays.skin_vertices_8.is_empty();
		let skin8 = OnceLock::new();

		if has_eight_bones && caps.supports_compute {
			let _ = skin8.set(buffer(
				"leptoskit_3d skin8",
				bytemuck::cast_slice(&arrays.skin_vertices_8),
				wgpu::BufferUsages::STORAGE,
			));
		}

		let indices = buffer(
			"leptoskit_3d indices",
			bytemuck::cast_slice(&arrays.indices),
			wgpu::BufferUsages::INDEX,
		);
		drop(arrays);
		let (morphs, morphs_view) = upload_morphs(device, queue, shared, asset);

		let mut textures = Textures::new(device, queue, caps, asset, store);
		let grounds: Vec<Option<GpuGround>> = asset
			.grounds
			.iter()
			.map(|ground| {
				let textures = textures.ground(ground)?;
				let uniform = GroundUniform::new(ground, &textures.normals);
				Some(GpuGround {
					uniform: buffer(
						"leptoskit_3d ground",
						bytemuck::bytes_of(&uniform),
						wgpu::BufferUsages::UNIFORM,
					),
					textures,
				})
			})
			.collect();
		let mut materials = Vec::with_capacity(asset.materials.len());

		for material in &asset.materials {
			let ground = material.ground.and_then(|index| grounds[index].as_ref());
			let sheet = Sheet::new(material);
			let through = sheet.as_ref().and_then(|sheet| sheet.bound);
			let slots = match ground {
				None => [
					material.base_color_texture,
					material.metallic_roughness_texture,
					material.normal_texture,
					material.occlusion_texture,
					material.emissive_texture.or(through),
				],
				// The layers take the place of the others.
				Some(_) => [None, None, material.normal_texture, None, None],
			};

			let color = TextureUse::Color(material.alpha.into());
			let glow = sheet
				.as_ref()
				.map_or(TextureUse::Color(Cover::Ignored), |sheet| sheet.holds);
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

			if let Some(sheet) = &sheet {
				mask |= sheet.mask;
			}

			if through.is_some() {
				mask &= !(1 << 4);
			}

			match bound[2].as_ref().map(|normals| &normals.spread) {
				Some(Spread::Blue) => mask |= 1 << 5,
				Some(Spread::Beside(view)) => {
					mask |= 1 << 6;
					spread = view;
				}
				Some(Spread::Unknown | Spread::Average(_)) | None => {}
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

			let strength = ground.map_or_else(|| strength_bit(material), |_| 0);
			mask |= strength;

			if material.mask_shadow == MaskShadow::ByAlpha {
				mask |= SHADOW_BY_ALPHA;
			}

			let extended = match ground {
				None => material.has_extended_pbr() || strength != 0,
				// Ground says for itself how strongly it reflects.
				Some(_) => Material {
					specular_factor: 1.0,
					..material.clone()
				}
				.has_extended_pbr(),
			};

			if extended {
				mask |= 1 << 16;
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

			let scatter = material.scatter.as_ref();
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
				transmission_vol: [material.transmission, material.thickness, inv_atten, 0.0],
				attenuation_color: [
					material.attenuation_color[0],
					material.attenuation_color[1],
					material.attenuation_color[2],
					0.0,
				],
				body: scatter.map_or([0.0; 4], |scatter| {
					glam::Vec3::from(scatter.path)
						.extend(scatter.thickness)
						.to_array()
				}),
				thin: scatter
					.map(|scatter| &scatter.sheet)
					.or(material.thin.as_ref())
					.map_or([0.0; 4], |thin| {
						glam::Vec3::from(thin.color).extend(thin.share).to_array()
					}),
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

			let (needs_aniso, varyings_base) = material_varyings_base(material, mask);
			materials.push(GpuMaterial {
				masked: matches!(material.alpha, AlphaMode::Mask(_)),
				needs_aniso,
				varyings_base,
				bind_group: device.create_bind_group(&wgpu::BindGroupDescriptor {
					label: Some("leptoskit_3d material"),
					layout: &shared.material_layout,
					entries: &entries,
				}),
				ground: ground.map(|ground| {
					let relief = bound[2]
						.as_ref()
						.map_or(&shared.white, |texture| &texture.view);
					let samplers = [REPEATING, ONCE].map(|desc| textures.sampler(desc));
					ground.bind_group(device, shared, &uniform, [relief, spread], &samplers)
				}),
			});
		}

		let unreadable_textures = textures.unreadable();
		let textures = textures.into_held();
		asset.release();

		Self {
			id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
			vertices,
			positions,
			plain_colors,
			primitive_plain_colors,
			ink,
			knockout,
			skin,
			skin8,
			has_eight_bones,
			indices,
			morphs,
			morphs_view,
			materials,
			unreadable_textures,
			textures,
		}
	}
}

/// Determines whether all vertices in `asset` have uniform opaque white vertex
/// colour, and builds a per-primitive lookup table only when some vertices vary.
fn collect_primitive_plain_colors(
	asset: &Asset,
	vertices: &[crate::asset::Vertex],
) -> (bool, std::collections::HashMap<(u32, u32), bool>) {
	let plain_colors = vertices
		.iter()
		.all(|vertex| vertex.color == [255, 255, 255, 255]);
	let mut by_primitive = std::collections::HashMap::new();

	if plain_colors {
		return (true, by_primitive);
	}

	for mesh in &asset.meshes {
		for primitive in &mesh.primitives {
			let start = primitive.base_vertex as usize;
			let end = start.saturating_add(primitive.vertex_count as usize);
			let is_plain = vertices
				.get(start..end)
				.is_some_and(|slice| slice.iter().all(|v| v.color == [255, 255, 255, 255]));
			by_primitive.insert((primitive.base_vertex, primitive.vertex_count), is_plain);
		}
	}

	(false, by_primitive)
}

/// Computes `(needs_aniso, varyings_base)` for a material from its anisotropy,
/// normal map presence, and `TEXCOORD_1` texture mask bits.
fn material_varyings_base(material: &Material, mask: u32) -> (bool, crate::gpu::Varyings) {
	const UV1_MASK: u32 = 0x1f00;
	let needs_aniso = material.anisotropy.abs() > 1.0e-3;
	let needs_tangent = material.normal_texture.is_some() || needs_aniso;
	let varyings_base = if (mask & UV1_MASK) != 0 {
		crate::gpu::Varyings::Full
	} else if needs_tangent {
		crate::gpu::Varyings::CompactNormal
	} else {
		crate::gpu::Varyings::Compact
	};
	(needs_aniso, varyings_base)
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
		let mut packed = [[7; 4]; 3];
		let deltas = [
			[1.0, -2.0, 0.5, 0.0, 1.0, -1.0],
			[0.25, 0.0, 0.0, 0.0, 0.0, -8.0],
		];
		pack_morphs(&deltas, &mut packed[1..]);
		let unpack = |word: u32| {
			[word as u16, (word >> 16) as u16].map(|half| f16::from_bits(half).to_f32())
		};
		assert_eq!(packed[0], [7; 4], "they go where they belong");
		assert_eq!(
			[packed[1].map(unpack), packed[2].map(unpack)],
			[
				[[1.0, -2.0], [0.5, 0.0], [0.0, 1.0], [-1.0, 0.0]],
				[[0.25, 0.0], [0.0, 0.0], [0.0, 0.0], [-8.0, 0.0]],
			]
		);
	}

	#[cfg(not(target_arch = "wasm32"))]
	#[test]
	fn each_target_has_a_texel_for_every_vertex_of_its_part() {
		let mut builder = crate::renderer::fixture::Builder::default();
		let position = builder.floats(&[0., 0., 0., 1., 0., 0., 0., 1., 0.], 3, true);
		// What moves which vertex, and how far: the first part has two targets.
		let mut target = |vertex: usize, by: f32| {
			let mut deltas = [0.0; 9];
			deltas[vertex * 3] = by;
			builder.floats(&deltas, 3, true)
		};
		let targets = [target(1, 0.1), target(2, 0.5), target(0, 0.3)];
		let [a, b, c] = targets.map(|target| format!(r#"{{"POSITION":{target}}}"#));
		let part = format!(r#""attributes":{{"POSITION":{position}}}"#);
		let file = builder.glb(&format!(
			r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0,1]}}],
"nodes":[{{"mesh":0}},{{"mesh":1}}],
"meshes":[{{"primitives":[{{{part},"targets":[{a},{b}]}},{{{part}}}]}},{{"primitives":[{{{part},"targets":[{c}]}}]}}]"#
		));
		let asset = Asset::from_slice(&file).unwrap();
		let texels = morph_texels(&asset);
		let moved = texels
			.iter()
			.enumerate()
			.filter(|(_, texel)| **texel != [0; 4]);
		let moved: Vec<_> = moved
			.map(|(at, [x, ..])| (at, f16::from_bits(*x as u16)))
			.collect();
		let expected = [(1, 0.1), (5, 0.5), (6, 0.3)];
		assert_eq!(texels.len(), 9);
		assert_eq!(moved, expected.map(|(at, by)| (at, f16::from_f32(by))));
		let first = asset.meshes[1].primitives[0].morph.unwrap();
		assert_eq!([first.first, first.targets, first.texel], [2, 1, 6]);
	}
}
