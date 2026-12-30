//! Zero-Tachys virtual DOM tree, [`leptoskit_native::Element`] compiler, and
//! minimal keyed/memoized reconciler.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use leptoskit_native::Capitalize;
use leptoskit_native::Element;
use leptoskit_native::Keyboard;
use leptoskit_native::LinkTarget;
use leptoskit_native::NativeEventSlot;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::Progress;
use leptoskit_native::RevealRequest;
use leptoskit_native::ScrollOffset;
use leptoskit_native::SliderState;
use leptoskit_native::TextSpan;
use leptoskit_native::element::HandlerEntry;
use leptoskit_native::memo::Shown;
use leptoskit_native::reactive::Bindings;
use leptoskit_native::reactive::Region;
use leptoskit_native::tailwind::Tailwind;
use leptoskit_yoga::Overflow;

use crate::html::HtmlElement;
use crate::html::HtmlNode;
use crate::html::RawHtml;
use crate::html::is_void_element;
use crate::html::write_escaped_attr;
use crate::html::write_escaped_text;
use crate::semantics;
use crate::semantics::Labels;
use crate::semantics::Tag;
use crate::styles;
use crate::styles::ScopeSet;

/// Shared immutable slice of native event handlers attached to a node.
pub type Handlers = Arc<[HandlerEntry]>;

/// Post-render browser work discovered while compiling an element tree.
#[expect(
	clippy::struct_excessive_bools,
	reason = "five independent post-render browser scan flags, not a state machine"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeScan {
	/// Whether any element requested focus (`focused` or `focus_request`).
	pub wants_focus: bool,
	/// Whether any element declared an explicit `scroll_offset`.
	pub scrolls: bool,
	/// Whether any element declared a `reveal` request.
	pub reveals: bool,
	/// Whether the tree contains a `Modal` or `Popover` overlay.
	pub has_overlays: bool,
	/// Whether the tree contains a `Radio` input requiring root name scoping.
	pub has_radios: bool,
}

impl TreeScan {
	/// Combines another scan's flags into `self`.
	pub const fn merge(&mut self, other: Self) {
		self.wants_focus |= other.wants_focus;
		self.scrolls |= other.scrolls;
		self.reveals |= other.reveals;
		self.has_overlays |= other.has_overlays;
		self.has_radios |= other.has_radios;
	}

	/// Returns `true` if any post-commit browser pass is needed.
	#[must_use]
	pub const fn any(self) -> bool {
		self.wants_focus || self.scrolls || self.reveals || self.has_overlays || self.has_radios
	}
}

/// A compiled [`leptoskit_native::Element`] tree ready for SSR or fine-grained
/// DOM patching.
#[derive(Clone)]
pub struct CompiledTree {
	/// Root virtual node.
	pub root: VNode,
	/// Deterministic root scope attribute (`data-lk-root`).
	pub root_scope: String,
	/// Deduplicated CSS stylesheet (`Theme::css()` + defaults + scoped rules).
	pub stylesheet: String,
	/// Post-render focus/scroll/reveal/overlay flags.
	pub scan: TreeScan,
}

/// One node in the virtual DOM tree.
#[derive(Clone)]
pub enum VNode {
	/// An HTML or SVG element.
	Element(Box<VElement>),
	/// An escaped text node.
	Text(String),
	/// Explicitly trusted raw HTML.
	RawHtml(RawHtml),
	/// A sequence of sibling nodes rendered inline.
	Fragment(Vec<VNode>),
	/// A partial-hydration island boundary (`<lk-island>`).
	Island(Box<VIsland>),
}

impl VNode {
	/// Returns the explicit reconciliation key of this node, if any.
	#[must_use]
	pub fn key(&self) -> Option<&str> {
		match self {
			Self::Element(el) => el.key.as_deref(),
			Self::Island(island) => island.key.as_deref(),
			Self::Text(_) | Self::RawHtml(_) | Self::Fragment(_) => None,
		}
	}

	/// Serializes this virtual node directly into escaped HTML.
	pub fn write_html(&self, out: &mut String) {
		write_vnode_html(out, self);
	}

	/// Serializes this virtual node to an HTML `String`.
	#[must_use]
	pub fn to_html_string(&self) -> String {
		let mut out = String::new();
		self.write_html(&mut out);
		out
	}
}

impl std::fmt::Debug for VNode {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::Element(el) => f.debug_tuple("Element").field(el).finish(),
			Self::Text(text) => f.debug_tuple("Text").field(text).finish(),
			Self::RawHtml(raw) => f.debug_tuple("RawHtml").field(raw).finish(),
			Self::Fragment(nodes) => f.debug_tuple("Fragment").field(nodes).finish(),
			Self::Island(island) => f.debug_tuple("Island").field(island).finish(),
		}
	}
}

/// A partial-hydration island node (`<lk-island>`).
#[derive(Clone, Debug)]
pub struct VIsland {
	/// Registered island component name.
	pub name: String,
	/// JSON-serialized island props embedded in `data-lk-props`.
	pub props_json: String,
	/// Whether this island defers hydration until visible/requested.
	pub lazy: bool,
	/// Optional sibling key for keyed reconciliation.
	pub key: Option<String>,
	/// Server-rendered inner nodes (or hydrated live subtree).
	pub children: Vec<VNode>,
}

/// One compiled HTML or SVG element node.
#[derive(Clone)]
pub struct VElement {
	/// Lowercase HTML tag or case-sensitive SVG tag.
	pub tag: Cow<'static, str>,
	/// Optional XML namespace (`http://www.w3.org/2000/svg` for SVG).
	pub namespace: Option<&'static str>,
	/// Optional sibling reconciliation key.
	pub key: Option<String>,
	/// Optional `Element::memo` dependency hash enabling O(1) subtree skip.
	pub memo_hash: Option<u64>,
	/// HTML attributes in deterministic order (`None` = boolean attribute).
	pub attrs: Vec<(Cow<'static, str>, Option<String>)>,
	/// Live DOM properties synchronized on every update (such as controlled
	/// input `value` and `checked`).
	pub props: Vec<(Cow<'static, str>, String)>,
	/// Event handlers registered directly on this element.
	pub handlers: Option<Handlers>,
	/// Ancestor + self handler chain for controlled inputs and overlays.
	pub control_chain: Vec<Handlers>,
	/// Ancestor + self handler chain when any ancestor listens for scroll.
	pub scroll_chain: Option<Vec<Handlers>>,
	/// Originating `NativeKind`, when compiled from `leptoskit_native::Element`.
	pub kind: Option<NativeKind>,
	/// Whether this element is a `Pressable` rendered as `<a href>`.
	pub is_link: bool,
	/// Whether this element is a custom interactive control (`role="button"`, etc.).
	pub is_custom_control: bool,
	/// Slider range/step state when `kind == Some(NativeKind::Slider)`.
	pub slider: Option<SliderState>,
	/// Whether this element is a render root requiring radio scoping and passive
	/// touch listeners on browser mount.
	pub is_root: bool,
	/// Child virtual nodes in order.
	pub children: Vec<VNode>,
	/// Fine-grained reactive bindings subscribed directly by the DOM driver.
	pub bindings: Option<Box<Bindings>>,
	/// Deferred reactive region (`For`/`Show`/`ErrorBoundary`/`Suspense`) whose
	/// children are managed by an isolated child `RenderEffect`.
	pub(crate) region: Option<Box<VRegion>>,
	/// What `Element::memo` built this subtree from, and whether a later
	/// render may keep it in place of building it again.
	pub(crate) keepable: Option<Keepable>,
}

/// Deferred reactive region captured on a [`VElement`] so reactive DOM
/// renderers subscribe only the region container rather than the enclosing
/// screen.
#[doc(hidden)]
#[derive(Clone)]
pub struct VRegion {
	pub(crate) region: Region,
	pub(crate) inherited: Inherited,
	pub(crate) child_stagger: Duration,
	pub(crate) ancestors: Vec<Handlers>,
}

impl std::fmt::Debug for VRegion {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("VRegion").finish_non_exhaustive()
	}
}

impl VRegion {
	pub(crate) fn same(&self, other: &Self) -> bool {
		self.region.same(&other.region)
			&& self.inherited == other.inherited
			&& self.child_stagger == other.child_stagger
			&& same_handler_chain(&self.ancestors, &other.ancestors)
	}
}

impl std::fmt::Debug for VElement {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("VElement")
			.field("tag", &self.tag)
			.field("namespace", &self.namespace)
			.field("key", &self.key)
			.field("memo_hash", &self.memo_hash)
			.field("attrs", &self.attrs)
			.field("props", &self.props)
			.field("children", &self.children)
			.finish_non_exhaustive()
	}
}

impl VElement {
	/// Creates an empty [`VElement`] with tag name `tag`.
	#[must_use]
	pub fn new(tag: impl Into<Cow<'static, str>>) -> Self {
		Self {
			tag: tag.into(),
			namespace: None,
			key: None,
			memo_hash: None,
			attrs: Vec::new(),
			props: Vec::new(),
			handlers: None,
			control_chain: Vec::new(),
			scroll_chain: None,
			kind: None,
			is_link: false,
			is_custom_control: false,
			slider: None,
			is_root: false,
			children: Vec::new(),
			bindings: None,
			region: None,
			keepable: None,
		}
	}

	/// Looks up an attribute value by name.
	#[must_use]
	pub fn attr(&self, name: &str) -> Option<&str> {
		self.attrs
			.iter()
			.find(|(k, _)| k.as_ref() == name)
			.map(|(_, v)| v.as_deref().unwrap_or(""))
	}

	fn set_attr(&mut self, name: impl Into<Cow<'static, str>>, value: impl Into<String>) {
		let name = name.into();
		let value = value.into();

		if let Some(existing) = self.attrs.iter_mut().find(|(k, _)| *k == name) {
			existing.1 = Some(value);
		} else {
			self.attrs.push((name, Some(value)));
		}
	}

	fn set_attr_opt(&mut self, name: impl Into<Cow<'static, str>>, value: Option<String>) {
		if let Some(value) = value {
			self.set_attr(name, value);
		}
	}

	fn set_bool_attr(&mut self, name: impl Into<Cow<'static, str>>, enabled: bool) {
		if enabled {
			let name = name.into();

			if !self.attrs.iter().any(|(k, _)| *k == name) {
				self.attrs.push((name, None));
			}
		}
	}

	fn set_prop(&mut self, name: impl Into<Cow<'static, str>>, value: impl Into<String>) {
		let name = name.into();
		let value = value.into();

		if let Some(existing) = self.props.iter_mut().find(|(k, _)| *k == name) {
			existing.1 = value;
		} else {
			self.props.push((name, value));
		}
	}
}

/// Compiles a shared [`leptoskit_native::Element`] tree into a [`CompiledTree`]
/// with semantic HTML tags, ARIA attributes, `<label for>` wiring, inline SVG
/// drawings, event handler chains, and a deduplicated scoped CSS stylesheet.
///
/// # Panics
///
/// Panics if [`Element::validate`] fails or a platform-specific `Custom`
/// widget is encountered.
#[must_use]
pub fn compile_element(element: Element) -> CompiledTree {
	let ScopedTree {
		mut root,
		sheets,
		scan,
		..
	} = compile_scoped(element, None, None);
	let (root_scope, stylesheet) = styles::assemble_stylesheet(&sheets);
	mark_root(&mut root, root_scope.clone());

	CompiledTree {
		root,
		root_scope,
		stylesheet,
		scan,
	}
}

