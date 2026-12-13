//! Retained 2D canvas handles, operations, and their compact binary wire
//! format (`LK2D`).
//!
//! The host owns GPU state, defined paths, and pre-recorded vector pictures.
//! A guest (or native caller) chooses [`CanvasId`], [`PathId`], [`ImageId`],
//! and [`PictureId`] handles, defines reusable paths or pictures once, and
//! sends small [`CanvasOp`] batches on subsequent frames instead of
//! re-serializing every Bezier coordinate.
//!
//! Wire layout (little endian):
//!
//! ```text
//! batch = "LK2D" version:u8 count:u32 op{count}
//! ```
//!
//! [`decode_ops`] rejects malformed headers, unknown tags, counts past protocol
//! limits, truncated payloads, and trailing bytes. [`RetainedCanvas::scene`]
//! sanitizes the resolved [`Scene`] before drawing so untrusted guests cannot
//! exhaust memory or GPU budgets.

use std::collections::HashMap;
use std::fmt;

use crate::model::*;
use crate::sanitize::*;

/// Magic bytes at the start of an encoded `LK2D` op batch.
pub const OPS_MAGIC: &[u8; 4] = b"LK2D";
/// Binary format version written and read by this crate.
pub const VERSION: u8 = 1;
/// Maximum number of ops accepted in a single batch.
pub const MAX_OPS: usize = 4_096;
/// Maximum retained paths stored per canvas.
pub const MAX_RETAINED_PATHS: usize = 2_048;
/// Maximum retained pictures stored per canvas.
pub const MAX_RETAINED_PICTURES: usize = 256;
/// Maximum canvases held in one host process.
pub const MAX_CANVASES: usize = 64;
/// Maximum nested `DrawPicture` expansion depth when resolving a scene.
pub const MAX_PICTURE_EXPANSION_DEPTH: usize = 8;

macro_rules! id {
	($(#[$doc:meta])* $name:ident) => {
		$(#[$doc])*
		#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
		#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
		pub struct $name(pub u32);

		impl fmt::Display for $name {
			fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
				self.0.fmt(formatter)
			}
		}
	};
}

id!(
	/// A host-owned 2D canvas surface, chosen by the guest or caller. A
	/// `Canvas` UI element shows the canvas with this id.
	CanvasId
);
id!(
	/// A retained vector path stored on the host for reuse across frames.
	PathId
);
id!(
	/// A retained image handle stored on the host.
	ImageId
);
id!(
	/// A retained sub-scene (vector picture) stored on the host for replay.
	PictureId
);
id!(
	/// A registered sandboxed WGSL runtime effect stored on the host.
	EffectId
);
id!(
	/// A registered TrueType/OpenType font face stored on the host.
	FontId
);

impl FontId {
	/// Built-in default font id (uses the geometric fallback font unless a
	/// TrueType face is registered at `FontId(0)`).
	pub const DEFAULT: Self = Self(0);
}

/// Why decoding a binary `LK2D` batch failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError(pub &'static str);

impl fmt::Display for DecodeError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(self.0)
	}
}

impl std::error::Error for DecodeError {}

/// One operation sent to a retained [`CanvasId`].
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
	feature = "serde",
	serde(
		tag = "type",
		rename_all = "snake_case",
		rename_all_fields = "snake_case"
	)
)]
pub enum CanvasOp {
	/// Clears the current frame's draw list while keeping retained paths and
	/// pictures.
	Clear,
	/// Replaces the current frame's draw list with an immediate [`Scene`].
	SetScene { scene: Scene },
	/// Stores or replaces a retained [`Path`] on the host under `id`.
	DefinePath { id: PathId, path: Path },
	/// Removes a retained path from the host.
	RemovePath { id: PathId },
	/// Stores or replaces a retained vector picture ([`Scene`]) under `id`.
	DefinePicture { id: PictureId, scene: Scene },
	/// Removes a retained picture from the host.
	RemovePicture { id: PictureId },
	/// Appends an immediate [`Command`] to the current frame.
	Append(Command),
	/// Fills a previously defined retained path by [`PathId`].
	FillRetainedPath {
		id: PathId,
		rule: FillRule,
		paint: Paint,
	},
	/// Strokes a previously defined retained path by [`PathId`].
	StrokeRetainedPath {
		id: PathId,
		stroke: Stroke,
		paint: Paint,
	},
	/// Clips subsequent drawing to a previously defined retained path.
	PushClipRetainedPath { id: PathId, rule: FillRule },
	/// Replays a previously defined retained picture into the current frame.
	DrawPicture { id: PictureId },
}

/// Encodes `ops` into the compact little-endian `LK2D` binary format.
#[must_use]
pub fn encode_ops(ops: &[CanvasOp]) -> Vec<u8> {
	let mut out = Vec::with_capacity(9 + ops.len() * 16);
	out.extend_from_slice(OPS_MAGIC);
	out.push(VERSION);
	write_u32(&mut out, ops.len().min(u32::MAX as usize) as u32);

	for op in ops {
		encode_op(&mut out, op);
	}

	out
}

