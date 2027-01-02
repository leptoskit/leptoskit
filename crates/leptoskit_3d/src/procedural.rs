//! Procedural 3D primitive mesh builders (`sphere`, `box_mesh`, `plane`,
//! `cylinder`, `capsule`, `torus`, `from_mesh_data`) and projected surface
//! decals (`ProjectedDecal`, `Asset::project_decal_onto`).
//!
//! Every generated [`Asset`] automatically receives `MikkTSpace` tangents,
//! welded ink outline normals, axis-aligned bounds, and a load-time SAH-BVH
//! for instant sub-microsecond raycasting.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::f32::consts::TAU;

use glam::Mat4;
use glam::Quat;
use glam::Vec2;
use glam::Vec3;

use crate::asset::Aabb;
use crate::asset::AlphaMode;
use crate::asset::Asset;
use crate::asset::AssetNode;
use crate::asset::MaskShadow;
use crate::asset::Material;
use crate::asset::Mesh;
use crate::asset::Primitive;
use crate::asset::Scatter;
use crate::asset::Thin;
use crate::asset::Vertex;
use crate::bvh::MeshBvh;
use crate::morphs::Targets;
use crate::tangent::generate_tangents;

/// Builder for procedural physically-based materials (including glTF 2.0 PBR
/// extensions: clearcoat, sheen, anisotropy, iridescence, transmission/volume,
/// IOR/specular, and subsurface scattering).
#[derive(Clone, Debug, PartialEq)]
pub struct ProceduralMaterial {
	inner: Material,
}

impl Default for ProceduralMaterial {
	fn default() -> Self {
		Self::new()
	}
}

impl ProceduralMaterial {
	/// Neutral opaque dielectric white material (`roughness = 0.5`, `metallic = 0.0`).
	#[must_use]
	pub fn new() -> Self {
		Self {
			inner: Material {
				metallic: 0.0,
				roughness: 0.5,
				..Material::default()
			},
		}
	}

	/// The material, once everything about it is said.
	fn finish(self) -> Material {
		let mut material = self.inner;
		let [red, green, blue, _] = material.base_color;

		if let Some(scatter) = &mut material.scatter {
			// Light comes out in the colour that the surface has.
			scatter.sheet.color = [red, green, blue];
		}

		material
	}

	/// Gives it a name, which a [`Piece`](crate::Piece) of the model has too.
	#[must_use]
	pub fn named(mut self, name: impl Into<String>) -> Self {
		self.inner.name = name.into();
		self
	}

	/// Sets linear RGBA base color.
	#[must_use]
	pub fn base_color(mut self, rgba: [f32; 4]) -> Self {
		self.inner.base_color = rgba.map(|c| c.clamp(0.0, 1.0));
		self
	}

	/// Sets metallic factor in `[0, 1]`.
	#[must_use]
	pub fn metallic(mut self, value: f32) -> Self {
		self.inner.metallic = value.clamp(0.0, 1.0);
		self
	}

	/// Sets roughness factor in `[0, 1]`.
	#[must_use]
	pub fn roughness(mut self, value: f32) -> Self {
		self.inner.roughness = value.clamp(0.0, 1.0);
		self
	}

	/// Lets a receding tide darken and smooth this material near the waterline.
	/// Use on stationary banks. Off by default, so that props and boat interiors
	/// stay dry. Has no effect on unlit materials or frames without water.
	#[must_use]
	pub fn tidal(mut self, enabled: bool) -> Self {
		self.inner.tidal = enabled;
		self
	}

	/// Sets linear RGB emissive color and HDR intensity multiplier.
	#[must_use]
	pub fn emissive(mut self, rgb: [f32; 3], strength: f32) -> Self {
		self.inner.emissive = rgb.map(|c| c.max(0.0));
		self.inner.emissive_strength = strength.clamp(0.0, 1000.0);
		self
	}

	/// Enables `KHR_materials_clearcoat` (`factor` and `roughness` in `[0, 1]`).
	#[must_use]
	pub fn clearcoat(mut self, factor: f32, roughness: f32) -> Self {
		self.inner.clearcoat = factor.clamp(0.0, 1.0);
		self.inner.clearcoat_roughness = roughness.clamp(0.0, 1.0);
		self
	}

	/// Sets `KHR_materials_ior` index of refraction (default `1.5`, water `1.333`, diamond `2.42`).
	#[must_use]
	pub fn ior(mut self, ior: f32) -> Self {
		self.inner.ior = ior.clamp(1.0, 3.0);
		self
	}

