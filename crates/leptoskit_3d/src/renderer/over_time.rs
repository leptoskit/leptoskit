//! Anti-aliasing over time: one sample for each pixel, in another place in
//! every frame, mixed with the frames before.
//!
//! [`OverTime`] owns what outlives a frame: the last pictures, and where the
//! camera was. Each frame it says how far to shift the view, then draws where
//! everything was in the last frame ([`MOTION_FORMAT`]), and last mixes the new
//! picture into the old one. `docs/agents/3d.md` says what an upscaler would
//! take from here.

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

use std::sync::Arc;

use glam::DMat4;
use glam::DVec4;
use glam::Mat3;
use glam::Mat4;
use glam::Vec2;
use glam::Vec3;

use super::GlobalsUniform;
use super::NONE;
use super::ViewParams;
use super::adapting::Adapting;
use super::moved::Moved;
use super::scene_texture;
use crate::compute_skin::DeformedFrame;
use crate::gpu::Gpu;
use crate::gpu::Variant;
use crate::gpu::texture_entry;
use crate::gpu::uniform_entry;
use crate::graph::GpuTimestampProfiler;
use crate::screen_space::halton_offset;
use crate::upload::DEPTH_FORMAT;
use crate::upload::GpuAsset;
use crate::upload::Growable;
use crate::world::Settings;

/// Where what a pixel shows was in the last frame, in pixels from here.
pub(super) const MOTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// How many places in a pixel are sampled before they come round again. A
/// picture of a scene that stands still is finished after as many frames.
pub(super) const PLACES: u32 = 64;
/// How many frames the past counts for while anything moves.
const MOVING_FRAMES: f32 = 15.0;
/// What is left of that in the first frame that nothing moved in.
const SETTLING_FRAMES: f32 = 4.0;

/// How far patterns move on in each frame: by the golden ratio, whose steps never
/// bunch up.
pub(super) const GOLDEN: f32 = 0.618_034;

/// The least turn that is a cut, 20 degrees: 1200 degrees in a second, at 60 frames in
/// one.
const CUT_TURN: f32 = 0.348_166;
const CUT_METRES: f32 = 2.0;
const CUT_ZOOM: f32 = 1.25;

/// `view`, with its picture shifted by `offset` pixels, right and down.
pub(super) fn shifted(view: &ViewParams, offset: Vec2) -> ViewParams {
	let [_, _, width, height] = view.viewport;
	let shift = Vec3::new(2.0 * offset.x / width, -2.0 * offset.y / height, 0.0);

	ViewParams {
		projection: Mat4::from_translation(shift) * view.projection,
		..*view
	}
}

/// A model's matrix, as its instance record has it.
pub(super) type Matrix = [[f32; 4]; 4];

/// What the last bits of a motion's two halves say of what the pixel shows: that
/// it moved by itself, x, and still does, y.
const MOVES: u32 = 0x0001_0001;
const RESTS: u32 = 0x0000_0001;

/// One part that moved by itself, and how it was in the last frame.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct MovedRecord {
	pub model: Matrix,
	/// The rows of last frame's matrix.
	pub last: [[f32; 4]; 3],
	/// The first texels of its joints and its morphs, then the same for the last
	/// frame.
	pub params: [u32; 4],
	/// [`MOVES`], [`RESTS`] in the first frame after, and then nothing.
	pub marks: u32,
}

impl MovedRecord {
	pub fn new(model: Matrix, last: Matrix, params: [u32; 4]) -> Self {
		let rests = model == last && params == [NONE; 4];
		let marks = if rests { RESTS } else { MOVES };
		let last = Mat4::from_cols_array_2d(&last);

		Self {
			model,
			last: [0, 1, 2].map(|row| last.row(row).to_array()),
			params,
			marks,
		}
	}

	/// The same part in the next frame, if it stays as it is.
	pub fn at_rest(&self) -> Self {
		let [joints, morph, ..] = self.params;
		let marks = if self.moves() { RESTS } else { 0 };

		Self {
			params: [joints, morph, joints, morph],
			marks,
			..Self::new(self.model, self.model, self.params)
		}
	}

