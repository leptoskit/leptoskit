//! The declarative element tree apps build each frame.

use std::collections::BTreeMap;
use std::collections::HashSet;
use std::sync::Arc;

use leptoskit_yoga::Direction;
use leptoskit_yoga::Style;

use crate::Capitalize;
use crate::Keyboard;
use crate::SubmitLabel;
use crate::aria::Aria;
use crate::aria::Current;
use crate::aria::HasPopup;
use crate::aria::Invalid;
use crate::aria::Live;
use crate::aria::Orientation;
use crate::aria::Role;
use crate::aria::Tristate;
use crate::controls::Progress;
use crate::controls::RadioGroup;
use crate::controls::SliderState;
use crate::hash::FastHash;
use crate::props::Color;
use crate::props::EventHandler;
use crate::props::FontWeight;
use crate::props::NativeEvent;
use crate::props::NativeKind;
use crate::props::NativeProps;
use crate::props::PropValue;
use crate::props::ScrollOffset;
use crate::props::TextAlign;
use crate::reactive::Binding;
use crate::reactive::Bindings;
use crate::tailwind::ClassError;
use crate::tailwind::StyleContext;
use crate::tailwind::Tailwind;
use crate::vector::Drawing;
use crate::vector::VectorAlignment;
use crate::vector::VectorPath;
use crate::vector::VectorScaling;
use crate::vector::ViewBox;

/// A background colour: a value, or a closure that reads one from application
/// state.
///
/// [`Element::background`] takes either. A closure binds the value, so writing
/// the signal it reads rewrites the node instead of rebuilding the screen
/// around it.
pub trait IntoBackground {
	/// Paints this background onto `element`.
	fn into_background(self, element: Element) -> Element;
}

impl IntoBackground for Color {
	fn into_background(self, mut element: Element) -> Element {
		element.props.background = Some(self);
		element
	}
}

impl<F> IntoBackground for F
where
	F: Fn() -> Color + Send + Sync + 'static,
{
	#[inline]
	fn into_background(self, mut element: Element) -> Element {
		element.set_background_binding(Binding::new(self));
		element
	}
}

/// Cold interactive and reactive metadata rarely present on plain container or
/// text elements.
///
/// Boxing these together keeps `Element` compact so building, moving, and
/// diffing thousands of nodes touches far less memory.
#[derive(Clone, Default)]
struct ElementExtras {
	handlers: Vec<HandlerEntry>,
	gesture: Option<Box<crate::gesture::Gesture>>,
	bindings: Option<Box<Bindings>>,
	region: Option<crate::reactive::Region>,
}

/// One node of a declarative interface: a widget kind, its style, its props,
/// its children, and its event handlers.
///
/// Elements are cheap values that describe an interface; the
/// [`NativeSurface`](crate::NativeSurface) diffs them against the committed
/// tree and turns the difference into native mutations. This mirrors how a
/// leptos component's view is a description that the renderer reconciles.
#[derive(Clone)]
pub struct Element {
	/// The widget kind.
	pub kind: NativeKind,
	/// The layout style, lazily allocated on first mutation.
	pub style: crate::LayoutStyle,
	/// The widget properties.
	pub props: NativeProps,
	/// The children, in order.
	pub children: Vec<Element>,
	/// Where the element was created, when the `devtools` feature is on.
	#[cfg(feature = "devtools")]
	source: Option<&'static std::panic::Location<'static>>,
	/// The `#[component]` whose body created the element, when the
	/// `devtools` feature is on.
	#[cfg(feature = "devtools")]
	component: Option<&'static str>,
	/// The classes a resolved element was built from, which `DevTools`
	/// reports; empty on an element that is not resolved.
	#[cfg(feature = "devtools")]
	applied: Tailwind,
	classes: Tailwind,
	/// Event handlers, gesture recognizers, fine-grained signal bindings, and
	/// reactive regions — unset (zero allocation) on plain elements.
	extras: Option<Box<ElementExtras>>,
	/// The identity [`Element::key`] gave the element among its siblings,
	/// and whether rows that left hand their widgets to rows that arrived
	/// (see [`Element::recycle_children`]).
	pub(crate) keying: crate::keyed::Keying,
	/// The dependencies [`Element::memo`] built the element from.
	pub(crate) memo: Option<Memo>,
}

/// What [`Element::memo`] knows of an element: the hash of its call site and
/// dependencies, and whether it skipped the build because the screen already
/// shows the element built from them.
///
/// Both share one word, since every element carries the field: the flag
/// takes the hash's lowest bit, and a bit always set leaves `Option<Memo>`
/// no larger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Memo(std::num::NonZeroU64);

impl Memo {
	/// The bit every memo sets, so none is zero.
	const SET: std::num::NonZeroU64 = std::num::NonZeroU64::new(2).expect("2 is not zero");
	/// The bit that says the build was skipped.
	const SKIPPED: u64 = 1;

	pub(crate) fn new(hash: u64, skipped: bool) -> Self {
		Self(Self::SET | (hash & !Self::SKIPPED) | u64::from(skipped))
	}

	/// The hash of the call site and dependencies, the same for the element
	/// that was built and the stand-in that skipped it.
	pub(crate) fn hash(self) -> u64 {
		self.0.get() & !Self::SKIPPED
	}

	/// Whether the element stands in for the one the screen already shows.
	pub(crate) fn skipped(self) -> bool {
		self.0.get() & Self::SKIPPED != 0
	}
}

/// Describes what the element renders, leaving out where it was created: the
/// `devtools` source location would make the output change with the feature,
/// and with every edit that moves a line.
#[cfg_attr(
	feature = "devtools",
	expect(
		clippy::missing_fields_in_debug,
		reason = "the source location is left out on purpose, so the output describes only what \
		          renders"
	)
)]
impl std::fmt::Debug for Element {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let mut debug = f.debug_struct("Element");
		debug
			.field("kind", &self.kind)
			.field("style", &self.style)
			.field("props", &self.props)
			.field("children", &self.children)
			.field("classes", &self.classes)
			.field("handlers", &self.handlers());
		if let Some(gesture) = self.attached_gesture() {
			debug.field("gesture", gesture);
		}
		// Bindings and a region are absent on almost every node. Leaving them
		// out of the debug output when absent keeps the digest of an unchanged
		// node stable.
		if let Some(bindings) = self
			.extras
			.as_deref()
			.and_then(|extras| extras.bindings.as_deref())
			.filter(|b| !b.is_empty())
		{
			debug.field("bindings", bindings);
		}

		if self.has_region() {
			debug.field("region", &true);
		}

		if let Some(key) = self.keying.key() {
			debug.field("key", &key);
		}

		if self.keying.recycles() {
			debug.field("recycles", &true);
		}

		if let Some(memo) = self.memo {
			debug.field("memo", &memo.hash());
		}

		debug.finish()
	}
}

#[doc(hidden)]
#[derive(Clone)]
pub struct HandlerEntry {
	pub event: NativeEventSlot,
	pub handler: EventHandler,
}

/// Which events an element listens for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeEventSlot {
	/// [`NativeEvent::Press`].
	Press,
	/// [`NativeEvent::Change`].
	Change,
	/// [`NativeEvent::Submit`].
	Submit,
	/// [`NativeEvent::Focus`].
	Focus,
	/// [`NativeEvent::Blur`].
	Blur,
	/// [`NativeEvent::Toggle`].
	Toggle,
	/// [`NativeEvent::ValueChange`].
	ValueChange,
	/// [`NativeEvent::Scroll`].
	Scroll,
	/// [`NativeEvent::Key`].
	Key,
	/// A request to close an open overlay.
	Dismiss,
	/// [`NativeEvent::Pointer`].
	Pointer,
	/// [`NativeEvent::Hover`].
	Hover,
	/// [`NativeEvent::Wheel`].
	Wheel,
	/// [`NativeEvent::ContextMenu`].
	ContextMenu,
	/// [`NativeEvent::Layout`].
	Layout,
	/// [`NativeEvent::Gesture`].
	Gesture,
}

impl NativeEventSlot {
	/// Whether a concrete event belongs to this slot.
	pub fn matches(self, event: &NativeEvent) -> bool {
		matches!(
			(self, event),
			(Self::Press, NativeEvent::Press)
				| (Self::Change, NativeEvent::Change { .. })
				| (Self::Submit, NativeEvent::Submit { .. })
				| (Self::Focus, NativeEvent::Focus)
				| (Self::Blur, NativeEvent::Blur)
				| (Self::Scroll, NativeEvent::Scroll { .. })
				| (Self::Toggle, NativeEvent::Toggle { .. })
				| (Self::ValueChange, NativeEvent::ValueChange { .. })
				| (Self::Key, NativeEvent::Key(_))
				| (Self::Dismiss, NativeEvent::Dismiss)
				| (Self::Pointer, NativeEvent::Pointer(_))
				| (Self::Hover, NativeEvent::Hover { .. })
				| (Self::Wheel, NativeEvent::Wheel(_))
				| (Self::ContextMenu, NativeEvent::ContextMenu { .. })
				| (Self::Layout, NativeEvent::Layout(_))
				| (Self::Gesture, NativeEvent::Gesture(_))
		)
	}
}

/// The share of its opacity a held control without `active:` utilities
/// keeps. Strong enough to read through a quick tap, light enough not to
/// flash; the web adapter emits the same factor as an `opacity()` filter.
#[doc(hidden)]
pub const DEFAULT_PRESSED_OPACITY: f32 = 0.7;

/// A memo call site, as the address of its `Location`: each call site has
/// one, at an address that stays put while the program runs, and memo hashes
/// never leave it. Hashing the file name instead took a pass over its bytes
/// on every `memo` call inside the native guest's interpreter.
#[inline]
fn memo_site(location: &'static std::panic::Location<'static>) -> usize {
	std::ptr::from_ref(location).addr()
}

/// Fails [`Element::class`], out of line so the panic's formatting stays
/// out of every call.
#[cfg(not(any(
	all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	)
)))]
#[cold]
#[inline(never)]
fn invalid_class(error: &ClassError) -> ! {
	panic!("invalid leptoskit class: {error}")
}

/// Drops an element a builder rejected, out of line.
///
/// Builders take `self` by value, so their error paths drop the whole
/// element. Inlined, that drop glue (every `Vec`, `String` and callback an
/// element owns) lands in each builder's body, which the native guest's
/// interpreter charges on every call even though the error never happens.
#[cold]
#[inline(never)]
fn discard<E>(element: Element, error: E) -> E {
	drop(element);
	error
}

/// Whether [`Element::check`] has rules for `kind` beyond those for any
/// element.
fn has_own_rules(kind: NativeKind) -> bool {
	matches!(
		kind,
		NativeKind::Pressable
			| NativeKind::Rive
			| NativeKind::Scene3d
			| NativeKind::Canvas
			| NativeKind::Video
			| NativeKind::Camera
			| NativeKind::Map
			| NativeKind::LivePhoto
			| NativeKind::CanvistEditor
			| NativeKind::Image
			| NativeKind::TextInput
			| NativeKind::TextArea
			| NativeKind::PasswordInput
			| NativeKind::Switch
			| NativeKind::Checkbox
			| NativeKind::Radio
			| NativeKind::Slider
			| NativeKind::LinearProgressIndicator
			| NativeKind::ActivityIndicator
			| NativeKind::Vector
			| NativeKind::HiddenInput
			| NativeKind::Select
			| NativeKind::NumberInput
			| NativeKind::FileInput
			| NativeKind::ColorPicker
			| NativeKind::RichText
	)
}

/// The element under the pointer while a tree resolves, and what the pointer
/// does to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pointed<'a> {
	/// The child indices from the element being resolved to the one pointed
	/// at. Empty names the element itself.
	pub path: &'a [usize],
	/// Whether the user holds it down, so `active:` utilities apply.
	pub pressed: bool,
	/// Whether the pointer rests over it, so `hover:` utilities apply.
	pub hovered: bool,
}

impl Pointed<'_> {
	/// What the child at `index` sees: nothing, unless the path runs
	/// through it.
	pub(crate) fn child(self, index: usize) -> Option<Self> {
		match self.path {
			[first, rest @ ..] if *first == index => Some(Self { path: rest, ..self }),
			_ => None,
		}
	}

	const fn presses_here(self) -> bool {
		self.pressed && self.path.is_empty()
	}

	const fn hovers_here(self) -> bool {
		self.hovered && self.path.is_empty()
	}
}

/// Whether a kind has a pressed state for `active:` utilities to style.
#[doc(hidden)]
#[must_use]
pub const fn is_pressable(kind: NativeKind) -> bool {
	matches!(kind, NativeKind::Button | NativeKind::Pressable)
}

/// The subset of a parent's resolved props inherited by its children.
///
/// Kept small and `Copy` (~40 bytes) so patching and streaming reconciliation
/// never clone the parent's full `NativeProps`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct InheritedProps {
	pub(crate) color: Option<Color>,
	pub(crate) font_size: Option<f32>,
	pub(crate) font_weight: Option<FontWeight>,
	pub(crate) line_height: Option<crate::props::LineHeight>,
	pub(crate) italic: Option<bool>,
	pub(crate) font_family: Option<crate::FontFamily>,
	pub(crate) text_align: Option<TextAlign>,
	pub(crate) direction: Option<Direction>,
	pub(crate) disabled: bool,
	pub(crate) aria_hidden: bool,
	pub(crate) hidden: bool,
}

impl InheritedProps {
	#[inline]
	pub(crate) fn from_props(props: &NativeProps) -> Self {
		Self {
			color: props.color,
			font_size: props.font_size,
			font_weight: props.font_weight,
			line_height: props.line_height,
			italic: props.italic,
			font_family: props.font_family,
			text_align: props.text_align,
			direction: props.direction,
			disabled: props.enabled == Some(false),
			aria_hidden: props.aria().hidden == Some(true),
			hidden: props.hidden == Some(true),
		}
	}
}

/// The padding and borders around the text of a label, a text field or a
/// `Select`, or `None` for one without any and for every other kind.
///
/// Containers have no use for it: layout already places their children inside
/// their padding. A button centers its title in its whole box.
fn content_insets(kind: NativeKind, style: &Style) -> Option<leptoskit_yoga::Rect<f32>> {
	if !matches!(
		kind,
		NativeKind::Text
			| NativeKind::TextRun
			| NativeKind::RichText
			| NativeKind::TextInput
			| NativeKind::PasswordInput
			| NativeKind::NumberInput
			| NativeKind::TextArea
			| NativeKind::Select
	) {
		return None;
	}

	let edge = |padding: leptoskit_yoga::Dimension, border: f32| {
		let padding = match padding {
			leptoskit_yoga::Dimension::Points(points) => points.max(0.0),
			leptoskit_yoga::Dimension::Auto | leptoskit_yoga::Dimension::Percent(_) => 0.0,
		};

		padding + border.max(0.0)
	};
	let insets = leptoskit_yoga::Rect {
		top: edge(style.padding.top, style.border.top),
		right: edge(style.padding.right, style.border.right),
		bottom: edge(style.padding.bottom, style.border.bottom),
		left: edge(style.padding.left, style.border.left),
	};

	(insets.top > 0.0 || insets.right > 0.0 || insets.bottom > 0.0 || insets.left > 0.0)
		.then_some(insets)
}

/// The resolved fields of a single element without cloning its children,
/// handlers, bindings, or region metadata.
pub(crate) struct ResolvedOwn {
	pub(crate) kind: NativeKind,
	pub(crate) style: Style,
	pub(crate) props: NativeProps,
}

/// The most text one render copies into names, descriptions, and
/// announcements.
///
/// An element's text is copied for each one that refers to it, so an app with
/// long texts and many references could ask for any amount of memory. What
/// assistive technology reads out is far shorter than this, so the rest is
/// left out.
const MAX_ACCESSIBLE_TEXT: usize = 16 * 1024 * 1024;

/// The text of the elements that others are named or described by.
struct AccessibleNames {
	by_id: BTreeMap<String, String>,
	/// How much of [`MAX_ACCESSIBLE_TEXT`] is left.
	remaining: usize,
}

impl Default for AccessibleNames {
	fn default() -> Self {
		Self {
			by_id: BTreeMap::new(),
			remaining: MAX_ACCESSIBLE_TEXT,
		}
	}
}

impl AccessibleNames {
	/// As much of `text` as there is room for.
	fn keep(&mut self, text: impl FnOnce() -> String) -> String {
		if self.remaining == 0 {
			return String::new();
		}

		let mut text = text();
		text.truncate(text.floor_char_boundary(self.remaining));
		self.remaining -= text.len();
		text
	}

	/// The names of `ids` in order, or `None` when none of them has one.
	fn joined(&mut self, ids: &[String]) -> Option<String> {
		let mut joined = String::new();

		for name in ids.iter().filter_map(|id| self.by_id.get(id)) {
			if name.is_empty() {
				continue;
			}

			if self.remaining == 0 {
				break;
			}

			if !joined.is_empty() {
				joined.push(' ');
			}

			let name = &name[..name.floor_char_boundary(self.remaining)];
			joined.push_str(name);
			self.remaining -= name.len();
		}

		(!joined.is_empty()).then_some(joined)
	}
}

impl Element {
	/// Checks structural control and accessibility contracts before any
	/// backend mutations occur.
	///
	/// Radio names are scoped to this complete tree. At most one option may be
	/// checked in each group; the application owns that selection. Ids are
	/// unique within the tree, ARIA relationships reference ids that exist,
	/// and pressables and text inputs carry an accessible name.
	pub fn validate(&self) -> Result<(), crate::controls::ControlTreeError> {
		self.validate_under(None, true)
	}

	/// Validates this subtree where it sits inside a larger tree, below its
	/// nearest `Button` or `Pressable` ancestor. Only sound for a subtree
	/// that passes [`Self::is_self_contained`], since ids and radio groups
	/// are scoped to the complete tree.
	pub fn validate_within(
		&self,
		button_ancestor: Option<NativeKind>,
	) -> Result<(), crate::controls::ControlTreeError> {
		self.validate_under(button_ancestor, false)
	}

	/// Whether nothing in this subtree depends on the rest of the tree for
	/// validation or resolution: no ids, id references, radio options, or
	/// live regions.
	pub fn is_self_contained(&self) -> bool {
		// Most patches are one node: the stack holds its children only, so a
		// node without any allocates nothing.
		let mut pending = Vec::new();
		let mut next = Some(self);

		while let Some(element) = next {
			if element.declares_relationships()
				|| element
					.props
					.aria
					.as_deref()
					.is_some_and(|aria| !aria.controls.is_empty())
			{
				return false;
			}

			pending.extend(&element.children);
			next = pending.pop();
		}

		true
	}

