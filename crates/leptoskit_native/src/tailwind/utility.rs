use leptoskit_yoga::Align;
use leptoskit_yoga::BoxSizing;
use leptoskit_yoga::Display;
use leptoskit_yoga::FlexDirection;
use leptoskit_yoga::FlexWrap;
use leptoskit_yoga::GridAutoFlow;
use leptoskit_yoga::GridLine;
use leptoskit_yoga::GridPlacement;
use leptoskit_yoga::JustifyContent;
use leptoskit_yoga::Overflow;
use leptoskit_yoga::PositionType;

use super::declaration::AlignField;
use super::declaration::Axis;
use super::declaration::ColorField;
use super::declaration::Corner;
use super::declaration::Declaration;
use super::declaration::Edge;
use super::declaration::EdgeField;
use super::declaration::FontFamily;
use super::declaration::Leading;
use super::declaration::SizeField;
use super::declaration::Track;
use super::value::Length;
use super::value::arbitrary;
use super::value::bounded;
use super::value::color;
use super::value::finite;
use crate::Color;
use crate::FontWeight;
use crate::TextAlign;
use crate::props::BoxShadow;

type Parsed = Result<(u16, Vec<Declaration>), String>;

pub(super) fn parse(utility: &str) -> Parsed {
	// `truncate` lays its element out as a block, so it ranks before
	// `flex`, `grid`, and `hidden`, which override that display.
	if utility == "truncate" {
		return Ok((99, vec![Declaration::Truncate]));
	}

	// Every other utility overrides these, as in Tailwind.
	match utility {
		"sr-only" => return Ok((0, screen_reader_only(true))),
		"not-sr-only" => return Ok((0, screen_reader_only(false))),
		_ => {}
	}

	if let Some(declaration) = keyword(utility) {
		let rank = match declaration {
			Declaration::Flex(..) => 110,
			Declaration::Grow(_) | Declaration::Shrink(_) => 121,
			Declaration::OverflowAxis(..) => 101,
			_ => 100,
		};

		return Ok((rank, vec![declaration]));
	}

	if let Some(result) = super::motion::parse(utility) {
		return result;
	}

	if let Some(result) = z_index(utility) {
		return result;
	}

	if let Some(result) = spacing(utility) {
		return result;
	}

	if let Some(result) = sizing(utility) {
		return result;
	}

	if let Some(result) = grid(utility) {
		return result;
	}

	if let Some(result) = alignment(utility) {
		return result;
	}

	if let Some(result) = paint(utility) {
		return result;
	}

	if let Some(value) = utility.strip_prefix("grow-") {
		return non_negative(value).map(|value| (121, vec![Declaration::Grow(value)]));
	}

	if let Some(value) = utility.strip_prefix("shrink-") {
		return non_negative(value).map(|value| (121, vec![Declaration::Shrink(value)]));
	}

	if let Some(value) = utility.strip_prefix("flex-") {
		let value = non_negative(value)?;
		return Ok((
			110,
			vec![Declaration::Flex(value, 1.0, Length::Percent(0.0))],
		));
	}

	if let Some(value) = utility.strip_prefix("aspect-") {
		let value = arbitrary(value).unwrap_or(value);
		let ratio = if let Some((width, height)) = value.split_once('/') {
			let width = finite(width)?;
			let height = finite(height)?;

			if width <= 0.0 || height <= 0.0 {
				return Err("aspect ratio dimensions must be positive".to_owned());
			}

			bounded(width / height)?
		} else {
			finite(value)?
		};

		if !(0.000_001..=1_000_000.0).contains(&ratio) {
			return Err("aspect ratio must be between 0.000001 and 1000000".to_owned());
		}

		return Ok((100, vec![Declaration::Aspect(Some(ratio))]));
	}

	Err(format!("unsupported utility `{utility}`"))
}

/// Takes an element out of sight without hiding it from screen readers: one
/// pixel, outside the flow of the page. `false` puts it back.
fn screen_reader_only(unseen: bool) -> Vec<Declaration> {
	let (position, size, overflow) = if unseen {
		(PositionType::Absolute, Length::Px(1.0), Overflow::Hidden)
	} else {
		(PositionType::Relative, Length::Auto, Overflow::Visible)
	};

	vec![
		Declaration::Position(position),
		Declaration::Size(SizeField::Width, size.clone()),
		Declaration::Size(SizeField::Height, size),
		Declaration::Overflow(overflow),
		Declaration::Unseen(unseen),
	]
}

fn z_index(utility: &str) -> Option<Parsed> {
	let negative = utility.starts_with("-z-");
	let rest = if negative {
		utility.strip_prefix("-z-")?
	} else {
		utility.strip_prefix("z-")?
	};
	let raw = arbitrary(rest).unwrap_or(rest);
	let parsed: Result<i32, String> = raw
		.trim()
		.parse::<i32>()
		.map_err(|_| format!("invalid z-index `{utility}`"))
		.and_then(|value| {
			let value = if negative {
				value
					.checked_neg()
					.ok_or_else(|| format!("z-index out of range `{utility}`"))?
			} else {
				value
			};
			if !(-100_000..=100_000).contains(&value) {
				return Err(format!(
					"z-index `{utility}` must be within -100000..=100000"
				));
			}
			Ok(value)
		});
	Some(parsed.map(|value| (100, vec![Declaration::ZIndex(value)])))
}

