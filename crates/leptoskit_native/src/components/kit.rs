//! Higher-level cross-platform UI components composed from core primitives and
//! declarative ARIA metadata.
//!
//! Because every component here is built strictly from [`View`], [`Text`],
//! [`Heading`], [`Button`], [`Link`], [`Image`], [`Modal`], and [`Popover`],
//! they render with real platform widgets and semantic HTML across web, macOS,
//! iOS, Android, Linux, Windows, and terminal targets with zero extra wire
//! kinds.

use std::sync::Arc;

use leptoskit_yoga::Dimension;

use super::ActivityIndicator;
use super::Button;
use super::Heading;
use super::Image;
use super::Link;
use super::Modal;
use super::Popover;
use super::Pressable;
use super::Text;
use super::View;
use super::helpers::Column;
use super::helpers::Row;
use super::labels::component_labels;
use crate::Color;
use crate::Current;
use crate::Element;
use crate::FontWeight;
use crate::Live;
use crate::Placement;
use crate::Role;

/// Visual and semantic severity of a [`Callout`] banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CalloutTone {
	/// Neutral informational note (`role="note"`).
	#[default]
	Info,
	/// Positive confirmation (`role="status"`).
	Success,
	/// Caution or non-fatal warning (`role="status"`).
	Warning,
	/// Critical error or destructive alert (`role="alert"`).
	Danger,
}

impl CalloutTone {
	const fn palette(self) -> (Role, Color, Color, Color) {
		match self {
			Self::Info => (
				Role::Note,
				Color::rgba(239, 246, 255, 255),
				Color::rgba(147, 197, 253, 255),
				Color::rgba(30, 64, 175, 255),
			),
			Self::Success => (
				Role::Status,
				Color::rgba(240, 253, 244, 255),
				Color::rgba(134, 239, 172, 255),
				Color::rgba(22, 101, 52, 255),
			),
			Self::Warning => (
				Role::Status,
				Color::rgba(255, 251, 235, 255),
				Color::rgba(252, 211, 77, 255),
				Color::rgba(146, 64, 14, 255),
			),
			Self::Danger => (
				Role::Alert,
				Color::rgba(254, 242, 242, 255),
				Color::rgba(252, 165, 165, 255),
				Color::rgba(153, 27, 27, 255),
			),
		}
	}
}

/// A structured callout/banner for inline notices, confirmations, warnings,
/// and errors.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Callout(tone: CalloutTone, title: impl Into<String>, body: impl Into<String>) -> Element {
	callout_inner(tone, title.into(), body.into())
}

#[cfg_attr(feature = "devtools", track_caller)]
fn callout_inner(tone: CalloutTone, title: String, body: String) -> Element {
	let (role, bg, border, fg) = tone.palette();
	Column()
		.role(role)
		.background(bg)
		.border(1.0, border)
		.corner_radius(10.0)
		.class("p-4 gap-1")
		.child(Text(title).color(fg).font(14.0, FontWeight::Semibold))
		.child(Text(body).color(fg).font(13.0, FontWeight::Regular))
}

/// Diameter preset for an [`Avatar`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AvatarSize {
	/// 28 × 28 logical pixels.
	Sm,
	/// 40 × 40 logical pixels.
	#[default]
	Md,
	/// 56 × 56 logical pixels.
	Lg,
}

impl AvatarSize {
	const fn px(self) -> (f32, f32) {
		match self {
			Self::Sm => (28.0, 11.0),
			Self::Md => (40.0, 14.0),
			Self::Lg => (56.0, 18.0),
		}
	}
}

/// Circular user avatar showing an [`Image`] when `image_source` is provided
/// or centered initials derived from `name` otherwise.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Avatar(name: impl Into<String>, image_source: Option<&str>, size: AvatarSize) -> Element {
	avatar_inner(name.into(), image_source, size)
}

