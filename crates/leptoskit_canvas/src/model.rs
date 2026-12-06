//! The display list: plain values describing what to draw, in order.

/// A colour in sRGB with straight (not premultiplied) alpha, each channel
/// from 0 to 1, the way CSS writes `rgba()`. The renderer premultiplies it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Color {
	pub r: f32,
	pub g: f32,
	pub b: f32,
	pub a: f32,
}

impl Color {
	pub const BLACK: Self = Self::rgba(0.0, 0.0, 0.0, 1.0);
	pub const TRANSPARENT: Self = Self::rgba(0.0, 0.0, 0.0, 0.0);
	pub const WHITE: Self = Self::rgba(1.0, 1.0, 1.0, 1.0);

	/// A colour from channels between 0 and 1.
	pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
		Self { r, g, b, a }
	}

	/// An opaque colour from 8-bit channels, as in `#rrggbb`.
	pub const fn rgb8(r: u8, g: u8, b: u8) -> Self {
		Self::rgba8(r, g, b, 255)
	}

	/// A colour from 8-bit channels, alpha included.
	pub const fn rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
		Self::rgba(
			r as f32 / 255.0,
			g as f32 / 255.0,
			b as f32 / 255.0,
			a as f32 / 255.0,
		)
	}

	/// The same colour with its alpha multiplied by `opacity`.
	#[must_use]
	pub fn with_opacity(self, opacity: f32) -> Self {
		Self {
			a: self.a * opacity,
			..self
		}
	}

	/// The colour with its channels multiplied by alpha, as the GPU blends it.
	pub fn premultiplied(self) -> [f32; 4] {
		[self.r * self.a, self.g * self.a, self.b * self.a, self.a]
	}
}

/// A wide-gamut / extended-range HDR colour in extended linear sRGB (`scRGB`)
/// with straight alpha in `[0, 1]`.
///
/// RGB channels may exceed `1.0` for HDR peak luminance (up to
/// [`MAX_HDR_CHANNEL`](crate::MAX_HDR_CHANNEL)) or dip below `0.0` (down to
/// [`MIN_HDR_CHANNEL`](crate::MIN_HDR_CHANNEL)) for out-of-sRGB Display P3 /
/// Rec.2020 colours. On `Rgba16Float` targets, the full extended linear range
/// is written directly; on 8-bit SDR targets it falls back cleanly to clamped
/// sRGB.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HdrColor {
	pub r: f32,
	pub g: f32,
	pub b: f32,
	pub a: f32,
}

impl HdrColor {
	/// Extended linear sRGB colour (`scRGB`), where `1.0` is SDR reference white.
	pub const fn linear(r: f32, g: f32, b: f32, a: f32) -> Self {
		Self { r, g, b, a }
	}

	/// Converts a Display P3 colour `(r, g, b, a)` in `[0, 1]` into extended
	/// linear sRGB, preserving out-of-sRGB wide-gamut primaries.
	#[must_use]
	pub fn display_p3(r: f32, g: f32, b: f32, a: f32) -> Self {
		let [lr, lg, lb] = crate::color::display_p3_to_linear_srgb(r, g, b);
		Self {
			r: lr,
			g: lg,
			b: lb,
			a,
		}
	}

	/// Converts an sRGB [`Color`] to extended linear sRGB scaled by `headroom`
	/// (for example `2.0` for 2× SDR peak white).
	#[must_use]
	pub fn from_srgb(color: Color, headroom: f32) -> Self {
		let gain = headroom.max(0.0);
		Self {
			r: crate::color::srgb_channel_to_linear(color.r) * gain,
			g: crate::color::srgb_channel_to_linear(color.g) * gain,
			b: crate::color::srgb_channel_to_linear(color.b) * gain,
			a: color.a,
		}
	}

	/// Premultiplied extended linear RGBA ready for GPU upload.
	#[must_use]
	pub fn premultiplied(self) -> [f32; 4] {
		[self.r * self.a, self.g * self.a, self.b * self.a, self.a]
	}

	/// Clamped sRGB approximation for SDR fallbacks.
	#[must_use]
	pub fn to_srgb_clamped(self) -> Color {
		Color::rgba(
			crate::color::linear_channel_to_srgb(self.r),
			crate::color::linear_channel_to_srgb(self.g),
			crate::color::linear_channel_to_srgb(self.b),
			self.a.clamp(0.0, 1.0),
		)
	}
}

/// A point in the canvas's coordinate space, in logical points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Point {
	pub x: f32,
	pub y: f32,
}

impl Point {
	pub const fn new(x: f32, y: f32) -> Self {
		Self { x, y }
	}
}

/// An axis-aligned rectangle: its top-left corner and its size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Rect {
	pub x: f32,
	pub y: f32,
	pub width: f32,
	pub height: f32,
}

impl Rect {
	pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
		Self {
			x,
			y,
			width,
			height,
		}
	}
}

