//! Turns a sanitized scene into GPU-ready buffers and an ordered list of
//! draws, split into render passes wherever a layer starts or ends.

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::Pod;
use bytemuck::Zeroable;
use lyon_tessellation::BuffersBuilder;
use lyon_tessellation::FillOptions;
use lyon_tessellation::FillTessellator;
use lyon_tessellation::FillVertex;
use lyon_tessellation::StrokeOptions;
use lyon_tessellation::StrokeTessellator;
use lyon_tessellation::StrokeVertex;
use lyon_tessellation::VertexBuffers;
use lyon_tessellation::math::Box2D;
use lyon_tessellation::math::point;
use lyon_tessellation::path::Winding;
use lyon_tessellation::path::builder::BorderRadii;

use crate::model::*;

/// The most path vertices one frame keeps; paths past it are skipped.
pub(crate) const MAX_VERTICES: usize = 2_000_000;
/// Texels in one gradient ramp.
pub(crate) const RAMP_WIDTH: usize = 256;
/// Paints packed per row in the `Rgba32Float` paint texture (4 texels each =
/// 256 texels = 4096 bytes per row, matching `COPY_BYTES_PER_ROW_ALIGNMENT`).
pub(crate) const PAINTS_PER_ROW: usize = 64;
/// Texels occupied by one [`PaintRecord`] in the paint texture.
pub(crate) const PAINT_TEXELS: u32 = 4;
/// Width of the `Rgba32Float` paint texture in texels.
pub(crate) const PAINT_TEX_WIDTH: u32 = PAINTS_PER_ROW as u32 * PAINT_TEXELS;

/// Maximum cached tessellated paths kept in one [`TessellatorPool`].
const MAX_CACHE_ENTRIES: usize = 1_024;
/// Maximum total cached local vertices kept in one [`TessellatorPool`].
const MAX_CACHE_VERTICES: usize = 256_000;
/// Largest single tessellation eligible for caching, preventing one huge path
/// from thrashing the rest of the cache.
const MAX_CACHED_PATH_VERTICES: usize = 8_192;

/// One rounded rectangle or box shadow; see `QuadIn` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Instance {
	pub rect: [f32; 4],
	pub radii: [f32; 4],
	pub m0: [f32; 4],
	pub m1: [f32; 4],
	pub params: [f32; 4],
	pub color: [f32; 4],
	pub paint: [u32; 4],
}

/// One tessellated path vertex; see `MeshIn` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct MeshVertex {
	pub pos: [f32; 2],
	pub local: [f32; 2],
	pub paint: u32,
}

/// One fill stored as four `Rgba32Float` texels in the universal paint
/// texture; see `paint()` in `shader.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct PaintRecord {
	/// `[kind, ramp_row, flags, extra]`
	pub header: [f32; 4],
	/// Premultiplied solid RGBA colour.
	pub color: [f32; 4],
	/// Gradient geometry: linear `(start.xy, dir/len².xy)` or radial
	/// `(center.xy, 1/r, 0)`.
	pub geom: [f32; 4],
	/// Reserved for extended gradient/pattern parameters.
	pub extra: [f32; 4],
}

impl PaintRecord {
	#[cfg(test)]
	pub(crate) fn kind(&self) -> u32 {
		self.header[0].round() as u32
	}

	#[cfg(test)]
	pub(crate) fn row(&self) -> u32 {
		self.header[1].round() as u32
	}
}

/// One layer composite quad instance; see `CompositeIn` in `shader.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct CompositeInstance {
	/// `[origin_x, origin_y, width, height]` in canvas device pixels.
	pub bounds: [f32; 4],
	pub opacity: f32,
	pub _pad: [f32; 3],
}

/// An integer device-pixel scissor rectangle in canvas space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ScissorRect {
	pub x: u32,
	pub y: u32,
	pub w: u32,
	pub h: u32,
}

impl ScissorRect {
	pub(crate) const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
		Self { x, y, w, h }
	}

	pub(crate) const fn is_empty(self) -> bool {
		self.w == 0 || self.h == 0
	}

	pub(crate) fn intersect(self, other: Self) -> Self {
		let x0 = self.x.max(other.x);
		let y0 = self.y.max(other.y);
		let x1 = self
			.x
			.saturating_add(self.w)
			.min(other.x.saturating_add(other.w));
		let y1 = self
			.y
			.saturating_add(self.h)
			.min(other.y.saturating_add(other.h));
		if x1 <= x0 || y1 <= y0 {
			Self::default()
		} else {
			Self {
				x: x0,
				y: y0,
				w: x1 - x0,
				h: y1 - y0,
			}
		}
	}
}

const KIND_FILL: f32 = 0.0;
const KIND_SHADOW: f32 = 1.0;

/// One draw call.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Draw {
	/// Instances of the quad pipeline.
	Quads(Range<u32>),
	/// Indices of a path mesh.
	Mesh(Range<u32>),
	/// Indices of a clip shape that raises the stencil inside it.
	ClipPush(Range<u32>),
	/// Indices of a clip shape that lowers the stencil inside it again.
	ClipPop(Range<u32>),
	/// Blends the finished layer at `level` into its parent, using the
	/// [`CompositeInstance`] at `instance`.
	Composite { level: usize, instance: u32 },
}

/// A draw, the stencil reference it tests against, and the hardware scissor
/// rect (in canvas device pixels) active during the draw.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Step {
	pub draw: Draw,
	pub stencil: u32,
	pub scissor: ScissorRect,
}

/// One render pass: into the target (level 0) or a clip-bounded layer's
/// texture, cleared first or continuing what was drawn before.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Segment {
	pub level: usize,
	pub clear: bool,
	/// Canvas device-pixel region covered by this pass's target (full canvas
	/// for level 0; tight scissor bounds for nested layers).
	pub bounds: ScissorRect,
	pub steps: Range<usize>,
}

/// Everything one scene uploads and draws.
#[derive(Default)]
pub(crate) struct Frame {
	pub instances: Vec<Instance>,
	pub mesh: VertexBuffers<MeshVertex, u32>,
	pub paints: Vec<PaintRecord>,
	/// Premultiplied RGBA8 ramps, [`RAMP_WIDTH`] texels a row.
	pub ramps: Vec<u8>,
	pub composites: Vec<CompositeInstance>,
	pub steps: Vec<Step>,
	pub segments: Vec<Segment>,
	/// Maximum `(width, height)` in device pixels required for each level
	/// (index 0 is the canvas target; indices `1..` are clip-bounded layers).
	pub level_extents: Vec<(u32, u32)>,
}

impl Frame {
	pub(crate) fn ramp_rows(&self) -> usize {
		self.ramps.len() / (RAMP_WIDTH * 4)
	}

	#[cfg(test)]
	pub(crate) fn levels(&self) -> usize {
		self.level_extents.len()
	}
}

/// Exact collision-free key for a cached local-space path tessellation.
#[derive(Clone, Copy, PartialEq, Eq)]
struct TessMode {
	is_stroke: bool,
	fill_rule: FillRule,
	width_bits: u32,
	cap: LineCap,
	join: LineJoin,
	miter_bits: u32,
}

impl TessMode {
	fn fill(rule: FillRule) -> Self {
		Self {
			is_stroke: false,
			fill_rule: rule,
			width_bits: 0,
			cap: LineCap::Butt,
			join: LineJoin::Miter,
			miter_bits: 0,
		}
	}

	fn stroke(stroke: Stroke) -> Self {
		Self {
			is_stroke: true,
			fill_rule: FillRule::NonZero,
			width_bits: canonical_f32_bits(stroke.width),
			cap: stroke.cap,
			join: stroke.join,
			miter_bits: canonical_f32_bits(stroke.miter_limit),
		}
	}
}

#[derive(Clone, PartialEq)]
struct TessKey {
	mode: TessMode,
	tol_bits: u32,
	path: Path,
}

struct CachedMesh {
	key: TessKey,
	positions: Vec<[f32; 2]>,
	indices: Vec<u32>,
	last_used: u64,
}

enum CacheEmit {
	Miss,
	Skipped,
	Emitted(Range<u32>),
}

/// Reusable Lyon tessellators and a bounded LRU cache of local-space
/// tessellated paths kept on the [`Renderer`](crate::Renderer) across frames.
pub(crate) struct TessellatorPool {
	fill: FillTessellator,
	stroke: StrokeTessellator,
	cache: HashMap<u64, CachedMesh>,
	cached_vertices: usize,
	tick: u64,
	hits: u64,
	misses: u64,
}