fn keyword(utility: &str) -> Option<Declaration> {
	Some(match utility {
		"flex" => Declaration::Display(Display::Flex),
		"grid" => Declaration::Display(Display::Grid),
		"hidden" => Declaration::Display(Display::None),
		"relative" => Declaration::Position(PositionType::Relative),
		"absolute" => Declaration::Position(PositionType::Absolute),
		"fixed" => Declaration::Position(PositionType::Fixed),
		"sticky" => Declaration::Position(PositionType::Sticky),
		"box-border" => Declaration::BoxSizing(BoxSizing::BorderBox),
		"box-content" => Declaration::BoxSizing(BoxSizing::ContentBox),
		"overflow-visible" => Declaration::Overflow(Overflow::Visible),
		"overflow-hidden" => Declaration::Overflow(Overflow::Hidden),
		"overflow-scroll" => Declaration::Overflow(Overflow::Scroll),
		"overflow-x-visible" => Declaration::OverflowAxis(Axis::X, Overflow::Visible),
		"overflow-x-hidden" => Declaration::OverflowAxis(Axis::X, Overflow::Hidden),
		"overflow-x-scroll" => Declaration::OverflowAxis(Axis::X, Overflow::Scroll),
		"overflow-y-visible" => Declaration::OverflowAxis(Axis::Y, Overflow::Visible),
		"overflow-y-hidden" => Declaration::OverflowAxis(Axis::Y, Overflow::Hidden),
		"overflow-y-scroll" => Declaration::OverflowAxis(Axis::Y, Overflow::Scroll),
		"flex-row" => Declaration::FlexDirection(FlexDirection::Row),
		"flex-row-reverse" => Declaration::FlexDirection(FlexDirection::RowReverse),
		"flex-col" => Declaration::FlexDirection(FlexDirection::Column),
		"flex-col-reverse" => Declaration::FlexDirection(FlexDirection::ColumnReverse),
		"flex-wrap" => Declaration::FlexWrap(FlexWrap::Wrap),
		"flex-wrap-reverse" => Declaration::FlexWrap(FlexWrap::WrapReverse),
		"flex-nowrap" => Declaration::FlexWrap(FlexWrap::NoWrap),
		"flex-auto" => Declaration::Flex(1.0, 1.0, Length::Auto),
		"flex-initial" => Declaration::Flex(0.0, 1.0, Length::Auto),
		"flex-none" => Declaration::Flex(0.0, 0.0, Length::Auto),
		"grow" => Declaration::Grow(1.0),
		"shrink" => Declaration::Shrink(1.0),
		"aspect-auto" => Declaration::Aspect(None),
		"aspect-square" => Declaration::Aspect(Some(1.0)),
		"aspect-video" => Declaration::Aspect(Some(16.0 / 9.0)),
		"font-thin" => Declaration::FontWeight(FontWeight::Thin),
		"font-extralight" => Declaration::FontWeight(FontWeight::ExtraLight),
		"font-light" => Declaration::FontWeight(FontWeight::Light),
		"font-normal" => Declaration::FontWeight(FontWeight::Regular),
		"font-medium" => Declaration::FontWeight(FontWeight::Medium),
		"font-semibold" => Declaration::FontWeight(FontWeight::Semibold),
		"font-bold" => Declaration::FontWeight(FontWeight::Bold),
		"font-extrabold" => Declaration::FontWeight(FontWeight::ExtraBold),
		"font-black" => Declaration::FontWeight(FontWeight::Black),
		"italic" => Declaration::Italic(true),
		"not-italic" => Declaration::Italic(false),
		"text-start" => Declaration::TextAlign(TextAlign::Start),
		"text-center" => Declaration::TextAlign(TextAlign::Center),
		"text-end" => Declaration::TextAlign(TextAlign::End),
		"font-sans" => Declaration::FontFamily(FontFamily::Sans),
		"font-serif" => Declaration::FontFamily(FontFamily::Serif),
		"font-mono" => Declaration::FontFamily(FontFamily::Mono),
		"tabular-nums" => Declaration::TabularNumbers(true),
		"normal-nums" => Declaration::TabularNumbers(false),
		"tracking-tighter" => Declaration::Tracking(-0.05),
		"tracking-tight" => Declaration::Tracking(-0.025),
		"tracking-normal" => Declaration::Tracking(0.0),
		"tracking-wide" => Declaration::Tracking(0.025),
		"tracking-wider" => Declaration::Tracking(0.05),
		"tracking-widest" => Declaration::Tracking(0.1),
		"cursor-auto" => Declaration::Cursor("auto"),
		"cursor-default" => Declaration::Cursor("default"),
		"cursor-pointer" => Declaration::Cursor("pointer"),
		"cursor-text" => Declaration::Cursor("text"),
		"cursor-not-allowed" => Declaration::Cursor("not-allowed"),
		_ => return None,
	})
}

