//! Tier-1 [`leptoskit_gpu::RenderTier::Modern`] GPU compute vector rasterizer.
//!
//! Bypasses CPU Lyon triangle tessellation completely on Modern GPUs (Metal,
//! Vulkan, Direct3D 12, WebGPU), flattening Bézier curves directly to directed
//! line segments and executing a 2-stage tile binning + 256-level exact
//! analytic area-coverage compute pipeline (`compute.wgsl`).

use bytemuck::Pod;
use bytemuck::Zeroable;
use leptoskit_gpu::RenderTier;

use crate::model::Affine;
use crate::model::Color;
use crate::model::FillRule;
use crate::model::Path;
use crate::model::PathCommand;
use crate::model::Point;
use crate::renderer::Error;

const TILE_SIZE: u32 = 16;
const MAX_SEGS_PER_TILE: u32 = 256;
const MAX_COMPUTE_SEGMENTS: usize = 262_144;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct ComputeParams {
	width: u32,
	height: u32,
	tiles_x: u32,
	tiles_y: u32,
	segment_count: u32,
	fill_rule: u32,
	clear_target: u32,
	_pad: u32,
	color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct ComputeSegment {
	p0: [f32; 2],
	p1: [f32; 2],
}

/// One vector path fill submitted to [`ComputeVectorRenderer`].
#[derive(Clone, Debug)]
pub struct ComputeFill<'a> {
	pub path: &'a Path,
	pub rule: FillRule,
	pub color: Color,
	pub transform: Affine,
}

/// Tier-1 Modern GPU compute vector path rasterizer (zero CPU tessellation).
pub struct ComputeVectorRenderer {
	device: wgpu::Device,
	queue: wgpu::Queue,
	layout: wgpu::BindGroupLayout,
	bin_pipeline: wgpu::ComputePipeline,
	raster_pipeline: wgpu::ComputePipeline,
}

impl ComputeVectorRenderer {
	/// Builds the compute pipelines if `gpu` supports [`RenderTier::Modern`],
	/// returning `None` on WebGL2 / GLES 3.0 `Compat` devices.
	#[must_use]
	pub fn from_gpu(gpu: &leptoskit_gpu::GpuDevice) -> Option<Self> {
		if gpu.tier() != RenderTier::Modern {
			return None;
		}

		Some(Self::new(gpu.device(), gpu.queue()))
	}

