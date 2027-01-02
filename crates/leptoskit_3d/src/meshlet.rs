//! Nanite-style meshlet cluster builder, hierarchical DAG LOD levels, and
//! 2-phase GPU compute frustum + backface-cone + Hi-Z occlusion culling
//! emitting `DrawIndexedIndirectArgs` (`multi_draw_indirect`).

use bytemuck::Pod;
use bytemuck::Zeroable;
use glam::Mat4;
use glam::Vec3;
use glam::Vec4;

/// Maximum unique vertices per meshlet cluster (UE5 Nanite / mesh-shader standard).
pub const MESHLET_MAX_VERTICES: usize = 64;
/// Maximum triangles per meshlet cluster (`<= 124` keeps local index tables compact).
pub const MESHLET_MAX_TRIANGLES: usize = 124;

/// Raw WGSL source for the GPU meshlet culling & Hi-Z pyramid shader (validated
/// across SPIR-V, MSL, and HLSL in `src/shader/tests.rs`).
#[must_use]
pub const fn cull_hiz_shader_source() -> &'static str {
	include_str!("cull_hiz.wgsl")
}

/// GPU-aligned meshlet descriptor consumed directly by `cull_hiz.wgsl` (80 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct GpuMeshlet {
	/// `[first_index, index_count, base_vertex, lod_level]`.
	pub draw_info: [u32; 4],
	/// Bounding sphere `[center.x, center.y, center.z, radius]`.
	pub bounds: [f32; 4],
	/// Backface normal cone `[apex.x, apex.y, apex.z, cutoff]` (`cutoff >= 1.0` disables cone cull).
	pub cone_apex_cutoff: [f32; 4],
	/// `[cone_axis.x, cone_axis.y, cone_axis.z, self_error]`.
	pub cone_axis_error: [f32; 4],
	/// `[parent_error, 0, 0, 0]`.
	pub lod_meta: [f32; 4],
}

/// Standard WebGPU `DrawIndexedIndirectArgs` layout (20 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct DrawIndexedIndirectArgs {
	/// Triangle indices to draw (`3 * triangle_count`).
	pub index_count: u32,
	/// Number of instances (`1`).
	pub instance_count: u32,
	/// Starting index offset in the index buffer.
	pub first_index: u32,
	/// Base vertex added to each index.
	pub base_vertex: i32,
	/// Starting instance ID.
	pub first_instance: u32,
}

/// Atomic GPU culling counters read back or inspected per frame.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct MeshletCullStats {
	/// Meshlets passing all culling stages and written to the indirect draw buffer.
	pub visible_count: u32,
	/// Meshlets rejected by the 6-plane view frustum test.
	pub frustum_culled: u32,
	/// Meshlets rejected by the backface normal-cone test.
	pub cone_culled: u32,
	/// Meshlets rejected by the Hi-Z depth pyramid occlusion test.
	pub hiz_culled: u32,
}

/// A mesh partitioned into spatially coherent 64-vertex / 124-triangle meshlet
/// clusters plus multi-level DAG LOD clusters with monotonic geometric errors.
#[derive(Clone, Debug)]
pub struct MeshletMesh {
	/// Reordered triangle indices grouped contiguously per meshlet across all LODs.
	pub indices: Vec<u32>,
	/// Cluster descriptors ready for direct GPU upload.
	pub meshlets: Vec<GpuMeshlet>,
	/// Number of LOD levels generated (`>= 1`).
	pub lod_levels: u32,
}

impl MeshletMesh {
	/// Partitions an [`Asset`](crate::Asset)'s first primitive into meshlets
	/// and builds up to `max_lods` hierarchical DAG LOD levels.
	#[must_use]
	pub fn from_asset(asset: &crate::Asset, max_lods: u32) -> Self {
		let asset = asset.whole();
		let positions: Vec<Vec3> = asset
			.vertices
			.iter()
			.map(|v| Vec3::from_array(v.position))
			.collect();
		Self::build(&positions, &asset.indices, max_lods)
	}

