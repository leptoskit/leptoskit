//! The surface: owns the shadow tree, diffs new element trees against it,
//! commits mutations to the backend, and dispatches events.

use std::cell::RefCell;
#[cfg(feature = "devtools")]
use std::time::Instant;

#[cfg(feature = "devtools")]
use leptoskit_devtools_protocol::Commit;
use leptoskit_yoga::AvailableSpace;
use leptoskit_yoga::NodeId;
use leptoskit_yoga::Rect;
use leptoskit_yoga::Size;
use leptoskit_yoga::Yoga;

use crate::backend::NativeBackend;
use crate::element::Element;
use crate::element::HandlerEntry;
use crate::props::NativeKind;
use crate::props::NativeProps;
use crate::props::SharedTextMeasurer;
use crate::props::TextStyle;
use crate::text_scale::TextScale;

#[cfg(feature = "devtools")]
mod devtools;
mod events;
mod gestures;
mod layout;
mod measurement;
mod patch;
mod reconcile;
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
mod rive;
mod text_sizes;

#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
pub use rive::RiveEnvironment;
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
pub use rive::RivePresenter;

pub use self::patch::SourcePatch;

/// A committed widget frame, relative to the parent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
	/// The x offset within the parent.
	pub x: f32,
	/// The y offset within the parent.
	pub y: f32,
	/// The border-box width.
	pub width: f32,
	/// The border-box height.
	pub height: f32,
}

/// The width of a scroll view and of what it holds.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SidewaysScroll {
	content: f32,
	view: f32,
}

impl SidewaysScroll {
	/// The offset from the left that shows the right end of the content.
	fn most(self) -> f32 {
		(self.content - self.view).max(0.0)
	}

	/// The offset to give a backend, for one that counts from the right.
	/// The start itself is asked for as the end of the content: a backend
	/// stops there, also one whose scroll bar narrows the view.
	fn left_offset(self, from_right: f32) -> f32 {
		if from_right <= 0.0 && self.most() > 0.0 {
			self.content
		} else {
			(self.most() - from_right).max(0.0)
		}
	}
}

/// A viewport-space box enclosing every point that can hit a node in a
/// subtree: the node's own frame plus, unless it clips or is a `Pressable`,
/// its descendants' boxes. Inert subtrees are [`HitBounds::EMPTY`].
#[derive(Debug, Clone, Copy)]
struct HitBounds {
	left: f32,
	top: f32,
	right: f32,
	bottom: f32,
}

impl HitBounds {
	const EMPTY: Self = Self {
		left: f32::INFINITY,
		top: f32::INFINITY,
		right: f32::NEG_INFINITY,
		bottom: f32::NEG_INFINITY,
	};

	fn union(self, other: Self) -> Self {
		Self {
			left: self.left.min(other.left),
			top: self.top.min(other.top),
			right: self.right.max(other.right),
			bottom: self.bottom.max(other.bottom),
		}
	}

	fn contains(&self, x: f32, y: f32) -> bool {
		x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
	}
}

/// How a container's children are ordered spatially for O(log N) hit testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChildOrder {
	Unordered,
	/// Every child has non-empty subtree bounds and `child[i].bottom <=
	/// child[i+1].top`.
	MonotonicY,
	/// Every child has non-empty subtree bounds and `child[i].right <=
	/// child[i+1].left`.
	MonotonicX,
}

/// What hit testing reads for a committed node, cached by each layout commit
/// so a query touches neither yoga nor the node's props until its subtree
/// bounds contain the point.
#[derive(Debug, Clone, Copy)]
struct HitArea {
	/// The node's own frame in viewport coordinates.
	left: f32,
	top: f32,
	width: f32,
	height: f32,
	/// The subtree's bounds. Its edges are the same `left + width` sums the
	/// walk tests against, so a point on an edge is never pruned by rounding.
	subtree: HitBounds,
	/// Whether direct children are sorted and non-overlapping along an axis.
	child_order: ChildOrder,
}

impl HitArea {
	const DETACHED: Self = Self {
		left: 0.0,
		top: 0.0,
		width: 0.0,
		height: 0.0,
		subtree: HitBounds::EMPTY,
		child_order: ChildOrder::Unordered,
	};
}