#[cfg_attr(feature = "devtools", track_caller)]
fn avatar_inner(name: String, image_source: Option<&str>, size: AvatarSize) -> Element {
	let (diameter, font_size) = size.px();
	let radius = diameter / 2.0;

	if let Some(src) = image_source.filter(|s| !s.trim().is_empty()) {
		Image(src)
			.aria_label(name)
			.corner_radius(radius)
			.class("overflow-hidden")
			.with_style(|style| {
				style.width = Dimension::Points(diameter);
				style.height = Dimension::Points(diameter);
			})
	} else {
		let initials = initials_from_name(&name);
		View()
			.role(Role::Img)
			.aria_label(if name.trim().is_empty() {
				"Avatar".to_owned()
			} else {
				name
			})
			.background(Color::rgba(30, 64, 175, 255))
			.color(Color::rgba(255, 255, 255, 255))
			.corner_radius(radius)
			.class("items-center justify-center")
			.with_style(|style| {
				style.width = Dimension::Points(diameter);
				style.height = Dimension::Points(diameter);
			})
			.child(
				Text(initials)
					.font(font_size, FontWeight::Semibold)
					.aria_hidden(true),
			)
	}
}

fn initials_from_name(name: &str) -> String {
	let mut chars = name
		.split_whitespace()
		.filter_map(|part| part.chars().next())
		.take(2)
		.map(|c| c.to_ascii_uppercase());
	let result: String = chars.by_ref().collect();

	if result.is_empty() {
		"?".to_owned()
	} else {
		result
	}
}

/// A decorative rectangular loading placeholder.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Skeleton(width: f32, height: f32) -> Element {
	View()
		.aria_hidden(true)
		.background(Color::rgba(226, 232, 240, 255))
		.corner_radius(6.0)
		.with_style(|style| {
			style.width = Dimension::Points(width.max(0.0));
			style.height = Dimension::Points(height.max(0.0));
		})
}

/// A decorative circular loading placeholder (for avatars and icons).
#[cfg_attr(feature = "devtools", track_caller)]
pub fn SkeletonCircle(diameter: f32) -> Element {
	let d = diameter.max(0.0);
	Skeleton(d, d).corner_radius(d / 2.0)
}

/// A stack of decorative skeleton text lines, shortening the final line.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn SkeletonText(lines: usize) -> Element {
	let mut stack = Column().aria_hidden(true).class("gap-2 w-full");
	let count = lines.max(1);

	for idx in 0..count {
		let is_last = idx + 1 == count && count > 1;
		let line = View()
			.background(Color::rgba(226, 232, 240, 255))
			.corner_radius(4.0)
			.with_style(|style| {
				style.height = Dimension::Points(12.0);
				style.width = if is_last {
					Dimension::Percent(0.65)
				} else {
					Dimension::Percent(1.0)
				};
			});
		stack = stack.child(line);
	}

	stack
}

/// Default anti-flash delay in milliseconds used by [`DelayedLoading`].
///
/// Fast responses (cached or low-latency network) settle before this window
/// expires so users never see a distracting skeleton or spinner flash.
pub const DEFAULT_LOADING_DELAY_MS: u32 = 200;

/// An accessible inline loading indicator with a polite live status label.
///
/// Prefer instant-first cached content (such as stale-while-revalidate CMS
/// slots) whenever possible; reserve `LoadingState` and [`Skeleton`] for
/// live-only or cold uncached reads, ideally wrapped in [`DelayedLoading`].
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn LoadingState(label: impl Into<String>) -> Element {
	loading_state_inner(label.into())
}

#[cfg_attr(feature = "devtools", track_caller)]
fn loading_state_inner(label: String) -> Element {
	Row()
		.role(Role::Status)
		.aria_busy(true)
		.aria_live(Live::Polite)
		.class("items-center gap-2")
		.child(ActivityIndicator(true))
		.child(
			Text(label)
				.color(Color::rgba(100, 116, 139, 255))
				.font(14.0, FontWeight::Regular),
		)
}