/// The radius of each corner of a rounded rectangle. Radii larger than half
/// the shorter side are reduced to it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CornerRadii {
	pub top_left: f32,
	pub top_right: f32,
	pub bottom_right: f32,
	pub bottom_left: f32,
}

impl CornerRadii {
	/// The same radius on every corner.
	pub const fn all(radius: f32) -> Self {
		Self {
			top_left: radius,
			top_right: radius,
			bottom_right: radius,
			bottom_left: radius,
		}
	}

	#[cfg(feature = "renderer")]
	pub(crate) fn to_array(self) -> [f32; 4] {
		[
			self.top_left,
			self.top_right,
			self.bottom_right,
			self.bottom_left,
		]
	}
}

impl From<f32> for CornerRadii {
	fn from(radius: f32) -> Self {
		Self::all(radius)
	}
}

/// A 2D affine transform, laid out like the canvas `setTransform(a, b, c, d,
/// e, f)`: a point `(x, y)` maps to `(a·x + c·y + e, b·x + d·y + f)`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Affine(pub [f32; 6]);

impl Default for Affine {
	fn default() -> Self {
		Self::IDENTITY
	}
}

impl Affine {
	pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

	/// Moves points by `(x, y)`.
	pub const fn translate(x: f32, y: f32) -> Self {
		Self([1.0, 0.0, 0.0, 1.0, x, y])
	}

	/// Scales points away from the origin.
	pub const fn scale(x: f32, y: f32) -> Self {
		Self([x, 0.0, 0.0, y, 0.0, 0.0])
	}

	/// Turns points about the origin, clockwise on screen, by `radians`.
	pub fn rotate(radians: f32) -> Self {
		let (sin, cos) = radians.sin_cos();
		Self([cos, sin, -sin, cos, 0.0, 0.0])
	}

	/// This transform followed by `next`.
	#[must_use]
	pub fn then(self, next: Self) -> Self {
		let Self(m) = self;
		let Self(n) = next;
		Self([
			n[0] * m[0] + n[2] * m[1],
			n[1] * m[0] + n[3] * m[1],
			n[0] * m[2] + n[2] * m[3],
			n[1] * m[2] + n[3] * m[3],
			n[0] * m[4] + n[2] * m[5] + n[4],
			n[1] * m[4] + n[3] * m[5] + n[5],
		])
	}

	/// Where the transform puts `point`.
	pub fn apply(self, point: Point) -> Point {
		let Self(m) = self;
		Point::new(
			m[0] * point.x + m[2] * point.y + m[4],
			m[1] * point.x + m[3] * point.y + m[5],
		)
	}

	/// The inverse of this affine transform, or `None` if it is singular.
	#[must_use]
	pub fn inverse(self) -> Option<Self> {
		let Self(m) = self;
		let det = m[0] * m[3] - m[1] * m[2];
		if !det.is_finite() || det.abs() <= 1e-12 {
			return None;
		}
		let inv = 1.0 / det;
		let ia = m[3] * inv;
		let ib = -m[1] * inv;
		let ic = -m[2] * inv;
		let id = m[0] * inv;
		let ie = -(ia * m[4] + ic * m[5]);
		let if_ = -(ib * m[4] + id * m[5]);
		Some(Self([ia, ib, ic, id, ie, if_]))
	}
}

/// How a gradient or image pattern extends beyond `[0, 1]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum TileMode {
	/// Repeats the edge colour outside `[0, 1]`.
	#[default]
	Clamp,
	/// Tiles periodically (`fract(t)`).
	Repeat,
	/// Alternates mirrored copies across integer boundaries.
	Mirror,
	/// Renders transparent black outside `[0, 1]`.
	Decal,
}

/// Colour space in which gradient stops and mesh patches are interpolated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum ColorSpace {
	/// Premultiplied sRGB (browser default).
	#[default]
	Srgb,
	/// Linear-light sRGB.
	LinearSrgb,
	/// Björn Ottosson's perceptual `OKLab` space (eliminates muddy midtones).
	Oklab,
	/// Cylindrical perceptual OKLCH with shorter-arc hue interpolation.
	Oklch,
}

/// One colour on a gradient, at `offset` between 0 (the start) and 1 (the
/// end).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GradientStop {
	pub offset: f32,
	pub color: Color,
}

impl GradientStop {
	pub const fn new(offset: f32, color: Color) -> Self {
		Self { offset, color }
	}
}

/// Sampling filter used when drawing images or image patterns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum FilterQuality {
	/// Crisp pixel-art sampling.
	Nearest,
	/// Hardware bilinear filtering.
	#[default]
	Linear,
	/// Sharp Catmull-Rom 16-tap bicubic resampling.
	Bicubic,
}