/// Decodes a binary `LK2D` op batch, rejecting malformed or over-limit input.
pub fn decode_ops(bytes: &[u8]) -> Result<Vec<CanvasOp>, DecodeError> {
	let mut reader = Reader::new(bytes);
	let magic = reader.bytes(4)?;

	if magic != OPS_MAGIC {
		return Err(DecodeError("invalid LK2D magic header"));
	}

	let version = reader.u8()?;

	if version != VERSION {
		return Err(DecodeError("unsupported LK2D protocol version"));
	}

	let count = reader.u32()? as usize;

	if count > MAX_OPS {
		return Err(DecodeError("LK2D op count exceeds limit"));
	}

	let mut ops = Vec::with_capacity(count.min(256));

	for _ in 0..count {
		ops.push(decode_op(&mut reader)?);
	}

	if !reader.is_empty() {
		return Err(DecodeError("trailing bytes after LK2D batch"));
	}

	Ok(ops)
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
	out.extend_from_slice(&value.to_le_bytes());
}

fn write_f32(out: &mut Vec<u8>, value: f32) {
	out.extend_from_slice(&value.to_le_bytes());
}

fn write_point(out: &mut Vec<u8>, point: Point) {
	write_f32(out, point.x);
	write_f32(out, point.y);
}

fn write_rect(out: &mut Vec<u8>, rect: Rect) {
	write_f32(out, rect.x);
	write_f32(out, rect.y);
	write_f32(out, rect.width);
	write_f32(out, rect.height);
}

fn write_radii(out: &mut Vec<u8>, radii: CornerRadii) {
	write_f32(out, radii.top_left);
	write_f32(out, radii.top_right);
	write_f32(out, radii.bottom_right);
	write_f32(out, radii.bottom_left);
}

fn write_color(out: &mut Vec<u8>, color: Color) {
	write_f32(out, color.r);
	write_f32(out, color.g);
	write_f32(out, color.b);
	write_f32(out, color.a);
}

fn write_affine(out: &mut Vec<u8>, affine: Affine) {
	for value in affine.0 {
		write_f32(out, value);
	}
}

fn write_fill_rule(out: &mut Vec<u8>, rule: FillRule) {
	out.push(match rule {
		FillRule::NonZero => 0,
		FillRule::EvenOdd => 1,
	});
}

fn write_stroke(out: &mut Vec<u8>, stroke: Stroke) {
	write_f32(out, stroke.width);
	out.push(match stroke.cap {
		LineCap::Butt => 0,
		LineCap::Round => 1,
		LineCap::Square => 2,
	});
	out.push(match stroke.join {
		LineJoin::Miter => 0,
		LineJoin::Round => 1,
		LineJoin::Bevel => 2,
	});

	write_f32(out, stroke.miter_limit);
	out.push(match stroke.alignment {
		StrokeAlignment::Center => 0,
		StrokeAlignment::Inner => 1,
		StrokeAlignment::Outer => 2,
	});

	let dash_len = stroke.dash.len.min(8);
	out.push(dash_len);

	if dash_len > 0 {
		write_f32(out, stroke.dash.offset);

		for &v in &stroke.dash.intervals[..dash_len as usize] {
			write_f32(out, v);
		}
	}
}

fn write_stops(out: &mut Vec<u8>, stops: &[GradientStop]) {
	write_u32(out, stops.len().min(u32::MAX as usize) as u32);

	for stop in stops {
		write_f32(out, stop.offset);
		write_color(out, stop.color);
	}
}

fn write_tile_mode(out: &mut Vec<u8>, mode: TileMode) {
	out.push(match mode {
		TileMode::Clamp => 0,
		TileMode::Repeat => 1,
		TileMode::Mirror => 2,
		TileMode::Decal => 3,
	});
}

fn write_color_space(out: &mut Vec<u8>, space: ColorSpace) {
	out.push(match space {
		ColorSpace::Srgb => 0,
		ColorSpace::LinearSrgb => 1,
		ColorSpace::Oklab => 2,
		ColorSpace::Oklch => 3,
	});
}

fn write_filter_quality(out: &mut Vec<u8>, filter: FilterQuality) {
	out.push(match filter {
		FilterQuality::Nearest => 0,
		FilterQuality::Linear => 1,
		FilterQuality::Bicubic => 2,
	});
}

fn write_blend_mode(out: &mut Vec<u8>, mode: BlendMode) {
	out.push(match mode {
		BlendMode::SrcOver => 0,
		BlendMode::Src => 1,
		BlendMode::DstOver => 2,
		BlendMode::SrcIn => 3,
		BlendMode::DstIn => 4,
		BlendMode::SrcOut => 5,
		BlendMode::DstOut => 6,
		BlendMode::SrcAtop => 7,
		BlendMode::Xor => 8,
		BlendMode::Plus => 9,
		BlendMode::Multiply => 10,
		BlendMode::Screen => 11,
		BlendMode::Overlay => 12,
		BlendMode::Darken => 13,
		BlendMode::Lighten => 14,
		BlendMode::ColorDodge => 15,
		BlendMode::ColorBurn => 16,
		BlendMode::HardLight => 17,
		BlendMode::SoftLight => 18,
		BlendMode::Difference => 19,
		BlendMode::Exclusion => 20,
		BlendMode::Hue => 21,
		BlendMode::Saturation => 22,
		BlendMode::Color => 23,
		BlendMode::Luminosity => 24,
	});
}

