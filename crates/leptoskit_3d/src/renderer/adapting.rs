//! Exposure that follows the light, for a scene with an
//! [`Adaptation`](crate::Adaptation).
//!
//! The exposure lives on the GPU and never comes back to the CPU, so that a browser
//! needs no wait and the first frame after a cut is right. When a picture is drawn,
//! [`Adapting::look`] has the meter look at it, and in the same pass takes a step
//! towards what the last picture asked for, for the next frame. After a cut, it goes
//! to what the new picture asks for at once.
//!
//! `adapting.wgsl` has the shaders. What they find is copied into the uniforms that
//! hold an exposure already, so no other shader knows of this.
//!
//! The meter remembers a second and a half, so that somebody who walks by, or a leaf in
//! the wind, doesn't move the exposure.

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

use glam::Vec3;
use glam::Vec4Swizzles as _;

use super::ViewParams;
use super::over_time::begin_pass;
use super::over_time::is_cut;
use super::scene_texture;
use crate::adaptation::Adaptation;
use crate::gpu::Gpu;
use crate::gpu::sampler_entry;
use crate::gpu::texture_entry;
use crate::gpu::uniform_entry;
use crate::graph::GpuTimestampProfiler;

/// Every GPU can draw to this one, WebGL2's too, and it holds floats exactly.
const BITS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;
/// Texels of the meter, each with four cells: `TEXELS` in `adapting.wgsl`.
const TEXELS: [u32; 2] = [8, 5];
/// Where the bindings of a picture begin in `adapting.wgsl`, after the uniform, the last
/// exposure, and the cells.
const PICTURE: u32 = 8;
/// How many pictures the meter knows: the last, and those that it remembers.
const KNOWN: usize = 6;
/// Seconds between those that it remembers. A cell counts as most of them say, which
/// is three of five, so what is over within twice this is not noticed. At 1.4 m/s,
/// somebody half a metre wide covers a place for 0.36 s.
const APART: f32 = 0.3;
/// Where each of the uniforms begins.
const STRIDE: u32 = 256;
/// How often a picture is drawn before one that is shown, after a cut, where only a
/// finished picture can be metered. The first is as dark as the last exposure makes
/// it, which 8 bits may not tell from black, so there is a second.
pub(super) const REHEARSALS: usize = 2;

/// How much of the picture's height a metre has to fill at the point, for that to
/// begin to count, and to count in full. In a wide view a person is a small part, and
/// the sky behind should not change for them.
const CLOSE: [f32; 2] = [0.25, 0.5];

/// The longest frame, in frames of a 60th of a second, that makes room for a faster
/// turn. A place that loads after a cut holds up a frame too.
const LONGEST: f32 = 4.0;

/// The scene's own exposure, and what else decides how a frame is metered.
#[derive(Clone, Copy, Debug)]
pub(super) struct Metered {
	pub settings: Adaptation,
	/// What the scene multiplies its light by.
	pub exposure: f32,
	pub holds: Holds,
}

/// What a picture that can be metered holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Holds {
	/// Linear light, before exposure.
	Light = 0,
	/// Linear colours for a screen, after exposure and the tone curve.
	Shown = 1,
	/// The same in sRGB's steps.
	Encoded = 2,
}