impl Default for TessellatorPool {
	fn default() -> Self {
		Self::new()
	}
}

impl TessellatorPool {
	pub(crate) fn new() -> Self {
		Self {
			fill: FillTessellator::new(),
			stroke: StrokeTessellator::new(),
			cache: HashMap::new(),
			cached_vertices: 0,
			tick: 0,
			hits: 0,
			misses: 0,
		}
	}

	#[cfg(test)]
	pub(crate) fn stats(&self) -> (u64, u64) {
		(self.hits, self.misses)
	}

	fn get(&mut self, hash: u64, key: &TessKey) -> Option<&CachedMesh> {
		let matched = self.cache.get(&hash).is_some_and(|entry| entry.key == *key);
		if !matched {
			self.misses += 1;
			return None;
		}
		self.tick += 1;
		self.hits += 1;
		let entry = self.cache.get_mut(&hash)?;
		entry.last_used = self.tick;
		Some(entry)
	}

	fn insert(&mut self, hash: u64, key: TessKey, positions: Vec<[f32; 2]>, indices: Vec<u32>) {
		if positions.is_empty() || positions.len() > MAX_CACHED_PATH_VERTICES {
			return;
		}
		let incoming = positions.len();
		if let Some(old) = self.cache.remove(&hash) {
			self.cached_vertices = self.cached_vertices.saturating_sub(old.positions.len());
		}
		if self.cache.len() >= MAX_CACHE_ENTRIES
			|| self.cached_vertices + incoming > MAX_CACHE_VERTICES
		{
			self.evict_oldest_half();
		}
		if self.cached_vertices + incoming <= MAX_CACHE_VERTICES {
			self.tick += 1;
			self.cached_vertices += incoming;
			self.cache.insert(
				hash,
				CachedMesh {
					key,
					positions,
					indices,
					last_used: self.tick,
				},
			);
		}
	}

	fn evict_oldest_half(&mut self) {
		if self.cache.is_empty() {
			return;
		}
		let mut ages: Vec<(u64, u64)> = self
			.cache
			.iter()
			.map(|(&hash, entry)| (entry.last_used, hash))
			.collect();
		ages.sort_unstable_by_key(|&(used, _)| used);
		let drop_count = (ages.len() / 2).max(1);
		for &(_, hash) in &ages[..drop_count] {
			if let Some(removed) = self.cache.remove(&hash) {
				self.cached_vertices = self.cached_vertices.saturating_sub(removed.positions.len());
			}
		}
	}
}

/// What a push opened.
enum Open {
	StencilClip(Range<u32>),
	ScissorClip(ScissorRect),
	Layer {
		opacity: f32,
		depth: u32,
		bounds: ScissorRect,
		parent_bounds: ScissorRect,
		parent_scissor: ScissorRect,
	},
	SkippedLayer,
	Transform(Affine),
}

struct Encoder<'a> {
	frame: Frame,
	pool: &'a mut TessellatorPool,
	canvas: ScissorRect,
	scale: f32,
	transform: Affine,
	depth: u32,
	scissor: ScissorRect,
	level: usize,
	level_bounds: ScissorRect,
	skipped_layers: usize,
	segment: Segment,
	stack: Vec<Open>,
}

/// Encodes a sanitized scene with a fresh [`TessellatorPool`].
#[cfg(test)]
pub(crate) fn encode(scene: &Scene, width: u32, height: u32, scale: f32) -> Frame {
	let mut pool = TessellatorPool::new();
	encode_with(scene, width, height, scale, &mut pool)
}

/// Encodes a scene that has already been sanitized, for a target `width` by
/// `height` device pixels with `scale` pixels per point, reusing `pool`'s
/// Lyon tessellators and local-space tessellation cache.
pub(crate) fn encode_with(
	scene: &Scene,
	width: u32,
	height: u32,
	scale: f32,
	pool: &mut TessellatorPool,
) -> Frame {
	let canvas = ScissorRect::new(0, 0, width, height);
	let mut encoder = Encoder {
		frame: Frame {
			level_extents: vec![(width, height)],
			..Frame::default()
		},
		pool,
		canvas,
		scale,
		transform: Affine::IDENTITY,
		depth: 0,
		scissor: canvas,
		level: 0,
		level_bounds: canvas,
		skipped_layers: 0,
		segment: Segment {
			level: 0,
			clear: true,
			bounds: canvas,
			steps: 0..0,
		},
		stack: Vec::new(),
	};

	for command in &scene.commands {
		encoder.command(command);
	}

	encoder.end_segment();

	if encoder.frame.paints.is_empty() {
		encoder.frame.paints.push(PaintRecord::zeroed());
	}

	encoder.frame
}