fn write_paint(out: &mut Vec<u8>, paint: &Paint) {
	match paint {
		Paint::Solid(color) => {
			out.push(0);
			write_color(out, *color);
		}
		Paint::LinearGradient { start, end, stops } => {
			out.push(1);
			write_point(out, *start);
			write_point(out, *end);
			write_stops(out, stops);
		}
		Paint::RadialGradient {
			center,
			radius,
			stops,
		} => {
			out.push(2);
			write_point(out, *center);
			write_f32(out, *radius);
			write_stops(out, stops);
		}
		Paint::LinearGradientEx {
			start,
			end,
			stops,
			tile_mode,
			color_space,
			transform,
		} => {
			out.push(3);
			write_point(out, *start);
			write_point(out, *end);
			write_tile_mode(out, *tile_mode);
			write_color_space(out, *color_space);
			write_affine(out, *transform);
			write_stops(out, stops);
		}
		Paint::TwoPointRadialGradient {
			start_center,
			start_radius,
			end_center,
			end_radius,
			stops,
			tile_mode,
			color_space,
			transform,
		} => {
			out.push(4);
			write_point(out, *start_center);
			write_f32(out, *start_radius);
			write_point(out, *end_center);
			write_f32(out, *end_radius);
			write_tile_mode(out, *tile_mode);
			write_color_space(out, *color_space);
			write_affine(out, *transform);
			write_stops(out, stops);
		}
		Paint::SweepGradient {
			center,
			start_angle,
			end_angle,
			stops,
			tile_mode,
			color_space,
			transform,
		} => {
			out.push(5);
			write_point(out, *center);
			write_f32(out, *start_angle);
			write_f32(out, *end_angle);
			write_tile_mode(out, *tile_mode);
			write_color_space(out, *color_space);
			write_affine(out, *transform);
			write_stops(out, stops);
		}
		Paint::ImagePattern {
			image,
			tile_x,
			tile_y,
			transform,
			filter,
			opacity,
		} => {
			out.push(6);
			write_u32(out, image.0);
			write_tile_mode(out, *tile_x);
			write_tile_mode(out, *tile_y);
			write_affine(out, *transform);
			write_filter_quality(out, *filter);
			write_f32(out, *opacity);
		}
		Paint::HdrSolid(color) => {
			out.push(7);
			write_f32(out, color.r);
			write_f32(out, color.g);
			write_f32(out, color.b);
			write_f32(out, color.a);
		}
	}
}

fn write_path(out: &mut Vec<u8>, path: &Path) {
	write_u32(out, path.commands.len().min(u32::MAX as usize) as u32);

	for command in &path.commands {
		match *command {
			PathCommand::MoveTo(p) => {
				out.push(0);
				write_point(out, p);
			}
			PathCommand::LineTo(p) => {
				out.push(1);
				write_point(out, p);
			}
			PathCommand::QuadTo(c, p) => {
				out.push(2);
				write_point(out, c);
				write_point(out, p);
			}
			PathCommand::CubicTo(c1, c2, p) => {
				out.push(3);
				write_point(out, c1);
				write_point(out, c2);
				write_point(out, p);
			}
			PathCommand::Close => out.push(4),
		}
	}
}

#[allow(clippy::too_many_lines)]
fn write_command(out: &mut Vec<u8>, command: &Command) {
	match command {
		Command::FillRect {
			rect,
			radii,
			paint,
			border,
		} => {
			out.push(0);
			write_rect(out, *rect);
			write_radii(out, *radii);
			write_paint(out, paint);
			match border {
				None => out.push(0),
				Some(border) => {
					out.push(1);
					write_f32(out, border.width);
					write_color(out, border.color);
				}
			}
		}
		Command::BoxShadow {
			rect,
			radii,
			shadow,
		} => {
			out.push(1);
			write_rect(out, *rect);
			write_radii(out, *radii);
			write_f32(out, shadow.offset_x);
			write_f32(out, shadow.offset_y);
			write_f32(out, shadow.blur);
			write_f32(out, shadow.spread);
			write_color(out, shadow.color);
		}
		Command::FillPath { path, rule, paint } => {
			out.push(2);
			write_path(out, path);
			write_fill_rule(out, *rule);
			write_paint(out, paint);
		}
		Command::StrokePath {
			path,
			stroke,
			paint,
		} => {
			out.push(3);
			write_path(out, path);
			write_stroke(out, *stroke);
			write_paint(out, paint);
		}
		Command::PushClip { rect, radii } => {
			out.push(4);
			write_rect(out, *rect);
			write_radii(out, *radii);
		}
		Command::PushClipPath { path, rule } => {
			out.push(5);
			write_path(out, path);
			write_fill_rule(out, *rule);
		}
		Command::PopClip => out.push(6),
		Command::PushLayer { opacity } => {
			out.push(7);
			write_f32(out, *opacity);
		}
		Command::PopLayer => out.push(8),
		Command::PushTransform(affine) => {
			out.push(9);
			write_affine(out, *affine);
		}
		Command::PopTransform => out.push(10),
		Command::FillMeshGradient { patch } => {
			out.push(11);
			for p in patch.corners {
				write_point(out, p);
			}
			for c in patch.colors {
				write_color(out, c);
			}
			for p in patch.top {
				write_point(out, p);
			}
			for p in patch.right {
				write_point(out, p);
			}
			for p in patch.bottom {
				write_point(out, p);
			}
			for p in patch.left {
				write_point(out, p);
			}

			write_color_space(out, patch.color_space);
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
			out.push(12);
			write_u32(out, image.0);
			write_rect(out, *dst);
			match src {
				None => out.push(0),
				Some(r) => {
					out.push(1);
					write_rect(out, *r);
				}
			}

			write_radii(out, *radii);
			write_filter_quality(out, *filter);
			write_color(out, *tint);
			write_f32(out, *opacity);
			match nine_slice {
				None => out.push(0),
				Some(ns) => {
					out.push(1);
					write_f32(out, ns.left);
					write_f32(out, ns.top);
					write_f32(out, ns.right);
					write_f32(out, ns.bottom);
				}
			}
		}
		Command::BackdropFilter {
			rect,
			radii,
			filter,
		} => {
			out.push(13);
			write_rect(out, *rect);
			write_radii(out, *radii);
			match *filter {
				BackdropEffect::Blur {
					radius,
					saturation,
					tint,
				} => {
					out.push(0);
					write_f32(out, radius);
					write_f32(out, saturation);
					write_color(out, tint);
				}
				BackdropEffect::LiquidGlass {
					blur_radius,
					refraction,
					dispersion,
					fresnel_strength,
					tint,
					edge_thickness,
				} => {
					out.push(1);
					write_f32(out, blur_radius);
					write_f32(out, refraction);
					write_f32(out, dispersion);
					write_f32(out, fresnel_strength);
					write_color(out, tint);
					write_f32(out, edge_thickness);
				}
			}
		}
		Command::DrawEffect {
			effect,
			rect,
			radii,
			uniforms,
			extra,
		} => {
			out.push(14);
			write_u32(out, effect.0);
			write_rect(out, *rect);
			write_radii(out, *radii);
			for v in *uniforms {
				write_f32(out, v);
			}
			for v in *extra {
				write_f32(out, v);
			}
		}
		Command::PushLayerWith {
			opacity,
			blend,
			effect,
		} => {
			out.push(15);
			write_f32(out, *opacity);
			write_blend_mode(out, *blend);
			match effect {
				None => out.push(0),
				Some(LayerEffect::Blur { radius }) => {
					out.push(1);
					write_f32(out, *radius);
				}
			}
		}
		Command::DrawText {
			text,
			origin,
			style,
		} => {
			out.push(16);
			let bytes = text.as_bytes();
			let len = bytes.len().min(MAX_TEXT_BYTES);
			write_u32(out, len as u32);
			out.extend_from_slice(&bytes[..len]);
			write_point(out, *origin);
			write_u32(out, style.font.0);
			write_f32(out, style.size);
			write_f32(out, style.line_height);
			write_f32(out, style.letter_spacing);
			out.push(match style.align {
				TextAlign::Start => 0,
				TextAlign::Center => 1,
				TextAlign::End => 2,
			});
			match style.max_width {
				None => out.push(0),
				Some(width) => {
					out.push(1);
					write_f32(out, width);
				}
			}

			write_color(out, style.color);
		}
	}
}

