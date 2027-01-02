//! A loaded model: meshes, materials, the node tree, skins, and animation
//! clips, decoded once and shared by every instance in every scene.

pub(crate) use crate::image::NamedImage;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;

use crate::morphs::Targets;
use crate::reload::Elsewhere;
use crate::surface::Slopes;

/// One vertex as the GPU reads it: 48 bytes (16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Vertex {
	pub position: [f32; 3],
	pub normal: [f32; 3],
	/// `xy` = `TEXCOORD_0`, `zw` = `TEXCOORD_1` (defaults to `TEXCOORD_0`).
	pub uv: [f32; 4],
	/// Linear RGBA, from `COLOR_0`; white when the mesh has none.
	pub color: [u8; 4],
	/// `MikkTSpace` unit tangent `xyz` and bitangent handedness `w` (`±127`),
	/// stored as `wgpu::VertexFormat::Snorm8x4`.
	pub tangent: [i8; 4],
}

/// The top-4 joints and weights of a skinned vertex: 16 bytes (WebGL2/Compat vertex shader).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct SkinVertex {
	pub joints: [u16; 4],
	/// Weights as unsigned normalized 16-bit values, summing to one.
	pub weights: [u16; 4],
}

/// Full 8-bone skinning influences (`JOINTS_0`/`WEIGHTS_0` + `JOINTS_1`/`WEIGHTS_1`):
/// 32 bytes, consumed by the Modern GPU compute skinning pre-pass.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct SkinVertex8 {
	pub joints0: [u16; 4],
	pub weights0: [u16; 4],
	pub joints1: [u16; 4],
	pub weights1: [u16; 4],
}

/// What the ink line needs of a vertex: 4 bytes, beside [`Vertex`] so the
/// shaded pipelines never read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct InkVertex {
	/// The outline normal as signed normalized bytes: the normal of every
	/// face that meets at the vertex's position, across the mesh's
	/// primitives, so the outline stays closed at hard edges.
	pub normal: [i8; 3],
	/// The line weight minus one, as a signed normalized byte: -127 draws no
	/// line, 0 the part's line, 127 one twice as heavy.
	pub weight: i8,
}

impl InkVertex {
	/// What a vertex says by itself, which no other at its place has another normal
	/// than, and no file another line.
	pub fn of(vertex: &Vertex) -> Self {
		Self {
			normal: snorm(vertex.normal.into()),
			weight: 0,
		}
	}
}

impl From<&SkinVertex> for SkinVertex8 {
	fn from(skin: &SkinVertex) -> Self {
		Self {
			joints0: skin.joints,
			weights0: skin.weights,
			..Self::default()
		}
	}
}

/// A unit vector as signed normalized bytes.
pub(crate) fn snorm(vector: Vec3) -> [i8; 3] {
	vector
		.to_array()
		.map(|value| (value.clamp(-1.0, 1.0) * 127.0).round() as i8)
}

/// An axis-aligned box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Aabb {
	pub min: Vec3,
	pub max: Vec3,
}

impl Aabb {
	pub const EMPTY: Self = Self {
		min: Vec3::splat(f32::INFINITY),
		max: Vec3::splat(f32::NEG_INFINITY),
	};

	pub fn is_empty(&self) -> bool {
		self.min.x > self.max.x
	}

	pub fn grow(&mut self, point: Vec3) {
		self.min = self.min.min(point);
		self.max = self.max.max(point);
	}

	pub fn union(self, other: Self) -> Self {
		Self {
			min: self.min.min(other.min),
			max: self.max.max(other.max),
		}
	}

	pub fn center(&self) -> Vec3 {
		(self.min + self.max) * 0.5
	}

	/// The box around this one after `matrix` moves it.
	pub fn transformed(&self, matrix: &Mat4) -> Self {
		if self.is_empty() {
			return *self;
		}

		let center = matrix.transform_point3(self.center());
		let extent = (self.max - self.min) * 0.5;
		let x = matrix.x_axis.truncate().abs() * extent.x;
		let y = matrix.y_axis.truncate().abs() * extent.y;
		let z = matrix.z_axis.truncate().abs() * extent.z;
		let half = x + y + z;

		Self {
			min: center - half,
			max: center + half,
		}
	}
}

/// Where a primitive's morph targets are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MorphRange {
	/// The first of them in [`Asset::morphs`].
	pub first: u32,
	pub targets: u32,
	/// Where they start on the GPU, which has a texel for each vertex of each target:
	/// that of target `t` and vertex `v` is `texel + t * vertex_count + v`.
	pub texel: u32,
}