	pub fn moves(&self) -> bool {
		self.marks == MOVES
	}
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct MotionUniform {
	to_last: [[f32; 4]; 4],
	last_view_projection: [[f32; 4]; 4],
	water: [f32; 4],
	shift_size: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ResolveUniform {
	size: [f32; 4],
	params: [f32; 4],
}

/// The frame that is being drawn.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
	/// How far its picture is shifted, in pixels.
	pub shift: Vec2,
	/// Which of the [`PLACES`] that is.
	pub index: u32,
	/// Whether it has no past.
	pub is_first: bool,
	/// For patterns that differ between frames, from 0 to 1.
	pub phase: f32,
	view: ViewParams,
	view_projection: Mat4,
	size: [f32; 2],
}

/// What a frame's pass left behind, and what it was drawn with.
pub(super) struct Drawn<'a> {
	/// Its linear colour, before exposure.
	pub picture: &'a wgpu::TextureView,
	/// Its depth, unless that is in [`OverTime::depth`].
	pub depth: Option<wgpu::TextureView>,
	/// How high its water stands, if it has any.
	pub water: Option<f32>,
	pub globals: &'a wgpu::BindGroup,
	pub moved: &'a Moved,
	pub assets: &'a [Arc<GpuAsset>],
	pub morph_sums: &'a wgpu::BindGroup,
	pub deformed: Option<&'a DeformedFrame<'a>>,
	pub exposure: f32,
	/// Whether anything in it differs from the last one.
	pub is_new: bool,
	/// Whether everything is drawn, also what is as the last frame left it.
	pub anew: bool,
}

/// What decides how a frame looks besides its parts, and where it's seen from.
#[derive(Default)]
struct Look {
	settings: Settings,
	globals: GlobalsUniform,
	/// How often the scene's textures were replaced, and whether there are shadow
	/// maps.
	resources: (u64, bool),
}

/// The sides of a part that nobody sees: of one with two sides, of most, and of
/// a mirrored one. Leaving them out halves what a person costs.
pub(super) const HIDDEN: [Option<wgpu::Face>; 3] =
	[None, Some(wgpu::Face::Back), Some(wgpu::Face::Front)];

/// Which of [`HIDDEN`] a part has.
pub(super) fn hidden_side(variant: Variant) -> usize {
	match (variant.double_sided, variant.mirrored) {
		(true, _) => 0,
		(false, false) => 1,
		(false, true) => 2,
	}
}

/// The textures of one size.
struct Textures {
	size: [u32; 2],
	depth: wgpu::TextureView,
	motion: wgpu::TextureView,
	pictures: [wgpu::TextureView; 2],
}

/// Its pipelines, which every scene on a device could share.
struct Pipelines {
	motion_layout: wgpu::BindGroupLayout,
	resolve_layout: wgpu::BindGroupLayout,
	camera: wgpu::RenderPipeline,
	/// Static parts, skinned parts, then pre-deformed compute-skinned parts, for each of [`HIDDEN`].
	moved: [[wgpu::RenderPipeline; 3]; 3],
	resolve: wgpu::RenderPipeline,
	/// A sampler that blends texels, then one that takes the nearest.
	samplers: [wgpu::Sampler; 2],
}

pub(super) struct OverTime {
	pipelines: Pipelines,
	motion_uniform: wgpu::Buffer,
	resolve_uniform: wgpu::Buffer,
	moved: Growable,
	textures: Option<Textures>,
	cached_motion_bg: Option<(wgpu::TextureView, wgpu::BindGroup)>,
	cached_resolve_bgs: [Option<(wgpu::TextureView, wgpu::TextureView, wgpu::BindGroup)>; 2],
	/// Whether the motion there is of a frame in which nothing moved.
	rests: bool,
	/// Which of the two pictures the last frame wrote.
	latest: usize,
	/// The last frame's view, unshifted, if its picture is still of use.
	last: Option<ViewParams>,
	look: Look,
	/// Frames drawn so far.
	count: u32,
	/// How many of them in a row had nothing new.
	still: u32,
}

impl OverTime {
	pub fn new(gpu: &Gpu) -> Self {
		let device = gpu.device();
		let uniform = |label, size| {
			device.create_buffer(&wgpu::BufferDescriptor {
				label: Some(label),
				size,
				usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
				mapped_at_creation: false,
			})
		};

		Self {
			pipelines: Pipelines::new(gpu),
			motion_uniform: uniform("leptoskit_3d motion", size_of::<MotionUniform>() as u64),
			resolve_uniform: uniform("leptoskit_3d over time", size_of::<ResolveUniform>() as u64),
			moved: Growable::new("leptoskit_3d moved parts", wgpu::BufferUsages::VERTEX),
			textures: None,
			cached_motion_bg: None,
			cached_resolve_bgs: [None, None],
			rests: false,
			latest: 0,
			last: None,
			look: Look::default(),
			count: 0,
			still: 0,
		}
	}