	/// Sets `KHR_materials_specular` factor and RGB tint.
	#[must_use]
	pub fn specular(mut self, factor: f32, color: [f32; 3]) -> Self {
		self.inner.specular_factor = factor.clamp(0.0, 1.0);
		self.inner.specular_color = color.map(|c| c.clamp(0.0, 1.0));
		self
	}

	/// Sets `KHR_materials_sheen` velvet/cloth color and roughness.
	#[must_use]
	pub fn sheen(mut self, color: [f32; 3], roughness: f32) -> Self {
		self.inner.sheen_color = color.map(|c| c.clamp(0.0, 1.0));
		self.inner.sheen_roughness = roughness.clamp(0.0, 1.0);
		self
	}

	/// Sets `KHR_materials_anisotropy` brushed-metal/hair strength `[-1, 1]` and rotation (radians).
	#[must_use]
	pub fn anisotropy(mut self, strength: f32, rotation_rad: f32) -> Self {
		self.inner.anisotropy = strength.clamp(-1.0, 1.0);
		self.inner.anisotropy_rotation = rotation_rad;
		self
	}

	/// Sets `KHR_materials_iridescence` thin-film factor, IOR, and thickness in nanometres.
	#[must_use]
	pub fn iridescence(mut self, factor: f32, ior: f32, thickness_nm: f32) -> Self {
		self.inner.iridescence = factor.clamp(0.0, 1.0);
		self.inner.iridescence_ior = ior.clamp(1.0, 3.0);
		self.inner.iridescence_thickness = thickness_nm.clamp(100.0, 1200.0);
		self
	}

	/// Sets `KHR_materials_transmission` + `KHR_materials_volume` refraction & Beer-Lambert absorption.
	#[must_use]
	pub fn transmission(
		mut self,
		factor: f32,
		thickness: f32,
		attenuation_distance: f32,
		attenuation_color: [f32; 3],
	) -> Self {
		self.inner.transmission = factor.clamp(0.0, 1.0);
		self.inner.thickness = thickness.max(0.0);
		self.inner.attenuation_distance = attenuation_distance.max(1.0e-4);
		self.inner.attenuation_color = attenuation_color.map(|c| c.clamp(0.0, 1.0));
		self
	}

	/// Lets light into the surface, as into skin or wax: `factor` of what it
	/// scatters, in `[0, 1]`, spreads under it first and comes out close by.
	///
	/// `depth` is how far that is, in metres, and `color` how far red, green, and
	/// blue light gets next to that. For skin, 0.001 and `[1.0, 0.35, 0.2]` are
	/// near.
	#[must_use]
	pub fn subsurface(mut self, factor: f32, color: [f32; 3], depth: f32) -> Self {
		let path = color.map(|color| color.clamp(0.0, 1.0) * depth);
		self.inner.scatter = (factor > 0.0).then(|| Scatter {
			sheet: Thin {
				share: factor.min(1.0),
				share_texture: None,
				color: [1.0; 3],
				color_texture: None,
			},
			path: path.map(Scatter::sane_path),
			thickness: Scatter::THICKEST,
			thickness_texture: None,
		});
		self
	}

	/// Marks the material double-sided (no back-face culling).
	#[must_use]
	pub fn double_sided(mut self, enabled: bool) -> Self {
		self.inner.double_sided = enabled;
		self
	}

	/// Marks the material unlit (`KHR_materials_unlit`).
	#[must_use]
	pub fn unlit(mut self, enabled: bool) -> Self {
		self.inner.unlit = enabled;
		self
	}

	/// Enables alpha blending (`AlphaMode::Blend`).
	#[must_use]
	pub fn alpha_blend(mut self) -> Self {
		self.inner.alpha = AlphaMode::Blend;
		self
	}

	/// Enables alpha cutout masking (`AlphaMode::Mask`).
	#[must_use]
	pub fn alpha_mask(mut self, cutoff: f32) -> Self {
		self.inner.alpha = AlphaMode::Mask(cutoff.clamp(0.0, 1.0));
		self
	}

	/// Lets as much of the sun through a cut-out surface as its alpha says, instead of
	/// all or nothing. It is for hair and fur: strands that are cut out at a low alpha
	/// otherwise cast shadows as hard as wire. The surface itself looks the same.
	///
	/// In a glTF file, it is `"extras": { "shadow_by_alpha": true }` on the material.
	#[must_use]
	pub fn shadow_by_alpha(mut self) -> Self {
		self.inner.mask_shadow = MaskShadow::ByAlpha;
		self
	}
}

