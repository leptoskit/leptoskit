use leptoskit_yoga::Align;
use leptoskit_yoga::BoxSizing;
use leptoskit_yoga::Dimension;
use leptoskit_yoga::Direction;
use leptoskit_yoga::Display;
use leptoskit_yoga::FlexDirection;
use leptoskit_yoga::FlexWrap;
use leptoskit_yoga::GridAutoFlow;
use leptoskit_yoga::GridLine;
use leptoskit_yoga::GridPlacement;
use leptoskit_yoga::JustifyContent;
use leptoskit_yoga::MinMax;
use leptoskit_yoga::Overflow;
use leptoskit_yoga::PositionType;
use leptoskit_yoga::Rect;
use leptoskit_yoga::Style;
use leptoskit_yoga::TrackSizing;

use super::StyleContext;
use super::keyword;
use super::value::Length;
use super::value::PaintColor;
use super::value::safe_inset;
use crate::FontWeight;
use crate::NativeProps;
use crate::TextAlign;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SizeField {
	Width,
	Height,
	MinWidth,
	MinHeight,
	MaxWidth,
	MaxHeight,
	Basis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EdgeField {
	Padding,
	Margin,
	Inset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
	Top,
	Right,
	Bottom,
	Left,
	/// The edge a line starts at: the left one, and the right one where text
	/// runs right to left.
	Start,
	/// The edge a line ends at, opposite [`Self::Start`].
	End,
}

/// An edge of the box once the writing direction is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
	Top,
	Right,
	Bottom,
	Left,
}

impl Side {
	fn of<T: Copy>(self, rect: Rect<T>) -> T {
		match self {
			Self::Top => rect.top,
			Self::Right => rect.right,
			Self::Bottom => rect.bottom,
			Self::Left => rect.left,
		}
	}

	fn of_mut<T>(self, rect: &mut Rect<T>) -> &mut T {
		match self {
			Self::Top => &mut rect.top,
			Self::Right => &mut rect.right,
			Self::Bottom => &mut rect.bottom,
			Self::Left => &mut rect.left,
		}
	}
}

impl Edge {
	fn side(self, direction: Direction) -> Side {
		match (self, direction.is_rtl()) {
			(Self::Top, _) => Side::Top,
			(Self::Bottom, _) => Side::Bottom,
			(Self::Right, _) | (Self::End, false) | (Self::Start, true) => Side::Right,
			(Self::Left, _) | (Self::Start, false) | (Self::End, true) => Side::Left,
		}
	}