	fn validate_under(
		&self,
		button_ancestor: Option<NativeKind>,
		collect_ids: bool,
	) -> Result<(), crate::controls::ControlTreeError> {
		// The stack holds children only, so checking one node allocates
		// nothing.
		let mut pending = Vec::new();
		let mut next = (!self.is_kept()).then_some((self, button_ancestor));
		let mut ids: HashSet<&str, FastHash> = HashSet::default();
		let mut id_refs: Vec<(&'static str, &str)> = Vec::new();
		let mut selected_groups: HashSet<&str, FastHash> = HashSet::default();

		while let Some((element, button_ancestor)) = next.take().or_else(|| pending.pop()) {
			if collect_ids
				&& let Some(id) = element.props.id.as_deref()
				&& !ids.insert(id)
			{
				return Err(crate::controls::ControlTreeError::DuplicateId { id: id.to_owned() });
			}

			element.check(button_ancestor, &mut id_refs, &mut selected_groups)?;

			let button_ancestor =
				if matches!(element.kind, NativeKind::Button | NativeKind::Pressable) {
					Some(element.kind)
				} else {
					button_ancestor
				};

			// A stand-in's element was checked when it was built, and a
			// scrolled list's children are nearly all stand-ins.
			pending.extend(
				element
					.children
					.iter()
					.filter(|child| !child.is_kept())
					.map(|child| (child, button_ancestor)),
			);
		}

		for (attribute, id) in id_refs {
			if !ids.contains(id) {
				return Err(crate::controls::ControlTreeError::UnknownIdReference {
					attribute,
					id: id.to_owned(),
				});
			}
		}

		Ok(())
	}

	/// The control and accessibility checks for one element.
	///
	/// Every element of every frame passes through here, so the rules for
	/// particular kinds and media props sit behind one test: a plain `View`
	/// or `Text` meets only the rules that apply to any element.
	fn check<'a>(
		&'a self,
		button_ancestor: Option<NativeKind>,
		id_refs: &mut Vec<(&'static str, &'a str)>,
		selected_groups: &mut HashSet<&'a str, FastHash>,
	) -> Result<(), crate::controls::ControlTreeError> {
		use crate::controls::ControlTreeError;

		#[cfg(not(any(feature = "rive", feature = "rive-web")))]
		if self.kind == NativeKind::Rive {
			return Err(ControlTreeError::RiveNotEnabled);
		}

		if let Some(container) = button_ancestor
			&& self.interrupts_button(container)
		{
			return Err(ControlTreeError::InteractiveDescendant {
				container,
				descendant: self.kind,
			});
		}

		// Most elements set no rarely set prop, and one check covers them.
		let rare = self.props.rare.get_if_set();

		if has_own_rules(self.kind) || rare.is_some_and(|_| self.props.has_media()) {
			self.check_kind()?;
		}

		if rare
			.and_then(|rare| rare.scroll_offset)
			.is_some_and(|offset| !offset.is_finite())
		{
			return Err(ControlTreeError::InvalidScrollOffset);
		}

		if self.props.aria.is_some() || rare.is_some_and(|rare| rare.overlay.is_some()) {
			self.validate_aria(id_refs)?;
		}

		if self.kind == NativeKind::Radio {
			let group = self
				.props
				.radio_group
				.as_ref()
				.ok_or(ControlTreeError::MissingRadioGroup)?;

			if self.props.checked == Some(true) && !selected_groups.insert(group.name()) {
				return Err(ControlTreeError::MultipleSelectedRadio {
					group: group.name().to_owned(),
				});
			}
		}

		Ok(())
	}

	/// Whether this element may not sit inside a `container` button: it is
	/// interactive or scrolls itself.
	#[inline(never)]
	fn interrupts_button(&self, container: NativeKind) -> bool {
		(matches!(
			self.kind,
			NativeKind::Button
				| NativeKind::Pressable
				| NativeKind::ScrollView
				| NativeKind::TextInput
				| NativeKind::TextArea
				| NativeKind::PasswordInput
				| NativeKind::CanvistEditor
				| NativeKind::Switch
				| NativeKind::Checkbox
				| NativeKind::Radio
				| NativeKind::Slider
				| NativeKind::Form
				| NativeKind::Select
				| NativeKind::NumberInput
				| NativeKind::FileInput
				| NativeKind::ColorPicker
		) || self.style.overflow == leptoskit_yoga::Overflow::Scroll
			|| self.classes.may_scroll()
			|| (container == NativeKind::Pressable
				&& (!self.handlers().is_empty() || matches!(self.kind, NativeKind::Custom(_)))))
	}

	/// The rules for kinds with rules of their own, and for media props on
	/// any kind.
	#[inline(never)]
	fn check_kind(&self) -> Result<(), crate::controls::ControlTreeError> {
		use crate::controls::ControlTreeError;

		if self.kind == NativeKind::Pressable && !self.props.names_itself() {
			return Err(ControlTreeError::MissingPressableLabel);
		}

		if self.kind != NativeKind::Rive && self.props.rive.is_some() {
			return Err(ControlTreeError::InvalidRive);
		}

		if (self.kind == NativeKind::Scene3d) != self.props.scene3d.is_some()
			|| (self.kind == NativeKind::Scene3d
				&& self
					.props
					.accessibility_label
					.as_deref()
					.is_none_or(|label| label.trim().is_empty())
				&& self.props.aria().hidden != Some(true))
		{
			return Err(ControlTreeError::InvalidScene3d);
		}

		if (self.kind == NativeKind::Canvas) != self.props.canvas.is_some()
			|| (self.kind == NativeKind::Canvas
				&& self
					.props
					.accessibility_label
					.as_deref()
					.is_none_or(|label| label.trim().is_empty())
				&& self.props.aria().hidden != Some(true))
		{
			return Err(ControlTreeError::InvalidCanvas);
		}

		if (self.kind == NativeKind::Video) != self.props.video.is_some()
			|| (self.kind == NativeKind::Video
				&& self
					.props
					.accessibility_label
					.as_deref()
					.is_none_or(|label| label.trim().is_empty())
				&& self.props.aria().hidden != Some(true))
		{
			return Err(ControlTreeError::InvalidVideo);
		}

		if (self.kind == NativeKind::Camera) != self.props.camera.is_some()
			|| (self.kind == NativeKind::Camera
				&& self
					.props
					.accessibility_label
					.as_deref()
					.is_none_or(|label| label.trim().is_empty())
				&& self.props.aria().hidden != Some(true))
		{
			return Err(ControlTreeError::InvalidCamera);
		}

		if (self.kind == NativeKind::Map) != self.props.map.is_some()
			|| (self.kind == NativeKind::Map
				&& self
					.props
					.accessibility_label
					.as_deref()
					.is_none_or(|label| label.trim().is_empty())
				&& self.props.aria().hidden != Some(true))
		{
			return Err(ControlTreeError::InvalidMap);
		}

		if (self.kind == NativeKind::LivePhoto) != self.props.live_photo.is_some()
			|| (self.kind == NativeKind::LivePhoto
				&& self
					.props
					.accessibility_label
					.as_deref()
					.is_none_or(|label| label.trim().is_empty())
				&& self.props.aria().hidden != Some(true))
		{
			return Err(ControlTreeError::InvalidLivePhoto);
		}

		if (self.kind == NativeKind::CanvistEditor) != self.props.canvist_editor.is_some() {
			return Err(ControlTreeError::InvalidCanvistEditor);
		}

		if self.kind == NativeKind::Rive
			&& (self.props.rive.is_none()
				|| self.props.source.is_some()
				|| (self
					.props
					.accessibility_label
					.as_deref()
					.is_none_or(|label| label.trim().is_empty())
					&& self.props.aria().hidden != Some(true)))
		{
			return Err(ControlTreeError::InvalidRive);
		}

		if matches!(
			self.kind,
			NativeKind::Image
				| NativeKind::Rive
				| NativeKind::Scene3d
				| NativeKind::Canvas
				| NativeKind::Video
				| NativeKind::Camera
				| NativeKind::Map
				| NativeKind::LivePhoto
				| NativeKind::TextInput
				| NativeKind::TextArea
				| NativeKind::PasswordInput
				| NativeKind::CanvistEditor
				| NativeKind::Switch
				| NativeKind::Checkbox
				| NativeKind::Radio
				| NativeKind::Slider
				| NativeKind::LinearProgressIndicator
				| NativeKind::ActivityIndicator
				| NativeKind::Vector
				| NativeKind::HiddenInput
				| NativeKind::Select
				| NativeKind::NumberInput
				| NativeKind::FileInput
				| NativeKind::ColorPicker
				| NativeKind::RichText
		) && !self.children.is_empty()
		{
			return Err(ControlTreeError::Children { kind: self.kind });
		}

		if matches!(
			self.kind,
			NativeKind::TextInput
				| NativeKind::TextArea
				| NativeKind::PasswordInput
				| NativeKind::CanvistEditor
				| NativeKind::Select
				| NativeKind::NumberInput
				| NativeKind::FileInput
				| NativeKind::ColorPicker
		) && !self.props.names_itself()
			&& self
				.props
				.placeholder
				.as_deref()
				.is_none_or(|placeholder| placeholder.trim().is_empty())
		{
			return Err(ControlTreeError::MissingInputLabel { kind: self.kind });
		}

		if matches!(self.kind, NativeKind::TextInput | NativeKind::PasswordInput)
			&& self
				.props
				.aria
				.as_deref()
				.is_some_and(|a| a.multiline == Some(true))
		{
			return Err(ControlTreeError::MultilineTextInput { kind: self.kind });
		}

		Ok(())
	}