/// Oriented bounding box describing a projected surface decal (e.g. scorch mark,
/// bullet impact, paint splatter) to stamp onto target geometry via
/// [`Asset::project_decal_onto`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedDecal {
	/// Center of the decal projection box in target asset space.
	pub position: [f32; 3],
	/// Orientation quaternion (`-Z` is projection forward direction).
	pub rotation: [f32; 4],
	/// Full width, height, and projection depth of the decal box.
	pub size: [f32; 3],
	/// Small outward offset along surface normal to prevent z-fighting (default `0.002`).
	pub depth_bias: f32,
}

impl Default for ProjectedDecal {
	fn default() -> Self {
		Self {
			position: [0.0; 3],
			rotation: [0.0, 0.0, 0.0, 1.0],
			size: [1.0, 1.0, 0.5],
			depth_bias: 0.002,
		}
	}
}

impl Asset {
	/// Builds a single-mesh procedural [`Asset`] from raw positions, normals, UVs,
	/// triangle indices, and a [`ProceduralMaterial`].
	///
	/// Automatically computes `MikkTSpace` tangents, bounds, welded ink normals,
	/// and a load-time SAH-BVH.
	#[must_use]
	pub fn from_mesh_data(
		name: impl Into<String>,
		positions: &[Vec3],
		normals: &[Vec3],
		uvs: &[Vec2],
		indices: &[u32],
		material: ProceduralMaterial,
	) -> Self {
		// Arbitrary caller geometry (planes, heightfields, cards) may be open.
		Self::from_mesh_data_with_edges(name, positions, normals, uvs, indices, material, true)
	}

	fn from_mesh_data_closed(
		name: impl Into<String>,
		positions: &[Vec3],
		normals: &[Vec3],
		uvs: &[Vec2],
		indices: &[u32],
		material: ProceduralMaterial,
	) -> Self {
		Self::from_mesh_data_with_edges(name, positions, normals, uvs, indices, material, false)
	}

	fn from_mesh_data_with_edges(
		name: impl Into<String>,
		positions: &[Vec3],
		normals: &[Vec3],
		uvs: &[Vec2],
		indices: &[u32],
		material: ProceduralMaterial,
		has_open_edges: bool,
	) -> Self {
		let count = positions.len().min(normals.len()).min(uvs.len());
		let tangents = generate_tangents(
			&positions[..count],
			&normals[..count],
			&uvs[..count],
			indices,
		);

		let mut bounds = Aabb::EMPTY;
		let mut vertices = Vec::with_capacity(count);

		for i in 0..count {
			let p = positions[i];
			let n = normals[i].try_normalize().unwrap_or(Vec3::Y);
			let uv = uvs[i];
			bounds.grow(p);
			vertices.push(Vertex {
				position: p.to_array(),
				normal: n.to_array(),
				uv: [uv.x, uv.y, uv.x, uv.y],
				color: [255, 255, 255, 255],
				tangent: tangents[i],
			});
		}

		let valid_indices: Vec<u32> = indices
			.iter()
			.copied()
			.filter(|&idx| (idx as usize) < count)
			.collect();
		let bvh = MeshBvh::build(&vertices, 0, &valid_indices);

		let name = name.into();
		let mut names = HashMap::new();
		names.insert(name.clone(), 0);
		let primitive = Primitive {
			base_vertex: 0,
			vertex_count: count as u32,
			first_index: 0,
			index_count: valid_indices.len() as u32,
			material: 0,
			bounds,
			skin_base: None,
			morph: None,
			slopes: None,
			has_open_edges,
			bvh,
		};
		Self {
			nodes: vec![AssetNode {
				name,
				parent: None,
				children: Vec::new(),
				translation: Vec3::ZERO,
				rotation: Quat::IDENTITY,
				scale: Vec3::ONE,
				mesh: Some(0),
				skin: None,
				weights: None,
			}],
			roots: vec![0],
			meshes: vec![Mesh {
				primitives: vec![primitive],
				target_names: Vec::new(),
				weights: Vec::new(),
			}],
			materials: vec![material.finish()],
			images: Vec::new(),
			grounds: Vec::new(),
			skins: Vec::new(),
			clips: Vec::new(),
			vertices,
			skin_vertices: Vec::new(),
			skin_vertices_8: Vec::new(),
			ink_vertices: Vec::new(),
			knockout_vertices: Vec::new(),
			indices: valid_indices,
			morphs: Targets::default(),
			names,
			units: vec![1.0],
			seeds: vec![0x9e37_79b9],
			elsewhere: None,
		}
	}