/// How far the exposure goes towards what the meter asks for: one uniform for each.
#[derive(Clone, Copy)]
enum Step {
	/// As far as the time since the last frame allows.
	Follow,
	/// All the way.
	Cut,
	/// Nowhere. Only the scene's own exposure has changed.
	Stay,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct AdaptingUniform {
	range: [f32; 4],
	pace: [f32; 4],
	place: [f32; 4],
	holds: u32,
	_unused: [u32; 3],
}

/// What outlives a frame.
pub(super) struct Adapting {
	passes: Passes,
	/// An [`AdaptingUniform`] for each [`Step`].
	uniform: wgpu::Buffer,
	cells: Cells,
	/// The exposure of the next picture, as the shaders left it in the first texel,
	/// and the one before.
	exposures: [wgpu::TextureView; 2],
	/// The one that this frame is shown with, to copy from.
	exposure: wgpu::Buffer,
	/// What the scene's own exposure was. None before the first frame.
	own: Option<f32>,
	/// What the scene is drawn into where its target cannot be read.
	picture: Option<(PictureKey, wgpu::TextureView)>,
	/// What the last frame saw. None before the first, and for a cut.
	last: Option<ViewParams>,
	/// Seconds since the last frame.
	elapsed: f32,
	/// Seconds until it has surely arrived, if nothing changes.
	left: f32,
}

/// What the meter saw in the last picture, and in some before that.
struct Cells {
	/// The last picture, then the remembered ones, the newest first, and at the end
	/// the target for the next.
	textures: [wgpu::TextureView; KNOWN + 1],
	remembered: usize,
	/// Seconds since the last one was remembered.
	age: f32,
}

type PictureKey = ([u32; 2], wgpu::TextureFormat);

struct Passes {
	module: wgpu::ShaderModule,
	/// What a pass that reads a picture is given.
	picture: Layout,
	meter: wgpu::RenderPipeline,
	/// What a step without one is given.
	cells: Layout,
	step: wgpu::RenderPipeline,
	/// Shows the picture on a target of this format.
	show: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
	sampler: wgpu::Sampler,
}

struct Layout {
	inputs: wgpu::BindGroupLayout,
	pipeline: wgpu::PipelineLayout,
}

impl Cells {
	fn new(device: &wgpu::Device) -> Self {
		let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

		Self {
			textures: std::array::from_fn(|_| scene_texture(device, TEXELS, BITS, usage)),
			remembered: 0,
			age: 0.0,
		}
	}

	/// The last picture, and those before it. Before the first, all was as it was then.
	fn known(&self) -> [&wgpu::TextureView; KNOWN] {
		std::array::from_fn(|ago| &self.textures[ago.min(self.remembered)])
	}

	fn target(&self) -> &wgpu::TextureView {
		&self.textures[KNOWN]
	}

	/// Goes on once the target is drawn, `elapsed` seconds after the last. The last is
	/// remembered if the one before it is old enough.
	fn advance(&mut self, elapsed: f32) {
		self.age += elapsed;

		if self.age >= APART {
			self.age = 0.0;
			self.remembered = (self.remembered + 1).min(KNOWN - 1);
			self.textures.rotate_right(1);
		} else {
			self.textures.swap(0, KNOWN);
		}
	}

	fn forget(&mut self) {
		self.remembered = 0;
		self.age = 0.0;
	}
}

impl Adapting {
	pub fn new(gpu: &Gpu) -> Self {
		use wgpu::TextureUsages as U;

		let device = gpu.device();
		let buffer = |size, usage| {
			device.create_buffer(&wgpu::BufferDescriptor {
				label: Some("leptoskit_3d adapting"),
				size,
				usage: usage | wgpu::BufferUsages::COPY_DST,
				mapped_at_creation: false,
			})
		};

		Self {
			passes: Passes::new(device),
			uniform: buffer(u64::from(STRIDE) * 3, wgpu::BufferUsages::UNIFORM),
			cells: Cells::new(device),
			exposures: [(); 2].map(|()| {
				let usage = U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC;
				scene_texture(device, TEXELS, BITS, usage)
			}),
			exposure: buffer(16, wgpu::BufferUsages::COPY_SRC),
			own: None,
			picture: None,
			last: None,
			elapsed: 0.0,
			left: 0.0,
		}
	}

	/// Moves time forward. `has_changed` says whether the scene did.
	pub fn advance(&mut self, elapsed: f32, has_changed: bool) {
		self.elapsed += elapsed;
		self.left = if has_changed {
			f32::MAX
		} else {
			self.left - elapsed
		};
	}

	/// Has the next frame begin with what its own picture asks for.
	pub fn cut(&mut self) {
		self.last = None;
	}