/// Wraps a loading placeholder (such as [`Skeleton`], [`SkeletonText`], or
/// [`LoadingState`]) so it stays invisible for `delay_ms` before fading in.
///
/// Uses pure CSS `@starting-style` and native entering transitions with zero
/// JavaScript timers, ensuring fast responses never flash loading chrome.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn DelayedLoading(delay_ms: u32, child: Element) -> Element {
	if delay_ms == 0 {
		return child;
	}
	let clamped = delay_ms.min(60_000);
	View()
		.class(format!(
			"starting:opacity-0 opacity-100 transition-opacity duration-150 delay-{clamped}"
		))
		.child(child)
}

/// A single entry in a [`Breadcrumb`] trail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreadcrumbItem {
	/// Visible label for this segment.
	pub label: String,
	/// Optional link destination. Ancestor entries with `Some(href)` render as
	/// [`Link`]s; the final item renders as the current page.
	pub href: Option<String>,
}

impl BreadcrumbItem {
	/// Creates a linked breadcrumb segment.
	#[must_use]
	pub fn link(label: impl Into<String>, href: impl Into<String>) -> Self {
		Self {
			label: label.into(),
			href: Some(href.into()),
		}
	}

	/// Creates a non-linked breadcrumb segment (typically the current page).
	#[must_use]
	pub fn current(label: impl Into<String>) -> Self {
		Self {
			label: label.into(),
			href: None,
		}
	}
}

/// An accessible navigation breadcrumb (`<nav aria-label="Breadcrumb">` on web).
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Breadcrumb(items: &[BreadcrumbItem]) -> Element {
	let mut list = Row().role(Role::List).class("items-center gap-2 flex-wrap");
	let last_index = items.len().saturating_sub(1);

	for (idx, item) in items.iter().enumerate() {
		let is_last = idx == last_index;
		let mut entry = Row().role(Role::ListItem).class("items-center gap-2");

		if is_last {
			entry = entry.child(
				Text(item.label.clone())
					.aria_current(Current::Page)
					.font(13.0, FontWeight::Semibold),
			);
		} else if let Some(href) = &item.href {
			entry = entry.child(
				Link(item.label.clone(), href.clone())
					.class("text-sm font-medium")
					.color(Color::rgba(37, 99, 235, 255)),
			);
		} else {
			entry = entry.child(Text(item.label.clone()).font(13.0, FontWeight::Regular));
		}

		if !is_last {
			entry = entry.child(
				Text("/")
					.aria_hidden(true)
					.color(Color::rgba(148, 163, 184, 255)),
			);
		}

		list = list.child(entry);
	}

	View()
		.role(Role::Navigation)
		.aria_label(component_labels().breadcrumb)
		.child(list)
}

/// Accessible page-navigation controls (`<nav aria-label="Pagination">` on web).
///
/// `page` is 1-based and clamped to `1..=total_pages.max(1)`.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Pagination(
	page: usize,
	total_pages: usize,
	on_page: impl Fn(usize) + Send + Sync + 'static,
) -> Element {
	let total = total_pages.max(1);
	let current = page.clamp(1, total);
	let on_page: Arc<dyn Fn(usize) + Send + Sync> = Arc::new(on_page);

	let labels = component_labels();
	let mut bar = Row()
		.role(Role::Navigation)
		.aria_label(labels.pagination)
		.class("items-center gap-1 flex-wrap");

	let prev_cb = Arc::clone(&on_page);
	bar = bar.child(
		Button(labels.previous)
			.class("px-3 py-1 rounded border text-sm")
			.enabled(current > 1)
			.on_press(move || prev_cb(current.saturating_sub(1).max(1))),
	);

	// Show a compact window around the current page when total_pages is large.
	let window_start = current.saturating_sub(2).max(1);
	let window_end = (window_start + 4).min(total);
	let window_start = window_end.saturating_sub(4).max(1);

	for p in window_start..=window_end {
		let cb = Arc::clone(&on_page);
		let active = p == current;
		let mut btn = Button(p.to_string())
			.class("px-3 py-1 rounded border text-sm")
			.on_press(move || cb(p));

		if active {
			btn = btn
				.aria_current(Current::Page)
				.background(Color::rgba(30, 64, 175, 255))
				.color(Color::rgba(255, 255, 255, 255));
		}

		bar = bar.child(btn);
	}

	let next_cb = Arc::clone(&on_page);
	bar = bar.child(
		Button(labels.next)
			.class("px-3 py-1 rounded border text-sm")
			.enabled(current < total)
			.on_press(move || next_cb((current + 1).min(total))),
	);

	bar
}