fn spacing(utility: &str) -> Option<Parsed> {
	let negative = utility.starts_with('-');
	let utility = utility.strip_prefix('-').unwrap_or(utility);
	let (prefix, value) = utility.split_once('-')?;

	let (field, edges, rank) = match prefix {
		"p" => (
			EdgeField::Padding,
			&[Edge::Top, Edge::Right, Edge::Bottom, Edge::Left][..],
			200,
		),
		"px" => (EdgeField::Padding, &[Edge::Left, Edge::Right][..], 201),
		"py" => (EdgeField::Padding, &[Edge::Top, Edge::Bottom][..], 201),
		"pt" => (EdgeField::Padding, &[Edge::Top][..], 202),
		"pr" => (EdgeField::Padding, &[Edge::Right][..], 202),
		"pb" => (EdgeField::Padding, &[Edge::Bottom][..], 202),
		"pl" => (EdgeField::Padding, &[Edge::Left][..], 202),
		"ps" => (EdgeField::Padding, &[Edge::Start][..], 202),
		"pe" => (EdgeField::Padding, &[Edge::End][..], 202),
		"m" => (
			EdgeField::Margin,
			&[Edge::Top, Edge::Right, Edge::Bottom, Edge::Left][..],
			200,
		),
		"mx" => (EdgeField::Margin, &[Edge::Left, Edge::Right][..], 201),
		"my" => (EdgeField::Margin, &[Edge::Top, Edge::Bottom][..], 201),
		"mt" => (EdgeField::Margin, &[Edge::Top][..], 202),
		"mr" => (EdgeField::Margin, &[Edge::Right][..], 202),
		"mb" => (EdgeField::Margin, &[Edge::Bottom][..], 202),
		"ml" => (EdgeField::Margin, &[Edge::Left][..], 202),
		"ms" => (EdgeField::Margin, &[Edge::Start][..], 202),
		"me" => (EdgeField::Margin, &[Edge::End][..], 202),
		"inset" => (
			EdgeField::Inset,
			&[Edge::Top, Edge::Right, Edge::Bottom, Edge::Left][..],
			200,
		),
		"top" => (EdgeField::Inset, &[Edge::Top][..], 202),
		"right" => (EdgeField::Inset, &[Edge::Right][..], 202),
		"bottom" => (EdgeField::Inset, &[Edge::Bottom][..], 202),
		"left" => (EdgeField::Inset, &[Edge::Left][..], 202),
		"start" => (EdgeField::Inset, &[Edge::Start][..], 202),
		"end" => (EdgeField::Inset, &[Edge::End][..], 202),
		_ => {
			if let Some(value) = utility.strip_prefix("inset-x-") {
				return Some(edge_value(
					EdgeField::Inset,
					&[Edge::Left, Edge::Right],
					201,
					value,
					negative,
				));
			}

			if let Some(value) = utility.strip_prefix("inset-y-") {
				return Some(edge_value(
					EdgeField::Inset,
					&[Edge::Top, Edge::Bottom],
					201,
					value,
					negative,
				));
			}

			if let Some(value) = utility.strip_prefix("gap-") {
				return Some(gap(value, negative));
			}

			return None;
		}
	};

	// `inset-x-*` and `inset-y-*` share the first prefix with `inset-*`.
	if field == EdgeField::Inset && prefix == "inset" {
		if let Some(value) = value.strip_prefix("x-") {
			return Some(edge_value(
				field,
				&[Edge::Left, Edge::Right],
				201,
				value,
				negative,
			));
		}

		if let Some(value) = value.strip_prefix("y-") {
			return Some(edge_value(
				field,
				&[Edge::Top, Edge::Bottom],
				201,
				value,
				negative,
			));
		}
	}

	Some(edge_value(field, edges, rank, value, negative))
}

fn edge_value(field: EdgeField, edges: &[Edge], rank: u16, value: &str, negative: bool) -> Parsed {
	if negative && (field == EdgeField::Padding || value == "auto") {
		return Err("this utility does not accept a negative prefix".to_owned());
	}

	let safe_offset = match value.strip_prefix("safe") {
		Some("") => Some("0"),
		Some(rest) => rest.strip_prefix("-offset-"),
		None => None,
	};

	if field == EdgeField::Padding
		&& let Some(offset) = safe_offset
	{
		// CSS names the insets by side alone, so a start or an end has none.
		if edges
			.iter()
			.any(|edge| matches!(edge, Edge::Start | Edge::End))
		{
			return Err("safe-area insets have sides: use `pl-safe` or `pr-safe`".to_owned());
		}

		let offset = Length::spacing(offset, false, false, false)?.absolute()?;
		return Ok((
			rank,
			edges
				.iter()
				.map(|edge| Declaration::SafePadding(*edge, offset.clone()))
				.collect(),
		));
	}

	let allow_negative = field != EdgeField::Padding;
	let length = Length::spacing(
		value,
		allow_negative,
		allow_negative,
		field == EdgeField::Inset,
	)?;
	let length = if negative { length.negated()? } else { length };
	Ok((
		rank,
		edges
			.iter()
			.map(|edge| Declaration::Edge(field, *edge, length.clone()))
			.collect(),
	))
}