	/// Builds spatially clustered meshlets and hierarchical DAG LODs from raw
	/// vertex positions and triangle index buffer.
	#[must_use]
	pub fn build(positions: &[Vec3], indices: &[u32], max_lods: u32) -> Self {
		let max_lods = max_lods.clamp(1, 5);
		let mut out_indices = Vec::new();
		let mut meshlets = Vec::new();

		let mut current_indices = indices.to_vec();
		let mut current_error = 0.0_f32;
		let mut lod_ranges: Vec<(usize, usize)> = Vec::new();

		// Compute overall bounding diagonal for LOD voxel quantization scale.
		let (mut bmin, mut bmax) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));

		for &p in positions {
			bmin = bmin.min(p);
			bmax = bmax.max(p);
		}
		let diag = if bmin.is_finite() && bmax.is_finite() {
			(bmax - bmin).length().max(1.0e-3)
		} else {
			1.0
		};

		let mut levels_built = 0_u32;

		for lod in 0..max_lods {
			let start_m = meshlets.len();
			cluster_triangles(
				positions,
				&current_indices,
				lod,
				current_error,
				&mut out_indices,
				&mut meshlets,
			);
			let end_m = meshlets.len();

			if end_m == start_m {
				break;
			}

			lod_ranges.push((start_m, end_m));

			levels_built += 1;

			// Stop subdividing if already down to a single cluster or last requested LOD.
			if end_m - start_m <= 1 || lod + 1 >= max_lods {
				break;
			}

			// Generate coarser LOD via vertex-clustering decimation (voxel grid).
			let grid_res = (64_u32 >> lod).max(6) as f32;
			let cell_size = diag / grid_res;
			let simplified = decimate_by_voxel_grid(positions, &current_indices, bmin, cell_size);

			if simplified.len() < 3 || simplified.len() >= current_indices.len() * 9 / 10 {
				break;
			}

			current_indices = simplified;
			current_error = cell_size * 0.5;
		}

		// Stitch monotonic DAG parent_error across LOD levels (coarsest level gets HUGE parent_error).
		for (lvl, &(start, end)) in lod_ranges.iter().enumerate() {
			let parent_error = if lvl + 1 < lod_ranges.len() {
				let next_start = lod_ranges[lvl + 1].0;
				meshlets[next_start].cone_axis_error[3].max(1.0e-4)
			} else {
				1.0e12
			};

			for m in &mut meshlets[start..end] {
				m.lod_meta[0] = parent_error;
			}
		}

		Self {
			indices: out_indices,
			meshlets,
			lod_levels: levels_built.max(1),
		}
	}
}

fn cluster_triangles(
	positions: &[Vec3],
	indices: &[u32],
	lod_level: u32,
	self_error: f32,
	out_indices: &mut Vec<u32>,
	out_meshlets: &mut Vec<GpuMeshlet>,
) {
	let tris: Vec<[u32; 3]> = indices
		.as_chunks::<3>()
		.0
		.iter()
		.copied()
		.filter(|&[a, b, c]| {
			let len = positions.len();
			(a as usize) < len
				&& (b as usize) < len
				&& (c as usize) < len
				&& a != b && b != c
				&& c != a
		})
		.collect();

	if tris.is_empty() {
		return;
	}

	// Spatially sort triangles along Morton-like centroid order for tight cluster bounds.
	let mut centroids: Vec<(usize, Vec3)> = tris
		.iter()
		.enumerate()
		.map(|(i, &[a, b, c])| {
			let ctr = (positions[a as usize] + positions[b as usize] + positions[c as usize]) / 3.0;
			(i, ctr)
		})
		.collect();
	centroids.sort_by(|lhs, rhs| {
		let quant = |v: Vec3| {
			(
				(v.x * 16.0) as i32,
				(v.y * 16.0) as i32,
				(v.z * 16.0) as i32,
			)
		};
		quant(lhs.1).cmp(&quant(rhs.1))
	});

	let mut used_verts: Vec<u32> = Vec::with_capacity(MESHLET_MAX_VERTICES);
	let mut cluster_tris: Vec<[u32; 3]> = Vec::with_capacity(MESHLET_MAX_TRIANGLES);

	let flush = |cluster_tris: &mut Vec<[u32; 3]>,
	             used_verts: &mut Vec<u32>,
	             out_indices: &mut Vec<u32>,
	             out_meshlets: &mut Vec<GpuMeshlet>| {
		if cluster_tris.is_empty() {
			return;
		}

		let first_index = out_indices.len() as u32;

		for &[a, b, c] in cluster_tris.iter() {
			out_indices.extend_from_slice(&[a, b, c]);
		}

		let index_count = (cluster_tris.len() * 3) as u32;
		let desc = compute_meshlet_bounds(
			positions,
			cluster_tris,
			used_verts,
			first_index,
			index_count,
			lod_level,
			self_error,
		);
		out_meshlets.push(desc);
		cluster_tris.clear();
		used_verts.clear();
	};

	for (tri_idx, _) in centroids {
		let tri = tris[tri_idx];
		let new_verts = tri.iter().filter(|v| !used_verts.contains(v)).count();

		if cluster_tris.len() >= MESHLET_MAX_TRIANGLES
			|| used_verts.len() + new_verts > MESHLET_MAX_VERTICES
		{
			flush(
				&mut cluster_tris,
				&mut used_verts,
				out_indices,
				out_meshlets,
			);
		}

		for &v in &tri {
			if !used_verts.contains(&v) {
				used_verts.push(v);
			}
		}

		cluster_tris.push(tri);
	}

	flush(
		&mut cluster_tris,
		&mut used_verts,
		out_indices,
		out_meshlets,
	);
}