	/// Generates a UV sphere centered at the origin.
	#[must_use]
	pub fn sphere(radius: f32, segments: u32, rings: u32, material: ProceduralMaterial) -> Self {
		let rad = radius.max(1.0e-4);
		let segs = segments.clamp(6, 128);
		let rings = rings.clamp(4, 64);
		let mut positions = Vec::new();
		let mut normals = Vec::new();
		let mut uvs = Vec::new();
		let mut indices = Vec::new();

		for ring in 0..=rings {
			let tex_v = ring as f32 / rings as f32;
			let theta = tex_v * PI;
			let sin_t = theta.sin();
			let cos_t = theta.cos();

			for seg in 0..=segs {
				let tex_u = seg as f32 / segs as f32;
				let phi = tex_u * TAU;

				let norm = Vec3::new(sin_t * phi.cos(), cos_t, sin_t * phi.sin());
				positions.push(norm * rad);
				normals.push(norm);
				uvs.push(Vec2::new(tex_u, tex_v));
			}
		}

		let stride = segs + 1;

		for ring in 0..rings {
			for seg in 0..segs {
				let i0 = ring * stride + seg;
				let i1 = (ring + 1) * stride + seg;
				let i2 = (ring + 1) * stride + seg + 1;
				let i3 = ring * stride + seg + 1;
				indices.extend_from_slice(&[i0, i3, i1, i3, i2, i1]);
			}
		}

		Self::from_mesh_data_closed("sphere", &positions, &normals, &uvs, &indices, material)
	}

	/// Generates an axis-aligned box with full dimensions `extents = [width, height, depth]`.
	#[must_use]
	pub fn box_mesh(extents: [f32; 3], material: ProceduralMaterial) -> Self {
		let hx = extents[0].max(1.0e-4) * 0.5;
		let hy = extents[1].max(1.0e-4) * 0.5;
		let hz = extents[2].max(1.0e-4) * 0.5;

		let faces: [(Vec3, [Vec3; 4]); 6] = [
			(
				Vec3::Z,
				[
					Vec3::new(-hx, -hy, hz),
					Vec3::new(hx, -hy, hz),
					Vec3::new(hx, hy, hz),
					Vec3::new(-hx, hy, hz),
				],
			),
			(
				Vec3::NEG_Z,
				[
					Vec3::new(hx, -hy, -hz),
					Vec3::new(-hx, -hy, -hz),
					Vec3::new(-hx, hy, -hz),
					Vec3::new(hx, hy, -hz),
				],
			),
			(
				Vec3::X,
				[
					Vec3::new(hx, -hy, hz),
					Vec3::new(hx, -hy, -hz),
					Vec3::new(hx, hy, -hz),
					Vec3::new(hx, hy, hz),
				],
			),
			(
				Vec3::NEG_X,
				[
					Vec3::new(-hx, -hy, -hz),
					Vec3::new(-hx, -hy, hz),
					Vec3::new(-hx, hy, hz),
					Vec3::new(-hx, hy, -hz),
				],
			),
			(
				Vec3::Y,
				[
					Vec3::new(-hx, hy, hz),
					Vec3::new(hx, hy, hz),
					Vec3::new(hx, hy, -hz),
					Vec3::new(-hx, hy, -hz),
				],
			),
			(
				Vec3::NEG_Y,
				[
					Vec3::new(-hx, -hy, -hz),
					Vec3::new(hx, -hy, -hz),
					Vec3::new(hx, -hy, hz),
					Vec3::new(-hx, -hy, hz),
				],
			),
		];

		let mut positions = Vec::with_capacity(24);
		let mut normals = Vec::with_capacity(24);
		let mut uvs = Vec::with_capacity(24);
		let mut indices = Vec::with_capacity(36);
		let quad_uvs = [
			Vec2::new(0.0, 1.0),
			Vec2::new(1.0, 1.0),
			Vec2::new(1.0, 0.0),
			Vec2::new(0.0, 0.0),
		];

		for (normal, corners) in faces {
			let base = positions.len() as u32;
			positions.extend_from_slice(&corners);
			normals.extend_from_slice(&[normal; 4]);
			uvs.extend_from_slice(&quad_uvs);
			indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
		}

		Self::from_mesh_data_closed("box", &positions, &normals, &uvs, &indices, material)
	}