impl Encoder<'_> {
	fn command(&mut self, command: &Command) {
		if self.skipped_layers > 0 {
			self.command_in_skipped_layer(command);
			return;
		}

		match command {
			Command::FillRect {
				rect,
				radii,
				paint,
				border,
			} => {
				if !self.scissor.is_empty() {
					self.fill_rect(*rect, *radii, paint, *border);
				}
			}
			Command::BoxShadow {
				rect,
				radii,
				shadow,
			} => {
				if !self.scissor.is_empty() {
					self.box_shadow(*rect, *radii, *shadow);
				}
			}
			Command::FillPath { path, rule, paint } => {
				if self.scissor.is_empty() {
					return;
				}
				let Some(tessellation) = self.tessellation(path, 0.0) else {
					return;
				};
				let paint = self.paint(paint);
				if let Some(range) = self.fill(path, *rule, paint, tessellation) {
					self.step(Draw::Mesh(range));
				}
			}
			Command::StrokePath {
				path,
				stroke,
				paint,
			} => {
				if self.scissor.is_empty() || stroke.width <= 0.0 {
					return;
				}
				let reach = stroke.width * 0.5 * stroke.miter_limit.max(1.5);
				let Some(tessellation) = self.tessellation(path, reach) else {
					return;
				};
				let paint = self.paint(paint);
				if let Some(range) = self.stroke(path, *stroke, paint, tessellation) {
					self.step(Draw::Mesh(range));
				}
			}
			Command::PushClip { rect, radii } => self.push_rect_clip(*rect, *radii),
			Command::PushClipPath { path, rule } => {
				if self.scissor.is_empty() {
					self.stack.push(Open::ScissorClip(self.scissor));
					return;
				}
				let range = self.clip_shape(path, *rule);
				self.push_stencil_clip(range);
			}
			Command::PushLayer { opacity } => self.push_layer(*opacity),
			Command::PushTransform(transform) => {
				self.stack.push(Open::Transform(self.transform));
				self.transform = transform.then(self.transform);
			}
			Command::PopClip | Command::PopLayer | Command::PopTransform => self.pop(),
		}
	}

	fn command_in_skipped_layer(&mut self, command: &Command) {
		match command {
			Command::PushLayer { .. } => {
				self.skipped_layers += 1;
				self.stack.push(Open::SkippedLayer);
			}
			Command::PushClip { .. } | Command::PushClipPath { .. } => {
				self.stack.push(Open::ScissorClip(self.scissor));
			}
			Command::PushTransform(transform) => {
				self.stack.push(Open::Transform(self.transform));
				self.transform = transform.then(self.transform);
			}
			Command::PopClip | Command::PopLayer | Command::PopTransform => self.pop(),
			Command::FillRect { .. }
			| Command::BoxShadow { .. }
			| Command::FillPath { .. }
			| Command::StrokePath { .. } => {}
		}
	}

	fn push_rect_clip(&mut self, rect: Rect, radii: CornerRadii) {
		if self.scissor.is_empty() {
			self.stack.push(Open::ScissorClip(self.scissor));
			return;
		}
		if let Some(device_rect) = axis_aligned_scissor(rect, radii, self.device(), self.canvas) {
			self.stack.push(Open::ScissorClip(self.scissor));
			self.scissor = self.scissor.intersect(device_rect);
			return;
		}
		let path = rounded_rect(rect, radii);
		let range = self.clip_shape(&path, FillRule::NonZero);
		self.push_stencil_clip(range);
	}

	fn push_layer(&mut self, opacity: f32) {
		if self.scissor.is_empty() {
			self.skipped_layers += 1;
			self.stack.push(Open::SkippedLayer);
			return;
		}
		let bounds = self.scissor;
		self.stack.push(Open::Layer {
			opacity,
			depth: self.depth,
			bounds,
			parent_bounds: self.level_bounds,
			parent_scissor: self.scissor,
		});
		self.end_segment();
		self.level += 1;
		self.record_level_extent(self.level, bounds.w, bounds.h);
		self.depth = 0;
		self.level_bounds = bounds;
		self.scissor = bounds;
		self.begin_segment(true);
	}

	fn record_level_extent(&mut self, level: usize, w: u32, h: u32) {
		if self.frame.level_extents.len() <= level {
			self.frame.level_extents.resize(level + 1, (1, 1));
		}
		let entry = &mut self.frame.level_extents[level];
		entry.0 = entry.0.max(w.max(1));
		entry.1 = entry.1.max(h.max(1));
	}

	/// Closes the innermost push; the scene is sanitized, so it is the one
	/// the pop names.
	fn pop(&mut self) {
		match self.stack.pop() {
			Some(Open::StencilClip(range)) => {
				self.step(Draw::ClipPop(range));
				self.depth -= 1;
			}
			Some(Open::ScissorClip(previous)) => {
				self.scissor = previous;
			}
			Some(Open::SkippedLayer) => {
				self.skipped_layers = self.skipped_layers.saturating_sub(1);
			}
			Some(Open::Layer {
				opacity,
				depth,
				bounds,
				parent_bounds,
				parent_scissor,
			}) => {
				self.end_segment();
				let level = self.level;
				self.level -= 1;
				self.depth = depth;
				self.level_bounds = parent_bounds;
				self.scissor = parent_scissor;
				self.begin_segment(false);
				let instance = self.frame.composites.len() as u32;
				self.frame.composites.push(CompositeInstance {
					bounds: [
						bounds.x as f32,
						bounds.y as f32,
						bounds.w as f32,
						bounds.h as f32,
					],
					opacity,
					_pad: [0.0; 3],
				});
				self.step(Draw::Composite { level, instance });
			}
			Some(Open::Transform(transform)) => self.transform = transform,
			None => {}
		}
	}

	fn push_stencil_clip(&mut self, range: Range<u32>) {
		self.step(Draw::ClipPush(range.clone()));
		self.depth += 1;
		self.stack.push(Open::StencilClip(range));
	}

	fn end_segment(&mut self) {
		self.segment.steps.end = self.frame.steps.len();
		self.frame.segments.push(self.segment.clone());
	}

	fn begin_segment(&mut self, clear: bool) {
		let start = self.frame.steps.len();
		self.segment = Segment {
			level: self.level,
			clear,
			bounds: self.level_bounds,
			steps: start..start,
		};
	}

	/// Adds a draw, merging it into the previous one when both are quads or
	/// both are path meshes that follow on, at the same stencil and scissor.
	fn step(&mut self, draw: Draw) {
		let stencil = self.depth;
		let scissor = self.scissor;

		if self.frame.steps.len() > self.segment.steps.start
			&& let Some(last) = self.frame.steps.last_mut()
			&& last.stencil == stencil
			&& last.scissor == scissor
		{
			match (&mut last.draw, &draw) {
				(Draw::Quads(a), Draw::Quads(b)) | (Draw::Mesh(a), Draw::Mesh(b))
					if a.end == b.start =>
				{
					a.end = b.end;
					return;
				}
				_ => {}
			}
		}
		self.frame.steps.push(Step {
			draw,
			stencil,
			scissor,
		});
	}

	/// The current transform into device pixels.
	fn device(&self) -> Affine {
		self.transform.then(Affine::scale(self.scale, self.scale))
	}

	/// How many device pixels one unit of the current space covers, or
	/// `None` when the transform flattens everything to nothing.
	fn pixels_per_unit(&self) -> Option<f32> {
		let [a, b, c, d, ..] = self.device().0;
		let px = (a * d - b * c).abs().sqrt();
		(px.is_finite() && px > 1e-6).then_some(px)
	}

	/// Whether the local box from `lo` to `hi` lands anywhere inside the
	/// active scissor rect.
	fn visible(&self, lo: Point, hi: Point) -> bool {
		if self.scissor.is_empty() {
			return false;
		}
		let device = self.device();
		let corners = [
			device.apply(lo),
			device.apply(Point::new(hi.x, lo.y)),
			device.apply(Point::new(lo.x, hi.y)),
			device.apply(hi),
		];
		let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);

		for corner in corners {
			min_x = min_x.min(corner.x);
			min_y = min_y.min(corner.y);
			max_x = max_x.max(corner.x);
			max_y = max_y.max(corner.y);
		}

		let sx0 = self.scissor.x as f32;
		let sy0 = self.scissor.y as f32;
		let sx1 = (self.scissor.x + self.scissor.w) as f32;
		let sy1 = (self.scissor.y + self.scissor.h) as f32;
		max_x > sx0 && max_y > sy0 && min_x < sx1 && min_y < sy1
	}

	fn quad(
		&mut self,
		rect: Rect,
		radii: CornerRadii,
		margin: f32,
		params: [f32; 4],
		color: [f32; 4],
		paint: u32,
	) {
		let Some(px) = self.pixels_per_unit() else {
			return;
		};
		let margin = margin + 1.0 / px;
		let lo = Point::new(rect.x - margin, rect.y - margin);
		let hi = Point::new(rect.x + rect.width + margin, rect.y + rect.height + margin);

		if !self.visible(lo, hi) {
			return;
		}

		let Affine(m) = self.device();

		let index = self.frame.instances.len() as u32;
		self.frame.instances.push(Instance {
			rect: [rect.x, rect.y, rect.width, rect.height],
			radii: radii.to_array(),
			m0: [m[0], m[1], m[2], m[3]],
			m1: [m[4], m[5], px, margin],
			params,
			color,
			paint: [paint, 0, 0, 0],
		});
		self.step(Draw::Quads(index..index + 1));
	}

	fn fill_rect(&mut self, rect: Rect, radii: CornerRadii, paint: &Paint, border: Option<Border>) {
		if rect.width <= 0.0 || rect.height <= 0.0 {
			return;
		}

		let border = border.unwrap_or_default();
		let paint = self.paint(paint);
		self.quad(
			rect,
			radii,
			0.0,
			[KIND_FILL, border.width, 0.0, 0.0],
			border.color.premultiplied(),
			paint,
		);
	}

	fn box_shadow(&mut self, rect: Rect, radii: CornerRadii, shadow: BoxShadow) {
		let spread = shadow.spread;
		let rect = Rect::new(
			rect.x + shadow.offset_x - spread,
			rect.y + shadow.offset_y - spread,
			rect.width + spread * 2.0,
			rect.height + spread * 2.0,
		);

		if rect.width <= 0.0 || rect.height <= 0.0 || shadow.color.a <= 0.0 {
			return;
		}

		let grow = |radius: f32| {
			if radius > 0.0 {
				(radius + spread).max(0.0)
			} else {
				0.0
			}
		};

		let radii = CornerRadii {
			top_left: grow(radii.top_left),
			top_right: grow(radii.top_right),
			bottom_right: grow(radii.bottom_right),
			bottom_left: grow(radii.bottom_left),
		};
		let sigma = shadow.blur * 0.5;
		self.quad(
			rect,
			radii,
			sigma * 3.0,
			[KIND_SHADOW, 0.0, sigma, 0.0],
			shadow.color.premultiplied(),
			0,
		);
	}

	/// Registers a fill and returns its index.
	fn paint(&mut self, paint: &Paint) -> u32 {
		let record = match paint {
			Paint::Solid(color) => solid(*color),
			Paint::LinearGradient { start, end, stops } => {
				let (dx, dy) = (end.x - start.x, end.y - start.y);
				let length = dx * dx + dy * dy;
				if length <= 1e-12 || stops.is_empty() {
					solid(last_color(stops))
				} else {
					let row = self.ramp(stops);
					PaintRecord {
						header: [1.0, row as f32, 0.0, 0.0],
						color: [0.0; 4],
						geom: [start.x, start.y, dx / length, dy / length],
						extra: [0.0; 4],
					}
				}
			}
			Paint::RadialGradient {
				center,
				radius,
				stops,
			} => {
				if *radius <= 1e-6 || stops.is_empty() {
					solid(last_color(stops))
				} else {
					let row = self.ramp(stops);
					PaintRecord {
						header: [2.0, row as f32, 0.0, 0.0],
						color: [0.0; 4],
						geom: [center.x, center.y, 1.0 / radius, 0.0],
						extra: [0.0; 4],
					}
				}
			}
		};

		let index = self.frame.paints.len() as u32;
		self.frame.paints.push(record);
		index
	}

	/// Bakes gradient stops into a ramp row and returns the row.
	fn ramp(&mut self, stops: &[GradientStop]) -> u32 {
		let row = self.frame.ramp_rows() as u32;

		for texel in 0..RAMP_WIDTH {
			let color = ramp_color(stops, texel as f32 / (RAMP_WIDTH - 1) as f32);
			self.frame
				.ramps
				.extend(color.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8));
		}

		row
	}

	/// The flattening tolerance for a path in the current space, or `None`
	/// when it would land off the active scissor rect. `reach` is how far a
	/// stroke extends past the outline.
	fn tessellation(&self, path: &Path, reach: f32) -> Option<f32> {
		let px = self.pixels_per_unit()?;

		if self.frame.mesh.vertices.len() >= MAX_VERTICES {
			return None;
		}

		let (lo, hi) = bounds(path)?;
		let lo = Point::new(lo.x - reach, lo.y - reach);
		let hi = Point::new(hi.x + reach, hi.y + reach);

		if !self.visible(lo, hi) {
			return None;
		}

		// A quarter pixel, but never finer than 1/4096 of the path, which
		// bounds how many vertices one curve can become at any zoom.
		let extent = (hi.x - lo.x).max(hi.y - lo.y);
		let raw = (0.25 / px).max(extent / 4096.0).max(1e-4);
		Some(quantize_tolerance(raw))
	}

	fn emit_cached(
		&mut self,
		positions: &[[f32; 2]],
		indices: &[u32],
		paint: u32,
	) -> Option<Range<u32>> {
		if indices.is_empty() || self.frame.mesh.vertices.len() + positions.len() > MAX_VERTICES {
			return None;
		}
		let device = self.device();
		let base_vertex = self.frame.mesh.vertices.len() as u32;
		let start_index = self.frame.mesh.indices.len() as u32;
		self.frame.mesh.vertices.reserve(positions.len());
		for &[x, y] in positions {
			let pos = device.apply(Point::new(x, y));
			self.frame.mesh.vertices.push(MeshVertex {
				pos: [pos.x, pos.y],
				local: [x, y],
				paint,
			});
		}
		self.frame.mesh.indices.reserve(indices.len());
		self.frame
			.mesh
			.indices
			.extend(indices.iter().map(|&idx| base_vertex + idx));
		Some(start_index..self.frame.mesh.indices.len() as u32)
	}

	fn emit_from_cache(&mut self, hash: u64, key: &TessKey, paint: u32) -> CacheEmit {
		if self.pool.get(hash, key).is_none() {
			return CacheEmit::Miss;
		}
		let Some(entry) = self.pool.cache.get(&hash) else {
			return CacheEmit::Miss;
		};
		let positions = entry.positions.as_slice();
		let indices = entry.indices.as_slice();
		if indices.is_empty() || self.frame.mesh.vertices.len() + positions.len() > MAX_VERTICES {
			return CacheEmit::Skipped;
		}
		let device = self.device();
		let base_vertex = self.frame.mesh.vertices.len() as u32;
		let start_index = self.frame.mesh.indices.len() as u32;
		self.frame.mesh.vertices.reserve(positions.len());
		for &[x, y] in positions {
			let pos = device.apply(Point::new(x, y));
			self.frame.mesh.vertices.push(MeshVertex {
				pos: [pos.x, pos.y],
				local: [x, y],
				paint,
			});
		}
		self.frame.mesh.indices.reserve(indices.len());
		self.frame
			.mesh
			.indices
			.extend(indices.iter().map(|&idx| base_vertex + idx));
		CacheEmit::Emitted(start_index..self.frame.mesh.indices.len() as u32)
	}

	fn fill(
		&mut self,
		path: &Path,
		rule: FillRule,
		paint: u32,
		tolerance: f32,
	) -> Option<Range<u32>> {
		let key = TessKey {
			mode: TessMode::fill(rule),
			tol_bits: canonical_f32_bits(tolerance),
			path: path.clone(),
		};
		let hash = hash_tess_key(&key);

		match self.emit_from_cache(hash, &key, paint) {
			CacheEmit::Emitted(range) => return Some(range),
			CacheEmit::Skipped => return None,
			CacheEmit::Miss => {}
		}

		let lyon = to_lyon(path);
		let options = FillOptions::tolerance(tolerance).with_fill_rule(match rule {
			FillRule::NonZero => lyon_tessellation::FillRule::NonZero,
			FillRule::EvenOdd => lyon_tessellation::FillRule::EvenOdd,
		});
		let mut local: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
		let ok = self
			.pool
			.fill
			.tessellate_path(
				&lyon,
				&options,
				&mut BuffersBuilder::new(&mut local, |vertex: FillVertex| {
					let p = vertex.position();
					[p.x, p.y]
				}),
			)
			.is_ok();
		if !ok {
			return None;
		}
		let range = self.emit_cached(&local.vertices, &local.indices, paint);
		self.pool.insert(hash, key, local.vertices, local.indices);
		range
	}

	fn stroke(
		&mut self,
		path: &Path,
		stroke: Stroke,
		paint: u32,
		tolerance: f32,
	) -> Option<Range<u32>> {
		let key = TessKey {
			mode: TessMode::stroke(stroke),
			tol_bits: canonical_f32_bits(tolerance),
			path: path.clone(),
		};
		let hash = hash_tess_key(&key);

		match self.emit_from_cache(hash, &key, paint) {
			CacheEmit::Emitted(range) => return Some(range),
			CacheEmit::Skipped => return None,
			CacheEmit::Miss => {}
		}

		let lyon = to_lyon(path);
		let options = StrokeOptions::tolerance(tolerance)
			.with_line_width(stroke.width)
			.with_miter_limit(stroke.miter_limit)
			.with_line_cap(match stroke.cap {
				LineCap::Butt => lyon_tessellation::LineCap::Butt,
				LineCap::Round => lyon_tessellation::LineCap::Round,
				LineCap::Square => lyon_tessellation::LineCap::Square,
			})
			.with_line_join(match stroke.join {
				LineJoin::Miter => lyon_tessellation::LineJoin::Miter,
				LineJoin::Round => lyon_tessellation::LineJoin::Round,
				LineJoin::Bevel => lyon_tessellation::LineJoin::Bevel,
			});
		let mut local: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
		let ok = self
			.pool
			.stroke
			.tessellate_path(
				&lyon,
				&options,
				&mut BuffersBuilder::new(&mut local, |vertex: StrokeVertex| {
					let p = vertex.position();
					[p.x, p.y]
				}),
			)
			.is_ok();
		if !ok {
			return None;
		}
		let range = self.emit_cached(&local.vertices, &local.indices, paint);
		self.pool.insert(hash, key, local.vertices, local.indices);
		range
	}

	/// Tessellates a clip shape. One that lands off the target, or cannot be
	/// tessellated, is empty and so hides everything it clips.
	fn clip_shape(&mut self, path: &Path, rule: FillRule) -> Range<u32> {
		let empty = self.frame.mesh.indices.len() as u32;
		self.tessellation(path, 0.0)
			.and_then(|tolerance| self.fill(path, rule, 0, tolerance))
			.unwrap_or(empty..empty)
	}
}