fn compute_meshlet_bounds(
	positions: &[Vec3],
	tris: &[[u32; 3]],
	used_verts: &[u32],
	first_index: u32,
	index_count: u32,
	lod_level: u32,
	self_error: f32,
) -> GpuMeshlet {
	// Bounding sphere from AABB center + exact max vertex radius.
	let mut bmin = Vec3::splat(f32::INFINITY);
	let mut bmax = Vec3::splat(f32::NEG_INFINITY);

	for &v in used_verts {
		let p = positions[v as usize];
		bmin = bmin.min(p);
		bmax = bmax.max(p);
	}

	let center = (bmin + bmax) * 0.5;
	let mut radius = 0.0_f32;

	for &v in used_verts {
		radius = radius.max((positions[v as usize] - center).length());
	}

	// Normal cone for backface cluster culling.
	let mut avg_n = Vec3::ZERO;
	let mut face_normals = Vec::with_capacity(tris.len());

	for &[a, b, c] in tris {
		let p0 = positions[a as usize];
		let p1 = positions[b as usize];
		let p2 = positions[c as usize];
		let n = (p1 - p0).cross(p2 - p0);

		if let Some(unit) = n.try_normalize() {
			avg_n += unit;
			face_normals.push(unit);
		}
	}
	let (cone_axis, cone_cutoff) = if let Some(axis) = avg_n.try_normalize() {
		let mut min_dot = 1.0_f32;

		for &fnorm in &face_normals {
			min_dot = min_dot.min(fnorm.dot(axis));
		}

		if min_dot <= 0.1 {
			// Wide normal spread (> ~84°) -> disable backface cone cull safely.
			(axis, 1.0)
		} else {
			// cutoff = sin(half_angle) = sqrt(1 - min_dot^2)
			let cutoff = (1.0 - min_dot * min_dot).max(0.0).sqrt();
			(axis, cutoff.min(0.98))
		}
	} else {
		(Vec3::Y, 1.0)
	};

	GpuMeshlet {
		draw_info: [first_index, index_count, 0, lod_level],
		bounds: [center.x, center.y, center.z, radius.max(1.0e-4)],
		cone_apex_cutoff: [center.x, center.y, center.z, cone_cutoff],
		cone_axis_error: [cone_axis.x, cone_axis.y, cone_axis.z, self_error],
		lod_meta: [1.0e12, 0.0, 0.0, 0.0],
	}
}

fn decimate_by_voxel_grid(
	positions: &[Vec3],
	indices: &[u32],
	bmin: Vec3,
	cell_size: f32,
) -> Vec<u32> {
	use std::collections::HashMap;
	let inv = 1.0 / cell_size.max(1.0e-4);
	let mut cell_rep: HashMap<(i32, i32, i32), u32> = HashMap::new();
	let mut remap = vec![0_u32; positions.len()];

	for (idx, &p) in positions.iter().enumerate() {
		let rel = (p - bmin) * inv;
		let key = (
			rel.x.floor() as i32,
			rel.y.floor() as i32,
			rel.z.floor() as i32,
		);
		let rep = *cell_rep.entry(key).or_insert(idx as u32);
		remap[idx] = rep;
	}

	let mut out = Vec::with_capacity(indices.len() / 2);

	for &[a, b, c] in indices.as_chunks::<3>().0 {
		let ra = remap[a as usize];
		let rb = remap[b as usize];
		let rc = remap[c as usize];

		if ra != rb && rb != rc && rc != ra {
			out.extend_from_slice(&[ra, rb, rc]);
		}
	}

	out
}