fn write_scene(out: &mut Vec<u8>, scene: &Scene) {
	write_u32(out, scene.commands.len().min(u32::MAX as usize) as u32);

	for command in &scene.commands {
		write_command(out, command);
	}
}

fn encode_op(out: &mut Vec<u8>, op: &CanvasOp) {
	match op {
		CanvasOp::Clear => out.push(0),
		CanvasOp::SetScene { scene } => {
			out.push(1);
			write_scene(out, scene);
		}
		CanvasOp::DefinePath { id, path } => {
			out.push(2);
			write_u32(out, id.0);
			write_path(out, path);
		}
		CanvasOp::RemovePath { id } => {
			out.push(3);
			write_u32(out, id.0);
		}
		CanvasOp::DefinePicture { id, scene } => {
			out.push(4);
			write_u32(out, id.0);
			write_scene(out, scene);
		}
		CanvasOp::RemovePicture { id } => {
			out.push(5);
			write_u32(out, id.0);
		}
		CanvasOp::Append(command) => {
			out.push(6);
			write_command(out, command);
		}
		CanvasOp::FillRetainedPath { id, rule, paint } => {
			out.push(7);
			write_u32(out, id.0);
			write_fill_rule(out, *rule);
			write_paint(out, paint);
		}
		CanvasOp::StrokeRetainedPath { id, stroke, paint } => {
			out.push(8);
			write_u32(out, id.0);
			write_stroke(out, *stroke);
			write_paint(out, paint);
		}
		CanvasOp::PushClipRetainedPath { id, rule } => {
			out.push(9);
			write_u32(out, id.0);
			write_fill_rule(out, *rule);
		}
		CanvasOp::DrawPicture { id } => {
			out.push(10);
			write_u32(out, id.0);
		}
	}
}

struct Reader<'a> {
	bytes: &'a [u8],
}

impl<'a> Reader<'a> {
	fn new(bytes: &'a [u8]) -> Self {
		Self { bytes }
	}

	fn is_empty(&self) -> bool {
		self.bytes.is_empty()
	}

	fn bytes(&mut self, len: usize) -> Result<&'a [u8], DecodeError> {
		if self.bytes.len() < len {
			return Err(DecodeError("unexpected end of LK2D payload"));
		}