/// One segment in a [`SegmentedControl`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentedOption {
	/// Programmatic value returned to `on_change`.
	pub value: String,
	/// Visible label rendered on the segment.
	pub label: String,
}

impl SegmentedOption {
	/// Creates a segment with `value` and visible `label`.
	#[must_use]
	pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
		Self {
			value: value.into(),
			label: label.into(),
		}
	}
}

/// A horizontal single-select pill control with `radiogroup` / `radio` ARIA
/// semantics that works across web, desktop, mobile, and terminal targets.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn SegmentedControl(
	label: impl Into<String>,
	options: &[SegmentedOption],
	selected: &str,
	on_change: impl Fn(&str) + Send + Sync + 'static,
) -> Element {
	let on_change: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(on_change);
	let mut group = Row()
		.role(Role::RadioGroup)
		.aria_label(label)
		.background(Color::rgba(241, 245, 249, 255))
		.corner_radius(10.0)
		.class("p-1 gap-1 self-start flex-wrap");

	for opt in options {
		let is_selected = opt.value == selected;
		let value = opt.value.clone();
		let cb = Arc::clone(&on_change);
		let mut pill = Pressable(opt.label.clone())
			.role(Role::Radio)
			.aria_checked(is_selected)
			.corner_radius(8.0)
			.class("px-3 py-1.5")
			.on_press(move || cb(&value))
			.child(Text(opt.label.clone()).font(13.0, FontWeight::Medium));

		if is_selected {
			pill = pill
				.background(Color::rgba(255, 255, 255, 255))
				.color(Color::rgba(15, 23, 42, 255));
		} else {
			pill = pill.color(Color::rgba(71, 85, 105, 255));
		}

		group = group.child(pill);
	}

	group
}

/// A single collapsible section in an [`Accordion`].
#[derive(Debug)]
pub struct AccordionItem {
	/// Stable suffix combined with the accordion's `id_prefix`.
	pub id: String,
	/// Visible trigger heading text.
	pub title: String,
	/// Panel body displayed while expanded.
	pub content: Element,
}

impl AccordionItem {
	/// Creates an accordion section.
	#[must_use]
	pub fn new(id: impl Into<String>, title: impl Into<String>, content: Element) -> Self {
		Self {
			id: id.into(),
			title: title.into(),
			content,
		}
	}
}

/// A vertically stacked list of collapsible sections with accessible
/// `aria-expanded`, `aria-controls`, and `aria-labelledby` wiring.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Accordion(
	id_prefix: impl Into<String>,
	items: Vec<AccordionItem>,
	open_index: Option<usize>,
	on_toggle: impl Fn(Option<usize>) + Send + Sync + 'static,
) -> Element {
	let prefix = id_prefix.into();
	let on_toggle: Arc<dyn Fn(Option<usize>) + Send + Sync> = Arc::new(on_toggle);
	let mut root = Column().class("w-full gap-2");

	for (index, item) in items.into_iter().enumerate() {
		let is_open = open_index == Some(index);
		let button_id = format!("{prefix}-{}-trigger", item.id);
		let panel_id = format!("{prefix}-{}-panel", item.id);
		let cb = Arc::clone(&on_toggle);
		let next_state = if is_open { None } else { Some(index) };
		let chevron = if is_open { "−" } else { "+" };

		let trigger = Pressable(item.title.clone())
			.id(button_id.clone())
			.aria_expanded(is_open)
			.aria_controls([panel_id.clone()])
			.class("flex-row items-center justify-between w-full px-4 py-3")
			.on_press(move || cb(next_state))
			.child(Text(item.title).font(14.0, FontWeight::Semibold))
			.child(Text(chevron).aria_hidden(true));

		let mut panel = View()
			.id(panel_id)
			.role(Role::Region)
			.aria_labelled_by([button_id])
			.class("px-4 pb-4");

		if is_open {
			panel = panel.child(item.content);
		} else {
			panel = panel.class("hidden").with_props(|p| p.hidden = Some(true));
		}

		let card = Column()
			.border(1.0, Color::rgba(226, 232, 240, 255))
			.corner_radius(10.0)
			.child(trigger)
			.child(panel);

		root = root.child(card);
	}

	root
}