	/// The edge's name within a longer property, as `margin-<name>`.
	fn css(self) -> &'static str {
		match self {
			Self::Top => "top",
			Self::Right => "right",
			Self::Bottom => "bottom",
			Self::Left => "left",
			Self::Start => "inline-start",
			Self::End => "inline-end",
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Axis {
	X,
	Y,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AlignField {
	Items,
	SelfItem,
	Content,
	JustifyItems,
	JustifySelf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ColorField {
	Text,
	Background,
	Border,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Track {
	Auto,
	Length(Length),
	Fraction(f32),
	MinMax(Box<Self>, Box<Self>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Corner {
	TopLeft,
	TopRight,
	BottomRight,
	BottomLeft,
	/// The top corner at the start of a line.
	StartStart,
	/// The top corner at the end of a line.
	StartEnd,
	/// The bottom corner at the start of a line.
	EndStart,
	/// The bottom corner at the end of a line.
	EndEnd,
}

impl Corner {
	fn of_mut(self, radii: &mut crate::props::CornerRadii, direction: Direction) -> &mut f32 {
		match (self, direction.is_rtl()) {
			(Self::TopLeft, _) | (Self::StartStart, false) | (Self::StartEnd, true) => {
				&mut radii.top_left
			}
			(Self::TopRight, _) | (Self::StartEnd, false) | (Self::StartStart, true) => {
				&mut radii.top_right
			}
			(Self::BottomRight, _) | (Self::EndEnd, false) | (Self::EndStart, true) => {
				&mut radii.bottom_right
			}
			(Self::BottomLeft, _) | (Self::EndStart, false) | (Self::EndEnd, true) => {
				&mut radii.bottom_left
			}
		}
	}

	fn css(self) -> &'static str {
		match self {
			Self::StartStart => "border-start-start-radius",
			Self::StartEnd => "border-start-end-radius",
			Self::EndStart => "border-end-start-radius",
			Self::EndEnd => "border-end-end-radius",
			Self::TopLeft => "border-top-left-radius",
			Self::TopRight => "border-top-right-radius",
			Self::BottomRight => "border-bottom-right-radius",
			Self::BottomLeft => "border-bottom-left-radius",
		}
	}
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Declaration {
	Size(SizeField, Length),
	Edge(EdgeField, Edge, Length),
	/// Padding of the host's safe-area inset on `Edge` plus an offset.
	SafePadding(Edge, Length),
	Gap(Axis, Length),
	Display(Display),
	Position(PositionType),
	BoxSizing(BoxSizing),
	Overflow(Overflow),
	/// Horizontal (`overflow-x-*`) or vertical (`overflow-y-*`) overflow.
	OverflowAxis(Axis, Overflow),
	/// Stacking order (`z-*`, `-z-*`).
	ZIndex(i32),
	FlexDirection(FlexDirection),
	FlexWrap(FlexWrap),
	Flex(f32, f32, Length),
	Grow(f32),
	Shrink(f32),
	Justify(JustifyContent),
	Align(AlignField, Align),
	GridTracks(Axis, Vec<Track>),
	GridAutoTrack(Axis, Track),
	GridAutoFlow(GridAutoFlow),
	GridLine(Axis, bool, GridLine),
	GridPlacement(Axis, GridPlacement),
	Aspect(Option<f32>),
	Color(ColorField, PaintColor),
	FontSize(Length),
	FontWeight(FontWeight),
	LineHeight(Leading),
	Italic(bool),
	TextAlign(TextAlign),
	BorderWidth(Length),
	/// A border width on some edges only, from `border-t`, `border-x-2`, and
	/// the like.
	EdgeBorderWidth(&'static [Edge], Length),
	Radius(Length),
	/// Per-corner radius (`rounded-t-*`, `rounded-tl-*`, …).
	CornerRadii(&'static [Corner], Length),
	/// Drop shadow (`shadow-none`, `shadow-sm`, `shadow`, `shadow-md`, …).
	BoxShadow(Option<crate::props::BoxShadow>),
	Opacity(f32),
	/// A transform or animation utility.
	Motion(super::motion::Motion),
	/// A typeface family, from `font-sans`, `font-serif`, `font-mono`, or a
	/// theme variable (`font-[var(--name)]`). Natively, a variable chooses
	/// the family the app declares under that name, and the three stacks
	/// choose the platform's system face.
	FontFamily(FontFamily),
	/// Whether digits share one width (`tabular-nums`) or keep the font's
	/// proportional widths (`normal-nums`). The web only.
	TabularNumbers(bool),
	/// `truncate`: one line, clipped with an ellipsis. The web only; native
	/// labels wrap as before.
	Truncate,
	/// What else `sr-only` needs on the web to show nothing of its one pixel,
	/// and `not-sr-only` takes back. A native platform clips to the pixel.
	Unseen(bool),
	/// Letter spacing, in ems, from `tracking-*`. The web only.
	Tracking(f32),
	/// The mouse pointer over the element, from `cursor-*`. The web only:
	/// native platforms draw their own pointer.
	Cursor(&'static str),
}

/// A typeface family a `font-*` utility names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FontFamily {
	/// The platform's interface face.
	Sans,
	/// A serif face.
	Serif,
	/// A monospaced face.
	Mono,
	/// A face named by a theme variable, such as `--admin-font-note`.
	Var(String),
}

impl FontFamily {
	/// The CSS `font-family` value, with Tailwind's default stacks.
	fn css(&self) -> String {
		match self {
			Self::Sans => {
				"ui-sans-serif,system-ui,sans-serif,\"Apple Color Emoji\",\"Segoe UI Emoji\""
					.to_owned()
			}
			Self::Serif => "ui-serif,Georgia,Cambria,\"Times New Roman\",Times,serif".to_owned(),
			Self::Mono => {
				"ui-monospace,SFMono-Regular,Menlo,Monaco,Consolas,\"Liberation Mono\",\"Courier \
				 New\",monospace"
					.to_owned()
			}
			Self::Var(name) => format!("var({name})"),
		}
	}

	/// The family native text draws in: the declared family a theme
	/// variable names, or the system face for the three stacks.
	///
	/// `None` for a variable the installed fonts do not declare, which
	/// leaves the inherited family, as a browser does when a `var()` in
	/// `font-family` names nothing.
	fn native(&self) -> Option<crate::props::FontFamily> {
		match self {
			Self::Sans | Self::Serif | Self::Mono => Some(crate::props::FontFamily::System),
			Self::Var(name) => crate::fonts::installed()?
				.family(name)
				.map(crate::props::FontFamily::Declared),
		}
	}
}

/// A `leading-*` value: a multiple of the font size, or a length.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Leading {
	/// A unitless multiple, as `leading-tight` is `1.25`.
	Relative(f32),
	/// An absolute or viewport length, as `leading-6` is `1.5rem`.
	Length(Length),
}

impl Leading {
	fn css(&self) -> String {
		match self {
			Self::Relative(multiple) => multiple.to_string(),
			Self::Length(length) => length.css(),
		}
	}
}

/// Writes one declaration, marked important when the utility is.
pub(super) fn write(output: &mut String, important: bool, name: &str, value: &str) {
	output.push_str(name);
	output.push(':');
	output.push_str(value);
	if important {
		output.push_str("!important");
	}
	output.push(';');
}

impl Track {
	pub(super) fn uses_viewport(&self) -> bool {
		match self {
			Self::Length(length) => length.uses_viewport(),
			Self::MinMax(min, max) => min.uses_viewport() || max.uses_viewport(),
			Self::Auto | Self::Fraction(_) => false,
		}
	}
}

impl Declaration {
	/// Whether applying this declaration natively can depend on
	/// `context.viewport`.
	pub(super) fn uses_viewport(&self) -> bool {
		match self {
			Self::Size(_, length)
			| Self::Edge(_, _, length)
			| Self::SafePadding(_, length)
			| Self::Gap(_, length)
			| Self::Flex(_, _, length)
			| Self::FontSize(length)
			| Self::BorderWidth(length)
			| Self::EdgeBorderWidth(_, length)
			| Self::Radius(length)
			| Self::CornerRadii(_, length)
			| Self::LineHeight(Leading::Length(length))
			| Self::Motion(super::motion::Motion::Translate(_, length)) => length.uses_viewport(),
			Self::GridTracks(_, tracks) => tracks.iter().any(Track::uses_viewport),
			Self::GridAutoTrack(_, track) => track.uses_viewport(),
			_ => false,
		}
	}

	/// Whether applying this declaration natively depends on
	/// `context.safe_area`.
	pub(super) fn uses_safe_area(&self) -> bool {
		matches!(self, Self::SafePadding(_, _))
	}

	/// Whether this declaration references a CSS variable color whose value may
	/// change between light and dark mode.
	pub(super) fn uses_var_color(&self) -> bool {
		matches!(self, Self::Color(_, value) if value.uses_var())
	}

	/// Whether this declaration changes how an element arranges what it
	/// holds: its display, or a flex or grid container property.
	pub(super) fn arranges(&self) -> bool {
		matches!(
			self,
			Self::Display(_)
				| Self::FlexDirection(_)
				| Self::FlexWrap(_)
				| Self::Justify(_)
				| Self::Gap(_, _)
				| Self::GridTracks(_, _)
				| Self::GridAutoTrack(_, _)
				| Self::GridAutoFlow(_)
				| Self::Truncate
				| Self::Align(
					AlignField::Items | AlignField::Content | AlignField::JustifyItems,
					_
				)
		)
	}

	pub(super) fn apply(&self, style: &mut Style, props: &mut NativeProps, context: &StyleContext) {
		if self.apply_box(style, props, context) {
			return;
		}

		self.apply_paint(style, props, context);
	}

	/// The size, spacing, and layout declarations. Says whether this was
	/// one.
	fn apply_box(
		&self,
		style: &mut Style,
		props: &mut NativeProps,
		context: &StyleContext,
	) -> bool {
		match self {
			Self::Size(field, length) => {
				let value = match field {
					SizeField::Width => &mut style.width,
					SizeField::Height => &mut style.height,
					SizeField::MinWidth => &mut style.min_width,
					SizeField::MinHeight => &mut style.min_height,
					SizeField::MaxWidth => &mut style.max_width,
					SizeField::MaxHeight => &mut style.max_height,
					SizeField::Basis => &mut style.flex_basis,
				};
				*value = length.dimension(context);
			}

			Self::Edge(field, edge, length) => {
				let rect = match field {
					EdgeField::Padding => &mut style.padding,
					EdgeField::Margin => &mut style.margin,
					EdgeField::Inset => &mut style.inset,
				};
				*edge.side(context.direction).of_mut(rect) = length.dimension(context);
			}

			Self::SafePadding(edge, offset) => {
				let side = edge.side(context.direction);
				let points = safe_inset(side.of(context.safe_area), offset, context);
				*side.of_mut(&mut style.padding) = Dimension::Points(points);
			}
			Self::Gap(axis, length) => {
				let value = length.dimension(context);

				match axis {
					Axis::X => {
						style.gap.left = value;
						style.gap.right = value;
					}
					Axis::Y => {
						style.gap.top = value;
						style.gap.bottom = value;
					}
				}
			}
			Self::Display(value) => {
				style.display = *value;
				props.hidden = Some(*value == Display::None);
			}
			Self::Position(value) => style.position = *value,
			Self::BoxSizing(value) => style.box_sizing = *value,
			Self::Overflow(value) => {
				style.overflow = *value;
				style.overflow_x = None;
				style.overflow_y = None;
				props.clip = Some(*value != Overflow::Visible);
			}
			Self::OverflowAxis(axis, value) => {
				match axis {
					Axis::X => style.overflow_x = Some(*value),
					Axis::Y => style.overflow_y = Some(*value),
				}
				let clips = style.effective_overflow_x() != Overflow::Visible
					|| style.effective_overflow_y() != Overflow::Visible;
				props.clip = Some(clips);
			}
			Self::ZIndex(value) => {
				style.z_index = Some(*value);
				props.z_index = Some(*value);
			}
			Self::FlexDirection(value) => style.flex_direction = *value,
			Self::FlexWrap(value) => style.flex_wrap = *value,
			Self::Flex(grow, shrink, basis) => {
				style.flex_grow = *grow;
				style.flex_shrink = *shrink;
				style.flex_basis = basis.dimension(context);
			}
			Self::Grow(value) => style.flex_grow = *value,
			Self::Shrink(value) => style.flex_shrink = *value,
			Self::Justify(value) => style.justify_content = *value,
			Self::Align(field, align) => match field {
				AlignField::Items => style.align_items = *align,
				AlignField::SelfItem => style.align_self = *align,
				AlignField::Content => style.align_content = *align,
				AlignField::JustifyItems => {
					style.grid.get_or_insert_default().justify_items = *align;
				}
				AlignField::JustifySelf => {
					style.grid.get_or_insert_default().justify_self = *align;
				}
			},
			Self::GridTracks(axis, tracks) => {
				let tracks = tracks.iter().map(|track| track.resolve(context)).collect();
				let grid = style.grid.get_or_insert_default();

				match axis {
					Axis::X => grid.template_columns = tracks,
					Axis::Y => grid.template_rows = tracks,
				}
			}
			Self::GridAutoTrack(axis, track) => {
				let track = track.resolve(context);
				let grid = style.grid.get_or_insert_default();

				match axis {
					Axis::X => grid.auto_columns = track,
					Axis::Y => grid.auto_rows = track,
				}
			}
			Self::GridAutoFlow(flow) => style.grid.get_or_insert_default().auto_flow = *flow,
			Self::GridLine(axis, start, line) => {
				let grid = style.grid.get_or_insert_default();
				let placement = match axis {
					Axis::X => &mut grid.column,
					Axis::Y => &mut grid.row,
				};

				if *start {
					placement.start = *line;
				} else {
					placement.end = *line;
				}
			}
			Self::GridPlacement(axis, value) => {
				let grid = style.grid.get_or_insert_default();

				match axis {
					Axis::X => grid.column = *value,
					Axis::Y => grid.row = *value,
				}
			}
			Self::Aspect(value) => style.aspect_ratio = *value,
			_ => return false,
		}

		true
	}

	/// The color, text, border, and radius declarations.
	fn apply_paint(&self, style: &mut Style, props: &mut NativeProps, context: &StyleContext) {
		match self {
			Self::Color(field, value) => {
				let Some(resolved) = value.resolve_for(context.dark) else {
					return;
				};
				match *field {
					ColorField::Text => props.color = Some(resolved),
					ColorField::Background => props.background = Some(resolved),
					ColorField::Border => props.border_color = Some(resolved),
				}
			}
			Self::FontSize(value) => props.font_size = Some(value.points(context)),
			Self::FontWeight(value) => props.font_weight = Some(*value),
			Self::LineHeight(value) => {
				props.line_height = Some(match value {
					Leading::Relative(multiple) => crate::LineHeight::Relative(*multiple),
					Leading::Length(length) => crate::LineHeight::Fixed(length.points(context)),
				});
			}
			Self::Italic(value) => props.italic = Some(*value),
			Self::FontFamily(family) => {
				if let Some(family) = family.native() {
					props.font_family = Some(family);
				}
			}
			Self::TextAlign(value) => props.text_align = Some(*value),
			Self::BorderWidth(value) => {
				let width = value.points(context);
				style.border = Rect::new(|| width);
				props.border_width = Some(width);
				if let Some(widths) = props
					.rare
					.get_mut_if_set()
					.and_then(|rare| rare.border_widths.as_mut())
				{
					*widths = crate::props::BorderWidths::uniform(width);
				}
			}
			Self::EdgeBorderWidth(edges, value) => {
				let width = value.points(context);
				let mut widths = props.border_edges();

				for &edge in *edges {
					let side = edge.side(context.direction);
					*side.of_mut(&mut style.border) = width;
					*match side {
						Side::Top => &mut widths.top,
						Side::Right => &mut widths.right,
						Side::Bottom => &mut widths.bottom,
						Side::Left => &mut widths.left,
					} = width;
				}

				props.border_widths = Some(widths);
			}
			Self::Radius(value) => {
				let radius = value.points(context);
				props.corner_radius = Some(radius);
				if let Some(radii) = props
					.rare
					.get_mut_if_set()
					.and_then(|rare| rare.corner_radii.as_mut())
				{
					*radii = crate::props::CornerRadii::uniform(radius);
				}
			}
			Self::CornerRadii(corners, value) => {
				let radius = value.points(context);
				let mut radii = props.resolved_corner_radii();
				for &corner in *corners {
					*corner.of_mut(&mut radii, context.direction) = radius;
				}
				props.corner_radii = Some(radii);
			}
			Self::BoxShadow(shadow) => {
				if let Some(shadow) = shadow {
					props.box_shadow = Some(*shadow);
				} else if let Some(rare) = props.rare.get_mut_if_set() {
					rare.box_shadow = None;
				}
			}
			Self::Opacity(value) => props.opacity = Some(*value),
			Self::Motion(motion) => motion.apply(props, context),
			_ => {}
		}
	}

	pub(super) fn css(&self, output: &mut String, important: bool) {
		if self.css_box(output, important) {
			return;
		}

		self.css_paint(output, important);
	}

	/// The size, spacing, and layout declarations. Says whether this was
	/// one.
	fn css_box(&self, output: &mut String, important: bool) -> bool {
		if self.css_spacing(output, important) {
			return true;
		}

		match self {
			Self::Display(value) => write(output, important, "display", keyword::display(*value)),
			Self::Position(value) => {
				write(output, important, "position", keyword::position(*value));
			}
			Self::BoxSizing(value) => {
				write(output, important, "box-sizing", keyword::box_sizing(*value));
			}
			Self::Overflow(value) => {
				write(output, important, "overflow", overflow_css(*value));
			}
			Self::OverflowAxis(axis, value) => {
				write(
					output,
					important,
					axis.property("overflow-x", "overflow-y"),
					overflow_css(*value),
				);
			}
			Self::ZIndex(value) => {
				write(output, important, "z-index", &value.to_string());
			}

			Self::FlexDirection(value) => {
				write(
					output,
					important,
					"flex-direction",
					keyword::flex_direction(*value),
				);
			}
			Self::FlexWrap(value) => {
				write(output, important, "flex-wrap", keyword::flex_wrap(*value));
			}
			Self::Flex(grow, shrink, basis) => {
				write(output, important, "flex-grow", &grow.to_string());
				write(output, important, "flex-shrink", &shrink.to_string());
				write(output, important, "flex-basis", &basis.css());
			}
			Self::Grow(value) => write(output, important, "flex-grow", &value.to_string()),
			Self::Shrink(value) => write(output, important, "flex-shrink", &value.to_string()),
			Self::Justify(value) => {
				write(
					output,
					important,
					"justify-content",
					keyword::justify_content(*value),
				);
			}
			Self::Align(field, value) => {
				write(output, important, field.css(), align_css(*value, *field));
			}
			Self::GridTracks(axis, tracks) => {
				write(
					output,
					important,
					axis.property("grid-template-columns", "grid-template-rows"),
					&if tracks.is_empty() {
						"none".to_owned()
					} else {
						tracks.iter().map(Track::css).collect::<Vec<_>>().join(" ")
					},
				);
			}

			Self::GridAutoTrack(axis, track) => {
				write(
					output,
					important,
					axis.property("grid-auto-columns", "grid-auto-rows"),
					&track.css(),
				);
			}
			Self::GridAutoFlow(value) => {
				write(
					output,
					important,
					"grid-auto-flow",
					keyword::grid_auto_flow(*value),
				);
			}
			Self::GridLine(axis, start, line) => {
				write(
					output,
					important,
					match (*axis, *start) {
						(Axis::X, true) => "grid-column-start",
						(Axis::X, false) => "grid-column-end",
						(Axis::Y, true) => "grid-row-start",
						(Axis::Y, false) => "grid-row-end",
					},
					&keyword::grid_line(*line),
				);
			}

			Self::GridPlacement(axis, placement) => {
				write(
					output,
					important,
					axis.property("grid-column", "grid-row"),
					&format!(
						"{}/{}",
						keyword::grid_line(placement.start),
						keyword::grid_line(placement.end)
					),
				);
			}
			Self::Aspect(value) => {
				write(
					output,
					important,
					"aspect-ratio",
					&value.map_or_else(|| "auto".to_owned(), |value| value.to_string()),
				);
			}
			_ => return false,
		}

		true
	}

	/// The size and spacing declarations. Says whether this was one.
	fn css_spacing(&self, output: &mut String, important: bool) -> bool {
		match self {
			Self::Size(field, Length::Auto)
				if matches!(*field, SizeField::MaxWidth | SizeField::MaxHeight) =>
			{
				write(output, important, field.css(), "none");
			}
			Self::Size(field, length) => write(output, important, field.css(), &length.css()),
			Self::Edge(field, edge, length) => {
				let prefix = match (field, edge) {
					(EdgeField::Padding, _) => "padding-",
					(EdgeField::Margin, _) => "margin-",
					(EdgeField::Inset, Edge::Start | Edge::End) => "inset-",
					(EdgeField::Inset, _) => "",
				};

				write(
					output,
					important,
					&format!("{prefix}{}", edge.css()),
					&length.css(),
				);
			}
			Self::SafePadding(edge, offset) => {
				let inset = format!("env(safe-area-inset-{})", edge.css());
				let value = if offset.is_zero() {
					inset
				} else {
					format!("calc({inset} + {})", offset.css())
				};

				write(
					output,
					important,
					&format!("padding-{}", edge.css()),
					&value,
				);
			}
			Self::Gap(axis, length) => {
				write(
					output,
					important,
					axis.property("column-gap", "row-gap"),
					&length.css(),
				);
			}
			_ => return false,
		}

		true
	}

	/// The color, text, border, and radius declarations.
	fn css_paint(&self, output: &mut String, important: bool) {
		match self {
			Self::Color(field, value) => {
				let css = value.css();
				write(
					output,
					important,
					match *field {
						ColorField::Text => "color",
						ColorField::Background => "background-color",
						ColorField::Border => "border-color",
					},
					&css,
				);

				if *field == ColorField::Border {
					write(output, important, "--lk-border-color", &css);
				}
			}
			Self::FontSize(value) => write(output, important, "font-size", &value.css()),
			Self::FontWeight(value) => {
				write(
					output,
					important,
					"font-weight",
					keyword::font_weight(*value),
				);
			}
			Self::LineHeight(value) => write(output, important, "line-height", &value.css()),
			Self::Italic(value) => {
				write(output, important, "font-style", keyword::font_style(*value));
			}
			Self::TextAlign(value) => {
				let value = keyword::text_align(*value);
				write(output, important, "text-align", value);
				write(output, important, "--lk-text-align", value);
			}
			Self::BorderWidth(value) => {
				write(output, important, "border-width", &value.css());
				write(output, important, "border-style", "solid");
				write(
					output,
					important,
					"border-color",
					"var(--lk-border-color,currentColor)",
				);
				write(output, important, "box-shadow", "none");
			}
			Self::EdgeBorderWidth(edges, value) => {
				for edge in *edges {
					write(
						output,
						important,
						&format!("border-{}-width", edge.css()),
						&value.css(),
					);
				}

				write(output, important, "border-style", "solid");
				write(
					output,
					important,
					"border-color",
					"var(--lk-border-color,currentColor)",
				);
				write(output, important, "box-shadow", "none");
			}
			Self::Radius(value) => {
				let radius = value.css();
				write(output, important, "border-radius", &radius);
				let clip = if value.is_zero() {
					"none".to_owned()
				} else {
					format!("inset(0 round {radius})")
				};

				write(output, important, "clip-path", &clip);
			}
			Self::CornerRadii(corners, value) => {
				let radius = value.css();
				for corner in *corners {
					write(output, important, corner.css(), &radius);
				}
			}
			Self::BoxShadow(shadow) => {
				let css = shadow.map_or_else(|| "none".to_owned(), crate::props::BoxShadow::to_css);
				write(output, important, "box-shadow", &css);
			}
			Self::Opacity(value) => write(output, important, "opacity", &value.to_string()),
			Self::Motion(motion) => motion.css(output, important),
			Self::FontFamily(family) => write(output, important, "font-family", &family.css()),
			Self::TabularNumbers(tabular) => {
				write(
					output,
					important,
					"font-variant-numeric",
					if *tabular { "tabular-nums" } else { "normal" },
				);
			}
			Self::Truncate => {
				// Web text is a flex container, whose text never ellipsizes,
				// so a truncated element flows as a block.
				write(output, important, "display", "block");
				write(output, important, "overflow", "hidden");
				write(output, important, "text-overflow", "ellipsis");
				write(output, important, "white-space", "nowrap");
			}
			Self::Unseen(unseen) => {
				write(output, important, "padding", "0");
				write(
					output,
					important,
					"margin",
					if *unseen { "-1px" } else { "0" },
				);
				write(
					output,
					important,
					"clip-path",
					if *unseen { "inset(50%)" } else { "none" },
				);
				// A screen reader runs the words together when each is on a
				// line of its own.
				write(
					output,
					important,
					"white-space",
					if *unseen { "nowrap" } else { "normal" },
				);
			}
			Self::Tracking(ems) => write(output, important, "letter-spacing", &format!("{ems}em")),
			Self::Cursor(cursor) => write(output, important, "cursor", cursor),
			_ => {}
		}
	}
}

fn overflow_css(value: Overflow) -> &'static str {
	match value {
		Overflow::Visible => "visible",
		Overflow::Hidden => "hidden",
		Overflow::Scroll => "scroll",
	}
}

impl Axis {
	/// The one of a horizontal and a vertical CSS property that applies to
	/// this axis.
	fn property(self, x: &'static str, y: &'static str) -> &'static str {
		match self {
			Self::X => x,
			Self::Y => y,
		}
	}
}

impl AlignField {
	fn css(self) -> &'static str {
		match self {
			Self::Items => "align-items",
			Self::SelfItem => "align-self",
			Self::Content => "align-content",
			Self::JustifyItems => "justify-items",
			Self::JustifySelf => "justify-self",
		}
	}
}

impl SizeField {
	fn css(self) -> &'static str {
		match self {
			Self::Width => "width",
			Self::Height => "height",
			Self::MinWidth => "min-width",
			Self::MinHeight => "min-height",
			Self::MaxWidth => "max-width",
			Self::MaxHeight => "max-height",
			Self::Basis => "flex-basis",
		}
	}
}

impl Track {
	fn resolve(&self, context: &StyleContext) -> TrackSizing {
		match self {
			Self::Auto => TrackSizing::Auto,
			Self::Length(Length::Percent(value)) => TrackSizing::Percent(*value),
			Self::Length(length) => TrackSizing::Points(length.points(context)),
			Self::Fraction(value) => TrackSizing::Fraction(*value),
			Self::MinMax(min, max) => TrackSizing::MinMax(Box::new(MinMax {
				min: min.resolve(context),
				max: max.resolve(context),
			})),
		}
	}

	fn css(&self) -> String {
		match self {
			Self::Auto => "auto".to_owned(),
			Self::Length(length) => length.css(),
			Self::Fraction(value) => format!("{value}fr"),
			Self::MinMax(min, max) => format!("minmax({},{})", min.css(), max.css()),
		}
	}
}

fn align_css(align: Align, field: AlignField) -> &'static str {
	// The `justify-*` properties of grid items take the box alignment spelling.
	let justify = matches!(field, AlignField::JustifyItems | AlignField::JustifySelf);

	match align {
		Align::FlexStart if justify => "start",

		Align::FlexEnd if justify => "end",
		_ => keyword::align(align),
	}
}