	/// Has the next frame start without a past.
	pub fn forget(&mut self) {
		self.last = None;
	}

	/// Starts a frame of `view`.
	pub fn begin(&mut self, gpu: &Gpu, view: &ViewParams) -> Frame {
		let [_, _, width, height] = view.viewport;
		let size = [width as u32, height as u32];

		if self.textures.as_ref().is_none_or(|kept| kept.size != size) {
			self.textures = Some(Textures::new(gpu, size));
			self.cached_motion_bg = None;
			self.cached_resolve_bgs = [None, None];
			self.rests = false;
			self.last = None;
		}

		self.last = self.last.filter(|last| !is_cut(last, view, 1.0));

		if self.last.is_none() {
			self.count = 0;
		}

		let index = self.count % PLACES;
		self.count = self.count.wrapping_add(1);

		Frame {
			shift: halton_offset(index),
			index,
			is_first: self.last.is_none(),
			phase: (index as f32 * GOLDEN).fract(),
			view: *view,
			view_projection: view.projection * view.view,
			size: [width, height],
		}
	}

	/// Takes on what a frame is drawn with, and returns whether the last one was
	/// drawn with anything else.
	pub fn relit(
		&mut self,
		settings: &Settings,
		globals: &GlobalsUniform,
		textures: u64,
		shadows: bool,
	) -> bool {
		// These follow the view, and each frame's shift.
		let globals = GlobalsUniform {
			view_projection: Default::default(),
			sky_rays: Default::default(),
			pattern: Default::default(),
			..*globals
		};
		let resources = (textures, shadows);
		let look = &mut self.look;

		if look.resources == resources && look.globals == globals && look.settings == *settings {
			return false;
		}

		look.settings.clone_from(settings);
		look.globals = globals;
		look.resources = resources;
		true
	}

	/// The scene's depth, which its pass writes.
	pub fn depth(&self) -> &wgpu::TextureView {
		&self.textures.as_ref().expect("a frame has begun").depth
	}

	/// Mixes the frame that was `drawn` into the ones before, and returns the
	/// result.
	pub fn mix(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		frame: &Frame,
		drawn: &Drawn<'_>,
		mut profiler: Option<&mut GpuTimestampProfiler>,
	) -> &wgpu::TextureView {
		let depth = drawn.depth.as_ref().unwrap_or(self.depth()).clone();
		let motion_profiler = profiler.as_deref_mut();
		self.record_motion(gpu, encoder, frame, drawn, &depth, motion_profiler);
		self.resolve(gpu, encoder, frame, drawn, &depth, profiler)
	}