	/// Checks one element's ARIA properties against the spec rules that do not
	/// depend on the platform.
	fn validate_aria<'a>(
		&'a self,
		id_refs: &mut Vec<(&'static str, &'a str)>,
	) -> Result<(), crate::controls::ControlTreeError> {
		use crate::controls::ControlTreeError;

		if let Some(overlay) = &self.props.overlay {
			if let Some(id) = overlay.anchor.as_deref() {
				id_refs.push(("the popover's anchor", id));
			}

			if let Some(id) = overlay.initial_focus.as_deref() {
				id_refs.push(("initial_focus", id));
			}
		}

		let Some(aria) = self.props.aria.as_deref() else {
			return Ok(());
		};

		if aria.role.is_some_and(Role::is_presentational) && self.props.names_itself() {
			return Err(ControlTreeError::LabelOnPresentation);
		}

		if aria.level == Some(0) {
			return Err(ControlTreeError::InvalidAriaLevel);
		}

		for (attribute, references) in [
			("aria-labelledby", &aria.labelled_by),
			("aria-describedby", &aria.described_by),
			("aria-controls", &aria.controls),
		] {
			for id in references {
				id_refs.push((attribute, id.as_str()));
			}
		}

		if let Some(name) = aria
			.extra
			.keys()
			.find(|name| !crate::aria::accepts_attribute(name))
		{
			return Err(ControlTreeError::InvalidAriaAttribute { name: name.clone() });
		}

		Ok(())
	}

	/// Creates an element of the given kind with default style and props.
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn new(kind: NativeKind) -> Self {
		Self {
			kind,
			style: crate::LayoutStyle::DEFAULT,
			props: NativeProps::default(),
			children: Vec::new(),
			#[cfg(feature = "devtools")]
			source: Some(std::panic::Location::caller()),
			#[cfg(feature = "devtools")]
			component: crate::devtools::current_component(),
			#[cfg(feature = "devtools")]
			applied: Tailwind::default(),
			classes: Tailwind::default(),
			extras: None,
			keying: crate::keyed::Keying::default(),
			memo: None,
		}
	}

	/// Where the element was created, when the `devtools` feature is on.
	#[cfg(feature = "devtools")]
	#[must_use]
	pub fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
		self.source
	}

	/// The `#[component]` whose body created the element, when the
	/// `devtools` feature is on.
	#[cfg(feature = "devtools")]
	#[must_use]
	pub fn component_name(&self) -> Option<&'static str> {
		self.component
	}

	/// The classes a resolved element was built from, when the `devtools`
	/// feature is on. Resolving applies an element's classes and clears them;
	/// these keep what was applied.
	#[cfg(feature = "devtools")]
	#[must_use]
	pub fn applied_classes(&self) -> &Tailwind {
		&self.applied
	}

	/// A `View` element.
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn view() -> Self {
		Self::new(NativeKind::View)
	}

	/// A `Text` element whose content follows application state.
	///
	/// The closure reads a [signal](crate::reactive::RwSignal), so a renderer
	/// that supports bindings keeps this node and rewrites only its text when
	/// the signal changes: a hundred changed labels cost a hundred nodes
	/// rather than a rebuilt tree. A renderer that does not support bindings
	/// still shows the text read when the element was built.
	///
	/// Writing the signal — from an event, a timer, or a plugin reply —
	/// rewrites this node. Neither the guest nor the web renderer rebuilds
	/// the screen to do it.
	/// See [`guest::flush`](crate::guest::flush).
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	#[must_use]
	pub fn text_from(read: impl Fn() -> String + Send + Sync + 'static) -> Self {
		Self::new_text_from(Binding::new(read))
	}

	#[inline(never)]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn new_text_from(reactive: Binding<String>) -> Self {
		let mut element = Self::new(NativeKind::Text);
		element.set_text_binding(reactive);
		element
	}

	/// A background colour that follows application state.
	///
	/// The same rule as [`text_from`](Self::text_from): the renderer keeps the
	/// node and rewrites its colour when the bound signal changes, instead of
	/// rebuilding the tree around it.
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	#[must_use]
	pub fn background_from(read: impl Fn() -> Color + Send + Sync + 'static) -> Self {
		Self::new_background_from(Binding::new(read))
	}

	#[inline(never)]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn new_background_from(reactive: Binding<Color>) -> Self {
		let mut element = Self::new(NativeKind::View);
		element.set_background_binding(reactive);
		element
	}

	/// Binds this element's text content to a reactive closure so only this
	/// node updates when its signals change.
	#[inline]
	#[must_use]
	pub fn bind_text(mut self, read: impl Fn() -> String + Send + Sync + 'static) -> Self {
		self.set_text_binding(Binding::new(read));
		self
	}

	#[inline(never)]
	fn set_text_binding(&mut self, reactive: Binding<String>) {
		self.props.text = Some(crate::reactive::read_binding(&reactive));
		self.extras_mut().bindings.get_or_insert_default().text = Some(reactive);
	}

	/// Binds this element's background colour to a reactive closure.
	#[inline]
	#[must_use]
	pub fn bind_background(mut self, read: impl Fn() -> Color + Send + Sync + 'static) -> Self {
		self.set_background_binding(Binding::new(read));
		self
	}

	#[inline(never)]
	fn set_background_binding(&mut self, reactive: Binding<Color>) {
		self.props.background = Some(crate::reactive::read_binding(&reactive));
		self.extras_mut()
			.bindings
			.get_or_insert_default()
			.background = Some(reactive);
	}

	/// Binds this element's foreground/text colour to a reactive closure.
	#[inline]
	#[must_use]
	pub fn bind_color(mut self, read: impl Fn() -> Color + Send + Sync + 'static) -> Self {
		self.set_color_binding(Binding::new(read));
		self
	}

	#[inline(never)]
	fn set_color_binding(&mut self, reactive: Binding<Color>) {
		self.props.color = Some(crate::reactive::read_binding(&reactive));
		self.extras_mut().bindings.get_or_insert_default().color = Some(reactive);
	}

	/// Binds this element's opacity (`0.0..=1.0`) to a reactive closure.
	#[inline]
	#[must_use]
	pub fn bind_opacity(mut self, read: impl Fn() -> f32 + Send + Sync + 'static) -> Self {
		self.set_opacity_binding(Binding::new(read));
		self
	}

	#[inline(never)]
	fn set_opacity_binding(&mut self, reactive: Binding<f32>) {
		self.props.rare.get_mut().opacity = Some(crate::reactive::read_binding(&reactive));
		self.extras_mut().bindings.get_or_insert_default().opacity = Some(reactive);
	}

	/// Binds this control's string value to a reactive closure.
	#[inline]
	#[must_use]
	pub fn bind_value(mut self, read: impl Fn() -> String + Send + Sync + 'static) -> Self {
		self.set_value_binding(Binding::new(read));
		self
	}

	#[inline(never)]
	fn set_value_binding(&mut self, reactive: Binding<String>) {
		self.props.rare.get_mut().value = Some(crate::reactive::read_binding(&reactive));
		self.extras_mut().bindings.get_or_insert_default().value = Some(reactive);
	}

	/// Binds this control's checked state to a reactive closure.
	#[inline]
	#[must_use]
	pub fn bind_checked(mut self, read: impl Fn() -> bool + Send + Sync + 'static) -> Self {
		self.set_checked_binding(Binding::new(read));
		self
	}

	#[inline(never)]
	fn set_checked_binding(&mut self, reactive: Binding<bool>) {
		self.props.rare.get_mut().checked = Some(crate::reactive::read_binding(&reactive));
		self.extras_mut().bindings.get_or_insert_default().checked = Some(reactive);
	}

	/// Binds this element's enabled state to a reactive closure.
	#[inline]
	#[must_use]
	pub fn bind_enabled(mut self, read: impl Fn() -> bool + Send + Sync + 'static) -> Self {
		self.set_enabled_binding(Binding::new(read));
		self
	}

	#[inline(never)]
	fn set_enabled_binding(&mut self, reactive: Binding<bool>) {
		self.props.enabled = Some(crate::reactive::read_binding(&reactive));
		self.extras_mut().bindings.get_or_insert_default().enabled = Some(reactive);
	}

	/// Binds this element's hidden state to a reactive closure.
	#[inline]
	#[must_use]
	pub fn bind_hidden(mut self, read: impl Fn() -> bool + Send + Sync + 'static) -> Self {
		self.set_hidden_binding(Binding::new(read));
		self
	}

	#[inline(never)]
	fn set_hidden_binding(&mut self, reactive: Binding<bool>) {
		self.props.aria_mut().hidden = Some(crate::reactive::read_binding(&reactive));
		self.extras_mut().bindings.get_or_insert_default().hidden = Some(reactive);
	}

	/// The values this node reads from application state.
	pub fn bindings(&self) -> &Bindings {
		self.extras
			.as_deref()
			.and_then(|extras| extras.bindings.as_deref())
			.unwrap_or(&Bindings::EMPTY)
	}

	/// A `Text` element with the given content.
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn text(content: impl Into<String>) -> Self {
		Self::new_text(content.into())
	}

	#[inline(never)]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn new_text(content: String) -> Self {
		let mut element = Self::new(NativeKind::Text);
		element.props.text = Some(content);
		element
	}

	/// An `Image` element with the given source.
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn image(source: impl Into<String>) -> Self {
		Self::new_image(source.into())
	}

	#[inline(never)]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn new_image(source: String) -> Self {
		let mut element = Self::new(NativeKind::Image);
		element.props.source = Some(source);
		element
	}

	/// A `Vector` element drawing paths in `view_box` coordinates, scaled to
	/// fit its frame. Add paths with [`Self::path`].
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn vector(view_box: ViewBox) -> Self {
		let mut element = Self::new(NativeKind::Vector);
		element.props.drawing = Some(Drawing::new(view_box));
		element
	}

	/// A Rive scene owned and animated by the native host. Give it an explicit
	/// size and an accessible label, or mark it decorative with `aria_hidden`.
	/// Playback is initially paused; use `running(true)` to request animation.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn rive(playback: leptoskit_rive::Playback) -> Self {
		let mut element = Self::new(NativeKind::Rive);
		element.props.rive = Some(Box::new(playback));
		element
	}

	/// A 3D scene the host owns and draws on the GPU, by its id. Give it an
	/// explicit size and an accessible label, or mark it decorative with
	/// `aria_hidden`. The guest changes the scene with ops (see
	/// `leptoskit_3d::client::Scene`), never by re-rendering this element.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn scene3d(scene: leptoskit_3d::SceneId) -> Self {
		let mut element = Self::new(NativeKind::Scene3d);
		element.props.scene3d = Some(scene.0);
		element
	}

	/// Sets the scene a `Scene3d` view tag shows.
	#[must_use]
	pub fn scene(mut self, scene: leptoskit_3d::SceneId) -> Self {
		self.props.scene3d = Some(scene.0);
		self
	}

	/// A 2D GPU canvas the host owns and draws with `leptoskit_canvas`, by its
	/// id. Give it an explicit size and an accessible label, or mark it
	/// decorative with `aria_hidden`. The guest updates the canvas with `LK2D`
	/// ops, never by re-rendering this element.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn canvas(canvas: leptoskit_canvas::CanvasId) -> Self {
		let mut element = Self::new(NativeKind::Canvas);
		element.props.canvas = Some(canvas.0);
		element
	}

	/// Sets the canvas id a `Canvas` view tag shows.
	#[must_use]
	pub fn canvas_id(mut self, canvas: leptoskit_canvas::CanvasId) -> Self {
		self.props.canvas = Some(canvas.0);
		self
	}

	/// A video surface the host owns, by player id. Give it an explicit size
	/// and an accessible label, or mark it decorative with `aria_hidden`. The
	/// guest changes the player through the `video` plugin, never by
	/// re-rendering this element.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn video(player: u32) -> Self {
		let mut element = Self::new(NativeKind::Video);
		element.props.video = Some(player);
		element
	}

	/// Sets the player a `Video` view tag shows.
	#[must_use]
	pub fn player(mut self, player: u32) -> Self {
		self.props.video = Some(player);
		self
	}

	/// A camera preview the host owns, by session id. Give it an explicit size
	/// and an accessible label, or mark it decorative with `aria_hidden`. The
	/// guest changes the session through the `camera` plugin, never by
	/// re-rendering this element.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn camera(session: u32) -> Self {
		let mut element = Self::new(NativeKind::Camera);
		element.props.camera = Some(session);
		element
	}

	/// Sets the session a `Camera` view tag shows.
	#[must_use]
	pub fn session(mut self, session: u32) -> Self {
		self.props.camera = Some(session);
		self
	}

	/// A map surface the host owns, by session id. Give it an explicit size
	/// and an accessible label, or mark it decorative with `aria_hidden`. The
	/// guest changes the session through the `maps` plugin, never by
	/// re-rendering this element.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn map(session: u32) -> Self {
		let mut element = Self::new(NativeKind::Map);
		element.props.map = Some(session);
		element
	}

	/// Sets the session a `Map` view tag shows.
	#[must_use]
	pub fn map_session(mut self, session: u32) -> Self {
		self.props.map = Some(session);
		self
	}

	/// A Live Photo surface the host owns, by session id. Give it an explicit
	/// size and an accessible label, or mark it decorative with `aria_hidden`.
	/// The guest changes the session through the `live-photo` plugin, never by
	/// re-rendering this element.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn live_photo(session: u32) -> Self {
		let mut element = Self::new(NativeKind::LivePhoto);
		element.props.live_photo = Some(session);
		element
	}

	/// Sets the session a `LivePhoto` view tag shows.
	#[must_use]
	pub fn live_photo_session(mut self, session: u32) -> Self {
		self.props.live_photo = Some(session);
		self
	}

	/// A canvist text editor the app owns, by its id: where the editor shows.
	/// The document, its changes and its selection stay with the editor's
	/// state handle and never pass through this element. Give it an accessible
	/// label, a labelling reference, or a placeholder, as for any text field.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn canvist_editor(editor: u32) -> Self {
		let mut element = Self::new(NativeKind::CanvistEditor);
		element.props.canvist_editor = Some(editor);
		element
	}

	/// Sets the editor a `CanvistEditor` view tag shows.
	#[must_use]
	pub fn editor(mut self, editor: u32) -> Self {
		self.props.canvist_editor = Some(editor);
		self
	}

	/// Sets the content of a `Rive` view tag. Parsed players are retained when
	/// the asset, artboard, and scene are unchanged.
	#[must_use]
	pub fn rive_playback(mut self, playback: leptoskit_rive::Playback) -> Self {
		self.props.rive = Some(Box::new(playback));
		self
	}

	/// A `ScrollView` element; its children scroll when they overflow it.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn scroll_view() -> Self {
		Self::new(NativeKind::ScrollView)
	}

	/// A `TextInput` element.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn text_input() -> Self {
		Self::new(NativeKind::TextInput)
	}

	/// A `TextArea` element: a multi-line text field.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn text_area() -> Self {
		Self::new(NativeKind::TextArea)
	}

	/// A `Modal` element: content above the screen that blocks it while
	/// `open`.
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn modal(open: bool) -> Self {
		let mut element = Self::new(NativeKind::Modal);
		// A modal fills the screen, and what it holds sits in the middle.
		element.style.align_items = leptoskit_yoga::Align::Center;
		element.style.justify_content = leptoskit_yoga::JustifyContent::Center;
		element.props.overlay = Some(crate::Overlay {
			open,
			..crate::Overlay::default()
		});
		element
	}

	/// A `Popover` element: content above the screen while `open`, hanging
	/// from the element whose `id` is `anchor`.
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn popover(anchor: impl Into<String>, open: bool) -> Self {
		Self::new_popover(anchor.into(), open)
	}

	#[inline(never)]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn new_popover(anchor: String, open: bool) -> Self {
		let mut element = Self::new(NativeKind::Popover);
		element.props.overlay = Some(crate::Overlay {
			open,
			anchor: Some(anchor),
			..crate::Overlay::default()
		});
		element
	}

	/// A `Button` element with the given label.
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn button(label: impl Into<String>) -> Self {
		Self::new_button(label.into())
	}

	#[inline(never)]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn new_button(label: String) -> Self {
		let mut element = Self::new(NativeKind::Button);
		element.style.justify_content = leptoskit_yoga::JustifyContent::Center;
		element.props.text = Some(label);
		element
	}

	/// A `Form` element: a container that groups named controls and coordinates
	/// submission (`<form>` on web, submit-coordinating container on native).
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn form() -> Self {
		Self::new(NativeKind::Form)
	}

	/// A `HiddenInput` element: a non-visual named form field (`<input type="hidden">`).
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn hidden_input(name: impl Into<String>, value: impl Into<String>) -> Self {
		Self::new_hidden_input(name.into(), value.into())
	}

	#[inline(never)]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn new_hidden_input(name: String, value: String) -> Self {
		let mut element = Self::new(NativeKind::HiddenInput);
		element.style.display = leptoskit_yoga::Display::None;
		element.props.hidden = Some(true);
		element.props.value = Some(value);
		element.set_extra_nonempty_str(NativeProps::NAME, name);
		element
	}

	/// A `RichText` element: renders a sanitized HTML fragment on web and an
	/// entity-decoded plain-text fallback on native platforms and terminals.
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	pub fn rich_text(html: impl Into<String>) -> Self {
		let html = html.into();
		Self::new_rich_text(&html)
	}

	#[inline(never)]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn new_rich_text(html: &str) -> Self {
		let sanitized = crate::rich_text::sanitize_html(html);
		let fallback = crate::rich_text::plain_text_fallback(&sanitized);
		let mut element = Self::new(NativeKind::RichText);
		element.props.text = Some(fallback);
		element
			.props
			.extra
			.insert(NativeProps::RICH_HTML.to_owned(), PropValue::Str(sanitized));
		element
	}

	/// Appends built-in Tailwind utilities to this component.
	///
	/// Classes override the typed layout and visual properties, regardless of
	/// builder call order. Responsive rules are retained until rendering, so
	/// viewport changes do not require rebuilding the screen. `active:` rules
	/// style a `Button` or `Pressable` while it is held down; other kinds have
	/// no pressed state to style.
	///
	/// # Panics
	///
	/// Panics with a diagnostic for an invalid or unsupported class. Use
	/// [`Self::try_class`] when classes come from dynamic input.
	#[inline]
	#[must_use]
	pub fn class(mut self, classes: impl AsRef<str>) -> Self {
		self.add_class(classes.as_ref());
		self
	}

	#[cfg(not(any(
		all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
		all(
			target_arch = "wasm32",
			any(feature = "static-tailwind", leptoskit_static_tailwind),
			not(feature = "guest")
		)
	)))]
	#[inline(never)]
	fn add_class(&mut self, classes: &str) {
		match self.parse_classes(classes) {
			Ok(parsed) => self.classes = parsed,
			Err(error) => invalid_class(&error),
		}
	}

	#[cfg(any(
		all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
		all(
			target_arch = "wasm32",
			any(feature = "static-tailwind", leptoskit_static_tailwind),
			not(feature = "guest")
		)
	))]
	#[inline(never)]
	fn add_class(&mut self, classes: &str) {
		#[cfg(all(target_arch = "wasm32", feature = "guest", not(debug_assertions)))]
		let build = Tailwind::from_guest_raw;
		#[cfg(not(all(target_arch = "wasm32", feature = "guest", not(debug_assertions))))]
		let build = Tailwind::from_static_raw;

		let existing = self.classes.classes();
		let next = if existing.is_empty() {
			build(classes)
		} else if classes.is_empty() {
			return;
		} else {
			let mut combined = String::with_capacity(existing.len() + 1 + classes.len());
			combined.push_str(existing);
			combined.push(' ');
			combined.push_str(classes);
			build(&combined)
		};
		self.classes = next;
	}

	/// Appends utilities, returning a diagnostic before any rendering occurs.
	#[inline]
	pub fn try_class(mut self, classes: impl AsRef<str>) -> Result<Self, ClassError> {
		match self.try_add_class_str(classes.as_ref()) {
			Ok(()) => Ok(self),
			Err(error) => Err(discard(self, error)),
		}
	}

	/// Appends utilities in place, as [`Self::try_class`] does, to an element
	/// that is already where it will stay. Elements are large: a host that
	/// builds them from another tree saves moving each one through the
	/// builder and a `Result`.
	///
	/// # Errors
	///
	/// Returns why a class is invalid, leaving the element's classes as they
	/// were.
	#[inline]
	pub fn try_add_class(&mut self, classes: impl AsRef<str>) -> Result<(), ClassError> {
		self.try_add_class_str(classes.as_ref())
	}

	#[inline(never)]
	fn try_add_class_str(&mut self, classes: &str) -> Result<(), ClassError> {
		self.classes = self.parse_classes(classes)?;
		Ok(())
	}

	/// The element's classes with `classes` appended, or why they are invalid.
	fn parse_classes(&self, classes: &str) -> Result<Tailwind, ClassError> {
		// Most elements get one class string; joining strings without
		// `format!` matters inside the native guest's interpreter, where
		// formatting cost more than the cached parse itself.
		let existing = self.classes.classes();
		let parsed = if existing.is_empty() {
			Tailwind::parse(classes)?
		} else {
			let mut combined = String::with_capacity(existing.len() + 1 + classes.len());
			combined.push_str(existing);
			combined.push(' ');
			combined.push_str(classes);
			Tailwind::parse(&combined)?
		};

		// On the web, `:active` also matches containers while the pointer is
		// held anywhere inside them, which native platforms cannot report.
		// Pressed styles stay on the controls themselves so both agree.
		if !is_pressable(self.kind)
			&& let Some(class) = parsed.active_class()
		{
			return Err(ClassError {
				class: class.to_owned(),
				reason: format!(
					"`active:` styles a pressed Button or Pressable, and {} has no pressed state",
					self.kind
				),
			});
		}

		Ok(parsed)
	}

	/// The parsed utility program shared by native and web rendering.
	pub fn classes(&self) -> &Tailwind {
		&self.classes
	}

	/// Resolves this tree for an environment, including inherited text styles
	/// and accessibility relationships.
	///
	/// The source tree remains unchanged. The returned snapshot retains no
	/// classes: it is ready for backend reconciliation or serialization.
	/// Names referenced through `aria_labelled_by` and `aria_described_by`
	/// are folded into `label` and `description`, radio options learn their
	/// position in their group, and live regions carry the text to announce,
	/// so native backends never resolve relationships themselves.
	///
	/// A held control, one resolved with [`StyleContext::active`], takes its
	/// `active:` utilities. Without any, a `Button` drawing its own
	/// background, border, or corners and every `Pressable` dim to
	/// seventy percent of their opacity instead; a button keeping its native
	/// chrome keeps the platform's own pressed highlight.
	#[must_use]
	pub fn resolved(&self, context: &StyleContext) -> Self {
		self.resolved_at(context, None)
	}

	/// Resolves with the element `pointed` names under the pointer.
	pub(crate) fn resolved_at(&self, context: &StyleContext, pointed: Option<Pointed<'_>>) -> Self {
		self.resolved_tracking(context, pointed).0
	}

	/// [`Self::resolved_at`], also reporting whether the tree declares
	/// accessibility relationships that resolve across nodes.
	pub(crate) fn resolved_tracking(
		&self,
		context: &StyleContext,
		pointed: Option<Pointed<'_>>,
	) -> (Self, bool) {
		let (mut element, uses_aria) =
			self.resolve_inherited(context, InheritedProps::default(), pointed);
		// Nothing resolves relationships, set positions, or live text in a
		// tree that declares none, and the walk would dominate commits.
		if uses_aria {
			element.resolve_accessibility();
		}

		(element, uses_aria)
	}

	/// Resolves this subtree under its parent's inherited props, without the
	/// tree-wide accessibility pass. Callers check
	/// [`Self::declares_relationships`] first.
	pub(crate) fn resolve_inherited(
		&self,
		context: &StyleContext,
		parent: InheritedProps,
		pointed: Option<Pointed<'_>>,
	) -> (Self, bool) {
		if let Some(vars) = self
			.props
			.rare
			.get_if_set()
			.and_then(|rare| rare.theme_vars.as_ref())
		{
			crate::Theme::with_css_vars(vars, || {
				self.resolve_inherited_inner(context, parent, pointed)
			})
		} else {
			self.resolve_inherited_inner(context, parent, pointed)
		}
	}

	fn resolve_inherited_inner(
		&self,
		context: &StyleContext,
		parent: InheritedProps,
		pointed: Option<Pointed<'_>>,
	) -> (Self, bool) {
		let mut element = self.resolve_own(context, parent, pointed);
		let uses_aria = element.declares_relationships();
		let child_parent = InheritedProps::from_props(&element.props);
		let mut children_uses_aria = false;
		element.children = self
			.children
			.iter()
			.enumerate()
			.map(|(index, child)| {
				let pointed = pointed.and_then(|pointed| pointed.child(index));

				let (child, uses) = child.resolve_inherited(context, child_parent, pointed);
				children_uses_aria |= uses;
				child
			})
			.collect();
		(element, uses_aria || children_uses_aria)
	}

	/// Whether this element takes part in the tree-wide accessibility pass:
	/// it has an id, references other ids, is a radio option, or announces
	/// live changes.
	#[inline]
	pub(crate) fn declares_relationships(&self) -> bool {
		self.props.id.is_some()
			|| self.kind == NativeKind::Radio
			|| self.props.aria.as_deref().is_some_and(|aria| {
				!aria.labelled_by.is_empty()
					|| !aria.described_by.is_empty()
					|| aria.live.is_some()
					|| aria.role.is_some_and(|role| role.implicit_live().is_some())
			})
	}

	/// Whether any element in this subtree declares accessibility
	/// relationships. Read-only scan that allocates nothing.
	#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
	pub(crate) fn tree_declares_relationships(&self) -> bool {
		if self.declares_relationships() {
			return true;
		}

		self.children.iter().any(Self::tree_declares_relationships)
	}

	/// Resolves this element's own kind, layout style, and props without
	/// constructing a full `Element` or cloning children/bindings/region.
	pub(crate) fn resolve_own_into(
		&self,
		context: &StyleContext,
		parent: InheritedProps,
		pointed: Option<Pointed<'_>>,
	) -> ResolvedOwn {
		let mut kind = self.kind;
		let mut style = self.style.to_style();
		let mut props = self.props.clone();

		props.color = props.color.or(parent.color);
		props.font_size = props.font_size.or(parent.font_size);
		props.font_weight = props.font_weight.or(parent.font_weight);
		if parent.line_height.is_some() && props.line_height.is_none() {
			props.rare.get_mut().line_height = parent.line_height;
		}
		props.italic = props.italic.or(parent.italic);
		if parent.font_family.is_some() && props.font_family.is_none() {
			props.rare.get_mut().font_family = parent.font_family;
		}
		props.text_align = props.text_align.or(parent.text_align);

		if parent.disabled {
			props.enabled = Some(false);
		}

		if parent.aria_hidden {
			props.aria_mut().hidden = Some(true);
		}

		// The web renders a pressable with a target as `<a href>`. A screen
		// reader should call it a link on the other platforms too.
		if kind == NativeKind::Pressable && props.aria().role.is_none() && props.href().is_some() {
			props.aria_mut().role = Some(Role::Link);
		}

		// Disabled controls cannot be pressed, even if a hold began before
		// the application disabled them.
		let pressed = is_pressable(self.kind)
			&& props.enabled != Some(false)
			&& (context.active || pointed.is_some_and(Pointed::presses_here));
		let hovered = props.enabled != Some(false)
			&& (context.hover || pointed.is_some_and(Pointed::hovers_here));
		// Known before the classes apply: some of them name a start or an
		// end, or hold in one direction only.
		let direction = style
			.direction
			.resolve(parent.direction.unwrap_or(context.direction));
		style.direction = direction;
		props.direction = Some(direction);
		self.classes.apply(
			&mut style,
			&mut props,
			&StyleContext {
				active: pressed,
				hover: hovered,
				direction,
				..*context
			},
		);

		// A backend that reports hovering does it only for the elements that
		// ask, so moving the pointer costs nothing anywhere else.
		if self.classes.uses_hover() && props.tracks_hover.is_none() {
			props.rare.get_mut().tracks_hover = Some(crate::HoverTracking::Style);
		}

		// Native backends paint fixed colors; `currentColor` becomes the text
		// color this element inherited or set, else CSS's initial black. The
		// web keeps the keyword and lets CSS resolve it.
		let current_color = props.color.unwrap_or(Color::rgba(0, 0, 0, 255));
		if let Some(drawing) = props
			.rare
			.get_mut_if_set()
			.and_then(|rare| rare.drawing.as_mut())
		{
			drawing.resolve_current_color(current_color);
		}

		if let Some(overlay) = &props.overlay {
			if overlay.open {
				style.position = leptoskit_yoga::PositionType::Absolute;

				if kind == NativeKind::Modal {
					style.width =
						leptoskit_yoga::Dimension::Points(context.viewport.width.max(0.0));
					style.height =
						leptoskit_yoga::Dimension::Points(context.viewport.height.max(0.0));
				}
			} else {
				style.display = leptoskit_yoga::Display::None;
			}
		}

		if style.overflow == leptoskit_yoga::Overflow::Scroll && kind == NativeKind::View {
			kind = NativeKind::ScrollView;
		}

		if kind == NativeKind::ScrollView
			&& (style.overflow == leptoskit_yoga::Overflow::Hidden || props.clip == Some(false))
		{
			kind = NativeKind::View;
		}

		props.sanitize_motion();
		props.hidden = (style.display == leptoskit_yoga::Display::None)
			.then_some(true)
			.or(props.hidden);

		if parent.hidden {
			props.hidden = Some(true);
		}

		props.clip = (style.overflow != leptoskit_yoga::Overflow::Visible
			|| kind == NativeKind::ScrollView
			|| props.corner_radius.is_some_and(|radius| radius > 0.0))
		.then_some(true)
		.or(props.clip);

		if pressed
			&& self.classes.active_class().is_none()
			&& (self.kind == NativeKind::Pressable || props.is_custom_drawn())
		{
			let next = props.opacity.unwrap_or(1.0) * DEFAULT_PRESSED_OPACITY;
			props.rare.get_mut().opacity = Some(next);
		}

		let insets = content_insets(kind, &style);

		if props.content_insets != insets {
			props.rare.get_mut().content_insets = insets;
		}

		ResolvedOwn { kind, style, props }
	}

	/// Resolves this element alone under its parent's inherited props. The
	/// result has no children.
	pub(crate) fn resolve_own(
		&self,
		context: &StyleContext,
		parent: InheritedProps,
		pointed: Option<Pointed<'_>>,
	) -> Self {
		let resolved = self.resolve_own_into(context, parent, pointed);
		Self {
			kind: resolved.kind,
			style: crate::LayoutStyle::from(resolved.style),
			props: resolved.props,
			children: Vec::new(),
			#[cfg(feature = "devtools")]
			source: self.source,
			#[cfg(feature = "devtools")]
			component: self.component,
			#[cfg(feature = "devtools")]
			applied: self.classes.clone(),
			classes: Tailwind::default(),
			extras: self.extras.clone(),
			keying: self.keying,
			memo: self.memo,
		}
	}

	/// Whether resolving a child under `next` could differ from resolving it
	/// under `previous`: the props children inherit changed.
	#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
	pub(crate) fn inherited_differs(previous: &NativeProps, next: &NativeProps) -> bool {
		previous.color != next.color
			|| previous.font_size != next.font_size
			|| previous.font_weight != next.font_weight
			|| previous.line_height != next.line_height
			|| previous.italic != next.italic
			|| previous.font_family != next.font_family
			|| previous.text_align != next.text_align
			|| previous.direction != next.direction
			|| (previous.enabled == Some(false)) != (next.enabled == Some(false))
			|| (previous.aria().hidden == Some(true)) != (next.aria().hidden == Some(true))
			|| (previous.hidden == Some(true)) != (next.hidden == Some(true))
	}

	/// Replaces everything about this element but its children with
	/// `next`'s, leaving `next` what this element was, without its children.
	/// Elements are large, so the two swap in place.
	#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
	pub(crate) fn replace_own(&mut self, next: &mut Self) {
		std::mem::swap(&mut self.children, &mut next.children);
		std::mem::swap(self, next);
	}

	/// Folds relationships, radio set positions, and live-region text into
	/// concrete fields, since native accessibility APIs have no id references.
	fn resolve_accessibility(&mut self) {
		let mut names = AccessibleNames::default();
		self.collect_references(&mut names);
		self.collect_names(&mut names);
		let mut set_sizes = BTreeMap::new();
		self.count_radios(&mut set_sizes);
		let mut positions = BTreeMap::new();
		self.fill_accessibility(&mut names, &set_sizes, &mut positions);
	}

	/// The ids other elements are named or described by. Any other id names
	/// nothing here, and an app may give one to every element.
	fn collect_references(&self, names: &mut AccessibleNames) {
		if let Some(aria) = self.props.aria.as_deref() {
			for id in aria.labelled_by.iter().chain(&aria.described_by) {
				if !names.by_id.contains_key(id) {
					names.by_id.insert(id.clone(), String::new());
				}
			}
		}

		for child in &self.children {
			child.collect_references(names);
		}
	}

	/// The accessible text of each element whose id is referenced.
	fn collect_names(&self, names: &mut AccessibleNames) {
		if let Some(id) = &self.props.id
			&& names.by_id.contains_key(id)
		{
			let name = names.keep(|| self.text_content());
			names.by_id.insert(id.clone(), name);
		}

		for child in &self.children {
			child.collect_names(names);
		}
	}

	/// The number of options in each radio group.
	fn count_radios(&self, sizes: &mut BTreeMap<String, u32>) {
		if self.kind == NativeKind::Radio
			&& let Some(group) = &self.props.radio_group
		{
			*sizes.entry(group.name().to_owned()).or_insert(0) += 1;
		}

		for child in &self.children {
			child.count_radios(sizes);
		}
	}

	fn fill_accessibility(
		&mut self,
		names: &mut AccessibleNames,
		set_sizes: &BTreeMap<String, u32>,
		positions: &mut BTreeMap<String, u32>,
	) {
		if let Some(label) = names.joined(&self.props.aria().labelled_by) {
			self.props.accessibility_label = Some(label);
		}

		if let Some(description) = names.joined(&self.props.aria().described_by) {
			self.props.aria_mut().description = Some(description);
		}

		if self.kind == NativeKind::Radio
			&& let Some(group) = self.props.radio_group.as_ref().map(RadioGroup::name)
		{
			let position = positions.entry(group.to_owned()).or_insert(0);
			*position += 1;
			let set_size = set_sizes.get(group).copied();
			let aria = self.props.aria_mut();
			aria.pos_in_set = aria.pos_in_set.or(Some(*position));
			aria.set_size = aria.set_size.or(set_size);
		}

		let live = self.props.aria().effective_live(self.kind);

		if live != Live::Off && !self.props.aria().is_hidden() && self.props.hidden != Some(true) {
			let content = names.keep(|| self.text_content());
			let aria = self.props.aria_mut();
			aria.live_text = Some(content);
			// A generated app's host sees the properties, not what a role
			// implies.
			aria.live = Some(live);
		}

		for child in &mut self.children {
			child.fill_accessibility(names, set_sizes, positions);
		}
	}

	/// The text assistive technology reads for this subtree: the accessible
	/// label when set, else the visible text of every descendant that is not
	/// hidden, in document order.
	#[must_use]
	pub fn text_content(&self) -> String {
		if let Some(label) = self
			.props
			.accessibility_label
			.as_deref()
			.filter(|label| !label.trim().is_empty())
		{
			return label.trim().to_owned();
		}

		let mut parts = Vec::new();

		if let Some(text) = self
			.props
			.text
			.as_deref()
			.filter(|text| !text.trim().is_empty())
		{
			parts.push(text.trim().to_owned());
		}

		for child in &self.children {
			if child.props.hidden == Some(true) || child.props.aria().hidden == Some(true) {
				continue;
			}

			let content = child.text_content();

			if !content.is_empty() {
				parts.push(content);
			}
		}

		parts.join(" ")
	}

	/// Replaces the style.
	#[inline]
	#[must_use]
	pub fn style(mut self, style: impl Into<crate::LayoutStyle>) -> Self {
		self.style = style.into();
		self
	}

	/// Merges into the current style.
	#[must_use]
	pub fn with_style(mut self, edit: impl FnOnce(&mut Style)) -> Self {
		edit(&mut self.style);
		self
	}

	/// Replaces the props.
	#[must_use]
	pub fn props(mut self, props: NativeProps) -> Self {
		self.props = props;
		self
	}

	/// Sets the writing direction for this element and everything inside it:
	/// rows run from that side, and text starts there. An element inside can
	/// set its own, as an email address in an Arabic screen does. Without one
	/// anywhere, the interface runs left to right.
	///
	/// On the web this is the HTML `dir` attribute.
	#[must_use]
	pub fn direction(mut self, direction: Direction) -> Self {
		self.style.direction = direction;
		self
	}

	/// Says which language this element and everything inside it are in, as a
	/// language tag such as `ar` or `pt-BR`. A screen reader then speaks the
	/// words with a voice for that language, instead of reading Arabic with an
	/// English one. An element inside can name its own, as a quotation does.
	///
	/// Name it on the outermost element, beside [`Self::direction`]. On the web
	/// this is the HTML `lang` attribute, which also picks the quotation marks,
	/// the hyphenation and the shapes of Chinese and Japanese characters.
	/// Generated iOS and Android apps pass it to the screen reader. Those of
	/// macOS, Windows and Linux choose a voice themselves.
	///
	/// ```
	/// use leptoskit_native::components::Text;
	/// use leptoskit_native::components::View;
	///
	/// let page = View()
	/// 	.language("en")
	/// 	.child(Text("Her motto:"))
	/// 	.child(Text("Per aspera ad astra").language("la"));
	/// assert_eq!(page.props.language(), Some("en"));
	/// ```
	#[must_use]
	pub fn language(mut self, tag: impl std::fmt::Display) -> Self {
		self.set_extra_nonempty_str(NativeProps::LANGUAGE, tag.to_string());
		self
	}

	/// Edits the props in place.
	#[must_use]
	pub fn with_props(mut self, edit: impl FnOnce(&mut NativeProps)) -> Self {
		edit(&mut self.props);
		self
	}

	/// Makes a [`Pressable`](crate::components::Pressable) a link to `href`.
	///
	/// The web renders it as an `<a href>`, so the browser can open it in a
	/// new tab and crawlers can follow it, while a plain click still runs the
	/// `on_press` handler instead of leaving the page. Native platforms keep
	/// it a pressable that a screen reader calls a link, unless it has a role
	/// of its own. With the `links` feature, pressing one that has no
	/// `on_press` handler opens an absolute link in the person's browser,
	/// mail or phone app, through `leptoskit_plugin_linking`.
	///
	/// [`Self::target`] opens the link in a new tab, and [`Self::download`]
	/// saves it as a file.
	///
	/// Accepts relative URLs, fragments, and HTTP(S), mailto, tel, or sms URLs.
	/// Empty targets, whitespace, controls, backslashes, and other schemes
	/// are ignored: the web renders an ordinary button with its press handler.
	#[inline]
	#[must_use]
	pub fn href(mut self, href: impl Into<String>) -> Self {
		self.set_extra_str(NativeProps::HREF, href.into());

		if self.props.aria().role.is_none() {
			self.name_role(Role::Link);
		}

		self
	}

	/// Carries the app's word for a role that Android has none for. Without
	/// one, the host has an English word.
	#[inline(never)]
	fn name_role(&mut self, role: Role) {
		let words = matches!(role, Role::Link | Role::Tab)
			.then(crate::components::provided_labels)
			.flatten()
			.map(|labels| {
				if role == Role::Tab {
					labels.tab
				} else {
					labels.link
				}
			});

		if words.is_some() || self.props.extra.contains_key(NativeProps::ROLE_LABEL) {
			self.set_extra_nonempty_str(NativeProps::ROLE_LABEL, words.unwrap_or_default());
		}
	}

	#[inline(never)]
	fn set_extra_str(&mut self, key: &'static str, value: String) {
		self.props
			.extra
			.insert(key.to_owned(), PropValue::Str(value));
	}

	#[inline(never)]
	fn set_extra_nonempty_str(&mut self, key: &'static str, value: String) {
		if value.is_empty() {
			self.props.extra.remove(key);
		} else {
			self.props
				.extra
				.insert(key.to_owned(), PropValue::Str(value));
		}
	}

	/// Carries the app's words for a mixed state to the screen reader that has
	/// none.
	#[inline(never)]
	fn name_mixed(&mut self, mixed: bool) {
		if mixed {
			let words = crate::components::component_labels().partially_checked;
			self.set_extra_nonempty_str(NativeProps::MIXED_LABEL, words);
		}
	}

	#[inline(never)]
	fn set_extra_bool(&mut self, key: &'static str, value: bool) {
		if value {
			self.props
				.extra
				.insert(key.to_owned(), PropValue::Bool(true));
		} else {
			self.props.extra.remove(key);
		}
	}

	/// Says where a link made with [`Self::href`] opens.
	///
	/// With [`LinkTarget::NewTab`](crate::LinkTarget::NewTab) the web opens
	/// the link in a new tab that cannot reach back into this page
	/// (`target="_blank" rel="noopener noreferrer"`), and tells screen
	/// reader users that it opens in a new tab. A native app opens every
	/// link outside itself, so the target changes nothing there.
	///
	/// ```
	/// use leptoskit_native::LinkTarget;
	/// use leptoskit_native::components::Pressable;
	/// use leptoskit_native::components::Text;
	///
	/// let link = Pressable("Open the admin")
	/// 	.href("https://admin.example.com/")
	/// 	.target(LinkTarget::NewTab)
	/// 	.child(Text("Open the admin ↗"));
	/// assert_eq!(link.props.link_target(), LinkTarget::NewTab);
	/// ```
	#[must_use]
	pub fn target(mut self, target: crate::LinkTarget) -> Self {
		self.props.set_link_target(target);
		self
	}

	/// Sets an explicit HTML browsing-context `target` on a link (such as
	/// `"_blank"`, `"_self"`, `"_parent"`, `"_top"`, or a named frame).
	///
	/// When `"_blank"` is used, the web renderer automatically enforces
	/// `noopener noreferrer` on `rel` alongside any caller-supplied tokens.
	/// Ignored on native hosts without browsing contexts.
	#[inline]
	#[must_use]
	pub fn target_name(mut self, target: impl Into<String>) -> Self {
		self.set_target_name(target.into());
		self
	}

	#[inline(never)]
	fn set_target_name(&mut self, value: String) {
		if value.is_empty() || value == "_self" || value == "same_tab" {
			self.props.extra.remove(NativeProps::LINK_TARGET);
		} else {
			self.props
				.extra
				.insert(NativeProps::LINK_TARGET.to_owned(), PropValue::Str(value));
		}
	}

	/// Sets the HTML `rel` attribute on a link made with [`Self::href`] (for
	/// example `"noopener noreferrer"`, `"nofollow"`, or `"external"`).
	///
	/// On `target="_blank"` links, `noopener` and `noreferrer` are always
	/// preserved in addition to any tokens passed here. Ignored on native
	/// hosts without an HTML anchor equivalent.
	#[inline]
	#[must_use]
	pub fn rel(mut self, rel: impl Into<String>) -> Self {
		self.set_extra_str(NativeProps::LINK_REL, rel.into());
		self
	}

	/// Makes a link made with [`Self::href`] save its target as a file
	/// called `file_name`, instead of opening it.
	///
	/// The web renders `<a href download>`. A browser only honours the
	/// name for a file from the page's own site; for another site it uses
	/// the name that server sends.
	///
	/// The name is one file name, not a path: an empty name, or one with a
	/// `/`, a `\\` or a control character, is ignored and the link opens as
	/// usual.
	///
	/// ```
	/// use leptoskit_native::components::Pressable;
	/// use leptoskit_native::components::Text;
	///
	/// let export = Pressable("Export")
	/// 	.href("/people/7/export")
	/// 	.download("person-7.json")
	/// 	.child(Text("Export"));
	/// assert_eq!(export.props.download(), Some("person-7.json"));
	/// ```
	#[inline]
	#[must_use]
	pub fn download(mut self, file_name: impl Into<String>) -> Self {
		self.set_extra_str(NativeProps::DOWNLOAD, file_name.into());
		self
	}

	/// Sets the accessible name (`aria-label`): what a screen reader announces
	/// first, overriding visible text. Doubles as the image description on
	/// the web.
	#[inline]
	#[must_use]
	pub fn aria_label(mut self, label: impl Into<String>) -> Self {
		self.set_aria_label(label.into());
		self
	}

	#[inline(never)]
	fn set_aria_label(&mut self, label: String) {
		self.props.accessibility_label = Some(label);
	}

	/// Sets the accessible name; the same as [`Self::aria_label`].
	#[inline]
	#[must_use]
	pub fn accessibility_label(self, label: impl Into<String>) -> Self {
		self.aria_label(label)
	}

	/// Shows a short hint while the pointer rests over the element, in the
	/// platform's own tooltip: `title` in a browser, and the system tooltip
	/// in a macOS, Windows, or Linux window. Phones and watches show nothing.
	///
	/// Use it to name an icon-only button for people who see it, beside the
	/// [`accessibility_label`](Self::accessibility_label) that names it for
	/// people who don't. Never put anything there that a reader would miss:
	/// a keyboard or a finger cannot open it.
	///
	/// ```
	/// use leptoskit_native::components::Pressable;
	///
	/// let rename = Pressable("Rename the clip").tooltip("Rename");
	/// assert_eq!(rename.props.tooltip.as_deref(), Some("Rename"));
	/// ```
	#[inline]
	#[must_use]
	pub fn tooltip(mut self, text: impl Into<String>) -> Self {
		let text = text.into();
		self.props.tooltip = (!text.is_empty()).then_some(text);
		self
	}

	/// Sets a stable identifier, unique within the tree, that ARIA
	/// relationships reference and the web renders as the DOM `id`.
	#[inline]
	#[must_use]
	pub fn id(mut self, id: impl Into<String>) -> Self {
		self.set_id(id.into());
		self
	}

	#[inline(never)]
	fn set_id(&mut self, id: String) {
		self.props.id = Some(id);
	}

	/// Sets an identifier for tests to find this element by when its text
	/// and accessible name are not stable enough, such as `Finder::test_id`
	/// in `leptoskit_testing`. The web renders it as `data-testid`; native
	/// backends ignore it.
	#[inline]
	#[must_use]
	pub fn test_id(mut self, id: impl Into<String>) -> Self {
		self.set_extra_str(NativeProps::TEST_ID, id.into());
		self
	}

	/// Sets a `data-*` attribute that server-rendered HTML carries on this
	/// element, for a script that enhances it. `name` is the part after
	/// `data-`: lowercase ASCII letters, digits, and `-`, not starting with
	/// `lk-`, which leptoskit keeps for its own attributes. Other names are
	/// ignored. Native backends and the wasm client ignore the attribute.
	#[inline]
	#[must_use]
	pub fn data(mut self, name: &str, value: impl Into<String>) -> Self {
		self.set_data(name, value.into());
		self
	}

	#[inline(never)]
	fn set_data(&mut self, name: &str, value: String) {
		let valid = !name.is_empty()
			&& !name.starts_with("lk-")
			&& name
				.bytes()
				.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
		if valid {
			self.props.extra.insert(
				format!("{}{name}", NativeProps::DATA_PREFIX),
				PropValue::Str(value),
			);
		}
	}

	/// Says the app draws this control's focus indicator itself, so the
	/// platform draws no focus ring of its own: the web sets `outline: none`,
	/// macOS turns off the field's or button's focus ring, iOS its focus
	/// effect, and Android its default focus highlight.
	///
	/// Set it only on a control that has a drawn indicator to replace the
	/// ring: a child marked with [`focus_indicator`](Self::focus_indicator)
	/// that the app shows while the control has focus. Without one, keyboard
	/// users lose the only sign of where they are.
	///
	/// ```
	/// use leptoskit_native::components::TextInput;
	///
	/// let field = TextInput().aria_label("Email").draws_own_focus();
	/// assert!(field.props.draws_own_focus());
	/// ```
	#[must_use]
	pub fn draws_own_focus(mut self) -> Self {
		self.props.extra.insert(
			NativeProps::FOCUS_RING.to_owned(),
			PropValue::Str("drawn".to_owned()),
		);
		self
	}

	/// Marks this element as a control's drawn focus indicator, which the
	/// web shows only while focus is where `shows` says.
	///
	/// A [`FocusIndicator::WhileFocused`] indicator is a direct child of the
	/// frame that holds a text field and shows while focus is inside that
	/// frame (CSS `:focus-within`). A [`FocusIndicator::WhileFocusVisible`]
	/// one sits anywhere inside a pressable control and shows while the
	/// control has keyboard focus (CSS `:focus-visible`), not after a click.
	/// Pair the control with [`draws_own_focus`](Self::draws_own_focus).
	/// Native hosts keep no
	/// focus state of their own, so the app also shows the indicator only
	/// while the control reports [`NativeEvent::Focus`](crate::NativeEvent::Focus)
	/// and hides it again on [`NativeEvent::Blur`](crate::NativeEvent::Blur).
	///
	/// ```
	/// use leptoskit_native::FocusIndicator;
	/// use leptoskit_native::components::View;
	///
	/// let outline = View().focus_indicator(FocusIndicator::WhileFocused);
	/// assert_eq!(outline.props.focus_indicator(), Some(FocusIndicator::WhileFocused));
	/// ```
	#[must_use]
	pub fn focus_indicator(mut self, shows: crate::FocusIndicator) -> Self {
		self.props.set_focus_indicator(shows);
		self
	}

	/// Names this element among its siblings, so a rebuild that moves it to
	/// another position keeps its widget and everything inside it.
	///
	/// Children are otherwise matched by position: when a list scrolls or
	/// gains a row at the top, every row after the change is rewritten with
	/// its neighbour's content. Give each row of a list that moves the key of
	/// what it shows, such as a database id or an index into the full list,
	/// and a rebuild sends only the rows that arrived or left. Keys need to be
	/// unique among siblings; a repeated key builds its element afresh.
	///
	/// ```
	/// use leptoskit_native::components::Text;
	/// use leptoskit_native::components::View;
	///
	/// let rows = (40..60).map(|index| View().key(index).child(Text(format!("Row {index}"))));
	/// let list = View().children(rows);
	/// assert_eq!(list.children.len(), 20);
	/// ```
	#[inline]
	#[must_use]
	pub fn key(mut self, key: impl std::hash::Hash) -> Self {
		self.set_key(key);
		self
	}

	/// Gives the element the key [`Self::key`] gives it, in place.
	#[inline]
	pub fn set_key(&mut self, key: impl std::hash::Hash) {
		self.keying = self.keying.with_key(crate::reactive::hash_key(&key));
	}

	/// Lets a rebuild hand the widgets of keyed children that left to keyed
	/// children that arrived, the way a recycling list reuses its cells.
	///
	/// A [`VirtualList`] scrolled by one row drops a row at one edge and adds
	/// one at the other. With this, the row that arrives takes over the
	/// widgets of the row that left, so the scroll rewrites one row and
	/// creates nothing. Anything a widget holds besides its properties, such
	/// as a running animation, goes with it, so use it where rows show
	/// content rather than keep state.
	///
	/// [`VirtualList`]: https://docs.rs/leptoskit_virtual
	#[must_use]
	pub fn recycle_children(mut self) -> Self {
		self.keying = self.keying.with_recycling();
		self
	}

	/// The element `build` returns, built only when `deps` changed since the
	/// screen last showed it.
	///
	/// A native app's screen is built again after every event, so a list
	/// that scrolls by a few points rebuilds every row it shows only to find
	/// most of them unchanged. Wrapped in `memo`, a row whose dependencies
	/// match the ones the screen already shows from this call site is
	/// neither built nor compared: the native guest keeps the widgets it has.
	/// A row that scrolled in, or whose dependencies changed, is built as
	/// usual.
	///
	/// `deps` must name everything the element shows, and everything its
	/// handlers read at the moment they are built: a stale dependency shows
	/// stale content, like a stale dependency list in React's `useMemo`.
	/// Values bound with [`Element::text_from`] keep following their signals
	/// in a kept element. Elements that rebuild their own children, such as
	/// [`For`](crate::reactive::For), are always built.
	///
	/// The web renderer keeps the elements it shows the same way, except one
	/// that holds something tied to the rest of the screen: a value bound
	/// with [`Element::text_from`], an id, a text field or other input, a
	/// focus, scroll or reveal request, or an overlay. Other renderers build
	/// the element every time, so there `memo` changes how much work a frame
	/// does, never what it shows.
	///
	/// ```
	/// use leptoskit_native::Element;
	/// use leptoskit_native::components::Text;
	///
	/// let row = |index: usize, title: &str| {
	/// 	Element::memo((index, title), || Text(format!("{index}. {title}")))
	/// };
	/// assert_eq!(row(3, "Mars").props.text.as_deref(), Some("3. Mars"));
	/// ```
	#[track_caller]
	pub fn memo(deps: impl std::hash::Hash, build: impl FnOnce() -> Self) -> Self {
		let hash = crate::reactive::hash_key(&(memo_site(std::panic::Location::caller()), deps));
		Self::memo_hashed(hash, build)
	}

	/// The element `wrap` puts around `child`, built only when `deps` or the
	/// child changed since the screen last showed it, when `child` comes
	/// from [`memo`](Self::memo).
	///
	/// A wrapper that only places a memoized child, such as a list's row
	/// container, would otherwise be built and compared on every render while
	/// its child is kept. Here the wrapper is kept with its child: `deps` must
	/// name everything the wrapper itself shows, and the child's own
	/// dependencies stand for the child. A child that is not memoized is
	/// wrapped every time, as `wrap(child)` would be.
	///
	/// ```
	/// use leptoskit_native::Element;
	/// use leptoskit_native::components::Text;
	/// use leptoskit_native::components::View;
	///
	/// let row = |index: usize, offset: f32| {
	/// 	let title = Element::memo(index, || Text(format!("Row {index}")));
	/// 	Element::memo_around(offset.to_bits(), title, |title| View().child(title))
	/// };
	/// assert_eq!(
	/// 	row(3, 40.0).children[0].props.text.as_deref(),
	/// 	Some("Row 3")
	/// );
	/// ```
	#[track_caller]
	pub fn memo_around(
		deps: impl std::hash::Hash,
		child: Self,
		wrap: impl FnOnce(Self) -> Self,
	) -> Self {
		let Some(inner) = child.memo else {
			return wrap(child);
		};
		let hash = crate::reactive::hash_key(&(
			memo_site(std::panic::Location::caller()),
			deps,
			inner.hash(),
		));

		// A kept child is a bare stand-in: on a hit, it becomes the
		// wrapper's stand-in instead of being dropped for a new one.
		if inner.skipped()
			&& let Some(node) = crate::memo::skip(Memo::new(hash, false).hash())
		{
			let mut kept = child;
			kept.kind = node.kind;
			kept.keying = node.keying;
			kept.memo = Some(Memo::new(hash, true));
			return kept;
		}

		Self::memo_hashed(hash, || wrap(child))
	}

	/// The element, kept whole with its children when `deps` and every child
	/// are unchanged since the screen last showed it, when every child comes
	/// from [`memo`](Self::memo) or [`memo_around`](Self::memo_around).
	///
	/// A list whose rows are all memoized still builds the list itself and
	/// hands the native guest a stand-in per row to match, on every render.
	/// Here, when every row was kept, the list is kept too: the guest neither
	/// compares it nor walks its rows. `deps` must name everything the
	/// element itself shows, and the children's own dependencies stand for
	/// them. With a child that is not memoized, the element is used as it
	/// is, every time.
	///
	/// ```
	/// use leptoskit_native::Element;
	/// use leptoskit_native::components::Text;
	/// use leptoskit_native::components::View;
	///
	/// let list = View()
	/// 	.children((0..3).map(|index| Element::memo(index, || Text(format!("Row {index}")))))
	/// 	.memo_children("rows");
	/// assert_eq!(list.children[2].props.text.as_deref(), Some("Row 2"));
	/// ```
	#[must_use]
	#[track_caller]
	pub fn memo_children(mut self, deps: impl std::hash::Hash) -> Self {
		use std::hash::Hash as _;
		use std::hash::Hasher as _;

		let mut hasher = crate::hash::FastHasher::default();
		memo_site(std::panic::Location::caller()).hash(&mut hasher);
		deps.hash(&mut hasher);
		let mut skipped = true;

		// One pass checks and hashes the children: the parent is kept for
		// the children it shows, in order.
		for child in &self.children {
			let Some(memo) = child.memo else {
				return self;
			};
			skipped &= memo.skipped();
			hasher.write_u64(memo.hash());
		}

		let hash = hasher.finish();

		// Every child stands in for a committed one, so the committed element
		// already shows them all: keep it in place of this one.
		if skipped && let Some(node) = crate::memo::skip(Memo::new(hash, false).hash()) {
			return self.into_stand_in(node, hash);
		}

		self.memo = Some(Memo::new(hash, false));
		self
	}

	/// The stand-in for the committed `node`, dropping the element and the
	/// stand-ins it holds.
	#[cold]
	#[inline(never)]
	fn into_stand_in(mut self, node: crate::memo::Kept, hash: u64) -> Self {
		for child in std::mem::take(&mut self.children) {
			child.discard();
		}

		let mut kept = Self::new(node.kind);
		kept.keying = node.keying;
		kept.memo = Some(Memo::new(hash, true));
		kept
	}

	/// Drops a stand-in, skipping its drop glue where
	/// [`release`](Self::release) can.
	fn discard(self) {
		#[cfg(any(target_arch = "wasm32", test))]
		self.release();
		#[cfg(not(any(target_arch = "wasm32", test)))]
		drop(self);
	}

	/// An element that stands for the committed child with the same key and
	/// kind, unchanged, inside a [`SourcePatch::Subtree`].
	///
	/// A host that patches a committed tree, such as the native shell running
	/// a wasm guest, puts one in place of each child of a changed list that
	/// did not change itself: the surface keeps that child's widgets, and
	/// everything below them, as they are, instead of rebuilding and comparing
	/// them.
	///
	/// [`SourcePatch::Subtree`]: crate::SourcePatch::Subtree
	pub fn kept(kind: NativeKind, key: impl std::hash::Hash) -> Self {
		let mut element = Self::new(kind).key(key);
		element.memo = Some(Memo::new(0, true));
		element
	}

	/// Drops the element, skipping its drop glue when it owns nothing on the
	/// heap, as a stand-in [`memo`](Self::memo) returns does not.
	///
	/// A scrolled list drops a stand-in for each row it keeps, every frame.
	/// Inside the native guest's interpreter the drop glue checked every
	/// field and called out for the grid style and the children, which cost
	/// more than these checks; an element that owns nothing has nothing to
	/// free, so forgetting it is the same as dropping it.
	#[cfg(any(target_arch = "wasm32", test))]
	pub(crate) fn release(self) {
		if self.owns_nothing() {
			std::mem::forget(self);
		}
	}

	/// Whether nothing the element holds is on the heap.
	///
	/// Destructured in full, so a new field cannot be left out, and each
	/// field taken as owning nothing is checked to have no drop glue.
	#[cfg(any(target_arch = "wasm32", test))]
	fn owns_nothing(&self) -> bool {
		/// Holds at compile time that each field's type frees nothing when
		/// dropped.
		macro_rules! frees_nothing {
			($($field:expr),* $(,)?) => {
				$(frees_nothing($field);)*
			};
		}

		const fn frees_nothing<T>(_: &T) {
			const { assert!(!std::mem::needs_drop::<T>()) }
		}

		let Self {
			kind,
			style,
			props,
			children,
			#[cfg(feature = "devtools")]
			source,
			#[cfg(feature = "devtools")]
			component,
			#[cfg(feature = "devtools")]
			applied,
			classes,
			extras,
			keying,
			memo,
		} = self;
		let NativeProps {
			text,
			color,
			background,
			enabled,
			corner_radius,
			hidden,
			clip,
			font_size,
			font_weight,
			italic,
			text_align,
			direction: text_direction,
			rare,
		} = props;

		frees_nothing!(
			kind,
			keying,
			memo,
			color,
			background,
			enabled,
			corner_radius,
			hidden,
			clip,
			font_size,
			font_weight,
			italic,
			text_align,
			text_direction
		);

		#[cfg(feature = "devtools")]
		frees_nothing!(source, component);

		#[cfg(feature = "devtools")]
		let applied = applied.owns_nothing();
		#[cfg(not(feature = "devtools"))]
		let applied = true;

		style.is_unset()
			&& text.is_none()
			&& rare.is_unset()
			&& children.capacity() == 0
			&& classes.owns_nothing()
			&& extras.is_none()
			&& applied
	}

	/// Whether this element stands for a committed one, as [`kept`](Self::kept)
	/// returns, rather than describing an element in full.
	#[must_use]
	pub fn is_kept(&self) -> bool {
		self.memo.is_some_and(Memo::skipped)
	}

	/// A stand-in for the committed element `hash` names, or the element
	/// `build` returns, marked to be kept next time.
	fn memo_hashed(hash: u64, build: impl FnOnce() -> Self) -> Self {
		let memo = Memo::new(hash, false);

		if let Some(node) = crate::memo::skip(memo.hash()) {
			let mut kept = Self::new(node.kind);
			kept.keying = node.keying;
			kept.memo = Some(Memo::new(hash, true));
			return kept;
		}

		let mut element = build();
		element.memo = Some(memo);
		element
	}

	/// Sets the ARIA role, overriding the widget kind's implicit role.
	///
	/// On the web, structural roles become semantic elements: a heading with
	/// a level renders as `<h1>` to `<h6>`, a list as `<ul>`, and landmarks as
	/// their HTML elements.
	#[must_use]
	pub fn role(mut self, role: Role) -> Self {
		self.props.aria_mut().role = Some(role);
		self.name_role(role);
		self
	}

	/// Names this element after other elements (`aria-labelledby`), by id.
	/// References win over `aria_label`.
	#[inline]
	#[must_use]
	pub fn aria_labelled_by<I>(mut self, ids: I) -> Self
	where
		I: IntoIterator,
		I::Item: Into<String>,
	{
		let mut iter = ids.into_iter().map(Into::into);
		self.set_aria_labelled_by(&mut iter);
		self
	}

	#[inline(never)]
	fn set_aria_labelled_by(&mut self, ids: &mut dyn Iterator<Item = String>) {
		self.props.aria_mut().labelled_by = ids.collect();
	}

	/// Sets a description beyond the name (`aria-description`).
	#[inline]
	#[must_use]
	pub fn aria_description(mut self, description: impl Into<String>) -> Self {
		self.set_aria_description(description.into());
		self
	}

	#[inline(never)]
	fn set_aria_description(&mut self, description: String) {
		self.props.aria_mut().description = Some(description);
	}

	/// Describes this element with other elements (`aria-describedby`), by
	/// id; the usual home of help text and error messages.
	#[inline]
	#[must_use]
	pub fn aria_described_by<I>(mut self, ids: I) -> Self
	where
		I: IntoIterator,
		I::Item: Into<String>,
	{
		let mut iter = ids.into_iter().map(Into::into);
		self.set_aria_described_by(&mut iter);
		self
	}

	#[inline(never)]
	fn set_aria_described_by(&mut self, ids: &mut dyn Iterator<Item = String>) {
		self.props.aria_mut().described_by = ids.collect();
	}

	/// Sets a human-readable role label (`aria-roledescription`).
	#[inline]
	#[must_use]
	pub fn aria_role_description(mut self, description: impl Into<String>) -> Self {
		self.set_aria_role_description(description.into());
		self
	}

	#[inline(never)]
	fn set_aria_role_description(&mut self, description: String) {
		self.props.aria_mut().role_description = Some(description);
	}

	/// Sets the heading, list, or tree depth (`aria-level`), starting at one.
	#[must_use]
	pub fn aria_level(mut self, level: u32) -> Self {
		self.props.aria_mut().level = Some(level);

		if level == 1 && self.props.aria().role == Some(Role::Heading) {
			self.ask_for_focus(crate::focus::Arrival::request());
		}
		self
	}

	/// Sets the one-based position in a set (`aria-posinset`).
	#[must_use]
	pub fn aria_pos_in_set(mut self, position: u32) -> Self {
		self.props.aria_mut().pos_in_set = Some(position);
		self
	}

	/// Sets the number of items in the set (`aria-setsize`).
	#[must_use]
	pub fn aria_set_size(mut self, size: u32) -> Self {
		self.props.aria_mut().set_size = Some(size);
		self
	}

	/// Sets the widget's axis (`aria-orientation`).
	#[must_use]
	pub fn aria_orientation(mut self, orientation: Orientation) -> Self {
		self.props.aria_mut().orientation = Some(orientation);
		self
	}

	/// Hides the element and its descendants from assistive technology while
	/// keeping them visible (`aria-hidden`), for decorative content.
	#[must_use]
	pub fn aria_hidden(mut self, hidden: bool) -> Self {
		self.props.aria_mut().hidden = Some(hidden);
		self
	}

	/// Marks the element as being modified (`aria-busy`).
	#[must_use]
	pub fn aria_busy(mut self, busy: bool) -> Self {
		self.props.aria_mut().busy = Some(busy);
		self
	}

	/// Sets the check state (`aria-checked`) of a custom checkbox, option,
	/// menu item, or switch; `true`, `false`, or [`Tristate::Mixed`].
	#[inline]
	#[must_use]
	pub fn aria_checked(mut self, checked: impl Into<Tristate>) -> Self {
		self.set_aria_checked(checked.into());
		self
	}

	#[inline(never)]
	fn set_aria_checked(&mut self, checked: Tristate) {
		self.props.aria_mut().checked = Some(checked);
		self.name_mixed(checked == Tristate::Mixed);
	}

	/// Sets the pressed state (`aria-pressed`) of a toggle button.
	#[inline]
	#[must_use]
	pub fn aria_pressed(mut self, pressed: impl Into<Tristate>) -> Self {
		self.set_aria_pressed(pressed.into());
		self
	}

	#[inline(never)]
	fn set_aria_pressed(&mut self, pressed: Tristate) {
		self.props.aria_mut().pressed = Some(pressed);
		self.name_mixed(pressed == Tristate::Mixed);
	}

	/// Sets whether the element is selected (`aria-selected`).
	#[must_use]
	pub fn aria_selected(mut self, selected: bool) -> Self {
		self.props.aria_mut().selected = Some(selected);
		self
	}

	/// Sets whether a control's popup or section is open (`aria-expanded`).
	#[must_use]
	pub fn aria_expanded(mut self, expanded: bool) -> Self {
		self.props.aria_mut().expanded = Some(expanded);
		self
	}

	/// Marks what the element currently represents (`aria-current`).
	#[must_use]
	pub fn aria_current(mut self, current: Current) -> Self {
		self.props.aria_mut().current = Some(current);
		self
	}

	/// Sets whether a dialog blocks the rest of the page (`aria-modal`).
	#[must_use]
	pub fn aria_modal(mut self, modal: bool) -> Self {
		self.props.aria_mut().modal = Some(modal);
		self
	}

	/// Sets whether a field must be filled in (`aria-required`).
	#[must_use]
	pub fn aria_required(mut self, required: bool) -> Self {
		self.props.aria_mut().required = Some(required);
		self
	}

	/// Sets why a field's value is invalid (`aria-invalid`); `true`, `false`,
	/// or a specific [`Invalid`] kind.
	#[inline]
	#[must_use]
	pub fn aria_invalid(mut self, invalid: impl Into<Invalid>) -> Self {
		self.set_aria_invalid(invalid.into());
		self
	}

	#[inline(never)]
	fn set_aria_invalid(&mut self, invalid: Invalid) {
		self.props.aria_mut().invalid = Some(invalid);
	}

	/// Sets whether a field cannot be edited (`aria-readonly`).
	#[must_use]
	pub fn aria_read_only(mut self, read_only: bool) -> Self {
		self.props.aria_mut().read_only = Some(read_only);
		self
	}

	/// Sets whether a text field accepts multiple lines (`aria-multiline`).
	#[must_use]
	pub fn aria_multiline(mut self, multiline: bool) -> Self {
		self.props.aria_mut().multiline = Some(multiline);
		self
	}

	/// Sets what a control opens (`aria-haspopup`); `true`, `false`, or a
	/// specific [`HasPopup`] kind.
	#[inline]
	#[must_use]
	pub fn aria_has_popup(mut self, popup: impl Into<HasPopup>) -> Self {
		self.set_aria_has_popup(popup.into());
		self
	}

	#[inline(never)]
	fn set_aria_has_popup(&mut self, popup: HasPopup) {
		self.props.aria_mut().has_popup = Some(popup);
	}

	/// Sets a custom range widget's current value (`aria-valuenow`).
	#[must_use]
	pub fn aria_value_now(mut self, value: f64) -> Self {
		self.props.aria_mut().value_now = Some(value);
		self
	}

	/// Sets a custom range widget's minimum (`aria-valuemin`).
	#[must_use]
	pub fn aria_value_min(mut self, value: f64) -> Self {
		self.props.aria_mut().value_min = Some(value);
		self
	}

	/// Sets a custom range widget's maximum (`aria-valuemax`).
	#[must_use]
	pub fn aria_value_max(mut self, value: f64) -> Self {
		self.props.aria_mut().value_max = Some(value);
		self
	}

	/// Sets a human-readable range value (`aria-valuetext`), such as
	/// "50 percent" for a slider at half.
	#[inline]
	#[must_use]
	pub fn aria_value_text(mut self, text: impl Into<String>) -> Self {
		self.set_aria_value_text(text.into());
		self
	}

	#[inline(never)]
	fn set_aria_value_text(&mut self, text: String) {
		self.props.aria_mut().value_text = Some(text);
	}

	/// Makes the element a live region (`aria-live`) whose text changes are
	/// announced.
	#[must_use]
	pub fn aria_live(mut self, live: Live) -> Self {
		self.props.aria_mut().live = Some(live);
		self
	}

	/// Sets whether a live region announces as a whole (`aria-atomic`).
	#[must_use]
	pub fn aria_atomic(mut self, atomic: bool) -> Self {
		self.props.aria_mut().atomic = Some(atomic);
		self
	}

	/// Links this element to the elements it controls (`aria-controls`), by
	/// id.
	#[inline]
	#[must_use]
	pub fn aria_controls<I>(mut self, ids: I) -> Self
	where
		I: IntoIterator,
		I::Item: Into<String>,
	{
		let mut iter = ids.into_iter().map(Into::into);
		self.set_aria_controls(&mut iter);
		self
	}

	#[inline(never)]
	fn set_aria_controls(&mut self, ids: &mut dyn Iterator<Item = String>) {
		self.props.aria_mut().controls = ids.collect();
	}

	/// Sets the position in sequential keyboard focus (`tabindex`); zero
	/// joins the natural order and a negative value leaves it.
	#[must_use]
	pub fn tab_index(mut self, index: i32) -> Self {
		self.props.aria_mut().tab_index = Some(index);
		self
	}

	/// Sets any other `aria-*` attribute, emitted verbatim on the web and
	/// ignored by native backends. Attributes with typed builders are
	/// rejected by [`Self::validate`].
	#[inline]
	#[must_use]
	pub fn aria_attr(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
		self.set_aria_attr(name.into(), value.into());
		self
	}

	#[inline(never)]
	fn set_aria_attr(&mut self, name: String, value: String) {
		self.props.aria_mut().extra.insert(name, value);
	}

	/// Edits every accessibility property in place.
	#[must_use]
	pub fn with_aria(mut self, edit: impl FnOnce(&mut Aria)) -> Self {
		edit(self.props.aria_mut());
		self
	}

	/// Sets whether a control accepts interaction.
	#[must_use]
	pub fn enabled(mut self, enabled: bool) -> Self {
		self.props.enabled = Some(enabled);
		self
	}

	/// Sets a text field's controlled value or a form control's submitted
	/// `value` attribute (for `HiddenInput`, `Checkbox`, `Radio`, `Switch`, and
	/// `Button`).
	///
	/// A field is set back to this value after each change, so it keeps what
	/// was typed only when the change draws it again with the new value. Read
	/// the signal with `get`, not `get_untracked`, or use
	/// [`bind_value`](Self::bind_value) to follow it without drawing the
	/// screen again.
	///
	/// A field without a value keeps what the person types, and `on_change`
	/// still reports it. Give the field a value and then leave it out again,
	/// and the field empties once.
	#[inline]
	#[must_use]
	pub fn value(mut self, value: impl Into<String>) -> Self {
		self.set_value(value.into());
		self
	}

	#[inline(never)]
	fn set_value(&mut self, value: String) {
		self.props.value = Some(value);
	}

	/// Sets the form field `name` attribute (such as `"email"` or
	/// `"repositories[]"`) so controls round-trip cleanly through native HTML
	/// form submissions and SSR.
	#[inline]
	#[must_use]
	pub fn name(mut self, name: impl Into<String>) -> Self {
		self.set_extra_nonempty_str(NativeProps::NAME, name.into());
		self
	}

	/// Marks a form control as required for submission.
	#[inline]
	#[must_use]
	pub fn required(mut self, required: bool) -> Self {
		self.set_extra_bool(NativeProps::REQUIRED, required);
		self
	}

	/// Sets a regex validation `pattern` attribute on a text input.
	#[inline]
	#[must_use]
	pub fn pattern(mut self, pattern: impl Into<String>) -> Self {
		self.set_extra_nonempty_str(NativeProps::PATTERN, pattern.into());
		self
	}

	/// Shows a `Checkbox` half ticked, as one that stands for several others
	/// of which some are ticked.
	///
	/// A press still proposes the opposite of `checked`. Screen readers say
	/// that the box is mixed; [`ComponentLabels::partially_checked`] holds the
	/// words for the one that has none of its own.
	///
	/// [`ComponentLabels::partially_checked`]: crate::components::ComponentLabels::partially_checked
	#[inline]
	#[must_use]
	pub fn indeterminate(mut self, indeterminate: bool) -> Self {
		self.set_extra_bool(NativeProps::INDETERMINATE, indeterminate);
		self.name_mixed(indeterminate);
		self
	}

	/// Sets the HTML `type` of a `Button` (`button`, `submit`, or `reset`).
	#[must_use]
	pub fn button_type(mut self, kind: crate::ButtonType) -> Self {
		if kind == crate::ButtonType::Button {
			self.props.extra.remove(NativeProps::BUTTON_TYPE);
		} else {
			self.props.extra.insert(
				NativeProps::BUTTON_TYPE.to_owned(),
				PropValue::Str(kind.as_str().to_owned()),
			);
		}
		self
	}

	/// Marks a `Button` as a form submit control (`type="submit"`).
	#[must_use]
	pub fn submit(self) -> Self {
		self.button_type(crate::ButtonType::Submit)
	}

	/// Sets a `Form`'s submission URL (`action`).
	#[inline]
	#[must_use]
	pub fn action(mut self, action: impl Into<String>) -> Self {
		self.set_extra_nonempty_str(NativeProps::FORM_ACTION, action.into());
		self
	}

	/// Sets a `Form`'s HTTP method (`get`, `post`, or `dialog`).
	#[must_use]
	pub fn method(mut self, method: crate::FormMethod) -> Self {
		self.props.extra.insert(
			NativeProps::FORM_METHOD.to_owned(),
			PropValue::Str(method.as_str().to_owned()),
		);
		self
	}

	/// Sets a `Form`'s encoding type (`enctype`).
	#[must_use]
	pub fn enctype(mut self, enctype: crate::FormEnctype) -> Self {
		self.props.extra.insert(
			NativeProps::FORM_ENCTYPE.to_owned(),
			PropValue::Str(enctype.as_str().to_owned()),
		);
		self
	}

	/// Disables native browser constraint validation (`novalidate`) on a `Form`.
	#[inline]
	#[must_use]
	pub fn novalidate(mut self, novalidate: bool) -> Self {
		self.set_extra_bool(NativeProps::FORM_NOVALIDATE, novalidate);
		self
	}

	/// Appends a single `(value, label)` choice to a [`Select`](crate::components::Select).
	#[inline]
	#[must_use]
	pub fn option(mut self, value: impl Into<String>, label: impl Into<String>) -> Self {
		self.push_option(crate::SelectOption::new(value.into(), label.into()));
		self
	}

	/// Appends a configured [`SelectOption`](crate::SelectOption) (supporting
	/// `group` and `disabled`) to a [`Select`](crate::components::Select).
	#[inline]
	#[must_use]
	pub fn option_item(mut self, option: crate::SelectOption) -> Self {
		self.push_option(option);
		self
	}

	#[inline(never)]
	fn push_option(&mut self, option: crate::SelectOption) {
		self.props
			.select_options
			.get_or_insert_with(Vec::new)
			.push(option);
	}

	/// Replaces or appends choices on a [`Select`](crate::components::Select)
	/// from an iterator of [`SelectOption`](crate::SelectOption).
	#[inline]
	#[must_use]
	pub fn options<I>(mut self, options: I) -> Self
	where
		I: IntoIterator<Item = crate::SelectOption>,
	{
		let mut iter = options.into_iter();
		self.extend_options(&mut iter);
		self
	}

	#[inline(never)]
	fn extend_options(&mut self, options: &mut dyn Iterator<Item = crate::SelectOption>) {
		self.props
			.select_options
			.get_or_insert_with(Vec::new)
			.extend(options);
	}

	/// Allows multiple selections on a [`Select`](crate::components::Select)
	/// (`multiple` HTML attribute).
	#[inline]
	#[must_use]
	pub fn multiple(mut self, multiple: bool) -> Self {
		self.set_extra_bool(NativeProps::MULTIPLE, multiple);
		self
	}

	/// Replaces a `Text`'s content with styled runs that flow and wrap as one
	/// paragraph, such as syntax-highlighted code or a bold word in a
	/// sentence.
	///
	/// The joined runs become the text too, so layout, accessibility, and
	/// backends that draw one style per label see the same characters.
	#[inline]
	#[must_use]
	pub fn spans<I>(mut self, spans: I) -> Self
	where
		I: IntoIterator,
		I::Item: Into<crate::TextSpan>,
	{
		let mut iter = spans.into_iter().map(Into::into);
		self.set_spans(&mut iter);
		self
	}

	#[inline(never)]
	fn set_spans(&mut self, spans: &mut dyn Iterator<Item = crate::TextSpan>) {
		let spans: Vec<crate::TextSpan> = spans.collect();
		self.props.text = Some(spans.iter().map(|span| span.text.as_str()).collect());
		self.props.spans = Some(spans);
	}

	/// Asks for keyboard focus while `focused` is true: after each commit,
	/// the platform moves focus to this widget if it is not already there,
	/// the way a controlled value overrides what the user typed. Keep it true
	/// on one widget at a time, such as a chat prompt, and move it to a
	/// dialog's search field while the dialog is open.
	#[must_use]
	pub fn focused(mut self, focused: bool) -> Self {
		self.props.focused = Some(focused);
		self
	}

	/// Moves keyboard focus here once each time `request` is
	/// [requested](crate::FocusRequest::request), after the commit that
	/// follows. Between requests focus is left alone, so the person can move
	/// on; use [`focused`](Self::focused) for a widget that should hold focus
	/// for as long as a condition is true.
	///
	/// ```
	/// use leptoskit_native::FocusRequest;
	/// use leptoskit_native::components::TextInput;
	///
	/// # leptoskit_native::reactive::Owner::new().with(|| {
	/// let to_code = FocusRequest::new();
	/// let field = TextInput().aria_label("Code").focus_on(&to_code);
	/// assert_eq!(field.props.focus_request, None);
	///
	/// // Later, in a handler: the next build carries the request.
	/// to_code.request();
	/// let field = TextInput().aria_label("Code").focus_on(&to_code);
	/// assert!(field.props.focus_request.is_some());
	/// # });
	/// ```
	#[inline]
	#[must_use]
	pub fn focus_on(mut self, request: impl std::borrow::Borrow<crate::FocusRequest>) -> Self {
		self.set_focus_on(request.borrow());
		self
	}

	#[inline(never)]
	fn set_focus_on(&mut self, request: &crate::FocusRequest) {
		self.ask_for_focus(request.serial());
	}

	/// The latest of several requests counts.
	fn ask_for_focus(&mut self, serial: Option<u64>) {
		if serial > self.props.focus_request {
			self.props.focus_request = serial;
		}
	}

	/// Scrolls this element into view once each time `reveal` is
	/// [requested](crate::Reveal::request), after the commit that follows:
	/// the nearest `ScrollView` around it scrolls, or the page on the web.
	/// `align` says where the element ends up. Between requests the person
	/// scrolls freely.
	///
	/// ```
	/// use leptoskit_native::Reveal;
	/// use leptoskit_native::ScrollAlign;
	/// use leptoskit_native::components::Text;
	///
	/// # leptoskit_native::reactive::Owner::new().with(|| {
	/// let to_notice = Reveal::new();
	/// let notice = Text("Saved.").reveal_on(&to_notice, ScrollAlign::Nearest);
	/// assert_eq!(notice.props.reveal, None);
	///
	/// // Later, in a handler: the next build carries the request.
	/// to_notice.request();
	/// let notice = Text("Saved.").reveal_on(&to_notice, ScrollAlign::Nearest);
	/// assert_eq!(notice.props.reveal.unwrap().align, ScrollAlign::Nearest);
	/// # });
	/// ```
	#[inline]
	#[must_use]
	pub fn reveal_on(
		mut self,
		reveal: impl std::borrow::Borrow<crate::Reveal>,
		align: crate::ScrollAlign,
	) -> Self {
		self.set_reveal_on(reveal.borrow(), align);
		self
	}

	#[inline(never)]
	fn set_reveal_on(&mut self, reveal: &crate::Reveal, align: crate::ScrollAlign) {
		self.props.reveal = reveal
			.serial()
			.map(|serial| crate::RevealRequest { serial, align });
	}

	/// Scrolls a scroll view's content to `offset` whenever the offset
	/// changes, like a feed that follows a live position or a "back to top"
	/// button. Between changes the person scrolls freely; the view's
	/// [`Scroll`](NativeEventSlot::Scroll) events report where it ends up,
	/// including after this offset is applied, so to scroll back to a place
	/// you set before, keep the reported offset in state and set the target
	/// again from it.
	///
	/// ```
	/// use leptoskit_native::ScrollOffset;
	/// use leptoskit_native::components::ScrollView;
	///
	/// // Jump to the top, or glide to the second screen.
	/// let top = ScrollView().scroll_offset(ScrollOffset::new(0.0, 0.0));
	/// let next = ScrollView().scroll_offset(ScrollOffset::new(0.0, 800.0).animated());
	/// ```
	///
	/// Only scroll views move; on any other element the offset does nothing.
	#[must_use]
	pub fn scroll_offset(mut self, offset: ScrollOffset) -> Self {
		self.props.scroll_offset = Some(offset);
		self
	}

	/// Sets the hint shown when a text input is empty.
	#[inline]
	#[must_use]
	pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
		self.set_placeholder(placeholder.into());
		self
	}

	#[inline(never)]
	fn set_placeholder(&mut self, placeholder: String) {
		self.props.placeholder = Some(placeholder);
	}

	/// What a browser may suggest for a `TextInput` or `PasswordInput`, as
	/// HTML's `autocomplete`: `email`, `current-password`, `new-password`,
	/// or `username webauthn` to offer saved passkeys in the field's
	/// suggestions. Native platforms give password managers the same hint
	/// for `username`, `email`, `current-password`, and `new-password`.
	#[inline]
	#[must_use]
	pub fn autocomplete(mut self, hint: impl Into<String>) -> Self {
		self.set_autocomplete(hint.into());
		self
	}

	#[inline(never)]
	fn set_autocomplete(&mut self, hint: String) {
		self.props.autocomplete = Some(hint);
	}

	/// Which keyboard a `TextInput` asks its platform for: `Text` (the
	/// default), `Email`, `Number`, `Decimal`, `Phone`, `Url`, or `Search`;
	/// or `Date`, `Time`, or `DateTime` for a date or time field.
	///
	/// The web gets a matching `type` (`email`, `tel`, `url`, `search`,
	/// `date`, `time`, `datetime-local`) or, where HTML has no type, an
	/// `inputmode` (`numeric`, `decimal`). iOS and Android shape their
	/// keyboards; GTK hints at the field's purpose. macOS has no touch
	/// keyboard, so the prop does nothing there.
	///
	/// A date or time field without a placeholder takes its format as one,
	/// such as `YYYY-MM-DD`, which every platform without a picker shows;
	/// a [`placeholder`](Self::placeholder) of your own replaces it. Bound it
	/// with [`min`](Self::min) and [`max`](Self::max), and check its value
	/// with [`Keyboard::check`].
	///
	/// ```
	/// use leptoskit_native::Keyboard;
	/// use leptoskit_native::components::TextInput;
	///
	/// let email = TextInput().keyboard(Keyboard::Email);
	/// let when = TextInput().keyboard(Keyboard::DateTime);
	/// assert_eq!(when.props.placeholder.as_deref(), Some("YYYY-MM-DDTHH:MM"));
	/// ```
	#[must_use]
	pub fn keyboard(mut self, keyboard: Keyboard) -> Self {
		self.props.keyboard = Some(keyboard);

		if self.props.placeholder.is_none()
			&& let Some(format) = keyboard.date_time_format()
		{
			self.props.placeholder = Some(format.to_owned());
		}

		self
	}

	/// The earliest value a date or time field offers, in the field's own
	/// format: `2026-12-02` for a [`Keyboard::Date`], `09:00` for a
	/// [`Keyboard::Time`], `2026-12-02T09:00` for a [`Keyboard::DateTime`].
	///
	/// The web passes it to the browser's picker as `min`. Other platforms
	/// show a text field and don't enforce it, so check the value with
	/// [`Keyboard::check`] everywhere. A bound in another shape, or on any
	/// other keyboard, is ignored.
	///
	/// ```
	/// use leptoskit_native::Keyboard;
	/// use leptoskit_native::components::TextInput;
	///
	/// let when = TextInput()
	/// 	.keyboard(Keyboard::DateTime)
	/// 	.min("2026-12-02T09:00")
	/// 	.max("2026-12-31T23:59");
	/// assert_eq!(when.props.min(), Some("2026-12-02T09:00"));
	/// ```
	#[inline]
	#[must_use]
	pub fn min(mut self, min: impl Into<String>) -> Self {
		self.set_extra_str(NativeProps::MIN, min.into());
		self
	}

	/// The latest value a date, time, or numeric field offers. It works as
	/// [`min`](Self::min) does, and the web passes it as `max`.
	#[inline]
	#[must_use]
	pub fn max(mut self, max: impl Into<String>) -> Self {
		self.set_extra_str(NativeProps::MAX, max.into());
		self
	}

	/// The step increment of a numeric or date/time field (for example `"1"`,
	/// `"0.01"`, or `"any"`). On web this emits the HTML `step` attribute; in
	/// terminal and stepper controls it controls arrow-key stepping.
	#[inline]
	#[must_use]
	pub fn step(mut self, step: impl Into<String>) -> Self {
		self.set_extra_str(NativeProps::STEP, step.into());
		self
	}

	/// The accepted file MIME types or filename extensions for a `FileInput`
	/// (for example `"image/*"` or `".pdf,.csv"`). On web this emits the HTML
	/// `accept` attribute.
	#[inline]
	#[must_use]
	pub fn accept(mut self, accept: impl Into<String>) -> Self {
		self.set_extra_str(NativeProps::ACCEPT, accept.into());
		self
	}

	/// Whether a `TextInput` refuses edits but stays selectable and
	/// copyable. Also announced as `aria-readonly`; an explicit
	/// [`aria_read_only`](Self::aria_read_only) overrides it.
	///
	/// This is not [`enabled`](Self::enabled): a disabled field is grayed
	/// out of the tab order entirely, while a read-only one keeps focus,
	/// selection, and copy.
	///
	/// ```
	/// use leptoskit_native::components::TextInput;
	///
	/// let frozen = TextInput().read_only(true);
	/// ```
	#[must_use]
	pub fn read_only(mut self, read_only: bool) -> Self {
		self.props.read_only = Some(read_only);
		self
	}

	/// The longest value a `TextInput` accepts, in characters. Typing past
	/// it inserts nothing, the way HTML's `maxlength` behaves; the platform
	/// that cannot stop insertion truncates what it reports.
	///
	/// ```
	/// use leptoskit_native::components::TextInput;
	///
	/// let short = TextInput().max_length(9);
	/// ```
	#[must_use]
	pub fn max_length(mut self, max_length: usize) -> Self {
		self.props.max_length = Some(max_length);
		self
	}

	/// How typing is capitalized in a `TextInput`: `None`, `Words`,
	/// `Sentences`, or `Characters`. The keyboards that support it apply the
	/// rule to what the person types; text the application sets is never
	/// rewritten.
	///
	/// ```
	/// use leptoskit_native::Capitalize;
	/// use leptoskit_native::components::TextInput;
	///
	/// let shouty = TextInput().capitalize(Capitalize::Characters);
	/// ```
	#[must_use]
	pub fn capitalize(mut self, capitalize: Capitalize) -> Self {
		self.props.capitalize = Some(capitalize);
		self
	}

	/// Shows a material behind the element's content: whatever is behind
	/// the element, blurred and brightened, or the platform's own glass.
	/// Give the element a background colour as well, translucent for frost,
	/// so it still reads on platforms that draw no backdrop. See
	/// [`Backdrop`](crate::Backdrop) for what each platform draws.
	///
	/// ```
	/// use leptoskit_native::Backdrop;
	/// use leptoskit_native::components::View;
	///
	/// let sidebar = View()
	/// 	.class("rounded-3xl bg-white/40")
	/// 	.backdrop(Backdrop::glass().blur(16.0));
	/// ```
	#[must_use]
	pub fn backdrop(mut self, backdrop: crate::Backdrop) -> Self {
		self.props.backdrop = Some(backdrop);
		self
	}

	/// Whether a `TextInput` corrects spelling while typing. `false` turns
	/// off suggestions and spelling marks; leaving it unset (or `true`)
	/// keeps the platform's default.
	///
	/// ```
	/// use leptoskit_native::components::TextInput;
	///
	/// let literal = TextInput().autocorrect(false);
	/// ```
	#[must_use]
	pub fn autocorrect(mut self, autocorrect: bool) -> Self {
		self.props.autocorrect = Some(autocorrect);
		self
	}

	/// What a `TextInput`'s return key is named: `Done` (the default),
	/// `Go`, `Next`, `Search`, or `Send`. The platforms that draw a return
	/// key name it; the web forwards it as `enterkeyhint`. A platform
	/// without one, such as macOS, ignores it.
	///
	/// ```
	/// use leptoskit_native::SubmitLabel;
	/// use leptoskit_native::components::TextInput;
	///
	/// let search = TextInput().submit_label(SubmitLabel::Go);
	/// ```
	#[must_use]
	pub fn submit_label(mut self, submit_label: SubmitLabel) -> Self {
		self.props.submit_label = Some(submit_label);
		self
	}

	/// Sets an image's source, understood by the platform backend.
	#[inline]
	#[must_use]
	pub fn source(mut self, source: impl Into<String>) -> Self {
		self.set_source(source.into());
		self
	}

	#[inline(never)]
	fn set_source(&mut self, source: String) {
		self.props.source = Some(source);
	}

	/// Sets whether a switch, checkbox, or radio option is on.
	#[must_use]
	pub fn checked(mut self, checked: bool) -> Self {
		self.props.checked = Some(checked);
		self
	}

	/// Sets the group a radio option belongs to.
	#[must_use]
	pub fn radio_group(mut self, group: RadioGroup) -> Self {
		self.props.radio_group = Some(group);
		self
	}

	/// Sets a slider's value and step grid.
	#[must_use]
	pub fn slider(mut self, state: SliderState) -> Self {
		self.props.slider = Some(state);
		self
	}

	/// Sets a progress indicator's progress.
	#[must_use]
	pub fn progress(mut self, progress: Progress) -> Self {
		self.props.progress = Some(progress);
		self
	}

	/// Sets whether an activity indicator is animating.
	#[must_use]
	pub fn running(mut self, running: bool) -> Self {
		self.props.running = Some(running);
		self
	}

	/// Appends a path to a `Vector`'s drawing, painted over earlier paths.
	#[must_use]
	pub fn path(mut self, path: VectorPath) -> Self {
		self.drawing_mut().push(path);
		self
	}

	/// Appends several paths to a `Vector`'s drawing, in painting order.
	#[inline]
	#[must_use]
	pub fn paths(mut self, paths: impl IntoIterator<Item = VectorPath>) -> Self {
		let mut iter = paths.into_iter();
		self.extend_paths(&mut iter);
		self
	}

	#[inline(never)]
	fn extend_paths(&mut self, paths: &mut dyn Iterator<Item = VectorPath>) {
		let drawing = self.drawing_mut();

		for path in paths {
			drawing.push(path);
		}
	}

	/// Replaces a `Vector`'s coordinate space.
	#[must_use]
	pub fn view_box(mut self, view_box: ViewBox) -> Self {
		self.drawing_mut().set_view_box(view_box);
		self
	}

	/// Sets how a `Vector`'s view box maps onto its frame.
	#[must_use]
	pub fn scaling(mut self, scaling: VectorScaling) -> Self {
		self.drawing_mut().set_scaling(scaling);
		self
	}

	/// Sets where a fitted or filled `Vector` drawing sits in its frame.
	#[must_use]
	pub fn align(mut self, alignment: VectorAlignment) -> Self {
		self.drawing_mut().set_alignment(alignment);
		self
	}

	/// Replaces a `Vector`'s whole drawing, such as one imported from an SVG
	/// document. Sharing one drawing between elements copies a pointer.
	#[must_use]
	pub fn drawing(mut self, drawing: Drawing) -> Self {
		*self.drawing_mut() = drawing;
		self
	}

	/// The drawing of a `Vector` element; any other kind has no drawing to
	/// edit.
	fn drawing_mut(&mut self) -> &mut Drawing {
		assert!(
			self.kind == NativeKind::Vector,
			"paths, view boxes, and scaling apply only to Vector elements, not {}",
			self.kind
		);
		self.props.drawing.get_or_insert_with(Drawing::default)
	}

	/// Sets the background color.
	#[inline]
	#[must_use]
	pub fn background(self, color: impl IntoBackground) -> Self {
		color.into_background(self)
	}

	/// Sets the foreground (text) color.
	#[must_use]
	pub fn color(mut self, color: Color) -> Self {
		self.props.color = Some(color);
		self
	}

	/// Rounds the corners, clipping the content to the rounded shape.
	#[must_use]
	pub fn corner_radius(mut self, radius: f32) -> Self {
		self.props.corner_radius = Some(radius);
		self
	}

	/// Rounds each corner independently (top-left, top-right, bottom-right,
	/// bottom-left), taking precedence over [`corner_radius`](Self::corner_radius).
	#[must_use]
	pub fn corner_radii(mut self, radii: crate::CornerRadii) -> Self {
		self.props.corner_radii = Some(radii);
		self
	}

	/// Draws an elevation drop shadow behind the widget.
	#[must_use]
	pub fn box_shadow(mut self, shadow: crate::BoxShadow) -> Self {
		self.props.box_shadow = Some(shadow);
		self
	}

	/// Sets the stacking order (`z-index`) among sibling widgets.
	#[must_use]
	pub fn z_index(mut self, z: i32) -> Self {
		let clamped = z.clamp(-100_000, 100_000);
		self.style.z_index = Some(clamped);
		self.props.z_index = Some(clamped);
		self
	}

	/// Draws a border stroke of the given width and color.
	///
	/// The stroke is visual only; set the style's `border` as well when it
	/// should take layout space.
	#[must_use]
	pub fn border(mut self, width: f32, color: Color) -> Self {
		self.props.border_width = Some(width);
		self.props.border_color = Some(color);
		self
	}

	/// Sets the opacity of the widget and its content.
	#[must_use]
	pub fn opacity(mut self, opacity: f32) -> Self {
		self.props.opacity = Some(opacity);
		self
	}

	/// Moves, scales, or rotates the widget's drawing around its center,
	/// without moving anything else. Combine it with
	/// [`transition`](Self::transition) to animate the change.
	///
	/// ```
	/// use leptoskit_native::Transform;
	/// use leptoskit_native::components::View;
	///
	/// let tilted = View().transform(Transform::rotate(-3.0).scaled(1.05, 1.05));
	/// # let _ = tilted;
	/// ```
	#[must_use]
	pub fn transform(mut self, transform: crate::Transform) -> Self {
		self.props.transform = Some(transform);
		self
	}

	/// Animates changes to this widget's opacity, transform, and colors
	/// instead of jumping, as Tailwind's `transition` class does. The
	/// platform runs the animation; the app commits the new value once.
	///
	/// ```
	/// use leptoskit_native::animation::Spring;
	/// use leptoskit_native::animation::Transition;
	/// use leptoskit_native::components::View;
	///
	/// let open = true;
	/// let panel = View()
	/// 	.opacity(if open { 1.0 } else { 0.0 })
	/// 	.transition(Transition::spring(Spring::SNAPPY));
	/// # let _ = panel;
	/// ```
	#[must_use]
	pub fn transition(mut self, transition: crate::animation::Transition) -> Self {
		self.props.animation_mut().transition = Some(transition);
		self
	}

	/// Plays a keyframe sequence while the widget is shown, such as
	/// [`Keyframes::spin`](crate::animation::Keyframes::spin).
	#[must_use]
	pub fn keyframes(mut self, keyframes: crate::animation::Keyframes) -> Self {
		self.props.animation_mut().keyframes = Some(keyframes);
		self
	}

	/// Animates the widget in when it is added, from the look `presence`
	/// describes to its own.
	#[must_use]
	pub fn entering(mut self, presence: crate::animation::Presence) -> Self {
		self.props.animation_mut().entering = Some(presence);
		self
	}

	/// Animates the widget out when it is removed, from its own look to the
	/// one `presence` describes. The platform keeps drawing it until the
	/// animation ends.
	#[must_use]
	pub fn exiting(mut self, presence: crate::animation::Presence) -> Self {
		self.props.animation_mut().exiting = Some(presence);
		self
	}

	/// Animates the widget to its new position and size when layout moves
	/// or resizes it, instead of jumping.
	#[must_use]
	pub fn layout_transition(mut self, curve: crate::animation::Curve) -> Self {
		self.props.animation_mut().layout = Some(curve);
		self
	}

	/// Moves the element as `motion` describes: into place when it appears,
	/// or with scrolling. See [`crate::motion`].
	///
	/// ```
	/// use leptoskit_native::components::Text;
	/// use leptoskit_native::motion::Motion;
	/// use leptoskit_native::motion::Pose;
	/// use leptoskit_native::motion::ViewRange;
	///
	/// // Slides up into place as it scrolls into view.
	/// let line = Text("Every screen.")
	/// 	.motion(Motion::enter(Pose::new().y(32.0).opacity(0.0)).in_view(ViewRange::entry()));
	/// ```
	///
	/// The web plays it with CSS, and shows the element at rest at once to
	/// people who ask for reduced motion. Native platforms show the element
	/// at rest.
	#[must_use]
	pub fn motion(mut self, motion: crate::motion::Motion) -> Self {
		self.motion_props().motion = Some(motion);
		self
	}

	/// Names this element's passage through the viewport, so descendants
	/// can follow it with [`Motion::follow`](crate::motion::Motion::follow).
	///
	/// A tall container with a sticky child makes a stage: the child stays
	/// in view while the container scrolls past, and everything following
	/// the container's timeline moves with the scroll. Names are made of
	/// ASCII letters, digits, `-`, and `_`; other characters become `-`.
	#[inline]
	#[must_use]
	pub fn timeline(mut self, name: impl Into<String>) -> Self {
		self.set_timeline(name.into());
		self
	}

	#[inline(never)]
	fn set_timeline(&mut self, name: String) {
		self.motion_props().timeline = Some(name);
	}

	/// Starts each child's timed motion `step` later than the one before,
	/// so a list arrives one item after another. Motions that scrolling
	/// drives keep their own ranges.
	#[must_use]
	pub fn stagger(mut self, step: std::time::Duration) -> Self {
		self.motion_props().stagger = Some(step);
		self
	}

	fn motion_props(&mut self) -> &mut crate::motion::MotionProps {
		self.props.motion.get_or_insert_with(Box::default)
	}

	/// Sets the font size and weight.
	#[inline]
	#[must_use]
	pub fn font(mut self, size: f32, weight: FontWeight) -> Self {
		self.props.font_size = Some(size);
		self.props.font_weight = Some(weight);
		self
	}

	/// Sets the height of each line of text, which descendants inherit.
	#[inline]
	#[must_use]
	pub fn line_height(mut self, line_height: crate::LineHeight) -> Self {
		self.props.line_height = Some(line_height);
		self
	}

	/// Sets the horizontal text alignment.
	#[inline]
	#[must_use]
	pub fn text_align(mut self, align: TextAlign) -> Self {
		self.props.text_align = Some(align);
		self
	}

	/// Appends a child.
	///
	/// A `Text` or `Button` takes plain text children (unstyled `Text`
	/// elements with no children or handlers) as more of its content, so
	/// `Text("Count: ").child(Text("3"))` reads "Count: 3".
	#[inline]
	#[must_use]
	pub fn child(mut self, child: Element) -> Self {
		self.push_child(child);
		self
	}

	/// Appends every child, joining plain text into a `Text` or `Button` as
	/// [`Self::child`] does.
	#[inline]
	#[must_use]
	pub fn children(mut self, children: impl IntoIterator<Item = Element>) -> Self {
		let mut iter = children.into_iter();
		self.extend_children(&mut iter);
		self
	}

	#[inline(never)]
	fn extend_children(&mut self, children: &mut dyn Iterator<Item = Element>) {
		if matches!(self.kind, NativeKind::Text | NativeKind::Button) {
			for child in children {
				self.push_child_text_or_button(child);
			}
		} else {
			// Elements are large, so each move costs: extending writes every
			// child straight into the list, reserved once, instead of moving
			// it through a push.
			self.children.extend(children);
		}
	}

	#[inline]
	fn push_child(&mut self, child: Element) {
		if matches!(self.kind, NativeKind::Text | NativeKind::Button) {
			self.push_child_text_or_button(child);
		} else {
			self.children.push(child);
		}
	}

	#[cold]
	#[inline(never)]
	fn push_child_text_or_button(&mut self, child: Element) {
		if child.is_plain_text() {
			let text = child.props.text.unwrap_or_default();
			self.props.text.get_or_insert_default().push_str(&text);
		} else {
			self.children.push(child);
		}
	}

	/// Whether this is text with nothing but its content: no style, classes,
	/// props, children, or handlers.
	fn is_plain_text(&self) -> bool {
		self.kind == NativeKind::Text
			&& self.children.is_empty()
			&& self.handlers().is_empty()
			&& self.attached_gesture().is_none()
			&& self.classes.is_empty()
			&& self.style.is_default()
			&& has_no_props_other_than_text(&self.props)
	}

	/// Registers a handler for one event slot.
	#[inline]
	#[must_use]
	pub fn on(
		mut self,
		slot: NativeEventSlot,
		handler: impl Fn(&NativeEvent) -> crate::props::EventOutcome + Send + Sync + 'static,
	) -> Self {
		self.push_handler(slot, Arc::new(handler));
		self
	}

	#[inline(never)]
	fn push_handler(&mut self, event: NativeEventSlot, handler: EventHandler) {
		self.extras_mut()
			.handlers
			.push(HandlerEntry { event, handler });
	}

	/// Registers a press handler, the most common case.
	#[inline]
	#[must_use]
	pub fn on_press(mut self, handler: impl Fn() + Send + Sync + 'static) -> Self {
		self.push_handler(
			NativeEventSlot::Press,
			Arc::new(move |_| {
				handler();
				crate::props::EventOutcome::Handled
			}),
		);
		self
	}

	/// Handles a request to close a `Modal` or `Popover`: Escape, a press
	/// outside it, Android's Back, or a swipe down on an iOS sheet.
	///
	/// The overlay does not close itself. Set the state it is built from,
	/// and the next build closes it; leave the state alone to refuse, as
	/// while a form inside is saving. An overlay with no handler cannot be
	/// dismissed this way, only by something inside it.
	#[inline]
	#[must_use]
	pub fn on_dismiss(mut self, handler: impl Fn() + Send + Sync + 'static) -> Self {
		self.push_handler(
			NativeEventSlot::Dismiss,
			Arc::new(move |event| match event {
				NativeEvent::Dismiss => {
					handler();
					crate::EventOutcome::Handled
				}
				_ => crate::EventOutcome::Unhandled,
			}),
		);
		self
	}

	/// Sets whether a `Modal` or `Popover` is showing, as the `open`
	/// attribute of their `view!` tags does: `<Modal open=confirming>`.
	#[must_use]
	pub fn open(mut self, open: bool) -> Self {
		self.props.overlay.get_or_insert_default().open = open;
		self
	}

	/// Names the element a `Popover` hangs from, by `id`, as the `anchor`
	/// attribute of its `view!` tag does: `<Popover anchor="me" open=shown>`.
	#[inline]
	#[must_use]
	pub fn anchor(mut self, id: impl Into<String>) -> Self {
		self.set_anchor(id.into());
		self
	}

	#[inline(never)]
	fn set_anchor(&mut self, id: String) {
		self.props.overlay.get_or_insert_default().anchor = Some(id);
	}

	/// Names the element inside a `Modal` or `Popover` that takes focus
	/// when it opens, by `id`. Without one, the first focusable element
	/// inside does. Pick the safe choice in a confirmation: "Keep it", not
	/// "Delete".
	///
	/// A `Popover` can name an element outside it, which then has focus while
	/// the popover is open: the field above a list of suggestions.
	#[inline]
	#[must_use]
	pub fn initial_focus(mut self, id: impl Into<String>) -> Self {
		self.set_initial_focus(id.into());
		self
	}

	#[inline(never)]
	fn set_initial_focus(&mut self, id: String) {
		self.props.overlay.get_or_insert_default().initial_focus = Some(id);
	}

	/// Sets which side of its anchor a `Popover` opens on.
	#[must_use]
	pub fn placement(mut self, placement: crate::Placement) -> Self {
		self.props.overlay.get_or_insert_default().placement = placement;
		self
	}

	/// Handles key presses while focus is inside this element, before the
	/// focused widget acts on them. Return [`EventOutcome::Handled`] to keep
	/// the key from the widget: a root view that takes ctrl+p for a command
	/// palette while a text field is focused.
	///
	/// [`EventOutcome::Handled`]: crate::EventOutcome::Handled
	#[inline]
	#[must_use]
	pub fn on_key(
		mut self,
		handler: impl Fn(&crate::KeyPress) -> crate::EventOutcome + Send + Sync + 'static,
	) -> Self {
		self.push_handler(
			NativeEventSlot::Key,
			Arc::new(move |event| match event {
				NativeEvent::Key(key) => handler(key),
				_ => crate::EventOutcome::Unhandled,
			}),
		);
		self
	}

	/// Handles an editable field's new value.
	#[inline]
	#[must_use]
	pub fn on_change(mut self, handler: impl Fn(&str) + Send + Sync + 'static) -> Self {
		self.push_handler(
			NativeEventSlot::Change,
			Arc::new(move |event| {
				if let NativeEvent::Change { value } = event {
					handler(value);
				}

				crate::props::EventOutcome::Handled
			}),
		);
		self
	}

	/// Handles form submission (or pressing Enter in a text field).
	///
	/// On the web, attaching `on_submit` to a [`Form`](crate::components::Form)
	/// calls `preventDefault()` so the submission stays in-app; leaving it unset
	/// lets the browser perform a native HTTP form post.
	#[inline]
	#[must_use]
	pub fn on_submit(mut self, handler: impl Fn() + Send + Sync + 'static) -> Self {
		self.push_handler(
			NativeEventSlot::Submit,
			Arc::new(move |event| {
				if matches!(event, NativeEvent::Submit { .. }) {
					handler();
				}

				crate::props::EventOutcome::Handled
			}),
		);
		self
	}

	/// Runs `handler` when focus comes to this element or to one inside it,
	/// whether the person moves it or your app does.
	///
	/// The elements around this one hear of it too. When focus goes from one
	/// control inside this element to another, `on_blur` runs for the first
	/// and `on_focus` for the second.
	///
	/// ```
	/// use leptoskit_native::components::TextInput;
	/// use leptoskit_native::components::View;
	/// use leptoskit_reactive::RwSignal;
	/// use leptoskit_reactive::Set;
	///
	/// fn search(focused: RwSignal<bool>) -> leptoskit_native::Element {
	/// 	View().child(
	/// 		TextInput()
	/// 			.aria_label("Search")
	/// 			.on_focus(move || focused.set(true))
	/// 			.on_blur(move || focused.set(false)),
	/// 	)
	/// }
	/// ```
	#[inline]
	#[must_use]
	pub fn on_focus(self, handler: impl Fn() + Send + Sync + 'static) -> Self {
		self.on(NativeEventSlot::Focus, move |_| {
			handler();
			crate::props::EventOutcome::Unhandled
		})
	}

	/// Runs `handler` when focus leaves this element or one inside it: see
	/// [`on_focus`](Self::on_focus). A field that checks what was typed does
	/// it here, once the person is done with it.
	#[inline]
	#[must_use]
	pub fn on_blur(self, handler: impl Fn() + Send + Sync + 'static) -> Self {
		self.on(NativeEventSlot::Blur, move |_| {
			handler();
			crate::props::EventOutcome::Unhandled
		})
	}

	/// Handles a boolean control's proposed checked state.
	#[inline]
	#[must_use]
	pub fn on_toggle(mut self, handler: impl Fn(bool) + Send + Sync + 'static) -> Self {
		self.push_handler(
			NativeEventSlot::Toggle,
			Arc::new(move |event| {
				if let NativeEvent::Toggle { checked } = event {
					handler(*checked);
				}

				crate::props::EventOutcome::Handled
			}),
		);
		self
	}

	/// Handles a slider's proposed value on its configured step grid.
	#[inline]
	#[must_use]
	pub fn on_value_change(mut self, handler: impl Fn(f64) + Send + Sync + 'static) -> Self {
		self.push_handler(
			NativeEventSlot::ValueChange,
			Arc::new(move |event| {
				if let NativeEvent::ValueChange { value } = event {
					handler(*value);
				}

				crate::props::EventOutcome::Handled
			}),
		);
		self
	}

	/// Handles raw pointer down, move, up, and cancel events.
	#[inline]
	#[must_use]
	pub fn on_pointer(
		mut self,
		handler: impl Fn(&crate::PointerEvent) -> crate::EventOutcome + Send + Sync + 'static,
	) -> Self {
		self.push_handler(
			NativeEventSlot::Pointer,
			Arc::new(move |event| match event {
				NativeEvent::Pointer(pointer) => handler(pointer),
				_ => crate::EventOutcome::Unhandled,
			}),
		);
		self
	}

	/// Handles pointer enter (`true`) and leave (`false`) transitions.
	#[inline]
	#[must_use]
	pub fn on_hover(mut self, handler: impl Fn(bool) + Send + Sync + 'static) -> Self {
		self.props.tracks_hover = Some(crate::HoverTracking::Handler);
		self.push_handler(
			NativeEventSlot::Hover,
			Arc::new(move |event| {
				if let NativeEvent::Hover { entered } = event {
					handler(*entered);
				}

				crate::props::EventOutcome::Handled
			}),
		);
		self
	}

	/// Handles mouse wheel or trackpad scroll delta events.
	#[inline]
	#[must_use]
	pub fn on_wheel(
		mut self,
		handler: impl Fn(&crate::WheelEvent) -> crate::EventOutcome + Send + Sync + 'static,
	) -> Self {
		self.push_handler(
			NativeEventSlot::Wheel,
			Arc::new(move |event| match event {
				NativeEvent::Wheel(wheel) => handler(wheel),
				_ => crate::EventOutcome::Unhandled,
			}),
		);
		self
	}

	/// Handles secondary click / context-menu requests at `(x, y)` in viewport
	/// layout units. Return [`EventOutcome::Handled`](crate::EventOutcome::Handled)
	/// to suppress the default platform context menu.
	#[inline]
	#[must_use]
	pub fn on_context_menu(
		mut self,
		handler: impl Fn(f32, f32) -> crate::EventOutcome + Send + Sync + 'static,
	) -> Self {
		self.props.tracks_context_menu = Some(true);
		self.push_handler(
			NativeEventSlot::ContextMenu,
			Arc::new(move |event| match event {
				NativeEvent::ContextMenu { x, y } => handler(*x, *y),
				_ => crate::EventOutcome::Unhandled,
			}),
		);
		self
	}

	/// Runs whenever this element's laid-out rectangle changes.
	#[inline]
	#[must_use]
	pub fn on_layout(
		mut self,
		handler: impl Fn(crate::LayoutRect) + Send + Sync + 'static,
	) -> Self {
		self.push_handler(
			NativeEventSlot::Layout,
			Arc::new(move |event| {
				if let NativeEvent::Layout(rect) = event {
					handler(*rect);
				}

				crate::props::EventOutcome::Handled
			}),
		);
		self
	}

	#[inline]
	fn extras_mut(&mut self) -> &mut ElementExtras {
		self.extras.get_or_insert_default()
	}

	/// Whether this element owns a deferred reactive region (`For`/`Show`).
	#[doc(hidden)]
	#[inline]
	#[must_use]
	pub fn has_region(&self) -> bool {
		self.extras
			.as_deref()
			.is_some_and(|extras| extras.region.is_some())
	}

	/// The element's deferred reactive region, if any.
	#[cfg(all(feature = "guest", any(target_arch = "wasm32", test)))]
	#[inline]
	pub(crate) fn region(&self) -> Option<&crate::reactive::Region> {
		self.extras
			.as_deref()
			.and_then(|extras| extras.region.as_ref())
	}

	/// Attaches a deferred reactive region to this element.
	#[inline]
	pub(crate) fn set_region(&mut self, region: crate::reactive::Region) {
		self.extras_mut().region = Some(region);
	}

	/// Whether this element has registered a layout-observation callback.
	#[must_use]
	pub fn observes_layout(&self) -> bool {
		self.handlers()
			.iter()
			.any(|entry| entry.event == NativeEventSlot::Layout)
	}

	/// Marks this element as observing layout changes in place (used by hosts
	/// reconstructing wire nodes whose handlers live inside a Wasm guest).
	#[doc(hidden)]
	pub fn observe_layout(&mut self) {
		if !self.observes_layout() {
			self.extras_mut().handlers.push(HandlerEntry {
				event: NativeEventSlot::Layout,
				handler: Arc::new(|_| crate::props::EventOutcome::Handled),
			});
		}
	}

	/// Attaches a host-side gesture recognizer tree in place.
	#[doc(hidden)]
	pub fn set_gesture(&mut self, gesture: crate::gesture::Gesture) {
		self.extras_mut().gesture = Some(Box::new(gesture));
	}

	/// The handlers registered on this element.
	#[doc(hidden)]
	#[must_use]
	pub fn handlers(&self) -> &[HandlerEntry] {
		self.extras
			.as_deref()
			.map_or(&[], |extras| extras.handlers.as_slice())
	}

	/// Removes and returns the deferred reactive region attached to this
	/// element, if any, so renderers that manage regions reactively can
	/// subscribe them without expanding inside the parent effect.
	#[doc(hidden)]
	#[inline]
	pub fn take_region(&mut self) -> Option<crate::reactive::Region> {
		self.extras
			.as_deref_mut()
			.and_then(|extras| extras.region.take())
	}

	/// Assigns the region-derived sibling key unless the element already
	/// carries an explicit [`Element::key`].
	#[doc(hidden)]
	#[inline]
	pub fn apply_region_key(&mut self, key: u64) {
		if self.keying.key().is_none() {
			self.keying = self.keying.with_key(key);
		}
	}

	/// Expands any deferred reactive regions (`For`, `Show`) into concrete
	/// children in place.
	#[doc(hidden)]
	pub fn expand_regions(&mut self) {
		if let Some(region) = self.take_region() {
			self.children = crate::reactive::defer_regions_scope(|| region.render())
				.into_iter()
				.map(|(key, mut child)| {
					child.apply_region_key(key);
					child
				})
				.collect();
		}

		for child in &mut self.children {
			child.expand_regions();
		}
	}

	/// The sibling key assigned via [`Element::key`], if any.
	#[doc(hidden)]
	#[must_use]
	pub const fn element_key(&self) -> Option<u64> {
		match self.keying.key() {
			Some(key) => Some(key.get()),
			None => None,
		}
	}

	/// The memoization hash assigned via [`Element::memo`], if any.
	#[doc(hidden)]
	#[must_use]
	pub fn memo_hash(&self) -> Option<u64> {
		self.memo.map(Memo::hash)
	}

	/// The element as [`memo::keep`](crate::memo::keep) names it, when
	/// [`Element::memo`] built it: a renderer that keeps what it shows hands
	/// it to its next render, which may then skip the build.
	#[must_use]
	pub fn shown_memo(&self) -> Option<crate::memo::Shown> {
		self.memo
			.filter(|memo| !memo.skipped())
			.map(|memo| crate::memo::Shown {
				hash: memo.hash(),
				kind: self.kind,
				keying: self.keying,
			})
	}

	/// Recognizers for pointers that hit this element.
	///
	/// A tap, pan, long press, pinch, rotation, or fling. Compose them with
	/// [`Gesture::simultaneous`](crate::Gesture::simultaneous),
	/// [`Gesture::exclusive`](crate::Gesture::exclusive), or
	/// [`Gesture::race`](crate::Gesture::race). Calling this more than once
	/// keeps every gesture: the later one runs at the same time as the one
	/// already attached.
	///
	/// Android and Linux deliver the pointer into the arena. A drag that wins
	/// claims the pointer so the control underneath does not also click. A tap
	/// does not, so a `Button` still presses. Other platforms keep their
	/// existing press handling until they forward pointer samples.
	#[must_use]
	pub fn gesture(mut self, gesture: crate::gesture::Gesture) -> Self {
		let slot = &mut self.extras_mut().gesture;
		*slot = Some(Box::new(match slot.take() {
			Some(existing) => existing.simultaneous(gesture),
			None => gesture,
		}));
		self
	}

	pub(crate) fn attached_gesture(&self) -> Option<&crate::gesture::Gesture> {
		self.extras
			.as_deref()
			.and_then(|extras| extras.gesture.as_deref())
	}
}