impl MorphRange {
	/// Its targets' places in [`Asset::morphs`].
	pub fn targets(self) -> std::ops::Range<usize> {
		self.first as usize..(self.first + self.targets) as usize
	}
}

/// A drawable piece of a mesh with one material. Its indices count from its
/// own first vertex.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Primitive {
	pub base_vertex: u32,
	pub vertex_count: u32,
	pub first_index: u32,
	pub index_count: u32,
	pub material: usize,
	pub bounds: Aabb,
	/// Where its joints and weights start in [`Asset::skin_vertices`] and [`Asset::skin_vertices_8`].
	pub skin_base: Option<u32>,
	pub morph: Option<MorphRange>,
	/// How it changes along its surface, if its normals follow that. See
	/// [`Asset::with_surface_normals`].
	pub slopes: Option<Slopes>,
	/// Whether any triangle in this primitive touches an open boundary edge of
	/// its mesh, so paper knockout draws it double-sided with outward edge
	/// normals.
	pub has_open_edges: bool,
	/// Flat SAH-BVH built once at load time for fast local-space raycasting.
	pub bvh: crate::bvh::MeshBvh,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Mesh {
	pub primitives: Vec<Primitive>,
	pub target_names: Vec<String>,
	pub weights: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AssetNode {
	pub name: String,
	pub parent: Option<usize>,
	pub children: Vec<usize>,
	pub translation: Vec3,
	pub rotation: Quat,
	pub scale: Vec3,
	pub mesh: Option<usize>,
	pub skin: Option<usize>,
	pub weights: Option<Vec<f32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Skin {
	pub joints: Vec<usize>,
	pub inverse_bind: Vec<Mat4>,
	/// How far any vertex a joint moves lies from it, in the joint's space,
	/// so a posed skin's bounds follow from its joints alone.
	pub joint_radius: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChannelPath {
	Translation,
	Rotation,
	Scale,
	Weights,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Interpolation {
	Step,
	Linear,
	CubicSpline,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Channel {
	pub node: usize,
	pub path: ChannelPath,
	pub interpolation: Interpolation,
	pub times: Vec<f32>,
	/// `width` floats per key, or three times that for cubic splines (in
	/// tangent, value, out tangent).
	pub values: Vec<f32>,
	pub width: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Clip {
	pub name: String,
	pub duration: f32,
	pub channels: Vec<Channel>,
	/// In order of their start.
	pub labels: Vec<ClipLabel>,
}

/// A named stretch of a clip, stored in the file with it: a foot on the
/// ground, a hand on a rein, a sword that cuts.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct ClipLabel {
	/// What happens.
	pub name: String,
	/// The second it starts at.
	pub start: f32,
	/// The second it ends at.
	pub end: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AlphaMode {
	Opaque,
	Mask(f32),
	Blend,
}

/// How much light the shadow of a material with [`AlphaMode::Mask`] lets through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskShadow {
	/// All or none, as the cutoff says.
	AtCutoff,
	/// What its alpha leaves. A file asks for it with `extras.shadow_by_alpha`.
	ByAlpha,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub(crate) struct SamplerDesc {
	pub nearest: bool,
	pub repeat_u: u8,
	pub repeat_v: u8,
}

/// A texture slot: which decoded image, sampled how, and which UV set (`0` or `1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TextureRef {
	pub image: usize,
	pub sampler: SamplerDesc,
	pub tex_coord: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Material {
	pub name: String,
	pub base_color: [f32; 4],
	pub base_color_texture: Option<TextureRef>,
	pub metallic: f32,
	pub roughness: f32,
	pub metallic_roughness_texture: Option<TextureRef>,
	pub normal_texture: Option<TextureRef>,
	pub normal_scale: f32,
	pub occlusion_texture: Option<TextureRef>,
	pub occlusion_strength: f32,
	pub emissive: [f32; 3],
	pub emissive_texture: Option<TextureRef>,
	pub emissive_strength: f32,
	pub alpha: AlphaMode,
	pub mask_shadow: MaskShadow,
	pub double_sided: bool,
	pub unlit: bool,
	pub tidal: bool,
	// Extended glTF 2.0 PBR extensions:
	/// `KHR_materials_ior` (default `1.5`).
	pub ior: f32,
	/// `KHR_materials_specular` scalar factor (default `1.0`).
	pub specular_factor: f32,
	/// What scales that by its alpha. Its image is only decoded if another
	/// texture of the material shows it too: the shader has no slot for this
	/// one alone.
	pub specular_texture: Option<TextureRef>,
	/// `KHR_materials_specular` linear RGB color factor (default `[1.0; 3]`).
	pub specular_color: [f32; 3],
	/// `KHR_materials_clearcoat` strength in `[0, 1]`.
	pub clearcoat: f32,
	/// `KHR_materials_clearcoat` roughness in `[0, 1]`.
	pub clearcoat_roughness: f32,
	/// `KHR_materials_sheen` linear RGB color factor.
	pub sheen_color: [f32; 3],
	/// `KHR_materials_sheen` roughness in `[0, 1]`.
	pub sheen_roughness: f32,
	/// `KHR_materials_anisotropy` strength in `[-1, 1]`.
	pub anisotropy: f32,
	/// `KHR_materials_anisotropy` rotation angle in radians.
	pub anisotropy_rotation: f32,
	/// `KHR_materials_iridescence` strength in `[0, 1]`.
	pub iridescence: f32,
	/// `KHR_materials_iridescence` thin-film index of refraction (default `1.3`).
	pub iridescence_ior: f32,
	/// `KHR_materials_iridescence` thin-film thickness in nanometres (default `400.0`).
	pub iridescence_thickness: f32,
	/// `KHR_materials_transmission` factor in `[0, 1]`.
	pub transmission: f32,
	/// `KHR_materials_volume` thickness in metres.
	pub thickness: f32,
	/// `KHR_materials_volume` Beer-Lambert attenuation distance in metres.
	pub attenuation_distance: f32,
	/// `KHR_materials_volume` linear RGB attenuation tint.
	pub attenuation_color: [f32; 3],
	/// What comes through it from behind.
	pub thin: Option<Thin>,
	/// How light spreads under it.
	pub scatter: Option<Scatter>,
	/// The [`Ground`] it is part of. Its own textures then only stand in for
	/// what a GPU cannot read of that.
	pub ground: Option<usize>,
}

/// `KHR_materials_diffuse_transmission`: a sheet so thin that some of the
/// light it scatters leaves by the other side, such as a leaf.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Thin {
	/// How much of the scattered light goes through, in `[0, 1]`.
	pub share: f32,
	/// Its alpha multiplies `share`.
	pub share_texture: Option<TextureRef>,
	/// The colour of the light that comes through, as linear RGB.
	pub color: [f32; 3],
	pub color_texture: Option<TextureRef>,
}

/// `KHR_materials_scatter` in a `KHR_materials_volume`: a body that light gets
/// into, and leaves again close by, such as skin or wax.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Scatter {
	/// How much of the light goes in, and the colour of what comes out. Where the
	/// body is thin, some of it leaves by the other side.
	pub sheet: Thin,
	/// How far red, green, and blue light goes on average before it turns, in
	/// metres.
	pub path: [f32; 3],
	/// How far it is to the other side, in metres.
	pub thickness: f32,
	/// Its green channel multiplies `thickness`.
	pub thickness_texture: Option<TextureRef>,
}

impl Scatter {
	/// So thick, in metres, that no light comes through.
	pub const THICKEST: f32 = 1.0e3;

	/// `path` in metres, within what the shader can work with. Light that goes on
	/// for a metre is in glass.
	pub fn sane_path(path: f32) -> f32 {
		path.clamp(1.0e-7, 1.0)
	}

	/// The path of light through a volume that lets `color` through `distance`
	/// metres of it. `forward` is how much its light tends to keep its way, from
	/// -1 to 1: that takes it further.
	pub fn path(distance: f32, color: [f32; 3], forward: f32) -> [f32; 3] {
		color.map(|color| {
			let straight = distance / -color.clamp(1.0e-6, 1.0 - 1.0e-6).ln();
			Self::sane_path(straight / (1.0 - forward))
		})
	}
}

impl Material {
	/// Returns `true` when any extended PBR property differs from baseline metallic-roughness.
	#[must_use]
	pub fn has_extended_pbr(&self) -> bool {
		(self.ior - 1.5).abs() > 1.0e-4
			|| (self.specular_factor - 1.0).abs() > 1.0e-4
			|| self.specular_color != [1.0; 3]
			|| self.has_layers()
	}

	/// Whether there is more to its light than one surface that reflects: a
	/// clear coat, sheen, brushed or iridescent metal, or glass. Drawing it takes
	/// a larger shader, so it costs more.
	#[must_use]
	pub fn has_layers(&self) -> bool {
		self.clearcoat > 0.0
			|| self.sheen_color.iter().any(|&c| c > 0.0)
			|| self.anisotropy.abs() > 1.0e-4
			|| self.iridescence > 0.0
			|| self.transmission > 0.0
	}
}

impl Default for Material {
	fn default() -> Self {
		Self {
			name: String::new(),
			base_color: [1.0; 4],
			base_color_texture: None,
			metallic: 1.0,
			roughness: 1.0,
			metallic_roughness_texture: None,
			normal_texture: None,
			normal_scale: 1.0,
			occlusion_texture: None,
			occlusion_strength: 1.0,
			emissive: [0.0; 3],
			emissive_texture: None,
			emissive_strength: 1.0,
			alpha: AlphaMode::Opaque,
			mask_shadow: MaskShadow::AtCutoff,
			double_sided: false,
			unlit: false,
			tidal: false,
			ior: 1.5,
			specular_factor: 1.0,
			specular_texture: None,
			specular_color: [1.0; 3],
			clearcoat: 0.0,
			clearcoat_roughness: 0.0,
			sheen_color: [0.0; 3],
			sheen_roughness: 0.0,
			anisotropy: 0.0,
			anisotropy_rotation: 0.0,
			iridescence: 0.0,
			iridescence_ior: 1.3,
			iridescence_thickness: 400.0,
			transmission: 0.0,
			thickness: 0.0,
			attenuation_distance: f32::INFINITY,
			attenuation_color: [1.0; 3],
			scatter: None,
			thin: None,
			ground: None,
		}
	}
}

/// Ground: layers of earth that a mask over a whole place blends, wets, and
/// floods. `docs/agents/3d.md` says what each texture holds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Ground {
	/// Wetness, silt, wear, and the depth of standing water.
	pub mask: NamedImage,
	/// The layers' colours, with their heights as alpha. Each kind of texture
	/// has as many as there are layers, all of one size and format.
	pub colors: Vec<NamedImage>,
	pub normals: Vec<NamedImage>,
	/// Their occlusion and roughness.
	pub surfaces: Vec<NamedImage>,
	/// The X and Z of the mask's first corner in the model's space, in metres.
	/// Its columns run toward +X from there, and its rows toward −Z.
	pub corner: [f32; 2],
	/// How long the mask's side is in metres.
	pub side: f32,
	/// What the layers' bumps are scaled by.
	pub normal_scale: f32,
	/// How strongly it reflects when dry and when soaked, next to an ordinary
	/// surface.
	pub strength: [f32; 2],
	/// How rough it is at most when soaked.
	pub wet_roughness: f32,
	/// What it then multiplies its colour by.
	pub wet_color: [f32; 3],
}

impl Ground {
	/// From the world to where the mask lies, for a model at `root`. A model that
	/// is pressed flat has no way back, and its mask stays where the file put it.
	pub fn to_mask(root: Mat4) -> Mat4 {
		let back = root.inverse();

		if back.is_finite() {
			back
		} else {
			Mat4::IDENTITY
		}
	}
}

/// A decoded image: either standard RGBA8 pixels or a pre-compressed/mipmapped KTX2 container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Image {
	pub width: u32,
	pub height: u32,
	pub pixels: Vec<u8>,
	pub ktx2: Option<crate::ktx2::Ktx2Image>,
}

impl Image {
	/// An image of RGBA pixels, 8 bits a channel.
	pub fn from_pixels(width: u32, height: u32, pixels: Vec<u8>) -> Self {
		Self {
			width,
			height,
			pixels,
			ktx2: None,
		}
	}
}

/// The triangles of one node of a model that have one material. See
/// [`Asset::pieces`].
#[derive(Clone, Copy, Debug)]
pub struct Piece<'a> {
	asset: &'a Asset,
	node: &'a AssetNode,
	primitive: &'a Primitive,
	place: Mat4,
}

impl<'a> Piece<'a> {
	/// The name of its node.
	#[must_use]
	pub fn node(&self) -> &'a str {
		&self.node.name
	}

	/// The name of its material, which is empty when it has none.
	#[must_use]
	pub fn material(&self) -> &'a str {
		&self.asset.materials[self.primitive.material].name
	}

	/// The corners of each triangle, in the model's space.
	pub fn triangles(&self) -> impl ExactSizeIterator<Item = [Vec3; 3]> + use<'a> {
		let Self {
			asset,
			primitive,
			place,
			..
		} = *self;
		let arrays = asset.whole();
		let first = primitive.first_index as usize;
		let base = primitive.base_vertex as usize;

		(0..primitive.index_count as usize / 3).map(move |triangle| {
			[0, 1, 2].map(|corner| {
				let index = arrays.indices[first + triangle * 3 + corner] as usize;
				let vertex: &Vertex = &arrays.vertices[base + index];
				place.transform_point3(Vec3::from(vertex.position))
			})
		})
	}
}

