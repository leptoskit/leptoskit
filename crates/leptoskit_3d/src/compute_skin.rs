//! GPU Compute 8-Bone Skinning and Morph Target Pre-Pass on `RenderTier::Modern`.
//!
//! Deforms animated primitive positions, normals, and `MikkTSpace` tangents once
//! per frame via `compute_skin.wgsl`, writing a GPU `VERTEX | STORAGE` buffer
//! that CSM shadows, the main Forward+ pass, and ink outlines can all draw from
//! without repeating vertex skinning or dropping bones 4..7.

use crate::asset::Vertex;
use crate::gpu::Gpu;

/// WGSL source of the GPU compute skinning & morph pre-pass (exposed for multi-backend validation).
#[must_use]
pub const fn compute_skin_shader_source() -> &'static str {
	include_str!("compute_skin.wgsl")
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct SkinDispatchParams {
	counts: [u32; 4],
	extra: [u32; 4],
}

/// One primitive deformation dispatch for [`ComputeSkinner::dispatch`].
#[derive(Clone, Copy, Debug)]
pub struct SkinDispatch {
	/// Number of vertices in this primitive.
	pub vertex_count: u32,
	/// First vertex index in the asset's source vertex buffer.
	pub base_vertex: u32,
	/// First index in the asset's `skin8` buffer (ignored if `!skinned`).
	pub skin_base: u32,
	/// First texel index of the posed joint matrices in the frame data texture.
	pub joints_texel: u32,
	/// First texel index of the morph target header in the frame data texture (`u32::MAX` for none).
	pub morph_header_texel: u32,
	/// Destination vertex offset inside the deformed output buffer.
	pub output_base_vertex: u32,
	/// Whether 8-bone skinning is active (`false` = morph-only deformation).
	pub skinned: bool,
}

/// GPU compute pipeline for 8-bone skinning and morph target pre-pass.
pub struct ComputeSkinner {
	pipeline: wgpu::ComputePipeline,
	bind_group_layout: wgpu::BindGroupLayout,
	params_buf: wgpu::Buffer,
	output_buf: Option<wgpu::Buffer>,
	output_capacity_verts: u32,
}