	/// Draws where everything was in the last frame.
	///
	/// That is where it is now, while the view and the scene stand still. What is left
	/// then is what rounding makes of no motion, and what reads it takes all of that for
	/// none. So it stays as it is from one such frame to the next.
	fn record_motion(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		frame: &Frame,
		drawn: &Drawn<'_>,
		depth: &wgpu::TextureView,
		profiler: Option<&mut GpuTimestampProfiler>,
	) {
		let rests = drawn.water.is_none()
			&& drawn.moved.draws.is_empty()
			&& self.last.is_none_or(|last| last == frame.view);

		if std::mem::replace(&mut self.rests, rests) && rests && !drawn.anew {
			return;
		}

		let (device, queue) = (gpu.device(), gpu.queue());
		let last = self
			.last
			.map_or(frame.view_projection, |last| last.projection * last.view);
		// In 32 bits the way there and back would miss by a thousandth of a pixel.
		let to_last = last.as_dmat4() * inverse(&frame.view_projection);
		queue.write_buffer(
			&self.motion_uniform,
			0,
			bytemuck::bytes_of(&MotionUniform {
				to_last: to_last.as_mat4().to_cols_array_2d(),
				last_view_projection: last.to_cols_array_2d(),
				water: surface(drawn.water, &frame.view_projection),
				shift_size: [frame.shift.x, frame.shift.y, frame.size[0], frame.size[1]],
			}),
		);

		let Moved { records, draws, .. } = drawn.moved;

		if !records.is_empty() {
			self.moved
				.upload(device, queue, bytemuck::cast_slice(records));
		}

		let motion_hit = self
			.cached_motion_bg
			.as_ref()
			.is_some_and(|(cached_depth, _)| cached_depth == depth);

		if !motion_hit {
			let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
				label: Some("leptoskit_3d motion"),
				layout: &self.pipelines.motion_layout,
				entries: &[
					wgpu::BindGroupEntry {
						binding: 0,
						resource: self.motion_uniform.as_entire_binding(),
					},
					wgpu::BindGroupEntry {
						binding: 1,
						resource: wgpu::BindingResource::TextureView(depth),
					},
				],
			});
			self.cached_motion_bg = Some((depth.clone(), bg));
		}

		let inputs = &self.cached_motion_bg.as_ref().expect("cached above").1;
		let textures = self.textures.as_ref().expect("a frame has begun");
		let timestamps = profiler.and_then(|p| p.render_pass_timestamps("motion"));
		let mut pass = begin_pass(
			encoder,
			"leptoskit_3d motion",
			[&textures.motion],
			timestamps,
		);
		pass.set_bind_group(0, drawn.globals, &[0]);
		pass.set_bind_group(1, inputs, &[]);
		pass.set_pipeline(&self.pipelines.camera);
		pass.draw(0..3, 0..1);

		let Some(moved) = self.moved.buffer.as_ref().filter(|_| !draws.is_empty()) else {
			return;
		};

		pass.set_vertex_buffer(1, moved.slice(..));
		let mut state = MotionBindState::default();

		for (draw_idx, draw) in draws.iter().enumerate() {
			state.draw_part(&mut pass, &self.pipelines.moved, drawn, draw_idx, draw);
		}
	}

	/// Mixes by the exposure that `adapting` has, once the frame's own is written.
	pub fn expose(&self, encoder: &mut wgpu::CommandEncoder, adapting: &Adapting) {
		let exposure = std::mem::offset_of!(ResolveUniform, params) as u64;
		adapting.expose(encoder, &self.resolve_uniform, exposure);
	}

	/// Mixes what was `drawn` into the last picture, now that its motion is known.
	fn resolve(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		frame: &Frame,
		drawn: &Drawn<'_>,
		depth: &wgpu::TextureView,
		profiler: Option<&mut GpuTimestampProfiler>,
	) -> &wgpu::TextureView {
		self.still = if drawn.is_new || self.last != Some(frame.view) {
			0
		} else {
			self.still.saturating_add(1)
		};

		let textures = self.textures.as_ref().expect("a frame has begun");
		let [width, height] = frame.size;

		let most = match (self.last, self.still) {
			(None, _) => 0.0,
			(_, 0) => MOVING_FRAMES,
			(_, 1) => SETTLING_FRAMES,
			_ => f32::MAX,
		};

		if self.still <= PLACES {
			gpu.queue().write_buffer(
				&self.resolve_uniform,
				0,
				bytemuck::bytes_of(&ResolveUniform {
					size: [width, height, 1.0 / width, 1.0 / height],
					params: [
						drawn.exposure,
						most,
						f32::from(u8::from(self.still > 0)),
						f32::from(u8::from(drawn.moved.is_sudden)),
					],
				}),
			);

			let last = &textures.pictures[self.latest];
			let next = 1 - self.latest;
			let slot = &mut self.cached_resolve_bgs[self.latest];
			let hit = slot
				.as_ref()
				.is_some_and(|(pic, dep, _)| pic == drawn.picture && dep == depth);

			if !hit {
				let view = wgpu::BindingResource::TextureView;
				let entries = [
					wgpu::BindGroupEntry {
						binding: 0,
						resource: self.resolve_uniform.as_entire_binding(),
					},
					wgpu::BindGroupEntry {
						binding: 1,
						resource: view(drawn.picture),
					},
					wgpu::BindGroupEntry {
						binding: 2,
						resource: view(depth),
					},
					wgpu::BindGroupEntry {
						binding: 3,
						resource: view(&textures.motion),
					},
					wgpu::BindGroupEntry {
						binding: 4,
						resource: view(last),
					},
					wgpu::BindGroupEntry {
						binding: 5,
						resource: wgpu::BindingResource::Sampler(&self.pipelines.samplers[0]),
					},
					wgpu::BindGroupEntry {
						binding: 6,
						resource: wgpu::BindingResource::Sampler(&self.pipelines.samplers[1]),
					},
				];
				let bg = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
					label: Some("leptoskit_3d over time"),
					layout: &self.pipelines.resolve_layout,
					entries: &entries,
				});
				*slot = Some((drawn.picture.clone(), depth.clone(), bg));
			}

			let inputs = &slot.as_ref().expect("cached above").2;
			let timestamps = profiler.and_then(|p| p.render_pass_timestamps("over_time"));
			let mut pass = begin_pass(
				encoder,
				"leptoskit_3d over time",
				[&textures.pictures[next]],
				timestamps,
			);
			pass.set_pipeline(&self.pipelines.resolve);
			pass.set_bind_group(0, inputs, &[]);
			pass.draw(0..3, 0..1);
			drop(pass);
			self.latest = next;
		}

		self.last = Some(frame.view);
		&textures.pictures[self.latest]
	}

	/// Whether the picture would still get better if nothing changed.
	pub fn is_settling(&self) -> bool {
		self.still < PLACES
	}
}