/// A model loaded from a glTF file or built procedurally, decoded and ready to draw.
///
/// Load one with [`Asset::from_slice`] or build primitives with [`Asset::sphere`],
/// [`Asset::box_mesh`], [`Asset::plane`], [`Asset::cylinder`], [`Asset::capsule`],
/// or [`Asset::torus`]. It holds no GPU objects: a renderer uploads it once per
/// device, and every instance of it shares those buffers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Asset {
	pub(crate) nodes: Vec<AssetNode>,
	pub(crate) roots: Vec<usize>,
	pub(crate) meshes: Vec<Mesh>,
	pub(crate) materials: Vec<Material>,
	pub(crate) images: Vec<NamedImage>,
	pub(crate) grounds: Vec<Ground>,
	pub(crate) skins: Vec<Skin>,
	pub(crate) clips: Vec<Clip>,
	pub(crate) vertices: Vec<Vertex>,
	pub(crate) skin_vertices: Vec<SkinVertex>,
	/// Full 8-bone skinning influences (parallel to `skin_vertices`) for Modern GPU compute skinning.
	/// Empty unless some vertex follows more than four bones: see [`Asset::eight_bones`].
	pub(crate) skin_vertices_8: Vec<SkinVertex8>,
	/// One per vertex, in [`Asset::vertices`]' order. Empty if each is what its vertex
	/// alone says: see [`Asset::ink`].
	pub(crate) ink_vertices: Vec<InkVertex>,
	/// Optional per-vertex knockout normals for assets that contain open
	/// single-sided sheets; empty when every mesh in the asset is closed.
	pub(crate) knockout_vertices: Vec<InkVertex>,
	pub(crate) indices: Vec<u32>,
	/// How far each morph target moves each vertex, and then how it turns its normal.
	pub(crate) morphs: Targets<6>,
	pub(crate) names: HashMap<String, usize>,
	/// Per node, how long a unit of its mesh's space is in the rest pose, in
	/// the model's metres.
	pub(crate) units: Vec<f32>,
	/// Per node, IEEE CRC-32 of its name, for deterministic per-part line
	/// wobble seeds.
	pub(crate) seeds: Vec<u32>,
	/// Where the arrays of its meshes are, if it has none itself. Whoever reads
	/// [`Self::vertices`] and the others, or the tree of a primitive, goes by
	/// [`Self::whole`].
	pub(crate) elsewhere: Option<Arc<Elsewhere>>,
}