fn gap(value: &str, negative: bool) -> Parsed {
	if negative {
		return Err("gaps cannot be negative".to_owned());
	}

	let (axes, value, rank) = if let Some(value) = value.strip_prefix("x-") {
		(&[Axis::X][..], value, 201)
	} else if let Some(value) = value.strip_prefix("y-") {
		(&[Axis::Y][..], value, 201)
	} else {
		(&[Axis::X, Axis::Y][..], value, 200)
	};

	let length = Length::spacing(value, false, false, false)?;
	Ok((
		rank,
		axes.iter()
			.map(|axis| Declaration::Gap(*axis, length.clone()))
			.collect(),
	))
}

fn sizing(utility: &str) -> Option<Parsed> {
	let prefixes = [
		("min-w-", SizeField::MinWidth),
		("min-h-", SizeField::MinHeight),
		("max-w-", SizeField::MaxWidth),
		("max-h-", SizeField::MaxHeight),
		("basis-", SizeField::Basis),
		("w-", SizeField::Width),
		("h-", SizeField::Height),
	];

	for (prefix, field) in prefixes {
		if let Some(value) = utility.strip_prefix(prefix) {
			let length = size_value(value, field);

			return Some(length.map(|length| (121, vec![Declaration::Size(field, length)])));
		}
	}

	utility.strip_prefix("size-").map(|value| {
		size_value(value, SizeField::Width).map(|length| {
			(
				120,
				vec![
					Declaration::Size(SizeField::Width, length.clone()),
					Declaration::Size(SizeField::Height, length),
				],
			)
		})
	})
}

fn size_value(value: &str, field: SizeField) -> Result<Length, String> {
	let keyword = arbitrary(value).unwrap_or(value);
	let maximum = matches!(field, SizeField::MaxWidth | SizeField::MaxHeight);
	let minimum = matches!(field, SizeField::MinWidth | SizeField::MinHeight);

	if maximum && keyword == "none" {
		return Ok(Length::Auto);
	}

	if (maximum || minimum) && keyword == "auto" {
		return Err(
			"automatic minimum and maximum sizing is unsupported; use max-*-none to remove a \
			 maximum"
				.to_owned(),
		);
	}

	if value == "screen" {
		return Ok(match field {
			SizeField::Height | SizeField::MinHeight | SizeField::MaxHeight => Length::Vh(100.0),
			_ => Length::Vw(100.0),
		});
	}

	if matches!(field, SizeField::MaxWidth | SizeField::Width) {
		let rem = match value {
			"3xs" => Some(16.0),
			"2xs" => Some(18.0),
			"xs" => Some(20.0),
			"sm" => Some(24.0),
			"md" => Some(28.0),
			"lg" => Some(32.0),
			"xl" => Some(36.0),
			"2xl" => Some(42.0),
			"3xl" => Some(48.0),
			"4xl" => Some(56.0),
			"5xl" => Some(64.0),
			"6xl" => Some(72.0),
			"7xl" => Some(80.0),
			_ => None,
		};

		if let Some(rem) = rem {
			return Ok(Length::Rem(rem));
		}
	}

	Length::spacing(value, false, true, true)
}

fn alignment(utility: &str) -> Option<Parsed> {
	if let Some(value) = utility.strip_prefix("justify-")
		&& !value.starts_with("items-")
		&& !value.starts_with("self-")
	{
		let justify = match value {
			"start" => JustifyContent::FlexStart,
			"end" => JustifyContent::FlexEnd,
			"center" => JustifyContent::Center,
			"between" => JustifyContent::SpaceBetween,
			"around" => JustifyContent::SpaceAround,
			"evenly" => JustifyContent::SpaceEvenly,
			_ => return Some(Err(format!("unsupported justification `{value}`"))),
		};

		return Some(Ok((100, vec![Declaration::Justify(justify)])));
	}

	for (prefix, field) in [
		("items-", AlignField::Items),
		("self-", AlignField::SelfItem),
		("content-", AlignField::Content),
		("justify-items-", AlignField::JustifyItems),
		("justify-self-", AlignField::JustifySelf),
	] {
		if let Some(value) = utility.strip_prefix(prefix) {
			return Some(
				align_value(value, field)
					.map(|align| (100, vec![Declaration::Align(field, align)])),
			);
		}
	}

	for (prefix, fields) in [
		(
			"place-items-",
			[AlignField::Items, AlignField::JustifyItems],
		),
		(
			"place-self-",
			[AlignField::SelfItem, AlignField::JustifySelf],
		),
	] {
		if let Some(value) = utility.strip_prefix(prefix) {
			return Some(align_value(value, fields[0]).and_then(|align| {
				align_value(value, fields[1])?;
				Ok((
					99,
					fields
						.iter()
						.map(|field| Declaration::Align(*field, align))
						.collect(),
				))
			}));
		}
	}

	None
}

fn align_value(value: &str, field: AlignField) -> Result<Align, String> {
	let align = match value {
		"start" => Align::FlexStart,
		"end" => Align::FlexEnd,
		"center" => Align::Center,
		"stretch" => Align::Stretch,
		"auto" if matches!(field, AlignField::SelfItem | AlignField::JustifySelf) => Align::Auto,
		"between" if field == AlignField::Content => Align::SpaceBetween,
		"around" if field == AlignField::Content => Align::SpaceAround,
		"evenly" if field == AlignField::Content => Align::SpaceEvenly,
		_ => return Err(format!("unsupported alignment `{value}`")),
	};

	Ok(align)
}

