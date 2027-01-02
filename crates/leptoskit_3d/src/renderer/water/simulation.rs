use super::*;
use bytemuck::Zeroable;
use wgpu::BindingResource::TextureView;

pub(super) const CAPACITY: usize = 64;
const STEP: f32 = 1. / 60.;

/// One contact in world XZ. Use one impact on entry, then a sequence
/// along a moving object's path for a wake.
#[derive(Clone, Copy, Debug)]
pub struct Disturbance {
	/// Centre in metres.
	pub position: Vec2,
	/// Contact radius in metres.
	pub radius: f32,
	/// Initial vertical speed in m/s, negative for a depression.
	pub speed: f32,
	/// Horizontal velocity in m/s.
	pub velocity: Vec2,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, Zeroable)]
pub(super) struct Impact {
	pub shape: Vec4,
	pub velocity: Vec4,
}

/// A falling bead. Keep it separate from the horizontal field until impact.
#[derive(Clone, Copy)]
pub(super) struct Drip {
	pub position: Vec3,
	pub velocity: Vec3,
	pub radius: f32,
}

impl Drip {
	/// Land at the crossing, even if one render step spans the whole flight.
	pub fn advance(&mut self, field: &mut Field, waterline: f32, dt: f32) -> bool {
		const RING_SPREAD: f32 = 6.;
		const TRANSFER: f32 = 0.25;
		const MAX_IMPULSE: f32 = 0.48;

		let height = (self.position.y - waterline).max(0.);
		let vertical = self.velocity.y;
		let speed = (vertical * vertical + 2. * GRAVITY * height).sqrt();
		let flight = (vertical + speed) / GRAVITY;

		if flight > dt {
			self.position += self.velocity * dt;
			self.position.y -= 0.5 * GRAVITY * dt * dt;
			self.velocity.y -= GRAVITY * dt;

			return true;
		}

		// A drop is smaller than a cell. The interaction solver scales
		// the impulse down again by the ratio to its resolved radius.
		let point = self.position + self.velocity * flight;
		field.push(
			Disturbance {
				position: Vec2::new(point.x, point.z),
				velocity: Vec2::ZERO,
				radius: self.radius * RING_SPREAD,
				speed: -(speed * TRANSFER).min(MAX_IMPULSE),
			},
			flight,
		);
		false
	}
}

impl Impact {
	/// Each trajectory in the splash shader makes one small landing impulse.
	pub fn reentry(self, field: &mut Field, from: f32, to: f32) {
		let centre = Vec2::new(self.shape.x, self.shape.y);
		let velocity = Vec2::new(self.velocity.x, self.velocity.y);
		let speed = (self.shape.w.abs() / STEP + 0.23 * velocity.length()).min(2.5);
		const GOLDEN_ANGLE: f32 = 2.399_963_1;

		for index in 0..DROPS {
			let fraction = index as f32 / DROPS as f32;
			let flight = 2. * speed * (0.76 + 0.66 * fraction) / GRAVITY;

			if flight <= from || flight > to {
				continue;
			}

			let reach = self.shape.z * 0.4 + speed * flight * (0.25 + 0.33 * fraction);
			let position = centre
				+ velocity * flight * 0.25
				+ Vec2::from_angle(index as f32 * GOLDEN_ANGLE) * reach;
			field.push(
				Disturbance {
					position,
					velocity: Vec2::ZERO,
					radius: 0.035,
					speed: -(0.13 + 0.14 * fraction) * speed,
				},
				flight,
			);
		}
	}
}

impl Disturbance {
	pub(super) fn impact(self, time: f32) -> Option<Impact> {
		let Self {
			position,
			radius,
			speed,
			velocity,
		} = self;

		if !position.is_finite()
			|| !velocity.is_finite()
			|| !speed.is_finite()
			|| !radius.is_finite()
			|| radius <= 0.
			|| position.abs().max_element() > 1.0e7
		{
			return None;
		}
		let horizontal = velocity.clamp(Vec2::splat(-30.), Vec2::splat(30.));
		Some(Impact {
			shape: Vec4::new(
				position.x,
				position.y,
				radius.min(3.),
				speed.clamp(-2.4, 2.4) * STEP,
			),
			velocity: Vec4::new(horizontal.x, horizontal.y, 0., time),
		})
	}
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, Zeroable)]
pub(super) struct Impulses {
	info: Vec4,
	list: [Impact; CAPACITY],
}

