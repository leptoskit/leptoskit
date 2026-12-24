//! Turns a sanitized scene into GPU-ready buffers and an ordered list of
//! draws, split into render passes wherever a layer, backdrop filter, or
//! programmable blend starts or ends.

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

use crate::atlas::GlyphAtlas;
use crate::atlas::GlyphKey;
use crate::color::mix_premultiplied;
use crate::font::FontFace;
use crate::model::*;
use crate::protocol::EffectId;
use crate::protocol::FontId;
use crate::protocol::ImageId;
use crate::text::layout_text;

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
/// Largest single tessellation eligible for caching.
const MAX_CACHED_PATH_VERTICES: usize = 8_192;
/// Grid subdivisions per axis for Coons patch mesh gradients (`16×16` quads).
const COONS_STEPS: usize = 16;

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

/// One vertex-coloured Coons mesh vertex; see `ColorMeshIn` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ColorMeshVertex {
	pub pos: [f32; 2],
	pub color: [f32; 4],
}

/// One textured image or image-pattern quad; see `ImageQuadIn` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ImageQuadInstance {
	pub rect: [f32; 4],
	pub radii: [f32; 4],
	pub m0: [f32; 4],
	pub m1: [f32; 4],
	pub uv_rect: [f32; 4],
	pub tint: [f32; 4],
	pub flags: [f32; 4],
}

/// One glyph quad reading coverage from the `R8Unorm` GPU glyph atlas;
/// see `GlyphIn` in `shader.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct GlyphInstance {
	pub rect: [f32; 4],
	pub atlas: [f32; 4],
	pub m0: [f32; 4],
	pub m1: [f32; 4],
	pub color: [f32; 4],
}

/// One fill stored as four `Rgba32Float` texels in the universal paint
/// texture; see `paint()` in `shader.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct PaintRecord {
	/// `[kind, ramp_row, tile_mode, has_xform]`
	pub header: [f32; 4],
	/// Premultiplied solid RGBA colour OR inverse paint affine `[a, b, c, d]`.
	pub color: [f32; 4],
	/// Gradient geometry.
	pub geom: [f32; 4],
	/// Inverse paint affine translation `[tx, ty, 0, 0]`.
	pub extra: [f32; 4],
}

impl PaintRecord {
	#[cfg(test)]
	pub(crate) fn kind(&self) -> u32 {
		self.header[0].round() as u32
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

/// Data for a programmable W3C/CSS blend composite draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BlendDraw {
	pub level: usize,
	pub bounds: [f32; 4],
	pub opacity: f32,
	pub mode: BlendMode,
	pub blurred: bool,
}

/// Data for a frosted glassmorphism or SDF Liquid Glass backdrop draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BackdropDraw {
	pub rect: [f32; 4],
	pub radii: [f32; 4],
	pub m0: [f32; 4],
	pub m1: [f32; 4],
	pub tint: [f32; 4],
	/// `(mode: 0=blur 1=liquid_glass, saturation, refraction_px, dispersion_px)`
	pub glass0: [f32; 4],
	/// `(fresnel_strength, edge_thickness_px, blur_radius_px, 0.0)`
	pub glass1: [f32; 4],
}

/// Data for a sandboxed custom WGSL `RuntimeEffect` draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EffectDraw {
	pub effect: EffectId,
	pub rect: [f32; 4],
	pub radii: [f32; 4],
	pub m0: [f32; 4],
	pub m1: [f32; 4],
	pub uniforms: [f32; 4],
	pub extra: [f32; 4],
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

/// GPU work executed immediately before a [`Segment`]'s render pass starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PrePass {
	/// Dual Kawase blur of a finished layer texture before compositing it.
	BlurLayer {
		level: usize,
		bounds: ScissorRect,
		radius_px: f32,
	},
	/// Copies the current level's resolved target into `backdrop_copy` (and
	/// optionally blurs it) for a backdrop filter or programmable blend.
	CopyBackdrop {
		level: usize,
		bounds: ScissorRect,
		blur_radius_px: f32,
		also_blur_layer: Option<(usize, ScissorRect, f32)>,
	},
}

/// One draw call.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Draw {
	/// Instances of the analytical rounded-rect / box-shadow quad pipeline.
	Quads(Range<u32>),
	/// Indices of a tessellated path mesh.
	Mesh(Range<u32>),
	/// Indices of a vertex-coloured Coons mesh gradient.
	ColorMesh(Range<u32>),
	/// One textured image or image-pattern quad instance.
	Image { image: ImageId, instance: u32 },
	/// Indices of a clip shape that raises the stencil inside it.
	ClipPush(Range<u32>),
	/// Indices of a clip shape that lowers the stencil inside it again.
	ClipPop(Range<u32>),
	/// Blends a finished layer using hardware Porter-Duff blend state.
	Composite {
		level: usize,
		instance: u32,
		blend: BlendMode,
		blurred: bool,
	},
	/// Blends a finished layer using programmable W3C/CSS blend shader.
	BlendComposite(usize),
	/// Draws frosted glassmorphism or SDF Liquid Glass reading the backdrop.
	Backdrop(usize),
	/// Draws a registered sandboxed custom WGSL `RuntimeEffect`.
	Effect(usize),
	/// Instanced glyph quads sampling the `R8Unorm` GPU glyph atlas.
	Glyphs(Range<u32>),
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
	/// Canvas device-pixel region covered by this pass's target.
	pub bounds: ScissorRect,
	pub pre_pass: Option<PrePass>,
	pub steps: Range<usize>,
}