fn paint(utility: &str) -> Option<Parsed> {
	if let Some(value) = utility.strip_prefix("font-").and_then(arbitrary) {
		return Some(font_family(value).map(|family| (300, vec![Declaration::FontFamily(family)])));
	}

	if let Some(value) = utility.strip_prefix("bg-") {
		return Some(
			color(value)
				.map(|color| (300, vec![Declaration::Color(ColorField::Background, color)])),
		);
	}

	if let Some(value) = utility.strip_prefix("text-") {
		return text_paint(value);
	}

	if let Some(value) = utility.strip_prefix("leading-") {
		return Some(leading(value).map(|leading| (300, vec![Declaration::LineHeight(leading)])));
	}

	if utility == "border" {
		return Some(Ok((300, vec![Declaration::BorderWidth(Length::Px(1.0))])));
	}

	if let Some(parsed) = edge_border(utility) {
		return Some(parsed);
	}

	if let Some(value) = utility.strip_prefix("border-") {
		return border_paint(value);
	}

	if utility == "rounded" || utility.starts_with("rounded-") {
		if let Some(parsed) = corner_rounded(utility) {
			return Some(parsed);
		}
		return rounded_paint(utility.strip_prefix("rounded-").unwrap_or("sm"));
	}

	if utility == "shadow" || utility.starts_with("shadow-") {
		return shadow_paint(utility);
	}

	if let Some(value) = utility.strip_prefix("opacity-") {
		let value = if let Some(value) = arbitrary(value) {
			value.strip_suffix('%').map_or_else(
				|| finite(value),
				|value| finite(value).map(|value| value / 100.0),
			)
		} else {
			finite(value).map(|value| value / 100.0)
		};
		return Some(value.and_then(|value| {
			if !(0.0..=1.0).contains(&value) {
				return Err("opacity must be between 0 and 100%".to_owned());
			}

			Ok((300, vec![Declaration::Opacity(value)]))
		}));
	}

	None
}

/// `text-sm`, `text-[14px]`, `text-sm/6` (a size and a line height), or a
/// text color.
#[expect(
	clippy::unnecessary_wraps,
	reason = "the caller reads it as an optional match"
)]
fn text_paint(value: &str) -> Option<Parsed> {
	// A slash after a size sets the line height; after a color, it is the
	// color's opacity, as in `text-black/50`.
	if let Some((size, line_height)) = value.rsplit_once('/')
		&& let Some(size) = font_size(size)
	{
		return Some(size.and_then(|size| {
			Ok((
				300,
				vec![
					Declaration::FontSize(size),
					Declaration::LineHeight(leading(line_height)?),
				],
			))
		}));
	}

	if let Some(size) = font_size(value) {
		return Some(size.map(|size| (300, vec![Declaration::FontSize(size)])));
	}

	Some(color(value).map(|color| (300, vec![Declaration::Color(ColorField::Text, color)])))
}

/// The font size a `text-*` value names, or `None` when it names a color.
fn font_size(value: &str) -> Option<Result<Length, String>> {
	let rem = match value {
		"xs" => Some(0.75),
		"sm" => Some(0.875),
		"base" => Some(1.0),
		"lg" => Some(1.125),
		"xl" => Some(1.25),
		"2xl" => Some(1.5),
		"3xl" => Some(1.875),
		"4xl" => Some(2.25),
		"5xl" => Some(3.0),
		"6xl" => Some(3.75),
		"7xl" => Some(4.5),
		"8xl" => Some(6.0),
		"9xl" => Some(8.0),
		_ => None,
	};

	if let Some(rem) = rem {
		return Some(Ok(Length::Rem(rem)));
	}

	let inner = arbitrary(value)?;
	let inner = inner.strip_prefix("length:").unwrap_or(inner);

	(!super::value::looks_like_arbitrary_color(inner))
		.then(|| Length::parse(inner, false, false).and_then(Length::absolute))
}

/// A line height: `leading-tight` and the other named multiples, `leading-6`
/// on the spacing scale, `leading-[1.4]` as a multiple, or `leading-[20px]`
/// and `leading-[150%]` as lengths.
fn leading(value: &str) -> Result<Leading, String> {
	let multiple = match value {
		"none" => Some(1.0),
		"tight" => Some(1.25),
		"snug" => Some(1.375),
		"normal" => Some(1.5),
		"relaxed" => Some(1.625),
		"loose" => Some(2.0),
		_ => None,
	};

	let leading = if let Some(multiple) = multiple {
		Leading::Relative(multiple)
	} else if let Some(inner) = arbitrary(value) {
		let inner = inner.strip_prefix("length:").unwrap_or(inner);

		if let Ok(multiple) = finite(inner) {
			Leading::Relative(multiple)
		} else {
			match Length::parse(inner, false, false)? {
				// A percentage is of the font size, so it is a multiple.
				Length::Percent(fraction) => Leading::Relative(fraction),
				length => Leading::Length(length.absolute()?),
			}
		}
	} else {
		Leading::Length(Length::spacing(value, false, false, false)?)
	};

	match &leading {
		Leading::Relative(multiple) if *multiple <= 0.0 => {
			Err("line height must be positive".to_owned())
		}
		Leading::Length(length) if length.is_zero() => {
			Err("line height must be positive".to_owned())
		}
		_ => Ok(leading),
	}
}