		let (head, tail) = self.bytes.split_at(len);
		self.bytes = tail;
		Ok(head)
	}

	fn u8(&mut self) -> Result<u8, DecodeError> {
		Ok(self.bytes(1)?[0])
	}

	fn u32(&mut self) -> Result<u32, DecodeError> {
		let raw: [u8; 4] = self
			.bytes(4)?
			.try_into()
			.map_err(|_| DecodeError("unexpected end of LK2D u32"))?;
		Ok(u32::from_le_bytes(raw))
	}

	fn f32(&mut self) -> Result<f32, DecodeError> {
		let raw: [u8; 4] = self
			.bytes(4)?
			.try_into()
			.map_err(|_| DecodeError("unexpected end of LK2D f32"))?;
		Ok(f32::from_le_bytes(raw))
	}

	fn point(&mut self) -> Result<Point, DecodeError> {
		Ok(Point::new(self.f32()?, self.f32()?))
	}

	fn rect(&mut self) -> Result<Rect, DecodeError> {
		Ok(Rect::new(
			self.f32()?,
			self.f32()?,
			self.f32()?,
			self.f32()?,
		))
	}

	fn radii(&mut self) -> Result<CornerRadii, DecodeError> {
		Ok(CornerRadii {
			top_left: self.f32()?,
			top_right: self.f32()?,
			bottom_right: self.f32()?,
			bottom_left: self.f32()?,
		})
	}

	fn color(&mut self) -> Result<Color, DecodeError> {
		Ok(Color::rgba(
			self.f32()?,
			self.f32()?,
			self.f32()?,
			self.f32()?,
		))
	}

	fn affine(&mut self) -> Result<Affine, DecodeError> {
		Ok(Affine([
			self.f32()?,
			self.f32()?,
			self.f32()?,
			self.f32()?,
			self.f32()?,
			self.f32()?,
		]))
	}

	fn fill_rule(&mut self) -> Result<FillRule, DecodeError> {
		match self.u8()? {
			0 => Ok(FillRule::NonZero),
			1 => Ok(FillRule::EvenOdd),
			_ => Err(DecodeError("unknown LK2D fill rule")),
		}
	}

	fn stroke(&mut self) -> Result<Stroke, DecodeError> {
		let width = self.f32()?;

		let cap = match self.u8()? {
			0 => LineCap::Butt,
			1 => LineCap::Round,
			2 => LineCap::Square,
			_ => return Err(DecodeError("unknown LK2D line cap")),
		};

		let join = match self.u8()? {
			0 => LineJoin::Miter,
			1 => LineJoin::Round,
			2 => LineJoin::Bevel,
			_ => return Err(DecodeError("unknown LK2D line join")),
		};

		let miter_limit = self.f32()?;

		let alignment = match self.u8()? {
			0 => StrokeAlignment::Center,
			1 => StrokeAlignment::Inner,
			2 => StrokeAlignment::Outer,
			_ => return Err(DecodeError("unknown LK2D stroke alignment")),
		};

		let dash_len = self.u8()?;

		if dash_len > 8 {
			return Err(DecodeError("LK2D dash pattern exceeds 8 intervals"));
		}

		let mut dash = DashPattern::default();

		if dash_len > 0 {
			dash.len = dash_len;
			dash.offset = self.f32()?;

			for i in 0..dash_len as usize {
				dash.intervals[i] = self.f32()?;
			}
		}

		Ok(Stroke {
			width,
			cap,
			join,
			miter_limit,
			alignment,
			dash,
		})
	}

	fn tile_mode(&mut self) -> Result<TileMode, DecodeError> {
		match self.u8()? {
			0 => Ok(TileMode::Clamp),
			1 => Ok(TileMode::Repeat),
			2 => Ok(TileMode::Mirror),
			3 => Ok(TileMode::Decal),
			_ => Err(DecodeError("unknown LK2D tile mode")),
		}
	}

	fn color_space(&mut self) -> Result<ColorSpace, DecodeError> {
		match self.u8()? {
			0 => Ok(ColorSpace::Srgb),
			1 => Ok(ColorSpace::LinearSrgb),
			2 => Ok(ColorSpace::Oklab),
			3 => Ok(ColorSpace::Oklch),
			_ => Err(DecodeError("unknown LK2D colour space")),
		}
	}

	fn filter_quality(&mut self) -> Result<FilterQuality, DecodeError> {
		match self.u8()? {
			0 => Ok(FilterQuality::Nearest),
			1 => Ok(FilterQuality::Linear),
			2 => Ok(FilterQuality::Bicubic),
			_ => Err(DecodeError("unknown LK2D filter quality")),
		}
	}

	fn blend_mode(&mut self) -> Result<BlendMode, DecodeError> {
		match self.u8()? {
			0 => Ok(BlendMode::SrcOver),
			1 => Ok(BlendMode::Src),
			2 => Ok(BlendMode::DstOver),
			3 => Ok(BlendMode::SrcIn),
			4 => Ok(BlendMode::DstIn),
			5 => Ok(BlendMode::SrcOut),
			6 => Ok(BlendMode::DstOut),
			7 => Ok(BlendMode::SrcAtop),
			8 => Ok(BlendMode::Xor),
			9 => Ok(BlendMode::Plus),
			10 => Ok(BlendMode::Multiply),
			11 => Ok(BlendMode::Screen),
			12 => Ok(BlendMode::Overlay),
			13 => Ok(BlendMode::Darken),
			14 => Ok(BlendMode::Lighten),
			15 => Ok(BlendMode::ColorDodge),
			16 => Ok(BlendMode::ColorBurn),
			17 => Ok(BlendMode::HardLight),
			18 => Ok(BlendMode::SoftLight),
			19 => Ok(BlendMode::Difference),
			20 => Ok(BlendMode::Exclusion),
			21 => Ok(BlendMode::Hue),
			22 => Ok(BlendMode::Saturation),
			23 => Ok(BlendMode::Color),
			24 => Ok(BlendMode::Luminosity),
			_ => Err(DecodeError("unknown LK2D blend mode")),
		}
	}

	fn stops(&mut self) -> Result<Vec<GradientStop>, DecodeError> {
		let count = self.u32()? as usize;

		if count > MAX_GRADIENT_STOPS {
			return Err(DecodeError("LK2D gradient stop count exceeds limit"));
		}

		let mut stops = Vec::with_capacity(count);

		for _ in 0..count {
			stops.push(GradientStop::new(self.f32()?, self.color()?));
		}

		Ok(stops)
	}

	fn paint(&mut self) -> Result<Paint, DecodeError> {
		match self.u8()? {
			0 => Ok(Paint::Solid(self.color()?)),
			1 => Ok(Paint::LinearGradient {
				start: self.point()?,
				end: self.point()?,
				stops: self.stops()?,
			}),
			2 => Ok(Paint::RadialGradient {
				center: self.point()?,
				radius: self.f32()?,
				stops: self.stops()?,
			}),
			3 => Ok(Paint::LinearGradientEx {
				start: self.point()?,
				end: self.point()?,
				tile_mode: self.tile_mode()?,
				color_space: self.color_space()?,
				transform: self.affine()?,
				stops: self.stops()?,
			}),
			4 => Ok(Paint::TwoPointRadialGradient {
				start_center: self.point()?,
				start_radius: self.f32()?,
				end_center: self.point()?,
				end_radius: self.f32()?,
				tile_mode: self.tile_mode()?,
				color_space: self.color_space()?,
				transform: self.affine()?,
				stops: self.stops()?,
			}),
			5 => Ok(Paint::SweepGradient {
				center: self.point()?,
				start_angle: self.f32()?,
				end_angle: self.f32()?,
				tile_mode: self.tile_mode()?,
				color_space: self.color_space()?,
				transform: self.affine()?,
				stops: self.stops()?,
			}),
			6 => Ok(Paint::ImagePattern {
				image: ImageId(self.u32()?),
				tile_x: self.tile_mode()?,
				tile_y: self.tile_mode()?,
				transform: self.affine()?,
				filter: self.filter_quality()?,
				opacity: self.f32()?,
			}),
			7 => Ok(Paint::HdrSolid(HdrColor::linear(
				self.f32()?,
				self.f32()?,
				self.f32()?,
				self.f32()?,
			))),
			_ => Err(DecodeError("unknown LK2D paint kind")),
		}
	}

	fn path(&mut self) -> Result<Path, DecodeError> {
		let count = self.u32()? as usize;

		if count > MAX_PATH_COMMANDS {
			return Err(DecodeError("LK2D path command count exceeds limit"));
		}

		let mut commands = Vec::with_capacity(count.min(256));

		for _ in 0..count {
			let command = match self.u8()? {
				0 => PathCommand::MoveTo(self.point()?),
				1 => PathCommand::LineTo(self.point()?),
				2 => PathCommand::QuadTo(self.point()?, self.point()?),
				3 => PathCommand::CubicTo(self.point()?, self.point()?, self.point()?),
				4 => PathCommand::Close,
				_ => return Err(DecodeError("unknown LK2D path command")),
			};

			commands.push(command);
		}

		Ok(Path { commands })
	}

	#[allow(clippy::too_many_lines)]
	fn command(&mut self) -> Result<Command, DecodeError> {
		match self.u8()? {
			0 => {
				let rect = self.rect()?;
				let radii = self.radii()?;
				let paint = self.paint()?;
				let border = match self.u8()? {
					0 => None,
					1 => Some(Border {
						width: self.f32()?,
						color: self.color()?,
					}),
					_ => return Err(DecodeError("invalid LK2D optional border tag")),
				};

				Ok(Command::FillRect {
					rect,
					radii,
					paint,
					border,
				})
			}
			1 => Ok(Command::BoxShadow {
				rect: self.rect()?,
				radii: self.radii()?,
				shadow: BoxShadow {
					offset_x: self.f32()?,
					offset_y: self.f32()?,
					blur: self.f32()?,
					spread: self.f32()?,
					color: self.color()?,
				},
			}),
			2 => Ok(Command::FillPath {
				path: self.path()?,
				rule: self.fill_rule()?,
				paint: self.paint()?,
			}),
			3 => Ok(Command::StrokePath {
				path: self.path()?,
				stroke: self.stroke()?,
				paint: self.paint()?,
			}),
			4 => Ok(Command::PushClip {
				rect: self.rect()?,
				radii: self.radii()?,
			}),
			5 => Ok(Command::PushClipPath {
				path: self.path()?,
				rule: self.fill_rule()?,
			}),
			6 => Ok(Command::PopClip),
			7 => Ok(Command::PushLayer {
				opacity: self.f32()?,
			}),
			8 => Ok(Command::PopLayer),
			9 => Ok(Command::PushTransform(self.affine()?)),
			10 => Ok(Command::PopTransform),
			11 => Ok(Command::FillMeshGradient {
				patch: Box::new(CoonsPatch {
					corners: [self.point()?, self.point()?, self.point()?, self.point()?],
					colors: [self.color()?, self.color()?, self.color()?, self.color()?],
					top: [self.point()?, self.point()?],
					right: [self.point()?, self.point()?],
					bottom: [self.point()?, self.point()?],
					left: [self.point()?, self.point()?],
					color_space: self.color_space()?,
				}),
			}),
			12 => {
				let image = ImageId(self.u32()?);
				let dst = self.rect()?;
				let src = match self.u8()? {
					0 => None,
					1 => Some(self.rect()?),
					_ => return Err(DecodeError("invalid LK2D optional src rect tag")),
				};

				let radii = self.radii()?;
				let filter = self.filter_quality()?;
				let tint = self.color()?;
				let opacity = self.f32()?;
				let nine_slice = match self.u8()? {
					0 => None,
					1 => Some(NineSlice {
						left: self.f32()?,
						top: self.f32()?,
						right: self.f32()?,
						bottom: self.f32()?,
					}),
					_ => return Err(DecodeError("invalid LK2D optional nine-slice tag")),
				};

				Ok(Command::DrawImage {
					image,
					dst,
					src,
					radii,
					filter,
					tint,
					opacity,
					nine_slice,
				})
			}
			13 => {
				let rect = self.rect()?;
				let radii = self.radii()?;
				let filter = match self.u8()? {
					0 => BackdropEffect::Blur {
						radius: self.f32()?,
						saturation: self.f32()?,
						tint: self.color()?,
					},
					1 => BackdropEffect::LiquidGlass {
						blur_radius: self.f32()?,
						refraction: self.f32()?,
						dispersion: self.f32()?,
						fresnel_strength: self.f32()?,
						tint: self.color()?,
						edge_thickness: self.f32()?,
					},
					_ => return Err(DecodeError("unknown LK2D backdrop filter kind")),
				};

				Ok(Command::BackdropFilter {
					rect,
					radii,
					filter,
				})
			}
			14 => Ok(Command::DrawEffect {
				effect: EffectId(self.u32()?),
				rect: self.rect()?,
				radii: self.radii()?,
				uniforms: [self.f32()?, self.f32()?, self.f32()?, self.f32()?],
				extra: [self.f32()?, self.f32()?, self.f32()?, self.f32()?],
			}),
			15 => {
				let opacity = self.f32()?;
				let blend = self.blend_mode()?;
				let effect = match self.u8()? {
					0 => None,
					1 => Some(LayerEffect::Blur {
						radius: self.f32()?,
					}),
					_ => return Err(DecodeError("unknown LK2D layer effect kind")),
				};

				Ok(Command::PushLayerWith {
					opacity,
					blend,
					effect,
				})
			}
			16 => {
				let len = self.u32()? as usize;
				if len > MAX_TEXT_BYTES {
					return Err(DecodeError("LK2D text length exceeds limit"));
				}

				let bytes = self.bytes(len)?;
				let text = std::str::from_utf8(bytes)
					.map_err(|_| DecodeError("LK2D text is not valid UTF-8"))?
					.to_owned();
				let origin = self.point()?;
				let font = FontId(self.u32()?);
				let size = self.f32()?;
				let line_height = self.f32()?;
				let letter_spacing = self.f32()?;
				let align = match self.u8()? {
					0 => TextAlign::Start,
					1 => TextAlign::Center,
					2 => TextAlign::End,
					_ => return Err(DecodeError("unknown LK2D text align")),
				};
				let max_width = match self.u8()? {
					0 => None,
					1 => Some(self.f32()?),
					_ => return Err(DecodeError("invalid LK2D text max_width flag")),
				};

				let color = self.color()?;
				Ok(Command::DrawText {
					text,
					origin,
					style: TextStyle {
						font,
						size,
						line_height,
						letter_spacing,
						align,
						max_width,
						color,
					},
				})
			}
			_ => Err(DecodeError("unknown LK2D draw command")),
		}
	}

	fn scene(&mut self) -> Result<Scene, DecodeError> {
		let count = self.u32()? as usize;

		if count > MAX_COMMANDS {
			return Err(DecodeError("LK2D scene command count exceeds limit"));
		}

		let mut commands = Vec::with_capacity(count.min(256));

		for _ in 0..count {
			commands.push(self.command()?);
		}

		Ok(Scene { commands })
	}
}