/// A committed shadow node.
struct ShadowNode {
	kind: NativeKind,
	props: NativeProps,
	handlers: Vec<HandlerEntry>,
	gesture: Option<crate::gesture::Gesture>,
	observes_layout: bool,
	children: Vec<NodeId>,
	parent: Option<NodeId>,
	/// The key the element that built this node carried, which a rebuild
	/// matches it by among its siblings.
	key: Option<crate::keyed::Key>,
	/// Cached text measurement inputs and recent width-keyed results.
	/// Stored inline (no `Arc`, `RwLock`, or cloned text `String`); layout
	/// reads the live text slice directly from `props`.
	text_cache: Option<TextMeasureCache>,
	/// Where the element that built this node was created.
	#[cfg(feature = "devtools")]
	source: Option<&'static std::panic::Location<'static>>,
	/// The `#[component]` whose body created that element.
	#[cfg(feature = "devtools")]
	component: Option<&'static str>,
	/// The element's active Tailwind classes.
	#[cfg(feature = "devtools")]
	classes: Vec<String>,
}

impl ShadowNode {
	/// Hidden nodes and stopped activity indicators neither receive events
	/// nor are hit, and neither are their descendants.
	///
	/// Inlined because event dispatch, which other crates monomorphize,
	/// calls it for every ancestor.
	#[inline]
	fn is_inert(&self) -> bool {
		self.props.hidden == Some(true)
			|| (self.kind == NativeKind::ActivityIndicator && self.props.running == Some(false))
	}

	/// Whether this is a modal or popover that is showing.
	fn is_open_overlay(&self) -> bool {
		self.props.hidden != Some(true)
			&& self
				.props
				.overlay
				.as_ref()
				.is_some_and(|overlay| overlay.open)
	}
}

/// The height a text field's native chrome adds around its text.
///
/// It holds GTK's entry border, AppKit's rounded bezel, and Android's
/// underline, so an unstyled field at the default font size is 28 tall, the
/// same as `PasswordInput`'s default, on every backend.
const TEXT_FIELD_CHROME_HEIGHT: f32 = 12.0;

/// A text node's measurement style and width-keyed size cache, stored inline
/// on [`ShadowNode`] with zero heap allocations.
#[derive(Debug, Clone, Copy)]
struct TextMeasureCache {
	style: TextStyle,
	/// Whether the widget draws native chrome around the text.
	native_chrome: bool,
	/// Sizes by the width they were measured at. Text measurement depends on
	/// the offered width alone, while one layout pass offers each label
	/// several heights; keyed by width, creating 1,000 cards measures each
	/// label once instead of three times.
	sizes: [Option<(AvailableSpace, Size<f32>)>; 2],
}

impl TextMeasureCache {
	#[inline]
	fn new(style: TextStyle, native_chrome: bool) -> Self {
		Self {
			style,
			native_chrome,
			sizes: [None; 2],
		}
	}

	/// The size of the text in `width`: one measured in that width, or, when
	/// `narrower` allows, one measured in a wider width (or none) that the
	/// text already fits.
	///
	/// Lines break greedily, as on every platform the renderer draws text:
	/// each line takes the words that fit. Text set in a width that came out
	/// no wider than `width` breaks at the same words in `width`, so it has
	/// the same size there, and a flex row that shrinks a label to the width
	/// it measured, as a list row does, measures it once instead of twice.
	#[inline]
	fn size(&self, width: AvailableSpace, narrower: bool) -> Option<Size<f32>> {
		let sizes = self.sizes.iter().flatten();

		if let Some(&(_, size)) = sizes.clone().find(|(measured, _)| *measured == width) {
			return Some(size);
		}

		if !narrower {
			return None;
		}

		let AvailableSpace::Definite(offered) = width else {
			return None;
		};

		sizes
			.filter(|(measured, size)| {
				let wider = match *measured {
					AvailableSpace::Definite(measured) => measured >= offered,
					AvailableSpace::MaxContent => true,
					AvailableSpace::MinContent => false,
				};

				wider && size.width <= offered
			})
			.map(|&(_, size)| size)
			.next()
	}

	/// Keeps the newest two sizes: a label is offered its max-content width
	/// and its final width.
	#[inline]
	fn remember(&mut self, width: AvailableSpace, size: Size<f32>) {
		self.sizes = [Some((width, size)), self.sizes[0]];
	}
}

/// Whether `kind`/`props` is a text control that keeps its native chrome.
///
/// Custom-drawn fields replace that chrome with their own border and
/// padding, which Yoga already adds around the text.
fn has_native_chrome(kind: NativeKind, props: &NativeProps) -> bool {
	matches!(
		kind,
		NativeKind::TextInput
			| NativeKind::TextArea
			| NativeKind::PasswordInput
			| NativeKind::NumberInput
			| NativeKind::Select
			| NativeKind::FileInput
			| NativeKind::ColorPicker
			| NativeKind::Button
	) && !props.is_custom_drawn()
}