/// A border width or color, from `border-2` or `border-slate-700`.
#[expect(
	clippy::unnecessary_wraps,
	reason = "the caller reads it as an optional match"
)]
fn border_paint(value: &str) -> Option<Parsed> {
	if value
		.chars()
		.next()
		.is_some_and(|character| character.is_ascii_digit())
	{
		return Some(
			non_negative(value)
				.map(|width| (300, vec![Declaration::BorderWidth(Length::Px(width))])),
		);
	}

	if let Some(inner) = arbitrary(value)
		&& !super::value::looks_like_arbitrary_color(inner)
	{
		return Some(
			Length::parse(inner.strip_prefix("length:").unwrap_or(inner), false, false)
				.and_then(Length::absolute)
				.map(|width| (300, vec![Declaration::BorderWidth(width)])),
		);
	}

	Some(color(value).map(|color| (301, vec![Declaration::Color(ColorField::Border, color)])))
}

/// Parses a named or arbitrary radius length (`none`, `sm`, `lg`, `full`, `[10px]`).
fn radius_length(value: &str) -> Result<Length, String> {
	match value {
		"none" => Ok(Length::Px(0.0)),
		"xs" => Ok(Length::Rem(0.125)),
		"sm" => Ok(Length::Rem(0.25)),
		"md" => Ok(Length::Rem(0.375)),
		"lg" => Ok(Length::Rem(0.5)),
		"xl" => Ok(Length::Rem(0.75)),
		"2xl" => Ok(Length::Rem(1.0)),
		"3xl" => Ok(Length::Rem(1.5)),
		"4xl" => Ok(Length::Rem(2.0)),
		"full" => Ok(Length::Px(9999.0)),
		_ => Length::parse(value, false, false).and_then(Length::absolute),
	}
}

/// A corner radius, from `rounded-lg`.
#[expect(
	clippy::unnecessary_wraps,
	reason = "the caller reads it as an optional match"
)]
fn rounded_paint(value: &str) -> Option<Parsed> {
	Some(radius_length(value).map(|length| (300, vec![Declaration::Radius(length)])))
}

/// Per-corner or per-side border radius (`rounded-t-lg`, `rounded-tl-md`, `rounded-b`).
fn corner_rounded(utility: &str) -> Option<Parsed> {
	let rest = utility.strip_prefix("rounded-")?;
	let (edge, radius) = rest.split_once('-').unwrap_or((rest, "sm"));
	let corners: &'static [Corner] = match edge {
		"t" => &[Corner::TopLeft, Corner::TopRight],
		"r" => &[Corner::TopRight, Corner::BottomRight],
		"b" => &[Corner::BottomRight, Corner::BottomLeft],
		"l" => &[Corner::TopLeft, Corner::BottomLeft],
		"tl" => &[Corner::TopLeft],
		"tr" => &[Corner::TopRight],
		"br" => &[Corner::BottomRight],
		"bl" => &[Corner::BottomLeft],
		"s" => &[Corner::StartStart, Corner::EndStart],
		"e" => &[Corner::StartEnd, Corner::EndEnd],
		"ss" => &[Corner::StartStart],
		"se" => &[Corner::StartEnd],
		"es" => &[Corner::EndStart],
		"ee" => &[Corner::EndEnd],
		_ => return None,
	};
	let rank = if corners.len() == 1 { 302 } else { 301 };
	Some(
		radius_length(radius).map(|length| (rank, vec![Declaration::CornerRadii(corners, length)])),
	)
}

/// Drop shadow utilities (`shadow-none`, `shadow-xs`, `shadow-sm`, `shadow`, `shadow-md`, `shadow-lg`, `shadow-xl`, `shadow-2xl`).
fn shadow_paint(utility: &str) -> Option<Parsed> {
	let shadow = match utility {
		"shadow-none" => None,
		"shadow-xs" => Some(BoxShadow::new(0.0, 1.0, 2.0, 0.0, Color::rgba(0, 0, 0, 13))),
		"shadow-sm" => Some(BoxShadow::new(0.0, 1.0, 3.0, 0.0, Color::rgba(0, 0, 0, 26))),
		"shadow" => Some(BoxShadow::new(0.0, 1.0, 3.0, 0.0, Color::rgba(0, 0, 0, 31))),
		"shadow-md" => Some(BoxShadow::new(
			0.0,
			4.0,
			6.0,
			-1.0,
			Color::rgba(0, 0, 0, 31),
		)),
		"shadow-lg" => Some(BoxShadow::new(
			0.0,
			10.0,
			15.0,
			-3.0,
			Color::rgba(0, 0, 0, 36),
		)),
		"shadow-xl" => Some(BoxShadow::new(
			0.0,
			20.0,
			25.0,
			-5.0,
			Color::rgba(0, 0, 0, 41),
		)),
		"shadow-2xl" => Some(BoxShadow::new(
			0.0,
			25.0,
			50.0,
			-12.0,
			Color::rgba(0, 0, 0, 64),
		)),
		_ => return None,
	};
	Some(Ok((305, vec![Declaration::BoxShadow(shadow)])))
}