	/// Whether a frame of `view` starts anew, and does not follow the last.
	pub fn is_cut(&self, view: &ViewParams) -> bool {
		let frames = (self.elapsed * 60.0).clamp(1.0, LONGEST);
		self.last.is_none_or(|last| is_cut(&last, view, frames))
	}

	/// Whether the exposure still moves if nothing changes.
	pub fn is_settling(&self) -> bool {
		self.left > 0.0
	}

	/// Gives the frame its exposure, before anything of `view` is drawn. Returns
	/// whether that follows a cut.
	pub fn begin(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		metered: &Metered,
		view: &ViewParams,
	) -> bool {
		let is_cut = self.is_cut(view);

		if is_cut {
			self.elapsed = 0.0;
			self.cells.forget();
		}

		let settings = &metered.settings;
		let slower = settings.opening.max(settings.closing);
		self.left = self.left.min(3.0 * slower + APART * KNOWN as f32);
		self.write(gpu, metered, view);

		// The last step was for the old one.
		if self.own.replace(metered.exposure) != Some(metered.exposure) {
			self.step(gpu, encoder, Step::Stay, None);
		}

		self.copy(encoder);
		is_cut
	}

	/// Writes the uniforms of a frame.
	fn write(&self, gpu: &Gpu, metered: &Metered, view: &ViewParams) {
		let settings = &metered.settings;
		// An exponential is 95% of the way there after three times its constant.
		let share = |seconds: f32| {
			if seconds > 0.0 {
				-(-3.0 * self.elapsed / seconds).exp_m1()
			} else {
				1.0
			}
		};
		let [_, _, width, height] = view.viewport;
		let (point, counts) = point_in(settings, view);
		let steps = [
			(
				Step::Follow,
				[settings.opening, settings.closing].map(share),
			),
			(Step::Cut, [1.0; 2]),
			(Step::Stay, [0.0; 2]),
		];

		for (step, [up, down]) in steps {
			let uniform = AdaptingUniform {
				range: [
					settings.band[0],
					settings.band[1],
					settings.limits[0],
					settings.limits[1],
				],
				pace: [settings.follow, up, down, metered.exposure],
				place: [point.x, point.y, counts, width / height],
				holds: metered.holds as u32,
				_unused: [0; 3],
			};
			let offset = u64::from(step as u32 * STRIDE);
			gpu.queue()
				.write_buffer(&self.uniform, offset, bytemuck::bytes_of(&uniform));
		}
	}

	/// Has the meter look at the `picture` of the frame that has begun, and takes the
	/// step for the next. With `settles`, the exposure goes to what this one asks for,
	/// and is there at once.
	pub fn look(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		picture: &wgpu::TextureView,
		settles: bool,
		mut profiler: Option<&mut GpuTimestampProfiler>,
	) {
		let inputs = self.inputs(gpu, Some(picture));
		let targets = [self.cells.target(), &self.exposures[1]];
		let timestamps = profiler
			.as_deref_mut()
			.and_then(|p| p.render_pass_timestamps("exposure"));
		let mut pass = begin_pass(encoder, "leptoskit_3d meter", targets, timestamps);
		pass.set_pipeline(&self.passes.meter);
		pass.set_bind_group(0, &inputs, &[Step::Follow as u32 * STRIDE]);
		pass.draw(0..3, 0..1);
		drop(pass);
		self.exposures.swap(0, 1);
		self.cells.advance(std::mem::take(&mut self.elapsed));

		if settles {
			self.step(gpu, encoder, Step::Cut, profiler);
			self.copy(encoder);
		}
	}

	/// Takes a step without a look at a picture.
	fn step(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		step: Step,
		profiler: Option<&mut GpuTimestampProfiler>,
	) {
		let inputs = self.inputs(gpu, None);
		let targets = [&self.exposures[1]];
		let timestamps = profiler.and_then(|p| p.render_pass_timestamps("exposure_cut"));
		let mut pass = begin_pass(encoder, "leptoskit_3d exposure", targets, timestamps);
		pass.set_pipeline(&self.passes.step);
		pass.set_scissor_rect(0, 0, 1, 1);
		pass.set_bind_group(0, &inputs, &[step as u32 * STRIDE]);
		pass.draw(0..3, 0..1);
		drop(pass);
		self.exposures.swap(0, 1);
	}