/// Everything one scene uploads and draws.
#[derive(Default)]
pub(crate) struct Frame {
	pub instances: Vec<Instance>,
	pub mesh: VertexBuffers<MeshVertex, u32>,
	pub color_mesh: VertexBuffers<ColorMeshVertex, u32>,
	pub image_quads: Vec<ImageQuadInstance>,
	pub glyphs: Vec<GlyphInstance>,
	pub paints: Vec<PaintRecord>,
	/// Premultiplied RGBA8 ramps, [`RAMP_WIDTH`] texels a row.
	pub ramps: Vec<u8>,
	pub composites: Vec<CompositeInstance>,
	pub blends: Vec<BlendDraw>,
	pub backdrops: Vec<BackdropDraw>,
	pub effects: Vec<EffectDraw>,
	pub steps: Vec<Step>,
	pub segments: Vec<Segment>,
	/// Maximum `(width, height)` in device pixels required for each level.
	pub level_extents: Vec<(u32, u32)>,
	/// Whether level 0 must render through an offscreen `COPY_SRC` color
	/// texture so backdrop filters / programmable blends can sample it.
	pub needs_backdrop: bool,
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
		blend: BlendMode,
		effect: Option<LayerEffect>,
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
	image_sizes: &'a HashMap<ImageId, (u32, u32)>,
	fonts: &'a HashMap<FontId, FontFace>,
	atlas: &'a mut GlyphAtlas,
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

/// Encodes a sanitized scene with a fresh [`TessellatorPool`] and no uploaded
/// images or fonts.
#[cfg(test)]
pub(crate) fn encode(scene: &Scene, width: u32, height: u32, scale: f32) -> Frame {
	let mut pool = TessellatorPool::new();
	let images = HashMap::new();
	let fonts = HashMap::new();
	let mut atlas = GlyphAtlas::new();
	encode_with(
		scene, width, height, scale, &mut pool, &images, &fonts, &mut atlas,
	)
}

/// Encodes a scene that has already been sanitized, reusing `pool`'s Lyon
/// tessellators and local-space tessellation cache and `atlas`'s GPU glyph
/// cache.
#[allow(clippy::too_many_arguments)]
pub(crate) fn encode_with(
	scene: &Scene,
	width: u32,
	height: u32,
	scale: f32,
	pool: &mut TessellatorPool,
	image_sizes: &HashMap<ImageId, (u32, u32)>,
	fonts: &HashMap<FontId, FontFace>,
	atlas: &mut GlyphAtlas,
) -> Frame {
	let canvas = ScissorRect::new(0, 0, width, height);
	let mut encoder = Encoder {
		frame: Frame {
			level_extents: vec![(width, height)],
			..Frame::default()
		},
		pool,
		image_sizes,
		fonts,
		atlas,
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
			pre_pass: None,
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
				if !self.scissor.is_empty() {
					self.fill_path_cmd(path, *rule, paint);
				}
			}
			Command::StrokePath {
				path,
				stroke,
				paint,
			} => {
				if !self.scissor.is_empty() && stroke.width > 0.0 {
					self.stroke_path_cmd(path, *stroke, paint);
				}
			}
			Command::FillMeshGradient { patch } => {
				if !self.scissor.is_empty() {
					self.fill_coons_patch(patch);
				}
			}
			Command::DrawImage {
				image,
				dst,
				src,
				radii,
				filter,
				tint,
				opacity,
				nine_slice,
			} => {
				if !self.scissor.is_empty() {
					self.draw_image(
						*image,
						*dst,
						*src,
						*radii,
						*filter,
						*tint,
						*opacity,
						*nine_slice,
					);
				}
			}
			Command::BackdropFilter {
				rect,
				radii,
				filter,
			} => {
				if !self.scissor.is_empty() {
					self.backdrop_filter(*rect, *radii, *filter);
				}
			}
			Command::DrawEffect {
				effect,
				rect,
				radii,
				uniforms,
				extra,
			} => {
				if !self.scissor.is_empty() {
					self.draw_effect(*effect, *rect, *radii, *uniforms, *extra);
				}
			}
			Command::DrawText {
				text,
				origin,
				style,
			} => {
				if !self.scissor.is_empty() {
					self.draw_text(text, *origin, *style);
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
			Command::PushLayer { opacity } => self.push_layer(*opacity, BlendMode::SrcOver, None),
			Command::PushLayerWith {
				opacity,
				blend,
				effect,
			} => self.push_layer(*opacity, *blend, *effect),
			Command::PushTransform(transform) => {
				self.stack.push(Open::Transform(self.transform));
				self.transform = transform.then(self.transform);
			}
			Command::PopClip | Command::PopLayer | Command::PopTransform => self.pop(),
		}
	}

	fn command_in_skipped_layer(&mut self, command: &Command) {
		match command {
			Command::PushLayer { .. } | Command::PushLayerWith { .. } => {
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
			| Command::StrokePath { .. }
			| Command::FillMeshGradient { .. }
			| Command::DrawImage { .. }
			| Command::BackdropFilter { .. }
			| Command::DrawEffect { .. }
			| Command::DrawText { .. } => {}
		}
	}

	fn fill_path_cmd(&mut self, path: &Path, rule: FillRule, paint: &Paint) {
		if let Paint::ImagePattern {
			image,
			tile_x,
			tile_y,
			transform,
			filter,
			opacity,
		} = *paint
		{
			let Some((lo, hi)) = bounds(path) else {
				return;
			};
			let rect = Rect::new(lo.x, lo.y, hi.x - lo.x, hi.y - lo.y);
			let range = self.clip_shape(path, rule);
			self.step(Draw::ClipPush(range.clone()));
			self.depth += 1;
			self.draw_image_pattern(
				rect,
				CornerRadii::default(),
				image,
				tile_x,
				tile_y,
				transform,
				filter,
				opacity,
			);
			self.step(Draw::ClipPop(range));
			self.depth -= 1;

			return;
		}

		let Some(tessellation) = self.tessellation(path, 0.0) else {
			return;
		};
		let paint = self.paint(paint);

		if let Some(range) = self.fill(path, rule, paint, tessellation) {
			self.step(Draw::Mesh(range));
		}
	}

	fn stroke_path_cmd(&mut self, path: &Path, stroke: Stroke, paint: &Paint) {
		let aligned_path;

		let base = match stroke.alignment {
			StrokeAlignment::Center => path,
			StrokeAlignment::Inner => {
				aligned_path = path.offset(-stroke.width * 0.5);
				&aligned_path
			}
			StrokeAlignment::Outer => {
				aligned_path = path.offset(stroke.width * 0.5);
				&aligned_path
			}
		};

		let dashed_path;
		let effective = if stroke.dash.is_empty() {
			base
		} else {
			dashed_path = base.dash(stroke.dash.as_slice(), stroke.dash.offset);
			&dashed_path
		};

		let reach = stroke.width * 0.5 * stroke.miter_limit.max(1.5);

		let Some(tessellation) = self.tessellation(effective, reach) else {
			return;
		};
		let paint_idx = self.paint(paint);

		if let Some(range) = self.stroke(effective, stroke, paint_idx, tessellation) {
			self.step(Draw::Mesh(range));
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

	fn push_layer(&mut self, opacity: f32, blend: BlendMode, effect: Option<LayerEffect>) {
		if self.scissor.is_empty() {
			self.skipped_layers += 1;
			self.stack.push(Open::SkippedLayer);

			return;
		}

		let bounds = self.scissor;
		self.stack.push(Open::Layer {
			opacity,
			blend,
			effect,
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
		self.begin_segment(true, None);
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
				blend,
				effect,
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

				let blur_radius_px = match effect {
					Some(LayerEffect::Blur { radius }) if radius > 0.25 => radius * self.scale,
					_ => 0.0,
				};

				let blurred = blur_radius_px > 0.25;
				let bounds_f = [
					bounds.x as f32,
					bounds.y as f32,
					bounds.w as f32,
					bounds.h as f32,
				];

				if blend.is_hardware() {
					let pre_pass = blurred.then_some(PrePass::BlurLayer {
						level,
						bounds,
						radius_px: blur_radius_px,
					});
					self.begin_segment(false, pre_pass);
					let instance = self.frame.composites.len() as u32;
					self.frame.composites.push(CompositeInstance {
						bounds: bounds_f,
						opacity,
						_pad: [0.0; 3],
					});
					self.step(Draw::Composite {
						level,
						instance,
						blend,
						blurred,
					});
				} else {
					if self.level == 0 {
						self.frame.needs_backdrop = true;
					}

					let pre_pass = Some(PrePass::CopyBackdrop {
						level: self.level,
						bounds: parent_bounds,
						blur_radius_px: 0.0,
						also_blur_layer: blurred.then_some((level, bounds, blur_radius_px)),
					});
					self.begin_segment(false, pre_pass);
					let idx = self.frame.blends.len();
					self.frame.blends.push(BlendDraw {
						level,
						bounds: bounds_f,
						opacity,
						mode: blend,
						blurred,
					});
					self.step(Draw::BlendComposite(idx));
				}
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

	fn begin_segment(&mut self, clear: bool, pre_pass: Option<PrePass>) {
		let start = self.frame.steps.len();
		self.segment = Segment {
			level: self.level,
			clear,
			bounds: self.level_bounds,
			pre_pass,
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
				(Draw::Quads(a), Draw::Quads(b))
				| (Draw::Mesh(a), Draw::Mesh(b))
				| (Draw::ColorMesh(a), Draw::ColorMesh(b))
				| (Draw::Glyphs(a), Draw::Glyphs(b))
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

	fn device(&self) -> Affine {
		self.transform.then(Affine::scale(self.scale, self.scale))
	}

	fn pixels_per_unit(&self) -> Option<f32> {
		let [a, b, c, d, ..] = self.device().0;
		let px = (a * d - b * c).abs().sqrt();
		(px.is_finite() && px > 1e-6).then_some(px)
	}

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

		if let Paint::ImagePattern {
			image,
			tile_x,
			tile_y,
			transform,
			filter,

			opacity,
		} = *paint
		{
			self.draw_image_pattern(
				rect, radii, image, tile_x, tile_y, transform, filter, opacity,
			);

			if let Some(border) = border
				&& border.width > 0.0
			{
				let transparent = self.paint(&Paint::Solid(Color::TRANSPARENT));
				self.quad(
					rect,
					radii,
					0.0,
					[KIND_FILL, border.width, 0.0, 0.0],
					border.color.premultiplied(),
					transparent,
				);
			}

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

	fn fill_coons_patch(&mut self, patch: &CoonsPatch) {
		if self.pixels_per_unit().is_none() {
			return;
		}

		let all_pts = [
			patch.corners[0],
			patch.corners[1],
			patch.corners[2],
			patch.corners[3],
			patch.top[0],
			patch.top[1],
			patch.right[0],
			patch.right[1],
			patch.bottom[0],
			patch.bottom[1],
			patch.left[0],
			patch.left[1],
		];
		let (mut lo, mut hi) = (all_pts[0], all_pts[0]);

		for p in all_pts {
			lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
			hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
		}

		if !self.visible(lo, hi) {
			return;
		}

		let cols = COONS_STEPS + 1;
		let needed = cols * cols;

		if self.frame.color_mesh.vertices.len() + needed > MAX_VERTICES {
			return;
		}

		let device = self.device();
		let base = self.frame.color_mesh.vertices.len() as u32;
		let start_idx = self.frame.color_mesh.indices.len() as u32;
		let [tl, tr, br, bl] = patch.corners;
		let [ctl, ctr, cbr, cbl] = patch.colors;

		for iy in 0..=COONS_STEPS {
			let v = iy as f32 / COONS_STEPS as f32;
			let left_p = eval_cubic(tl, patch.left[0], patch.left[1], bl, v);
			let right_p = eval_cubic(tr, patch.right[0], patch.right[1], br, v);
			let left_c = mix_premultiplied(ctl, cbl, v, patch.color_space);
			let right_c = mix_premultiplied(ctr, cbr, v, patch.color_space);
			let c_left = unpremul(left_c);
			let c_right = unpremul(right_c);

			for ix in 0..=COONS_STEPS {
				let u = ix as f32 / COONS_STEPS as f32;
				let top_p = eval_cubic(tl, patch.top[0], patch.top[1], tr, u);
				let bot_p = eval_cubic(bl, patch.bottom[0], patch.bottom[1], br, u);
				// Standard Coons bilinearly-blended surface formula:
				// S(u,v) = (1-v)*T(u) + v*B(u) + (1-u)*L(v) + u*R(v)
				//          - [(1-u)(1-v)TL + u(1-v)TR + u*v*BR + (1-u)v*BL]
				let x = (1.0 - v) * top_p.x + v * bot_p.x + (1.0 - u) * left_p.x + u * right_p.x
					- ((1.0 - u) * (1.0 - v) * tl.x
						+ u * (1.0 - v) * tr.x
						+ u * v * br.x + (1.0 - u) * v * bl.x);
				let y = (1.0 - v) * top_p.y + v * bot_p.y + (1.0 - u) * left_p.y + u * right_p.y
					- ((1.0 - u) * (1.0 - v) * tl.y
						+ u * (1.0 - v) * tr.y
						+ u * v * br.y + (1.0 - u) * v * bl.y);

				let screen = device.apply(Point::new(x, y));
				let color = mix_premultiplied(c_left, c_right, u, patch.color_space);
				self.frame.color_mesh.vertices.push(ColorMeshVertex {
					pos: [screen.x, screen.y],
					color,
				});
			}
		}

		for iy in 0..COONS_STEPS {
			for ix in 0..COONS_STEPS {
				let a = base + (iy * cols + ix) as u32;
				let b = a + 1;
				let c = base + ((iy + 1) * cols + ix) as u32;
				let d = c + 1;
				self.frame
					.color_mesh
					.indices
					.extend_from_slice(&[a, b, d, a, d, c]);
			}
		}

		let end_idx = self.frame.color_mesh.indices.len() as u32;

		self.step(Draw::ColorMesh(start_idx..end_idx));
	}

	#[allow(clippy::too_many_arguments)]
	fn draw_image(
		&mut self,
		image: ImageId,
		dst: Rect,
		src: Option<Rect>,
		radii: CornerRadii,
		filter: FilterQuality,
		tint: Color,
		opacity: f32,
		nine_slice: Option<NineSlice>,
	) {
		if dst.width <= 0.0 || dst.height <= 0.0 || opacity <= 0.0 {
			return;
		}

		let (tex_w, tex_h) = self.image_sizes.get(&image).copied().unwrap_or((1, 1));
		let (tw, th) = (tex_w.max(1) as f32, tex_h.max(1) as f32);
		let full_src = src.unwrap_or_else(|| Rect::new(0.0, 0.0, tw, th));

		if full_src.width <= 0.0 || full_src.height <= 0.0 {
			return;
		}

		let tint_mul = [
			tint.r * tint.a * opacity,
			tint.g * tint.a * opacity,
			tint.b * tint.a * opacity,
			tint.a * opacity,
		];

		if let Some(ns) = nine_slice {
			let l = ns.left.min(full_src.width * 0.5).min(dst.width * 0.5);
			let r = ns.right.min(full_src.width - l).min(dst.width - l);
			let t = ns.top.min(full_src.height * 0.5).min(dst.height * 0.5);
			let b = ns.bottom.min(full_src.height - t).min(dst.height - t);

			let xs_dst = [dst.x, dst.x + l, dst.x + dst.width - r, dst.x + dst.width];
			let ys_dst = [dst.y, dst.y + t, dst.y + dst.height - b, dst.y + dst.height];
			let xs_src = [
				full_src.x,
				full_src.x + l,
				full_src.x + full_src.width - r,
				full_src.x + full_src.width,
			];
			let ys_src = [
				full_src.y,
				full_src.y + t,
				full_src.y + full_src.height - b,
				full_src.y + full_src.height,
			];

			for row in 0..3 {
				let dh = ys_dst[row + 1] - ys_dst[row];
				let sh = ys_src[row + 1] - ys_src[row];

				if dh <= 0.0 || sh <= 0.0 {
					continue;
				}

				for col in 0..3 {
					let dw = xs_dst[col + 1] - xs_dst[col];
					let sw = xs_src[col + 1] - xs_src[col];

					if dw <= 0.0 || sw <= 0.0 {
						continue;
					}

					let uv = [xs_src[col] / tw, ys_src[row] / th, sw / tw, sh / th];
					let tile_radii = CornerRadii {
						top_left: if row == 0 && col == 0 {
							radii.top_left
						} else {
							0.0
						},

						top_right: if row == 0 && col == 2 {
							radii.top_right
						} else {
							0.0
						},

						bottom_right: if row == 2 && col == 2 {
							radii.bottom_right
						} else {
							0.0
						},

						bottom_left: if row == 2 && col == 0 {
							radii.bottom_left
						} else {
							0.0
						},
					};
					self.emit_image_quad(
						image,
						Rect::new(xs_dst[col], ys_dst[row], dw, dh),
						tile_radii,
						uv,
						tint_mul,
						[filter_code(filter), 0.0, 0.0, 0.0],
					);
				}
			}

			return;
		}

		let uv = [
			full_src.x / tw,
			full_src.y / th,
			full_src.width / tw,
			full_src.height / th,
		];
		self.emit_image_quad(
			image,
			dst,
			radii,
			uv,
			tint_mul,
			[filter_code(filter), 0.0, 0.0, 0.0],
		);
	}

	#[allow(clippy::too_many_arguments)]
	fn draw_image_pattern(
		&mut self,
		rect: Rect,
		radii: CornerRadii,
		image: ImageId,
		tile_x: TileMode,
		tile_y: TileMode,
		transform: Affine,
		filter: FilterQuality,
		opacity: f32,
	) {
		if rect.width <= 0.0 || rect.height <= 0.0 || opacity <= 0.0 {
			return;
		}

		let (tex_w, tex_h) = self.image_sizes.get(&image).copied().unwrap_or((1, 1));
		let (tw, th) = (tex_w.max(1) as f32, tex_h.max(1) as f32);
		let inv = transform.inverse().unwrap_or(Affine::IDENTITY);
		let p0 = inv.apply(Point::new(rect.x, rect.y));
		let p1 = inv.apply(Point::new(rect.x + rect.width, rect.y + rect.height));
		let uv = [p0.x / tw, p0.y / th, (p1.x - p0.x) / tw, (p1.y - p0.y) / th];

		self.emit_image_quad(
			image,
			rect,
			radii,
			uv,
			[opacity, opacity, opacity, opacity],
			[
				filter_code(filter),
				tile_code(tile_x),
				tile_code(tile_y),
				1.0,
			],
		);
	}

	fn emit_image_quad(
		&mut self,
		image: ImageId,
		rect: Rect,
		radii: CornerRadii,
		uv_rect: [f32; 4],
		tint: [f32; 4],
		flags: [f32; 4],
	) {
		let Some(px) = self.pixels_per_unit() else {
			return;
		};
		let margin = 1.0 / px;
		let lo = Point::new(rect.x - margin, rect.y - margin);
		let hi = Point::new(rect.x + rect.width + margin, rect.y + rect.height + margin);

		if !self.visible(lo, hi) {
			return;
		}

		let Affine(m) = self.device();

		let instance = self.frame.image_quads.len() as u32;
		self.frame.image_quads.push(ImageQuadInstance {
			rect: [rect.x, rect.y, rect.width, rect.height],
			radii: radii.to_array(),
			m0: [m[0], m[1], m[2], m[3]],
			m1: [m[4], m[5], px, margin],
			uv_rect,
			tint,
			flags,
		});
		self.step(Draw::Image { image, instance });
	}

	fn backdrop_filter(&mut self, rect: Rect, radii: CornerRadii, filter: BackdropEffect) {
		if rect.width <= 0.0 || rect.height <= 0.0 {
			return;
		}

		let Some(px) = self.pixels_per_unit() else {
			return;
		};
		let margin = 1.0 / px;
		let lo = Point::new(rect.x - margin, rect.y - margin);
		let hi = Point::new(rect.x + rect.width + margin, rect.y + rect.height + margin);

		if !self.visible(lo, hi) {
			return;
		}

		if self.level == 0 {
			self.frame.needs_backdrop = true;
		}

		let (blur_radius_px, tint, glass0, glass1) = match filter {
			BackdropEffect::Blur {
				radius,
				saturation,
				tint,
			} => (
				radius * self.scale,
				tint.premultiplied(),
				[0.0, saturation, 0.0, 0.0],
				[0.0, 1.0, radius * self.scale, 0.0],
			),
			BackdropEffect::LiquidGlass {
				blur_radius,
				refraction,
				dispersion,
				fresnel_strength,
				tint,
				edge_thickness,
			} => (
				blur_radius * self.scale,
				tint.premultiplied(),
				[1.0, 1.0, refraction * self.scale, dispersion * self.scale],
				[
					fresnel_strength,
					edge_thickness * self.scale,
					blur_radius * self.scale,
					0.0,
				],
			),
		};

		// Flush everything drawn behind this backdrop region before sampling it.
		self.end_segment();
		self.begin_segment(
			false,
			Some(PrePass::CopyBackdrop {
				level: self.level,
				bounds: self.level_bounds,
				blur_radius_px,
				also_blur_layer: None,
			}),
		);

		let Affine(m) = self.device();
		let idx = self.frame.backdrops.len();
		self.frame.backdrops.push(BackdropDraw {
			rect: [rect.x, rect.y, rect.width, rect.height],
			radii: radii.to_array(),
			m0: [m[0], m[1], m[2], m[3]],
			m1: [m[4], m[5], px, margin],
			tint,
			glass0,
			glass1,
		});
		self.step(Draw::Backdrop(idx));
	}

	fn draw_effect(
		&mut self,
		effect: EffectId,
		rect: Rect,
		radii: CornerRadii,
		uniforms: [f32; 4],
		extra: [f32; 4],
	) {
		if rect.width <= 0.0 || rect.height <= 0.0 {
			return;
		}

		let Some(px) = self.pixels_per_unit() else {
			return;
		};
		let margin = 1.0 / px;
		let lo = Point::new(rect.x - margin, rect.y - margin);
		let hi = Point::new(rect.x + rect.width + margin, rect.y + rect.height + margin);

		if !self.visible(lo, hi) {
			return;
		}

		let Affine(m) = self.device();
		let idx = self.frame.effects.len();
		self.frame.effects.push(EffectDraw {
			effect,
			rect: [rect.x, rect.y, rect.width, rect.height],
			radii: radii.to_array(),
			m0: [m[0], m[1], m[2], m[3]],
			m1: [m[4], m[5], px, margin],
			uniforms,
			extra,
		});
		self.step(Draw::Effect(idx));
	}

	fn draw_text(&mut self, text: &str, origin: Point, style: TextStyle) {
		if text.is_empty() || style.color.a <= 0.0 {
			return;
		}

		let Some(px) = self.pixels_per_unit() else {
			return;
		};
		let face = self.fonts.get(&style.font);
		let layout = layout_text(text, style, face);

		if layout.glyphs.is_empty() {
			return;
		}

		let pad = style.size * 0.5;
		let lo = Point::new(origin.x - pad, origin.y - pad);
		let hi = Point::new(
			origin.x + layout.width + pad,
			origin.y + layout.height + pad,
		);

		if !self.visible(lo, hi) {
			return;
		}

		let size_px = (style.size * px).clamp(1.0, 240.0);
		let size_quarter_px = (size_px * 4.0).round().clamp(4.0, 960.0) as u16;
		let color = style.color.premultiplied();
		let Affine(m) = self.device();
		let axis_aligned =
			m[1].abs() < 1e-4 && m[2].abs() < 1e-4 && (m[0] - m[3]).abs() < 1e-4 && m[0] > 0.0;

		let start = self.frame.glyphs.len() as u32;

		for glyph in &layout.glyphs {
			let local_x = origin.x + glyph.x;
			let local_y = origin.y + glyph.y;

			if axis_aligned {
				let dev_x = local_x * m[0] + m[4];
				let dev_y = local_y * m[3] + m[5];
				let sub_x = ((dev_x.fract() + 1.0).fract() * 4.0).floor() as u8 & 3;

				let key = GlyphKey {
					font: style.font,
					glyph_id: glyph.glyph_id,
					size_quarter_px,
					subpixel_x: sub_x,
				};
				let Some(entry) = self.atlas.get_or_rasterize(key, glyph.ch, size_px, face) else {
					continue;
				};
				self.frame.glyphs.push(GlyphInstance {
					rect: [
						dev_x.floor() + entry.bearing[0],
						dev_y.round() + entry.bearing[1],
						entry.rect[2] as f32,
						entry.rect[3] as f32,
					],
					atlas: [
						entry.rect[0] as f32,
						entry.rect[1] as f32,
						entry.rect[2] as f32,
						entry.rect[3] as f32,
					],
					m0: [1.0, 0.0, 0.0, 1.0],
					m1: [0.0, 0.0, 0.0, 0.0],
					color,
				});
			} else {
				let key = GlyphKey {
					font: style.font,
					glyph_id: glyph.glyph_id,
					size_quarter_px,
					subpixel_x: 0,
				};
				let Some(entry) = self.atlas.get_or_rasterize(key, glyph.ch, size_px, face) else {
					continue;
				};

				let inv_px = 1.0 / px;
				self.frame.glyphs.push(GlyphInstance {
					rect: [
						local_x + entry.bearing[0] * inv_px,
						local_y + entry.bearing[1] * inv_px,
						entry.rect[2] as f32 * inv_px,
						entry.rect[3] as f32 * inv_px,
					],
					atlas: [
						entry.rect[0] as f32,
						entry.rect[1] as f32,
						entry.rect[2] as f32,
						entry.rect[3] as f32,
					],
					m0: [m[0], m[1], m[2], m[3]],
					m1: [m[4], m[5], 0.0, 0.0],
					color,
				});
			}
		}

		let end = self.frame.glyphs.len() as u32;

		if end > start {
			self.step(Draw::Glyphs(start..end));
		}
	}

	/// Registers a fill and returns its index in the universal paint texture.
	fn paint(&mut self, paint: &Paint) -> u32 {
		let record = match paint {
			Paint::Solid(color) => solid(*color),
			Paint::LinearGradient { start, end, stops } => self.encode_linear(
				*start,
				*end,
				stops,
				TileMode::Clamp,
				ColorSpace::Srgb,
				Affine::IDENTITY,
			),
			Paint::RadialGradient {
				center,
				radius,
				stops,
			} => {
				if *radius <= 1e-6 || stops.is_empty() {
					solid(last_color(stops))
				} else {
					let row = self.ramp(stops, ColorSpace::Srgb);
					PaintRecord {
						header: [2.0, row as f32, 0.0, 0.0],
						color: [0.0; 4],
						geom: [center.x, center.y, 1.0 / radius, 0.0],
						extra: [0.0; 4],
					}
				}
			}
			Paint::LinearGradientEx {
				start,
				end,
				stops,
				tile_mode,
				color_space,
				transform,
			} => self.encode_linear(*start, *end, stops, *tile_mode, *color_space, *transform),
			Paint::TwoPointRadialGradient {
				start_center,
				start_radius,
				end_center,
				end_radius,
				stops,
				tile_mode,
				color_space,
				transform,
			} => self.encode_two_point_radial(
				*start_center,
				*start_radius,
				*end_center,
				*end_radius,
				stops,
				*tile_mode,
				*color_space,
				*transform,
			),
			Paint::SweepGradient {
				center,
				start_angle,
				end_angle,
				stops,
				tile_mode,
				color_space,
				transform,
			} => self.encode_sweep(
				*center,
				*start_angle,
				*end_angle,
				stops,
				*tile_mode,
				*color_space,
				*transform,
			),
			Paint::ImagePattern { .. } => solid(Color::TRANSPARENT),
			Paint::HdrSolid(hdr) => PaintRecord {
				header: [5.0, 0.0, 0.0, 0.0],
				color: hdr.premultiplied(),
				geom: [0.0; 4],
				extra: [0.0; 4],
			},
		};

		let index = self.frame.paints.len() as u32;
		self.frame.paints.push(record);
		index
	}

	fn encode_linear(
		&mut self,
		start: Point,
		end: Point,
		stops: &[GradientStop],
		tile_mode: TileMode,
		color_space: ColorSpace,
		transform: Affine,
	) -> PaintRecord {
		let (dx, dy) = (end.x - start.x, end.y - start.y);
		let length = dx * dx + dy * dy;

		if length <= 1e-12 || stops.is_empty() {
			return solid(last_color(stops));
		}

		let row = self.ramp(stops, color_space);
		let (has_xform, color, extra) = pack_paint_xform(transform);
		PaintRecord {
			header: [1.0, row as f32, tile_code(tile_mode), has_xform],
			color,
			geom: [start.x, start.y, dx / length, dy / length],
			extra,
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn encode_two_point_radial(
		&mut self,
		start_center: Point,
		start_radius: f32,
		end_center: Point,
		end_radius: f32,
		stops: &[GradientStop],
		tile_mode: TileMode,
		color_space: ColorSpace,
		transform: Affine,
	) -> PaintRecord {
		if stops.is_empty() {
			return solid(Color::TRANSPARENT);
		}

		let dc = Point::new(end_center.x - start_center.x, end_center.y - start_center.y);
		let dr = end_radius - start_radius;

		if dc.x.hypot(dc.y) <= 1e-6 && dr.abs() <= 1e-6 {
			return solid(last_color(stops));
		}

		let row = self.ramp(stops, color_space);
		// Shift gradient space so start_center is at the origin; that lets the
		// shader keep full affine transforms inside 4 RGBA32F texels.
		let inv = transform
			.inverse()
			.unwrap_or(Affine::IDENTITY)
			.then(Affine::translate(-start_center.x, -start_center.y));
		let Affine(m) = inv;
		PaintRecord {
			header: [3.0, row as f32, tile_code(tile_mode), 1.0],
			color: [m[0], m[1], m[2], m[3]],
			geom: [dc.x, dc.y, start_radius.max(0.0), end_radius.max(0.0)],
			extra: [m[4], m[5], 0.0, 0.0],
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn encode_sweep(
		&mut self,
		center: Point,
		start_angle: f32,
		end_angle: f32,
		stops: &[GradientStop],
		tile_mode: TileMode,
		color_space: ColorSpace,
		transform: Affine,
	) -> PaintRecord {
		let span = end_angle - start_angle;

		if span.abs() <= 1e-6 || stops.is_empty() {
			return solid(last_color(stops));
		}

		let row = self.ramp(stops, color_space);
		let (has_xform, color, extra) = pack_paint_xform(transform);
		PaintRecord {
			header: [4.0, row as f32, tile_code(tile_mode), has_xform],
			color,
			geom: [center.x, center.y, start_angle, 1.0 / span],
			extra,
		}
	}

	/// Bakes gradient stops into a ramp row in `space` and returns the row.
	fn ramp(&mut self, stops: &[GradientStop], space: ColorSpace) -> u32 {
		let row = self.frame.ramp_rows() as u32;

		for texel in 0..RAMP_WIDTH {
			let color = ramp_color_in_space(stops, texel as f32 / (RAMP_WIDTH - 1) as f32, space);
			self.frame
				.ramps
				.extend(color.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8));
		}

		row
	}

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

	fn clip_shape(&mut self, path: &Path, rule: FillRule) -> Range<u32> {
		let empty = self.frame.mesh.indices.len() as u32;
		self.tessellation(path, 0.0)
			.and_then(|tolerance| self.fill(path, rule, 0, tolerance))
			.unwrap_or(empty..empty)
	}
}

fn tile_code(mode: TileMode) -> f32 {
	match mode {
		TileMode::Clamp => 0.0,
		TileMode::Repeat => 1.0,
		TileMode::Mirror => 2.0,
		TileMode::Decal => 3.0,
	}
}

fn filter_code(filter: FilterQuality) -> f32 {
	match filter {
		FilterQuality::Nearest => 0.0,
		FilterQuality::Linear => 1.0,
		FilterQuality::Bicubic => 2.0,
	}
}

fn pack_paint_xform(transform: Affine) -> (f32, [f32; 4], [f32; 4]) {
	if transform == Affine::IDENTITY {
		return (0.0, [0.0; 4], [0.0; 4]);
	}

	let Some(Affine(m)) = transform.inverse() else {
		return (0.0, [0.0; 4], [0.0; 4]);
	};
	(1.0, [m[0], m[1], m[2], m[3]], [m[4], m[5], 0.0, 0.0])
}

fn eval_cubic(p0: Point, p1: Point, p2: Point, p3: Point, t: f32) -> Point {
	let u = 1.0 - t;
	let u2 = u * u;
	let t2 = t * t;
	Point::new(
		u2 * u * p0.x + 3.0 * u2 * t * p1.x + 3.0 * u * t2 * p2.x + t2 * t * p3.x,
		u2 * u * p0.y + 3.0 * u2 * t * p1.y + 3.0 * u * t2 * p2.y + t2 * t * p3.y,
	)
}

fn unpremul(c: [f32; 4]) -> Color {
	if c[3] <= 1e-6 {
		Color::TRANSPARENT
	} else {
		Color::rgba(c[0] / c[3], c[1] / c[3], c[2] / c[3], c[3])
	}
}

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

#[cfg(test)]
pub(crate) fn ramp_color(stops: &[GradientStop], t: f32) -> [f32; 4] {
	ramp_color_in_space(stops, t, ColorSpace::Srgb)
}

pub(crate) fn ramp_color_in_space(stops: &[GradientStop], t: f32, space: ColorSpace) -> [f32; 4] {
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

	mix_premultiplied(a.color, b.color, mix, space)
}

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
				instance: 0,
				blend: BlendMode::SrcOver,
				blurred: false,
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
		assert!(frame.mesh.vertices.is_empty());
		assert!(
			!frame
				.steps
				.iter()
				.any(|step| matches!(step.draw, Draw::ClipPush(_) | Draw::ClipPop(_)))
		);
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
		let images = HashMap::new();
		let fonts = HashMap::new();
		let mut atlas = GlyphAtlas::new();
		let first = encode_with(
			&scene, 100, 100, 1.0, &mut pool, &images, &fonts, &mut atlas,
		);
		assert_eq!(pool.stats(), (0, 2));
		let second = encode_with(
			&scene, 100, 100, 1.0, &mut pool, &images, &fonts, &mut atlas,
		);

		assert_eq!(pool.stats(), (2, 2));
		assert_eq!(first.mesh.vertices.len(), second.mesh.vertices.len());
		assert_eq!(first.mesh.indices, second.mesh.indices);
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
		assert!(frame.mesh.vertices.len() < 10_000);
	}

	#[test]
	fn an_empty_scene_still_produces_a_default_paint() {
		let frame = encode(&Scene::new(), 10, 10, 1.0);
		assert!(frame.instances.is_empty());
		assert!(frame.mesh.vertices.is_empty());
		assert_eq!(frame.paints.len(), 1);
		assert_eq!(frame.paints[0].kind(), 0);
		assert_eq!(frame.paints[0].color, [0.0; 4]);
		assert_eq!(frame.ramp_rows(), 0);
		assert_eq!(frame.steps, [] as [Step; 0]);

		assert_eq!(frame.levels(), 1);
	}

	#[test]
	fn coons_patch_subdivides_into_vertex_colored_triangles() {
		let patch = CoonsPatch::rect(
			Rect::new(0.0, 0.0, 100.0, 100.0),
			[
				Color::rgb8(255, 0, 0),
				Color::rgb8(0, 255, 0),
				Color::rgb8(0, 0, 255),
				Color::WHITE,
			],
		);
		let scene = Scene::new().fill_mesh_gradient(patch).sanitized();
		let frame = encode(&scene, 100, 100, 1.0);
		assert_eq!(
			frame.color_mesh.vertices.len(),
			(COONS_STEPS + 1) * (COONS_STEPS + 1)
		);
		assert_eq!(
			frame.color_mesh.indices.len(),
			COONS_STEPS * COONS_STEPS * 6
		);
		assert!(matches!(frame.steps[0].draw, Draw::ColorMesh(_)));
	}

	#[test]
	fn sweep_and_two_point_radial_gradients_encode_into_paint_records() {
		let sweep = Paint::SweepGradient {
			center: Point::new(50.0, 50.0),
			start_angle: 0.0,
			end_angle: std::f32::consts::TAU,
			stops: vec![
				GradientStop::new(0.0, Color::rgb8(255, 0, 0)),
				GradientStop::new(1.0, Color::rgb8(0, 0, 255)),
			],
			tile_mode: TileMode::Repeat,
			color_space: ColorSpace::Oklch,
			transform: Affine::IDENTITY,
		};
		let focal = Paint::TwoPointRadialGradient {
			start_center: Point::new(30.0, 30.0),
			start_radius: 5.0,
			end_center: Point::new(50.0, 50.0),
			end_radius: 40.0,
			stops: vec![
				GradientStop::new(0.0, Color::WHITE),
				GradientStop::new(1.0, Color::BLACK),
			],
			tile_mode: TileMode::Clamp,
			color_space: ColorSpace::Oklab,
			transform: Affine::IDENTITY,
		};
		let scene = Scene::new()
			.fill_rect(Rect::new(0.0, 0.0, 100.0, 100.0), sweep)
			.fill_rect(Rect::new(0.0, 0.0, 100.0, 100.0), focal)
			.sanitized();
		let frame = encode(&scene, 100, 100, 1.0);
		assert_eq!(frame.paints[0].kind(), 4);
		assert_eq!(frame.paints[1].kind(), 3);
		assert_eq!(frame.ramp_rows(), 2);
	}
}