/// A compiled tree whose scoped style sheets are kept apart, one per scope,
/// and whose root is not yet marked with a root scope.
pub(crate) struct ScopedTree {
	pub(crate) root: VNode,
	/// Each scope's CSS, by scope.
	pub(crate) sheets: BTreeMap<String, String>,
	pub(crate) scan: TreeScan,
	/// Whether a stand-in named a subtree that `kept` could not supply as
	/// it was: the tree is incomplete and must be built again in full.
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "csr")),
		expect(dead_code, reason = "only the browser renderer keeps subtrees")
	)]
	pub(crate) stale: bool,
	/// Whether the tree holds a subtree a later render may keep.
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "csr")),
		expect(dead_code, reason = "only the browser renderer keeps subtrees")
	)]
	pub(crate) keepable: bool,
}

/// What a memoized subtree was built from: the element `Element::memo`
/// built, what it inherited when compiled, which a kept copy must match, and
/// whether anything in it depends on the rest of the tree, which rules out
/// keeping it.
#[derive(Clone, Copy)]
pub(crate) struct Keepable {
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "csr")),
		expect(dead_code, reason = "only the browser renderer keeps subtrees")
	)]
	shown: Shown,
	inherited: Inherited,
	independent: bool,
}

/// The memoized subtrees a browser shows that its next render may keep, by
/// memo hash.
pub(crate) struct KeptNodes<'a>(
	HashMap<u64, &'a VNode, std::hash::BuildHasherDefault<styles::KeyHasher>>,
);

impl<'a> KeptNodes<'a> {
	/// The keepable subtrees in `root`, nested ones included: a render that
	/// builds a subtree again may still keep what it holds.
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "csr")),
		expect(dead_code, reason = "only the browser renderer keeps subtrees")
	)]
	pub(crate) fn collect(root: &'a VNode) -> Self {
		fn walk<'a>(
			node: &'a VNode,
			kept: &mut HashMap<u64, &'a VNode, std::hash::BuildHasherDefault<styles::KeyHasher>>,
		) {
			match node {
				VNode::Element(el) => {
					if let Some(keepable) = el.keepable.filter(|keepable| keepable.independent) {
						kept.insert(keepable.shown.hash(), node);
					}
					for child in &el.children {
						walk(child, kept);
					}
				}
				VNode::Fragment(children) => {
					for child in children {
						walk(child, kept);
					}
				}
				VNode::Text(_) | VNode::RawHtml(_) | VNode::Island(_) => {}
			}
		}

		let mut kept = HashMap::default();
		walk(root, &mut kept);
		Self(kept)
	}

	/// The elements to hand [`leptoskit_native::memo::keep`].
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "csr")),
		expect(dead_code, reason = "only the browser renderer keeps subtrees")
	)]
	pub(crate) fn shown(&self) -> impl Iterator<Item = Shown> + '_ {
		self.0.values().filter_map(|node| match node {
			VNode::Element(el) => el.keepable.map(|keepable| keepable.shown),
			_ => None,
		})
	}

	/// The subtree `hash` names, when compiled under `inherited`.
	fn get(&self, hash: u64, inherited: Inherited) -> Option<&'a VNode> {
		self.0.get(&hash).copied().filter(|node| {
			matches!(node, VNode::Element(el)
				if el.keepable.is_some_and(|keepable| keepable.inherited == inherited))
		})
	}
}

/// Compiles `element` like [`compile_element`] but leaves the scoped sheets
/// apart, so a browser that already holds most of them adds only the new
/// ones instead of replacing the whole document stylesheet. Scopes in
/// `known` are left out of the sheets: their CSS is not built again.
pub(crate) fn compile_scoped(
	element: Element,
	known: Option<&ScopeSet>,
	kept: Option<&KeptNodes<'_>>,
) -> ScopedTree {
	compile_scoped_inner(element, known, kept, false, false)
}

/// Like [`compile_scoped`], but preserves deferred reactive regions (`For`,
/// `Show`, `ErrorBoundary`, `Suspense`) as [`VRegion`] handles on their
/// container [`VElement`]s instead of expanding them inside the parent render
/// effect.
pub(crate) fn compile_scoped_reactive(
	element: Element,
	known: Option<&ScopeSet>,
	kept: Option<&KeptNodes<'_>>,
) -> ScopedTree {
	compile_scoped_inner(element, known, kept, true, false)
}

fn compile_scoped_inner(
	mut element: Element,
	known: Option<&ScopeSet>,
	kept: Option<&KeptNodes<'_>>,
	defer_regions: bool,
	omit_tailwind: bool,
) -> ScopedTree {
	if !defer_regions {
		element.expand_regions();
	}

	#[cfg(debug_assertions)]
	element
		.validate()
		.unwrap_or_else(|error| panic!("invalid leptoskit element tree: {error}"));

	let mut sheets = Sheets::new(known, kept, defer_regions, omit_tailwind);
	let mut labels = Labels::default();
	let mut scan = TreeScan::default();
	scan_element_tree(&element, &mut labels, &mut scan);

	let root = compile_element_node(
		element,
		Inherited::ROOT,
		&[],
		&mut sheets,
		&labels,
		&NodePath::root(),
	);

	ScopedTree {
		root,
		sheets: sheets.map,
		scan,
		keepable: sheets.keepable,
		stale: sheets.stale,
	}
}

/// Compiles the children yielded by a single reactive [`VRegion`] (`For`,
/// `Show`, `ErrorBoundary`, `Suspense`) with its captured inherited state and
/// ancestor handler chains, preserving nested regions for independent child
/// effects.
#[cfg(any(
	not(target_arch = "wasm32"),
	feature = "csr",
	feature = "hydrate",
	test
))]
pub(crate) fn compile_region_children(
	items: Vec<(u64, Element)>,
	vregion: &VRegion,
	known: Option<&ScopeSet>,
) -> (Vec<VNode>, BTreeMap<String, String>, TreeScan) {
	let mut keyed_items: Vec<Element> = items
		.into_iter()
		.map(|(key, mut child)| {
			child.apply_region_key(key);
			#[cfg(debug_assertions)]
			child
				.validate()
				.unwrap_or_else(|error| panic!("invalid leptoskit element tree: {error}"));
			child
		})
		.collect();

	let mut labels = Labels::default();
	let mut scan = TreeScan::default();

	for child in &keyed_items {
		scan_element_tree(child, &mut labels, &mut scan);
	}

	let mut sheets = Sheets::new(known, None, true, false);
	let root_path = NodePath::root();
	#[cfg(feature = "devtools")]
	let child_paths = root_path.children(&keyed_items);

	let mut compiled = Vec::with_capacity(keyed_items.len());

	for (index, child) in keyed_items.drain(..).enumerate() {
		let next = Inherited {
			root: false,
			enabled: vregion.inherited.enabled,
			hidden: vregion.inherited.hidden,
			stagger: vregion
				.child_stagger
				.saturating_mul(u32::try_from(index).unwrap_or(u32::MAX)),
		};
		#[cfg(feature = "devtools")]
		let child_path = &child_paths[index];
		#[cfg(not(feature = "devtools"))]
		let child_path = &root_path;
		compiled.push(compile_element_node(
			child,
			next,
			&vregion.ancestors,
			&mut sheets,
			&labels,
			child_path,
		));
	}

	(compiled, sheets.map, scan)
}

/// Number of slots in the direct-mapped per-render scope cache.
const SCOPE_CACHE_SLOTS: usize = 32;

/// One cached `(Tailwind, NativeKind, styles_active, base_is_block) -> full class attribute`
/// entry for plain elements with empty or `display:block;` base CSS and no animation rules.
struct ScopeCacheEntry {
	classes: Tailwind,
	kind: NativeKind,
	styles_active: bool,
	base_is_block: bool,
	class_attr: String,
}

/// The scoped sheets a compile collects, by scope, and the subtrees it may
/// keep.
#[expect(
	clippy::struct_excessive_bools,
	reason = "each flag tracks its own part of the walk: where it is, what it found, and \
	          whether it failed"
)]
struct Sheets<'a> {
	map: BTreeMap<String, String>,
	/// Scopes the caller already holds, whose CSS is not built again.
	known: Option<&'a ScopeSet>,
	/// Subtrees the caller shows, which stand-ins name.
	kept: Option<&'a KeptNodes<'a>>,
	/// Whether to preserve deferred regions on `VElement.region`.
	defer_regions: bool,
	/// Whether to omit inline Tailwind utility rules (when static Tailwind CSS
	/// is linked in the document).
	omit_tailwind: bool,
	/// Whether the element being compiled is inside a memoized one, so
	/// whether it depends on the rest of the tree matters.
	tracking: bool,
	/// Whether the subtree being compiled depends on the rest of the tree,
	/// so a later render cannot keep it.
	tainted: bool,
	/// Whether any subtree compiled may be kept.
	keepable: bool,
	/// Whether a stand-in named a subtree `kept` could not supply.
	stale: bool,
	/// A buffer for each element's base declarations, reused so compiling
	/// an element allocates none for them.
	base: String,
	/// Direct-mapped per-render cache avoiding repeated scope hashing and
	/// `BTreeMap`/`HashSet` probes across repeated cards/tiles/rows.
	scope_cache: [Option<ScopeCacheEntry>; SCOPE_CACHE_SLOTS],
}

impl<'a> Sheets<'a> {
	fn new(
		known: Option<&'a ScopeSet>,
		kept: Option<&'a KeptNodes<'a>>,
		defer_regions: bool,
		omit_tailwind: bool,
	) -> Self {
		Self {
			map: BTreeMap::new(),
			known,
			kept,
			defer_regions,
			omit_tailwind,
			tracking: false,
			tainted: false,
			keepable: false,
			stale: false,
			base: String::new(),
			scope_cache: [const { None }; SCOPE_CACHE_SLOTS],
		}
	}

	/// Whether `scope`'s CSS is still to be built.
	fn needs(&self, scope: &str) -> bool {
		!self.map.contains_key(scope) && !self.known.is_some_and(|known| known.contains(scope))
	}

	#[inline]
	fn cache_slot(
		classes: &Tailwind,
		kind: NativeKind,
		styles_active: bool,
		base_is_block: bool,
	) -> usize {
		let ptr = classes.ptr_id();

		let kind_tag = match kind {
			NativeKind::View => 0,
			NativeKind::Text => 1,
			NativeKind::Button => 2,
			NativeKind::Pressable => 3,
			NativeKind::ScrollView => 4,
			_ => 5,
		};

		let mixed = (ptr >> 4)
			^ (ptr >> 11)
			^ (kind_tag * 7)
			^ (usize::from(styles_active) << 3)
			^ (usize::from(base_is_block) << 4);
		mixed & (SCOPE_CACHE_SLOTS - 1)
	}
}