impl Asset {
	pub(crate) fn all_images(&self) -> impl Iterator<Item = &NamedImage> {
		self.images
			.iter()
			.chain(self.grounds.iter().flat_map(|ground| {
				std::iter::once(&ground.mask)
					.chain(&ground.colors)
					.chain(&ground.normals)
					.chain(&ground.surfaces)
			}))
	}

	pub(crate) fn all_images_mut(&mut self) -> impl Iterator<Item = &mut NamedImage> {
		self.images
			.iter_mut()
			.chain(self.grounds.iter_mut().flat_map(|ground| {
				std::iter::once(&mut ground.mask)
					.chain(&mut ground.colors)
					.chain(&mut ground.normals)
					.chain(&mut ground.surfaces)
			}))
	}

	/// The animation clips' names, in file order.
	pub fn clip_names(&self) -> impl Iterator<Item = &str> {
		self.clips.iter().map(|clip| clip.name.as_str())
	}

	/// The nodes' names, in file order. These are the parts a guest can show,
	/// hide, restyle, and attach to.
	pub fn node_names(&self) -> impl Iterator<Item = &str> {
		self.nodes.iter().map(|node| node.name.as_str())
	}

	/// Its triangles, as the model stands in its rest pose: one piece for each
	/// material of each node that has a mesh.
	pub fn pieces(&self) -> impl Iterator<Item = Piece<'_>> {
		let places = self.rest_places();
		let nodes = self.nodes.iter().zip(places);