/// What fills a shape. Gradients are positioned in the shape's own
/// coordinate space, and colours between stops are mixed with premultiplied
/// alpha, as CSS gradients are.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Paint {
	Solid(Color),
	/// Runs from `start` to `end`; beyond either end the nearest stop's
	/// colour continues.
	LinearGradient {
		start: Point,
		end: Point,
		stops: Vec<GradientStop>,
	},
	/// Runs from `center` out to `radius`; beyond it the last stop's colour
	/// continues.
	RadialGradient {
		center: Point,
		radius: f32,
		stops: Vec<GradientStop>,
	},
	/// Linear gradient with explicit [`TileMode`], perceptual [`ColorSpace`],
	/// and affine paint transform.
	LinearGradientEx {
		start: Point,
		end: Point,
		stops: Vec<GradientStop>,
		tile_mode: TileMode,
		color_space: ColorSpace,
		transform: Affine,
	},
	/// Two-point focal conical radial gradient (matching Skia / `Canvas2D`
	/// `createRadialGradient(x0, y0, r0, x1, y1, r1)`).
	TwoPointRadialGradient {
		start_center: Point,
		start_radius: f32,
		end_center: Point,
		end_radius: f32,
		stops: Vec<GradientStop>,
		tile_mode: TileMode,
		color_space: ColorSpace,
		transform: Affine,
	},
	/// Angular / conic sweep gradient around `center` from `start_angle` to
	/// `end_angle` (radians, clockwise from +X).
	SweepGradient {
		center: Point,
		start_angle: f32,
		end_angle: f32,
		stops: Vec<GradientStop>,
		tile_mode: TileMode,
		color_space: ColorSpace,
		transform: Affine,
	},
	/// Repeating or clamped texture pattern backed by an uploaded [`ImageId`](crate::ImageId).
	ImagePattern {
		image: crate::protocol::ImageId,
		tile_x: TileMode,
		tile_y: TileMode,
		transform: Affine,
		filter: FilterQuality,
		opacity: f32,
	},
	/// Wide-gamut Display P3 or extended-range HDR solid colour (`scRGB`).
	HdrSolid(HdrColor),
}

impl Default for Paint {
	fn default() -> Self {
		Self::Solid(Color::BLACK)
	}
}

impl From<Color> for Paint {
	fn from(color: Color) -> Self {
		Self::Solid(color)
	}
}

impl From<HdrColor> for Paint {
	fn from(color: HdrColor) -> Self {
		Self::HdrSolid(color)
	}
}

/// Which areas of a path count as inside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum FillRule {
	/// Inside wherever the outline winds around the point at all, so a
	/// shape drawn twice in the same direction stays filled.
	#[default]
	NonZero,
	/// Inside wherever the outline crosses an odd number of times, so a
	/// shape inside another cuts a hole.
	EvenOdd,
}

/// How the ends of an open stroke look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum LineCap {
	#[default]
	Butt,
	Round,
	Square,
}

/// How a stroke turns a corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum LineJoin {
	#[default]
	Miter,
	Round,
	Bevel,
}

/// Where a stroke sits relative to a closed path's contour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum StrokeAlignment {
	/// Half the width on each side of the path (default).
	#[default]
	Center,
	/// Entire stroke drawn inside the closed contour.
	Inner,
	/// Entire stroke drawn outside the closed contour.
	Outer,
}

/// Inline fixed-capacity dash pattern (up to 8 intervals) keeping [`Stroke`]
/// `Copy` and allocation-free.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DashPattern {
	pub intervals: [f32; 8],
	pub len: u8,
	pub offset: f32,
}

impl DashPattern {
	/// Builds a dash pattern from up to 8 dash/gap lengths and a phase offset.
	#[must_use]
	pub fn new(intervals: &[f32], offset: f32) -> Self {
		let mut fixed = [0.0; 8];
		let count = intervals.len().min(8);
		fixed[..count].copy_from_slice(&intervals[..count]);
		Self {
			intervals: fixed,
			len: count as u8,
			offset,
		}
	}

	/// Active dash/gap interval slice.
	#[must_use]
	pub fn as_slice(&self) -> &[f32] {
		&self.intervals[..(self.len as usize).min(8)]
	}

	/// Whether a non-empty dash pattern is configured.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		self.len == 0
	}
}

/// The outline drawn along a path.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Stroke {
	pub width: f32,
	pub cap: LineCap,
	pub join: LineJoin,
	/// How far a miter join may reach, as a multiple of half the width,
	/// before it is cut to a bevel. The canvas default is 10.
	pub miter_limit: f32,
	/// Whether the stroke is centered, inset, or outset on closed contours.
	#[cfg_attr(feature = "serde", serde(default))]
	pub alignment: StrokeAlignment,
	/// Optional dash/gap pattern along the path.
	#[cfg_attr(feature = "serde", serde(default))]
	pub dash: DashPattern,
}