/// Marks `root` as a render root whose base defaults apply under `scope`.
pub(crate) fn mark_root(root: &mut VNode, scope: String) {
	if let VNode::Element(el) = root {
		el.set_attr("data-lk-root", scope);
		el.is_root = true;
	}
}

/// Stamps `data-lk-root="<scope>"` onto every embedded native root marked by
/// [`compile_html_with_options`] or [`compile_html_scoped`].
pub(crate) fn mark_native_roots(node: &mut VNode, scope: &str) {
	match node {
		VNode::Element(el) => {
			if el.is_root {
				el.set_attr("data-lk-root", scope.to_owned());
				return;
			}
			for child in &mut el.children {
				mark_native_roots(child, scope);
			}
		}
		VNode::Fragment(children) => {
			for child in children {
				mark_native_roots(child, scope);
			}
		}
		VNode::Island(island) => {
			for child in &mut island.children {
				mark_native_roots(child, scope);
			}
		}
		VNode::Text(_) | VNode::RawHtml(_) => {}
	}
}

/// Compiles an [`HtmlNode`] into a [`VNode`], collecting deduplicated
/// stylesheets and scan metadata from any embedded [`HtmlNode::Native`]
/// elements.
pub fn compile_html(node: &HtmlNode, stylesheets: &mut Vec<String>, scan: &mut TreeScan) -> VNode {
	compile_html_with_options(node, stylesheets, scan, false)
}

/// Like [`compile_html`], merging all embedded [`HtmlNode::Native`] subtrees
/// into one deduplicated stylesheet (a single `Theme::css()` + `defaults()`
/// block and deduplicated element/motion scopes) and optionally omitting
/// inline Tailwind utility rules when `omit_tailwind` is `true`.
pub(crate) fn compile_html_with_options(
	node: &HtmlNode,
	stylesheets: &mut Vec<String>,
	scan: &mut TreeScan,
	omit_tailwind: bool,
) -> VNode {
	let mut sheets = BTreeMap::new();
	let mut has_native = false;
	let mut vnode = compile_html_collect(node, &mut sheets, scan, &mut has_native, omit_tailwind);

	if has_native {
		let (root_scope, stylesheet) = styles::assemble_stylesheet(&sheets);
		mark_native_roots(&mut vnode, &root_scope);

		if !stylesheet.is_empty() {
			stylesheets.push(stylesheet);
		}
	}

	vnode
}

fn compile_html_collect(
	node: &HtmlNode,
	sheets: &mut BTreeMap<String, String>,
	scan: &mut TreeScan,
	has_native: &mut bool,
	omit_tailwind: bool,
) -> VNode {
	match node {
		HtmlNode::Element(el) => VNode::Element(Box::new(compile_html_element_collect(
			el,
			sheets,
			scan,
			has_native,
			omit_tailwind,
		))),
		HtmlNode::Text(text) => VNode::Text(text.clone()),
		HtmlNode::Raw(raw) => VNode::RawHtml(raw.clone()),
		HtmlNode::Fragment(children) => VNode::Fragment(
			children
				.iter()
				.map(|child| compile_html_collect(child, sheets, scan, has_native, omit_tailwind))
				.collect(),
		),
		HtmlNode::Native(element) => {
			*has_native = true;
			let mut compiled =
				compile_scoped_inner((**element).clone(), None, None, false, omit_tailwind);
			if let VNode::Element(el) = &mut compiled.root {
				el.is_root = true;
			}
			for (scope, css) in compiled.sheets {
				sheets.entry(scope).or_insert(css);
			}

			scan.merge(compiled.scan);
			compiled.root
		}
	}
}

/// Consumes an [`HtmlNode`] without deep-cloning embedded [`HtmlNode::Native`]
/// elements, collecting only unseen CSS scopes into `sheets` for incremental
/// browser stylesheet adoption and preserving reactive regions.
#[cfg_attr(
	not(all(target_arch = "wasm32", feature = "csr")),
	expect(
		dead_code,
		reason = "used by browser mount_html_to_body and hydrate_html_body"
	)
)]
pub(crate) fn compile_html_scoped(
	node: HtmlNode,
	known: Option<&ScopeSet>,
	sheets: &mut BTreeMap<String, String>,
	scan: &mut TreeScan,
	has_native: &mut bool,
) -> VNode {
	match node {
		HtmlNode::Element(el) => VNode::Element(Box::new(compile_html_element_scoped(
			el, known, sheets, scan, has_native,
		))),
		HtmlNode::Text(text) => VNode::Text(text),
		HtmlNode::Raw(raw) => VNode::RawHtml(raw),
		HtmlNode::Fragment(children) => VNode::Fragment(
			children
				.into_iter()
				.map(|child| compile_html_scoped(child, known, sheets, scan, has_native))
				.collect(),
		),
		HtmlNode::Native(element) => {
			*has_native = true;
			let mut compiled = compile_scoped_reactive(*element, known, None);
			if let VNode::Element(el) = &mut compiled.root {
				el.is_root = true;
			}
			for (scope, css) in compiled.sheets {
				sheets.entry(scope).or_insert(css);
			}

			scan.merge(compiled.scan);
			compiled.root
		}
	}
}

#[cfg_attr(
	not(all(target_arch = "wasm32", feature = "csr")),
	expect(dead_code, reason = "used by compile_html_scoped")
)]
fn compile_html_element_scoped(
	el: HtmlElement,
	known: Option<&ScopeSet>,
	sheets: &mut BTreeMap<String, String>,
	scan: &mut TreeScan,
	has_native: &mut bool,
) -> VElement {
	let mut out = VElement::new(el.tag);
	out.namespace = el.namespace;
	out.attrs.reserve(el.attrs.len());

	for (name, value) in el.attrs {
		if name == "data-lk-key" {
			out.key.clone_from(&value);
		}

		out.attrs.push((Cow::Owned(name), value));
	}

	out.children = el
		.children
		.into_iter()
		.map(|child| compile_html_scoped(child, known, sheets, scan, has_native))
		.collect();
	out
}

fn compile_html_element_collect(
	el: &HtmlElement,
	sheets: &mut BTreeMap<String, String>,
	scan: &mut TreeScan,
	has_native: &mut bool,
	omit_tailwind: bool,
) -> VElement {
	let mut out = VElement::new(el.tag.clone());
	out.namespace = el.namespace;

	for (name, value) in &el.attrs {
		if name == "data-lk-key" {
			out.key.clone_from(value);
		}

		out.attrs.push((Cow::Owned(name.clone()), value.clone()));
	}

	out.children = el
		.children
		.iter()
		.map(|child| compile_html_collect(child, sheets, scan, has_native, omit_tailwind))
		.collect();
	out
}

fn scan_element_tree(element: &Element, labels: &mut Labels, scan: &mut TreeScan) {
	if !element.props.rare.is_unset() {
		if element.props.focused == Some(true) || element.props.focus_request.is_some() {
			scan.wants_focus = true;
		}

		if element.props.scroll_offset.is_some() {
			scan.scrolls = true;
		}

		if element.props.reveal.is_some() {
			scan.reveals = true;
		}
	}

	if matches!(element.kind, NativeKind::Modal | NativeKind::Popover) {
		scan.has_overlays = true;
	}

	if element.kind == NativeKind::Radio {
		scan.has_radios = true;
	}

	labels.record(element);

	for child in &element.children {
		scan_element_tree(child, labels, scan);
	}
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Inherited {
	pub(crate) root: bool,
	pub(crate) enabled: bool,
	pub(crate) hidden: bool,
	pub(crate) stagger: Duration,
}

impl Inherited {
	const ROOT: Self = Self {
		root: true,
		enabled: true,
		hidden: false,
		stagger: Duration::ZERO,
	};
}

/// Whether `element` reads or feeds the rest of the tree, so a subtree
/// holding it cannot be kept from an earlier render: a value bound to a
/// signal, a reactive region, an id other elements name, a focus, scroll or
/// reveal request, or an overlay.
fn depends_on_tree(element: &Element) -> bool {
	let props = &element.props;
	element.has_region()
		|| !element.bindings().is_empty()
		|| (!props.rare.is_unset()
			&& (props.id.is_some()
				|| props.focused == Some(true)
				|| props.focus_request.is_some()
				|| props.scroll_offset.is_some()
				|| props.reveal.is_some()))
		|| matches!(element.kind, NativeKind::Modal | NativeKind::Popover)
}

fn announce_read_only(kind: NativeKind, props: &mut NativeProps) {
	if kind.is_text_field() && props.read_only == Some(true) {
		let aria = props.aria_mut();
		aria.read_only = aria.read_only.or(Some(true));
	}
}

fn link_href(kind: NativeKind, props: &mut NativeProps) -> Option<String> {
	const HINT: &str = "Opens in a new tab";

	if kind != NativeKind::Pressable {
		return None;
	}

	let href = props.href()?.to_owned();

	if props.link_target() == LinkTarget::NewTab {
		let aria = props.aria_mut();
		aria.description = Some(match aria.description.take() {
			Some(description) => format!("{description} {HINT}"),
			None => HINT.to_owned(),
		});
	}

	Some(href)
}

fn scroll_target(offset: ScrollOffset) -> String {
	let animated = if offset.animated { " smooth" } else { "" };
	format!("{} {}{animated}", offset.x, offset.y)
}

fn reveal_target(reveal: RevealRequest) -> String {
	format!("{} {}", reveal.serial, reveal.align.as_str())
}

const fn capitalize_value(capitalize: Capitalize) -> &'static str {
	match capitalize {
		Capitalize::None => "none",
		Capitalize::Words => "words",
		Capitalize::Sentences => "sentences",
		Capitalize::Characters => "characters",
	}
}

fn resolve_element_class_and_sheet(
	element: &Element,
	base: &str,
	styles_active: bool,
	has_rare: bool,
	sheets: &mut Sheets<'_>,
) -> String {
	let base_is_empty = base.is_empty();
	let base_is_block = !base_is_empty && base == "display:block;";
	let cache_slot = ((base_is_empty || base_is_block) && !has_rare).then(|| {
		Sheets::cache_slot(
			element.classes(),
			element.kind,
			styles_active,
			base_is_block,
		)
	});

	if let Some(slot) = cache_slot
		&& let Some(entry) = &sheets.scope_cache[slot]
		&& entry.classes.same_arc(element.classes())
		&& entry.kind == element.kind
		&& entry.styles_active == styles_active
		&& entry.base_is_block == base_is_block
	{
		return entry.class_attr.clone();
	}

	// The class attribute: the utilities, then the scope, in one allocation.
	let utilities = element.classes().classes();
	let mut class = String::with_capacity(utilities.len() + 1 + styles::SCOPE_LEN);
	class.push_str(utilities);

	if !class.is_empty() {
		class.push(' ');
	}

	let scope_start = class.len();
	styles::push_style_scope(&mut class, base, utilities, element.kind, styles_active);
	let scope = &class[scope_start..];

	if sheets.needs(scope) {
		let motion = if has_rare {
			styles::motion_rules(&element.props)
		} else {
			String::new()
		};

		let sheet = styles::scoped_sheet_with_tailwind(
			scope,
			base,
			element.classes(),
			element.kind,
			styles_active,
			&motion,
			sheets.omit_tailwind,
		);
		sheets.map.insert(scope.to_owned(), sheet);
	}

	if let Some(slot) = cache_slot {
		sheets.scope_cache[slot] = Some(ScopeCacheEntry {
			classes: element.classes().clone(),
			kind: element.kind,
			styles_active,
			base_is_block,
			class_attr: class.clone(),
		});
	}

	class
}