/// Extracts 6 normalized inward-facing frustum planes from a column-major
/// WebGPU `0..1` clip-space `view_projection` matrix (Gribb-Hartmann).
#[must_use]
pub fn extract_frustum_planes(vp: Mat4) -> [[f32; 4]; 6] {
	let r0 = vp.row(0);
	let r1 = vp.row(1);
	let r2 = vp.row(2);
	let r3 = vp.row(3);
	let raw = [
		r3 + r0, // Left
		r3 - r0, // Right
		r3 + r1, // Bottom
		r3 - r1, // Top
		r2,      // Near (WebGPU z >= 0)
		r3 - r2, // Far  (WebGPU z <= w)
	];
	let mut out = [[0.0_f32; 4]; 6];

	for (i, p) in raw.iter().enumerate() {
		let len = Vec3::new(p.x, p.y, p.z).length().max(1.0e-8);

		let norm = *p / len;
		out[i] = norm.to_array();
	}

	out
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuCullUniforms {
	view_projection: [[f32; 4]; 4],
	frustum_planes: [[f32; 4]; 6],
	camera_lod: [f32; 4],
	viewport_hiz: [f32; 4],
	counts: [u32; 4],
}

/// GPU compute pipeline running 2-phase frustum, backface-cone, DAG LOD, and
/// Hi-Z occlusion culling into a `DrawIndexedIndirectArgs` buffer.
pub struct GpuMeshletCuller {
	cull_pipeline: wgpu::ComputePipeline,
	cull_bgl: wgpu::BindGroupLayout,
	hiz_pipeline: wgpu::ComputePipeline,
	hiz_bgl: wgpu::BindGroupLayout,
}

impl GpuMeshletCuller {
	/// Compiles the `cull_hiz.wgsl` compute pipelines on `device`.
	#[must_use]
	pub fn new(device: &wgpu::Device) -> Self {
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d cull_hiz.wgsl"),
			source: wgpu::ShaderSource::Wgsl(cull_hiz_shader_source().into()),
		});
		let cull_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d meshlet cull bgl"),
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
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Storage { read_only: true },
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 2,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: false },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 3,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Storage { read_only: false },
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 4,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Storage { read_only: false },
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
			],
		});
		let hiz_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d hiz downsample bgl"),
			entries: &[
				wgpu::BindGroupLayoutEntry {
					binding: 0,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: false },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 1,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::StorageTexture {
						access: wgpu::StorageTextureAccess::WriteOnly,
						format: wgpu::TextureFormat::R32Float,
						view_dimension: wgpu::TextureViewDimension::D2,
					},
					count: None,
				},
			],
		});
		let cull_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d meshlet cull layout"),
			bind_group_layouts: &[Some(&cull_bgl)],
			immediate_size: 0,
		});
		let cull_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_3d cs_cull_meshlets"),
			layout: Some(&cull_layout),
			module: &shader,
			entry_point: Some("cs_cull_meshlets"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});
		let hiz_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d hiz downsample layout"),
			bind_group_layouts: &[None, Some(&hiz_bgl)],
			immediate_size: 0,
		});
		let hiz_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_3d cs_hiz_downsample"),
			layout: Some(&hiz_layout),
			module: &shader,
			entry_point: Some("cs_hiz_downsample"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});
		Self {
			cull_pipeline,
			cull_bgl,
			hiz_pipeline,
			hiz_bgl,
		}
	}

	/// Runs `cs_hiz_downsample` from `src_mip` into `dst_mip` (`R32Float`).
	pub fn downsample_hiz_mip(
		&self,
		device: &wgpu::Device,
		encoder: &mut wgpu::CommandEncoder,
		src_mip: &wgpu::TextureView,
		dst_mip: &wgpu::TextureView,
		dst_width: u32,
		dst_height: u32,
	) {
		let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d hiz mip bg"),
			layout: &self.hiz_bgl,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::TextureView(src_mip),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: wgpu::BindingResource::TextureView(dst_mip),
				},
			],
		});
		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d hiz downsample"),
			timestamp_writes: None,
		});
		pass.set_pipeline(&self.hiz_pipeline);
		pass.set_bind_group(1, &bg, &[]);
		pass.dispatch_workgroups(dst_width.div_ceil(8), dst_height.div_ceil(8), 1);
	}

	/// Dispatches GPU frustum, backface-cone, DAG LOD, and Hi-Z occlusion
	/// culling over `meshlets_buffer`, writing surviving
	/// [`DrawIndexedIndirectArgs`] into `indirect_buffer` and atomic counts
	/// into `stats_buffer`.
	#[allow(clippy::too_many_arguments)]
	pub fn dispatch_cull(
		&self,
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		encoder: &mut wgpu::CommandEncoder,
		view_projection: Mat4,
		camera_pos: Vec3,
		viewport_height: f32,
		fov_y: f32,
		lod_error_threshold_px: f32,
		meshlet_count: u32,
		meshlets_buffer: &wgpu::Buffer,
		hiz_view: &wgpu::TextureView,
		hiz_dims: (u32, u32, u32),
		enable_hiz: bool,
		indirect_buffer: &wgpu::Buffer,
		stats_buffer: &wgpu::Buffer,
	) {
		use wgpu::util::DeviceExt;

		if meshlet_count == 0 {
			return;
		}

		// Reset atomic counters to 0 before dispatch.
		queue.write_buffer(
			stats_buffer,
			0,
			bytemuck::bytes_of(&MeshletCullStats::default()),
		);

		let cot_half_fov = 1.0 / (fov_y * 0.5).tan().max(1.0e-3);
		let uniforms = GpuCullUniforms {
			view_projection: view_projection.to_cols_array_2d(),
			frustum_planes: extract_frustum_planes(view_projection),
			camera_lod: Vec4::new(
				camera_pos.x,
				camera_pos.y,
				camera_pos.z,
				lod_error_threshold_px.max(0.0),
			)
			.to_array(),
			viewport_hiz: [
				viewport_height.max(1.0),
				cot_half_fov,
				hiz_dims.0.max(1) as f32,
				hiz_dims.1.max(1) as f32,
			],
			counts: [meshlet_count, u32::from(enable_hiz), hiz_dims.2.max(1), 0],
		};
		let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d cull uniforms"),
			contents: bytemuck::bytes_of(&uniforms),
			usage: wgpu::BufferUsages::UNIFORM,
		});
		let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d cull bg"),
			layout: &self.cull_bgl,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: uniform_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: meshlets_buffer.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: wgpu::BindingResource::TextureView(hiz_view),
				},
				wgpu::BindGroupEntry {
					binding: 3,
					resource: indirect_buffer.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 4,
					resource: stats_buffer.as_entire_binding(),
				},
			],
		});
		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d meshlet cull"),
			timestamp_writes: None,
		});
		pass.set_pipeline(&self.cull_pipeline);
		pass.set_bind_group(0, &bg, &[]);
		pass.dispatch_workgroups(meshlet_count.div_ceil(64), 1, 1);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::procedural::ProceduralMaterial;

	#[test]
	fn meshlet_builder_clusters_high_poly_sphere_into_bounded_dag_lods() {
		let sphere = crate::Asset::sphere(1.0, 48, 32, ProceduralMaterial::new());
		let mm = MeshletMesh::from_asset(&sphere, 4);
		assert!(mm.lod_levels >= 2, "sphere should build >= 2 LOD levels");
		assert!(!mm.meshlets.is_empty());

		for m in &mm.meshlets {
			let tri_count = m.draw_info[1] as usize / 3;
			assert!((1..=MESHLET_MAX_TRIANGLES).contains(&tri_count));
			assert!(m.bounds[3] > 0.0);

			assert!(
				m.lod_meta[0] >= m.cone_axis_error[3],
				"DAG parent error must be >= self error"
			);
		}
	}
}