/// Uses the string actually displayed by the widget for intrinsic sizing.
fn measured_content(kind: NativeKind, props: &NativeProps) -> Option<&str> {
	if matches!(
		kind,
		NativeKind::TextInput
			| NativeKind::TextArea
			| NativeKind::PasswordInput
			| NativeKind::NumberInput
			| NativeKind::Select
			| NativeKind::FileInput
			| NativeKind::ColorPicker
	) {
		return Some(
			props
				.value
				.as_deref()
				.or(props.text.as_deref())
				.filter(|value| !value.is_empty())
				.or(props.placeholder.as_deref())
				.unwrap_or_default(),
		);
	}

	match kind {
		NativeKind::Button => Some(props.text.as_deref().unwrap_or_default()),
		NativeKind::Text | NativeKind::TextRun | NativeKind::RichText => props.text.as_deref(),
		_ => None,
	}
}

/// Owns one interface: the diffing renderer, the layout tree, and the backend.
///
/// The flow mirrors React Native's renderer: describe the whole interface as
/// an [`Element`] tree each time state changes, call
/// [`set_root`](NativeSurface::set_root), and the surface computes the minimal
/// mutation batch, applies it to the backend, lays out, and pushes only the
/// changed frames.
/// A commit observer for the `DevTools` host agent.
#[cfg(feature = "devtools")]
type CommitObserver = Box<dyn FnMut(&Commit)>;

/// Commit observation for the `DevTools` host agent.
#[cfg(feature = "devtools")]
struct Devtools {
	observer: Option<CommitObserver>,
	profiling: bool,
	seq: u64,
	mutations: usize,
	apply_us: u64,
	started: Instant,
}

#[cfg(feature = "devtools")]
impl Default for Devtools {
	fn default() -> Self {
		Self {
			observer: None,
			profiling: false,
			seq: 0,
			mutations: 0,
			apply_us: 0,
			started: Instant::now(),
		}
	}
}

#[cfg(feature = "devtools")]
impl Devtools {
	fn source(&mut self, mutations: usize, start: Instant) {
		self.mutations += mutations;

		if self.profiling {
			self.apply_us += micros(start);
		}
	}

	fn finish(&mut self, layout_mutations: usize, layout_start: Instant) -> Commit {
		let commit = Commit {
			seq: self.seq,
			at_ms: millis(self.started),
			mutations: self.mutations + layout_mutations,
			layout_us: self.profiling.then(|| micros(layout_start)),
			apply_us: self.profiling.then_some(self.apply_us),
		};
		self.seq += 1;
		self.mutations = 0;
		self.apply_us = 0;
		commit
	}
}

#[cfg(feature = "devtools")]
fn micros(start: Instant) -> u64 {
	u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX)
}