/// Returns a hardware [`ScissorRect`] when `rect` with `radii` under `device`
/// is an unrounded, axis-aligned, pixel-aligned rectangle (or completely
/// off-target), eliminating stencil tessellation and draw calls.
fn axis_aligned_scissor(
	rect: Rect,
	radii: CornerRadii,
	device: Affine,
	canvas: ScissorRect,
) -> Option<ScissorRect> {
	let unrounded = radii.top_left == 0.0
		&& radii.top_right == 0.0
		&& radii.bottom_right == 0.0
		&& radii.bottom_left == 0.0;
	if !unrounded {
		return None;
	}
	let [a, b, c, d, ..] = device.0;
	if b.abs() > 1e-6 || c.abs() > 1e-6 {
		return None;
	}
	if a.abs() <= 1e-6 || d.abs() <= 1e-6 || rect.width <= 0.0 || rect.height <= 0.0 {
		return Some(ScissorRect::default());
	}
	let p0 = device.apply(Point::new(rect.x, rect.y));
	let p1 = device.apply(Point::new(rect.x + rect.width, rect.y + rect.height));
	let x0 = p0.x.min(p1.x);
	let y0 = p0.y.min(p1.y);
	let x1 = p0.x.max(p1.x);
	let y1 = p0.y.max(p1.y);

	let cw = canvas.w as f32;
	let ch = canvas.h as f32;
	if x1 <= 0.0 || y1 <= 0.0 || x0 >= cw || y0 >= ch {
		return Some(ScissorRect::default());
	}
	// Only switch to hardware scissor when edges land on integer device pixels
	// so fractional subpixel clips keep MSAA stencil smoothing.
	let aligned = (x0 - x0.round()).abs() <= 1e-3
		&& (y0 - y0.round()).abs() <= 1e-3
		&& (x1 - x1.round()).abs() <= 1e-3
		&& (y1 - y1.round()).abs() <= 1e-3;
	if !aligned {
		return None;
	}

	let ix0 = x0.round().clamp(0.0, cw) as u32;
	let iy0 = y0.round().clamp(0.0, ch) as u32;
	let ix1 = x1.round().clamp(0.0, cw) as u32;
	let iy1 = y1.round().clamp(0.0, ch) as u32;
	Some(ScissorRect::new(
		ix0,
		iy0,
		ix1.saturating_sub(ix0),
		iy1.saturating_sub(iy0),
	))
}