#[expect(
	clippy::too_many_lines,
	clippy::cognitive_complexity,
	reason = "single-pass element compilation covers every NativeKind without extra allocations"
)]
fn compile_element_node(
	mut element: Element,
	inherited: Inherited,
	ancestors: &[Handlers],
	sheets: &mut Sheets<'_>,
	labels: &Labels,
	path: &NodePath,
) -> VNode {
	if element.is_kept() {
		let kept = element
			.memo_hash()
			.and_then(|hash| sheets.kept?.get(hash, inherited));
		let Some(kept) = kept else {
			sheets.stale = true;

			return VNode::Fragment(Vec::new());
		};
		sheets.keepable = true;

		return kept.clone();
	}

	let shown = element.shown_memo();
	let tracking = sheets.tracking || shown.is_some();
	let outer_tracking = std::mem::replace(&mut sheets.tracking, tracking);
	let outer_tainted =
		std::mem::replace(&mut sheets.tainted, tracking && depends_on_tree(&element));

	let deferred_region = if sheets.defer_regions {
		element.take_region()
	} else {
		None
	};

	let has_rare = !element.props.rare.is_unset();
	let named = element.props.names_itself();
	let aria_ref = element.props.aria();
	let base_tag = semantics::tag(element.kind, aria_ref, named, element.children.is_empty());

	let devtools = path.attributes(&element);
	let mut base = std::mem::take(&mut sheets.base);
	base.clear();
	styles::delta_into_with_tag(&mut base, &element, inherited.root, base_tag);

	let scrolls = element.kind == NativeKind::ScrollView
		|| (!element.style.is_default()
			&& (element.style.overflow == Overflow::Scroll
				|| element.style.overflow_x == Some(Overflow::Scroll)
				|| element.style.overflow_y == Some(Overflow::Scroll)))
		|| element.classes().may_scroll();
	let styles_active = element.classes().active_class().is_some();
	let motion = if has_rare {
		element
			.props
			.motion
			.as_deref()
			.map(|props| styles::motion_css(props, inherited.stagger))
			.unwrap_or_default()
	} else {
		styles::MotionCss::default()
	};

	let class = resolve_element_class_and_sheet(&element, &base, styles_active, has_rare, sheets);

	sheets.base = base;

	let motion_scope = (!motion.rules.is_empty()).then(|| styles::motion_scope(&motion.rules));

	if let Some(mscope) = &motion_scope
		&& sheets.needs(mscope)
	{
		let selector = format!("[data-lk-motion=\"{mscope}\"]");
		sheets.map.insert(
			mscope.clone(),
			motion.rules.replace(styles::MOTION_SELECTOR, &selector),
		);
	}

	if let Some((name, keyframes)) = motion.keyframes
		&& sheets.needs(&name)
	{
		sheets.map.insert(name, keyframes);
	}

	if has_rare
		&& (element.props.draws_own_focus() || element.props.focus_indicator().is_some())
		&& sheets.needs(styles::DRAWN_FOCUS_SCOPE)
	{
		sheets.map.insert(
			styles::DRAWN_FOCUS_SCOPE.to_owned(),
			styles::DRAWN_FOCUS.to_owned(),
		);
	}

	let child_stagger = if has_rare {
		element
			.props
			.motion
			.as_deref()
			.and_then(|props| props.stagger)
			.unwrap_or_default()
	} else {
		Duration::ZERO
	};

	let element_key = element.element_key().map(|k| format!("{k:016x}"));
	let memo_hash = element.memo_hash();
	let bindings = (!element.bindings().is_empty()).then(|| Box::new(element.bindings().clone()));
	let handlers: Option<Handlers> =
		(!element.handlers().is_empty()).then(|| element.handlers().to_vec().into());
	let owned_chain: Option<Vec<Handlers>> = handlers.as_ref().map(|current| {
		let mut chain = Vec::with_capacity(ancestors.len() + 1);
		chain.extend_from_slice(ancestors);
		chain.push(Arc::clone(current));
		chain
	});
	let chain_slice: &[Handlers] = owned_chain.as_deref().unwrap_or(ancestors);

	let kind = element.kind;
	let mut props = element.props;
	let id = if has_rare {
		props.rare.get_mut_if_set().and_then(|rare| rare.id.take())
	} else {
		None
	};

	if has_rare {
		announce_read_only(kind, &mut props);
	}
	let test_id = if has_rare {
		props.test_id().map(str::to_owned)
	} else {
		None
	};

	// `data-*` attributes are for scripts that enhance server-rendered HTML,
	// such as an MCP Apps widget, so the wasm client leaves them out.
	#[cfg(not(target_arch = "wasm32"))]
	let data_attrs: Vec<(String, String)> = if has_rare {
		props
			.data_attributes()
			.map(|(name, value)| (name.to_owned(), value.to_owned()))
			.collect()
	} else {
		Vec::new()
	};

	let focus_ring = (has_rare && props.draws_own_focus()).then(|| String::from("drawn"));
	let focus_indicator = if has_rare {
		props.focus_indicator().map(|shows| {
			match shows {
				leptoskit_native::FocusIndicator::WhileFocused => "focused",
				leptoskit_native::FocusIndicator::WhileFocusVisible => "focus-visible",
			}
			.to_owned()
		})
	} else {
		None
	};

	let enabled = inherited.enabled && props.enabled.unwrap_or(true);
	let href = if has_rare {
		link_href(kind, &mut props)
	} else {
		None
	};

	let is_link = href.is_some();
	let hidden = inherited.hidden || (has_rare && props.aria().hidden == Some(true));
	let decorative = kind == NativeKind::Vector && !named && props.aria().role.is_none();
	let label_for = labels.target(kind, base_tag, &props, id.as_deref());
	let tag = if label_for.is_some() {
		Tag::Label
	} else {
		base_tag
	};
	let label = if has_rare {
		props.accessibility_label.clone()
	} else {
		None
	}
	.or_else(|| (kind == NativeKind::ActivityIndicator).then(|| "Loading".to_owned()));
	let tooltip = if has_rare {
		props.tooltip.clone()
	} else {
		None
	};

	let custom_control = has_rare && semantics::custom_control(kind, props.aria());
	let focused = has_rare && props.focused == Some(true);
	let scroll = if has_rare {
		props.scroll_offset.map(scroll_target)
	} else {
		None
	};
	let focus_request = if has_rare {
		props.focus_request.as_ref().map(u64::to_string)
	} else {
		None
	};
	let reveal = if has_rare {
		props.reveal.map(reveal_target)
	} else {
		None
	};

	// Scroll events reach only the element that scrolls, so only an element
	// that can scroll listens for them.
	let scroll_chain = (scrolls
		&& chain_slice.iter().any(|group| {
			group
				.iter()
				.any(|entry| entry.event == NativeEventSlot::Scroll)
		}))
	.then(|| chain_slice.to_vec());
	let needs_chain = matches!(
		kind,
		NativeKind::TextInput
			| NativeKind::TextArea
			| NativeKind::PasswordInput
			| NativeKind::Switch
			| NativeKind::Checkbox
			| NativeKind::Radio
			| NativeKind::Slider
			| NativeKind::Select
			| NativeKind::NumberInput
			| NativeKind::FileInput
			| NativeKind::ColorPicker
			| NativeKind::Modal
			| NativeKind::Popover
	);
	let control_chain = if needs_chain {
		chain_slice.to_vec()
	} else {
		Vec::new()
	};

	let region = deferred_region.map(|region| {
		Box::new(VRegion {
			region,
			inherited: Inherited {
				root: false,
				enabled,
				hidden,
				stagger: Duration::ZERO,
			},
			child_stagger,
			ancestors: chain_slice.to_vec(),
		})
	});

	let child_nodes: Vec<VNode> = if region.is_some() || element.children.is_empty() {
		Vec::new()
	} else {
		#[cfg(feature = "devtools")]
		let child_paths = path.children(&element.children);

		element
			.children
			.into_iter()
			.enumerate()
			.map(|(index, child)| {
				let next = Inherited {
					root: false,
					enabled,
					hidden,
					stagger: child_stagger.saturating_mul(u32::try_from(index).unwrap_or(u32::MAX)),
				};
				#[cfg(feature = "devtools")]
				let child_path = &child_paths[index];
				#[cfg(not(feature = "devtools"))]
				let child_path = path;
				compile_element_node(child, next, chain_slice, sheets, labels, child_path)
			})
			.collect()
	};

	let mut semantic_attrs = if !has_rare
		&& !hidden
		&& !decorative
		&& !matches!(
			kind,
			NativeKind::Rive
				| NativeKind::Scene3d
				| NativeKind::Canvas
				| NativeKind::Video
				| NativeKind::Camera
				| NativeKind::Map
				| NativeKind::LivePhoto
		) {
		Vec::new()
	} else {
		semantics::attributes(
			id,
			props.aria(),
			kind,
			tag,
			hidden || decorative,
			custom_control,
		)
	};

	if let Some(dir) = semantics::dir(element.style.direction) {
		semantic_attrs.push((Cow::Borrowed("dir"), dir.to_owned()));
	}

	if has_rare && let Some(language) = props.language() {
		semantic_attrs.push((Cow::Borrowed("lang"), language.to_owned()));
	}

	let is_text_input = kind.is_text_field();

	let mut content_nodes = Vec::new();
	let mut input_text = None;

	if is_text_input {
		input_text = props.text.take();
	} else if kind == NativeKind::RichText {
		// Web renders the sanitized HTML fragment via `props.rich_html()`;
		// `props.text` carries the plain-text fallback for native/TUI hosts.
		let _ = props.text.take();
	} else if has_rare
		&& let Some(spans) = props
			.rare
			.get_mut_if_set()
			.and_then(|rare| rare.spans.take())
	{
		content_nodes.extend(spans.into_iter().map(|span| compile_span(span, sheets)));
	} else if let Some(text) = props.text.take()
		&& !text.is_empty()
	{
		content_nodes = vec![VNode::Text(text)];
	}

	let typed_label = if matches!(kind, NativeKind::Image | NativeKind::Canvas) {
		label.clone()
	} else {
		None
	};

	let mut out = build_typed_velement(
		kind,
		tag,
		props,
		input_text,
		content_nodes,
		child_nodes,
		enabled,
		href,
		typed_label,
	);

	// Room for `data-lk-style` + `class` plus semantic attrs so common nodes don't regrow.
	out.attrs.reserve(2 + semantic_attrs.len());
	out.key = element_key;
	out.memo_hash = memo_hash;
	out.bindings = bindings;
	out.region = region;
	out.handlers = handlers;
	out.control_chain = control_chain;
	out.scroll_chain = scroll_chain;

	if tracking {
		sheets.tainted |=
			out.region.is_some() || out.scroll_chain.is_some() || !out.control_chain.is_empty();
	}

	out.keepable = shown.map(|shown| Keepable {
		shown,
		inherited,
		independent: !sheets.tainted,
	});
	sheets.keepable |= shown.is_some() && !sheets.tainted;
	sheets.tainted |= outer_tainted;
	sheets.tracking = outer_tracking;
	out.kind = Some(kind);
	out.is_link = is_link;
	out.is_custom_control = custom_control;

	out.set_bool_attr("data-lk-style", true);
	out.set_attr_opt("data-lk-motion", motion_scope);
	out.set_attr_opt("data-lk-node", devtools.node);
	out.set_attr_opt("data-lk-key", devtools.key);
	out.set_attr_opt("data-lk-source", devtools.source);
	out.set_attr_opt("data-lk-kind", devtools.kind);
	out.set_attr_opt("data-lk-component", devtools.component.map(str::to_owned));

	if focused {
		out.set_attr("data-lk-focus", "true");
	}

	out.set_attr_opt("data-lk-focus-request", focus_request);
	out.set_attr_opt("data-lk-reveal", reveal);
	out.set_attr_opt("data-lk-scroll", scroll);
	out.set_attr_opt("for", label_for);
	// The scope is a class, not an attribute value: a browser that adopts a
	// sheet of new class rules restyles only the elements with those
	// classes, where new attribute rules restyle every element that has the
	// attribute.
	out.set_attr("class", class);
	out.set_attr_opt("aria-label", label);
	out.set_attr_opt("title", tooltip);

	if !enabled {
		out.set_attr("aria-disabled", "true");
	}

	#[cfg(not(target_arch = "wasm32"))]
	for (name, value) in data_attrs {
		out.set_attr(name, value);
	}

	out.set_attr_opt("data-testid", test_id);
	out.set_attr_opt("data-lk-focus-ring", focus_ring);
	out.set_attr_opt("data-lk-focus-indicator", focus_indicator);

	for (name, value) in semantic_attrs {
		out.set_attr(name, value);
	}

	VNode::Element(Box::new(out))
}