	/// Builds the compute pipelines directly on a Modern `wgpu::Device`.
	#[must_use]
	pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_canvas compute vector"),
			source: wgpu::ShaderSource::Wgsl(include_str!("compute.wgsl").into()),
		});
		let compute = wgpu::ShaderStages::COMPUTE;
		let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_canvas compute vector"),
			entries: &[
				wgpu::BindGroupLayoutEntry {
					binding: 0,
					visibility: compute,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Uniform,
						has_dynamic_offset: false,
						min_binding_size: wgpu::BufferSize::new(size_of::<ComputeParams>() as u64),
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 1,
					visibility: compute,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Storage { read_only: true },
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 2,
					visibility: compute,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Storage { read_only: false },
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 3,
					visibility: compute,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Storage { read_only: false },
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 4,
					visibility: compute,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Storage { read_only: false },
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 5,
					visibility: compute,
					ty: wgpu::BindingType::StorageTexture {
						access: wgpu::StorageTextureAccess::WriteOnly,
						format: wgpu::TextureFormat::Rgba8Unorm,
						view_dimension: wgpu::TextureViewDimension::D2,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 6,
					visibility: compute,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: false },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
			],
		});
		let pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_canvas compute vector"),
			bind_group_layouts: &[Some(&layout)],
			immediate_size: 0,
		});
		let bin_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_canvas cs_bin_tiles"),
			layout: Some(&pipe_layout),
			module: &shader,
			entry_point: Some("cs_bin_tiles"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});
		let raster_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_canvas cs_raster_tiles"),
			layout: Some(&pipe_layout),
			module: &shader,
			entry_point: Some("cs_raster_tiles"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});
		Self {
			device: device.clone(),
			queue: queue.clone(),
			layout,
			bin_pipeline,
			raster_pipeline,
		}
	}

	/// Rasterizes `fills` in order purely on the GPU compute queue into an
	/// `Rgba8Unorm` texture (available on WebGPU, Metal, Vulkan, and Direct3D 12).
	pub fn render_fills_to_texture(
		&self,
		fills: &[ComputeFill<'_>],
		width: u32,
		height: u32,
	) -> Result<wgpu::Texture, Error> {
		let limit = self.device.limits().max_texture_dimension_2d;

		if width > limit || height > limit {
			return Err(Error::TooLarge {
				width,
				height,
				limit,
			});
		}

		let w = width.max(1);
		let h = height.max(1);
		let size = wgpu::Extent3d {
			width: w,
			height: h,
			depth_or_array_layers: 1,
		};
		let make_tex = |label| {
			self.device.create_texture(&wgpu::TextureDescriptor {
				label: Some(label),
				size,
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D2,
				format: wgpu::TextureFormat::Rgba8Unorm,
				usage: wgpu::TextureUsages::STORAGE_BINDING
					| wgpu::TextureUsages::TEXTURE_BINDING
					| wgpu::TextureUsages::COPY_SRC
					| wgpu::TextureUsages::COPY_DST,
				view_formats: &[],
			})
		};
		let tex_a = make_tex("leptoskit_canvas compute A");
		let tex_b = make_tex("leptoskit_canvas compute B");
		let view_a = tex_a.create_view(&wgpu::TextureViewDescriptor::default());
		let view_b = tex_b.create_view(&wgpu::TextureViewDescriptor::default());

		let tiles_x = w.div_ceil(TILE_SIZE).max(1);
		let tiles_y = h.div_ceil(TILE_SIZE).max(1);
		let tile_total = u64::from(tiles_x) * u64::from(tiles_y);

		let tile_counts = self.device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_canvas tile_counts"),
			size: (tile_total * 4).max(16),
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let tile_backdrop = self.device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_canvas tile_backdrop"),
			size: (tile_total * 4).max(16),
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let tile_segs = self.device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_canvas tile_segs"),
			size: (tile_total * u64::from(MAX_SEGS_PER_TILE) * 4).max(64),
			usage: wgpu::BufferUsages::STORAGE,
			mapped_at_creation: false,
		});

		let mut ping = false;
		let mut drew_any = false;

		for fill in fills {
			let segs = flatten_path_segments(fill.path, fill.transform);

			if segs.is_empty() {
				continue;
			}
			let (out_view, prev_view) = if ping {
				(&view_b, &view_a)
			} else {
				(&view_a, &view_b)
			};

			self.dispatch_fill(
				&segs,
				ComputeParams {
					width: w,
					height: h,
					tiles_x,
					tiles_y,
					segment_count: segs.len() as u32,
					fill_rule: match fill.rule {
						FillRule::NonZero => 0,
						FillRule::EvenOdd => 1,
					},

					clear_target: u32::from(!drew_any),
					_pad: 0,
					color: fill.color.premultiplied(),
				},
				&tile_counts,
				&tile_backdrop,
				&tile_segs,
				out_view,
				prev_view,
			);

			ping = !ping;
			drew_any = true;
		}

		Ok(if drew_any && !ping { tex_b } else { tex_a })
	}

	/// Rasterizes `fills` in order purely on the GPU compute queue and reads
	/// back premultiplied RGBA8 pixels.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn render_fills_to_rgba(
		&self,
		fills: &[ComputeFill<'_>],
		width: u32,
		height: u32,
	) -> Result<Vec<u8>, Error> {
		if width == 0 || height == 0 {
			return Ok(Vec::new());
		}

		let final_tex = self.render_fills_to_texture(fills, width, height)?;
		self.readback_rgba8(&final_tex, width, height)
	}

	#[allow(clippy::too_many_arguments)]
	fn dispatch_fill(
		&self,
		segs: &[ComputeSegment],
		params: ComputeParams,
		tile_counts: &wgpu::Buffer,
		tile_backdrop: &wgpu::Buffer,
		tile_segs: &wgpu::Buffer,
		out_view: &wgpu::TextureView,
		prev_view: &wgpu::TextureView,
	) {
		let seg_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_canvas compute segs"),
			size: size_of_val(segs) as u64,
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		self.queue
			.write_buffer(&seg_buf, 0, bytemuck::cast_slice(segs));

		let param_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_canvas compute params"),
			size: size_of::<ComputeParams>() as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		self.queue
			.write_buffer(&param_buf, 0, bytemuck::bytes_of(&params));

		let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_canvas compute bg"),
			layout: &self.layout,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: param_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: seg_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: tile_counts.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 3,
					resource: tile_backdrop.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 4,
					resource: tile_segs.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 5,
					resource: wgpu::BindingResource::TextureView(out_view),
				},
				wgpu::BindGroupEntry {
					binding: 6,
					resource: wgpu::BindingResource::TextureView(prev_view),
				},
			],
		});

		let mut encoder = self
			.device
			.create_command_encoder(&wgpu::CommandEncoderDescriptor {
				label: Some("leptoskit_canvas compute"),
			});
		encoder.clear_buffer(tile_counts, 0, None);
		encoder.clear_buffer(tile_backdrop, 0, None);
		{
			let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
				label: Some("leptoskit_canvas bin"),
				timestamp_writes: None,
			});
			pass.set_pipeline(&self.bin_pipeline);
			pass.set_bind_group(0, &bg, &[]);
			pass.dispatch_workgroups((segs.len() as u32).div_ceil(64), 1, 1);
		}

		{
			let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
				label: Some("leptoskit_canvas raster"),
				timestamp_writes: None,
			});
			pass.set_pipeline(&self.raster_pipeline);
			pass.set_bind_group(0, &bg, &[]);
			pass.dispatch_workgroups(params.tiles_x, params.tiles_y, 1);
		}
		self.queue.submit([encoder.finish()]);
	}

	#[cfg(not(target_arch = "wasm32"))]
	fn readback_rgba8(
		&self,
		texture: &wgpu::Texture,
		width: u32,
		height: u32,
	) -> Result<Vec<u8>, Error> {
		let size = wgpu::Extent3d {
			width,
			height,
			depth_or_array_layers: 1,
		};
		let row = width as usize * 4;
		let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
		let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_canvas compute readback"),
			size: (padded * height as usize) as u64,
			usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let mut encoder = self
			.device
			.create_command_encoder(&wgpu::CommandEncoderDescriptor {
				label: Some("leptoskit_canvas compute readback"),
			});
		encoder.copy_texture_to_buffer(
			texture.as_image_copy(),
			wgpu::TexelCopyBufferInfo {
				buffer: &readback,
				layout: wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(padded as u32),
					rows_per_image: None,
				},
			},
			size,
		);
		self.queue.submit([encoder.finish()]);

		let (tx, rx) = std::sync::mpsc::channel();
		readback.map_async(wgpu::MapMode::Read, .., move |res| {
			let _ = tx.send(res);
		});
		self.device
			.poll(wgpu::PollType::wait_indefinitely())
			.map_err(|e| Error::Readback(e.to_string()))?;
		rx.recv()
			.map_err(|e| Error::Readback(e.to_string()))?
			.map_err(|e| Error::Readback(e.to_string()))?;
		let mapped = readback
			.get_mapped_range(..)
			.map_err(|e| Error::Readback(e.to_string()))?;
		let mut pixels = Vec::with_capacity(row * height as usize);

		for line in mapped.chunks(padded) {
			pixels.extend_from_slice(&line[..row]);
		}

		drop(mapped);
		readback.unmap();
		Ok(pixels)
	}
}