/// Returns `true` when every property in `props` other than `text` is unset,
/// without cloning `NativeProps` or constructing `NativeProps::default()`.
fn has_no_props_other_than_text(props: &NativeProps) -> bool {
	let NativeProps {
		text: _,
		color,
		background,
		enabled,
		corner_radius,
		hidden,
		clip,
		font_size,
		font_weight,
		italic,
		text_align,
		direction,
		rare,
	} = props;

	color.is_none()
		&& background.is_none()
		&& enabled.is_none()
		&& corner_radius.is_none()
		&& hidden.is_none()
		&& clip.is_none()
		&& font_size.is_none()
		&& font_weight.is_none()
		&& italic.is_none()
		&& text_align.is_none()
		&& direction.is_none()
		&& rare
			.get_if_set()
			.is_none_or(|rare| *rare == crate::props::RareProps::EMPTY)
}

#[cfg(all(test, feature = "devtools"))]
mod devtools_tests {
	use super::Element;

	#[test]
	fn constructors_record_the_call_site() {
		let line = line!() + 1;
		let view = Element::view();
		let source = view.source_location().expect("a source location");
		assert_eq!(source.file(), file!());
		assert_eq!(source.line(), line);
	}

	#[test]
	fn components_record_the_call_site() {
		use crate::components::Heading;
		use crate::components::ScrollView;
		use crate::components::Switch;
		use crate::components::View;

		let line = line!() + 1;
		let built = [Switch(true), View(), ScrollView(), Heading(1, "Clips")];

		for element in built {
			let source = element.source_location().expect("a source location");
			assert_eq!(source.file(), file!());
			assert_eq!(source.line(), line);
		}

		// `view!` starts each tag from its builder.
		let line = line!() + 1;
		let tag = View::builder();

		assert_eq!(
			tag.source_location().map(std::panic::Location::line),
			Some(line)
		);
	}