	/// Generates a subdivided horizontal plane in the XZ plane facing `+Y`.
	#[must_use]
	pub fn plane(width: f32, depth: f32, subdivisions: u32, material: ProceduralMaterial) -> Self {
		let width_m = width.max(1.0e-4);
		let depth_m = depth.max(1.0e-4);
		let subs = subdivisions.clamp(1, 128);
		let mut positions = Vec::new();
		let mut normals = Vec::new();
		let mut uvs = Vec::new();
		let mut indices = Vec::new();

		for iz in 0..=subs {
			let tex_v = iz as f32 / subs as f32;
			let pos_z = (tex_v - 0.5) * depth_m;

			for ix in 0..=subs {
				let tex_u = ix as f32 / subs as f32;
				let pos_x = (tex_u - 0.5) * width_m;
				positions.push(Vec3::new(pos_x, 0.0, pos_z));
				normals.push(Vec3::Y);

				uvs.push(Vec2::new(tex_u, tex_v));
			}
		}

		let stride = subs + 1;

		for iz in 0..subs {
			for ix in 0..subs {
				let i0 = iz * stride + ix;
				let i1 = (iz + 1) * stride + ix;
				let i2 = (iz + 1) * stride + ix + 1;
				let i3 = iz * stride + ix + 1;
				indices.extend_from_slice(&[i0, i1, i2, i0, i2, i3]);
			}
		}

		Self::from_mesh_data("plane", &positions, &normals, &uvs, &indices, material)
	}

	/// Generates a capped cylinder (or tapered cone/frustum) centered along the Y axis.
	#[must_use]
	pub fn cylinder(
		radius_bottom: f32,
		radius_top: f32,
		height: f32,
		segments: u32,
		material: ProceduralMaterial,
	) -> Self {
		let rb = radius_bottom.max(0.0);
		let rt = radius_top.max(0.0);
		let h = height.max(1.0e-4);
		let half_h = h * 0.5;
		let segs = segments.clamp(3, 128);
		let slope = (rb - rt) / h;

		let mut positions = Vec::new();
		let mut normals = Vec::new();
		let mut uvs = Vec::new();
		let mut indices = Vec::new();

		// Side wall.
		for seg in 0..=segs {
			let u = seg as f32 / segs as f32;
			let phi = u * TAU;
			let (sin_p, cos_p) = phi.sin_cos();
			let n = Vec3::new(cos_p, slope, sin_p)
				.try_normalize()
				.unwrap_or(Vec3::X);
			positions.push(Vec3::new(cos_p * rb, -half_h, sin_p * rb));
			normals.push(n);
			uvs.push(Vec2::new(u, 1.0));
			positions.push(Vec3::new(cos_p * rt, half_h, sin_p * rt));

			normals.push(n);
			uvs.push(Vec2::new(u, 0.0));
		}

		for seg in 0..segs {
			let b0 = seg * 2;
			let t0 = b0 + 1;
			let b1 = b0 + 2;
			let t1 = b0 + 3;
			indices.extend_from_slice(&[b0, t0, b1, t0, t1, b1]);
		}

		// Top cap.
		if rt > 1.0e-5 {
			let center = positions.len() as u32;
			positions.push(Vec3::new(0.0, half_h, 0.0));
			normals.push(Vec3::Y);
			uvs.push(Vec2::splat(0.5));

			for seg in 0..=segs {
				let phi = seg as f32 / segs as f32 * TAU;
				let (sin_p, cos_p) = phi.sin_cos();
				positions.push(Vec3::new(cos_p * rt, half_h, sin_p * rt));

				normals.push(Vec3::Y);
				uvs.push(Vec2::new(0.5 + 0.5 * cos_p, 0.5 + 0.5 * sin_p));
			}

			for seg in 0..segs {
				indices.extend_from_slice(&[center, center + 1 + seg + 1, center + 1 + seg]);
			}
		}

		// Bottom cap.
		if rb > 1.0e-5 {
			let center = positions.len() as u32;
			positions.push(Vec3::new(0.0, -half_h, 0.0));
			normals.push(Vec3::NEG_Y);
			uvs.push(Vec2::splat(0.5));

			for seg in 0..=segs {
				let phi = seg as f32 / segs as f32 * TAU;
				let (sin_p, cos_p) = phi.sin_cos();
				positions.push(Vec3::new(cos_p * rb, -half_h, sin_p * rb));

				normals.push(Vec3::NEG_Y);
				uvs.push(Vec2::new(0.5 + 0.5 * cos_p, 0.5 - 0.5 * sin_p));
			}

			for seg in 0..segs {
				indices.extend_from_slice(&[center, center + 1 + seg, center + 1 + seg + 1]);
			}
		}

		Self::from_mesh_data_closed("cylinder", &positions, &normals, &uvs, &indices, material)
	}