		nodes.flat_map(move |(node, place)| {
			let mesh = node.mesh.map(|mesh| &self.meshes[mesh]);
			let primitives = mesh.into_iter().flat_map(|mesh| &mesh.primitives);

			primitives.map(move |primitive| Piece {
				asset: self,
				node,
				primitive,
				place,
			})
		})
	}

	/// The space of each node's mesh in the model's, in the rest pose. For a
	/// skinned one that is where its first bone puts it.
	pub(crate) fn rest_places(&self) -> Vec<Mat4> {
		let mut places = vec![Mat4::IDENTITY; self.nodes.len()];
		let roots = self.roots.iter().map(|root| (*root, Mat4::IDENTITY));
		let mut stack: Vec<(usize, Mat4)> = roots.collect();

		while let Some((index, parent)) = stack.pop() {
			let node = &self.nodes[index];
			let place =
				Mat4::from_scale_rotation_translation(node.scale, node.rotation, node.translation);
			places[index] = parent * place;
			stack.extend(node.children.iter().map(|child| (*child, places[index])));
		}

		let bind = |node: &AssetNode| {
			let skin = &self.skins[node.skin?];
			Some(places[*skin.joints.first()?] * *skin.inverse_bind.first()?)
		};
		let nodes = self.nodes.iter().zip(&places);

		nodes
			.map(|(node, place)| bind(node).unwrap_or(*place))
			.collect()
	}

	/// The morph targets' names across every mesh, each once.
	pub fn morph_target_names(&self) -> Vec<&str> {
		let mut names: Vec<&str> = self
			.meshes
			.iter()
			.flat_map(|mesh| mesh.target_names.iter().map(String::as_str))
			.collect();
		names.sort_unstable();
		names.dedup();
		names
	}

	/// How many vertices its meshes hold.
	pub fn vertex_count(&self) -> usize {
		self.sizes().vertices
	}

	/// How many triangles its meshes hold.
	pub fn triangle_count(&self) -> usize {
		self.sizes().indices / 3
	}

	/// How many meshes it has, and how many primitives they hold.
	pub fn mesh_count(&self) -> (usize, usize) {
		(
			self.meshes.len(),
			self.meshes.iter().map(|mesh| mesh.primitives.len()).sum(),
		)
	}

	/// How many skins it has.
	pub fn skin_count(&self) -> usize {
		self.skins.len()
	}

	/// Returns `true` if any skinned vertex uses secondary bone influences (`JOINTS_1`/`WEIGHTS_1`).
	#[must_use]
	pub fn has_eight_bone_skin(&self) -> bool {
		// They are only kept where there are any.
		self.sizes().skin_vertices_8 > 0
	}

	/// A clip's length in seconds.
	pub fn clip_duration(&self, name: &str) -> Option<f32> {
		self.clips
			.iter()
			.find(|clip| clip.name == name)
			.map(|clip| clip.duration)
	}

	/// What the ink line needs of each vertex. This model has to be a whole one.
	pub(crate) fn ink(&self) -> Cow<'_, [InkVertex]> {
		if self.ink_vertices.is_empty() {
			self.vertices.iter().map(InkVertex::of).collect()
		} else {
			Cow::Borrowed(&self.ink_vertices)
		}
	}

	/// All the bones that each skinned vertex follows. This model has to be a whole
	/// one.
	pub(crate) fn eight_bones(&self) -> Cow<'_, [SkinVertex8]> {
		if self.skin_vertices_8.is_empty() {
			self.skin_vertices.iter().map(SkinVertex8::from).collect()
		} else {
			Cow::Borrowed(&self.skin_vertices_8)
		}
	}

	/// Lets go of what it can do without, once it is all there.
	pub(crate) fn trim(&mut self) {
		let ink = self.ink_vertices.iter().zip(&self.vertices);

		if ink
			.into_iter()
			.all(|(ink, vertex)| *ink == InkVertex::of(vertex))
		{
			self.ink_vertices = Vec::new();
		}

		self.vertices.shrink_to_fit();
		self.skin_vertices.shrink_to_fit();
		self.skin_vertices_8.shrink_to_fit();
		self.ink_vertices.shrink_to_fit();
		self.knockout_vertices.shrink_to_fit();
		self.indices.shrink_to_fit();
		self.morphs.shrink();
	}

	/// Those of its primitives whose normals follow their surface.
	pub(crate) fn slopes(&self) -> impl Iterator<Item = &Slopes> {
		let primitives = self.meshes.iter().flat_map(|mesh| &mesh.primitives);
		primitives.filter_map(|primitive| primitive.slopes.as_ref())
	}

	/// The node with `name`, the first one when several share it.
	pub(crate) fn node_named(&self, name: &str) -> Option<usize> {
		self.names.get(name).copied()
	}
}
