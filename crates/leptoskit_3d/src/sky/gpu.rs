//! The sky's textures: the clouds' map, drawn once for each device, and a
//! scene's environment map, drawn again when its sky changes.

use wgpu::util::DeviceExt as _;

use super::SkyLight;
use super::SkyUniform;
use super::air::AirColors;
use crate::environment;
use crate::gpu::cubemap_texture;
use crate::gpu::cubemap_view;
use crate::gpu::write_cubemap;
use crate::protocol::PunctualLight;
use crate::protocol::Sky;
use crate::shader::cloud_map_source;
use crate::shader::sky_cube_source;

/// The cloud map's edge, in texels: about 14 for each degree of the sky.
const CLOUD_MAP_SIZE: u32 = 2048;
/// The environment map's edge where the GPU fills it.
const MAP_SIZE: u32 = 128;
/// The levels `cs_blur` reads: down to eight texels an edge.
const SOURCE_LEVELS: u32 = 5;
/// Frames between two environment maps where the CPU fills them, which takes it
/// milliseconds.
const CPU_FRAMES: u64 = 30;

/// What every sky on a device shares.
pub(crate) struct SkyShared {
	pub cloud_map: wgpu::TextureView,
	/// The layout and the group the drawn sky reads the clouds from.
	pub background_layout: wgpu::BindGroupLayout,
	pub background: wgpu::BindGroup,
	sampler: wgpu::Sampler,
	/// `None` without compute shaders, where the CPU fills environment maps.
	fill: Option<FillPipelines>,
}

struct FillPipelines {
	fill: wgpu::ComputePipeline,
	halve: wgpu::ComputePipeline,
	blur: wgpu::ComputePipeline,
}

impl SkyShared {
	pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, compute: bool) -> Self {
		let cloud_map = draw_cloud_map(device, queue);
		let background_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d sky"),
			entries: &[wgpu::BindGroupLayoutEntry {
				binding: 0,
				visibility: wgpu::ShaderStages::FRAGMENT,
				ty: wgpu::BindingType::Texture {
					sample_type: wgpu::TextureSampleType::Float { filterable: true },
					view_dimension: wgpu::TextureViewDimension::D2,
					multisampled: false,
				},
				count: None,
			}],
		});
		let background = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d sky"),
			layout: &background_layout,
			entries: &[wgpu::BindGroupEntry {
				binding: 0,
				resource: wgpu::BindingResource::TextureView(&cloud_map),
			}],
		});
		let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			label: Some("leptoskit_3d sky"),
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			mipmap_filter: wgpu::MipmapFilterMode::Linear,
			..wgpu::SamplerDescriptor::default()
		});

		Self {
			cloud_map,
			background_layout,
			background,
			sampler,
			fill: compute.then(|| FillPipelines::new(device)),
		}
	}
}

impl FillPipelines {
	fn new(device: &wgpu::Device) -> Self {
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d sky cube"),
			source: wgpu::ShaderSource::Wgsl(sky_cube_source().into()),
		});
		let pipeline = |entry_point| {
			device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
				label: Some(entry_point),
				layout: None,
				module: &shader,
				entry_point: Some(entry_point),
				compilation_options: wgpu::PipelineCompilationOptions::default(),
				cache: None,
			})
		};

		Self {
			fill: pipeline("cs_fill"),
			halve: pipeline("cs_halve"),
			blur: pipeline("cs_blur"),
		}
	}
}