/// Tracks redundant GPU state bindings across moved-part draws in one motion pass.
#[derive(Default)]
struct MotionBindState {
	pipe: Option<(usize, usize)>,
	morphs: Option<(usize, crate::morph_sums::MorphSource)>,
	asset: Option<usize>,
	vb0: Option<(usize, u64)>,
	vb2: Option<(usize, u64)>,
}

impl MotionBindState {
	fn draw_part(
		&mut self,
		pass: &mut wgpu::RenderPass<'_>,
		pipelines: &[[wgpu::RenderPipeline; 3]; 3],
		drawn: &Drawn<'_>,
		draw_idx: usize,
		draw: &super::Draw,
	) {
		let asset = &drawn.assets[draw.asset];
		let deformed_items = drawn
			.deformed
			.filter(|frame| frame.prev_buf.is_some())
			.and_then(|frame| frame.moved_items(draw_idx));

		if let (Some(frame), Some(prev_buf), Some(items)) = (
			drawn.deformed,
			drawn.deformed.and_then(|frame| frame.prev_buf),
			deformed_items,
		) {
			self.bind_pipeline(pass, pipelines, (hidden_side(draw.variant), 2));
			self.bind_asset(pass, draw.asset, asset);
			let indices = draw.first_index..draw.first_index + draw.index_count;
			self.draw_deformed(pass, frame, prev_buf, indices, items);
			return;
		}

		let skin = draw.skin_offset.zip(asset.skin.as_ref());
		self.bind_pipeline(
			pass,
			pipelines,
			(hidden_side(draw.variant), usize::from(skin.is_some())),
		);

		if self.morphs != Some((draw.asset, draw.morphs)) {
			pass.set_bind_group(2, asset.morphs(draw.morphs, drawn.morph_sums), &[]);
			self.morphs = Some((draw.asset, draw.morphs));
		}

		self.bind_asset(pass, draw.asset, asset);

		if self.vb0 != Some((draw.asset, draw.vertex_offset)) {
			pass.set_vertex_buffer(0, asset.vertices.slice(draw.vertex_offset..));
			self.vb0 = Some((draw.asset, draw.vertex_offset));
		}

		if let Some((offset, skin_buf)) = skin
			&& self.vb2 != Some((draw.asset, offset))
		{
			pass.set_vertex_buffer(2, skin_buf.slice(offset..));
			self.vb2 = Some((draw.asset, offset));
		}

		pass.draw_indexed(
			draw.first_index..draw.first_index + draw.index_count,
			0,
			draw.instances.clone(),
		);
	}

	fn bind_pipeline(
		&mut self,
		pass: &mut wgpu::RenderPass<'_>,
		pipelines: &[[wgpu::RenderPipeline; 3]; 3],
		key: (usize, usize),
	) {
		if self.pipe != Some(key) {
			pass.set_pipeline(&pipelines[key.0][key.1]);
			self.pipe = Some(key);
		}
	}

	fn bind_asset(&mut self, pass: &mut wgpu::RenderPass<'_>, asset_idx: usize, asset: &GpuAsset) {
		if self.asset != Some(asset_idx) {
			pass.set_index_buffer(asset.indices.slice(..), wgpu::IndexFormat::Uint32);
			self.asset = Some(asset_idx);
		}
	}