/// An accessible floating tooltip anchored to the element with `id == anchor_id`.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Tooltip(anchor_id: impl Into<String>, text: impl Into<String>, open: bool) -> Element {
	tooltip_inner(anchor_id.into(), text.into(), open)
}

#[cfg_attr(feature = "devtools", track_caller)]
fn tooltip_inner(anchor_id: String, text: String, open: bool) -> Element {
	Popover(anchor_id, open)
		.role(Role::Tooltip)
		.placement(Placement::Above)
		.background(Color::rgba(15, 23, 42, 255))
		.color(Color::rgba(248, 250, 252, 255))
		.corner_radius(6.0)
		.class("px-2.5 py-1.5 text-xs")
		.child(Text(text))
}

/// A confirmation dialog built on [`Modal`] with `Role::AlertDialog`, linked
/// title/description semantics, cancel and confirm buttons, and dismiss
/// wiring.
#[inline]
#[expect(
	clippy::too_many_arguments,
	reason = "confirmation dialog requires explicit title, message, labels, open state, and handlers"
)]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn AlertDialog(
	id_prefix: impl Into<String>,
	title: impl Into<String>,
	message: impl Into<String>,
	confirm_label: impl Into<String>,
	cancel_label: impl Into<String>,
	open: bool,
	on_confirm: impl Fn() + Send + Sync + 'static,
	on_cancel: impl Fn() + Send + Sync + 'static,
) -> Element {
	let prefix = id_prefix.into();
	alert_dialog_inner(
		&prefix,
		title.into(),
		message.into(),
		confirm_label.into(),
		cancel_label.into(),
		open,
		Arc::new(on_confirm),
		Arc::new(on_cancel),
	)
}

#[expect(
	clippy::too_many_arguments,
	reason = "monomorphic body of AlertDialog keeps each argument explicit"
)]
#[cfg_attr(feature = "devtools", track_caller)]
fn alert_dialog_inner(
	prefix: &str,
	title: String,
	message: String,
	confirm_label: String,
	cancel_label: String,
	open: bool,
	on_confirm: Arc<dyn Fn() + Send + Sync>,
	on_cancel: Arc<dyn Fn() + Send + Sync>,
) -> Element {
	let title_id = format!("{prefix}-title");
	let desc_id = format!("{prefix}-desc");
	let dismiss_cb = Arc::clone(&on_cancel);

	Modal(open)
		.role(Role::AlertDialog)
		.aria_labelled_by([title_id.clone()])
		.aria_described_by([desc_id.clone()])
		.class("bg-black/50 p-4 items-center justify-center")
		.on_dismiss(move || dismiss_cb())
		.child(
			Column()
				.background(Color::rgba(255, 255, 255, 255))
				.corner_radius(14.0)
				.class("p-6 gap-4 max-w-md w-full")
				.child(
					Heading(2, title)
						.id(title_id)
						.font(18.0, FontWeight::Semibold),
				)
				.child(
					Text(message)
						.id(desc_id)
						.color(Color::rgba(71, 85, 105, 255)),
				)
				.child(
					Row()
						.class("justify-end gap-2")
						.child(
							Button(cancel_label)
								.class("px-4 py-2 rounded-lg border")
								.on_press(move || on_cancel()),
						)
						.child(
							Button(confirm_label)
								.class("px-4 py-2 rounded-lg")
								.background(Color::rgba(220, 38, 38, 255))
								.color(Color::rgba(255, 255, 255, 255))
								.on_press(move || on_confirm()),
						),
				),
		)
}

/// Edge a [`Sheet`] attaches to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SheetSide {
	/// Slide-over panel anchored to the start/left edge.
	Left,
	/// Slide-over panel anchored to the end/right edge.
	#[default]
	Right,
	/// Bottom sheet anchored to the bottom edge.
	Bottom,
}