	#[test]
	fn resolved_elements_keep_their_source() {
		use super::StyleContext;

		let view = Element::view();
		let source = view.source_location();
		let resolved = view.resolved(&StyleContext::default());
		assert_eq!(resolved.source_location(), source);
	}
}

impl std::fmt::Debug for HandlerEntry {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("HandlerEntry")
			.field("event", &self.event)
			.finish_non_exhaustive()
	}
}

#[cfg(test)]
mod size_regression_tests {
	use super::*;

	#[test]
	fn element_and_props_stay_compact() {
		let element_size = size_of::<Element>();
		let props_size = size_of::<NativeProps>();
		let style_size = size_of::<crate::LayoutStyle>();

		assert_eq!(style_size, size_of::<usize>());

		#[cfg(target_pointer_width = "64")]
		{
			assert!(
				props_size <= 80,
				"NativeProps grew to {props_size} B (expected <= 80 B on 64-bit)"
			);
			#[cfg(not(feature = "devtools"))]
			assert!(
				element_size <= 168,
				"Element grew to {element_size} B (expected <= 168 B on 64-bit without devtools)"
			);
			#[cfg(feature = "devtools")]
			assert!(
				element_size <= 200,
				"Element grew to {element_size} B (expected <= 200 B on 64-bit with devtools)"
			);
		}

		#[cfg(target_pointer_width = "32")]
		{
			assert!(
				props_size <= 64,
				"NativeProps grew to {props_size} B (expected <= 64 B on 32-bit)"
			);
			#[cfg(not(feature = "devtools"))]
			assert!(
				element_size <= 112,
				"Element grew to {element_size} B (expected <= 112 B on 32-bit without devtools)"
			);
			#[cfg(feature = "devtools")]
			assert!(
				element_size <= 136,
				"Element grew to {element_size} B (expected <= 136 B on 32-bit with devtools)"
			);
		}
	}
}