#[cfg(feature = "devtools")]
fn millis(start: Instant) -> u64 {
	u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[expect(
	clippy::struct_excessive_bools,
	reason = "each boolean tracks an independent surface state or cached capability flag"
)]
pub struct NativeSurface<B: NativeBackend> {
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	rive: rive::Players,
	yoga: Yoga,
	shadows: Vec<ShadowNode>,
	backend: B,
	/// Cached backend text-metric snapshot, refreshed in
	/// `refresh_text_measurer`.
	measurer: SharedTextMeasurer,
	/// What `measurer` measured, shared by every label.
	text_sizes: text_sizes::TextSizes,
	root: Option<NodeId>,
	viewport: Size<f32>,
	frames: Vec<Option<Frame>>,
	/// Per-node hit areas, rebuilt by every layout commit. Kept apart from
	/// the shadow nodes so pruning reads a dense array.
	hit_areas: Vec<HitArea>,
	/// Whether a node or a descendant had structural, clip, inert, or overlay
	/// changes since the last `collect_frames` walk.
	meta_dirty: Vec<bool>,
	/// Whether a node's subtree contained an open overlay on the last
	/// `collect_frames` walk.
	subtree_has_overlay: Vec<bool>,
	/// The open overlays, in document order: the last one is on top.
	overlays: Vec<NodeId>,
	source: Option<Element>,
	/// Whether the last full resolution found accessibility relationships,
	/// which resolve across the whole tree and so rule out patching.
	relationships: bool,
	/// Whether any element in the committed source depends on viewport size
	/// (responsive breakpoints, `vw`/`vh`/theme length vars, or `Modal`).
	uses_viewport: bool,
	/// Whether any element in the committed source uses `*-safe` padding.
	uses_safe_area: bool,
	/// Whether any element in the committed source uses `dark:` utilities.
	uses_dark: bool,
	/// Whether any element in the committed source carries a `memo` hash.
	has_memos: bool,
	/// Whether `dark:` utilities apply: the app's choice resolved against
	/// the device's setting.
	dark: bool,
	/// The device's own setting, as the host last reported it.
	system_dark: bool,
	/// The app's choice, from [`Self::set_appearance`] or the root's
	/// [`RareProps::appearance`](crate::RareProps::appearance).
	appearance: crate::Appearance,
	/// The device's text size, as the host last reported it. Shadow props
	/// keep the app's own sizes; what a backend draws and measures is scaled.
	text_scale: TextScale,
	safe_area: Rect<f32>,
	/// The control the user is holding down, resolved with its `active:`
	/// utilities until it is released or leaves the tree.
	pressed: Option<NodeId>,
	/// The elements the pointer rests over, resolved with
	/// their `hover:` utilities until it leaves or they do. Only elements
	/// that ask through [`RareProps::tracks_hover`](crate::RareProps::tracks_hover)
	/// are reported.
	hovered: Vec<NodeId>,
	/// Recognizers for pointers currently down. Interior mutability lets a
	/// gesture callback rebuild the tree without borrowing the session.
	gestures: RefCell<crate::gesture::Session>,
	/// The newest focus request sent to the backend. Serials only grow, so
	/// an older one is a request that was already carried out.
	focus_answered: u64,
	/// The newest reveal request carried out, as for focus.
	reveal_answered: u64,
	/// The reveals this commit asks for, waiting for layout.
	reveals: Vec<(NodeId, crate::RevealRequest)>,
	/// Where each scroll view is scrolled to, as far as the surface knows:
	/// from the scroll events dispatched through it, and from the offsets it
	/// has sent.
	scrolled: RefCell<std::collections::HashMap<NodeId, (f32, f32)>>,
	/// How wide the content of each right-to-left scroll view is, and the
	/// view itself. Its content starts at the right, and backends count from
	/// the left.
	rtl_scrolls: std::collections::HashMap<NodeId, SidewaysScroll>,
	/// The entries of `rtl_scrolls` this layout pass changed.
	rtl_scroll_changes: Vec<(NodeId, SidewaysScroll)>,
	/// The room each scroll view leaves for the bar beside its content. Empty
	/// on a backend whose bars take none.
	scroll_bar_rooms: std::collections::HashMap<NodeId, f32>,
	/// The committed nodes that the patch being reconciled keeps as they are
	/// ([`Element::kept`]), with everything below them. Empty outside a patch.
	kept: std::collections::HashSet<NodeId, crate::hash::FastHash>,
	/// Deleted nodes queued for slot recycling after the current commit's
	/// `Mutation::Delete` batch has been applied by the backend. Deferring the
	/// recycle guarantees a single commit never emits `Delete` and `Create`
	/// for the same dense slot index.
	pending_free: Vec<NodeId>,
	/// Changed layout rectangles collected during the latest `commit_layout`
	/// for nodes that observe layout (`on_layout`).
	layout_changes: Vec<(NodeId, crate::LayoutRect)>,
	#[cfg(feature = "devtools")]
	devtools: Devtools,
}

static EMPTY_PROPS: std::sync::LazyLock<NativeProps> =
	std::sync::LazyLock::new(NativeProps::default);

impl<B: NativeBackend> NativeSurface<B> {
	/// Creates a surface over a backend.
	pub fn new(backend: B) -> Self {
		let measurer = backend.text_measurer();
		Self {
			#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
			rive: rive::Players::default(),
			yoga: Yoga::new(),
			shadows: Vec::new(),
			backend,
			measurer,
			text_sizes: text_sizes::TextSizes::default(),
			root: None,
			viewport: Size::new(0.0, 0.0),
			frames: Vec::new(),
			hit_areas: Vec::new(),
			meta_dirty: Vec::new(),
			subtree_has_overlay: Vec::new(),
			overlays: Vec::new(),
			source: None,
			relationships: false,
			uses_viewport: false,
			uses_safe_area: false,
			uses_dark: false,
			has_memos: false,
			dark: false,
			system_dark: false,
			appearance: crate::Appearance::System,
			text_scale: TextScale::default(),
			safe_area: Rect::default(),
			pressed: None,
			hovered: Vec::new(),
			gestures: RefCell::default(),
			focus_answered: 0,
			reveal_answered: 0,
			reveals: Vec::new(),
			scrolled: RefCell::default(),
			rtl_scrolls: std::collections::HashMap::new(),
			rtl_scroll_changes: Vec::new(),
			scroll_bar_rooms: std::collections::HashMap::new(),
			kept: std::collections::HashSet::default(),
			pending_free: Vec::new(),
			layout_changes: Vec::new(),
			#[cfg(feature = "devtools")]
			devtools: Devtools::default(),
		}
	}

	/// Takes layout rectangle changes produced by the most recent commit for
	/// nodes that registered an `on_layout` observer.
	pub fn take_layout_changes(&mut self) -> Vec<(NodeId, crate::LayoutRect)> {
		std::mem::take(&mut self.layout_changes)
	}

	/// The backend, for platform-specific calls outside the mutation stream.
	pub fn backend(&self) -> &B {
		&self.backend
	}

	/// Mutable access to the backend.
	pub fn backend_mut(&mut self) -> &mut B {
		&mut self.backend
	}

	/// The committed root, if one has been set.
	pub fn root(&self) -> Option<NodeId> {
		self.root
	}

	/// Lays the interface out again, after the backend's
	/// [`scroll_bar_width`](NativeBackend::scroll_bar_width) has changed.
	pub fn scroll_bars_changed(&mut self) {
		// A scroll view made while the bars took no room is not known yet.
		let mut pending = Vec::from_iter(self.root);

		while let Some(id) = pending.pop() {
			if self.shadows[id.index()].kind == NativeKind::ScrollView {
				self.scroll_bar_rooms.entry(id).or_insert(0.0);
			}

			pending.extend(&self.shadows[id.index()].children);
		}

		self.commit_layout();
	}

	/// The viewport the surface lays out against, in logical pixels.
	pub fn viewport(&self) -> Size<f32> {
		self.viewport
	}

	/// Sets the viewport size and re-lays-out when it changed.
	pub fn set_viewport(&mut self, width: f32, height: f32) {
		let changed = (self.viewport.width - width).abs() > f32::EPSILON
			|| (self.viewport.height - height).abs() > f32::EPSILON;

		if changed {
			self.viewport = Size::new(width, height);

			if self.root.is_some() && !self.uses_viewport {
				self.commit_layout();
			} else {
				self.commit_source();
			}
		}
	}

	/// Sets the viewport edges covered by system UI, in logical pixels, and
	/// re-lays-out when they changed. `*-safe` padding utilities resolve
	/// against them; see [`crate::tailwind::StyleContext::safe_area`].
	pub fn set_safe_area(&mut self, insets: Rect<f32>) {
		if self.safe_area != insets {
			self.safe_area = insets;

			if self.root.is_none() || self.uses_safe_area {
				self.commit_source();
			}
		}
	}

	/// Applies the device's color scheme to native controls and retained
	/// `dark:` utilities, unless the app chose an appearance of its own (see
	/// [`Self::set_appearance`]). Call even for an initial light scheme to
	/// override system appearance in a host with a fixed light theme.
	pub fn set_dark_mode(&mut self, dark: bool) {
		self.system_dark = dark;
		self.show_appearance();
	}

	/// Shows `appearance` instead of following the device: `dark:`
	/// utilities and native controls are light for [`Appearance::Light`],
	/// dark for [`Appearance::Dark`], and follow [`Self::set_dark_mode`]
	/// again for [`Appearance::System`].
	///
	/// A native guest's [`appearance::set`](crate::appearance::set) reaches
	/// the surface through the root it renders, which replaces this.
	///
	/// [`Appearance::Light`]: crate::Appearance::Light
	/// [`Appearance::Dark`]: crate::Appearance::Dark
	/// [`Appearance::System`]: crate::Appearance::System
	pub fn set_appearance(&mut self, appearance: crate::Appearance) {
		self.appearance = appearance;
		self.show_appearance();
	}

	/// The app's appearance choice;
	/// [`Appearance::System`](crate::Appearance::System) until one is made.
	pub fn appearance(&self) -> crate::Appearance {
		self.appearance
	}

	/// Whether the surface shows dark: the app's choice, resolved against
	/// the device's setting.
	pub fn is_dark(&self) -> bool {
		self.dark
	}

	/// The text size the surface shows; see [`Self::set_text_scale`].
	pub fn text_scale(&self) -> TextScale {
		self.text_scale
	}

	/// Tells the backend the resolved appearance and resolves `dark:` again
	/// when it changed.
	fn show_appearance(&mut self) {
		let dark = self.appearance.is_dark(self.system_dark);
		self.backend.set_dark_mode(dark);

		if self.dark != dark {
			self.dark = dark;

			if self.root.is_none() || self.uses_dark {
				self.commit_source();
			}
		}
	}

	/// Takes the appearance the source's root carries, before it resolves.
	/// Returns whether that changed what `dark:` resolves to.
	pub(super) fn adopt_root_appearance(&mut self) -> bool {
		let Some(appearance) = self
			.source
			.as_ref()
			.and_then(|source| source.props.appearance)
		else {
			return false;
		};

		self.appearance = appearance;
		let dark = appearance.is_dark(self.system_dark);

		if self.dark == dark {
			return false;
		}

		self.dark = dark;
		self.backend.set_dark_mode(dark);
		true
	}

	/// Starts holding a `Button` or `Pressable` down, as a backend's
	/// [`NativeEvent::PressIn`](crate::NativeEvent::PressIn) reports, and
	/// re-renders it with its `active:` utilities (see
	/// [`Element::resolved`]).
	///
	/// One control is held at a time: pressing another releases the first.
	/// Other kinds, detached nodes, and nodes that are disabled or hidden,
	/// or inside a disabled or hidden ancestor, are ignored.
	pub fn press_in(&mut self, target: NodeId) {
		if !self.is_alive(target) {
			return;
		}

		let shadow = &self.shadows[target.index()];

		if self.pressed == Some(target)
			|| !crate::element::is_pressable(shadow.kind)
			|| !self.is_committed(target)
			|| !self.event_path_is_active(target)
		{
			return;
		}

		self.pressed = Some(target);
		self.commit_source();
	}

	/// Releases a held control, as a backend's
	/// [`NativeEvent::PressOut`](crate::NativeEvent::PressOut) reports, and
	/// re-renders it without its `active:` utilities. Releasing a control
	/// that is not held does nothing.
	pub fn press_out(&mut self, target: NodeId) {
		if self.pressed == Some(target) {
			self.pressed = None;
			self.commit_source();
		}
	}

	/// The control currently held down, if any.
	pub fn pressed(&self) -> Option<NodeId> {
		self.pressed
	}

	/// Follows the pointer onto or off an element, as a backend's
	/// [`NativeEvent::Hover`](crate::NativeEvent::Hover) reports, and
	/// re-renders it with or without its `hover:` utilities.
	///
	/// An element inside another is reported as well as the one around it,
	/// so both can be hovered, as with CSS `:hover`. Detached, disabled, and
	/// hidden elements are ignored.
	pub fn hover(&mut self, target: NodeId, entered: bool) {
		if entered {
			if self.hovered.contains(&target)
				|| !self.is_committed(target)
				|| !self.event_path_is_active(target)
			{
				return;
			}

			self.hovered.push(target);
		} else {
			let before = self.hovered.len();
			self.hovered.retain(|&id| id != target);

			if self.hovered.len() == before || !self.is_committed(target) {
				return;
			}
		}

		self.restyle_pointed(target);
	}

	/// The elements the pointer rests over, in the order it reached them.
	pub fn hovered(&self) -> &[NodeId] {
		&self.hovered
	}

	/// Whether `id` still refers to a live node (matching both its dense slot
	/// index and its generation).
	#[inline]
	pub fn is_alive(&self, id: NodeId) -> bool {
		self.yoga.is_alive(id)
	}

	/// Number of currently live shadow nodes in the surface.
	#[inline]
	pub fn live_nodes(&self) -> usize {
		self.yoga.live_node_count()
	}

	/// Whether a node is part of the committed tree, rather than a retired or
	/// recycled handle.
	fn is_committed(&self, id: NodeId) -> bool {
		self.is_alive(id) && (self.root == Some(id) || self.shadows[id.index()].parent.is_some())
	}

	/// The child indices from the root down to a committed node.
	fn path_to(&self, id: NodeId) -> Vec<usize> {
		// Every patch takes a path, and a list row's runs eight or more
		// levels deep: counting the levels first allocates it once, rather
		// than growing it level by level.
		let mut depth = 0;
		let mut current = id;

		while let Some(parent) = self.shadows[current.index()].parent {
			depth += 1;
			current = parent;
		}

		let mut path = Vec::with_capacity(depth);
		let mut current = id;

		while let Some(parent) = self.shadows[current.index()].parent {
			let index = self.shadows[parent.index()]
				.children
				.iter()
				.position(|&child| child == current)
				.expect("a child is listed under its parent");
			path.push(index);
			current = parent;
		}

		path.reverse();
		path
	}

	/// Whether the committed tree declares accessibility relationships (ids,
	/// id references, radio groups, live regions), which resolve across the
	/// whole tree, so [`Self::try_patch`] declines to patch it.
	pub fn resolves_relationships(&self) -> bool {
		self.relationships
	}

	/// The committed frame of a node.
	pub fn frame(&self, id: NodeId) -> Option<Frame> {
		if !self.is_alive(id) {
			return None;
		}

		self.frames.get(id.index()).copied().flatten()
	}

	/// The sideways offset a platform reports, counted from the left, where
	/// a scroll view's content is `x` from its start.
	#[doc(hidden)]
	pub fn platform_scroll_x(&self, view: NodeId, x: f32) -> f32 {
		self.rtl_scrolls
			.get(&view)
			.map_or(x, |scroll| scroll.most() - x)
	}

	/// The committed children of a node, in order.
	pub fn children(&self, id: NodeId) -> &[NodeId] {
		if !self.is_alive(id) {
			return &[];
		}

		&self.shadows[id.index()].children
	}

	/// The open modals and popovers, in document order: the last one is on
	/// top. Their frames are in viewport coordinates for a backend that
	/// [presents overlays](NativeBackend::presents_overlays).
	pub fn open_overlays(&self) -> &[NodeId] {
		&self.overlays
	}

	/// The parent of a node, if it has one.
	pub fn parent(&self, id: NodeId) -> Option<NodeId> {
		if !self.is_alive(id) {
			return None;
		}

		self.shadows[id.index()].parent
	}

	/// The kind of a committed node.
	pub fn kind(&self, id: NodeId) -> NativeKind {
		self.shadows[id.index()].kind
	}

	/// The committed props of a node, or default empty props for a retired
	/// handle whose slot has been freed or recycled.
	pub fn props(&self, id: NodeId) -> &NativeProps {
		if !self.is_alive(id) {
			return &EMPTY_PROPS;
		}

		&self.shadows[id.index()].props
	}

	/// High-water shadow slot capacity of the arena. Deleted slots are
	/// recycled with bumped generations after their commit completes, keeping
	/// this count bounded by peak live nodes across long-running sessions.
	pub fn allocated_nodes(&self) -> usize {
		self.shadows.len()
	}

	/// Commits a new element tree: diff, apply, lay out, push frames.
	pub fn set_root(&mut self, element: &Element) {
		self.try_set_root(element)
			.unwrap_or_else(|error| panic!("invalid leptoskit tree: {error}"));
	}

	/// Validates a complete tree before changing source, layout, or backend
	/// state. Invalid trees leave the previously committed interface intact.
	pub fn try_set_root(&mut self, element: &Element) -> Result<(), crate::ControlTreeError> {
		self.try_set_owned_root(element.clone())
	}

	/// Commits a tree the caller hands over, so a host that builds one fresh
	/// per render does not clone it to keep the source.
	pub fn set_owned_root(&mut self, element: Element) {
		self.try_set_owned_root(element)
			.unwrap_or_else(|error| panic!("invalid leptoskit tree: {error}"));
	}

	/// [`try_set_root`](Self::try_set_root) without the clone.
	pub fn try_set_owned_root(&mut self, element: Element) -> Result<(), crate::ControlTreeError> {
		element.validate()?;
		self.source = Some(element);
		self.commit_source();
		Ok(())
	}

	/// Commits the tree `build` returns, for a host that builds its interface
	/// again whenever something may have changed, such as in every frame of a
	/// game.
	///
	/// An [`Element::memo`] whose dependencies are the ones on screen is
	/// neither built nor compared, so an interface that stayed the same costs
	/// little more than hashing them. The other methods that take a tree build
	/// and compare all of it.
	///
	/// `build` runs a second time when what it kept cannot be put in its place,
	/// so it should only read.
	///
	/// ```
	/// use leptoskit_native::Element;
	/// use leptoskit_native::HeadlessBackend;
	/// use leptoskit_native::NativeSurface;
	/// use leptoskit_native::components::Text;
	///
	/// let mut surface = NativeSurface::new(HeadlessBackend::new());
	/// let mut built = 0;
	///
	/// for coins in [3, 3, 4] {
	/// 	surface.set_root_with(|| {
	/// 		Element::memo(coins, || {
	/// 			built += 1;
	/// 			Text(format!("{coins} coins"))
	/// 		})
	/// 	});
	/// }
	///
	/// assert_eq!(built, 2);
	/// ```
	///
	/// # Panics
	///
	/// When the tree is invalid. See [`Self::try_set_root_with`].
	pub fn set_root_with(&mut self, build: impl FnMut() -> Element) {
		self.try_set_root_with(build)
			.unwrap_or_else(|error| panic!("invalid leptoskit tree: {error}"));
	}

	/// [`Self::set_root_with`], but an invalid tree leaves the committed
	/// interface as it was and returns what is wrong with it.
	pub fn try_set_root_with(
		&mut self,
		mut build: impl FnMut() -> Element,
	) -> Result<(), crate::ControlTreeError> {
		if self.can_keep_memos() {
			crate::memo::begin(self.collect_memos());
			let element = build();
			crate::memo::close();

			let committed = self.try_set_owned_root_with_memos(element);
			crate::memo::end();

			if committed? {
				return Ok(());
			}
		}

		self.try_set_owned_root(build())
	}

	/// The yoga layout of a committed node, in parent-relative coordinates.
	pub fn layout(&self, id: NodeId) -> leptoskit_yoga::Layout {
		*self.yoga.layout(id)
	}

	/// Records every commit, for the `DevTools` host agent.
	#[cfg(feature = "devtools")]
	pub fn set_commit_observer(&mut self, observer: CommitObserver) {
		self.devtools.observer = Some(observer);
	}

	/// Turns commit timing on or off.
	#[cfg(feature = "devtools")]
	pub fn set_profiling(&mut self, on: bool) {
		self.devtools.profiling = on;
	}

	/// What the surface resolves classes against: its viewport, appearance,
	/// and safe area. `active` and `hover` are unset; only [`Self::pressed`]
	/// and [`Self::hovered`] have them. The tree starts out left to right.
	#[doc(hidden)]
	pub fn style_context(&self) -> crate::tailwind::StyleContext {
		crate::tailwind::StyleContext {
			viewport: self.viewport,
			dark: self.dark,
			safe_area: self.safe_area,
			active: false,
			hover: false,
			direction: leptoskit_yoga::Direction::Ltr,
		}
	}

	/// The viewport-space highlight rectangle for every committed node, keyed
	/// by its dense node index.
	#[cfg(feature = "devtools")]
	pub fn highlight_rects(&self) -> impl Iterator<Item = (usize, Frame)> + '_ {
		self.hit_areas
			.iter()
			.enumerate()
			.filter(|(_, area)| area.width > 0.0 || area.height > 0.0)
			.map(|(index, area)| {
				(
					index,
					Frame {
						x: area.left,
						y: area.top,
						width: area.width,
						height: area.height,
					},
				)
			})
	}
}