/// An element's own content, then its children, without copying the children
/// when it has no content of its own.
fn joined(mut content: Vec<VNode>, children: Vec<VNode>) -> Vec<VNode> {
	if content.is_empty() {
		return children;
	}

	content.extend(children);
	content
}

/// A run of text. Its look is a class with a rule in the scoped sheets, as an
/// element's is, because a content policy may forbid `style` attributes.
fn compile_span(span: TextSpan, sheets: &mut Sheets<'_>) -> VNode {
	let style = styles::span_css(&span);
	let safe_href = span
		.href
		.filter(|href| leptoskit_native::props::is_safe_href(href));
	let mut el = if safe_href.is_some() {
		VElement::new("a")
	} else {
		VElement::new("span")
	};

	if let Some(href) = safe_href {
		el.set_attr("href", href);
	}

	if !style.is_empty() {
		let scope = styles::span_scope(&style);

		if sheets.needs(&scope) {
			let sheet = styles::span_sheet(&scope, &style);
			sheets.map.insert(scope.clone(), sheet);
		}

		el.set_attr("class", scope);
	}

	if !span.text.is_empty() {
		el.children.push(VNode::Text(span.text));
	}

	VNode::Element(Box::new(el))
}

#[expect(
	clippy::too_many_arguments,
	clippy::too_many_lines,
	reason = "exhaustive match across NativeKind variants keeps tag construction flat"
)]
fn build_typed_velement(
	kind: NativeKind,
	tag: Tag,
	props: NativeProps,
	input_text: Option<String>,
	content_nodes: Vec<VNode>,
	child_nodes: Vec<VNode>,
	enabled: bool,
	href: Option<String>,
	label: Option<String>,
) -> VElement {
	match kind {
		NativeKind::View | NativeKind::ScrollView => {
			let mut el = VElement::new(tag.as_str());
			if tag != Tag::Rule {
				el.children = joined(content_nodes, child_nodes);
			}

			el
		}
		NativeKind::Form => {
			let mut el = VElement::new("form");
			el.set_attr_opt("action", props.form_action().map(str::to_owned));
			el.set_attr_opt("method", props.form_method().map(|m| m.as_str().to_owned()));
			el.set_attr_opt(
				"enctype",
				props.form_enctype().map(|e| e.as_str().to_owned()),
			);
			el.set_bool_attr("novalidate", props.form_novalidate());
			el.children = joined(content_nodes, child_nodes);
			el
		}
		NativeKind::Text | NativeKind::TextRun => {
			let tag_name = match tag {
				Tag::Heading(_) | Tag::Label => tag.as_str(),
				_ => "span",
			};

			let mut el = VElement::new(tag_name);
			el.children = joined(content_nodes, child_nodes);
			el
		}
		NativeKind::Button => {
			let button_type = props.button_type();
			let name = props.name().map(str::to_owned);
			let value = props.value.clone();
			let mut el = VElement::new("button");
			el.set_attr("type", button_type.as_str());
			el.set_attr_opt("name", name);
			el.set_attr_opt("value", value);
			el.set_bool_attr("disabled", !enabled);
			el.children = joined(content_nodes, child_nodes);
			el
		}
		NativeKind::Pressable => {
			if let Some(href) = href {
				let target = enabled
					.then(|| props.link_target_attr().map(str::to_owned))
					.flatten();
				let rel = if enabled {
					if target.as_deref() == Some("_blank") {
						Some(leptoskit_native::rich_text::merge_blank_rel(
							props.link_rel(),
						))
					} else {
						props.link_rel().map(str::to_owned)
					}
				} else {
					None
				};

				let download = enabled
					.then(|| props.download().map(str::to_owned))
					.flatten();
				let mut el = VElement::new("a");

				if enabled {
					el.set_attr("href", href);
				}

				el.set_attr_opt("target", target);
				el.set_attr_opt("rel", rel);
				el.set_attr_opt("download", download);
				el.children = child_nodes;
				el
			} else {
				let mut el = VElement::new("button");
				el.set_attr("type", "button");
				el.set_bool_attr("disabled", !enabled);
				el.children = child_nodes;
				el
			}
		}
		NativeKind::Image => {
			let mut el = VElement::new("img");
			el.set_attr(
				"src",
				leptoskit_native::asset::web_url(props.source.as_deref().unwrap_or_default())
					.into_owned(),
			);
			el.set_attr("alt", label.unwrap_or_default());
			el
		}
		NativeKind::Rive => {
			let mut el = VElement::new("canvas");
			el.set_attr(
				"data-lk-running",
				if props.running == Some(true) {
					"true"
				} else {
					"false"
				},
			);
			el
		}

		NativeKind::Scene3d => {
			let mut el = VElement::new("canvas");
			el.set_attr_opt("data-lk-scene3d", props.scene3d.map(|s| s.to_string()));
			el
		}
		NativeKind::Canvas => {
			let mut el = VElement::new("canvas");
			el.set_attr_opt("data-lk-canvas", props.canvas.map(|c| c.to_string()));
			el
		}
		NativeKind::Video => {
			let mut el = VElement::new("video");
			el.set_attr_opt("data-lk-video", props.video.map(|v| v.to_string()));
			el.set_bool_attr("playsinline", true);
			el
		}
		NativeKind::Camera => {
			let mut el = VElement::new("video");
			el.set_attr_opt("data-lk-camera", props.camera.map(|c| c.to_string()));
			el.set_bool_attr("playsinline", true);
			el.set_bool_attr("muted", true);
			el.set_bool_attr("autoplay", true);
			el
		}
		NativeKind::Map => {
			let mut el = VElement::new("div");
			el.set_attr_opt("data-lk-map", props.map.map(|m| m.to_string()));
			el
		}
		NativeKind::LivePhoto => {
			let mut el = VElement::new("div");
			el.set_attr_opt(
				"data-lk-live-photo",
				props.live_photo.map(|p| p.to_string()),
			);
			el
		}
		NativeKind::CanvistEditor => {
			let rare = props.rare.into_props();
			let mut el = VElement::new("div");
			el.set_attr_opt(
				"data-lk-canvist-editor",
				rare.canvist_editor.map(|e| e.to_string()),
			);
			el.set_attr_opt("data-lk-placeholder", rare.placeholder);
			el.set_bool_attr("data-lk-read-only", rare.read_only == Some(true));
			el
		}
		NativeKind::HiddenInput
		| NativeKind::TextArea
		| NativeKind::TextInput
		| NativeKind::PasswordInput
		| NativeKind::Switch
		| NativeKind::Checkbox
		| NativeKind::Radio
		| NativeKind::Slider
		| NativeKind::Select
		| NativeKind::NumberInput
		| NativeKind::FileInput
		| NativeKind::ColorPicker => build_form_control_velement(kind, props, input_text, enabled),
		NativeKind::LinearProgressIndicator => {
			let mut el = VElement::new("progress");
			el.set_attr("max", "1");
			if let Progress::Determinate(value) = props.progress.unwrap_or_default() {
				el.set_attr("value", value.get().to_string());
			}

			el
		}
		NativeKind::ActivityIndicator => {
			let running = props.running.unwrap_or(true);
			let flag = if running { "true" } else { "false" };
			let mut el = VElement::new("span");
			el.set_attr("role", "progressbar");
			if !running {
				el.set_attr("aria-hidden", "true");
			}

			el.set_attr("aria-busy", flag);
			el.set_attr("data-lk-running", flag);
			el
		}
		NativeKind::Vector => {
			let mut el = VElement::new("span");
			if props.names_itself() && props.aria().role.is_none() {
				el.set_attr("role", "img");
			}

			let svg = styles::vector_svg(props.drawing.as_ref());
			let mut dummy_sheets = BTreeMap::new();
			let mut dummy_scan = TreeScan::default();
			let mut dummy_has_native = false;
			el.children
				.push(VNode::Element(Box::new(compile_html_element_collect(
					&svg,
					&mut dummy_sheets,
					&mut dummy_scan,
					&mut dummy_has_native,
					false,
				))));
			el
		}
		NativeKind::Modal => {
			let overlay = props.rare.into_props().overlay.unwrap_or_default();
			let mut el = VElement::new("dialog");
			el.set_attr(
				"data-lk-modal",
				if overlay.open { "open" } else { "closed" },
			);
			el.set_attr_opt("data-lk-initial-focus", overlay.initial_focus);
			if cfg!(not(target_arch = "wasm32")) && overlay.open {
				el.set_attr("open", "");
			}

			el.children = child_nodes;
			el
		}
		NativeKind::Popover => {
			let overlay = props.rare.into_props().overlay.unwrap_or_default();
			let mut el = VElement::new("div");
			el.set_attr("popover", "auto");
			el.set_attr(
				"data-lk-popover",
				if overlay.open { "open" } else { "closed" },
			);
			el.set_attr_opt("data-lk-anchor", overlay.anchor);
			el.set_attr("data-lk-placement", overlay.placement.as_str());
			el.set_attr_opt("data-lk-initial-focus", overlay.initial_focus);
			el.children = child_nodes;
			el
		}
		NativeKind::RichText => {
			let mut el = VElement::new("div");
			el.set_attr("data-lk-rich-text", "true");
			if let Some(html) = props.rich_html()
				&& !html.is_empty()
			{
				el.children.push(VNode::RawHtml(RawHtml::trusted(html)));
			}
			el
		}
		NativeKind::Custom(name) => {
			panic!("leptoskit_web does not support platform-specific Custom widget `{name}`")
		}
	}
}