fn decode_op(reader: &mut Reader<'_>) -> Result<CanvasOp, DecodeError> {
	match reader.u8()? {
		0 => Ok(CanvasOp::Clear),
		1 => Ok(CanvasOp::SetScene {
			scene: reader.scene()?,
		}),
		2 => Ok(CanvasOp::DefinePath {
			id: PathId(reader.u32()?),
			path: reader.path()?,
		}),
		3 => Ok(CanvasOp::RemovePath {
			id: PathId(reader.u32()?),
		}),
		4 => Ok(CanvasOp::DefinePicture {
			id: PictureId(reader.u32()?),
			scene: reader.scene()?,
		}),
		5 => Ok(CanvasOp::RemovePicture {
			id: PictureId(reader.u32()?),
		}),
		6 => Ok(CanvasOp::Append(reader.command()?)),
		7 => Ok(CanvasOp::FillRetainedPath {
			id: PathId(reader.u32()?),
			rule: reader.fill_rule()?,
			paint: reader.paint()?,
		}),
		8 => Ok(CanvasOp::StrokeRetainedPath {
			id: PathId(reader.u32()?),
			stroke: reader.stroke()?,
			paint: reader.paint()?,
		}),
		9 => Ok(CanvasOp::PushClipRetainedPath {
			id: PathId(reader.u32()?),
			rule: reader.fill_rule()?,
		}),
		10 => Ok(CanvasOp::DrawPicture {
			id: PictureId(reader.u32()?),
		}),
		_ => Err(DecodeError("unknown LK2D op tag")),
	}
}