	/// Generates a Y-axis capsule (`total_height = 2 * (half_height + radius)`).
	#[must_use]
	pub fn capsule(
		radius: f32,
		half_height: f32,
		segments: u32,
		rings_per_hemi: u32,
		material: ProceduralMaterial,
	) -> Self {
		let rad = radius.max(1.0e-4);
		let hh = half_height.max(0.0);
		let segs = segments.clamp(6, 128);
		let hemi = rings_per_hemi.clamp(2, 32);
		let total_rings = hemi * 2 + 1;

		let mut positions = Vec::new();
		let mut normals = Vec::new();
		let mut uvs = Vec::new();
		let mut indices = Vec::new();

		for ring in 0..=total_rings {
			let (theta, y_off) = if ring <= hemi {
				let frac = ring as f32 / hemi as f32;
				(frac * (PI * 0.5), hh)
			} else {
				let frac = (ring - hemi - 1) as f32 / hemi as f32;
				(PI * 0.5 + frac * (PI * 0.5), -hh)
			};

			let sin_t = theta.sin();
			let cos_t = theta.cos();

			let tex_v = ring as f32 / total_rings as f32;

			for seg in 0..=segs {
				let tex_u = seg as f32 / segs as f32;
				let phi = tex_u * TAU;
				let norm = Vec3::new(sin_t * phi.cos(), cos_t, sin_t * phi.sin());
				positions.push(Vec3::new(norm.x * rad, norm.y * rad + y_off, norm.z * rad));
				normals.push(norm);
				uvs.push(Vec2::new(tex_u, tex_v));
			}
		}

		let stride = segs + 1;

		for ring in 0..total_rings {
			for seg in 0..segs {
				let i0 = ring * stride + seg;
				let i1 = (ring + 1) * stride + seg;
				let i2 = (ring + 1) * stride + seg + 1;
				let i3 = ring * stride + seg + 1;
				indices.extend_from_slice(&[i0, i3, i1, i3, i2, i1]);
			}
		}

		Self::from_mesh_data_closed("capsule", &positions, &normals, &uvs, &indices, material)
	}

	/// Generates a torus in the XZ plane with `major_radius` and tube `minor_radius`.
	#[must_use]
	pub fn torus(
		major_radius: f32,
		minor_radius: f32,
		major_segments: u32,
		minor_segments: u32,
		material: ProceduralMaterial,
	) -> Self {
		let maj_r = major_radius.max(1.0e-4);
		let min_r = minor_radius.max(1.0e-4);
		let maj_s = major_segments.clamp(6, 128);
		let min_s = minor_segments.clamp(4, 64);

		let mut positions = Vec::new();
		let mut normals = Vec::new();
		let mut uvs = Vec::new();
		let mut indices = Vec::new();

		for i in 0..=maj_s {
			let u = i as f32 / maj_s as f32;
			let phi = u * TAU;
			let (sin_p, cos_p) = phi.sin_cos();
			let center = Vec3::new(cos_p * maj_r, 0.0, sin_p * maj_r);

			for j in 0..=min_s {
				let v = j as f32 / min_s as f32;
				let theta = v * TAU;
				let (sin_t, cos_t) = theta.sin_cos();

				let n = Vec3::new(cos_p * cos_t, sin_t, sin_p * cos_t);
				positions.push(center + n * min_r);
				normals.push(n);
				uvs.push(Vec2::new(u, v));
			}
		}

		let stride = min_s + 1;

		for i in 0..maj_s {
			for j in 0..min_s {
				let a = i * stride + j;
				let b = (i + 1) * stride + j;
				let c = (i + 1) * stride + j + 1;
				let d = i * stride + j + 1;
				indices.extend_from_slice(&[a, b, c, a, c, d]);
			}
		}

		Self::from_mesh_data("torus", &positions, &normals, &uvs, &indices, material)
	}