impl Default for Stroke {
	fn default() -> Self {
		Self {
			width: 1.0,
			cap: LineCap::Butt,
			join: LineJoin::Miter,
			miter_limit: 10.0,
			alignment: StrokeAlignment::Center,
			dash: DashPattern::default(),
		}
	}
}

impl Stroke {
	/// A stroke `width` points wide with the canvas defaults.
	pub fn new(width: f32) -> Self {
		Self {
			width,
			..Self::default()
		}
	}

	#[must_use]
	pub fn cap(mut self, cap: LineCap) -> Self {
		self.cap = cap;
		self
	}

	#[must_use]
	pub fn join(mut self, join: LineJoin) -> Self {
		self.join = join;
		self
	}

	#[must_use]
	pub fn miter_limit(mut self, miter_limit: f32) -> Self {
		self.miter_limit = miter_limit;
		self
	}

	/// Positions the stroke on the center, inside, or outside of closed paths.
	#[must_use]
	pub fn alignment(mut self, alignment: StrokeAlignment) -> Self {
		self.alignment = alignment;
		self
	}

	/// Applies a repeating dash/gap pattern starting at `offset`.
	#[must_use]
	pub fn dashed(mut self, intervals: &[f32], offset: f32) -> Self {
		self.dash = DashPattern::new(intervals, offset);
		self
	}
}

/// One step of a path outline.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum PathCommand {
	/// Starts a new outline at the point.
	MoveTo(Point),
	/// A straight line to the point.
	LineTo(Point),
	/// A quadratic Bézier curve through one control point.
	QuadTo(Point, Point),
	/// A cubic Bézier curve through two control points.
	CubicTo(Point, Point, Point),
	/// A straight line back to where the outline started.
	Close,
}

/// A vector outline made of lines and Bézier curves, in the style of SVG
/// path data. A line or curve with no outline started begins one where the
/// last outline began, or at the origin.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct Path {
	pub commands: Vec<PathCommand>,
}

impl Path {
	pub fn new() -> Self {
		Self::default()
	}

	#[must_use]
	pub fn move_to(mut self, x: f32, y: f32) -> Self {
		self.commands.push(PathCommand::MoveTo(Point::new(x, y)));
		self
	}

	#[must_use]
	pub fn line_to(mut self, x: f32, y: f32) -> Self {
		self.commands.push(PathCommand::LineTo(Point::new(x, y)));
		self
	}

	#[must_use]
	pub fn quad_to(mut self, cx: f32, cy: f32, x: f32, y: f32) -> Self {
		self.commands
			.push(PathCommand::QuadTo(Point::new(cx, cy), Point::new(x, y)));
		self
	}

	#[must_use]
	pub fn cubic_to(mut self, c1: Point, c2: Point, to: Point) -> Self {
		self.commands.push(PathCommand::CubicTo(c1, c2, to));
		self
	}

	#[must_use]
	pub fn close(mut self) -> Self {
		self.commands.push(PathCommand::Close);
		self
	}

	/// A closed rectangle, clockwise on screen.
	#[must_use]
	pub fn rect(self, rect: Rect) -> Self {
		self.move_to(rect.x, rect.y)
			.line_to(rect.x + rect.width, rect.y)
			.line_to(rect.x + rect.width, rect.y + rect.height)
			.line_to(rect.x, rect.y + rect.height)
			.close()
	}

	/// A closed circle made of four cubic curves.
	#[must_use]
	pub fn circle(self, cx: f32, cy: f32, r: f32) -> Self {
		// The control-point distance that best approximates a quarter circle.
		const K: f32 = 0.552_284_8;
		let k = r * K;
		self.move_to(cx + r, cy)
			.cubic_to(
				Point::new(cx + r, cy + k),
				Point::new(cx + k, cy + r),
				Point::new(cx, cy + r),
			)
			.cubic_to(
				Point::new(cx - k, cy + r),
				Point::new(cx - r, cy + k),
				Point::new(cx - r, cy),
			)
			.cubic_to(
				Point::new(cx - r, cy - k),
				Point::new(cx - k, cy - r),
				Point::new(cx, cy - r),
			)
			.cubic_to(
				Point::new(cx + k, cy - r),
				Point::new(cx + r, cy - k),
				Point::new(cx + r, cy),
			)
			.close()
	}
}

/// A border drawn inside a rectangle's edge, as CSS draws one with
/// `box-sizing: border-box`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Border {
	pub width: f32,
	pub color: Color,
}

/// A blurred shadow cast by a rounded rectangle, as CSS `box-shadow`
/// describes one: moved by the offset, grown by `spread`, and blurred by
/// `blur` (a Gaussian whose standard deviation is half of it).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BoxShadow {
	pub offset_x: f32,
	pub offset_y: f32,
	pub blur: f32,
	pub spread: f32,
	pub color: Color,
}