/// One retained entry inside a [`RetainedCanvas`]'s active frame list.
#[derive(Clone, Debug)]
enum RetainedEntry {
	Immediate(Command),
	FillPath {
		id: PathId,
		rule: FillRule,
		paint: Paint,
	},
	StrokePath {
		id: PathId,
		stroke: Stroke,
		paint: Paint,
	},
	PushClipPath {
		id: PathId,
		rule: FillRule,
	},
	DrawPicture(PictureId),
}

/// Host-side state for one retained 2D canvas.
///
/// Stores bounded retained paths and pictures alongside the active frame's
/// draw list. Calling [`RetainedCanvas::scene`] lazily resolves and sanitizes
/// the display list only when ops have modified it since the last frame.
#[derive(Clone, Debug, Default)]
pub struct RetainedCanvas {
	paths: HashMap<PathId, Path>,
	pictures: HashMap<PictureId, Scene>,
	entries: Vec<RetainedEntry>,
	resolved: Scene,
	dirty: bool,
	generation: u64,
}

impl RetainedCanvas {
	/// An empty retained canvas.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Monotonically increasing revision bumped whenever ops change this canvas.
	#[must_use]
	pub fn generation(&self) -> u64 {
		self.generation
	}

	/// Number of retained paths currently stored.
	#[must_use]
	pub fn path_count(&self) -> usize {
		self.paths.len()
	}