	fn draw_deformed(
		&mut self,
		pass: &mut wgpu::RenderPass<'_>,
		frame: &DeformedFrame<'_>,
		prev_buf: &wgpu::Buffer,
		indices: std::ops::Range<u32>,
		items: &[(u32, u32, u32)],
	) {
		let stride = size_of::<crate::asset::Vertex>() as u64;

		for &(cur_base, raw_prev_base, inst) in items {
			let prev_base = if frame.resting {
				cur_base
			} else {
				raw_prev_base
			};

			if cur_base == prev_base {
				self.bind_deformed_whole(pass, frame.cur_buf, prev_buf);
				pass.draw_indexed(indices.clone(), cur_base as i32, inst..inst + 1);
				continue;
			}

			let cur_off = u64::from(cur_base) * stride;
			let prev_off = u64::from(prev_base) * stride;
			pass.set_vertex_buffer(0, frame.cur_buf.slice(cur_off..));
			pass.set_vertex_buffer(2, prev_buf.slice(prev_off..));
			self.vb0 = Some((usize::MAX, cur_off));
			self.vb2 = Some((usize::MAX, prev_off));
			pass.draw_indexed(indices.clone(), 0, inst..inst + 1);
		}
	}

	fn bind_deformed_whole(
		&mut self,
		pass: &mut wgpu::RenderPass<'_>,
		cur_buf: &wgpu::Buffer,
		prev_buf: &wgpu::Buffer,
	) {
		if self.vb0 != Some((usize::MAX, 0)) {
			pass.set_vertex_buffer(0, cur_buf.slice(..));
			self.vb0 = Some((usize::MAX, 0));
		}

		if self.vb2 != Some((usize::MAX, 0)) {
			pass.set_vertex_buffer(2, prev_buf.slice(..));
			self.vb2 = Some((usize::MAX, 0));
		}
	}
}

/// The plane at the height of `level` in the clip space of `view_projection`, so
/// that a dot product with x, y, and 1 gives its depth there.
fn surface(level: Option<f32>, view_projection: &Mat4) -> [f32; 4] {
	let Some(level) = level else {
		return [0.0, 0.0, 0.0, 2.0];
	};
	let above = DVec4::new(0.0, 1.0, 0.0, -f64::from(level));
	let plane = inverse(view_projection).transpose() * above;
	(plane / -plane.z).as_vec4().to_array()
}

/// Whether the camera jumped from `last` to `now`. A cut in a film turns it, moves
/// it, or zooms by so much that both pictures look meant. A camera that moves
/// doesn't come that far in one frame, or in `frames` of them.
pub(super) fn is_cut(last: &ViewParams, now: &ViewParams, frames: f32) -> bool {
	let between = last.view * now.view.inverse();
	let turn = Mat3::from_mat4(between);
	let cosine = (turn.x_axis.x + turn.y_axis.y + turn.z_axis.z - 1.0) * 0.5;
	let zoomed = last.projection.y_axis.y / now.projection.y_axis.y;

	cosine < (CUT_TURN * frames).cos()
		|| between.w_axis.truncate().length() > CUT_METRES * frames
		|| !(1.0 / CUT_ZOOM..=CUT_ZOOM).contains(&zoomed)
}

fn inverse(matrix: &Mat4) -> DMat4 {
	matrix.as_dmat4().inverse()
}

pub(super) fn begin_pass<'a, const N: usize>(
	encoder: &'a mut wgpu::CommandEncoder,
	label: &str,
	targets: [&wgpu::TextureView; N],
	timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) -> wgpu::RenderPass<'a> {
	encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
		label: Some(label),
		color_attachments: &targets.map(|view| {
			Some(wgpu::RenderPassColorAttachment {
				view,
				depth_slice: None,
				resolve_target: None,
				ops: wgpu::Operations {
					load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
					store: wgpu::StoreOp::Store,
				},
			})
		}),
		timestamp_writes,
		..wgpu::RenderPassDescriptor::default()
	})
}

impl Textures {
	fn new(gpu: &Gpu, size: [u32; 2]) -> Self {
		let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
		let texture = |format| scene_texture(gpu.device(), size, format, usage);

		Self {
			size,
			depth: texture(DEPTH_FORMAT),
			motion: texture(MOTION_FORMAT),
			pictures: [texture(COLOR_FORMAT), texture(COLOR_FORMAT)],
		}
	}
}