#[expect(
	clippy::too_many_lines,
	reason = "flat match over HTML form controls avoids extra wrapper allocations"
)]
fn build_form_control_velement(
	kind: NativeKind,
	props: NativeProps,
	input_text: Option<String>,
	enabled: bool,
) -> VElement {
	match kind {
		NativeKind::HiddenInput => {
			let name = props.name().map(str::to_owned);
			let value = props.value.clone().unwrap_or_default();
			let mut el = VElement::new("input");
			el.set_attr("type", "hidden");
			el.set_attr_opt("name", name);
			el.set_attr("value", value.clone());
			el.set_bool_attr("disabled", !enabled);
			el.set_prop("value", value);
			el
		}
		NativeKind::TextArea => {
			let name = props.name().map(str::to_owned);
			let required = props.required();
			let rare = props.rare.into_props();
			let value = rare.value.or(input_text);
			let autocorrect = rare.autocorrect.is_some_and(|a| !a);
			let mut el = VElement::new("textarea");
			el.set_attr_opt("name", name);
			el.set_bool_attr("disabled", !enabled);
			el.set_bool_attr("required", required);
			el.set_attr("placeholder", rare.placeholder.unwrap_or_default());
			el.set_attr_opt("autocomplete", rare.autocomplete);
			el.set_bool_attr("readonly", rare.read_only == Some(true));
			el.set_attr_opt("maxlength", rare.max_length.map(|l| l.to_string()));
			el.set_attr_opt(
				"autocapitalize",
				rare.capitalize.map(|c| capitalize_value(c).to_owned()),
			);
			if autocorrect {
				el.set_attr("autocorrect", "off");
				el.set_attr("spellcheck", "false");
			}

			if let Some(value) = value {
				el.set_attr("data-lk-value", value.clone());
				el.set_prop("value", value.clone());
				if !value.is_empty() {
					el.children.push(VNode::Text(value));
				}
			}

			el
		}
		NativeKind::TextInput | NativeKind::PasswordInput => {
			let name = props.name().map(str::to_owned);
			let required = props.required();
			let pattern = props.pattern().map(str::to_owned);
			let (min, max, step) = if kind == NativeKind::TextInput {
				(
					props.min().map(str::to_owned),
					props.max().map(str::to_owned),
					props.step().map(str::to_owned),
				)
			} else {
				(None, None, None)
			};

			let rare = props.rare.into_props();
			let value = rare.value.or(input_text);
			let keyboard =
				(kind == NativeKind::TextInput).then_some(rare.keyboard.unwrap_or_default());
			let (typed, input_mode) = match keyboard {
				Some(Keyboard::Email) => (Some("email"), None),
				Some(Keyboard::Phone) => (Some("tel"), None),
				Some(Keyboard::Url) => (Some("url"), None),
				Some(Keyboard::Search) => (Some("search"), None),
				Some(Keyboard::Date) => (Some("date"), None),
				Some(Keyboard::Time) => (Some("time"), None),
				Some(Keyboard::DateTime) => (Some("datetime-local"), None),
				Some(Keyboard::Number) => (None, Some("numeric")),
				Some(Keyboard::Decimal) => (None, Some("decimal")),
				_ => (None, None),
			};
			let input_type = typed.unwrap_or(if kind == NativeKind::PasswordInput {
				"password"
			} else {
				"text"
			});

			let autocorrect =
				kind != NativeKind::PasswordInput && rare.autocorrect.is_some_and(|a| !a);

			let mut el = VElement::new("input");
			el.set_attr("type", input_type);
			el.set_attr_opt("name", name);
			el.set_bool_attr("disabled", !enabled);
			el.set_bool_attr("required", required);
			el.set_attr_opt("pattern", pattern);
			el.set_attr("placeholder", rare.placeholder.unwrap_or_default());
			el.set_attr_opt("autocomplete", rare.autocomplete);
			el.set_attr_opt("inputmode", input_mode.map(str::to_owned));
			el.set_attr_opt("min", min);
			el.set_attr_opt("max", max);
			el.set_attr_opt("step", step);
			el.set_bool_attr("readonly", rare.read_only == Some(true));
			el.set_attr_opt("maxlength", rare.max_length.map(|l| l.to_string()));
			el.set_attr_opt(
				"autocapitalize",
				rare.capitalize
					.filter(|_| kind == NativeKind::TextInput)
					.map(|c| capitalize_value(c).to_owned()),
			);
			if autocorrect {
				el.set_attr("autocorrect", "off");
				el.set_attr("spellcheck", "false");
			}

			el.set_attr_opt(
				"enterkeyhint",
				rare.submit_label
					.filter(|_| kind == NativeKind::TextInput)
					.map(|s| s.wire_name().to_owned()),
			);
			set_field_value(&mut el, value);
			el
		}
		NativeKind::Switch | NativeKind::Checkbox | NativeKind::Radio => {
			let checked = props.checked.unwrap_or(false);
			let name = props.name().map(str::to_owned);
			let value = props.value.clone();
			let required = props.required();
			let indeterminate = kind == NativeKind::Checkbox && props.indeterminate();
			let radio_group = if kind == NativeKind::Radio {
				props.radio_group.as_ref().map(|g| g.name().to_owned())
			} else {
				None
			};

			let mut el = VElement::new("input");
			el.set_attr(
				"type",
				if radio_group.is_some() {
					"radio"
				} else {
					"checkbox"
				},
			);
			if kind == NativeKind::Switch {
				el.set_attr("role", "switch");
			}

			el.set_attr_opt("name", name);
			el.set_attr_opt("value", value);
			el.set_bool_attr("disabled", !enabled);
			el.set_bool_attr("required", required);
			el.set_bool_attr("checked", checked);
			let flag = if checked { "true" } else { "false" };
			el.set_attr("data-lk-checked", flag);
			el.set_prop("checked", flag);
			if kind == NativeKind::Checkbox {
				if indeterminate {
					el.set_attr("aria-checked", "mixed");
					el.set_attr("data-lk-indeterminate", "true");
				}

				el.set_prop(
					"indeterminate",
					if indeterminate { "true" } else { "false" },
				);
			}

			el.set_attr_opt("data-lk-radio-group", radio_group);
			el
		}
		NativeKind::Slider => {
			let name = props.name().map(str::to_owned);
			let state = props.slider.unwrap_or_default();
			let mut el = VElement::new("input");
			el.set_attr("type", "range");
			el.set_attr_opt("name", name);
			el.set_bool_attr("disabled", !enabled);
			el.set_attr("min", state.min().to_string());
			el.set_attr("max", state.max().to_string());
			el.set_attr(
				"step",
				state
					.step()
					.map_or_else(|| "any".to_owned(), |s| s.to_string()),
			);
			let value = state.value().to_string();
			el.set_attr("value", value.clone());
			el.set_attr("data-lk-value", value.clone());
			el.set_prop("value", value);
			el.slider = Some(state);
			el
		}
		NativeKind::Select => build_select_velement(props, enabled),
		NativeKind::NumberInput => build_number_velement(props, input_text, enabled),
		NativeKind::FileInput => build_file_velement(props, enabled),
		NativeKind::ColorPicker => build_color_velement(props, enabled),
		_ => unreachable!("non-form-control kind routed to build_form_control_velement"),
	}
}

/// Shows the app's value in a field, and has the field go back to it after
/// each change. A field without one belongs to the person typing in it.
fn set_field_value(el: &mut VElement, value: Option<String>) {
	if let Some(value) = value {
		el.set_attr("value", value.clone());
		el.set_attr("data-lk-value", value.clone());
		el.set_prop("value", value);
	}
}

fn build_number_velement(
	props: NativeProps,
	input_text: Option<String>,
	enabled: bool,
) -> VElement {
	let name = props.name().map(str::to_owned);
	let required = props.required();
	let min = props.numeric_min().map(str::to_owned);
	let max = props.numeric_max().map(str::to_owned);
	let step = props.step().map(str::to_owned);
	let rare = props.rare.into_props();
	let value = rare.value.or(input_text);

	let mut el = VElement::new("input");
	el.set_attr("type", "number");
	el.set_attr_opt("name", name);
	el.set_bool_attr("disabled", !enabled);
	el.set_bool_attr("required", required);
	el.set_bool_attr("readonly", rare.read_only == Some(true));
	el.set_attr_opt("placeholder", rare.placeholder.filter(|p| !p.is_empty()));
	el.set_attr_opt("autocomplete", rare.autocomplete);

	el.set_attr_opt("min", min);
	el.set_attr_opt("max", max);
	el.set_attr_opt("step", step);
	set_field_value(&mut el, value);
	el
}

fn build_file_velement(props: NativeProps, enabled: bool) -> VElement {
	let name = props.name().map(str::to_owned);
	let required = props.required();
	let multiple = props.multiple();
	let accept = props.accept().map(str::to_owned);
	let rare = props.rare.into_props();

	let mut el = VElement::new("input");
	el.set_attr("type", "file");
	el.set_attr_opt("name", name);
	el.set_attr_opt("accept", accept);
	el.set_bool_attr("multiple", multiple);
	el.set_bool_attr("disabled", !enabled);
	el.set_bool_attr("required", required);

	if let Some(selected) = rare.value.filter(|v| !v.is_empty()) {
		el.set_attr("data-lk-value", selected);
	}

	el
}

fn build_color_velement(props: NativeProps, enabled: bool) -> VElement {
	let name = props.name().map(str::to_owned);
	let required = props.required();
	let rare = props.rare.into_props();
	let value = rare
		.value
		.as_deref()
		.and_then(normalize_hex_color)
		.unwrap_or_else(|| "#000000".to_owned());

	let mut el = VElement::new("input");
	el.set_attr("type", "color");
	el.set_attr_opt("name", name);
	el.set_bool_attr("disabled", !enabled);
	el.set_bool_attr("required", required);
	el.set_attr("value", value.clone());
	el.set_attr("data-lk-value", value.clone());
	el.set_prop("value", value);

	el
}

fn normalize_hex_color(raw: &str) -> Option<String> {
	let trimmed = raw.trim();
	let hex = trimmed.strip_prefix('#')?;

	if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
		Some(format!("#{}", hex.to_ascii_lowercase()))
	} else {
		None
	}
}