	/// Number of retained pictures currently stored.
	#[must_use]
	pub fn picture_count(&self) -> usize {
		self.pictures.len()
	}

	/// Replaces the current frame directly with `scene`, keeping retained
	/// resources intact.
	pub fn set_scene(&mut self, scene: Scene) {
		self.entries.clear();
		self.entries.extend(
			scene
				.commands
				.into_iter()
				.take(MAX_COMMANDS)
				.map(RetainedEntry::Immediate),
		);
		self.mark_dirty();
	}

	/// Applies a batch of [`CanvasOp`]s in order.
	pub fn apply(&mut self, ops: &[CanvasOp]) {
		if ops.is_empty() {
			return;
		}

		for op in ops.iter().take(MAX_OPS) {
			self.apply_one(op);
		}

		self.mark_dirty();
	}

	/// Decodes and applies a binary `LK2D` op batch.
	pub fn apply_binary(&mut self, bytes: &[u8]) -> Result<(), DecodeError> {
		let ops = decode_ops(bytes)?;
		self.apply(&ops);
		Ok(())
	}

	/// Resolves retained path/picture references and returns the sanitized
	/// [`Scene`], caching it until further ops arrive.
	pub fn scene(&mut self) -> &Scene {
		if self.dirty {
			let mut commands = Vec::with_capacity(self.entries.len());

			for entry in &self.entries {
				if commands.len() >= MAX_COMMANDS {
					break;
				}

				match entry {
					RetainedEntry::Immediate(command) => commands.push(command.clone()),
					RetainedEntry::FillPath { id, rule, paint } => {
						if let Some(path) = self.paths.get(id) {
							commands.push(Command::FillPath {
								path: path.clone(),
								rule: *rule,
								paint: paint.clone(),
							});
						}
					}
					RetainedEntry::StrokePath { id, stroke, paint } => {
						if let Some(path) = self.paths.get(id) {
							commands.push(Command::StrokePath {
								path: path.clone(),
								stroke: *stroke,
								paint: paint.clone(),
							});
						}
					}
					RetainedEntry::PushClipPath { id, rule } => {
						let path = self.paths.get(id).cloned().unwrap_or_default();
						commands.push(Command::PushClipPath { path, rule: *rule });
					}
					RetainedEntry::DrawPicture(id) => {
						if let Some(picture) = self.pictures.get(id) {
							let remaining = MAX_COMMANDS.saturating_sub(commands.len());
							commands.extend(picture.commands.iter().take(remaining).cloned());
						}
					}
				}
			}

			self.resolved = Scene { commands }.sanitized();
			self.dirty = false;
		}
		&self.resolved
	}

	fn mark_dirty(&mut self) {
		self.dirty = true;
		self.generation = self.generation.saturating_add(1);
	}

	fn apply_one(&mut self, op: &CanvasOp) {
		match op {
			CanvasOp::Clear => self.entries.clear(),
			CanvasOp::SetScene { scene } => {
				self.entries.clear();
				self.entries.extend(
					scene
						.commands
						.iter()
						.take(MAX_COMMANDS)
						.cloned()
						.map(RetainedEntry::Immediate),
				);
			}
			CanvasOp::DefinePath { id, path } => {
				if self.paths.contains_key(id) || self.paths.len() < MAX_RETAINED_PATHS {
					self.paths.insert(*id, path.sanitized(MAX_PATH_COMMANDS));
				}
			}
			CanvasOp::RemovePath { id } => {
				self.paths.remove(id);
			}
			CanvasOp::DefinePicture { id, scene } => {
				if self.pictures.contains_key(id) || self.pictures.len() < MAX_RETAINED_PICTURES {
					self.pictures.insert(*id, scene.sanitized());
				}
			}
			CanvasOp::RemovePicture { id } => {
				self.pictures.remove(id);
			}
			CanvasOp::Append(command) => {
				if self.entries.len() < MAX_COMMANDS {
					self.entries.push(RetainedEntry::Immediate(command.clone()));
				}
			}
			CanvasOp::FillRetainedPath { id, rule, paint } => {
				if self.entries.len() < MAX_COMMANDS {
					self.entries.push(RetainedEntry::FillPath {
						id: *id,
						rule: *rule,
						paint: paint.clone(),
					});
				}
			}
			CanvasOp::StrokeRetainedPath { id, stroke, paint } => {
				if self.entries.len() < MAX_COMMANDS {
					self.entries.push(RetainedEntry::StrokePath {
						id: *id,
						stroke: *stroke,
						paint: paint.clone(),
					});
				}
			}
			CanvasOp::PushClipRetainedPath { id, rule } => {
				if self.entries.len() < MAX_COMMANDS {
					self.entries.push(RetainedEntry::PushClipPath {
						id: *id,
						rule: *rule,
					});
				}
			}
			CanvasOp::DrawPicture { id } => {
				if self.entries.len() < MAX_COMMANDS {
					self.entries.push(RetainedEntry::DrawPicture(*id));
				}
			}
		}
	}
}