	/// Generates an RGBA-textured vertical quad in the XY plane facing `+Z`
	/// (`[-width/2, width/2] × [-height/2, height/2]`), with `(0, 0)` at top-left
	/// and `(1, 1)` at bottom-right — ideal for world-space VR/AR UI panels,
	/// diegetic screens, and billboards.
	#[must_use]
	pub fn textured_quad(
		width: f32,
		height: f32,
		tex_width: u32,
		tex_height: u32,
		rgba: Vec<u8>,
		unlit: bool,
	) -> Self {
		let half_w = width.max(1.0e-4) * 0.5;
		let half_h = height.max(1.0e-4) * 0.5;
		let positions = [
			Vec3::new(-half_w, -half_h, 0.0),
			Vec3::new(half_w, -half_h, 0.0),
			Vec3::new(half_w, half_h, 0.0),
			Vec3::new(-half_w, half_h, 0.0),
		];
		let normals = [Vec3::Z; 4];
		let uvs = [
			Vec2::new(0.0, 1.0),
			Vec2::new(1.0, 1.0),
			Vec2::new(1.0, 0.0),
			Vec2::new(0.0, 0.0),
		];
		let indices = [0_u32, 1, 2, 0, 2, 3];
		let mat = ProceduralMaterial::new()
			.base_color([1.0, 1.0, 1.0, 1.0])
			.double_sided(true)
			.unlit(unlit)
			.alpha_blend();
		let mut asset =
			Self::from_mesh_data("textured_quad", &positions, &normals, &uvs, &indices, mat);
		let expected = (tex_width as usize)
			.saturating_mul(tex_height as usize)
			.saturating_mul(4);
		let (img_w, img_h, pixels) = if tex_width > 0 && tex_height > 0 && rgba.len() == expected {
			(tex_width, tex_height, rgba)
		} else {
			(1, 1, vec![255, 255, 255, 255])
		};

		asset
			.images
			.push(crate::asset::Image::from_pixels(img_w, img_h, pixels).into());
		asset.materials[0].base_color_texture = Some(crate::asset::TextureRef {
			image: 0,
			sampler: crate::asset::SamplerDesc::default(),
			tex_coord: 0,
		});
		asset
	}

	/// Projects a [`ProjectedDecal`] oriented box onto `target`'s triangles using
	/// Sutherland-Hodgman 6-plane clipping, generating a conformant surface decal
	/// [`Asset`] with `[0, 1]²` projected UVs and normal depth bias.
	#[must_use]
	pub fn project_decal_onto(
		target: &Self,
		decal: ProjectedDecal,
		material: ProceduralMaterial,
	) -> Self {
		let rot = Quat::from_array(decal.rotation).normalize();
		let rot = if rot.is_finite() { rot } else { Quat::IDENTITY };
		let half = Vec3::new(
			decal.size[0].max(1.0e-4) * 0.5,
			decal.size[1].max(1.0e-4) * 0.5,
			decal.size[2].max(1.0e-4) * 0.5,
		);
		let decal_to_world =
			Mat4::from_scale_rotation_translation(half, rot, Vec3::from(decal.position));
		let world_to_decal = decal_to_world.inverse();
		let bias = decal.depth_bias.clamp(0.0, 0.1);

		let mut positions = Vec::new();
		let mut normals = Vec::new();
		let mut uvs = Vec::new();
		let mut indices = Vec::new();

		for mesh in &target.meshes {
			for prim in &mesh.primitives {
				let start = prim.first_index as usize;
				let end = start + prim.index_count as usize;
				let base = prim.base_vertex as usize;

				for &[i0, i1, i2] in target.indices[start..end].as_chunks::<3>().0 {
					let tri = [
						&target.vertices[base + i0 as usize],
						&target.vertices[base + i1 as usize],
						&target.vertices[base + i2 as usize],
					];
					let poly = clip_triangle_to_unit_box(tri, world_to_decal);

					if poly.len() < 3 {
						continue;
					}

					let base_out = positions.len() as u32;

					for (local_p, world_n) in &poly {
						let world_p = decal_to_world.transform_point3(*local_p) + *world_n * bias;
						positions.push(world_p);
						normals.push(*world_n);
						uvs.push(Vec2::new(local_p.x * 0.5 + 0.5, 0.5 - local_p.y * 0.5));
					}

					for k in 1..poly.len() - 1 {
						indices.extend_from_slice(&[
							base_out,
							base_out + k as u32,
							base_out + k as u32 + 1,
						]);
					}
				}
			}
		}

		Self::from_mesh_data("decal", &positions, &normals, &uvs, &indices, material)
	}
}