fn build_select_velement(props: NativeProps, enabled: bool) -> VElement {
	let name = props.name().map(str::to_owned);
	let required = props.required();
	let multiple = props.multiple();
	let rare = props.rare.into_props();
	let selected_value = rare.value.unwrap_or_default();
	let placeholder = rare.placeholder.filter(|p| !p.is_empty());
	let options = rare.select_options.unwrap_or_default();

	let mut el = VElement::new("select");
	el.set_attr_opt("name", name);
	el.set_bool_attr("disabled", !enabled);
	el.set_bool_attr("required", required);
	el.set_bool_attr("multiple", multiple);
	el.set_attr("data-lk-value", selected_value.clone());
	el.set_prop("value", selected_value.clone());

	if let Some(placeholder) = placeholder {
		let mut opt = VElement::new("option");
		opt.set_attr("value", "");
		opt.set_bool_attr("disabled", true);
		opt.set_bool_attr("selected", selected_value.is_empty());
		opt.children.push(VNode::Text(placeholder));
		el.children.push(VNode::Element(Box::new(opt)));
	}

	let mut current_group: Option<(String, Vec<VNode>)> = None;
	let flush_group = |children: &mut Vec<VNode>, group: &mut Option<(String, Vec<VNode>)>| {
		if let Some((label, items)) = group.take() {
			let mut optgroup = VElement::new("optgroup");
			optgroup.set_attr("label", label);
			optgroup.children = items;
			children.push(VNode::Element(Box::new(optgroup)));
		}
	};

	for option in options {
		let mut opt = VElement::new("option");
		opt.set_attr("value", option.value.clone());
		opt.set_bool_attr("disabled", option.disabled);
		opt.set_bool_attr("selected", option.value == selected_value);
		opt.children.push(VNode::Text(option.label));
		let node = VNode::Element(Box::new(opt));

		if let Some(group_name) = option.group {
			if current_group
				.as_ref()
				.is_some_and(|(name, _)| *name == group_name)
			{
				if let Some((_, items)) = current_group.as_mut() {
					items.push(node);
				}
			} else {
				flush_group(&mut el.children, &mut current_group);
				current_group = Some((group_name, vec![node]));
			}
		} else {
			flush_group(&mut el.children, &mut current_group);
			el.children.push(node);
		}
	}

	flush_group(&mut el.children, &mut current_group);

	el
}

/// Serializes any [`VNode`] tree directly into HTML with automatic escaping.
pub fn write_vnode_html(out: &mut String, node: &VNode) {
	match node {
		VNode::Element(el) => {
			out.push('<');
			out.push_str(&el.tag);
			for (name, value) in &el.attrs {
				out.push(' ');
				out.push_str(name);

				if let Some(value) = value {
					out.push_str("=\"");
					write_escaped_attr(out, value);
					out.push('"');
				}
			}

			out.push('>');
			if is_void_element(&el.tag) && el.namespace.is_none() {
				return;
			}
			for child in &el.children {
				write_vnode_html(out, child);
			}

			let _ = write!(out, "</{}>", el.tag);
		}
		VNode::Text(text) => write_escaped_text(out, text),
		VNode::RawHtml(raw) => out.push_str(raw.as_str()),
		VNode::Fragment(children) => {
			for child in children {
				write_vnode_html(out, child);
			}
		}
		VNode::Island(island) => {
			out.push_str("<lk-island data-lk-island=\"");
			write_escaped_attr(out, &island.name);
			out.push_str("\" data-lk-props=\"");
			write_escaped_attr(out, &island.props_json);
			out.push('"');
			if island.lazy {
				out.push_str(" data-lk-lazy=\"true\"");
			}

			out.push('>');
			for child in &island.children {
				write_vnode_html(out, child);
			}

			out.push_str("</lk-island>");
		}
	}
}