/// Nine-slice insets in source pixels for stretchable UI imagery.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NineSlice {
	pub left: f32,
	pub top: f32,
	pub right: f32,
	pub bottom: f32,
}

/// Maximum image width or height accepted by [`ImageData::new_rgba8`].
pub const MAX_IMAGE_DIMENSION: u32 = 4_096;

/// Validated RGBA8 image pixels uploaded to the renderer under an
/// [`ImageId`](crate::ImageId).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ImageData {
	pub width: u32,
	pub height: u32,
	/// Straight or premultiplied RGBA8 pixels, `width * height * 4` bytes.
	pub pixels: Vec<u8>,
}

impl ImageData {
	/// Creates validated RGBA8 image data, returning `None` if dimensions are
	/// zero, exceed [`MAX_IMAGE_DIMENSION`], or do not match `pixels.len()`.
	#[must_use]
	pub fn new_rgba8(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
		if width == 0 || height == 0 || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION
		{
			return None;
		}
		let expected = (width as usize)
			.checked_mul(height as usize)?
			.checked_mul(4)?;
		if pixels.len() != expected {
			return None;
		}
		Some(Self {
			width,
			height,
			pixels,
		})
	}
}

/// A cubic Coons patch mesh gradient defined by 4 corners (`TL, TR, BR, BL`),
/// 4 corner colours, and 2 cubic interior control points along each boundary
/// edge.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CoonsPatch {
	/// Corners `[top_left, top_right, bottom_right, bottom_left]`.
	pub corners: [Point; 4],
	/// Colours at `[top_left, top_right, bottom_right, bottom_left]`.
	pub colors: [Color; 4],
	/// Interior cubic controls along top edge (`TL -> TR`).
	pub top: [Point; 2],
	/// Interior cubic controls along right edge (`TR -> BR`).
	pub right: [Point; 2],
	/// Interior cubic controls along bottom edge (`BL -> BR`).
	pub bottom: [Point; 2],
	/// Interior cubic controls along left edge (`TL -> BL`).
	pub left: [Point; 2],
	/// Colour space used when interpolating across the patch.
	#[cfg_attr(feature = "serde", serde(default))]
	pub color_space: ColorSpace,
}

impl CoonsPatch {
	/// Builds an axis-aligned rectangular mesh gradient with straight edges
	/// and the four corner colours `[top_left, top_right, bottom_right, bottom_left]`.
	#[must_use]
	pub fn rect(rect: Rect, colors: [Color; 4]) -> Self {
		let tl = Point::new(rect.x, rect.y);
		let tr = Point::new(rect.x + rect.width, rect.y);
		let br = Point::new(rect.x + rect.width, rect.y + rect.height);
		let bl = Point::new(rect.x, rect.y + rect.height);
		let lerp =
			|a: Point, b: Point, t: f32| Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
		Self {
			corners: [tl, tr, br, bl],
			colors,
			top: [lerp(tl, tr, 1.0 / 3.0), lerp(tl, tr, 2.0 / 3.0)],
			right: [lerp(tr, br, 1.0 / 3.0), lerp(tr, br, 2.0 / 3.0)],
			bottom: [lerp(bl, br, 1.0 / 3.0), lerp(bl, br, 2.0 / 3.0)],
			left: [lerp(tl, bl, 1.0 / 3.0), lerp(tl, bl, 2.0 / 3.0)],
			color_space: ColorSpace::Oklab,
		}
	}
}

/// Porter-Duff and W3C/CSS blend modes for compositing layers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum BlendMode {
	/// Standard alpha compositing (`src + dst * (1 - src_a)`).
	#[default]
	SrcOver,
	/// Replaces destination with source.
	Src,
	/// Draws source behind destination.
	DstOver,
	/// Keeps source only where destination is opaque.
	SrcIn,
	/// Keeps destination only where source is opaque.
	DstIn,
	/// Keeps source only where destination is transparent.
	SrcOut,
	/// Keeps destination only where source is transparent.
	DstOut,
	/// Draws source over destination only where destination is opaque.
	SrcAtop,
	/// Exclusive-or of source and destination alpha.
	Xor,
	/// Additive (`lighter`) blending.
	Plus,
	/// W3C separable blend modes.
	Multiply,
	Screen,
	Overlay,
	Darken,
	Lighten,
	ColorDodge,
	ColorBurn,
	HardLight,
	SoftLight,
	Difference,
	Exclusion,
	/// W3C non-separable HSL blend modes.
	Hue,
	Saturation,
	Color,
	Luminosity,
}

impl BlendMode {
	/// Whether this mode maps directly to fixed-function GPU blend hardware
	/// without reading the destination backdrop texture.
	#[must_use]
	pub const fn is_hardware(self) -> bool {
		matches!(
			self,
			Self::SrcOver
				| Self::Src
				| Self::DstOver
				| Self::SrcIn
				| Self::DstIn
				| Self::SrcOut
				| Self::DstOut
				| Self::SrcAtop
				| Self::Xor
				| Self::Plus
		)
	}