/// `border-t`, `border-l-2`, `border-x-[3px]`: a border on some edges only,
/// one pixel wide unless a width follows.
fn edge_border(utility: &str) -> Option<Parsed> {
	let rest = utility.strip_prefix("border-")?;
	let (side, width) = rest.split_once('-').unwrap_or((rest, ""));

	let edges: &'static [Edge] = match side {
		"t" => &[Edge::Top],
		"r" => &[Edge::Right],
		"b" => &[Edge::Bottom],
		"l" => &[Edge::Left],
		"x" => &[Edge::Left, Edge::Right],
		"y" => &[Edge::Top, Edge::Bottom],
		"s" => &[Edge::Start],
		"e" => &[Edge::End],
		_ => return None,
	};

	let width = if width.is_empty() {
		Ok(Length::Px(1.0))
	} else if let Some(inner) = arbitrary(width) {
		Length::parse(inner.strip_prefix("length:").unwrap_or(inner), false, false)
			.and_then(Length::absolute)
	} else {
		non_negative(width).map(Length::Px)
	};

	// Single edges outrank axis pairs, as `border-l` beats `border-x`.
	let rank = if edges.len() == 1 { 303 } else { 302 };
	Some(width.map(|width| (rank, vec![Declaration::EdgeBorderWidth(edges, width)])))
}

/// Parses a grid utility, or returns `None` when `utility` is not one.
///
/// Like [`super::motion::parse`], it checks the prefixes every grid utility
/// starts with first, so an app that uses no grid never translates the
/// parser.
#[inline]
fn grid(utility: &str) -> Option<Parsed> {
	let body = utility.strip_prefix('-').unwrap_or(utility);

	if !["grid-", "auto-", "col-", "row-"]
		.iter()
		.any(|prefix| body.starts_with(prefix))
	{
		return None;
	}

	parse_grid(utility)
}

#[inline(never)]
fn parse_grid(utility: &str) -> Option<Parsed> {
	for (prefix, axis) in [("grid-cols-", Axis::X), ("grid-rows-", Axis::Y)] {
		if let Some(value) = utility.strip_prefix(prefix) {
			return Some(
				tracks(value).map(|tracks| (100, vec![Declaration::GridTracks(axis, tracks)])),
			);
		}
	}

	for (prefix, axis) in [("auto-cols-", Axis::X), ("auto-rows-", Axis::Y)] {
		if let Some(value) = utility.strip_prefix(prefix) {
			let track = if value == "fr" {
				Ok(fraction_track())
			} else {
				parse_track(arbitrary(value).unwrap_or(value))
			};

			return Some(track.map(|track| (100, vec![Declaration::GridAutoTrack(axis, track)])));
		}
	}

	if let Some(flow) = utility.strip_prefix("grid-flow-") {
		let flow = match flow {
			"row" => GridAutoFlow::Row,
			"col" => GridAutoFlow::Column,
			"dense" | "row-dense" => GridAutoFlow::RowDense,
			"col-dense" => GridAutoFlow::ColumnDense,
			_ => return Some(Err(format!("unsupported grid auto-flow `{flow}`"))),
		};

		return Some(Ok((100, vec![Declaration::GridAutoFlow(flow)])));
	}

	let negative = utility.starts_with('-');
	let utility = utility.strip_prefix('-').unwrap_or(utility);

	for (prefix, axis) in [("col-", Axis::X), ("row-", Axis::Y)] {
		if let Some(value) = utility.strip_prefix(prefix) {
			return Some(placement(value, axis, negative));
		}
	}

	None
}

fn placement(value: &str, axis: Axis, negative: bool) -> Parsed {
	if !negative && value == "auto" {
		return Ok((
			100,
			vec![Declaration::GridPlacement(axis, GridPlacement::AUTO)],
		));
	}

	if !negative && value == "span-full" {
		return Ok((
			100,
			vec![Declaration::GridPlacement(axis, GridPlacement::line(1, -1))],
		));
	}

	if !negative && let Some(value) = value.strip_prefix("span-") {
		let span = arbitrary(value)
			.unwrap_or(value)
			.parse::<u16>()
			.map_err(|_| "invalid grid span")?;

		if span == 0 || span > 10_000 {
			return Err("grid span must be between 1 and 10000".to_owned());
		}
		return Ok((
			100,
			vec![Declaration::GridPlacement(axis, GridPlacement::span(span))],
		));
	}

	if let Some(parsed) = line_placement(value, axis, negative)? {
		return Ok(parsed);
	}

	Err(format!("unsupported grid placement `{value}`"))
}

/// `start-2` or `end-3`: a line on one side of the grid.
fn line_placement(
	value: &str,
	axis: Axis,
	negative: bool,
) -> Result<Option<(u16, Vec<Declaration>)>, String> {
	for (prefix, start) in [("start-", true), ("end-", false)] {
		if let Some(value) = value.strip_prefix(prefix) {
			let line = if value == "auto" && !negative {
				GridLine::Auto
			} else {
				let line = arbitrary(value)
					.unwrap_or(value)
					.parse::<i32>()
					.map_err(|_| "invalid grid line")?;

				if line == 0 || !(-10_000..=10_000).contains(&line) {
					return Err("grid line must be nonzero and between -10000 and 10000".to_owned());
				}

				GridLine::Line(if negative { -line } else { line })
			};

			return Ok(Some((101, vec![Declaration::GridLine(axis, start, line)])));
		}
	}

	Ok(None)
}