/// A slide-over drawer or bottom sheet built on [`Modal`] with an accessible
/// title, close action, and arbitrary body content.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Sheet(
	id_prefix: impl Into<String>,
	title: impl Into<String>,
	side: SheetSide,
	open: bool,
	on_dismiss: impl Fn() + Send + Sync + 'static,
	content: Element,
) -> Element {
	let prefix = id_prefix.into();
	sheet_inner(
		&prefix,
		title.into(),
		side,
		open,
		Arc::new(on_dismiss),
		content,
	)
}

#[cfg_attr(feature = "devtools", track_caller)]
fn sheet_inner(
	prefix: &str,
	title: String,
	side: SheetSide,
	open: bool,
	on_dismiss: Arc<dyn Fn() + Send + Sync>,
	content: Element,
) -> Element {
	let title_id = format!("{prefix}-sheet-title");
	let close_cb = Arc::clone(&on_dismiss);

	let (backdrop_class, panel_class) = match side {
		SheetSide::Left => (
			"bg-black/40 items-start justify-start",
			"w-80 h-full p-6 gap-4",
		),
		SheetSide::Right => (
			"bg-black/40 items-end justify-start",
			"w-80 h-full p-6 gap-4",
		),
		SheetSide::Bottom => (
			"bg-black/40 items-stretch justify-end",
			"w-full p-6 gap-4 rounded-2xl",
		),
	};

	Modal(open)
		.aria_labelled_by([title_id.clone()])
		.class(backdrop_class)
		.on_dismiss(move || on_dismiss())
		.child(
			Column()
				.background(Color::rgba(255, 255, 255, 255))
				.class(panel_class)
				.child(
					Row()
						.class("items-center justify-between gap-2")
						.child(
							Heading(2, title)
								.id(title_id)
								.font(17.0, FontWeight::Semibold),
						)
						.child(
							Button(component_labels().close)
								.class("px-3 py-1 rounded border text-sm")
								.on_press(move || close_cb()),
						),
				)
				.child(content),
		)
}

/// A centered empty-state placeholder for tables, lists, and search results.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn EmptyState(
	title: impl Into<String>,
	description: impl Into<String>,
	action: Option<Element>,
) -> Element {
	empty_state_inner(title.into(), description.into(), action)
}

#[cfg_attr(feature = "devtools", track_caller)]
fn empty_state_inner(title: String, description: String, action: Option<Element>) -> Element {
	let mut box_el = Column()
		.border(1.0, Color::rgba(226, 232, 240, 255))
		.corner_radius(12.0)
		.class("p-8 gap-2 items-center justify-center text-center")
		.child(Heading(3, title).font(16.0, FontWeight::Semibold))
		.child(
			Text(description)
				.color(Color::rgba(100, 116, 139, 255))
				.font(14.0, FontWeight::Regular),
		);

	if let Some(action) = action {
		box_el = box_el.child(View().class("pt-2").child(action));
	}

	box_el
}

/// A dashboard KPI / summary metric card.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn StatCard(
	label: impl Into<String>,
	value: impl Into<String>,
	delta: Option<&str>,
) -> Element {
	stat_card_inner(label.into(), value.into(), delta)
}

#[cfg_attr(feature = "devtools", track_caller)]
fn stat_card_inner(label: String, value: String, delta: Option<&str>) -> Element {
	let mut card = Column()
		.background(Color::rgba(255, 255, 255, 255))
		.border(1.0, Color::rgba(226, 232, 240, 255))
		.corner_radius(12.0)
		.class("p-4 gap-1")
		.child(
			Text(label)
				.color(Color::rgba(100, 116, 139, 255))
				.font(12.0, FontWeight::Medium),
		)
		.child(Text(value).font(24.0, FontWeight::Bold));

	if let Some(delta) = delta {
		card = card.child(
			Text(delta.to_owned())
				.color(Color::rgba(22, 163, 74, 255))
				.font(12.0, FontWeight::Semibold),
		);
	}

	card
}