	/// Numeric code passed to `blend.wgsl` for programmable W3C blend modes.
	#[cfg(feature = "renderer")]
	pub(crate) const fn shader_code(self) -> u32 {
		match self {
			Self::Screen => 1,
			Self::Overlay => 2,
			Self::Darken => 3,
			Self::Lighten => 4,
			Self::ColorDodge => 5,
			Self::ColorBurn => 6,
			Self::HardLight => 7,
			Self::SoftLight => 8,
			Self::Difference => 9,
			Self::Exclusion => 10,
			Self::Hue => 11,
			Self::Saturation => 12,
			Self::Color => 13,
			Self::Luminosity => 14,
			// `Self::Multiply` (code 0) and any hardware mode fallback.
			_ => 0,
		}
	}
}

/// Filter applied to a layer's pixels before compositing into its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "type", rename_all = "snake_case"))]
pub enum LayerEffect {
	/// Multi-pass Dual Kawase GPU blur with radius in logical points.
	Blur { radius: f32 },
}

/// Filter applied to the already-drawn canvas backdrop behind a rounded region.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "type", rename_all = "snake_case"))]
pub enum BackdropEffect {
	/// Frosted glassmorphism: Dual Kawase blur, vibrancy saturation multiplier,
	/// and translucent tint colour.
	Blur {
		radius: f32,
		saturation: f32,
		tint: Color,
	},
	/// Continuous SDF Liquid Glass lens: interior Dual Kawase blur, curved-edge
	/// UV refraction, subtle RGB chromatic dispersion, and Fresnel specular rim.
	LiquidGlass {
		blur_radius: f32,
		refraction: f32,
		dispersion: f32,
		fresnel_strength: f32,
		tint: Color,
		edge_thickness: f32,
	},
}

/// A sandboxed custom WGSL fragment effect defining
/// `fn effect(pos: vec2<f32>, size: vec2<f32>, uniforms: vec4<f32>, extra: vec4<f32>) -> vec4<f32>`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RuntimeEffect {
	pub source: String,
}

impl RuntimeEffect {
	/// Creates a custom WGSL effect from fragment helper source.
	#[must_use]
	pub fn new(source: impl Into<String>) -> Self {
		Self {
			source: source.into(),
		}
	}
}

/// Horizontal text alignment within a text block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum TextAlign {
	/// Left-aligned (or logical start).
	#[default]
	Start,
	/// Centered around the layout width.
	Center,
	/// Right-aligned (or logical end).
	End,
}

/// Styling and paragraph wrapping parameters for [`Command::DrawText`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TextStyle {
	/// Registered font face id (`FontId::DEFAULT` uses the built-in geometric
	/// fallback unless a TrueType face is registered at id `0`).
	#[cfg_attr(feature = "serde", serde(default))]
	pub font: crate::protocol::FontId,
	/// Font size in logical points.
	pub size: f32,
	/// Line-height multiplier relative to `size` (defaults to `1.25`).
	pub line_height: f32,
	/// Extra horizontal tracking between characters in logical points.
	#[cfg_attr(feature = "serde", serde(default))]
	pub letter_spacing: f32,
	/// Horizontal line alignment.
	#[cfg_attr(feature = "serde", serde(default))]
	pub align: TextAlign,
	/// Optional wrap width in logical points.
	#[cfg_attr(feature = "serde", serde(default))]
	pub max_width: Option<f32>,
	/// Text fill colour.
	pub color: Color,
}

impl Default for TextStyle {
	fn default() -> Self {
		Self::new(16.0, Color::BLACK)
	}
}

impl TextStyle {
	/// Creates a text style at `size` logical points in `color`.
	#[must_use]
	pub const fn new(size: f32, color: Color) -> Self {
		Self {
			font: crate::protocol::FontId::DEFAULT,
			size,
			line_height: 1.25,
			letter_spacing: 0.0,
			align: TextAlign::Start,
			max_width: None,
			color,
		}
	}

	/// Selects the font face id.
	#[must_use]
	pub const fn font(mut self, font: crate::protocol::FontId) -> Self {
		self.font = font;
		self
	}

	/// Sets the line-height multiplier.
	#[must_use]
	pub const fn line_height(mut self, line_height: f32) -> Self {
		self.line_height = line_height;
		self
	}

	/// Sets extra letter spacing in logical points.
	#[must_use]
	pub const fn letter_spacing(mut self, letter_spacing: f32) -> Self {
		self.letter_spacing = letter_spacing;
		self
	}

	/// Sets horizontal alignment.
	#[must_use]
	pub const fn align(mut self, align: TextAlign) -> Self {
		self.align = align;
		self
	}

	/// Sets optional word-wrapping width in logical points.
	#[must_use]
	pub const fn max_width(mut self, max_width: f32) -> Self {
		self.max_width = Some(max_width);
		self
	}
}