#[cfg(all(test, feature = "devtools"))]
mod devtools_tests {
	use std::sync::Arc;
	use std::sync::Mutex;

	use super::NativeSurface;
	use crate::Element;
	use crate::HeadlessBackend;

	#[test]
	fn a_commit_reaches_the_observer() {
		let seen = Arc::new(Mutex::new(Vec::new()));
		let commits = Arc::clone(&seen);
		let mut surface = NativeSurface::new(HeadlessBackend::new());
		surface.set_commit_observer(Box::new(move |commit| {
			commits.lock().unwrap().push(commit.clone());
		}));
		let element = Element::view();
		surface.set_root(&element);
		let commits = seen.lock().unwrap();
		assert!(!commits.is_empty());

		assert!(commits.last().unwrap().mutations > 0);
	}

	#[test]
	fn highlight_rects_cover_committed_nodes() {
		let mut surface = NativeSurface::new(HeadlessBackend::new());
		surface.set_viewport(100.0, 100.0);
		let element = Element::view();
		surface.set_root(&element);
		let rects: Vec<_> = surface.highlight_rects().collect();
		assert_ne!(rects, Vec::new());
		assert!(
			rects
				.iter()
				.any(|(_, frame)| frame.width > 0.0 || frame.height > 0.0)
		);
	}

	#[test]
	fn profiling_records_timings() {
		let seen = Arc::new(Mutex::new(Vec::new()));
		let commits = Arc::clone(&seen);
		let mut surface = NativeSurface::new(HeadlessBackend::new());
		surface.set_profiling(true);
		surface.set_commit_observer(Box::new(move |commit| {
			commits.lock().unwrap().push(commit.clone());
		}));
		let element = Element::view();
		surface.set_root(&element);
		let commits = seen.lock().unwrap();

		assert!(commits.last().unwrap().layout_us.is_some());
	}
}