fn tracks(value: &str) -> Result<Vec<Track>, String> {
	if value == "none" {
		return Ok(Vec::new());
	}

	if let Some(value) = arbitrary(value) {
		let value = value.replace('_', " ");
		let mut tracks = Vec::new();

		for value in split_top_level(&value, ' ')? {
			if let Some(repeat) = value
				.strip_prefix("repeat(")
				.and_then(|value| value.strip_suffix(')'))
			{
				let (count, repeated) = repeat
					.split_once(',')
					.ok_or("repeat requires a count and tracks")?;
				let count = count
					.trim()
					.parse::<usize>()
					.map_err(|_| "repeat count must be an integer")?;
				let repeated = split_top_level(repeated.trim(), ' ')?
					.into_iter()
					.map(parse_track)
					.collect::<Result<Vec<_>, _>>()?;

				if count == 0 || repeated.is_empty() || count.saturating_mul(repeated.len()) > 256 {
					return Err("grid templates support 1 to 256 tracks".to_owned());
				}

				for _ in 0..count {
					tracks.extend(repeated.iter().cloned());
				}
			} else {
				tracks.push(parse_track(value)?);
			}

			if tracks.len() > 256 {
				return Err("grid templates support at most 256 tracks".to_owned());
			}
		}

		if tracks.is_empty() {
			return Err("grid template cannot be empty".to_owned());
		}

		return Ok(tracks);
	}

	let count = value
		.parse::<usize>()
		.map_err(|_| "grid template requires a track count or arbitrary track list")?;

	if !(1..=256).contains(&count) {
		return Err("grid templates support 1 to 256 tracks".to_owned());
	}

	Ok(vec![fraction_track(); count])
}

fn fraction_track() -> Track {
	Track::MinMax(
		Box::new(Track::Length(Length::Px(0.0))),
		Box::new(Track::Fraction(1.0)),
	)
}

fn parse_track(value: &str) -> Result<Track, String> {
	let value = value.trim();

	if value == "auto" {
		return Ok(Track::Auto);
	}

	if let Some(value) = value.strip_suffix("fr") {
		return non_negative(value).map(Track::Fraction);
	}

	if let Some(value) = value
		.strip_prefix("minmax(")
		.and_then(|value| value.strip_suffix(')'))
	{
		let values = split_top_level(value, ',')?;

		if values.len() != 2 {
			return Err("minmax requires two track sizes".to_owned());
		}

		let min = parse_track(values[0])?;
		let max = parse_track(values[1])?;

		if matches!(min, Track::Fraction(_) | Track::MinMax(..)) || matches!(max, Track::MinMax(..))
		{
			return Err(
				"minmax minimum cannot be a fraction and bounds cannot nest minmax".to_owned(),
			);
		}

		return Ok(Track::MinMax(Box::new(min), Box::new(max)));
	}

	Length::parse(value, false, false).map(Track::Length)
}

fn split_top_level(value: &str, separator: char) -> Result<Vec<&str>, String> {
	let mut depth = 0u8;
	let mut start = 0;
	let mut parts = Vec::new();

	for (index, character) in value.char_indices() {
		match character {
			'(' => {
				depth = depth
					.checked_add(1)
					.filter(|depth| *depth <= 4)
					.ok_or("grid functions are nested too deeply")?;
			}
			')' => depth = depth.checked_sub(1).ok_or("unbalanced grid parentheses")?,

			character if character == separator && depth == 0 => {
				if index > start {
					parts.push(value[start..index].trim());
				} else if separator == ',' {
					return Err("grid function has an empty argument".to_owned());
				}

				start = index + character.len_utf8();
			}

			_ => {}
		}
	}

	if depth != 0 {
		return Err("unbalanced grid parentheses".to_owned());
	}

	if start < value.len() {
		parts.push(value[start..].trim());
	} else if separator == ',' {
		return Err("grid function has an empty argument".to_owned());
	}

	Ok(parts)
}

fn non_negative(value: &str) -> Result<f32, String> {
	let value = finite(arbitrary(value).unwrap_or(value))?;

	if value < 0.0 {
		return Err("value must be non-negative".to_owned());
	}

	Ok(value)
}

/// The family in `font-[var(--name)]`. Only a theme variable is accepted, so
/// a class never spells a family name the CSS would have to quote.
fn font_family(value: &str) -> Result<FontFamily, String> {
	let name = value
		.strip_prefix("var(")
		.and_then(|name| name.strip_suffix(')'))
		.ok_or_else(|| {
			format!(
				"unsupported font family `{value}`; use font-sans, font-serif, font-mono, or \
				 font-[var(--name)]"
			)
		})?;
	let valid = name.len() > 2
		&& name.starts_with("--")
		&& name[2..]
			.chars()
			.all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'));

	if !valid {
		return Err(format!(
			"var() needs a custom property name like `--brand-font`; got `{name}`"
		));
	}

	Ok(FontFamily::Var(name.to_owned()))
}