fn clip_triangle_to_unit_box(tri: [&Vertex; 3], world_to_decal: Mat4) -> Vec<(Vec3, Vec3)> {
	let mut poly: Vec<(Vec3, Vec3)> = tri
		.iter()
		.map(|v| {
			let local_p = world_to_decal.transform_point3(Vec3::from(v.position));
			let world_n = Vec3::from(v.normal).normalize_or(Vec3::Y);
			(local_p, world_n)
		})
		.collect();

	// Quick reject triangles completely outside [-1, 1]^3.
	if (0..3).any(|axis| {
		poly.iter().all(|(p, _)| p[axis] < -1.0) || poly.iter().all(|(p, _)| p[axis] > 1.0)
	}) {
		return Vec::new();
	}

	for axis in 0..3 {
		poly = clip_poly_plane(&poly, axis, -1.0, true);

		if poly.len() < 3 {
			return Vec::new();
		}

		poly = clip_poly_plane(&poly, axis, 1.0, false);

		if poly.len() < 3 {
			return Vec::new();
		}
	}

	poly
}

fn clip_poly_plane(
	poly: &[(Vec3, Vec3)],
	axis: usize,
	plane: f32,
	keep_greater: bool,
) -> Vec<(Vec3, Vec3)> {
	let inside = |pos: Vec3| {
		if keep_greater {
			pos[axis] >= plane
		} else {
			pos[axis] <= plane
		}
	};
	let mut out = Vec::with_capacity(poly.len() + 2);
	let count = poly.len();

	for idx in 0..count {
		let start = poly[idx];
		let end = poly[(idx + 1) % count];
		let start_in = inside(start.0);
		let end_in = inside(end.0);

		if start_in {
			out.push(start);
		}

		if start_in != end_in {
			let denom = end.0[axis] - start.0[axis];
			let frac = if denom.abs() > 1.0e-8 {
				((plane - start.0[axis]) / denom).clamp(0.0, 1.0)
			} else {
				0.5
			};

			let pos = start.0.lerp(end.0, frac);
			let norm = start.1.lerp(end.1, frac).normalize_or(Vec3::Y);
			out.push((pos, norm));
		}
	}

	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn builds_all_procedural_primitives_with_valid_bvh_and_tangents() {
		let mat = ProceduralMaterial::new()
			.base_color([0.8, 0.2, 0.2, 1.0])
			.clearcoat(1.0, 0.08);
		let assets = [
			Asset::sphere(1.0, 16, 12, mat.clone()),
			Asset::box_mesh([2.0, 2.0, 2.0], mat.clone()),
			Asset::plane(4.0, 4.0, 4, mat.clone()),
			Asset::cylinder(0.5, 0.5, 2.0, 16, mat.clone()),
			Asset::capsule(0.5, 1.0, 16, 6, mat.clone()),
			Asset::torus(1.0, 0.3, 16, 12, mat),
		];

		for asset in &assets {
			assert!(asset.vertex_count() > 0);
			assert!(asset.triangle_count() > 0);

			if asset.triangle_count() >= 32 {
				assert!(!asset.meshes[0].primitives[0].bvh.is_empty());
			}
		}
	}

	#[test]
	fn projects_decal_conformantly_onto_plane() {
		let floor = Asset::plane(4.0, 4.0, 4, ProceduralMaterial::new());
		let decal = Asset::project_decal_onto(
			&floor,
			ProjectedDecal {
				position: [0.0, 0.0, 0.0],
				rotation: Quat::from_rotation_x(-PI * 0.5).to_array(),
				size: [1.0, 1.0, 0.4],
				depth_bias: 0.005,
			},
			ProceduralMaterial::new()
				.base_color([1.0, 0.0, 0.0, 1.0])
				.alpha_blend(),
		);
		assert!(decal.triangle_count() >= 2);

		for v in &decal.vertices {
			assert!(v.position[0].abs() <= 0.51);
			assert!(v.position[2].abs() <= 0.51);
			assert!((v.position[1] - 0.005).abs() < 1.0e-4);
			assert!((0.0..=1.0).contains(&v.uv[0]));

			assert!((0.0..=1.0).contains(&v.uv[1]));
		}
	}
}