/// Quantizes flattening tolerance down to a power-of-two bucket so minor scale
/// differences reuse cached tessellations without ever becoming coarser.
fn quantize_tolerance(raw: f32) -> f32 {
	let clamped = raw.clamp(1e-4, 64.0);
	let exp = clamped.log2().floor();
	2.0_f32.powf(exp).max(1e-4)
}

fn canonical_f32_bits(value: f32) -> u32 {
	if value == 0.0 { 0 } else { value.to_bits() }
}

fn fnv_u32(hash: &mut u64, value: u32) {
	for byte in value.to_le_bytes() {
		*hash ^= u64::from(byte);
		*hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
	}
}

fn fnv_point(hash: &mut u64, point: Point) {
	fnv_u32(hash, canonical_f32_bits(point.x));
	fnv_u32(hash, canonical_f32_bits(point.y));
}

fn hash_tess_key(key: &TessKey) -> u64 {
	let mut hash = 0xCBF2_9CE4_8422_2325_u64;
	fnv_u32(&mut hash, u32::from(key.mode.is_stroke));
	fnv_u32(
		&mut hash,
		u32::from(matches!(key.mode.fill_rule, FillRule::EvenOdd)),
	);
	fnv_u32(&mut hash, key.mode.width_bits);
	fnv_u32(&mut hash, key.mode.cap as u32);
	fnv_u32(&mut hash, key.mode.join as u32);
	fnv_u32(&mut hash, key.mode.miter_bits);
	fnv_u32(&mut hash, key.tol_bits);
	fnv_u32(&mut hash, key.path.commands.len() as u32);
	for command in &key.path.commands {
		match *command {
			PathCommand::MoveTo(p) => {
				fnv_u32(&mut hash, 0);
				fnv_point(&mut hash, p);
			}
			PathCommand::LineTo(p) => {
				fnv_u32(&mut hash, 1);
				fnv_point(&mut hash, p);
			}
			PathCommand::QuadTo(c, p) => {
				fnv_u32(&mut hash, 2);
				fnv_point(&mut hash, c);
				fnv_point(&mut hash, p);
			}
			PathCommand::CubicTo(c1, c2, p) => {
				fnv_u32(&mut hash, 3);
				fnv_point(&mut hash, c1);
				fnv_point(&mut hash, c2);
				fnv_point(&mut hash, p);
			}
			PathCommand::Close => fnv_u32(&mut hash, 4),
		}
	}
	hash
}

fn solid(color: Color) -> PaintRecord {
	PaintRecord {
		header: [0.0; 4],
		color: color.premultiplied(),
		geom: [0.0; 4],
		extra: [0.0; 4],
	}
}

fn last_color(stops: &[GradientStop]) -> Color {
	stops.last().map_or(Color::TRANSPARENT, |stop| stop.color)
}

/// The premultiplied colour a gradient has at `t`, mixing neighbouring stops
/// with premultiplied alpha.
pub(crate) fn ramp_color(stops: &[GradientStop], t: f32) -> [f32; 4] {
	let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
		return [0.0; 4];
	};

	if t <= first.offset {
		return first.color.premultiplied();
	}

	if t >= last.offset {
		return last.color.premultiplied();
	}

	let next = stops
		.iter()
		.position(|stop| stop.offset > t)
		.unwrap_or(stops.len() - 1);
	let (a, b) = (stops[next.saturating_sub(1)], stops[next]);

	let span = b.offset - a.offset;
	let mix = if span > 0.0 {
		(t - a.offset) / span
	} else {
		1.0
	};

	let (a, b) = (a.color.premultiplied(), b.color.premultiplied());
	std::array::from_fn(|channel| a[channel] + (b[channel] - a[channel]) * mix)
}

/// The box around every point of a path, control points included.
fn bounds(path: &Path) -> Option<(Point, Point)> {
	let mut points = path.commands.iter().flat_map(|command| match *command {
		PathCommand::MoveTo(p) | PathCommand::LineTo(p) => [Some(p), None, None],
		PathCommand::QuadTo(c, p) => [Some(c), Some(p), None],
		PathCommand::CubicTo(c1, c2, p) => [Some(c1), Some(c2), Some(p)],
		PathCommand::Close => [None, None, None],
	});
	let first = points.find_map(|point| point)?;
	Some(points.flatten().fold((first, first), |(lo, hi), p| {
		(
			Point::new(lo.x.min(p.x), lo.y.min(p.y)),
			Point::new(hi.x.max(p.x), hi.y.max(p.y)),
		)
	}))
}

/// A rounded rectangle as a path, for clips.
fn rounded_rect(rect: Rect, radii: CornerRadii) -> Path {
	let mut builder = lyon_tessellation::path::Path::builder();
	builder.add_rounded_rectangle(
		&Box2D::new(
			point(rect.x, rect.y),
			point(rect.x + rect.width, rect.y + rect.height),
		),
		&BorderRadii {
			top_left: radii.top_left,
			top_right: radii.top_right,
			bottom_left: radii.bottom_left,
			bottom_right: radii.bottom_right,
		},
		Winding::Positive,
	);
	from_lyon(&builder.build())
}

/// Converts lyon's path back to ours, so clip rectangles share the path
/// code.
fn from_lyon(path: &lyon_tessellation::path::Path) -> Path {
	use lyon_tessellation::path::Event;
	let at = |p: lyon_tessellation::math::Point| Point::new(p.x, p.y);
	let mut commands = Vec::new();

	for event in path {
		match event {
			Event::Begin { at: to } => commands.push(PathCommand::MoveTo(at(to))),
			Event::Line { to, .. } => commands.push(PathCommand::LineTo(at(to))),
			Event::Quadratic { ctrl, to, .. } => {
				commands.push(PathCommand::QuadTo(at(ctrl), at(to)));
			}
			Event::Cubic {
				ctrl1, ctrl2, to, ..
			} => {
				commands.push(PathCommand::CubicTo(at(ctrl1), at(ctrl2), at(to)));
			}
			Event::End { close, .. } => {
				if close {
					commands.push(PathCommand::Close);
				}
			}
		}
	}

	Path { commands }
}