fn flatten_path_segments(path: &Path, transform: Affine) -> Vec<ComputeSegment> {
	let mut segs = Vec::new();
	let mut start = Point::new(0.0, 0.0);
	let mut cursor = Point::new(0.0, 0.0);
	let mut open = false;
	let tol = 0.2_f32;

	let mut push_seg = |a: Point, b: Point| {
		if segs.len() < MAX_COMPUTE_SEGMENTS && (a.y - b.y).abs() > 1e-5 {
			segs.push(ComputeSegment {
				p0: [a.x, a.y],
				p1: [b.x, b.y],
			});
		}
	};

	for &cmd in &path.commands {
		match cmd {
			PathCommand::MoveTo(p) => {
				if open && (cursor.x - start.x).hypot(cursor.y - start.y) > 1e-4 {
					push_seg(cursor, start);
				}

				let p = transform.apply(p);
				start = p;
				cursor = p;
				open = true;
			}
			PathCommand::LineTo(p) => {
				let p = transform.apply(p);
				if open {
					push_seg(cursor, p);
				}

				cursor = p;
			}
			PathCommand::QuadTo(c, p) => {
				let c = transform.apply(c);
				let p = transform.apply(p);
				let mx = f32::midpoint(cursor.x, p.x);
				let my = f32::midpoint(cursor.y, p.y);
				let steps =
					(((c.x - mx).hypot(c.y - my) / tol).sqrt().ceil() as usize).clamp(1, 48);
				let mut prev = cursor;
				for i in 1..=steps {
					let t = i as f32 / steps as f32;
					let mt = 1.0 - t;
					let next = Point::new(
						mt * mt * cursor.x + 2.0 * mt * t * c.x + t * t * p.x,
						mt * mt * cursor.y + 2.0 * mt * t * c.y + t * t * p.y,
					);
					push_seg(prev, next);
					prev = next;
				}

				cursor = p;
			}
			PathCommand::CubicTo(c1, c2, p) => {
				let c1 = transform.apply(c1);
				let c2 = transform.apply(c2);
				let p = transform.apply(p);
				let d = (c1.x - cursor.x).hypot(c1.y - cursor.y) + (c2.x - p.x).hypot(c2.y - p.y);
				let steps = ((d / (tol * 2.0)).sqrt().ceil() as usize).clamp(2, 64);
				let mut prev = cursor;
				for i in 1..=steps {
					let t = i as f32 / steps as f32;
					let mt = 1.0 - t;
					let next = Point::new(
						mt * mt * mt * cursor.x
							+ 3.0 * mt * mt * t * c1.x
							+ 3.0 * mt * t * t * c2.x
							+ t * t * t * p.x,
						mt * mt * mt * cursor.y
							+ 3.0 * mt * mt * t * c1.y
							+ 3.0 * mt * t * t * c2.y
							+ t * t * t * p.y,
					);
					push_seg(prev, next);
					prev = next;
				}

				cursor = p;
			}
			PathCommand::Close => {
				if open {
					push_seg(cursor, start);
				}

				cursor = start;
				open = false;
			}
		}
	}

	if open {
		push_seg(cursor, start);
	}

	segs
}