	/// What a pass is given, with a `picture` or without.
	fn inputs(&self, gpu: &Gpu, picture: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
		use wgpu::BindingResource as R;

		let uniform = R::Buffer(wgpu::BufferBinding {
			buffer: &self.uniform,
			offset: 0,
			size: wgpu::BufferSize::new(size_of::<AdaptingUniform>() as u64),
		});
		let last = R::TextureView(&self.exposures[0]);
		let cells = self.cells.known().map(R::TextureView);
		let picture = picture.map(|view| [R::TextureView(view), R::Sampler(&self.passes.sampler)]);
		let layout = match picture {
			Some(_) => &self.passes.picture,
			None => &self.passes.cells,
		};
		let entries: Vec<_> = [uniform, last]
			.into_iter()
			.chain(cells)
			.chain(picture.into_iter().flatten())
			.zip(0..)
			.map(|(resource, binding)| wgpu::BindGroupEntry { binding, resource })
			.collect();
		gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d adapting"),
			layout: &layout.inputs,
			entries: &entries,
		})
	}

	fn copy(&self, encoder: &mut wgpu::CommandEncoder) {
		encoder.copy_texture_to_buffer(
			self.exposures[0].texture().as_image_copy(),
			wgpu::TexelCopyBufferInfo {
				buffer: &self.exposure,
				layout: wgpu::TexelCopyBufferLayout::default(),
			},
			wgpu::Extent3d::default(),
		);
	}

	/// The frame that `view` saw is drawn, and the next one goes on from it.
	pub fn finish(&mut self, view: &ViewParams) {
		self.last = Some(*view);
	}

	/// The exposure on the GPU, as four floats: what to multiply the scene's own by,
	/// the product, the stops, and what the meter read.
	pub fn exposure(&self) -> &wgpu::Buffer {
		&self.exposure
	}

	/// Puts the whole exposure at `offset` of a uniform.
	pub fn expose(&self, encoder: &mut wgpu::CommandEncoder, uniform: &wgpu::Buffer, offset: u64) {
		encoder.copy_buffer_to_buffer(&self.exposure, 4, uniform, offset, 4);
	}

	/// What to draw the scene into where its target, of the same `size` and `format`,
	/// cannot be read.
	pub fn picture(
		&mut self,
		gpu: &Gpu,
		size: [u32; 2],
		format: wgpu::TextureFormat,
	) -> wgpu::TextureView {
		let key = (size, format);

		if let Some((_, picture)) = self.picture.as_ref().filter(|(kept, _)| *kept == key) {
			return picture.clone();
		}

		let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
		let picture = scene_texture(gpu.device(), size, format, usage);
		self.picture = Some((key, picture.clone()));
		picture
	}

	/// Shows that picture on its `target`.
	pub fn show(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		target: &wgpu::TextureView,
	) {
		let Some(((_, format), picture)) = &self.picture else {
			return;
		};
		let inputs = self.inputs(gpu, Some(picture));
		let pipeline = self.passes.show(gpu.device(), *format);
		let mut pass = begin_pass(encoder, "leptoskit_3d metered picture", [target], None);
		pass.set_pipeline(pipeline);
		pass.set_bind_group(0, &inputs, &[0]);
		pass.draw(0..3, 0..1);
	}
}