/// One drawing instruction. Commands draw in order, each over the ones
/// before it. Every push must be closed by the matching pop, innermost
/// first, the way the canvas pairs `save` and `restore`.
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
pub enum Command {
	/// Fills a rectangle with optionally rounded corners, with an optional
	/// border inside its edge.
	FillRect {
		rect: Rect,
		radii: CornerRadii,
		paint: Paint,
		border: Option<Border>,
	},
	/// Draws a rounded rectangle's shadow. Draw it before the rectangle: the
	/// shadow covers the area under the rectangle too.
	BoxShadow {
		rect: Rect,
		radii: CornerRadii,
		shadow: BoxShadow,
	},
	/// Fills the inside of a path.
	FillPath {
		path: Path,
		rule: FillRule,
		paint: Paint,
	},
	/// Draws a path's outline.
	StrokePath {
		path: Path,
		stroke: Stroke,
		paint: Paint,
	},
	/// Fills a cubic Coons patch mesh gradient.
	FillMeshGradient {
		patch: Box<CoonsPatch>,
	},
	/// Draws an uploaded [`ImageId`](crate::ImageId) with optional rounded
	/// corners, source crop, filter quality, tint, opacity, and 9-slice insets.
	DrawImage {
		image: crate::protocol::ImageId,
		dst: Rect,
		src: Option<Rect>,
		radii: CornerRadii,
		filter: FilterQuality,
		tint: Color,
		opacity: f32,
		nine_slice: Option<NineSlice>,
	},
	/// Captures and filters the already-drawn canvas backdrop behind a rounded
	/// rectangle (frosted glassmorphism or Liquid Glass refraction).
	BackdropFilter {
		rect: Rect,
		radii: CornerRadii,
		filter: BackdropEffect,
	},
	/// Draws a sandboxed custom WGSL [`RuntimeEffect`] registered under
	/// `effect` inside a rounded rectangle.
	DrawEffect {
		effect: crate::protocol::EffectId,
		rect: Rect,
		radii: CornerRadii,
		uniforms: [f32; 4],
		extra: [f32; 4],
	},
	/// Draws shaped, kerned, optionally wrapped text using the GPU glyph atlas.
	/// `origin` is the top-left of the text block in logical points.
	DrawText {
		text: String,
		origin: Point,
		style: TextStyle,
	},
	/// Limits drawing to a rectangle, optionally rounded, until `PopClip`.
	/// Nested clips intersect.
	PushClip {
		rect: Rect,
		radii: CornerRadii,
	},
	/// Limits drawing to the inside of a path until `PopClip`.
	PushClipPath {
		path: Path,
		rule: FillRule,
	},
	PopClip,
	/// Draws everything until `PopLayer` into a layer of its own, then
	/// blends the layer at `opacity`, so overlapping shapes fade as one.
	PushLayer {
		opacity: f32,
	},
	/// Like `PushLayer`, with an explicit [`BlendMode`] and optional
	/// [`LayerEffect`] (such as Dual Kawase blur).
	PushLayerWith {
		opacity: f32,
		blend: BlendMode,
		effect: Option<LayerEffect>,
	},
	PopLayer,
	/// Transforms everything until `PopTransform`, after the transforms
	/// already open.
	PushTransform(Affine),
	PopTransform,
}

/// A display list: the commands that draw one canvas, in logical points
/// with the origin at the top left and y growing downwards.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct Scene {
	pub commands: Vec<Command>,
}

impl Scene {
	pub fn new() -> Self {
		Self::default()
	}

	/// Appends a command.
	pub fn push(&mut self, command: Command) {
		self.commands.push(command);
	}

	/// The scene with `command` appended.
	#[must_use]
	pub fn with(mut self, command: Command) -> Self {
		self.push(command);
		self
	}

	/// Fills a rectangle.
	#[must_use]
	pub fn fill_rect(self, rect: Rect, paint: impl Into<Paint>) -> Self {
		self.fill_rounded_rect(rect, CornerRadii::default(), paint)
	}

	/// Fills a rectangle with rounded corners.
	#[must_use]
	pub fn fill_rounded_rect(
		self,
		rect: Rect,
		radii: impl Into<CornerRadii>,
		paint: impl Into<Paint>,
	) -> Self {
		self.with(Command::FillRect {
			rect,
			radii: radii.into(),
			paint: paint.into(),
			border: None,
		})
	}

	/// Draws a box shadow under where a rounded rectangle will go.
	#[must_use]
	pub fn box_shadow(self, rect: Rect, radii: impl Into<CornerRadii>, shadow: BoxShadow) -> Self {
		self.with(Command::BoxShadow {
			rect,
			radii: radii.into(),
			shadow,
		})
	}