/// Draws the clouds' noise. One channel of eight bits is a format every device
/// can draw to and filter, WebGL2 included.
fn draw_cloud_map(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
	const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

	let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
		label: Some("leptoskit_3d cloud map"),
		source: wgpu::ShaderSource::Wgsl(cloud_map_source().into()),
	});
	let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: Some("leptoskit_3d cloud map"),
		layout: None,
		vertex: wgpu::VertexState {
			module: &shader,
			entry_point: Some("vs_cloud_map"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			buffers: &[],
		},
		primitive: wgpu::PrimitiveState::default(),
		depth_stencil: None,
		multisample: wgpu::MultisampleState::default(),
		fragment: Some(wgpu::FragmentState {
			module: &shader,
			entry_point: Some("fs_cloud_map"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			targets: &[Some(FORMAT.into())],
		}),
		multiview_mask: None,
		cache: None,
	});
	let map = device
		.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d cloud map"),
			size: wgpu::Extent3d {
				width: CLOUD_MAP_SIZE,
				height: CLOUD_MAP_SIZE,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: FORMAT,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
			view_formats: &[],
		})
		.create_view(&wgpu::TextureViewDescriptor::default());
	let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
		label: Some("leptoskit_3d cloud map"),
	});
	let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
		label: Some("leptoskit_3d cloud map"),
		color_attachments: &[Some(wgpu::RenderPassColorAttachment {
			view: &map,
			depth_slice: None,
			resolve_target: None,
			ops: wgpu::Operations::default(),
		})],
		depth_stencil_attachment: None,
		timestamp_writes: None,
		occlusion_query_set: None,
		multiview_mask: None,
	});
	pass.set_pipeline(&pipeline);
	pass.draw(0..3, 0..1);
	drop(pass);
	queue.submit([encoder.finish()]);
	map
}

/// A scene's sky on the GPU.
pub(crate) struct SceneSky {
	sky: Sky,
	pub light: SkyLight,
	air: AirColors,
	/// The scene's lamps, exposed.
	lamps: Vec<PunctualLight>,
	map: Map,
	/// The sky the map was filled from, and the frame it was filled on.
	filled: Option<(SkyUniform, u64)>,
}

/// An environment map, and what fills it.
struct Map {
	texture: wgpu::Texture,
	view: wgpu::TextureView,
	compute: Option<Fill>,
}

struct Fill {
	uniform: wgpu::Buffer,
	/// In the order they run. The first reads the sky, and each of the rest
	/// reads what one before it wrote.
	steps: Vec<(wgpu::ComputePipeline, wgpu::BindGroup, u32)>,
}

impl SceneSky {
	pub fn new(device: &wgpu::Device, shared: &SkyShared, sky: &Sky) -> Self {
		Self {
			sky: *sky,
			light: SkyLight::new(sky),
			air: AirColors::new(device),
			lamps: Vec::new(),
			map: Map::new(device, shared),
			filled: None,
		}
	}

	/// The environment map.
	pub fn environment(&self) -> &wgpu::TextureView {
		&self.map.view
	}

	/// The table of the haze's colours.
	pub fn air(&self) -> &wgpu::TextureView {
		&self.air.view
	}

	/// `lamps` as bright as the sky's exposure leaves them.
	pub fn expose(&mut self, lamps: &[PunctualLight]) -> &[PunctualLight] {
		let exposure = self.light.pre_exposure;
		self.lamps.clear();
		self.lamps.extend(lamps.iter().map(|lamp| PunctualLight {
			intensity: lamp.intensity * exposure,
			..*lamp
		}));
		&self.lamps
	}

	/// Takes `sky` on, and records what fills the environment map again when
	/// it looks different in it.
	pub fn update(
		&mut self,
		queue: &wgpu::Queue,
		encoder: &mut wgpu::CommandEncoder,
		sky: &Sky,
		frame: u64,
	) {
		if self.sky != *sky {
			self.sky = *sky;
			self.light = SkyLight::new(sky);
		}

		let shown = self.light.map;
		self.air.update(queue, &shown);
		let stale = match &self.filled {
			None => true,
			Some((filled, _)) if *filled == shown => false,
			Some((_, at)) => self.map.compute.is_some() || frame - at >= CPU_FRAMES,
		};

		if !stale {
			return;
		}

		match &self.map.compute {
			Some(fill) => fill.record(queue, encoder, &shown),
			None => write_cubemap(
				queue,
				&self.map.texture,
				&environment::bake_cubemap(|direction| shown.all_around(direction)),
			),
		}

		self.filled = Some((shown, frame));
	}
}