pub(super) struct Field {
	pub center: Vec2,
	pub width: f32,
	pub bed: Vec<f32>,
	pub side: u32,
	pub elapsed: f32,
	pub pending: Vec<Impact>,
}

fn safe_bed(value: f32) -> f32 {
	if value.is_finite() { value } else { f32::MAX }
}

impl Field {
	pub fn new(center: Vec2, width: f32, side: u32, bed: impl Fn(Vec2) -> f32) -> Self {
		let mut heights = Vec::with_capacity((side * side) as usize);

		for j in 0..side {
			for i in 0..side {
				let fraction = (Vec2::new(i as f32, j as f32) + 0.5) / side as f32;
				let value = bed(center + (fraction - 0.5) * width);

				heights.push(safe_bed(value));
			}
		}

		Self {
			center,
			width,
			side,
			bed: heights,
			elapsed: 0.,
			pending: Vec::with_capacity(CAPACITY),
		}
	}

	pub fn push(&mut self, d: Disturbance, time: f32) -> bool {
		if self.pending.len() == CAPACITY {
			return false;
		}

		let Some(impact) = d.impact(time) else {
			return false;
		};

		if (d.position - self.center).abs().max_element() > self.width * 0.5 {
			return false;
		}

		self.pending.push(impact);
		true
	}
}

pub(super) struct Simulation {
	pub states: [wgpu::TextureView; 2],
	pub index: usize,
	pipeline: wgpu::ComputePipeline,
	groups: [[wgpu::BindGroup; 2]; 2],
	input: wgpu::Buffer,
}

impl Simulation {
	pub fn new(gpu: &Gpu, field: &Field, uniform: &wgpu::Buffer) -> Self {
		let device = gpu.device();
		let n = field.side;
		let states = std::array::from_fn(|_| {
			scene_texture(
				device,
				[n, n],
				Format::Rgba16Float,
				Usage::TEXTURE_BINDING | Usage::STORAGE_BINDING | Usage::COPY_SRC,
			)
		});
		let bed = scene_texture(
			device,
			[n, n],
			Format::R32Float,
			Usage::TEXTURE_BINDING | Usage::COPY_DST,
		);
		gpu.queue().write_texture(
			bed.texture().as_image_copy(),
			bytemuck::cast_slice(&field.bed),
			wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(n * 4),
				rows_per_image: None,
			},
			bed.texture().size(),
		);
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("water waves"),
			source: wgpu::ShaderSource::Wgsl(
				concat!(include_str!("common.wgsl"), include_str!("step.wgsl")).into(),
			),
		});
		let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("water waves"),
			layout: None,
			module: &shader,
			entry_point: Some("step"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});
		let buffer = || {
			device.create_buffer(&wgpu::BufferDescriptor {
				label: Some("water contacts"),
				size: size_of::<Impulses>() as u64,
				usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
				mapped_at_creation: false,
			})
		};

		let input = buffer();
		let empty = buffer();
		let layout = pipeline.get_bind_group_layout(0);
		let groups = std::array::from_fn(|i| {
			[&input, &empty].map(|events| {
				bind(
					device,
					&layout,
					&[
						uniform.as_entire_binding(),
						TextureView(&states[i]),
						TextureView(&states[1 - i]),
						TextureView(&bed),
						events.as_entire_binding(),
					],
				)
			})
		});
		Self {
			states,
			index: 0,
			pipeline,
			groups,
			input,
		}
	}

	pub fn update(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		field: &mut Field,
		profiler: Option<&mut GpuTimestampProfiler>,
	) {
		let steps = (field.elapsed / STEP).floor().min(4.) as u32;

		if steps == 0 {
			return;
		}

		field.elapsed %= STEP;
		let mut impacts = Impulses::zeroed();
		let count = field.pending.len();
		impacts.list[..count].copy_from_slice(&field.pending);
		impacts.info.x = count as f32;

		field.pending.clear();
		gpu.queue()
			.write_buffer(&self.input, 0, bytemuck::bytes_of(&impacts));
		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("water interactions"),
			timestamp_writes: profiler.and_then(|p| p.compute_pass_timestamps("water_waves")),
		});
		pass.set_pipeline(&self.pipeline);

		for i in 0..steps {
			pass.set_bind_group(0, &self.groups[self.index][usize::from(i != 0)], &[]);
			pass.dispatch_workgroups(field.side / 8, field.side / 8, 1);
			self.index = 1 - self.index;
		}
	}
}