impl Pipelines {
	fn new(gpu: &Gpu) -> Self {
		use wgpu::ShaderStages as S;
		use wgpu::TextureSampleType as T;
		use wgpu::TextureViewDimension as D;

		let device = gpu.device();
		let shared = gpu.shared();
		let depth = |binding| texture_entry(binding, S::FRAGMENT, T::Depth, D::D2);
		let color = |binding, filterable| {
			texture_entry(binding, S::FRAGMENT, T::Float { filterable }, D::D2)
		};
		let layout = |label, entries: &[_]| {
			device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
				label: Some(label),
				entries,
			})
		};

		let motion_layout = layout(
			"leptoskit_3d motion",
			&[uniform_entry(0, S::VERTEX | S::FRAGMENT, false), depth(1)],
		);
		let resolve_layout = layout(
			"leptoskit_3d over time",
			&[
				uniform_entry(0, S::FRAGMENT, false),
				color(1, false),
				depth(2),
				color(3, false),
				color(4, true),
				crate::gpu::sampler_entry(5),
				wgpu::BindGroupLayoutEntry {
					ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
					..crate::gpu::sampler_entry(6)
				},
			],
		);

		let module = |label, source: String| {
			device.create_shader_module(wgpu::ShaderModuleDescriptor {
				label: Some(label),
				source: wgpu::ShaderSource::Wgsl(source.into()),
			})
		};
		let motion = module("leptoskit_3d motion", crate::shader::motion_source());
		let resolve = module(
			"leptoskit_3d over time",
			include_str!("../over_time.wgsl").to_owned(),
		);

		let pipeline = |label,
		                groups: &[Option<&wgpu::BindGroupLayout>],
		                shader: &wgpu::ShaderModule,
		                [vertex, fragment]: [&str; 2],
		                buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
		                cull_mode,
		                format| {
			device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
				label: Some(label),
				layout: Some(
					&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
						label: Some(label),
						bind_group_layouts: groups,
						immediate_size: 0,
					}),
				),
				vertex: wgpu::VertexState {
					module: shader,
					entry_point: Some(vertex),
					compilation_options: wgpu::PipelineCompilationOptions::default(),
					buffers,
				},
				primitive: wgpu::PrimitiveState {
					cull_mode,
					..wgpu::PrimitiveState::default()
				},
				depth_stencil: None,
				multisample: wgpu::MultisampleState::default(),
				fragment: Some(wgpu::FragmentState {
					module: shader,
					entry_point: Some(fragment),
					compilation_options: wgpu::PipelineCompilationOptions::default(),
					targets: &[Some(format)],
				}),
				multiview_mask: None,
				cache: None,
			})
		};

		let shapes = [
			Some(&shared.globals_layout),
			Some(&motion_layout),
			Some(&shared.morph_layout),
		];
		let moved = |vertex, buffers: &[_], hidden| {
			pipeline(
				"leptoskit_3d moved part",
				&shapes,
				&motion,
				[vertex, "fs_moved"],
				buffers,
				hidden,
				MOTION_FORMAT.into(),
			)
		};

		Self {
			camera: pipeline(
				"leptoskit_3d camera motion",
				&shapes[..2],
				&motion,
				["vs_camera", "fs_camera"],
				&[],
				None,
				MOTION_FORMAT.into(),
			),
			moved: HIDDEN.map(|hidden| {
				let [position, instance, skin] =
					crate::gpu::moved_vertex_layouts::<MovedRecord>().map(Some);
				let deformed = crate::gpu::moved_deformed_vertex_layouts::<MovedRecord>().map(Some);
				let skinned = [position.clone(), instance.clone(), skin];
				[
					moved("vs_moved", &[position, instance], hidden),
					moved("vs_moved_skinned", &skinned, hidden),
					pipeline(
						"leptoskit_3d moved deformed",
						&shapes[..2],
						&motion,
						["vs_moved_deformed", "fs_moved"],
						&deformed,
						hidden,
						MOTION_FORMAT.into(),
					),
				]
			}),
			resolve: pipeline(
				"leptoskit_3d over time",
				&[Some(&resolve_layout)],
				&resolve,
				["vs_whole", "fs_resolve"],
				&[],
				None,
				COLOR_FORMAT.into(),
			),
			motion_layout,
			resolve_layout,
			samplers: [wgpu::FilterMode::Linear, wgpu::FilterMode::Nearest].map(|filter| {
				device.create_sampler(&wgpu::SamplerDescriptor {
					label: Some("leptoskit_3d over time"),
					mag_filter: filter,
					min_filter: filter,
					..wgpu::SamplerDescriptor::default()
				})
			}),
		}
	}
}