impl Map {
	fn new(device: &wgpu::Device, shared: &SkyShared) -> Self {
		use wgpu::TextureUsages as U;

		let label = "leptoskit_3d sky";
		let Some(pipelines) = &shared.fill else {
			let texture = cubemap_texture(
				device,
				label,
				environment::SIZE,
				environment::MIPS,
				U::COPY_DST,
			);

			return Self {
				view: cubemap_view(&texture),
				texture,
				compute: None,
			};
		};

		let texture = cubemap_texture(
			device,
			label,
			MAP_SIZE,
			environment::MIPS,
			U::STORAGE_BINDING,
		);
		Self {
			view: cubemap_view(&texture),
			compute: Some(Fill::new(device, shared, pipelines, &texture)),
			texture,
		}
	}
}

impl Fill {
	fn new(
		device: &wgpu::Device,
		shared: &SkyShared,
		pipelines: &FillPipelines,
		map: &wgpu::Texture,
	) -> Self {
		let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d sky cube"),
			contents: bytemuck::bytes_of(&SkyUniform::default()),
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
		});
		let source = cubemap_texture(
			device,
			"leptoskit_3d sky source",
			MAP_SIZE,
			SOURCE_LEVELS,
			wgpu::TextureUsages::STORAGE_BINDING,
		);
		let one_level = |texture: &wgpu::Texture, level, dimension| {
			texture.create_view(&wgpu::TextureViewDescriptor {
				dimension: Some(dimension),
				base_mip_level: level,
				mip_level_count: Some(1),
				..wgpu::TextureViewDescriptor::default()
			})
		};
		let step = |pipeline: &wgpu::ComputePipeline,
		            reads: &[(u32, wgpu::BindingResource<'_>)],
		            writes: &wgpu::Texture,
		            level: u32| {
			let written = one_level(writes, level, wgpu::TextureViewDimension::D2Array);
			let mut entries: Vec<wgpu::BindGroupEntry<'_>> = reads
				.iter()
				.map(|(binding, resource)| wgpu::BindGroupEntry {
					binding: *binding,
					resource: resource.clone(),
				})
				.collect();
			entries.push(wgpu::BindGroupEntry {
				binding: 3,
				resource: wgpu::BindingResource::Sampler(&shared.sampler),
			});
			entries.push(wgpu::BindGroupEntry {
				binding: 4,
				resource: wgpu::BindingResource::TextureView(&written),
			});
			let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
				label: Some("leptoskit_3d sky cube"),
				layout: &pipeline.get_bind_group_layout(0),
				entries: &entries,
			});
			(pipeline.clone(), group, (MAP_SIZE >> level).div_ceil(8))
		};

		let sky = [
			(0, uniform.as_entire_binding()),
			(1, wgpu::BindingResource::TextureView(&shared.cloud_map)),
		];
		let mut steps = vec![step(&pipelines.fill, &sky, &source, 0)];

		for level in 1..SOURCE_LEVELS {
			let above = one_level(&source, level - 1, wgpu::TextureViewDimension::Cube);
			let above = [(2, wgpu::BindingResource::TextureView(&above))];
			steps.push(step(&pipelines.halve, &above, &source, level));
		}

		let whole = cubemap_view(&source);
		let whole = [(2, wgpu::BindingResource::TextureView(&whole))];
		steps.extend((0..environment::MIPS).map(|level| step(&pipelines.blur, &whole, map, level)));

		Self { uniform, steps }
	}

	fn record(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, sky: &SkyUniform) {
		queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(sky));
		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d sky cube"),
			timestamp_writes: None,
		});

		for (pipeline, group, across) in &self.steps {
			pass.set_pipeline(pipeline);
			pass.set_bind_group(0, group, &[]);
			pass.dispatch_workgroups(*across, *across, 6);
		}
	}
}