impl ComputeSkinner {
	/// Creates a [`ComputeSkinner`] on `gpu`, or `None` on `Compat` devices without compute shaders.
	#[must_use]
	pub fn new(gpu: &Gpu) -> Option<Self> {
		if !gpu.capabilities().supports_compute {
			return None;
		}

		let device = gpu.device();
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d compute skin"),
			source: wgpu::ShaderSource::Wgsl(compute_skin_shader_source().into()),
		});
		let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d compute skin bgl"),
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
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Storage { read_only: true },
						has_dynamic_offset: false,
						min_binding_size: None,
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
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: false },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 5,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Uint,
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
			],
		});
		let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d compute skin layout"),
			bind_group_layouts: &[Some(&bind_group_layout)],
			immediate_size: 0,
		});
		let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_3d compute skin"),
			layout: Some(&layout),
			module: &shader,
			entry_point: Some("cs_skin_and_morph"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});
		let params_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d compute skin params"),
			size: size_of::<SkinDispatchParams>() as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});

		Some(Self {
			pipeline,
			bind_group_layout,
			params_buf,
			output_buf: None,
			output_capacity_verts: 0,
		})
	}

	/// Ensures the output `VERTEX | STORAGE | COPY_SRC` deformed vertex buffer
	/// holds at least `required_vertices` vertices and returns a reference to it.
	pub fn ensure_output_buffer(
		&mut self,
		device: &wgpu::Device,
		required_vertices: u32,
	) -> &wgpu::Buffer {
		let needed = required_vertices.max(64);

		if self.output_capacity_verts < needed || self.output_buf.is_none() {
			let capacity = needed.next_power_of_two();
			let buf = device.create_buffer(&wgpu::BufferDescriptor {
				label: Some("leptoskit_3d deformed vertices"),
				size: u64::from(capacity) * (size_of::<Vertex>() as u64),
				usage: wgpu::BufferUsages::VERTEX
					| wgpu::BufferUsages::STORAGE
					| wgpu::BufferUsages::COPY_SRC,
				mapped_at_creation: false,
			});
			self.output_buf = Some(buf);
			self.output_capacity_verts = capacity;
		}

		self.output_buf.as_ref().expect("allocated above")
	}

	/// Dispatches 8-bone compute skinning + morph deformation for one primitive
	/// into `self`'s deformed vertex buffer.
	#[allow(clippy::too_many_arguments)]
	pub fn dispatch(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		src_vertices: &wgpu::Buffer,
		skin8_buf: &wgpu::Buffer,
		data_view: &wgpu::TextureView,
		morphs_view: &wgpu::TextureView,
		job: SkinDispatch,
	) -> &wgpu::Buffer {
		let device = gpu.device();
		let queue = gpu.queue();
		let total_needed = job.output_base_vertex.saturating_add(job.vertex_count);
		self.ensure_output_buffer(device, total_needed);
		let dst_buf = self.output_buf.as_ref().expect("allocated above");

		let params = SkinDispatchParams {
			counts: [
				job.vertex_count,
				job.base_vertex,
				job.skin_base,
				job.joints_texel,
			],
			extra: [
				job.morph_header_texel,
				job.output_base_vertex,
				u32::from(job.skinned),
				0,
			],
		};
		queue.write_buffer(&self.params_buf, 0, bytemuck::bytes_of(&params));

		let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d compute skin bg"),
			layout: &self.bind_group_layout,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: self.params_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: src_vertices.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: skin8_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 3,
					resource: dst_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 4,
					resource: wgpu::BindingResource::TextureView(data_view),
				},
				wgpu::BindGroupEntry {
					binding: 5,
					resource: wgpu::BindingResource::TextureView(morphs_view),
				},
			],
		});

		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d compute skin"),
			timestamp_writes: None,
		});
		pass.set_pipeline(&self.pipeline);
		pass.set_bind_group(0, &bg, &[]);
		pass.dispatch_workgroups(job.vertex_count.div_ceil(64), 1, 1);
		drop(pass);

		dst_buf
	}

	/// Uploads `joint_matrices`, dispatches 8-bone GPU compute skinning for
	/// `asset`'s `(mesh_index, primitive_index)` directly from its uploaded
	/// `GpuAsset` buffers, and returns `(deformed_buffer, vertex_count)` for
	/// reuse across shadows, main forward pass, outlines, or GPU readback.
	pub fn deform_asset_primitive(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		asset: &std::sync::Arc<crate::Asset>,
		mesh_index: usize,
		primitive_index: usize,
		joint_matrices: &[glam::Mat4],
	) -> Option<(&wgpu::Buffer, u32)> {
		let prim = asset
			.meshes
			.get(mesh_index)?
			.primitives
			.get(primitive_index)?;
		let skin_base = prim.skin_base?;
		let shared = gpu.shared();
		let gpu_asset = shared.asset(gpu.device(), gpu.queue(), gpu.capabilities(), asset);
		let skin8_buf = gpu_asset.skin8.as_ref()?;
		let morphs_view = gpu_asset
			.morphs_view
			.as_ref()
			.unwrap_or(&shared.no_morphs_view);

		let width = crate::upload::DATA_WIDTH;
		let texel_count = (joint_matrices.len() * 3).max(1);
		let rows = (texel_count as u32).div_ceil(width);
		let mut texels = vec![[0.0_f32; 4]; (rows * width) as usize];

		for (i, mat) in joint_matrices.iter().enumerate() {
			let cols = mat.to_cols_array_2d();
			// Store the three affine rows, matching `joint_mat()` in `compute_skin.wgsl`.
			texels[i * 3] = [cols[0][0], cols[1][0], cols[2][0], cols[3][0]];
			texels[i * 3 + 1] = [cols[0][1], cols[1][1], cols[2][1], cols[3][1]];
			texels[i * 3 + 2] = [cols[0][2], cols[1][2], cols[2][2], cols[3][2]];
		}

		let data_tex = gpu.device().create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d compute skin joints"),
			size: wgpu::Extent3d {
				width,
				height: rows,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::Rgba32Float,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		});
		gpu.queue().write_texture(
			wgpu::TexelCopyTextureInfo {
				texture: &data_tex,
				mip_level: 0,
				origin: wgpu::Origin3d::ZERO,
				aspect: wgpu::TextureAspect::All,
			},
			bytemuck::cast_slice(&texels),
			wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(width * 16),
				rows_per_image: None,
			},
			data_tex.size(),
		);
		let data_view = data_tex.create_view(&wgpu::TextureViewDescriptor::default());

		let buf = self.dispatch(
			gpu,
			encoder,
			&gpu_asset.vertices,
			skin8_buf,
			&data_view,
			morphs_view,
			SkinDispatch {
				vertex_count: prim.vertex_count,
				base_vertex: prim.base_vertex,
				skin_base,
				joints_texel: 0,
				morph_header_texel: u32::MAX,
				output_base_vertex: 0,
				skinned: true,
			},
		);
		Some((buf, prim.vertex_count))
	}
}