/// Builds lyon's path from ours. A line or curve with no outline open starts
/// one where the last outline began, as SVG does after a close.
fn to_lyon(path: &Path) -> lyon_tessellation::path::Path {
	let mut builder = lyon_tessellation::path::Path::builder();
	let mut open = false;
	let mut start = point(0.0, 0.0);
	let to = |p: Point| point(p.x, p.y);

	for command in &path.commands {
		if !open && !matches!(command, PathCommand::MoveTo(_) | PathCommand::Close) {
			builder.begin(start);
			open = true;
		}

		match *command {
			PathCommand::MoveTo(p) => {
				if open {
					builder.end(false);
				}

				start = to(p);
				builder.begin(start);
				open = true;
			}
			PathCommand::LineTo(p) => {
				builder.line_to(to(p));
			}
			PathCommand::QuadTo(c, p) => {
				builder.quadratic_bezier_to(to(c), to(p));
			}
			PathCommand::CubicTo(c1, c2, p) => {
				builder.cubic_bezier_to(to(c1), to(c2), to(p));
			}
			PathCommand::Close => {
				if open {
					builder.end(true);
					open = false;
				}
			}
		}
	}

	if open {
		builder.end(false);
	}

	builder.build()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn layers_split_passes_and_restore_the_stencil() {
		// Rounded clips use the stencil buffer; verify layer passes save and
		// restore the stencil depth around the nested layer.
		let scene = Scene::new()
			.push_clip(Rect::new(0.0, 0.0, 10.0, 10.0), 2.0)
			.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK)
			.push_layer(0.5)
			.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::WHITE)
			.pop_layer()
			.pop_clip()
			.sanitized();
		let frame = encode(&scene, 10, 10, 1.0);
		assert_eq!(frame.levels(), 2);
		let levels: Vec<_> = frame
			.segments
			.iter()
			.map(|segment| (segment.level, segment.clear))
			.collect();
		assert_eq!(levels, [(0, true), (1, true), (0, false)]);
		let composite = &frame.steps[frame.segments[2].steps.start];
		assert_eq!(
			composite.draw,
			Draw::Composite {
				level: 1,
				instance: 0
			}
		);
		assert_eq!(composite.stencil, 1);
		assert_eq!(frame.steps.last().map(|step| step.stencil), Some(1));
	}

	#[test]
	fn axis_aligned_rect_clips_use_hardware_scissor_and_tight_layers() {
		let scene = Scene::new()
			.push_clip(Rect::new(100.0, 50.0, 200.0, 100.0), 0.0)
			.push_layer(0.5)
			.fill_rect(Rect::new(0.0, 0.0, 3840.0, 2160.0), Color::WHITE)
			.pop_layer()
			.pop_clip()
			.sanitized();
		let frame = encode(&scene, 3840, 2160, 1.0);
		// Zero stencil geometry or clip draws were needed for the rectangular clip.
		assert!(frame.mesh.vertices.is_empty());
		assert!(
			!frame
				.steps
				.iter()
				.any(|step| matches!(step.draw, Draw::ClipPush(_) | Draw::ClipPop(_)))
		);
		// Level 1 only allocates the 200×100 clipped layer instead of 4K.
		assert_eq!(frame.level_extents, [(3840, 2160), (200, 100)]);
		assert_eq!(
			frame.segments[1].bounds,
			ScissorRect::new(100, 50, 200, 100)
		);
		assert_eq!(frame.composites[0].bounds, [100.0, 50.0, 200.0, 100.0]);
		assert_eq!(frame.composites[0].opacity, 0.5);
	}

	#[test]
	fn tessellator_pool_caches_repeated_paths_across_frames() {
		let scene = Scene::new()
			.fill_path(
				Path::new().circle(50.0, 50.0, 30.0),
				FillRule::NonZero,
				Color::BLACK,
			)
			.stroke_path(
				Path::new().circle(50.0, 50.0, 20.0),
				Stroke::new(3.0).cap(LineCap::Round),
				Color::WHITE,
			)
			.sanitized();
		let mut pool = TessellatorPool::new();
		let first = encode_with(&scene, 100, 100, 1.0, &mut pool);
		assert_eq!(pool.stats(), (0, 2));
		let second = encode_with(&scene, 100, 100, 1.0, &mut pool);
		assert_eq!(pool.stats(), (2, 2));
		assert_eq!(first.mesh.vertices.len(), second.mesh.vertices.len());
		assert_eq!(first.mesh.indices, second.mesh.indices);
	}

	#[test]
	fn steady_state_path_and_clip_scene_hits_100_percent_cache_and_zero_stencil_draws() {
		let mut scene = Scene::new();
		for i in 0..20 {
			let x = (i % 5) as f32 * 80.0;
			let y = (i / 5) as f32 * 80.0;
			scene = scene
				.push_clip(Rect::new(x, y, 76.0, 76.0), 0.0)
				.fill_path(
					Path::new().circle(x + 38.0, y + 38.0, 30.0),
					FillRule::NonZero,
					Color::rgb8(37, 99, 235),
				)
				.stroke_path(
					Path::new().circle(x + 38.0, y + 38.0, 22.0),
					Stroke::new(2.5).cap(LineCap::Round),
					Color::WHITE,
				)
				.pop_clip();
		}
		let scene = scene.sanitized();
		let mut pool = TessellatorPool::new();
		let t0 = std::time::Instant::now();
		let cold = encode_with(&scene, 800, 640, 2.0, &mut pool);
		let cold_us = t0.elapsed().as_micros();
		assert!(
			!cold
				.steps
				.iter()
				.any(|step| matches!(step.draw, Draw::ClipPush(_) | Draw::ClipPop(_))),
			"all 20 rectangular clips must use zero-cost hardware scissor"
		);
		let t1 = std::time::Instant::now();
		for _ in 0..60 {
			let warm = encode_with(&scene, 800, 640, 2.0, &mut pool);
			assert_eq!(warm.mesh.indices.len(), cold.mesh.indices.len());
		}
		let warm_avg_us = t1.elapsed().as_micros() / 60;
		let (hits, misses) = pool.stats();
		assert_eq!(misses, 40);
		assert_eq!(hits, 40 * 60);
		eprintln!(
			"canvas encode perf (40 Bezier paths + 20 rect clips @ 2x): cold={cold_us}us, \
			 warm_avg={warm_avg_us}us"
		);
	}

	#[test]
	fn neighbouring_quads_share_one_draw() {
		let scene = Scene::new()
			.fill_rect(Rect::new(0.0, 0.0, 4.0, 4.0), Color::BLACK)
			.fill_rect(Rect::new(4.0, 0.0, 4.0, 4.0), Color::WHITE)
			.fill_rect(Rect::new(400.0, 0.0, 4.0, 4.0), Color::WHITE);
		let frame = encode(&scene, 10, 10, 1.0);
		assert_eq!(frame.steps.len(), 1);
		assert_eq!(frame.steps[0].draw, Draw::Quads(0..2));
	}

	#[test]
	fn ramps_mix_premultiplied_and_hold_past_the_ends() {
		let stops = [
			GradientStop::new(0.25, Color::rgba(1.0, 0.0, 0.0, 1.0)),
			GradientStop::new(0.75, Color::rgba(0.0, 0.0, 1.0, 0.0)),
		];
		assert_eq!(ramp_color(&stops, 0.0), [1.0, 0.0, 0.0, 1.0]);
		assert_eq!(ramp_color(&stops, 1.0), [0.0, 0.0, 0.0, 0.0]);
		assert_eq!(ramp_color(&stops, 0.5), [0.5, 0.0, 0.0, 0.5]);
		assert_eq!(ramp_color(&[], 0.5), [0.0; 4], "no stops, no colour");
	}

	#[test]
	fn huge_zoom_keeps_tessellation_bounded() {
		let scene = Scene::new()
			.push_transform(Affine::scale(1.0e4, 1.0e4))
			.fill_path(
				Path::new().circle(0.0, 0.0, 1.0e3),
				FillRule::NonZero,
				Color::BLACK,
			)
			.sanitized();
		let frame = encode(&scene, 100, 100, 1.0);
		assert!(
			frame.mesh.vertices.len() < 10_000,
			"{}",
			frame.mesh.vertices.len()
		);
	}

	#[test]
	fn an_empty_scene_still_produces_a_default_paint() {
		let frame = encode(&Scene::new(), 10, 10, 1.0);
		assert!(frame.instances.is_empty());
		assert!(frame.mesh.vertices.is_empty());
		assert_eq!(frame.paints.len(), 1, "the shader needs one paint to bind");
		assert_eq!(frame.paints[0].kind(), 0);
		assert_eq!(frame.paints[0].color, [0.0; 4]);
		assert_eq!(frame.ramp_rows(), 0);
		assert_eq!(frame.steps, [] as [Step; 0]);

		assert_eq!(
			frame.segments,
			[Segment {
				level: 0,
				clear: true,
				bounds: ScissorRect::new(0, 0, 10, 10),
				steps: 0..0,
			}],
		);
		assert_eq!(frame.levels(), 1);
	}

	#[test]
	fn fill_instances_carry_geometry_border_and_paint() {
		let scene = Scene::new()
			.with(Command::FillRect {
				rect: Rect::new(0.0, 0.0, 20.0, 10.0),
				radii: CornerRadii {
					top_left: 4.0,
					top_right: 3.0,
					bottom_right: 2.0,
					bottom_left: 1.0,
				},
				paint: Color::rgba(1.0, 0.0, 0.0, 0.5).into(),
				border: Some(Border {
					width: 2.0,
					color: Color::BLACK,
				}),
			})
			.sanitized();
		let frame = encode(&scene, 20, 10, 1.0);
		assert_eq!(frame.steps.len(), 1);
		assert_eq!(frame.instances.len(), 1);
		let quad = &frame.instances[0];
		assert_eq!(quad.rect, [0.0, 0.0, 20.0, 10.0]);
		assert_eq!(quad.radii, [4.0, 3.0, 2.0, 1.0]);
		assert_eq!(quad.m0, [1.0, 0.0, 0.0, 1.0]);
		assert_eq!(quad.m1, [0.0, 0.0, 1.0, 1.0]);
		assert_eq!(quad.params[0], KIND_FILL);
		assert_eq!(quad.params[1], 2.0, "the border width rides in params");
		assert_eq!(
			quad.color,
			[0.0, 0.0, 0.0, 1.0],
			"the border colour rides in color"
		);
		assert_eq!(quad.paint, [0, 0, 0, 0]);
		assert_eq!(
			frame.paints[0].color,
			[0.5, 0.0, 0.0, 0.5],
			"the fill colour is premultiplied"
		);
	}

	#[test]
	fn box_shadows_move_grow_and_skip_the_invisible() {
		let scene = Scene::new()
			.box_shadow(
				Rect::new(10.0, 10.0, 20.0, 20.0),
				4.0,
				BoxShadow {
					offset_x: 5.0,
					offset_y: 3.0,
					blur: 6.0,
					spread: 2.0,
					color: Color::rgba(0.0, 0.0, 0.0, 0.5),
				},
			)
			.box_shadow(
				Rect::new(0.0, 0.0, 10.0, 10.0),
				0.0,
				BoxShadow {
					color: Color::TRANSPARENT,
					..BoxShadow::default()
				},
			)
			.box_shadow(
				Rect::new(10.0, 10.0, 4.0, 4.0),
				0.0,
				BoxShadow {
					spread: -1.0,
					color: Color::BLACK,
					..BoxShadow::default()
				},
			)
			.sanitized();
		let frame = encode(&scene, 50, 50, 1.0);
		assert_eq!(frame.instances.len(), 2);
		let shadow = &frame.instances[0];
		assert_eq!(shadow.rect, [13.0, 11.0, 24.0, 24.0]);
		assert_eq!(shadow.radii, [6.0; 4]);
		assert_eq!(shadow.params[0], KIND_SHADOW);
		assert_eq!(shadow.params[2], 3.0);
		assert_eq!(shadow.color, [0.0, 0.0, 0.0, 0.5]);
		assert_eq!(shadow.paint, [0, 0, 0, 0]);
		let shrunk = &frame.instances[1];
		assert_eq!(shrunk.rect, [11.0, 11.0, 2.0, 2.0]);
		assert_eq!(shrunk.radii, [0.0; 4]);
		assert_eq!(frame.steps.len(), 1);
	}

	#[test]
	fn strokes_encode_every_cap_and_join() {
		let line = || Path::new().move_to(5.0, 5.0).line_to(35.0, 5.0);

		for cap in [LineCap::Butt, LineCap::Round, LineCap::Square] {
			for join in [LineJoin::Miter, LineJoin::Round, LineJoin::Bevel] {
				let scene = Scene::new()
					.stroke_path(line(), Stroke::new(4.0).cap(cap).join(join), Color::BLACK)
					.sanitized();
				let frame = encode(&scene, 40, 10, 1.0);
				assert_eq!(frame.steps.len(), 1, "{cap:?} {join:?}");
				let Draw::Mesh(range) = &frame.steps[0].draw else {
					panic!("a mesh draw");
				};

				assert!(!range.is_empty(), "{cap:?} {join:?}");
			}
		}
	}

	#[test]
	fn strokes_that_cannot_draw_are_dropped() {
		let scene = Scene::new()
			.stroke_path(
				Path::new().move_to(0.0, 0.0).line_to(5.0, 0.0),
				Stroke::new(0.0),
				Color::BLACK,
			)
			.stroke_path(
				Path::new().move_to(-100.0, 0.0).line_to(-60.0, 0.0),
				Stroke::new(2.0),
				Color::BLACK,
			)
			.sanitized();
		let frame = encode(&scene, 40, 10, 1.0);
		assert_eq!(frame.steps, [] as [Step; 0]);
		assert!(frame.mesh.vertices.is_empty());
	}

	#[test]
	fn paths_without_leading_moves_and_inner_moves_fill() {
		let scene = Scene::new()
			.fill_path(
				Path::new().line_to(20.0, 0.0).line_to(20.0, 20.0).close(),
				FillRule::NonZero,
				Color::BLACK,
			)
			.sanitized();
		let frame = encode(&scene, 40, 40, 1.0);
		assert_eq!(frame.steps.len(), 1);

		let twin = Path::new()
			.move_to(0.0, 0.0)
			.line_to(8.0, 0.0)
			.line_to(8.0, 8.0)
			.move_to(16.0, 0.0)
			.line_to(24.0, 0.0)
			.line_to(24.0, 8.0)
			.line_to(16.0, 8.0);
		let scene = Scene::new()
			.fill_path(twin, FillRule::NonZero, Color::BLACK)
			.sanitized();
		let frame = encode(&scene, 40, 40, 1.0);
		assert_eq!(frame.steps.len(), 1);
	}

	#[test]
	fn quadratic_and_cubic_commands_fill() {
		let curve = Path::new()
			.move_to(0.0, 30.0)
			.quad_to(20.0, 0.0, 40.0, 30.0)
			.cubic_to(
				Point::new(60.0, 0.0),
				Point::new(80.0, 60.0),
				Point::new(100.0, 30.0),
			)
			.line_to(100.0, 40.0)
			.line_to(0.0, 40.0)
			.close();
		let scene = Scene::new()
			.fill_path(curve, FillRule::EvenOdd, Color::BLACK)
			.sanitized();
		let frame = encode(&scene, 100, 40, 1.0);
		assert_eq!(frame.steps.len(), 1);
		let Draw::Mesh(range) = &frame.steps[0].draw else {
			panic!("a mesh draw");
		};
		assert!(!range.is_empty());
	}

	#[test]
	fn clip_paths_push_and_their_pops_restore_the_stencil() {
		let rings = Path::new()
			.rect(Rect::new(0.0, 0.0, 20.0, 20.0))
			.rect(Rect::new(4.0, 4.0, 12.0, 12.0));
		let scene = Scene::new()
			.push_clip_path(rings, FillRule::EvenOdd)
			.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), Color::BLACK)
			.pop_clip()
			.sanitized();
		let frame = encode(&scene, 20, 20, 1.0);
		assert_eq!(frame.steps.len(), 3);
		let Draw::ClipPush(push) = &frame.steps[0].draw else {
			panic!("a clip push");
		};
		assert!(!push.is_empty(), "the rings tessellate to real geometry");
		assert_eq!(frame.steps[0].stencil, 0);

		assert!(matches!(&frame.steps[1].draw, Draw::Quads(_)));
		assert_eq!(frame.steps[1].stencil, 1);
		assert_eq!(frame.steps[2].draw, Draw::ClipPop(push.clone()));
		assert_eq!(frame.steps[2].stencil, 1);
	}

	#[test]
	fn rounded_clips_round_trip_through_lyon() {
		let scene = Scene::new()
			.push_clip(Rect::new(0.0, 0.0, 20.0, 20.0), CornerRadii::all(10.0))
			.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), Color::BLACK)
			.pop_clip()
			.sanitized();
		let frame = encode(&scene, 20, 20, 1.0);
		let Draw::ClipPush(range) = &frame.steps[0].draw else {
			panic!("a clip push");
		};
		assert!(
			range.len() >= 16,
			"four cubic corners tessellate to real geometry: {range:?}"
		);
	}

	#[test]
	fn an_off_target_rect_clip_culls_everything_inside_it() {
		let scene = Scene::new()
			.push_clip(Rect::new(-40.0, 0.0, 10.0, 10.0), 0.0)
			.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), Color::BLACK)
			.push_layer(0.5)
			.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), Color::WHITE)
			.pop_layer()
			.pop_clip()
			.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), Color::BLACK)
			.sanitized();
		let frame = encode(&scene, 20, 20, 1.0);
		// Everything inside the off-target scissor clip is culled; only the
		// quad drawn after PopClip survives.
		assert_eq!(frame.instances.len(), 1);
		assert_eq!(frame.levels(), 1);
		assert_eq!(frame.steps.len(), 1);
		assert_eq!(frame.steps[0].draw, Draw::Quads(0..1));
	}

	#[test]
	fn an_off_target_path_clip_pushes_an_empty_shape() {
		let scene = Scene::new()
			.push_clip_path(
				Path::new().rect(Rect::new(-40.0, 0.0, 10.0, 10.0)),
				FillRule::NonZero,
			)
			.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), Color::BLACK)
			.pop_clip()
			.sanitized();
		let frame = encode(&scene, 20, 20, 1.0);
		let full = ScissorRect::new(0, 0, 20, 20);
		assert_eq!(
			frame.steps,
			[
				Step {
					draw: Draw::ClipPush(0..0),
					stencil: 0,
					scissor: full,
				},
				Step {
					draw: Draw::Quads(0..1),
					stencil: 1,
					scissor: full,
				},
				Step {
					draw: Draw::ClipPop(0..0),
					stencil: 1,
					scissor: full,
				},
			],
		);
	}

	#[test]
	fn empty_rects_and_off_target_geometry_are_dropped() {
		let scene = Scene::new()
			.fill_rect(Rect::new(0.0, 0.0, 0.0, 10.0), Color::BLACK)
			.fill_rect(Rect::new(0.0, 0.0, 10.0, -0.0), Color::BLACK)
			.fill_rect(Rect::new(-30.0, 0.0, 10.0, 10.0), Color::BLACK)
			.fill_rect(Rect::new(0.0, 50.0, 10.0, 10.0), Color::BLACK)
			.fill_path(
				Path::new().circle(-100.0, 5.0, 4.0),
				FillRule::NonZero,
				Color::BLACK,
			)
			.fill_path(
				Path::new().move_to(5.0, 5.0).close(),
				FillRule::NonZero,
				Color::BLACK,
			)
			.stroke_path(
				Path::new().move_to(5.0, 5.0).close(),
				Stroke::new(2.0),
				Color::BLACK,
			)
			.sanitized();
		let frame = encode(&scene, 10, 10, 1.0);
		assert!(frame.instances.is_empty());
		assert_eq!(frame.steps, [] as [Step; 0]);
		assert!(frame.mesh.vertices.is_empty());
	}

	#[test]
	fn gradients_register_paints_and_bake_ramps() {
		let linear = Paint::LinearGradient {
			start: Point::new(0.0, 0.0),
			end: Point::new(100.0, 0.0),
			stops: vec![
				GradientStop::new(0.0, Color::rgba(1.0, 0.0, 0.0, 1.0)),
				GradientStop::new(1.0, Color::rgba(0.0, 0.0, 1.0, 1.0)),
			],
		};
		let radial = Paint::RadialGradient {
			center: Point::new(50.0, 5.0),
			radius: 5.0,
			stops: vec![
				GradientStop::new(0.0, Color::WHITE),
				GradientStop::new(1.0, Color::BLACK),
			],
		};
		let scene = Scene::new()
			.fill_rect(Rect::new(0.0, 0.0, 100.0, 10.0), linear)
			.fill_rect(Rect::new(0.0, 0.0, 100.0, 10.0), radial)
			.fill_rect(Rect::new(0.0, 0.0, 100.0, 10.0), Color::BLACK)
			.sanitized();
		let frame = encode(&scene, 100, 10, 1.0);
		assert_eq!(frame.paints.len(), 3);
		assert_eq!(frame.paints[0].kind(), 1, "linear");
		assert_eq!(frame.paints[0].row(), 0);
		assert_eq!(frame.paints[1].kind(), 2, "radial");
		assert_eq!(frame.paints[1].row(), 1);
		assert_eq!(frame.paints[2].kind(), 0, "solid");
		assert_eq!(frame.paints[2].color, [0.0, 0.0, 0.0, 1.0]);
		assert_eq!(frame.ramp_rows(), 2);
		assert_eq!(frame.ramps.len(), 2 * RAMP_WIDTH * 4);
		assert_eq!(&frame.ramps[..4], &[255, 0, 0, 255], "the first stop");
		assert_eq!(
			&frame.ramps[(RAMP_WIDTH - 1) * 4..RAMP_WIDTH * 4],
			&[0, 0, 255, 255],
			"the last stop"
		);
	}

	#[test]
	fn degenerate_gradients_fall_back_to_solids() {
		let scene = Scene::new()
			.fill_rect(
				Rect::new(0.0, 0.0, 10.0, 10.0),
				Paint::LinearGradient {
					start: Point::new(3.0, 3.0),
					end: Point::new(3.0, 3.0),
					stops: vec![
						GradientStop::new(0.0, Color::WHITE),
						GradientStop::new(1.0, Color::BLACK),
					],
				},
			)
			.fill_rect(
				Rect::new(0.0, 0.0, 10.0, 10.0),
				Paint::RadialGradient {
					center: Point::new(5.0, 5.0),
					radius: 0.0,
					stops: vec![
						GradientStop::new(0.0, Color::WHITE),
						GradientStop::new(0.5, Color::BLACK),
					],
				},
			)
			.sanitized();
		let frame = encode(&scene, 10, 10, 1.0);
		assert_eq!(frame.paints.len(), 2);
		assert!(
			frame.paints.iter().all(|paint| paint.kind() == 0),
			"both gradients collapsed to solids"
		);
		assert_eq!(frame.paints[0].color, [0.0, 0.0, 0.0, 1.0]);
		assert_eq!(frame.paints[1].color, [0.0, 0.0, 0.0, 1.0]);
		assert!(frame.ramps.is_empty(), "no ramps were baked");
	}

	#[test]
	fn raw_scenes_encode_defensively() {
		let scene = Scene::new()
			.pop_clip()
			.pop_layer()
			.pop_transform()
			.with(Command::FillRect {
				rect: Rect::new(0.0, 0.0, 10.0, 10.0),
				radii: CornerRadii::default(),
				paint: Paint::LinearGradient {
					start: Point::new(0.0, 0.0),
					end: Point::new(0.0, 0.0),
					stops: Vec::new(),
				},
				border: None,
			});
		let frame = encode(&scene, 10, 10, 1.0);
		assert_eq!(frame.paints.len(), 1);
		assert_eq!(frame.paints[0].color, [0.0; 4]);
		assert_eq!(frame.steps.len(), 1);
	}

	#[test]
	fn transforms_compose_and_a_flat_transform_drops_geometry() {
		let scene = Scene::new()
			.push_transform(Affine::translate(10.0, 0.0))
			.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK)
			.push_transform(Affine::rotate(std::f32::consts::FRAC_PI_2))
			.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK)
			.fill_path(
				Path::new().rect(Rect::new(0.0, 0.0, 8.0, 8.0)),
				FillRule::NonZero,
				Color::BLACK,
			)
			.stroke_path(
				Path::new().move_to(0.0, 0.0).line_to(6.0, 0.0),
				Stroke::new(1.0),
				Color::BLACK,
			)
			.pop_transform()
			.pop_transform()
			.push_transform(Affine::scale(0.0, 0.0))
			.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK)
			.fill_path(
				Path::new().circle(5.0, 5.0, 4.0),
				FillRule::NonZero,
				Color::BLACK,
			)
			.stroke_path(
				Path::new().move_to(0.0, 0.0).line_to(6.0, 0.0),
				Stroke::new(1.0),
				Color::BLACK,
			)
			.pop_transform()
			.sanitized();
		let frame = encode(&scene, 100, 100, 1.0);
		assert_eq!(frame.instances.len(), 2);
		assert_eq!(frame.steps.len(), 2);
		assert_eq!(frame.steps[0].draw, Draw::Quads(0..2));
		let Draw::Mesh(range) = &frame.steps[1].draw else {
			panic!("a mesh draw");
		};
		assert!(!range.is_empty());
	}
}