/// Where the point of `settings` is in the picture of `view`, from its top left
/// corner, and how much it counts there.
fn point_in(settings: &Adaptation, view: &ViewParams) -> (glam::Vec2, f32) {
	let Some(point) = settings.point else {
		return (glam::Vec2::ZERO, 0.0);
	};
	let clip = view.projection * view.view * Vec3::from(point).extend(1.0);

	if clip.w <= 0.0 {
		return (glam::Vec2::ZERO, 0.0);
	}

	let at = clip.xy() / clip.w * glam::Vec2::new(0.5, -0.5) + 0.5;
	let metre = view.projection.y_axis.y.abs() / clip.w * 0.5;
	let close = ((metre - CLOSE[0]) / (CLOSE[1] - CLOSE[0])).clamp(0.0, 1.0);
	let share = settings.point_share * close * close * (3.0 - 2.0 * close);
	// Far outside the picture there is nothing to count anyway.
	(
		at.clamp(glam::Vec2::splat(-9.0), glam::Vec2::splat(9.0)),
		share,
	)
}

impl Layout {
	/// For a pass that is given the uniform, the last exposure, the cells, and what
	/// `others` say.
	fn new(device: &wgpu::Device, others: &[wgpu::BindGroupLayoutEntry]) -> Self {
		use wgpu::ShaderStages as S;

		let bits = |binding| {
			let kind = wgpu::TextureSampleType::Uint;
			texture_entry(binding, S::FRAGMENT, kind, wgpu::TextureViewDimension::D2)
		};
		let mut entries = vec![uniform_entry(0, S::FRAGMENT, true)];
		entries.extend((1..PICTURE).map(bits));
		entries.extend(others);
		let inputs = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d adapting"),
			entries: &entries,
		});
		let pipeline = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d adapting"),
			bind_group_layouts: &[Some(&inputs)],
			immediate_size: 0,
		});
		Self { inputs, pipeline }
	}
}

impl Passes {
	fn new(device: &wgpu::Device) -> Self {
		let picture = texture_entry(
			PICTURE,
			wgpu::ShaderStages::FRAGMENT,
			wgpu::TextureSampleType::Float { filterable: true },
			wgpu::TextureViewDimension::D2,
		);
		let picture = Layout::new(device, &[picture, sampler_entry(PICTURE + 1)]);
		let cells = Layout::new(device, &[]);
		let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d adapting"),
			source: wgpu::ShaderSource::Wgsl(include_str!("adapting.wgsl").into()),
		});

		Self {
			meter: pipeline(device, &picture, &module, "fs_meter", [BITS; 2]),
			step: pipeline(device, &cells, &module, "fs_step", [BITS]),
			show: None,
			sampler: device.create_sampler(&wgpu::SamplerDescriptor {
				label: Some("leptoskit_3d adapting"),
				mag_filter: wgpu::FilterMode::Linear,
				min_filter: wgpu::FilterMode::Linear,
				..wgpu::SamplerDescriptor::default()
			}),
			picture,
			cells,
			module,
		}
	}

	fn show(
		&mut self,
		device: &wgpu::Device,
		format: wgpu::TextureFormat,
	) -> &wgpu::RenderPipeline {
		if self.show.as_ref().is_none_or(|(kept, _)| *kept != format) {
			self.show = None;
		}

		let (_, show) = self.show.get_or_insert_with(|| {
			let show = pipeline(device, &self.picture, &self.module, "fs_show", [format]);
			(format, show)
		});
		show
	}
}

/// Draws `entry` over whole targets of these `formats`.
fn pipeline<const N: usize>(
	device: &wgpu::Device,
	layout: &Layout,
	module: &wgpu::ShaderModule,
	entry: &str,
	formats: [wgpu::TextureFormat; N],
) -> wgpu::RenderPipeline {
	device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: Some("leptoskit_3d adapting"),
		layout: Some(&layout.pipeline),
		vertex: wgpu::VertexState {
			module,
			entry_point: Some("vs_whole"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			buffers: &[],
		},
		primitive: wgpu::PrimitiveState::default(),
		depth_stencil: None,
		multisample: wgpu::MultisampleState::default(),
		fragment: Some(wgpu::FragmentState {
			module,
			entry_point: Some(entry),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			targets: &formats.map(|format| Some(format.into())),
		}),
		multiview_mask: None,
		cache: None,
	})
}
