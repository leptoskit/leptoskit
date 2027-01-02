//! The parts of the glTF 2.0 JSON the loader reads. Unknown fields are
//! ignored; the loader checks `extensionsRequired` itself.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Root {
	pub asset: AssetInfo,
	pub extensions_required: Vec<String>,
	pub scene: Option<usize>,
	pub scenes: Vec<Scene>,
	pub nodes: Vec<Node>,
	pub meshes: Vec<Mesh>,
	pub accessors: Vec<Accessor>,
	pub buffer_views: Vec<BufferView>,
	pub buffers: Vec<Buffer>,
	pub materials: Vec<Material>,
	pub textures: Vec<Texture>,
	pub images: Vec<Image>,
	pub samplers: Vec<Sampler>,
	pub skins: Vec<Skin>,
	pub animations: Vec<Animation>,
	pub extras: Option<RootExtras>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct RootExtras {
	pub outline_smooth_rings: Option<u8>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct AssetInfo {
	pub version: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Scene {
	pub nodes: Vec<usize>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Node {
	pub name: Option<String>,
	pub children: Vec<usize>,
	pub mesh: Option<usize>,
	pub skin: Option<usize>,
	pub matrix: Option<[f32; 16]>,
	pub translation: Option<[f32; 3]>,
	pub rotation: Option<[f32; 4]>,
	pub scale: Option<[f32; 3]>,
	pub weights: Option<Vec<f32>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Mesh {
	pub name: Option<String>,
	pub primitives: Vec<Primitive>,
	pub weights: Option<Vec<f32>>,
	pub extras: Option<MeshExtras>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct MeshExtras {
	pub target_names: Vec<String>,
	pub outline_smooth_rings: Option<u8>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Primitive {
	pub attributes: BTreeMap<String, usize>,
	pub indices: Option<usize>,
	pub material: Option<usize>,
	pub mode: Option<u32>,
	pub targets: Vec<BTreeMap<String, usize>>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Accessor {
	pub buffer_view: Option<usize>,
	pub byte_offset: usize,
	pub component_type: u32,
	pub normalized: bool,
	pub count: usize,
	#[serde(rename = "type")]
	pub kind: String,
	pub sparse: Option<Sparse>,
	pub min: Option<Vec<f32>>,
	pub max: Option<Vec<f32>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Sparse {
	pub count: usize,
	pub indices: SparseIndices,
	pub values: SparseValues,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct SparseIndices {
	pub buffer_view: usize,
	pub byte_offset: usize,
	pub component_type: u32,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct SparseValues {
	pub buffer_view: usize,
	pub byte_offset: usize,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct BufferView {
	pub buffer: usize,
	pub byte_offset: usize,
	pub byte_length: usize,
	pub byte_stride: Option<usize>,
	pub extensions: Option<BufferViewExtensions>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct BufferViewExtensions {
	#[serde(rename = "EXT_meshopt_compression")]
	pub meshopt: Option<Meshopt>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Meshopt {
	pub buffer: usize,
	pub byte_offset: usize,
	pub byte_length: usize,
	pub byte_stride: usize,
	pub count: usize,
	pub mode: String,
	pub filter: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Buffer {
	pub byte_length: usize,
	pub uri: Option<String>,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Material {
	pub name: Option<String>,
	pub pbr_metallic_roughness: Pbr,
	pub normal_texture: Option<NormalTextureInfo>,
	pub occlusion_texture: Option<OcclusionTextureInfo>,
	pub emissive_texture: Option<TextureInfo>,
	pub emissive_factor: [f32; 3],
	pub alpha_mode: String,
	pub alpha_cutoff: f32,
	pub double_sided: bool,
	pub extensions: MaterialExtensions,
	pub extras: Option<serde_json::Value>,
}

impl Default for Material {
	fn default() -> Self {
		Self {
			name: None,
			pbr_metallic_roughness: Pbr::default(),
			normal_texture: None,
			occlusion_texture: None,
			emissive_texture: None,
			emissive_factor: [0.0; 3],
			alpha_mode: "OPAQUE".into(),
			alpha_cutoff: 0.5,
			double_sided: false,
			extensions: MaterialExtensions::default(),
			extras: None,
		}
	}
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct MaterialExtensions {
	#[serde(rename = "KHR_materials_emissive_strength")]
	pub emissive_strength: Option<EmissiveStrength>,
	#[serde(rename = "KHR_materials_unlit")]
	pub unlit: Option<serde_json::Value>,
	#[serde(rename = "KHR_materials_ior")]
	pub ior: Option<MaterialIor>,
	#[serde(rename = "KHR_materials_specular")]
	pub specular: Option<MaterialSpecular>,
	#[serde(rename = "KHR_materials_clearcoat")]
	pub clearcoat: Option<MaterialClearcoat>,
	#[serde(rename = "KHR_materials_sheen")]
	pub sheen: Option<MaterialSheen>,
	#[serde(rename = "KHR_materials_anisotropy")]
	pub anisotropy: Option<MaterialAnisotropy>,
	#[serde(rename = "KHR_materials_iridescence")]
	pub iridescence: Option<MaterialIridescence>,
	#[serde(rename = "KHR_materials_transmission")]
	pub transmission: Option<MaterialTransmission>,
	#[serde(rename = "KHR_materials_volume")]
	pub volume: Option<MaterialVolume>,
	#[serde(rename = "KHR_materials_diffuse_transmission")]
	pub diffuse_transmission: Option<MaterialDiffuseTransmission>,
	#[serde(rename = "KHR_materials_scatter")]
	pub scatter: Option<MaterialScatter>,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EmissiveStrength {
	pub emissive_strength: f32,
}

impl Default for EmissiveStrength {
	fn default() -> Self {
		Self {
			emissive_strength: 1.0,
		}
	}
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MaterialIor {
	pub ior: f32,
}

impl Default for MaterialIor {
	fn default() -> Self {
		Self { ior: 1.5 }
	}
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(clippy::struct_field_names)]
pub struct MaterialSpecular {
	pub specular_factor: f32,
	pub specular_texture: Option<TextureInfo>,
	pub specular_color_factor: [f32; 3],
}

impl Default for MaterialSpecular {
	fn default() -> Self {
		Self {
			specular_factor: 1.0,
			specular_texture: None,
			specular_color_factor: [1.0; 3],
		}
	}
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct MaterialClearcoat {
	pub clearcoat_factor: f32,
	pub clearcoat_roughness_factor: f32,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct MaterialSheen {
	pub sheen_color_factor: [f32; 3],
	pub sheen_roughness_factor: f32,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct MaterialAnisotropy {
	pub anisotropy_strength: f32,
	pub anisotropy_rotation: f32,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(clippy::struct_field_names)]
pub struct MaterialIridescence {
	pub iridescence_factor: f32,
	pub iridescence_ior: f32,
	pub iridescence_thickness_minimum: f32,
	pub iridescence_thickness_maximum: f32,
}

impl Default for MaterialIridescence {
	fn default() -> Self {
		Self {
			iridescence_factor: 0.0,
			iridescence_ior: 1.3,
			iridescence_thickness_minimum: 100.0,
			iridescence_thickness_maximum: 400.0,
		}
	}
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct MaterialTransmission {
	pub transmission_factor: f32,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MaterialVolume {
	pub thickness_factor: f32,
	pub thickness_texture: Option<TextureInfo>,
	pub attenuation_distance: f32,
	pub attenuation_color: [f32; 3],
}

impl Default for MaterialVolume {
	fn default() -> Self {
		Self {
			thickness_factor: 0.0,
			thickness_texture: None,
			attenuation_distance: f32::INFINITY,
			attenuation_color: [1.0; 3],
		}
	}
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[allow(clippy::struct_field_names)]
pub struct MaterialDiffuseTransmission {
	pub diffuse_transmission_factor: f32,
	pub diffuse_transmission_texture: Option<TextureInfo>,
	pub diffuse_transmission_color_factor: [f32; 3],
	pub diffuse_transmission_color_texture: Option<TextureInfo>,
}

impl Default for MaterialDiffuseTransmission {
	fn default() -> Self {
		Self {
			diffuse_transmission_factor: 0.0,
			diffuse_transmission_texture: None,
			diffuse_transmission_color_factor: [1.0; 3],
			diffuse_transmission_color_texture: None,
		}
	}
}

/// [A draft](https://github.com/KhronosGroup/glTF/pull/2579) in December 2026.
#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MaterialScatter {
	pub scatter_strength_factor: f32,
	pub multiscatter_color_factor: [f32; 3],
	pub multiscatter_color_texture: Option<TextureInfo>,
	pub scatter_anisotropy: f32,
}

impl Default for MaterialScatter {
	fn default() -> Self {
		Self {
			scatter_strength_factor: 0.0,
			multiscatter_color_factor: [1.0; 3],
			multiscatter_color_texture: None,
			scatter_anisotropy: 0.0,
		}
	}
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Pbr {
	pub base_color_factor: [f32; 4],
	pub base_color_texture: Option<TextureInfo>,
	pub metallic_factor: f32,
	pub roughness_factor: f32,
	pub metallic_roughness_texture: Option<TextureInfo>,
}

impl Default for Pbr {
	fn default() -> Self {
		Self {
			base_color_factor: [1.0; 4],
			base_color_texture: None,
			metallic_factor: 1.0,
			roughness_factor: 1.0,
			metallic_roughness_texture: None,
		}
	}
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct TextureInfo {
	pub index: usize,
	pub tex_coord: u32,
	pub extensions: TextureInfoExtensions,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NormalTextureInfo {
	pub index: usize,
	pub tex_coord: u32,
	pub scale: f32,
	pub extensions: TextureInfoExtensions,
}

impl Default for NormalTextureInfo {
	fn default() -> Self {
		Self {
			index: 0,
			tex_coord: 0,
			scale: 1.0,
			extensions: TextureInfoExtensions::default(),
		}
	}
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OcclusionTextureInfo {
	pub index: usize,
	pub tex_coord: u32,
	pub strength: f32,
	pub extensions: TextureInfoExtensions,
}

impl Default for OcclusionTextureInfo {
	fn default() -> Self {
		Self {
			index: 0,
			tex_coord: 0,
			strength: 1.0,
			extensions: TextureInfoExtensions::default(),
		}
	}
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct TextureInfoExtensions {
	#[serde(rename = "KHR_texture_transform")]
	pub texture_transform: Option<TextureTransform>,
}

/// `KHR_texture_transform`: texture coordinates scaled, then rotated, then
/// offset, and optionally read from another set. gltfpack writes one for
/// every texture whose coordinates it quantizes.
#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextureTransform {
	pub offset: [f32; 2],
	pub rotation: f32,
	pub scale: [f32; 2],
	pub tex_coord: Option<u32>,
}

impl Default for TextureTransform {
	fn default() -> Self {
		Self {
			offset: [0.0; 2],
			rotation: 0.0,
			scale: [1.0; 2],
			tex_coord: None,
		}
	}
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Texture {
	pub source: Option<usize>,
	pub sampler: Option<usize>,
	pub extensions: TextureExtensions,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct TextureExtensions {
	#[serde(rename = "KHR_texture_basisu")]
	pub basisu: Option<TextureBasisu>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct TextureBasisu {
	pub source: Option<usize>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Image {
	pub name: Option<String>,
	pub uri: Option<String>,
	pub mime_type: Option<String>,
	pub buffer_view: Option<usize>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Sampler {
	pub mag_filter: Option<u32>,
	pub min_filter: Option<u32>,
	pub wrap_s: Option<u32>,
	pub wrap_t: Option<u32>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Skin {
	pub inverse_bind_matrices: Option<usize>,
	pub joints: Vec<usize>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Animation {
	pub name: Option<String>,
	pub channels: Vec<Channel>,
	pub samplers: Vec<AnimationSampler>,
	/// Whatever the file's maker put there; `labels` are looked for in it.
	pub extras: Option<serde_json::Value>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Channel {
	pub sampler: usize,
	pub target: ChannelTarget,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ChannelTarget {
	pub node: Option<usize>,
	pub path: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct AnimationSampler {
	pub input: usize,
	pub output: usize,
	pub interpolation: Option<String>,
}