/// One attribute diff operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttrPatch {
	/// Set or update an attribute (`None` = boolean attribute).
	Set(Cow<'static, str>, Option<String>),
	/// Remove an attribute by name.
	Remove(Cow<'static, str>),
}

/// One child-list reconciliation operation produced by [`diff_children`].
#[derive(Clone, Debug)]
pub enum ChildOp {
	/// Reuse existing child at `old_index` in place and apply `patch` if any.
	Keep {
		/// Index in the previous child list.
		old_index: usize,
		/// Optional subtree patch to apply to this reused child.
		patch: Option<Box<NodePatch>>,
	},
	/// Move existing child from `old_index` into `new_index` and apply `patch`.
	Move {
		/// Index in the previous child list.
		old_index: usize,
		/// Destination index in the new child list.
		new_index: usize,
		/// Optional subtree patch to apply to this moved child.
		patch: Option<Box<NodePatch>>,
	},
	/// Insert a brand-new child at `new_index`.
	Insert {
		/// Destination index in the new child list.
		new_index: usize,
		/// Node to construct and insert.
		node: VNode,
	},
	/// Replace the child at `old_index` with `node`.
	Replace {
		/// Index in the previous child list.
		old_index: usize,
		/// Replacement node.
		node: VNode,
	},
	/// Remove the child at `old_index`.
	Remove {
		/// Index in the previous child list.
		old_index: usize,
	},
}

/// Minimal patch describing how to transform `old` into `new`.
#[derive(Clone, Debug)]
pub enum NodePatch {
	/// Replace the entire node with `new`.
	Replace(VNode),
	/// Update text node contents in place.
	SetText(String),
	/// Update raw HTML contents in place.
	SetRawHtml(RawHtml),
	/// Patch an element in place (preserving DOM identity, focus, and selection).
	PatchElement {
		/// Attribute additions, updates, and removals.
		attrs: Vec<AttrPatch>,
		/// Live DOM properties to synchronize.
		props: Vec<(Cow<'static, str>, String)>,
		/// Whether event listener bindings changed or exist on the new element.
		update_listeners: bool,
		/// Updated handlers / chains if `update_listeners` is true.
		new_handlers: Option<Handlers>,
		/// Updated control chain for controlled inputs / overlays.
		new_control_chain: Vec<Handlers>,
		/// Updated scroll chain.
		new_scroll_chain: Option<Vec<Handlers>>,
		/// Updated slider state.
		new_slider: Option<SliderState>,
		/// Updated reactive bindings (`None` = unchanged, `Some(next)` = rebind).
		new_bindings: Option<Option<Box<Bindings>>>,
		/// Updated deferred reactive region (`None` = unchanged, `Some(next)` = attach/replace/detach).
		#[doc(hidden)]
		new_region: Option<Option<Box<VRegion>>>,
		/// Child reconciliation operations.
		children: Vec<ChildOp>,
	},
	/// Patch a fragment's children in place.
	PatchFragment(Vec<ChildOp>),
	/// Patch an island's props or children in place.
	PatchIsland {
		/// Updated JSON props, if changed.
		props_json: Option<String>,
		/// Child reconciliation operations.
		children: Vec<ChildOp>,
	},
}

pub(crate) fn same_memo(a: &VElement, b: &VElement) -> bool {
	if let (Some(ha), Some(hb)) = (a.memo_hash, b.memo_hash) {
		ha == hb
			&& a.keepable.map(|keepable| keepable.inherited)
				== b.keepable.map(|keepable| keepable.inherited)
	} else {
		false
	}
}

pub(crate) fn same_handlers(left: Option<&Handlers>, right: Option<&Handlers>) -> bool {
	match (left, right) {
		(Some(a), Some(b)) => Arc::ptr_eq(a, b),
		(None, None) => true,
		_ => false,
	}
}

pub(crate) fn same_handler_chain(left: &[Handlers], right: &[Handlers]) -> bool {
	left.len() == right.len()
		&& left
			.iter()
			.zip(right.iter())
			.all(|(a, b)| Arc::ptr_eq(a, b))
}

pub(crate) fn same_scroll_chain(left: Option<&[Handlers]>, right: Option<&[Handlers]>) -> bool {
	match (left, right) {
		(Some(a), Some(b)) => same_handler_chain(a, b),
		(None, None) => true,
		_ => false,
	}
}

pub(crate) fn same_bindings(left: Option<&Bindings>, right: Option<&Bindings>) -> bool {
	match (left, right) {
		(Some(a), Some(b)) => a.same(b),
		(None, None) => true,
		_ => false,
	}
}

pub(crate) fn same_region(left: Option<&VRegion>, right: Option<&VRegion>) -> bool {
	match (left, right) {
		(Some(a), Some(b)) => a.same(b),
		(None, None) => true,
		_ => false,
	}
}

/// Computes the minimal [`NodePatch`] to transform `old` into `new`, returning
/// `None` when the subtrees are equivalent (or share a matching `memo_hash`).
#[must_use]
pub fn diff_node(old: &VNode, new: &VNode) -> Option<NodePatch> {
	match (old, new) {
		(VNode::Text(a), VNode::Text(b)) => (a != b).then(|| NodePatch::SetText(b.clone())),
		(VNode::RawHtml(a), VNode::RawHtml(b)) => {
			(a != b).then(|| NodePatch::SetRawHtml(b.clone()))
		}
		(VNode::Fragment(a), VNode::Fragment(b)) => {
			let ops = diff_children(a, b);
			let changed = ops
				.iter()
				.any(|op| !matches!(op, ChildOp::Keep { patch: None, .. }));
			changed.then_some(NodePatch::PatchFragment(ops))
		}

		(VNode::Island(a), VNode::Island(b)) if a.name == b.name && a.lazy == b.lazy => {
			let props_json = (a.props_json != b.props_json).then(|| b.props_json.clone());
			let ops = diff_children(&a.children, &b.children);
			let children_changed = ops
				.iter()
				.any(|op| !matches!(op, ChildOp::Keep { patch: None, .. }));
			(props_json.is_some() || children_changed).then_some(NodePatch::PatchIsland {
				props_json,
				children: ops,
			})
		}

		(VNode::Element(a), VNode::Element(b)) if a.tag == b.tag && a.namespace == b.namespace => {
			// Fast O(1) subtree skip when `Element::memo` produced the same hash
			// in the same context: a parent that disables or hides its children
			// changes what a memoized child shows.
			if same_memo(a, b) {
				return None;
			}

			let attrs = diff_attrs(&a.attrs, &b.attrs);
			let props_changed = a.props != b.props;
			let update_listeners = !same_handlers(a.handlers.as_ref(), b.handlers.as_ref())
				|| !same_handler_chain(&a.control_chain, &b.control_chain)
				|| !same_scroll_chain(a.scroll_chain.as_deref(), b.scroll_chain.as_deref())
				|| a.slider != b.slider;
			let bindings_changed = !same_bindings(a.bindings.as_deref(), b.bindings.as_deref());
			let region_changed = !same_region(a.region.as_deref(), b.region.as_deref());
			let children = if a.region.is_some() || b.region.is_some() {
				Vec::new()
			} else {
				diff_children(&a.children, &b.children)
			};

			let children_changed = children
				.iter()
				.any(|op| !matches!(op, ChildOp::Keep { patch: None, .. }));

			if attrs.is_empty()
				&& !props_changed
				&& !update_listeners
				&& !bindings_changed
				&& !region_changed
				&& !children_changed
			{
				return None;
			}

			Some(NodePatch::PatchElement {
				attrs,
				props: b.props.clone(),
				update_listeners,
				new_handlers: if update_listeners {
					b.handlers.clone()
				} else {
					None
				},
				new_control_chain: if update_listeners {
					b.control_chain.clone()
				} else {
					Vec::new()
				},
				new_scroll_chain: if update_listeners {
					b.scroll_chain.clone()
				} else {
					None
				},
				new_slider: if update_listeners { b.slider } else { None },
				new_bindings: bindings_changed.then(|| b.bindings.clone()),
				new_region: region_changed.then(|| b.region.clone()),
				children,
			})
		}

		_ => Some(NodePatch::Replace(new.clone())),
	}
}

fn diff_attrs(
	old: &[(Cow<'static, str>, Option<String>)],
	new: &[(Cow<'static, str>, Option<String>)],
) -> Vec<AttrPatch> {
	if old == new {
		return Vec::new();
	}

	if old.len() == new.len() && old.iter().zip(new).all(|((k1, _), (k2, _))| k1 == k2) {
		let mut patches = Vec::new();

		for ((name, old_val), (_, new_val)) in old.iter().zip(new) {
			if old_val != new_val {
				patches.push(AttrPatch::Set(name.clone(), new_val.clone()));
			}
		}

		return patches;
	}

	let mut patches = Vec::new();

	for (name, old_val) in old {
		match new.iter().find(|(k, _)| k == name) {
			None => patches.push(AttrPatch::Remove(name.clone())),

			Some((_, new_val)) if new_val != old_val => {
				patches.push(AttrPatch::Set(name.clone(), new_val.clone()));
			}

			Some(_) => {}
		}
	}

	for (name, new_val) in new {
		if !old.iter().any(|(k, _)| k == name) {
			patches.push(AttrPatch::Set(name.clone(), new_val.clone()));
		}
	}

	patches
}

/// Diffs two child slices using keyed LIS reconciliation when keys are present,
/// or positional reconciliation otherwise.
#[must_use]
pub fn diff_children(old: &[VNode], new: &[VNode]) -> Vec<ChildOp> {
	let has_keys = old.iter().any(|n| n.key().is_some()) || new.iter().any(|n| n.key().is_some());

	if !has_keys {
		return diff_unkeyed(old, new);
	}

	diff_keyed(old, new)
}

fn diff_unkeyed(old: &[VNode], new: &[VNode]) -> Vec<ChildOp> {
	let shared = old.len().min(new.len());
	let mut ops = Vec::with_capacity(old.len().max(new.len()));

	for i in 0..shared {
		match diff_node(&old[i], &new[i]) {
			Some(NodePatch::Replace(replacement)) => ops.push(ChildOp::Replace {
				old_index: i,
				node: replacement,
			}),
			patch => ops.push(ChildOp::Keep {
				old_index: i,
				patch: patch.map(Box::new),
			}),
		}
	}

	for old_index in shared..old.len() {
		ops.push(ChildOp::Remove { old_index });
	}

	for (offset, node) in new[shared..].iter().enumerate() {
		ops.push(ChildOp::Insert {
			new_index: shared + offset,
			node: node.clone(),
		});
	}

	ops
}

fn diff_keyed(old: &[VNode], new: &[VNode]) -> Vec<ChildOp> {
	let mut old_by_key: HashMap<&str, usize> = HashMap::with_capacity(old.len());

	for (idx, node) in old.iter().enumerate() {
		if let Some(key) = node.key() {
			old_by_key.insert(key, idx);
		}
	}

	let mut matched_old = vec![false; old.len()];
	let mut new_to_old: Vec<Option<usize>> = vec![None; new.len()];

	for (new_idx, node) in new.iter().enumerate() {
		if let Some(key) = node.key() {
			if let Some(&old_idx) = old_by_key.get(key)
				&& !matched_old[old_idx]
			{
				matched_old[old_idx] = true;
				new_to_old[new_idx] = Some(old_idx);
			}
		} else if new_idx < old.len() && old[new_idx].key().is_none() && !matched_old[new_idx] {
			matched_old[new_idx] = true;

			new_to_old[new_idx] = Some(new_idx);
		}
	}

	// Longest increasing subsequence of matched old indices stays fixed with 0 DOM moves.
	let matched_seq: Vec<(usize, usize)> = new_to_old
		.iter()
		.enumerate()
		.filter_map(|(new_idx, opt)| opt.map(|old_idx| (new_idx, old_idx)))
		.collect();
	let lis_new_indices = longest_increasing_subsequence(&matched_seq);

	let mut ops = Vec::with_capacity(old.len() + new.len());

	for (old_idx, used) in matched_old.iter().enumerate() {
		if !used {
			ops.push(ChildOp::Remove { old_index: old_idx });
		}
	}

	for (new_idx, new_node) in new.iter().enumerate() {
		match new_to_old[new_idx] {
			Some(old_idx) => {
				let patch = diff_node(&old[old_idx], new_node).map(Box::new);
				if lis_new_indices.contains(&new_idx) {
					ops.push(ChildOp::Keep {
						old_index: old_idx,
						patch,
					});
				} else {
					ops.push(ChildOp::Move {
						old_index: old_idx,
						new_index: new_idx,
						patch,
					});
				}
			}
			None => ops.push(ChildOp::Insert {
				new_index: new_idx,
				node: new_node.clone(),
			}),
		}
	}

	ops
}

/// Returns the set of `new_index` positions belonging to a longest strictly
/// increasing subsequence of `old_index` values.
fn longest_increasing_subsequence(pairs: &[(usize, usize)]) -> HashSet<usize> {
	let n = pairs.len();
	let mut result = HashSet::new();

	if n == 0 {
		return result;
	}

	let mut tails: Vec<usize> = Vec::with_capacity(n); // indices into `pairs`
	let mut prev: Vec<Option<usize>> = vec![None; n];

	for i in 0..n {
		let val = pairs[i].1;
		let pos = tails.partition_point(|&tail_i| pairs[tail_i].1 < val);

		if pos > 0 {
			prev[i] = Some(tails[pos - 1]);
		}

		if pos == tails.len() {
			tails.push(i);
		} else {
			tails[pos] = i;
		}
	}

	let mut cur = tails.last().copied();

	while let Some(idx) = cur {
		result.insert(pairs[idx].0);
		cur = prev[idx];
	}

	result
}

/// Where a node sits, for the `DevTools` attributes: its path from the
/// render root, and its cross-platform match key.
struct NodePath {
	#[cfg(feature = "devtools")]
	path: String,
	#[cfg(feature = "devtools")]
	key: u64,
}

/// The `DevTools` attributes of one node; all `None` without the feature.
#[derive(Default)]
struct DevtoolsAttributes {
	node: Option<String>,
	key: Option<String>,
	source: Option<String>,
	kind: Option<String>,
	component: Option<&'static str>,
}

impl NodePath {
	fn root() -> Self {
		Self {
			#[cfg(feature = "devtools")]
			path: String::new(),
			#[cfg(feature = "devtools")]
			key: leptoskit_native::devtools::ROOT,
		}
	}

	/// Each child's path, in order.
	#[cfg(feature = "devtools")]
	fn children(&self, children: &[Element]) -> Vec<Self> {
		use leptoskit_native::devtools::Origin;

		let origins: Vec<Origin> = children
			.iter()
			.map(|child| Origin::of(child.source_location(), child.kind))
			.collect();
		let ordinals = leptoskit_native::devtools::ordinals(origins.iter().copied());
		origins
			.into_iter()
			.zip(ordinals)
			.enumerate()
			.map(|(index, (origin, ordinal))| Self {
				path: format!("{}.{index}", self.path),
				key: leptoskit_native::devtools::child(self.key, origin, ordinal),
			})
			.collect()
	}

	#[cfg_attr(
		not(feature = "devtools"),
		expect(
			clippy::unused_self,
			reason = "the attributes exist only with the devtools feature"
		)
	)]
	fn attributes(&self, element: &Element) -> DevtoolsAttributes {
		#[cfg(feature = "devtools")]
		{
			DevtoolsAttributes {
				node: Some(self.path.clone()),
				key: Some(leptoskit_native::devtools::format(self.key)),
				source: element.source_location().map(|location| {
					format!(
						"{}:{}:{}",
						location.file(),
						location.line(),
						location.column()
					)
				}),
				kind: Some(format!("{:?}", element.kind)),
				component: element.component_name(),
			}
		}
		#[cfg(not(feature = "devtools"))]
		{
			let _ = element;
			DevtoolsAttributes::default()
		}
	}
}

#[cfg(test)]
mod devtools_tests {
	use super::*;

	fn tree() -> Element {
		let card = |title: &str| Element::view().child(Element::text(title));
		Element::view()
			.child(Element::text("Clips"))
			.child(card("first"))
			.child(card("second"))
	}

	#[test]
	fn attributes_appear_only_with_the_feature() {
		let element = tree();
		let attributes = NodePath::root().attributes(&element);
		#[cfg(feature = "devtools")]
		{
			assert_eq!(attributes.node.as_deref(), Some(""));
			assert_eq!(attributes.kind.as_deref(), Some("View"));
			assert!(
				attributes
					.source
					.is_some_and(|source| source.contains("vdom.rs"))
			);
			assert_eq!(attributes.key.map(|key| key.len()), Some(16));
		}

		#[cfg(not(feature = "devtools"))]
		assert!(attributes.node.is_none() && attributes.key.is_none());
		#[cfg(feature = "devtools")]
		{
			let paths = NodePath::root().children(&element.children);
			assert_eq!(
				paths
					.iter()
					.map(|path| path.path.as_str())
					.collect::<Vec<_>>(),
				[".0", ".1", ".2"]
			);
		}
	}

	/// The web and native builds name each element the same way, so a node
	/// picked in one finds its twin in the other.
	#[cfg(feature = "devtools")]
	#[test]
	fn web_keys_match_native_keys() {
		fn web_keys(element: &Element, path: &NodePath, keys: &mut Vec<String>) {
			keys.push(leptoskit_native::devtools::format(path.key));

			for (child, path) in element
				.children
				.iter()
				.zip(path.children(&element.children))
			{
				web_keys(child, &path, keys);
			}
		}

		let element = tree();
		let mut web = Vec::new();
		web_keys(&element, &NodePath::root(), &mut web);

		let mut surface =
			leptoskit_native::NativeSurface::new(leptoskit_native::HeadlessBackend::new());
		surface.set_viewport(320.0, 480.0);
		surface.set_root(&element);
		let native: Vec<String> = surface
			.devtools_tree()
			.nodes
			.into_iter()
			.map(|node| node.key.0)
			.collect();

		assert_eq!(web, native);
		let unique: std::collections::BTreeSet<_> = web.iter().collect();
		assert_eq!(unique.len(), web.len(), "every node has its own key");
	}

	#[test]
	fn vnode_stays_compact() {
		let size = size_of::<VNode>();
		#[cfg(target_pointer_width = "64")]
		assert!(
			size <= 32,
			"VNode grew to {size} B (expected <= 32 B on 64-bit)"
		);
		#[cfg(target_pointer_width = "32")]
		assert!(
			size <= 16,
			"VNode grew to {size} B (expected <= 16 B on 32-bit)"
		);
	}
}