	/// Fills a path.
	#[must_use]
	pub fn fill_path(self, path: Path, rule: FillRule, paint: impl Into<Paint>) -> Self {
		self.with(Command::FillPath {
			path,
			rule,
			paint: paint.into(),
		})
	}

	/// Strokes a path's outline.
	#[must_use]
	pub fn stroke_path(self, path: Path, stroke: Stroke, paint: impl Into<Paint>) -> Self {
		self.with(Command::StrokePath {
			path,
			stroke,
			paint: paint.into(),
		})
	}

	/// Fills a Coons patch mesh gradient.
	#[must_use]
	pub fn fill_mesh_gradient(self, patch: CoonsPatch) -> Self {
		self.with(Command::FillMeshGradient {
			patch: Box::new(patch),
		})
	}

	/// Draws an uploaded image into `dst` with linear filtering and full
	/// opacity.
	#[must_use]
	pub fn draw_image(self, image: crate::protocol::ImageId, dst: Rect) -> Self {
		self.with(Command::DrawImage {
			image,
			dst,
			src: None,
			radii: CornerRadii::default(),
			filter: FilterQuality::Linear,
			tint: Color::WHITE,
			opacity: 1.0,
			nine_slice: None,
		})
	}

	/// Draws a frosted glassmorphism backdrop blur behind `rect`.
	#[must_use]
	pub fn backdrop_blur(
		self,
		rect: Rect,
		radii: impl Into<CornerRadii>,
		radius: f32,
		saturation: f32,
		tint: Color,
	) -> Self {
		self.with(Command::BackdropFilter {
			rect,
			radii: radii.into(),
			filter: BackdropEffect::Blur {
				radius,
				saturation,
				tint,
			},
		})
	}

	/// Draws an Apple-style SDF Liquid Glass lens over the backdrop behind
	/// `rect`.
	#[must_use]
	#[allow(clippy::too_many_arguments)]
	pub fn liquid_glass(
		self,
		rect: Rect,
		radii: impl Into<CornerRadii>,
		blur_radius: f32,
		refraction: f32,
		dispersion: f32,
		fresnel_strength: f32,
		tint: Color,
	) -> Self {
		self.with(Command::BackdropFilter {
			rect,
			radii: radii.into(),
			filter: BackdropEffect::LiquidGlass {
				blur_radius,
				refraction,
				dispersion,
				fresnel_strength,
				tint,
				edge_thickness: 14.0,
			},
		})
	}

	/// Draws a registered sandboxed custom WGSL [`RuntimeEffect`].
	#[must_use]
	pub fn draw_effect(
		self,
		effect: crate::protocol::EffectId,
		rect: Rect,
		radii: impl Into<CornerRadii>,
		uniforms: [f32; 4],
		extra: [f32; 4],
	) -> Self {
		self.with(Command::DrawEffect {
			effect,
			rect,
			radii: radii.into(),
			uniforms,
			extra,
		})
	}

	/// Draws shaped, kerned, optionally word-wrapped text at top-left `origin`.
	#[must_use]
	pub fn draw_text(self, text: impl Into<String>, origin: Point, style: TextStyle) -> Self {
		self.with(Command::DrawText {
			text: text.into(),
			origin,
			style,
		})
	}

	/// Clips what follows to a rectangle, optionally rounded, until
	/// `pop_clip`.
	#[must_use]
	pub fn push_clip(self, rect: Rect, radii: impl Into<CornerRadii>) -> Self {
		self.with(Command::PushClip {
			rect,
			radii: radii.into(),
		})
	}

	/// Clips what follows to a path, until `pop_clip`.
	#[must_use]
	pub fn push_clip_path(self, path: Path, rule: FillRule) -> Self {
		self.with(Command::PushClipPath { path, rule })
	}

	#[must_use]
	pub fn pop_clip(self) -> Self {
		self.with(Command::PopClip)
	}

	/// Groups what follows, until `pop_layer`, into one layer blended at
	/// `opacity`.
	#[must_use]
	pub fn push_layer(self, opacity: f32) -> Self {
		self.with(Command::PushLayer { opacity })
	}

	/// Groups what follows into a layer with an explicit [`BlendMode`] and
	/// optional [`LayerEffect`].
	#[must_use]
	pub fn push_layer_with(
		self,
		opacity: f32,
		blend: BlendMode,
		effect: Option<LayerEffect>,
	) -> Self {
		self.with(Command::PushLayerWith {
			opacity,
			blend,
			effect,
		})
	}

	#[must_use]
	pub fn pop_layer(self) -> Self {
		self.with(Command::PopLayer)
	}

	/// Transforms what follows, until `pop_transform`.
	#[must_use]
	pub fn push_transform(self, transform: Affine) -> Self {
		self.with(Command::PushTransform(transform))
	}

	#[must_use]
	pub fn pop_transform(self) -> Self {
		self.with(Command::PopTransform)
	}
}
